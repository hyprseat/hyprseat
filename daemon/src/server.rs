//! The daemon: recovery at startup, the API socket, one thread per client and per seat.

use crate::api::{self, Device, ErrorKind, Op, Request, Response, SeatStatus};
use crate::broker;
use crate::events::Events;
use crate::handover::{self, Handover, SeatRecord};
use crate::identify;
use crate::input::{self, Claim};
use crate::outputs;
use crate::policy::{Policy, Role};
use crate::provider::Providers;
use crate::seat::{self, Config, Live, Seat, Spec, User};
use crate::setups;
use crate::show;
use crate::storage;
use crate::unix;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::Duration;

enum State {
    Starting,
    Running {
        stop: OwnedFd,
        /// Written when a display provider of the seat's owner connects.
        wake: OwnedFd,
        /// Written when `live.requests` has something for the seat's thread.
        control: OwnedFd,
        live: Arc<Live>,
    },
}

struct Entry {
    spec: Spec,
    state: State,
}

impl Entry {
    /// The user the seat runs for now: named at start, or logged in.
    fn user(&self) -> Option<String> {
        match &self.state {
            State::Running { live, .. } => live.user.lock().unwrap().clone(),
            State::Starting => self.spec.user.as_ref().map(|u| u.name.clone()),
        }
    }
}

/// A running seat's way to the daemon.
struct Port {
    d: Arc<Daemon>,
    id: String,
    name: String,
    owner: u32,
    outputs: Vec<String>,
}

impl seat::Daemon for Port {
    fn new_agent(&self) -> io::Result<OwnedFd> {
        self.d.lease(self.owner, &self.outputs, &self.name)
    }

    fn keep(&self, seat: &Seat) {
        self.d.keep(&self.name, seat);
    }

    fn claim(&self, user: &str) -> Result<User, String> {
        if !self
            .d
            .policy
            .read()
            .unwrap()
            .users
            .iter()
            .any(|u| u == user)
        {
            return Err(format!("{user} may not use a secondary seat"));
        }
        let u = User::by_name(user).ok_or_else(|| format!("no user {user}"))?;
        if u.uid == 0 {
            return Err("not as root".into());
        }
        let seats = self.d.seats.lock().unwrap();
        if let Some(e) = seats
            .values()
            .find(|e| e.spec.name != self.id && e.user().as_deref() == Some(user))
        {
            return Err(format!(
                "{user} is already using seat {}",
                e.spec.name.trim_start_matches("seat-hyprseat-")
            ));
        }
        match seats.get(&self.id).map(|e| &e.state) {
            Some(State::Running { live, .. }) => {
                *live.user.lock().unwrap() = Some(user.to_string());
                Ok(u)
            }
            _ => Err("the seat is going away".into()),
        }
    }
}

pub struct Daemon {
    cfg: Config,
    policy: RwLock<Policy>,
    /// Where the policy is written when an admin edits it; None: not editable (tests).
    policy_path: Option<PathBuf>,
    seats: Mutex<BTreeMap<String, Entry>>,
    providers: Providers,
    /// The computer's own login screen, lending while nobody is signed in to the desktop
    /// (policy: lender). Seats use it when their owner's session does not provide.
    lenders: Providers,
    /// Free screens being shown (`show` of a screen nobody drives): ended early when a seat
    /// takes one of them.
    free_shows: Mutex<BTreeMap<String, Arc<AtomicBool>>>,
    /// Signalled whenever a seat goes away.
    gone: Condvar,
    /// Set when the daemon is stopping: no new seats.
    quitting: AtomicBool,
    /// One device move at a time.
    assigning: Mutex<()>,
    /// Devices shared among seats, in the daemon's own seat (`SHARED`).
    shares: Mutex<Vec<Share>>,
    /// Nodes of shared devices granted to users (by ACL): the node as it was, and to whom.
    granted: Mutex<BTreeMap<PathBuf, (input::NodeIdentity, BTreeSet<u32>)>>,
    /// Held while the audio is recomputed: a computation must not undo a later one.
    audio_sync: Mutex<()>,
    /// `watch` connections.
    events: Arc<Events>,
    /// The setups saved, or why they could not be read (then none is saved: the file stays as
    /// it is for root to look at).
    setups: Mutex<Result<Vec<api::Setup>, String>>,
    /// One setup applied at a time.
    applying: Mutex<()>,
    /// Setups that start when their outputs are connected: those whose outputs were all
    /// connected at the last look (they start again only after one was not).
    outputs_seen: Mutex<BTreeSet<String>>,
    /// The seat panels started: by seat, for which user's compositor (uid, display).
    panels: Mutex<BTreeMap<String, (u32, String)>>,
    /// The desktops whose layout is followed (`sync_layouts`): by seat name, which desktop.
    following: Mutex<BTreeMap<String, String>>,
    /// What is remembered between runs (`memory`): written to `cfg.memory` on each change.
    memory: Mutex<crate::memory::Memory>,
    notices: crate::notices::Notices,
    /// Seats stopping with grace: by seat id, when.
    stopping: Mutex<BTreeMap<String, u64>>,
    /// Ejects waiting for someone to close their files: (device, uid).
    ejecting: Mutex<BTreeSet<(String, u32)>>,
    /// Running seats whose compositor has not answered its IPC for a while (`status`: "error").
    unresponsive: Mutex<BTreeSet<String>>,
    /// Under systemd with a file descriptor store: each seat's descriptors are kept in it, and its
    /// record in the run directory's state file, as they change (`keep`), for a daemon after this
    /// one (docs/design/restart.md).
    keeping: bool,
    /// By seat id: its record and its descriptors in the store, by name with their identity.
    kept: Mutex<BTreeMap<String, Kept>>,
    /// The daemon ends and its seats stay, for the next one (`stop_all`).
    handing_over: AtomicBool,
}

/// What the store holds of a seat (`Daemon::keep`).
struct Kept {
    record: SeatRecord,
    fds: Vec<(String, (u64, u64))>,
}

/// A descriptor's file: the same one stored under a name, or another.
fn identity(fd: std::os::fd::RawFd) -> (u64, u64) {
    // SAFETY: stat is plain data, fstat fills it.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fd is open (the seat holds it).
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return (0, 0);
    }
    (st.st_dev, st.st_ino)
}

/// Where shared devices are isolated: no seat's. What systemd would grant a seat's user stays
/// root's (`Some(0)`), for the daemon to grant the users it is shared with.
const SHARED: &str = input::SHARED_SEAT;
const SHARED_USER: Option<u32> = Some(0);
const SETFACL: &str = "/usr/bin/setfacl";

/// A device shared among seats.
#[derive(Clone, Debug)]
struct Share {
    claim: Claim,
    /// Who shared it: `seat0` is their own session.
    owner: u32,
    /// Seat ids (or `seat0`), and whether read-only.
    with: Vec<(String, bool)>,
}

impl Share {
    fn describe(&self) -> Vec<String> {
        self.with
            .iter()
            .map(|(s, ro)| {
                format!(
                    "{}{}",
                    s.trim_start_matches("seat-hyprseat-"),
                    if *ro { ":ro" } else { "" }
                )
            })
            .collect()
    }
}

fn log(msg: impl AsRef<str>) {
    eprintln!("hyprseatd: {}", msg.as_ref());
}

fn parse_device(s: &str) -> Option<Claim> {
    Claim::parse(s)
}

fn device_string(c: &Claim) -> String {
    c.to_string()
}

/// Why a seat may not take what would leave the main seat without a keyboard or a pointer.
fn main_keeps(kind: &str) -> String {
    match kind {
        "keyboard" => "that would leave the main seat without a keyboard: its last one stays",
        _ => "that would leave the main seat without a mouse: its last one stays",
    }
    .to_string()
}

/// What `status` says, to someone who is neither root nor an admin, of the seats that are not
/// theirs (`mine`: the names of theirs): their name, number, colour and state, nothing of who is
/// in them or what they hold.
fn hide_others(seats: &mut [SeatStatus], mine: &[String]) {
    for s in seats.iter_mut().filter(|s| !mine.contains(&s.seat)) {
        *s = SeatStatus {
            seat: std::mem::take(&mut s.seat),
            user: String::new(),
            outputs: Vec::new(),
            devices: Vec::new(),
            state: std::mem::take(&mut s.state),
            pid: None,
            number: s.number,
            colour: s.colour,
            stopping: None,
            hidden: true,
        };
    }
}

/// What `devices` lists for someone who is neither root nor an admin (`mine`: their seats): their
/// seats' devices as they are (who else sees one of those is theirs to know), those shared with
/// them and those no seat holds, with what is shared said only of their seats and the main one;
/// not the other seats' devices.
fn devices_seen_by(list: Vec<Device>, mine: &[String]) -> Vec<Device> {
    let ours = |s: &str| mine.iter().any(|m| m == s.trim_end_matches(":ro"));
    list.into_iter()
        .filter_map(|mut d| {
            if d.seat.as_deref().is_some_and(ours) {
                return Some(d);
            }
            if d.seat.is_some() && !d.shared.iter().any(|s| ours(s)) {
                return None;
            }
            d.shared
                .retain(|s| ours(s) || s.trim_end_matches(":ro") == "seat0");
            Some(d)
        })
        .collect()
}

/// What `outputs` lists for someone who is neither root nor an admin (`mine`: their seats): the
/// screens of their seats and those no seat holds.
fn outputs_seen_by(list: Vec<api::Output>, mine: &[String]) -> Vec<api::Output> {
    list.into_iter()
        .filter(|o| o.seat.as_ref().is_none_or(|s| mine.contains(s)))
        .collect()
}

/// Whether `c` holds the device `d`: it is on the claimed port and of the claimed kind, or below.
fn holds(c: &Claim, d: &input::UsbDevice) -> bool {
    c.covers(&d.id.port) && (d.id.port != c.port || c.matches(d))
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: fds has room for both ends.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: new descriptors, ours.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

impl Daemon {
    pub fn new(mut cfg: Config, policy: Policy, policy_path: Option<PathBuf>) -> Arc<Self> {
        // root's by hand: a change needs a restart
        cfg.host.allow_ports = policy.allow_ports.clone();
        let mut memory = crate::memory::Memory::default();
        if let Some(path) = &cfg.memory {
            match crate::memory::load(path) {
                Ok(m) => memory = m,
                // a newer Hyprseat's: kept as it is for when it comes back, nothing written over it
                Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                    log(format!("memory: {e}; nothing is remembered until then"));
                    cfg.memory = None;
                }
                Err(e) => log(format!("memory: {e}; starting from nothing")),
            }
        }
        let d = Arc::new(Daemon {
            cfg,
            policy: RwLock::new(policy),
            policy_path,
            seats: Mutex::new(BTreeMap::new()),
            providers: Providers::default(),
            lenders: Providers::default(),
            free_shows: Mutex::new(BTreeMap::new()),
            gone: Condvar::new(),
            quitting: AtomicBool::new(false),
            assigning: Mutex::new(()),
            shares: Mutex::new(Vec::new()),
            granted: Mutex::new(BTreeMap::new()),
            audio_sync: Mutex::new(()),
            events: Events::start(),
            setups: Mutex::new(Ok(Vec::new())),
            applying: Mutex::new(()),
            outputs_seen: Mutex::new(BTreeSet::new()),
            panels: Mutex::new(BTreeMap::new()),
            following: Mutex::new(BTreeMap::new()),
            memory: Mutex::new(memory),
            notices: crate::notices::Notices::default(),
            stopping: Mutex::new(BTreeMap::new()),
            ejecting: Mutex::new(BTreeSet::new()),
            unresponsive: Mutex::new(BTreeSet::new()),
            keeping: handover::available(),
            kept: Mutex::new(BTreeMap::new()),
            handing_over: AtomicBool::new(false),
        });
        if let Some(path) = &d.cfg.setups {
            let loaded = setups::load(path).map_err(|e| e.to_string());
            if let Err(e) = &loaded {
                log(format!("setups: {e}; none can be saved until it is fixed"));
            }
            *d.setups.lock().unwrap() = loaded;
        }
        Self::watch(Arc::downgrade(&d));
        Self::describe(Arc::downgrade(&d));
        Self::health(Arc::downgrade(&d));
        d
    }

    /// Every 3 s, each running seat's compositor is asked its version on its IPC socket: one that
    /// has not answered three times running (a compositor that hangs) is "error" in `status`
    /// until it answers again. Ends with the daemon.
    fn health(d: std::sync::Weak<Daemon>) {
        thread::spawn(move || {
            let mut misses: BTreeMap<String, u32> = BTreeMap::new();
            loop {
                thread::sleep(Duration::from_secs(3));
                let Some(d) = d.upgrade() else { return };
                if d.quitting.load(Ordering::SeqCst) {
                    return;
                }
                let running: Vec<(String, u32)> = d
                    .seats
                    .lock()
                    .unwrap()
                    .values()
                    .filter_map(|e| match &e.state {
                        State::Running { live, .. } if live.leased.load(Ordering::SeqCst) => {
                            Some((e.spec.name.clone(), live.pid.load(Ordering::SeqCst)))
                        }
                        _ => None,
                    })
                    .collect();
                misses.retain(|id, _| running.iter().any(|(r, _)| r == id));
                for (id, pid) in running {
                    let answers = show::session_of(Path::new("/proc"), Path::new("/run/user"), pid)
                        .map(|s| show::answers(&s));
                    // no session (yet, or any more): nothing to say
                    let Some(answers) = answers else { continue };
                    let n = misses.entry(id.clone()).or_default();
                    *n = if answers { 0 } else { *n + 1 };
                    let mut un = d.unresponsive.lock().unwrap();
                    if *n >= 3 && un.insert(id.clone()) {
                        log(format!("{id}: the compositor does not answer"));
                    } else if *n == 0 && un.remove(&id) {
                        log(format!("{id}: the compositor answers again"));
                    }
                }
                let mut un = d.unresponsive.lock().unwrap();
                un.retain(|id| misses.contains_key(id));
            }
        });
    }

    /// Every 2 s: follows where the outputs' audio is (a monitor plugged, switched on, moved to
    /// another connector) and who hears it (`sync_audio`), and mounts what seats
    /// and shares should have (a stick plugged, a user logged in). Ends with the daemon.
    fn watch(d: std::sync::Weak<Daemon>) {
        thread::spawn(move || {
            let mut last = Vec::new();
            let mut slept = slept_so_far();
            loop {
                let Some(d) = d.upgrade() else { return };
                if d.quitting.load(Ordering::SeqCst) {
                    return;
                }
                // the computer slept since the last round: the seats take their outputs again
                let now = slept_so_far();
                if now > slept + Duration::from_secs(1) {
                    log(format!(
                        "back from a suspend of {} s",
                        (now - slept).as_secs()
                    ));
                    let d2 = Arc::clone(&d);
                    // after the primary session restored its own screens (when its VT is back)
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(2));
                        d2.resume_seats();
                    });
                }
                slept = now;
                if let Some(broker) = &d.cfg.audio {
                    let now = broker.outputs();
                    if now != last && (!last.is_empty() || !now.is_empty()) {
                        log(format!("audio of the outputs: {now:?}"));
                    }
                    last = now;
                    // also a seat's user logging in or out: bridges that did not change are left be
                    d.sync_audio();
                }
                // not while a device moves: the move holds what it replugs
                if let Ok(_one) = d.assigning.try_lock() {
                    d.sync_storage();
                    d.sync_shared();
                }
                d.setups_on_outputs();
                d.sync_panels();
                d.sync_layouts();
                d.sync_splash();
                drop(d);
                thread::sleep(Duration::from_secs(2));
            }
        });
    }

    /// Every second, while someone watches: what changed by itself (a seat's state, a device or a
    /// monitor plugged, a user logged in) becomes an event. Ends with the daemon.
    fn describe(d: std::sync::Weak<Daemon>) {
        thread::spawn(move || loop {
            let Some(d) = d.upgrade() else { return };
            if d.quitting.load(Ordering::SeqCst) {
                return;
            }
            d.changed();
            drop(d);
            thread::sleep(Duration::from_secs(1));
        });
    }

    /// Describes what each op reports now, for `watch` connections (see `events`), if any.
    fn changed(&self) {
        if self.events.any() {
            self.describe_now();
        }
    }

    /// Describes what each op reports now: what the next changes are compared with.
    fn describe_now(&self) {
        let root = unix::Peer {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        self.events.update("seats", &self.status().seats);
        self.events.update("devices", &self.devices().devices);
        self.events.update("outputs", &self.outputs());
        self.events.update("media", &self.media(root));
        self.events.update("audio", &self.audio_now());
        self.events.update("policy", &*self.policy.read().unwrap());
        self.events.update("setups", &self.setups_now());
        self.events.update("notices", &self.notices.last());
        let (settings, layouts) = {
            let m = self.memory.lock().unwrap();
            (m.settings.clone(), m.layouts.clone())
        };
        self.events.update("settings", &settings);
        self.events.update("layouts", &layouts);
    }

    /// The doors seats and shares should have now: a seat's devices for its user, a share's for
    /// the users of the seats it is shared with (`seat0`: its owner, while their session is up).
    fn wanted_storage(&self) -> storage::Wanted {
        let mut out = Vec::new();
        {
            let seats = self.seats.lock().unwrap();
            for e in seats.values() {
                let State::Running { live, .. } = &e.state else {
                    continue;
                };
                let Some(u) = live
                    .user
                    .lock()
                    .unwrap()
                    .clone()
                    .and_then(|n| User::by_name(&n))
                else {
                    continue;
                };
                for c in &e.spec.devices {
                    out.push((
                        c.clone(),
                        vec![storage::Door {
                            user: u.clone(),
                            readonly: false,
                        }],
                    ));
                }
            }
        }
        for (sh, users) in self.share_users() {
            let doors = users
                .into_iter()
                .map(|(user, readonly)| storage::Door { user, readonly })
                .collect();
            out.push((sh.claim, doors));
        }
        out
    }

    /// The users each share is for now: its seats' users, `seat0` its owner while their session
    /// is up; and whether read-only.
    fn share_users(&self) -> Vec<(Share, Vec<(User, bool)>)> {
        // never `shares` while holding `seats`: `share` takes them the other way round
        let shares = self.shares.lock().unwrap().clone();
        let admins = self.providers.users();
        let seats = self.seats.lock().unwrap();
        shares
            .into_iter()
            .map(|sh| {
                let users = sh
                    .with
                    .iter()
                    .filter_map(|(s, ro)| {
                        let user = if s == "seat0" {
                            admins
                                .contains(&sh.owner)
                                .then(|| User::name_of(sh.owner).and_then(|n| User::by_name(&n)))
                                .flatten()
                        } else {
                            match &seats.get(s)?.state {
                                State::Running { live, .. } => {
                                    User::by_name(&live.user.lock().unwrap().clone()?)
                                }
                                State::Starting => None,
                            }
                        }?;
                        Some((user, *ro))
                    })
                    .collect();
                (sh, users)
            })
            .collect()
    }

    /// Gives the users of each share what is not storage: its sound cards' audio through the
    /// broker (into their own PipeWire), its other nodes systemd would grant a seat's user by ACL
    /// (a webcam: whoever opens it first streams). A user who is no longer among them loses it;
    /// if they still hold a node, the device is replugged. Input is never shared.
    fn sync_shared(&self) {
        let host = &self.cfg.host;
        let shares = self.share_users();
        if let Some(broker) = &self.cfg.audio {
            let mut per_user: BTreeMap<u32, Vec<broker::Endpoint>> = BTreeMap::new();
            for (sh, users) in &shares {
                let cards: Vec<u32> = input::with_peer(host, &sh.claim)
                    .iter()
                    .filter_map(|c| input::present(host, c))
                    .flat_map(|d| crate::audio::usb_cards(&d.sysfs))
                    .collect();
                let eps = broker.device_endpoints(&sh.claim.port, &cards);
                for (u, _) in users {
                    per_user
                        .entry(u.uid)
                        .or_default()
                        .extend(eps.iter().map(|e| broker::Endpoint {
                            description: format!("{} (shared)", e.description),
                            ..e.clone()
                        }));
                }
            }
            for (uid, eps) in &per_user {
                if let Err(e) = broker.bridge(&format!("share-{uid}"), *uid, eps) {
                    log(format!("shared audio of {uid}: {e}"));
                }
            }
            broker.unbridge_others(|k| {
                k.strip_prefix("share-")
                    .and_then(|u| u.parse::<u32>().ok())
                    .is_some_and(|u| !per_user.get(&u).is_some_and(|e| !e.is_empty()))
            });
        }

        // the nodes to grant, and to whom
        let mut want: BTreeMap<PathBuf, (input::NodeIdentity, BTreeSet<u32>, Claim)> =
            BTreeMap::new();
        for (sh, users) in &shares {
            for c in input::with_peer(host, &sh.claim) {
                let Some(dev) = input::present(host, &c) else {
                    continue;
                };
                for n in input::nodes(host, &dev).unwrap_or_default() {
                    if matches!(
                        n.kind,
                        input::NodeKind::Evdev | input::NodeKind::Mouse | input::NodeKind::Joystick
                    ) {
                        continue;
                    }
                    let rec = input::udev_record(host, &n);
                    let marked = |k: &str| rec.props.get(k).map(String::as_str) == Some("1");
                    if !marked(input::USER_NODE) || marked(input::BROKER_NODE) {
                        continue;
                    }
                    let Ok(id) = input::NodeIdentity::of(&n.path) else {
                        continue;
                    };
                    want.insert(
                        n.path.clone(),
                        (
                            id,
                            users.iter().map(|(u, _)| u.uid).collect(),
                            sh.claim.clone(),
                        ),
                    );
                }
            }
        }
        let mut granted = self.granted.lock().unwrap();
        let mut replug: Vec<Claim> = Vec::new();
        // a node gone, or not the same any more (replugged): what we granted went with it
        granted.retain(|p, (id, _)| want.get(p).is_some_and(|(w, _, _)| w == id));
        for (path, (id, users, claim)) in &want {
            let had = granted
                .get(path)
                .map(|(_, u)| u.clone())
                .unwrap_or_default();
            let lost: Vec<u32> = had.difference(users).copied().collect();
            for uid in users.difference(&had) {
                setfacl(&["-m", &format!("u:{uid}:rw")], path);
            }
            for uid in &lost {
                setfacl(&["-x", &format!("u:{uid}")], path);
            }
            if !lost.is_empty() {
                let held = input::holders(host, &BTreeSet::from([*id]));
                let still = held.keys().any(|pid| {
                    std::fs::metadata(host.proc_.join(pid.to_string()))
                        .is_ok_and(|m| lost.contains(&std::os::unix::fs::MetadataExt::uid(&m)))
                });
                if still && !replug.contains(claim) {
                    replug.push(claim.clone());
                }
            }
            granted.insert(path.clone(), (*id, users.clone()));
        }
        drop(granted);
        for c in replug {
            log(format!(
                "{c}: replugged, someone it is no longer shared with held it"
            ));
            if let Err(e) = input::replug(host, &c) {
                log(format!("{c}: {e}"));
            }
        }
    }

    fn sync_storage(&self) {
        if let Some(st) = &self.cfg.storage {
            st.reconcile(&self.wanted_storage());
        }
    }

    /// Releases input that seats of a previous run left isolated: none of them runs any more (their
    /// compositors and agents end with the daemon that supervised them).
    pub fn recover(&self) {
        self.recover_except(&[]);
    }

    /// Enables ports a replug left disabled and releases every isolated seat not in `running`;
    /// returns what it did.
    fn recover_except(&self, running: &[String]) -> Vec<String> {
        let mut done = Vec::new();
        // first the ports a replug left disabled, so that their devices exist again
        match input::enable_pending_ports(&self.cfg.host) {
            Ok(ports) => {
                for port in ports {
                    log(format!(
                        "{port}: enabled again, a previous run died while replugging it"
                    ));
                    done.push(format!("port {port} enabled again"));
                }
            }
            Err(e) => log(format!("cannot enable ports left disabled: {e}")),
        }
        match input::isolated_seats(&self.cfg.host) {
            Ok(seats) => {
                for (seat, devices) in seats.into_iter().filter(|(s, _)| !running.contains(s)) {
                    log(format!("{seat}: releasing input no seat holds"));
                    match input::release(&self.cfg.host, &seat, &devices) {
                        Ok(()) => done.push(format!(
                            "input of {} released",
                            seat.trim_start_matches("seat-hyprseat-")
                        )),
                        Err(e) => log(format!("{seat}: {e}")),
                    }
                }
            }
            Err(e) => log(format!("cannot read the isolation rules: {e}")),
        }
        done
    }

    /// Serves the API socket until `quit` becomes readable; then stops every seat.
    pub fn serve(self: &Arc<Self>, listener: OwnedFd, quit: &OwnedFd) {
        loop {
            let mut fds = [
                libc::pollfd {
                    fd: listener.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: quit.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: a valid array of pollfds.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
                continue; // EINTR
            }
            if fds[1].revents != 0 {
                break;
            }
            match unix::accept(&listener) {
                Ok(client) => {
                    let d = Arc::clone(self);
                    thread::spawn(move || d.client(client));
                }
                Err(e) => log(format!("accept: {e}")),
            }
        }
        self.stop_all();
    }

    /// Stops every seat, including those still starting when it is called. When systemd restarts
    /// us with room in its file descriptor store, the seats are handed over instead: they keep
    /// running, and the next daemon takes them over (`take_over`, docs/design/restart.md).
    fn stop_all(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        self.events.stop();
        // a restart, not a stop: the seats stay
        if self.keeping && !self.seats.lock().unwrap().is_empty() && handover::restarting() {
            log("restarting: the seats stay, the next daemon takes them over");
            self.handing_over.store(true, Ordering::SeqCst);
        }
        let mut seats = self.seats.lock().unwrap();
        while !seats.is_empty() {
            for e in seats.values() {
                if let State::Running { stop, .. } = &e.state {
                    let _ = write_byte(stop);
                }
            }
            seats = self
                .gone
                .wait_timeout(seats, Duration::from_millis(200))
                .unwrap()
                .0;
        }
        drop(seats);
        // and the shared devices back to their owners
        let _one = self.assigning.lock().unwrap();
        let claims: Vec<Claim> = self
            .shares
            .lock()
            .unwrap()
            .drain(..)
            .map(|s| s.claim)
            .collect();
        if !claims.is_empty() {
            let _hold = self.cfg.storage.as_ref().map(|s| s.hold(&claims));
            if let Err(e) = input::release(&self.cfg.host, SHARED, &claims) {
                log(format!("giving the shared devices back: {e}"));
            }
        }
        if let Some(st) = &self.cfg.storage {
            st.stop();
        }
    }

    fn client(self: Arc<Self>, sock: OwnedFd) {
        let Ok(peer) = unix::peer(&sock) else { return };
        loop {
            let d = match unix::recv(&sock, api::MAX_MESSAGE, None) {
                Ok(d) if d.hangup() => return,
                Ok(d) => d,
                Err(_) => return,
            };
            let mut provide = false;
            let mut lends = false;
            let mut watch = false;
            let mut mutating = false;
            let resp = match api::request(&d.data, d.truncated) {
                Err(e) => Response::err(e.kind, e.message),
                Ok(Request {
                    op: Op::Provide, ..
                }) if d.fds.is_empty() => match self.may_provide(peer) {
                    Ok(lender) => {
                        provide = true;
                        lends = lender;
                        Response::ok()
                    }
                    Err(m) => Response::err(ErrorKind::Refused, m),
                },
                Ok(Request { op: Op::Watch, .. }) if d.fds.is_empty() => {
                    match self.events.room(peer.uid) {
                        Ok(()) => {
                            // where changes are counted from: before the caller asks anything
                            self.describe_now();
                            watch = true;
                            Response::ok()
                        }
                        Err(m) => Response::err(ErrorKind::Refused, m),
                    }
                }
                Ok(r) => {
                    mutating = !matches!(
                        r.op,
                        Op::Hello
                            | Op::Devices
                            | Op::Status
                            | Op::Outputs
                            | Op::Media
                            | Op::Policy
                            | Op::Setups
                            | Op::Show { .. }
                            | Op::Audio { output: None, .. }
                            | Op::Layout { output: None, .. }
                            | Op::Keyboard {
                                layout: None,
                                forget: false,
                                ..
                            }
                    );
                    self.handle(peer, r.op, d.fds)
                }
            };
            let bytes = serde_json::to_vec(&resp).unwrap_or_default();
            if unix::send(&sock, &bytes, &[]).is_err() {
                return;
            }
            if mutating {
                self.changed();
            }
            if watch {
                if let Err(m) = self.events.add(sock, peer.uid) {
                    log(format!("watch of {}: {m}", peer.uid));
                }
                return;
            }
            if provide && lends {
                // the login screen: it lends what the seats hold, and owns nothing (no audio, no
                // shares, no setups of its own)
                log(format!("the login screen ({}) lends screens", peer.uid));
                let uid = peer.uid;
                self.lenders.add(peer.uid, sock, move || {
                    log(format!("the login screen ({uid}) lends no more"));
                });
                self.wake_all();
                // setups that start when their screens are on need only someone to lend them
                self.setups_on_outputs();
                return;
            }
            if provide {
                // from now on the daemon asks and the provider answers, on this connection
                log(format!("display provider of {} connected", peer.uid));
                let d = Arc::downgrade(&self);
                let uid = peer.uid;
                self.providers.add(peer.uid, sock, move || {
                    log(format!("display provider of {uid} gone"));
                    if let Some(d) = d.upgrade() {
                        d.sync_audio();
                    }
                });
                self.wake(peer.uid);
                self.sync_audio();
                self.setups_on_login(peer.uid);
                return;
            }
        }
    }

    /// Admins: they lend outputs and devices, recover, edit the policy.
    fn is_admin(&self, peer: unix::Peer) -> Result<(), String> {
        let user = User::name_of(peer.uid).ok_or("unknown requester")?;
        if self.policy.read().unwrap().admins.contains(&user) {
            Ok(())
        } else {
            Err(format!("{user} is not an admin (policy: admin)"))
        }
    }

    /// Whether `peer` sees everything of every seat: root, or an admin. Anyone else sees their own
    /// seats, and of the others only their name, number, colour and whether someone is in.
    fn sees_all(&self, peer: unix::Peer) -> bool {
        peer.uid == 0 || self.is_admin(peer).is_ok()
    }

    /// What `peer` may see of the seats: everything (`None`), or theirs only, by name (those they
    /// are signed in to; none if they are in none).
    fn own_seats(&self, peer: unix::Peer) -> Option<Vec<String>> {
        if self.sees_all(peer) {
            return None;
        }
        let me = User::name_of(peer.uid);
        Some(
            self.seats
                .lock()
                .unwrap()
                .values()
                .filter(|e| me.is_some() && e.user() == me)
                .map(|e| e.spec.name.trim_start_matches("seat-hyprseat-").to_string())
                .collect(),
        )
    }

    /// Whether `peer` may lend its session's screens: an admin (their desktop), or the computer's
    /// own login screen (`true`: policy `lender`).
    fn may_provide(&self, peer: unix::Peer) -> Result<bool, String> {
        match self.is_admin(peer) {
            Ok(()) => Ok(false),
            Err(m) => {
                let user = User::name_of(peer.uid).unwrap_or_default();
                if self.policy.read().unwrap().lenders.contains(&user) {
                    Ok(true)
                } else {
                    Err(m)
                }
            }
        }
    }

    /// The daemon's end of a new lease agent for a seat of `owner`: from their session, or, while
    /// it does not provide, from the computer's login screen.
    fn lease(&self, owner: u32, outputs: &[String], seat: &str) -> io::Result<OwnedFd> {
        self.end_free_shows(outputs);
        match self.providers.lease(owner, outputs, seat) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => match self.lenders.users().first() {
                Some(l) => self.lenders.lease(*l, outputs, seat),
                None => Err(e),
            },
            r => r,
        }
    }

    /// Whether a seat of `uid` can have a screen now: their session or the login screen lends.
    fn can_lend(&self, uid: u32) -> bool {
        self.providers.has(uid) || !self.lenders.users().is_empty()
    }

    /// Where the outputs' audio goes, through the broker: each logged-in seat its own output's and
    /// what was detached to it; the admins' own sessions (those with a display provider) every
    /// output no seat holds and what was detached to them (`seat0`) or to a seat nobody is logged
    /// in to. A session whose provider is gone gets none.
    fn sync_audio(&self) {
        let Some(broker) = &self.cfg.audio else {
            return;
        };
        let _one = self.audio_sync.lock().unwrap();
        broker.sync_seats();
        let holders: BTreeMap<String, String> = self
            .seats
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(id, e)| e.spec.outputs.iter().map(move |o| (o.clone(), id.clone())))
            .collect();
        let sinks = broker.admin_sinks(&holders);
        let users = self.providers.users();
        for uid in &users {
            if let Err(e) = broker.bridge(&format!("admin-{uid}"), *uid, &sinks) {
                log(format!("audio of {uid}: {e}"));
            }
        }
        broker.unbridge_others(|key| {
            key.strip_prefix("admin-")
                .and_then(|u| u.parse::<u32>().ok())
                .is_some_and(|u| !users.contains(&u))
        });
    }

    /// Tells every seat waiting for its output that a lender is there.
    fn wake_all(&self) {
        for e in self.seats.lock().unwrap().values() {
            if let State::Running { wake, .. } = &e.state {
                let _ = write_byte(wake);
            }
        }
    }

    /// Tells the seats of `uid` waiting for their output that a provider is there.
    /// Every running seat's compositor restores its outputs (`seat::Seat::resumed`).
    fn resume_seats(&self) {
        for e in self.seats.lock().unwrap().values() {
            if let State::Running { wake, live, .. } = &e.state {
                live.resumed.store(true, Ordering::SeqCst);
                let _ = write_byte(wake);
            }
        }
    }

    fn wake(&self, uid: u32) {
        for e in self.seats.lock().unwrap().values() {
            if let State::Running { wake, .. } = &e.state {
                if e.spec.owner == uid {
                    let _ = write_byte(wake);
                }
            }
        }
    }

    fn handle(self: &Arc<Self>, peer: unix::Peer, op: Op, fds: Vec<OwnedFd>) -> Response {
        if !fds.is_empty() {
            return Response::err(ErrorKind::Protocol, "wrong number of descriptors");
        }
        match op {
            Op::Hello => Response {
                version: Some(api::VERSION),
                daemon: Some(env!("CARGO_PKG_VERSION").into()),
                provider: Some(self.providers.has(peer.uid)),
                login_screen: self.cfg.login_screen.as_ref().map(|l| l.is_on()),
                updated: unix::program_replaced(Path::new("/proc"), std::process::id()),
                ..Response::ok()
            },
            Op::LoginScreen { on } => self.login_screen(peer, on),
            Op::Recover => self.recover_op(peer),
            // setups say who sits where
            Op::Setups if !self.sees_all(peer) => Response {
                setups: Some(Vec::new()),
                ..Response::ok()
            },
            Op::Setups => self.setups_now(),
            Op::SetupSave {
                name,
                seats,
                shares,
                audio,
                starts,
            } => self.setup_save(peer, &name, &seats, &shares, &audio, &starts),
            Op::SetupApply { name } => self.setup_apply(peer, &name),
            Op::SetupDelete { name } => self.setup_delete(peer, &name),
            Op::SetupEdit {
                name,
                rename,
                starts,
                seats,
                shares,
                audio,
            } => self.setup_edit(
                peer,
                &name,
                rename.as_deref(),
                starts.as_deref(),
                [seats, shares, audio],
            ),
            Op::Settings {
                transition,
                notices,
                countdown,
                hue,
                terminal,
            } => self.settings(peer, [transition, notices, countdown], hue, terminal),
            Op::SeatColour { seat, colour } => self.seat_colour(peer, &seat, colour),
            Op::Layout {
                seat,
                output,
                place,
                forget,
            } => self.layout(peer, &seat, output.as_deref(), place, forget),
            Op::Keyboard {
                seat,
                layout,
                variant,
                forget,
            } => self.keyboard(peer, &seat, layout, variant, forget),
            Op::Show { output, seconds } => match self.show(peer, &output, seconds) {
                Ok(()) => Response::ok(),
                Err((kind, m)) => Response::err(kind, m),
            },
            Op::Identify {
                exclude,
                seconds,
                held,
            } => match self.identify(peer, &exclude, seconds, held) {
                Ok(found) => Response {
                    identified: found,
                    ..Response::ok()
                },
                Err((kind, m)) => Response::err(kind, m),
            },
            Op::Policy => Response {
                policy: Some(self.policy.read().unwrap().clone()),
                ..Response::ok()
            },
            Op::PolicyEdit { add, role, name } => self.edit_policy(peer, add, &role, &name),
            Op::Devices => {
                let mut r = self.devices();
                if let Some(mine) = self.own_seats(peer) {
                    r.devices = r.devices.map(|list| devices_seen_by(list, &mine));
                }
                r
            }
            Op::Status => {
                let mut r = self.status();
                if let (Some(mine), Some(seats)) = (self.own_seats(peer), r.seats.as_mut()) {
                    hide_others(seats, &mine);
                }
                r
            }
            Op::Outputs => Response {
                outputs: Some(match self.own_seats(peer) {
                    Some(mine) => outputs_seen_by(self.outputs(), &mine),
                    None => self.outputs(),
                }),
                ..Response::ok()
            },
            Op::Provide => Response::err(ErrorKind::Protocol, "provide takes no descriptors"),
            Op::Watch => Response::err(ErrorKind::Protocol, "watch takes no descriptors"),
            Op::Start {
                seat,
                user,
                outputs,
                devices,
            } => self.start(peer, &seat, user.as_deref(), &outputs, &devices),
            Op::Stop { seat, grace } => self.stop_with(peer, &seat, grace),
            Op::Assign { device, seat } => {
                let before = parse_device(&device).and_then(|c| self.holder_of(&c));
                match self.assign(peer, &device, seat.as_deref()) {
                    Ok(()) => {
                        self.notify_moved(&device, before, seat.as_deref());
                        Response::ok()
                    }
                    Err((kind, m)) => Response::err(kind, m),
                }
            }
            Op::Share { device, with } => match self.share(peer, &device, &with) {
                Ok(()) => {
                    {
                        let _one = self.assigning.lock().unwrap();
                        self.sync_storage();
                        self.sync_shared();
                    }
                    self.notify_shared(&device, &with);
                    Response::ok()
                }
                Err((kind, m)) => Response::err(kind, m),
            },
            Op::Notices => Response {
                notices: Some(self.notices.of(peer.uid)),
                ..Response::ok()
            },
            Op::Eject {
                device,
                force,
                user,
                wait,
            } => self.eject(peer, &device, force, user.as_deref(), wait),
            Op::Mount { device } => self.mount(peer, &device),
            Op::Unlock {
                device,
                volume,
                passphrase,
            } => self.unlock(peer, &device, volume.as_deref(), &passphrase),
            Op::Format { device, fs, label } => {
                self.format(peer, &device, fs.as_deref(), label.as_deref())
            }
            Op::Media => Response {
                media: Some(self.media(peer)),
                ..Response::ok()
            },
            Op::Audio { output, to } => match self.audio(peer, output.as_deref(), to.as_deref()) {
                Ok(a) => Response {
                    audio: Some(a),
                    ..Response::ok()
                },
                Err((kind, m)) => Response::err(kind, m),
            },
        }
    }

    /// `audio` (see `Op::Audio`).
    fn audio(
        &self,
        peer: unix::Peer,
        output: Option<&str>,
        to: Option<&str>,
    ) -> Result<Vec<api::Audio>, (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if peer.uid != 0 {
            self.is_admin(peer).map_err(refused)?;
        }
        let broker = self
            .cfg
            .audio
            .as_ref()
            .ok_or_else(|| refused("no audio broker".into()))?;
        if let Some(output) = output {
            if !broker.outputs().iter().any(|(o, _)| o == output) {
                return Err(refused(format!("{output} has no audio")));
            }
            let to = match to {
                None => None,
                Some("seat0") => Some("seat0".to_string()),
                Some(name) => {
                    let id = seat::seat_id(name)
                        .ok_or_else(|| refused(format!("bad seat name {name:?}")))?;
                    let seats = self.seats.lock().unwrap();
                    let e = seats
                        .get(&id)
                        .ok_or_else(|| refused(format!("no seat {name}")))?;
                    if peer.uid != 0 && peer.uid != e.spec.owner {
                        return Err(refused(format!("seat {name} belongs to someone else")));
                    }
                    Some(id)
                }
            };
            log(format!(
                "audio of {output}: {} (by uid {})",
                to.as_deref().unwrap_or("follows its monitor"),
                peer.uid
            ));
            broker.route(output, to);
            self.sync_audio();
        }
        Ok(self.audio_now())
    }

    /// Where each output's audio goes now; empty without a broker.
    fn audio_now(&self) -> Vec<api::Audio> {
        let Some(broker) = &self.cfg.audio else {
            return Vec::new();
        };
        let holders: BTreeMap<String, String> = self
            .seats
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(id, e)| e.spec.outputs.iter().map(move |o| (o.clone(), id.clone())))
            .collect();
        let routes = broker.routes();
        broker
            .outputs()
            .into_iter()
            .map(|(o, node)| {
                let route = routes.get(&o).map(String::as_str);
                let to = match broker::route_of(route, holders.get(&o).map(String::as_str), |s| {
                    broker.logged_in(s)
                }) {
                    broker::Target::Seat(s) => s.trim_start_matches("seat-hyprseat-").to_string(),
                    broker::Target::Admins => "seat0".into(),
                    broker::Target::Nobody => "nobody".into(),
                };
                api::Audio {
                    detached: route.is_some(),
                    output: o,
                    node,
                    to,
                }
            })
            .collect()
    }

    /// Shares `device` with `with` (see `Op::Share`); an empty `with` ends its share.
    fn share(
        &self,
        peer: unix::Peer,
        device: &str,
        with: &[String],
    ) -> Result<(), (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        let failed = |m: String| (ErrorKind::Failed, m);
        if peer.uid != 0 {
            self.is_admin(peer).map_err(refused)?;
        }
        let id = parse_device(device).ok_or_else(|| refused(format!("bad device {device:?}")))?;
        input::resolve_claim(&self.cfg.host, &id).map_err(|e| refused(e.to_string()))?;
        let mut targets: Vec<(String, bool)> = Vec::new();
        for w in with {
            let (name, ro) = match w.strip_suffix(":ro") {
                Some(n) => (n, true),
                None => (w.as_str(), false),
            };
            let t = if name == "seat0" {
                "seat0".to_string()
            } else {
                seat::seat_id(name).ok_or_else(|| refused(format!("bad seat name {name:?}")))?
            };
            if targets.iter().any(|(x, _)| *x == t) {
                return Err(refused(format!("{name} named twice")));
            }
            targets.push((t, ro));
        }
        let _one = self.assigning.lock().unwrap();
        {
            let seats = self.seats.lock().unwrap();
            for (t, _) in &targets {
                if t == "seat0" {
                    continue;
                }
                let e = seats
                    .get(t)
                    .ok_or_else(|| refused(format!("no seat {t}")))?;
                if peer.uid != 0 && peer.uid != e.spec.owner {
                    return Err(refused(format!("seat {t} belongs to someone else")));
                }
            }
        }
        let host = &self.cfg.host;
        // shared without the main seat, it leaves it
        if !targets.is_empty() && !targets.iter().any(|(t, _)| t == "seat0") {
            if let Some(k) =
                input::main_loses(&input::main_inputs(host), &input::with_peer(host, &id))
            {
                return Err(refused(main_keeps(k)));
            }
        }
        let overlap = |a: &Claim, b: &Claim| {
            let (a, b) = (input::with_peer(host, a), input::with_peer(host, b));
            a.iter().any(|x| b.iter().any(|y| x.overlaps(y)))
        };
        let mut shares = self.shares.lock().unwrap();
        if let Some(o) = shares
            .iter()
            .find(|s| s.claim != id && overlap(&s.claim, &id))
        {
            return Err(refused(format!(
                "{id} overlaps {}, which is shared: unshare it first",
                o.claim
            )));
        }
        if let Some(sh) = shares.iter_mut().find(|s| s.claim == id) {
            if peer.uid != 0 && peer.uid != sh.owner {
                return Err(refused(format!("{id} is shared by someone else")));
            }
            if targets.is_empty() {
                let rest: Vec<Claim> = shares
                    .iter()
                    .filter(|s| s.claim != id)
                    .map(|s| s.claim.clone())
                    .collect();
                drop(shares);
                return self.unshare(&id, &rest).map_err(failed);
            }
            sh.with = targets;
            log(format!("share {id}: {}", sh.describe().join(" ")));
            return Ok(());
        }
        if targets.is_empty() {
            return Ok(());
        }
        // a seat's device leaves it first
        let held = {
            let seats = self.seats.lock().unwrap();
            if let Some((c, e)) = seats.values().find_map(|e| {
                e.spec
                    .devices
                    .iter()
                    .find(|c| **c != id && overlap(c, &id))
                    .map(|c| (c.clone(), e.spec.name.clone()))
            }) {
                return Err(refused(format!(
                    "{id} overlaps {c} of seat {e}: unassign it first"
                )));
            }
            seats
                .values()
                .find(|e| e.spec.devices.contains(&id))
                .map(|e| -> Result<_, (ErrorKind, String)> {
                    if peer.uid != 0 && peer.uid != e.spec.owner {
                        return Err(refused(format!(
                            "seat {} belongs to someone else",
                            e.spec.name
                        )));
                    }
                    match &e.state {
                        State::Running { control, live, .. } => Ok((
                            e.spec.name.clone(),
                            Arc::clone(live),
                            control.try_clone().map_err(|e| failed(e.to_string()))?,
                        )),
                        State::Starting => {
                            Err(refused(format!("seat {} is still starting", e.spec.name)))
                        }
                    }
                })
                .transpose()?
        };
        if let Some((k, live, control)) = &held {
            ask(live, control, seat::Request::GiveBack(id.clone()))
                .map_err(|m| failed(format!("taking it off {k}: {m}")))?;
            if let Some(e) = self.seats.lock().unwrap().get_mut(k) {
                e.spec.devices.retain(|d| *d != id);
            }
        }
        let _hold = self
            .cfg
            .storage
            .as_ref()
            .map(|s| s.hold(std::slice::from_ref(&id)));
        let mut all: Vec<Claim> = shares.iter().map(|s| s.claim.clone()).collect();
        all.push(id.clone());
        let r = if all.len() == 1 {
            input::isolate(host, SHARED, &all, SHARED_USER)
        } else {
            input::take(host, SHARED, &all, &id, SHARED_USER)
        };
        r.map_err(|e| failed(format!("{e} (it is back with its owner)")))?;
        let sh = Share {
            claim: id.clone(),
            owner: peer.uid,
            with: targets,
        };
        log(format!(
            "share {id}: {} (by uid {})",
            sh.describe().join(" "),
            peer.uid
        ));
        shares.push(sh);
        Ok(())
    }

    /// Ends the share of `id` (`rest`: the shares that stay): it goes back to its owner's seat.
    /// Holds `assigning`; `shares` still lists it.
    fn unshare(&self, id: &Claim, rest: &[Claim]) -> Result<(), String> {
        let _hold = self
            .cfg
            .storage
            .as_ref()
            .map(|s| s.hold(std::slice::from_ref(id)));
        let r = if rest.is_empty() {
            input::release(&self.cfg.host, SHARED, std::slice::from_ref(id))
        } else {
            input::give_back(&self.cfg.host, SHARED, rest, id, SHARED_USER)
        };
        self.shares.lock().unwrap().retain(|s| s.claim != *id);
        log(format!("share {id}: ended"));
        r.map_err(|e| e.to_string())
    }

    fn eject(
        self: &Arc<Self>,
        peer: unix::Peer,
        device: &str,
        force: bool,
        user: Option<&str>,
        wait: bool,
    ) -> Response {
        let Some(st) = &self.cfg.storage else {
            return Response::err(ErrorKind::Refused, "no storage here");
        };
        let Some(id) = parse_device(device) else {
            return Response::err(ErrorKind::Refused, format!("bad device {device:?}"));
        };
        let uid = match user {
            None => peer.uid,
            Some(name) => {
                if peer.uid != 0 {
                    if let Err(e) = self.is_admin(peer) {
                        return Response::err(ErrorKind::Refused, e);
                    }
                }
                match User::by_name(name) {
                    Some(u) => u.uid,
                    None => return Response::err(ErrorKind::Refused, format!("no user {name:?}")),
                }
            }
        };
        let key = (device_string(&id), uid);
        if self.ejecting.lock().unwrap().contains(&key) && !force {
            return Response {
                waiting: Some(true),
                open: Some(open_files(st, &id, uid)),
                ..Response::ok()
            };
        }
        match st.eject(std::slice::from_ref(&id), uid, force) {
            Ok(closed) => {
                if closed.iter().any(|(_, last)| *last) {
                    self.notify_unplug(&id, peer.uid, uid);
                }
                log(format!(
                    "eject{} {id} for uid {uid} by uid {}: {}",
                    if force { " (forced)" } else { "" },
                    peer.uid,
                    closed
                        .iter()
                        .map(|(d, last)| format!(
                            "{}{}",
                            d.display(),
                            if *last { " (unmounted)" } else { "" }
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                Response {
                    unplug: Some(
                        closed
                            .iter()
                            .filter(|(_, last)| *last)
                            .map(|(d, _)| d.display().to_string())
                            .collect(),
                    ),
                    ..Response::ok()
                }
            }
            Err(storage::EjectError::Busy(_)) if wait => {
                let open = open_files(st, &id, uid);
                self.ejecting.lock().unwrap().insert(key.clone());
                let mut files: Vec<String> = open
                    .iter()
                    .filter(|o| !o.path.is_empty())
                    .map(|o| {
                        Path::new(&o.path)
                            .file_name()
                            .map(|f| f.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    })
                    .collect();
                files.sort();
                files.dedup();
                self.notify(
                    uid,
                    api::Notice {
                        kind: "eject-request".into(),
                        device: Some(key.0.clone()),
                        name: self.device_name(&id),
                        by: User::name_of(peer.uid),
                        files,
                        ..Default::default()
                    },
                );
                log(format!(
                    "eject {id} for uid {uid} by uid {}: waits for files to close",
                    peer.uid
                ));
                let d = Arc::downgrade(self);
                let by = peer.uid;
                thread::spawn(move || {
                    let end = std::time::Instant::now() + Duration::from_secs(600);
                    loop {
                        thread::sleep(Duration::from_secs(2));
                        let Some(d) = d.upgrade() else { return };
                        let Some(st) = &d.cfg.storage else { return };
                        if d.quitting.load(Ordering::SeqCst)
                            || !d.ejecting.lock().unwrap().contains(&key)
                        {
                            return;
                        }
                        let done = match st.eject(std::slice::from_ref(&id), uid, false) {
                            Ok(closed) => {
                                log(format!("eject {id} for uid {uid}: its files are closed"));
                                if closed.iter().any(|(_, last)| *last) {
                                    d.notify_unplug(&id, by, uid);
                                }
                                true
                            }
                            Err(storage::EjectError::Busy(_)) => std::time::Instant::now() >= end,
                            Err(storage::EjectError::Other(_)) => true,
                        };
                        if done {
                            d.ejecting.lock().unwrap().remove(&key);
                            return;
                        }
                    }
                });
                Response {
                    waiting: Some(true),
                    open: Some(open),
                    ..Response::ok()
                }
            }
            Err(storage::EjectError::Busy(who)) => Response {
                busy: Some(who.clone()),
                open: Some(open_files(st, &id, uid)),
                ..Response::err(
                    ErrorKind::Refused,
                    if who.is_empty() {
                        "something is open there: close it, or eject with force".to_string()
                    } else {
                        format!("open in {}: close it, or eject with force", who.join(", "))
                    },
                )
            },
            Err(storage::EjectError::Other(m)) => Response::err(ErrorKind::Refused, m),
        }
    }

    /// `mount` (see `Op::Mount`): the caller's doors to a device they ejected, open again.
    fn mount(&self, peer: unix::Peer, device: &str) -> Response {
        let Some(st) = &self.cfg.storage else {
            return Response::err(ErrorKind::Refused, "no storage here");
        };
        let Some(id) = parse_device(device) else {
            return Response::err(ErrorKind::Refused, format!("bad device {device:?}"));
        };
        if st.reopen(std::slice::from_ref(&id), peer.uid) == 0 {
            return Response::err(ErrorKind::Refused, "you did not eject anything of it");
        }
        {
            let _one = self.assigning.lock().unwrap();
            self.sync_storage();
        }
        let devs: Vec<String> = storage::claim_filesystems(&self.cfg.host, &id)
            .iter()
            .map(|f| f.dev.display().to_string())
            .collect();
        let mine: Vec<api::Media> = self
            .media(peer)
            .into_iter()
            .filter(|m| devs.contains(&m.dev) && !m.doors.is_empty())
            .collect();
        if mine.is_empty() {
            return Response::err(ErrorKind::Refused, "it is not yours to use any more");
        }
        log(format!("mount {id} again for uid {}", peer.uid));
        Response {
            media: Some(mine),
            ..Response::ok()
        }
    }

    /// `show` (see `Op::Show`).
    fn show(
        self: &Arc<Self>,
        peer: unix::Peer,
        output: &str,
        seconds: Option<u32>,
    ) -> Result<(), (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        let seconds = seconds.unwrap_or(5);
        if !(1..=30).contains(&seconds) {
            return Err(refused("seconds: 1 to 30".into()));
        }
        let (seat, user, live) = {
            let seats = self.seats.lock().unwrap();
            let Some(e) = seats
                .values()
                .find(|e| e.spec.outputs.iter().any(|o| o == output))
            else {
                drop(seats);
                return self.show_free(peer, output, seconds);
            };
            let live = match &e.state {
                State::Running { live, .. } => Some(live.clone()),
                State::Starting => None,
            };
            let seat = e.spec.name.trim_start_matches("seat-hyprseat-").to_string();
            (seat, e.user(), live)
        };
        if !self.sees_all(peer) {
            let me = User::name_of(peer.uid);
            if me.is_none() || me != user {
                // whose seat it is, someone else's to know
                return Err(refused(format!("{output} is not your seat's")));
            }
        }
        let Some(live) = live else {
            return Err(refused(format!("{output}'s seat is starting")));
        };
        if !live.leased.load(Ordering::SeqCst) {
            return Err(refused(format!("{seat} is not on its screens now")));
        }
        let s = show::session_of(
            Path::new("/proc"),
            Path::new("/run/user"),
            live.pid.load(Ordering::SeqCst),
        )
        .ok_or_else(|| {
            (
                ErrorKind::Failed,
                format!("{seat}'s compositor was not found"),
            )
        })?;
        let look = live.splash.lock().unwrap().clone();
        show::card(
            &self.cfg.overlay,
            &s,
            &seat,
            look.as_ref(),
            &[output.to_string()],
            seconds,
        )
        .map_err(|e| {
            (
                ErrorKind::Failed,
                format!("{}: {e}", self.cfg.overlay.display()),
            )
        })
    }

    /// `show` of a screen no seat has and the desktop does not drive: leased from a desktop that
    /// lends (the asker's, else another's or the login screen's) and drawn on straight, by
    /// `hyprseat-overlay --drm-fd` as nobody, for `seconds`; then given back. For admins.
    fn show_free(
        self: &Arc<Self>,
        peer: unix::Peer,
        output: &str,
        seconds: u32,
    ) -> Result<(), (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if peer.uid != 0 {
            self.is_admin(peer)
                .map_err(|_| refused(format!("no seat has {output}")))?;
        }
        let o = self
            .outputs()
            .into_iter()
            .find(|o| o.name == output)
            .ok_or_else(|| refused(format!("no screen {output}")))?;
        let model = format!("{} {}", o.maker, o.model).trim().to_string();
        if !o.connected {
            return Err(refused(format!("nothing is plugged into {output}")));
        }
        if o.enabled {
            return Err(refused(format!(
                "{output} is on the desktop: it shows there by itself"
            )));
        }
        let nobody =
            User::by_name("nobody").ok_or_else(|| (ErrorKind::Failed, "no user nobody".into()))?;
        let owner = if self.providers.has(peer.uid) {
            peer.uid
        } else {
            self.providers.users().first().copied().unwrap_or(peer.uid)
        };
        // (a show of it already ends here, as for a seat)
        let agent = match self.lease(owner, &[output.to_string()], "show") {
            Ok(a) => crate::channels::Agent::new(a),
            Err(e) => return Err((ErrorKind::Failed, format!("{output} cannot be shown: {e}"))),
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.free_shows
            .lock()
            .unwrap()
            .insert(output.to_string(), stop.clone());
        let d = self.clone();
        let output = output.to_string();
        let overlay = self.cfg.overlay.clone();
        // the lease's answer within a moment, so that the asker learns when it fails
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let r = show::free_card(
                &overlay,
                &agent,
                &nobody,
                &show::Free {
                    output: output.clone(),
                    model,
                    seconds,
                },
                &stop,
                |r| {
                    let _ = tx.send(r);
                },
            );
            if let Err(e) = r {
                eprintln!("hyprseatd: show {output}: {e}");
            }
            let mut shows = d.free_shows.lock().unwrap();
            if shows.get(&output).is_some_and(|s| Arc::ptr_eq(s, &stop)) {
                shows.remove(&output);
            }
        });
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err((ErrorKind::Failed, e)),
            Err(_) => Err((ErrorKind::Failed, "no lease within 10 s".into())),
        }
    }

    /// Ends the shows of free `outputs` and waits (a moment at most) until they are given back:
    /// a seat is about to lease them.
    fn end_free_shows(&self, outputs: &[String]) {
        let mut waiting: Vec<Arc<AtomicBool>> = Vec::new();
        for (o, stop) in self.free_shows.lock().unwrap().iter() {
            if outputs.contains(o) {
                stop.store(true, Ordering::SeqCst);
                waiting.push(stop.clone());
            }
        }
        for _ in 0..60 {
            let shows = self.free_shows.lock().unwrap();
            if !waiting
                .iter()
                .any(|w| shows.values().any(|s| Arc::ptr_eq(s, w)))
            {
                return;
            }
            drop(shows);
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// What `seat`'s screens show of it (its number and colour; `footer`, its screen's name):
    /// None with the transition setting off, or when it has no number (15 run already).
    fn look(&self, seat: &str, footer: String) -> Option<show::Splash> {
        let running: Vec<String> = self
            .seats
            .lock()
            .unwrap()
            .values()
            .map(|e| e.spec.name.trim_start_matches("seat-hyprseat-").to_string())
            .collect();
        let (look, settings) = self.remember(|m| {
            let had = m.seats.contains_key(seat);
            let l = m.look_of(seat, |s| running.iter().any(|r| r == s));
            ((l, m.settings.clone()), !had && l.is_some())
        });
        let l = look.filter(|_| settings.transition)?;
        let hue = settings.hue.map_or(show::DEFAULT_HUE, f64::from);
        Some(show::Splash {
            number: l.number,
            colour: show::seat_colour(hue, l.colour),
            footer,
        })
    }

    /// The name of a screen, as its splash says it: its model, else its connector.
    fn screen_name(&self, outputs: &[String]) -> String {
        let Some(first) = outputs.first() else {
            return String::new();
        };
        outputs::list(&self.cfg.host)
            .into_iter()
            .find(|c| &c.name == first)
            .and_then(|c| c.monitor)
            .map(|m| m.model)
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| first.clone())
    }

    /// Keeps each running seat's splash as its number, colour and the settings are now.
    fn sync_splash(&self) {
        let lives: Vec<(String, Arc<seat::Live>, Vec<String>)> = self
            .seats
            .lock()
            .unwrap()
            .values()
            .filter_map(|e| match &e.state {
                State::Running { live, .. } => Some((
                    e.spec.name.trim_start_matches("seat-hyprseat-").to_string(),
                    Arc::clone(live),
                    e.spec.outputs.clone(),
                )),
                State::Starting => None,
            })
            .collect();
        for (seat, live, outputs) in lives {
            let footer = live
                .splash
                .lock()
                .unwrap()
                .as_ref()
                .map(|l| l.footer.clone());
            let footer = footer.unwrap_or_else(|| self.screen_name(&outputs));
            let now = self.look(&seat, footer);
            let mut held = live.splash.lock().unwrap();
            if *held != now {
                *held = now;
            }
        }
    }

    /// Before a seat stops: "Bye, giulia" on its screens, for a moment.
    fn bye(&self, seat: &str, live: &seat::Live, outputs: &[String]) {
        let Some(look) = live.splash.lock().unwrap().clone() else {
            return;
        };
        if !live.leased.load(Ordering::SeqCst) {
            return;
        }
        let Some(s) = show::session_of(
            Path::new("/proc"),
            Path::new("/run/user"),
            live.pid.load(Ordering::SeqCst),
        ) else {
            return;
        };
        let user = if live.greeter.load(Ordering::SeqCst) {
            None
        } else {
            live.user.lock().unwrap().clone()
        };
        match show::splash(
            &self.cfg.overlay,
            &s,
            "stop",
            seat,
            user.as_deref(),
            &look,
            outputs,
        ) {
            Ok(()) => thread::sleep(Duration::from_millis(1500)),
            Err(e) => log(format!("{seat}: splash: {e}")),
        }
    }

    /// Starts the seat panel in the desktop of whoever signed in at a seat, once per desktop (it
    /// ends with it). Not for the login screen.
    fn sync_panels(&self) {
        let Some(app) = &self.cfg.panel else { return };
        let wanted: Vec<(String, u32, u32)> = {
            let seats = self.seats.lock().unwrap();
            seats
                .values()
                .filter_map(|e| match &e.state {
                    State::Running { live, .. } => {
                        let uid = User::by_name(e.user()?.as_str())?.uid;
                        Some((e.spec.name.clone(), uid, live.pid.load(Ordering::SeqCst)))
                    }
                    State::Starting => None,
                })
                .collect()
        };
        let mut panels = self.panels.lock().unwrap();
        panels.retain(|seat, _| wanted.iter().any(|(s, _, _)| s == seat));
        for (seat, uid, helper) in wanted {
            let Some(s) = show::session_of(Path::new("/proc"), Path::new("/run/user"), helper)
            else {
                continue;
            };
            if s.uid != uid || panels.get(&seat) == Some(&(s.uid, s.display.clone())) {
                continue;
            }
            match show::start_panel(app, &s, &seat) {
                Ok(()) => {
                    log(format!("{seat}: panel started for {uid}"));
                    panels.insert(seat, (s.uid, s.display.clone()));
                }
                Err(e) => log(format!("{seat}: panel: {}: {e}", app.display())),
            }
        }
    }

    /// The compositor of `seat` (its name): the desktop of whoever is signed in there, else its
    /// login screen's (the greeter account's).
    fn seat_desktop(&self, seat: &str) -> Option<crate::layout::Instance> {
        let (uid, helper) = {
            let seats = self.seats.lock().unwrap();
            let e = seats
                .values()
                .find(|e| e.spec.name.trim_start_matches("seat-hyprseat-") == seat)?;
            match &e.state {
                State::Running { live, .. } => {
                    let uid = match e.user() {
                        Some(u) => User::by_name(&u)?.uid,
                        None if live.greeter.load(Ordering::SeqCst) => {
                            self.greeter_account().ok()?.uid
                        }
                        None => return None,
                    };
                    (uid, live.pid.load(Ordering::SeqCst))
                }
                State::Starting => return None,
            }
        };
        let s = show::session_of(Path::new("/proc"), Path::new("/run/user"), helper)?;
        if s.uid != uid {
            return None;
        }
        crate::layout::Instance::new(&s.runtime, &s.instance, s.uid)
    }

    /// Puts `seat`'s layout in the desktop signed in there, if any; `forget`: a screen's place was
    /// just forgotten (the desktop's configuration places it again).
    fn put_layout(&self, seat: &str, forget: bool) {
        let Some(desk) = self.seat_desktop(seat) else {
            return;
        };
        let saved = self
            .memory
            .lock()
            .unwrap()
            .layouts
            .get(seat)
            .cloned()
            .unwrap_or_default();
        if saved.is_empty() && !forget {
            return;
        }
        match desk.apply(&saved, forget) {
            Ok(put) if !put.is_empty() => log(format!("{seat}: layout of {} put", put.join(", "))),
            Ok(_) => {}
            Err(e) => log(format!("{seat}: layout: {e}")),
        }
    }

    /// Follows the compositor of each seat (the desktop of whoever signed in there, or its login
    /// screen), until it ends: its layout is put as it starts, when a screen comes and when its
    /// configuration is reloaded (which drops what was put).
    fn sync_layouts(self: &Arc<Self>) {
        let seats: Vec<String> = self
            .seats
            .lock()
            .unwrap()
            .values()
            .filter(|e| matches!(e.state, State::Running { .. }))
            .map(|e| e.spec.name.trim_start_matches("seat-hyprseat-").to_string())
            .collect();
        for seat in seats {
            let Some(desk) = self.seat_desktop(&seat) else {
                continue;
            };
            let id = desk.id();
            {
                let mut following = self.following.lock().unwrap();
                if following.get(&seat) == Some(&id) {
                    continue;
                }
                following.insert(seat.clone(), id.clone());
            }
            let d = Arc::downgrade(self);
            thread::spawn(move || {
                // its events first, then the layout: a screen that comes meanwhile is not missed
                if let Ok(lines) = desk.events() {
                    if let Some(d) = d.upgrade() {
                        d.put_layout(&seat, false);
                        d.put_keyboard(&seat);
                    }
                    for line in lines {
                        let Ok(line) = line else { break };
                        if !crate::layout::wants(&line) {
                            continue;
                        }
                        let Some(d) = d.upgrade() else { return };
                        d.put_layout(&seat, false);
                        // a reload drops it
                        if line.starts_with("configreloaded") {
                            d.put_keyboard(&seat);
                        }
                    }
                }
                // ended, or not answering yet: the next round looks again
                if let Some(d) = d.upgrade() {
                    let mut following = d.following.lock().unwrap();
                    if following.get(&seat) == Some(&id) {
                        following.remove(&seat);
                    }
                }
            });
        }
    }

    /// `keyboard` (see `Op::Keyboard`).
    fn keyboard(
        &self,
        peer: unix::Peer,
        seat: &str,
        layout: Option<String>,
        variant: Option<String>,
        forget: bool,
    ) -> Response {
        let refused = |m: String| Response::err(ErrorKind::Refused, m);
        if seat::seat_id(seat).is_none() {
            return refused(format!("bad seat name {seat:?}"));
        }
        if layout.is_some() || forget {
            if let Err(m) = self.may_arrange(peer, seat) {
                return refused(m);
            }
        }
        match (layout, forget) {
            (Some(layout), false) => {
                let variant = variant.unwrap_or_default();
                let list = std::fs::read_to_string(crate::apps::XKB_LIST).unwrap_or_default();
                if !crate::apps::xkb_knows(&list, &layout, &variant) {
                    return refused(match variant.as_str() {
                        "" => format!(
                            "no keyboard layout {layout:?} (see {})",
                            crate::apps::XKB_LIST
                        ),
                        v => format!("no variant {v:?} of the keyboard layout {layout:?}"),
                    });
                }
                let k = api::SeatKeyboard { layout, variant };
                self.remember(|m| {
                    let same = m.keyboards.get(seat) == Some(&k);
                    m.keyboards.insert(seat.to_string(), k.clone());
                    ((), !same)
                });
                log(format!(
                    "{seat}: keyboard {} {}, by uid {}",
                    k.layout, k.variant, peer.uid
                ));
                self.put_keyboard(seat);
            }
            (None, true) => {
                self.remember(|m| ((), m.keyboards.remove(seat).is_some()));
                log(format!(
                    "{seat}: keyboard back to the computer's, by uid {}",
                    peer.uid
                ));
                self.put_keyboard(seat);
            }
            (None, false) => {}
            (Some(_), true) => return refused("a layout, or forget".into()),
        }
        let computer = crate::apps::Keyboard::system();
        let now = {
            let seats = self.seats.lock().unwrap();
            match seats
                .values()
                .find(|e| e.spec.name.trim_start_matches("seat-hyprseat-") == seat)
                .map(|e| &e.state)
            {
                Some(State::Running { live, .. }) if live.ours.load(Ordering::SeqCst) => {
                    if live.greeter.load(Ordering::SeqCst) {
                        "login-screen"
                    } else {
                        "hyprseats-desktop"
                    }
                }
                Some(State::Running { .. }) => "theirs",
                _ => "",
            }
        };
        Response {
            keyboard: Some(api::KeyboardState {
                seat: seat.to_string(),
                kept: self.memory.lock().unwrap().keyboards.get(seat).cloned(),
                computer: api::SeatKeyboard {
                    layout: computer.layout,
                    variant: computer.variant,
                },
                now: now.into(),
            }),
            ..Response::ok()
        }
    }

    /// Whether `peer` may change how `seat` is arranged (its layout, its keyboard): an admin,
    /// root, or the user signed in there.
    fn may_arrange(&self, peer: unix::Peer, seat: &str) -> Result<(), String> {
        if peer.uid == 0 || self.is_admin(peer).is_ok() {
            return Ok(());
        }
        let user = self
            .seats
            .lock()
            .unwrap()
            .values()
            .find(|e| e.spec.name.trim_start_matches("seat-hyprseat-") == seat)
            .and_then(|e| e.user());
        let me = User::name_of(peer.uid);
        if me.is_none() || me != user {
            return Err(format!("{seat} is not your seat"));
        }
        Ok(())
    }

    /// Puts `seat`'s keyboard in its compositor, if Hyprseat wrote its configuration (its login
    /// screen, Hyprseat's desktop): the one kept, else the computer's.
    fn put_keyboard(&self, seat: &str) {
        let ours = self
            .seats
            .lock()
            .unwrap()
            .values()
            .find(|e| e.spec.name.trim_start_matches("seat-hyprseat-") == seat)
            .is_some_and(|e| match &e.state {
                State::Running { live, .. } => live.ours.load(Ordering::SeqCst),
                State::Starting => false,
            });
        if !ours {
            return;
        }
        let Some(desk) = self.seat_desktop(seat) else {
            return;
        };
        let system = crate::apps::Keyboard::system();
        let k = match self.memory.lock().unwrap().keyboards.get(seat) {
            Some(k) => system.with(&k.layout, &k.variant),
            None => system,
        };
        if k.layout.is_empty() {
            return;
        }
        if let Err(e) = desk.put_keyboard(&k) {
            log(format!("{seat}: keyboard: {e}"));
        }
    }

    /// `seat`'s layout: kept, and as the desktop signed in there has it.
    fn layout_of(&self, seat: &str) -> api::Layout {
        let saved = self
            .memory
            .lock()
            .unwrap()
            .layouts
            .get(seat)
            .cloned()
            .unwrap_or_default();
        let mut l = api::Layout {
            seat: seat.to_string(),
            saved,
            ..Default::default()
        };
        if let Some(desk) = self.seat_desktop(seat) {
            l.live = true;
            l.screens = desk.screens().unwrap_or_default();
            if let Some(theirs) = desk.configured() {
                l.known = true;
                l.configured = theirs.into_iter().collect();
            }
        }
        l
    }

    /// `layout` (see `Op::Layout`).
    fn layout(
        &self,
        peer: unix::Peer,
        seat: &str,
        output: Option<&str>,
        place: Option<api::Place>,
        forget: bool,
    ) -> Response {
        let refused = |m: String| Response::err(ErrorKind::Refused, m);
        if seat::seat_id(seat).is_none() {
            return refused(format!("bad seat name {seat:?}"));
        }
        if let Err(m) = self.may_arrange(peer, seat) {
            return refused(m);
        }
        if let Some(output) = output {
            if let Err(m) = seat::check_outputs(&[output.to_string()]) {
                return refused(m);
            }
            match (place, forget) {
                (Some(p), false) => {
                    let p = match crate::layout::normal(&p) {
                        Ok(p) => p,
                        Err(m) => return refused(m),
                    };
                    self.remember(|m| {
                        let l = m.layouts.entry(seat.to_string()).or_default();
                        let same = l.get(output) == Some(&p);
                        l.insert(output.to_string(), p);
                        ((), !same)
                    });
                    log(format!("{seat}: {output} placed, by uid {}", peer.uid));
                    self.put_layout(seat, false);
                }
                (None, true) => {
                    self.remember(|m| {
                        let gone = m
                            .layouts
                            .get_mut(seat)
                            .is_some_and(|l| l.remove(output).is_some());
                        m.layouts.retain(|_, l| !l.is_empty());
                        ((), gone)
                    });
                    log(format!(
                        "{seat}: {output}'s place forgotten, by uid {}",
                        peer.uid
                    ));
                    self.put_layout(seat, true);
                }
                _ => return refused("an output takes a place, or forget".into()),
            }
        }
        Response {
            layout: Some(self.layout_of(seat)),
            ..Response::ok()
        }
    }

    /// `identify` (see `Op::Identify`).
    fn identify(
        &self,
        peer: unix::Peer,
        exclude: &[String],
        seconds: Option<u32>,
        held: bool,
    ) -> Result<Option<api::Identified>, (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if peer.uid != 0 {
            self.is_admin(peer).map_err(refused)?;
        }
        let seconds = seconds.unwrap_or(20);
        if !(1..=60).contains(&seconds) {
            return Err(refused("seconds: 1 to 60".into()));
        }
        let exclude: Vec<Claim> = exclude
            .iter()
            .map(|e| parse_device(e).ok_or_else(|| refused(format!("bad device {e:?}"))))
            .collect::<Result<_, _>>()?;
        let host = &self.cfg.host;
        let by_seat: Vec<(Claim, String)> = self
            .seats
            .lock()
            .unwrap()
            .values()
            .flat_map(|e| {
                let name = e.spec.name.trim_start_matches("seat-hyprseat-").to_string();
                e.spec
                    .devices
                    .iter()
                    .flat_map(|c| input::with_peer(host, c))
                    .map(move |c| (c, name.clone()))
            })
            .collect();
        let shares = self.shares.lock().unwrap().clone();
        let mut taken: Vec<Claim> = by_seat.iter().map(|(c, _)| c.clone()).collect();
        taken.extend(input::with_peers(
            host,
            &shares.iter().map(|s| s.claim.clone()).collect::<Vec<_>>(),
        ));
        // looking for devices to take (with those taken already): not the main seat's last ones
        let main = (!held).then(|| input::main_inputs(host));
        let keeps_main = |d: &input::UsbDevice| {
            main.as_ref().is_none_or(|m| {
                let mut with: Vec<Claim> = exclude.clone();
                with.push(Claim::device(&d.id));
                input::main_loses(m, &input::with_peers(host, &with)).is_none()
            })
        };
        let free: Vec<input::UsbDevice> = input::list(host)
            .map_err(|e| (ErrorKind::Failed, e.to_string()))?
            .into_iter()
            // a hub's own nodes include what is plugged into it: those are listed by themselves
            .filter(|d| !d.hub)
            .filter(|d| !exclude.iter().any(|c| holds(c, d)))
            .filter(|d| held || !taken.iter().any(|c| holds(c, d)))
            .filter(|d| input::resolve_claim(&self.cfg.host, &Claim::device(&d.id)).is_ok())
            .filter(keeps_main)
            .collect();
        let found =
            identify::first_used(&self.cfg.host, &free, Duration::from_secs(seconds.into()))
                .map_err(|e| (ErrorKind::Failed, e.to_string()))?;
        Ok(found.map(|(d, kind)| {
            let device = device_string(&Claim::device(&d.id));
            log(format!("identify for uid {}: {device} ({kind})", peer.uid));
            api::Identified {
                seat: by_seat
                    .iter()
                    .find(|(c, _)| holds(c, &d))
                    .map(|(_, s)| s.clone()),
                shared: shares
                    .iter()
                    .find(|sh| {
                        input::with_peer(host, &sh.claim)
                            .iter()
                            .any(|c| holds(c, &d))
                    })
                    .map(Share::describe)
                    .unwrap_or_default(),
                device,
                name: d.name,
                kind: kind.into(),
            }
        }))
    }

    /// The seats running (or starting), as a setup would save them.
    fn running_seats(&self) -> Vec<api::SetupSeat> {
        self.seats
            .lock()
            .unwrap()
            .values()
            .map(|e| api::SetupSeat {
                seat: e.spec.name.trim_start_matches("seat-hyprseat-").to_string(),
                outputs: e.spec.outputs.clone(),
                devices: e.spec.devices.iter().map(device_string).collect(),
                user: e.spec.user.as_ref().map(|u| u.name.clone()),
            })
            .collect()
    }

    /// `setups`.
    fn setups_now(&self) -> Response {
        match &*self.setups.lock().unwrap() {
            Ok(list) => Response {
                current: setups::current(list, &self.running_seats()).map(|s| s.name.clone()),
                setups: Some(list.clone()),
                ..Response::ok()
            },
            Err(e) => Response::err(ErrorKind::Failed, format!("setups: {e}")),
        }
    }

    /// Changes the setups and writes them; the setups as they are then.
    fn edit_setups(
        &self,
        change: impl FnOnce(&mut Vec<api::Setup>) -> Result<(), String>,
    ) -> Response {
        let Some(path) = &self.cfg.setups else {
            return Response::err(ErrorKind::Refused, "no setups here");
        };
        let mut guard = self.setups.lock().unwrap();
        let list = match &mut *guard {
            Ok(list) => list,
            Err(e) => return Response::err(ErrorKind::Failed, format!("setups: {e}")),
        };
        let mut new = list.clone();
        if let Err(m) = change(&mut new) {
            return Response::err(ErrorKind::Refused, m);
        }
        if let Err(e) = setups::save(path, &new) {
            return Response::err(ErrorKind::Failed, format!("{}: {e}", path.display()));
        }
        *list = new.clone();
        drop(guard);
        Response {
            setups: Some(new),
            ..Response::ok()
        }
    }

    /// `setup-edit` (see `Op::SetupEdit`). `keep`: the seats, shares and audio to keep, if named.
    fn setup_edit(
        &self,
        peer: unix::Peer,
        name: &str,
        rename: Option<&str>,
        starts: Option<&str>,
        keep: [Option<Vec<String>>; 3],
    ) -> Response {
        if let Err(m) = self.is_admin(peer) {
            return Response::err(ErrorKind::Refused, m);
        }
        if let Some(n) = rename {
            if let Err(m) = setups::check_name(n) {
                return Response::err(ErrorKind::Refused, m);
            }
        }
        if let Some(s) = starts.filter(|s| !setups::STARTS.contains(s)) {
            return Response::err(
                ErrorKind::Refused,
                format!("starts {s:?}: one of {}", setups::STARTS.join(", ")),
            );
        }
        let [seats, shares, audio] = keep;
        let r = self.edit_setups(|list| {
            let i = list
                .iter()
                .position(|s| s.name == name)
                .ok_or_else(|| format!("no setup {name:?}"))?;
            if let Some(n) = rename.filter(|n| *n != name) {
                if list.iter().any(|s| s.name == n) {
                    return Err(format!("a setup {n:?} exists already"));
                }
            }
            let mut s = list[i].clone();
            // named must be in it: dropping is all an edit does
            let check = |what: &str, have: Vec<&String>, want: &Option<Vec<String>>| match want
                .iter()
                .flatten()
                .find(|w| !have.contains(w))
            {
                Some(w) => Err(format!("{w} is not a {what} of setup {name:?}")),
                None => Ok(()),
            };
            check("seat", s.seats.iter().map(|x| &x.seat).collect(), &seats)?;
            check(
                "share",
                s.shares.iter().map(|x| &x.device).collect(),
                &shares,
            )?;
            check("audio", s.audio.iter().map(|x| &x.output).collect(), &audio)?;
            if let Some(k) = &seats {
                s.seats.retain(|x| k.contains(&x.seat));
                if s.seats.is_empty() {
                    return Err("a setup needs a seat".into());
                }
            }
            if let Some(k) = &shares {
                s.shares.retain(|x| k.contains(&x.device));
            }
            if let Some(k) = &audio {
                s.audio.retain(|x| k.contains(&x.output));
            }
            if let Some(n) = rename {
                s.name = n.to_string();
            }
            if let Some(st) = starts {
                if st == "login" && s.starts != "login" {
                    for o in list
                        .iter_mut()
                        .filter(|o| o.owner == s.owner && o.starts == "login")
                    {
                        o.starts = "manual".into();
                    }
                }
                s.starts = st.to_string();
            }
            list[i] = s;
            Ok(())
        });
        if r.ok {
            log(format!(
                "setup {name:?} edited by uid {}{}",
                peer.uid,
                rename.map(|n| format!(", now {n:?}")).unwrap_or_default()
            ));
            if let Some(n) = rename {
                let mut seen = self.outputs_seen.lock().unwrap();
                if seen.remove(name) {
                    seen.insert(n.to_string());
                }
            }
            if starts == Some("outputs") {
                // it starts when its outputs are connected next, not because they are now
                let n = rename.unwrap_or(name);
                self.outputs_seen.lock().unwrap().insert(n.to_string());
            }
        }
        r
    }

    /// `settings` (see `Op::Settings`).
    fn settings(
        &self,
        peer: unix::Peer,
        [transition, notices, countdown]: [Option<bool>; 3],
        hue: Option<u16>,
        terminal: Option<String>,
    ) -> Response {
        if hue.is_some_and(|h| h >= 360) {
            return Response::err(ErrorKind::Refused, "hue: 0 to 359");
        }
        if let Some(t) = terminal.as_deref().filter(|t| !t.is_empty()) {
            if crate::apps::installed(t).is_none() {
                return Response::err(ErrorKind::Refused, format!("no program {t} is installed"));
            }
        }
        if transition.is_some()
            || notices.is_some()
            || countdown.is_some()
            || hue.is_some()
            || terminal.is_some()
        {
            if peer.uid != 0 {
                if let Err(m) = self.is_admin(peer) {
                    return Response::err(ErrorKind::Refused, m);
                }
            }
            log(format!(
                "settings by uid {}:{}{}",
                peer.uid,
                transition
                    .map(|v| format!(" transition {v}"))
                    .unwrap_or_default(),
                notices.map(|v| format!(" notices {v}")).unwrap_or_default()
                    + &countdown
                        .map(|v| format!(" countdown {v}"))
                        .unwrap_or_default()
                    + &hue.map(|v| format!(" hue {v}")).unwrap_or_default()
                    + &terminal
                        .as_ref()
                        .map(|v| format!(" terminal {v:?}"))
                        .unwrap_or_default()
            ));
        }
        let now = self.remember(|m| {
            let before = m.settings.clone();
            if let Some(v) = transition {
                m.settings.transition = v;
            }
            if let Some(v) = notices {
                m.settings.notices = v;
            }
            if let Some(v) = countdown {
                m.settings.countdown = v;
            }
            if hue.is_some() {
                m.settings.hue = hue;
            }
            if let Some(t) = &terminal {
                m.settings.terminal = Some(t.clone()).filter(|t| !t.is_empty());
            }
            let changed = m.settings != before;
            (m.settings.clone(), changed)
        });
        // the seats' look (none with the transition off) at once, not at the next tick: a seat
        // stopped right after says Bye or not as the setting says now
        self.sync_splash();
        Response {
            settings: Some(now),
            terminals: Some(crate::apps::terminals()),
            ..Response::ok()
        }
    }

    /// `seat-colour` (see `Op::SeatColour`).
    fn seat_colour(&self, peer: unix::Peer, seat: &str, colour: u32) -> Response {
        if peer.uid != 0 {
            if let Err(m) = self.is_admin(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
        }
        if seat::seat_id(seat).is_none() {
            return Response::err(ErrorKind::Refused, format!("bad seat name {seat:?}"));
        }
        if !(1..=crate::memory::COLOURS).contains(&colour) {
            return Response::err(ErrorKind::Refused, "colour: 1 to 16");
        }
        let running: Vec<String> = self
            .seats
            .lock()
            .unwrap()
            .values()
            .map(|e| e.spec.name.trim_start_matches("seat-hyprseat-").to_string())
            .collect();
        let ok = self.remember(
            |m| match m.look_of(seat, |s| running.iter().any(|r| r == s)) {
                Some(_) => {
                    if let Some(l) = m.seats.get_mut(seat) {
                        l.colour = colour;
                    }
                    (true, true)
                }
                None => (false, false),
            },
        );
        if !ok {
            return Response::err(ErrorKind::Refused, "15 seats run already");
        }
        log(format!("seat {seat}: colour {colour}, by uid {}", peer.uid));
        Response::ok()
    }

    /// `setup-save` (see `Op::SetupSave`).
    fn setup_save(
        &self,
        peer: unix::Peer,
        name: &str,
        seats: &[String],
        shares: &[String],
        audio: &[String],
        starts: &str,
    ) -> Response {
        if let Err(m) = self.is_admin(peer) {
            return Response::err(ErrorKind::Refused, m);
        }
        if let Err(m) = setups::check_name(name) {
            return Response::err(ErrorKind::Refused, m);
        }
        if !setups::STARTS.contains(&starts) {
            return Response::err(
                ErrorKind::Refused,
                format!("starts: one of {}", setups::STARTS.join(", ")),
            );
        }
        let owner = User::name_of(peer.uid).unwrap_or_default();
        let running = self.running_seats();
        let mut saved_seats = Vec::new();
        for s in seats {
            match running.iter().find(|r| &r.seat == s) {
                Some(r) => saved_seats.push(r.clone()),
                None => return Response::err(ErrorKind::Refused, format!("no seat {s} runs")),
            }
        }
        let live_shares = self.shares.lock().unwrap().clone();
        let mut saved_shares = Vec::new();
        for d in shares {
            let found = parse_device(d).and_then(|c| live_shares.iter().find(|s| s.claim == c));
            match found {
                Some(s) => saved_shares.push(api::SetupShare {
                    device: device_string(&s.claim),
                    with: s.describe(),
                }),
                None => return Response::err(ErrorKind::Refused, format!("{d} is not shared")),
            }
        }
        let routes = self
            .cfg
            .audio
            .as_ref()
            .map(|b| b.routes())
            .unwrap_or_default();
        let mut saved_audio = Vec::new();
        for o in audio {
            match routes.get(o) {
                Some(to) => saved_audio.push(api::SetupAudio {
                    output: o.clone(),
                    to: to.trim_start_matches("seat-hyprseat-").to_string(),
                }),
                None => {
                    return Response::err(
                        ErrorKind::Refused,
                        format!("the audio of {o} follows its monitor"),
                    )
                }
            }
        }
        let setup = api::Setup {
            name: name.to_string(),
            owner: owner.clone(),
            seats: saved_seats,
            shares: saved_shares,
            audio: saved_audio,
            starts: starts.to_string(),
        };
        log(format!(
            "setup {name:?} saved by {owner}: {}",
            setup
                .seats
                .iter()
                .map(|s| s.seat.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        if starts == "outputs" {
            // it starts when its outputs are connected next, not because they are now
            self.outputs_seen.lock().unwrap().insert(name.to_string());
        }
        self.edit_setups(|list| {
            if starts == "login" {
                // one setup of theirs starts with their session
                for s in list
                    .iter_mut()
                    .filter(|s| s.owner == owner && s.starts == "login")
                {
                    s.starts = "manual".into();
                }
            }
            match list.iter().position(|s| s.name == setup.name) {
                Some(i) => list[i] = setup,
                None if list.len() >= setups::MAX => {
                    return Err(format!("at most {} setups", setups::MAX))
                }
                None => list.push(setup),
            }
            Ok(())
        })
    }

    /// `setup-delete`.
    fn setup_delete(&self, peer: unix::Peer, name: &str) -> Response {
        if let Err(m) = self.is_admin(peer) {
            return Response::err(ErrorKind::Refused, m);
        }
        self.edit_setups(|list| {
            let before = list.len();
            list.retain(|s| s.name != name);
            if list.len() == before {
                return Err(format!("no setup {name:?}"));
            }
            Ok(())
        })
    }

    fn setup_named(&self, name: &str) -> Result<api::Setup, String> {
        match &*self.setups.lock().unwrap() {
            Ok(list) => list
                .iter()
                .find(|s| s.name == name)
                .cloned()
                .ok_or_else(|| format!("no setup {name:?}")),
            Err(e) => Err(format!("setups: {e}")),
        }
    }

    /// `setup-apply` (see `Op::SetupApply`).
    fn setup_apply(self: &Arc<Self>, peer: unix::Peer, name: &str) -> Response {
        if let Err(m) = self.is_admin(peer) {
            return Response::err(ErrorKind::Refused, m);
        }
        let setup = match self.setup_named(name) {
            Ok(s) => s,
            Err(m) => return Response::err(ErrorKind::Refused, m),
        };
        let _one = self.applying.lock().unwrap();
        log(format!("setup {name:?}: applied by uid {}", peer.uid));
        let mut problems = Vec::new();
        let (stop, start) = setups::plan(&setup, &self.running_seats());
        for s in stop {
            if let Some(e) = self.stop(peer, &s).error {
                problems.push(format!("stopping {s}: {}", e.message));
            }
        }
        problems.extend(self.bring_up(peer, &setup, &start, true));
        Response {
            problems: Some(problems),
            ..Response::ok()
        }
    }

    /// Starts `start` (seats of `setup`), then makes its shares and audio so. `exact`: shares and
    /// audio routes not in the setup end too. Returns what could not be done.
    fn bring_up(
        self: &Arc<Self>,
        peer: unix::Peer,
        setup: &api::Setup,
        start: &[api::SetupSeat],
        exact: bool,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        for s in start {
            let r = self.start(peer, &s.seat, s.user.as_deref(), &s.outputs, &s.devices);
            if let Some(e) = r.error {
                problems.push(format!("starting {}: {}", s.seat, e.message));
            }
        }
        let live: Vec<(String, Vec<String>)> = self
            .shares
            .lock()
            .unwrap()
            .iter()
            .map(|s| (device_string(&s.claim), s.describe()))
            .collect();
        let mut changed = false;
        if exact {
            for (d, _) in live
                .iter()
                .filter(|(d, _)| !setup.shares.iter().any(|s| &s.device == d))
            {
                match self.share(peer, d, &[]) {
                    Ok(()) => changed = true,
                    Err((_, m)) => problems.push(format!("ending the share of {d}: {m}")),
                }
            }
        }
        for s in &setup.shares {
            if live.iter().any(|(d, w)| d == &s.device && w == &s.with) {
                continue;
            }
            match self.share(peer, &s.device, &s.with) {
                Ok(()) => changed = true,
                Err((_, m)) => problems.push(format!("sharing {}: {m}", s.device)),
            }
        }
        if changed {
            let _one = self.assigning.lock().unwrap();
            self.sync_storage();
            self.sync_shared();
        }
        let routes = self
            .cfg
            .audio
            .as_ref()
            .map(|b| b.routes())
            .unwrap_or_default();
        if exact {
            for o in routes
                .keys()
                .filter(|o| !setup.audio.iter().any(|a| &a.output == *o))
            {
                if let Err((_, m)) = self.audio(peer, Some(o), None) {
                    problems.push(format!("audio of {o}: {m}"));
                }
            }
        }
        for a in &setup.audio {
            let now = routes
                .get(&a.output)
                .map(|t| t.trim_start_matches("seat-hyprseat-"));
            if now == Some(a.to.as_str()) {
                continue;
            }
            if let Err((_, m)) = self.audio(peer, Some(&a.output), Some(&a.to)) {
                problems.push(format!("audio of {}: {m}", a.output));
            }
        }
        for p in &problems {
            log(format!("setup {:?}: {p}", setup.name));
        }
        problems
    }

    /// A setup starting by itself: its seats that do not run start, as its owner; nothing stops.
    fn autostart(self: &Arc<Self>, setup: api::Setup, why: &str) {
        let Some(owner) = User::by_name(&setup.owner) else {
            return;
        };
        let d = Arc::clone(self);
        let why = why.to_string();
        thread::spawn(move || {
            let _one = d.applying.lock().unwrap();
            let running = d.running_seats();
            // a seat of that name running otherwise is left as it is
            let start: Vec<api::SetupSeat> = setup
                .seats
                .iter()
                .filter(|s| !running.iter().any(|r| r.seat == s.seat))
                .cloned()
                .collect();
            log(format!("setup {:?}: starts by itself ({why})", setup.name));
            let peer = unix::Peer {
                pid: 0,
                uid: owner.uid,
                gid: owner.gid,
            };
            d.bring_up(peer, &setup, &start, false);
            d.changed();
        });
    }

    /// The setup of `uid` that starts with their session, if any.
    fn setups_on_login(self: &Arc<Self>, uid: u32) {
        let Some(name) = User::name_of(uid) else {
            return;
        };
        let list = self.setups.lock().unwrap().clone().unwrap_or_default();
        for s in list
            .into_iter()
            .filter(|s| s.starts == "login" && s.owner == name)
        {
            self.autostart(s, "its owner's session is there");
        }
    }

    /// Setups that start when their outputs are connected: those whose outputs all just were,
    /// while their owner's session provides, or the computer's login screen lends.
    fn setups_on_outputs(self: &Arc<Self>) {
        let list = self.setups.lock().unwrap().clone().unwrap_or_default();
        let watched: Vec<api::Setup> = list.into_iter().filter(|s| s.starts == "outputs").collect();
        let mut seen = self.outputs_seen.lock().unwrap();
        if watched.is_empty() {
            seen.clear();
            return;
        }
        let connected: BTreeSet<String> = outputs::list(&self.cfg.host)
            .into_iter()
            .filter(|c| c.connected)
            .map(|c| c.name)
            .collect();
        seen.retain(|n| watched.iter().any(|s| &s.name == n));
        for s in watched {
            let all = !s.seats.is_empty()
                && s.seats
                    .iter()
                    .flat_map(|x| &x.outputs)
                    .all(|o| connected.contains(o));
            if !all {
                seen.remove(&s.name);
                continue;
            }
            let provides = User::by_name(&s.owner).is_some_and(|u| self.can_lend(u.uid));
            if !seen.contains(&s.name) && provides {
                seen.insert(s.name.clone());
                self.autostart(s, "its outputs are connected");
            }
        }
    }

    /// The connectors, and the seat holding each.
    fn outputs(&self) -> Vec<api::Output> {
        let holders: BTreeMap<String, String> = self
            .seats
            .lock()
            .unwrap()
            .values()
            .flat_map(|e| {
                let name = e.spec.name.trim_start_matches("seat-hyprseat-").to_string();
                e.spec
                    .outputs
                    .iter()
                    .map(move |o| (o.clone(), name.clone()))
            })
            .collect();
        outputs::list(&self.cfg.host)
            .into_iter()
            .map(|c| {
                let m = c.monitor.unwrap_or_default();
                api::Output {
                    seat: holders.get(&c.name).cloned(),
                    name: c.name,
                    card: c.card,
                    connected: c.connected,
                    enabled: c.enabled,
                    maker: m.maker,
                    model: m.model,
                    mode: c.mode,
                    size_mm: m.size_mm.map(|(w, h)| [w, h]),
                }
            })
            .collect()
    }

    /// What is mounted: everything for admins and root, the caller's own doors for anyone else.
    fn media(&self, peer: unix::Peer) -> Vec<api::Media> {
        let Some(st) = &self.cfg.storage else {
            return Vec::new();
        };
        let all = self.sees_all(peer);
        let claims: Vec<Claim> = self.wanted_storage().into_iter().map(|(c, _)| c).collect();
        st.media()
            .into_iter()
            .filter_map(|m| {
                let doors: Vec<api::MediaDoor> = m
                    .doors
                    .iter()
                    .filter(|(uid, _, _)| all || *uid == peer.uid)
                    .map(|(uid, p, ro)| api::MediaDoor {
                        user: User::name_of(*uid).unwrap_or_else(|| uid.to_string()),
                        path: p.display().to_string(),
                        readonly: *ro,
                        open: storage::open_under(&self.cfg.host, std::slice::from_ref(p), *uid)
                            .into_iter()
                            .map(|o| api::OpenFile {
                                program: o.program,
                                pid: o.pid,
                                path: o.path,
                            })
                            .collect(),
                    })
                    .collect();
                if !all && doors.is_empty() && !m.ejected.contains(&peer.uid) {
                    return None;
                }
                let device = claims
                    .iter()
                    .find(|c| {
                        storage::claim_filesystems(&self.cfg.host, c)
                            .iter()
                            .any(|f| f.dev == m.dev)
                    })
                    .map(device_string)
                    .unwrap_or_default();
                let ejected: Vec<String> = m
                    .ejected
                    .iter()
                    .filter(|uid| all || **uid == peer.uid)
                    .map(|uid| User::name_of(*uid).unwrap_or_else(|| uid.to_string()))
                    .collect();
                Some(api::Media {
                    device,
                    dev: m.dev.display().to_string(),
                    fstype: m.fstype,
                    label: m.label,
                    doors,
                    size: m.size,
                    used: m.used,
                    ejected,
                    locked: false,
                })
            })
            .chain(self.locked_media(peer))
            .collect()
    }

    /// The locked volumes on the drives the caller may use (all, for admins).
    fn locked_media(&self, peer: unix::Peer) -> Vec<api::Media> {
        let all = self.sees_all(peer);
        self.wanted_storage()
            .into_iter()
            .filter(|(_, doors)| all || doors.iter().any(|d| d.user.uid == peer.uid))
            .flat_map(|(c, _)| {
                storage::claim_blocks(&self.cfg.host, &c)
                    .into_iter()
                    .filter(|b| b.locked())
                    .map(move |b| api::Media {
                        device: device_string(&c),
                        dev: b.dev.display().to_string(),
                        fstype: b.fstype,
                        label: b.label,
                        doors: Vec::new(),
                        size: Some(b.size),
                        used: None,
                        ejected: Vec::new(),
                        locked: true,
                    })
            })
            .collect()
    }

    /// Who may unlock or format a device's volumes: admins and root; the users with a door to it
    /// (`only`: the one user with a writable door, nobody else having one). The claim as wanted.
    fn may_touch_drive(
        &self,
        peer: unix::Peer,
        device: &str,
        only: bool,
    ) -> Result<Claim, (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if self.cfg.storage.is_none() {
            return Err(refused("no storage here".into()));
        }
        let id = parse_device(device).ok_or_else(|| refused(format!("bad device {device:?}")))?;
        let wanted = self.wanted_storage();
        let (claim, doors) = wanted
            .iter()
            .find(|(c, _)| c.overlaps(&id))
            .ok_or_else(|| refused(format!("{device} is not on a seat that runs")))?;
        if peer.uid == 0 || self.is_admin(peer).is_ok() {
            return Ok(claim.clone());
        }
        let mine = doors.iter().any(|d| d.user.uid == peer.uid && !d.readonly);
        let others = doors.iter().any(|d| d.user.uid != peer.uid);
        if !mine && !doors.iter().any(|d| d.user.uid == peer.uid) {
            return Err(refused(format!("{device} is not yours")));
        }
        if only && (!mine || others) {
            return Err(refused(format!("{device} is shared: an admin formats it")));
        }
        Ok(claim.clone())
    }

    /// `unlock` (see `Op::Unlock`).
    fn unlock(
        &self,
        peer: unix::Peer,
        device: &str,
        volume: Option<&str>,
        passphrase: &api::Passphrase,
    ) -> Response {
        let claim = match self.may_touch_drive(peer, device, false) {
            Ok(c) => c,
            Err((k, m)) => return Response::err(k, m),
        };
        let st = self.cfg.storage.as_ref().expect("checked");
        let locked: Vec<crate::volumes::Block> = storage::claim_blocks(&self.cfg.host, &claim)
            .into_iter()
            .filter(|b| b.locked())
            .filter(|b| volume.is_none_or(|v| b.dev == Path::new(v)))
            .collect();
        let b = match locked.as_slice() {
            [] => {
                return Response::err(ErrorKind::Refused, format!("nothing on {device} is locked"))
            }
            [b] => b,
            _ => {
                return Response::err(
                    ErrorKind::Refused,
                    format!("{device} has several locked volumes: name one"),
                )
            }
        };
        if passphrase.0.is_empty() {
            return Response::err(ErrorKind::Refused, "the passphrase is empty");
        }
        let secret = crate::secret::Secret::new(passphrase.0.as_bytes().to_vec());
        match st.unlock(b, &secret) {
            Ok(()) => {}
            Err(crate::volumes::UnlockError::Wrong) => {
                return Response::err(ErrorKind::Refused, "wrong passphrase")
            }
            Err(crate::volumes::UnlockError::Other(e)) => {
                return Response::err(ErrorKind::Failed, e)
            }
        }
        log(format!("unlock {} by uid {}", b.dev.display(), peer.uid));
        {
            let _one = self.assigning.lock().unwrap();
            self.sync_storage();
        }
        let devs: Vec<String> = storage::claim_filesystems(&self.cfg.host, &claim)
            .iter()
            .map(|f| f.dev.display().to_string())
            .collect();
        Response {
            media: Some(
                self.media(peer)
                    .into_iter()
                    .filter(|m| devs.contains(&m.dev))
                    .collect(),
            ),
            ..Response::ok()
        }
    }

    /// `format` (see `Op::Format`).
    fn format(
        &self,
        peer: unix::Peer,
        device: &str,
        fstype: Option<&str>,
        label: Option<&str>,
    ) -> Response {
        let claim = match self.may_touch_drive(peer, device, true) {
            Ok(c) => c,
            Err((k, m)) => return Response::err(k, m),
        };
        let fstype = fstype.unwrap_or("exfat");
        let label = match crate::volumes::label_for(fstype, label.unwrap_or("")) {
            Ok(l) => l,
            Err(e) => return Response::err(ErrorKind::Refused, e),
        };
        let st = self.cfg.storage.as_ref().expect("checked");
        let disks: Vec<crate::volumes::Block> = storage::claim_blocks(&self.cfg.host, &claim)
            .into_iter()
            .filter(|b| !b.partition)
            .collect();
        let disk = match disks.as_slice() {
            [] => return Response::err(ErrorKind::Refused, format!("{device} has no disk")),
            [d] => d.clone(),
            _ => {
                return Response::err(
                    ErrorKind::Refused,
                    format!("{device} has several disks (a card reader?): not formatted"),
                )
            }
        };
        // nothing of anyone's open there
        let busy: Vec<String> = st
            .media()
            .iter()
            .filter(|m| {
                storage::claim_filesystems(&self.cfg.host, &claim)
                    .iter()
                    .any(|f| f.dev == m.dev)
            })
            .flat_map(|m| {
                m.doors
                    .iter()
                    .flat_map(|(uid, p, _)| {
                        storage::open_under(&self.cfg.host, std::slice::from_ref(p), *uid)
                    })
                    .collect::<Vec<_>>()
            })
            .map(|o| format!("{} ({})", o.program, o.pid))
            .collect();
        if !busy.is_empty() {
            return Response::err(
                ErrorKind::Refused,
                format!("open in {}: close it first", busy.join(", ")),
            );
        }
        log(format!(
            "format {} ({fstype}) of {device} by uid {}",
            disk.dev.display(),
            peer.uid
        ));
        let hold = st.hold(std::slice::from_ref(&claim));
        let r = st.format(&hold, &disk, fstype, &label);
        drop(hold);
        {
            let _one = self.assigning.lock().unwrap();
            self.sync_storage();
        }
        match r {
            Ok(()) => Response::ok(),
            Err(e) => Response::err(ErrorKind::Failed, e),
        }
    }

    /// Changes what is remembered and, if `f` says it changed something, writes it.
    fn remember<T>(&self, f: impl FnOnce(&mut crate::memory::Memory) -> (T, bool)) -> T {
        let mut m = self.memory.lock().unwrap();
        let (out, changed) = f(&mut m);
        if changed {
            if let Some(path) = &self.cfg.memory {
                if let Err(e) = crate::memory::save(path, &m) {
                    log(format!("memory: {}: {e}", path.display()));
                }
            }
        }
        out
    }

    fn devices(&self) -> Response {
        let host = &self.cfg.host;
        // by seat: its own claims (to find those with nothing plugged), and every claim with its
        // peer port (a USB 3 port is also a USB 2 one) to find who holds what is plugged
        type BySeat = Vec<(Claim, String)>;
        let (claims, held): (BySeat, BySeat) = {
            let seats = self.seats.lock().unwrap();
            let name = |e: &Entry| e.spec.name.trim_start_matches("seat-hyprseat-").to_string();
            (
                seats
                    .values()
                    .flat_map(|e| e.spec.devices.iter().map(move |c| (c.clone(), name(e))))
                    .collect(),
                seats
                    .values()
                    .flat_map(|e| {
                        e.spec
                            .devices
                            .iter()
                            .flat_map(|d| input::with_peer(host, d))
                            .map(move |d| (d, name(e)))
                    })
                    .collect(),
            )
        };
        let shares = self.shares.lock().unwrap().clone();
        let shared_of = |d: &input::UsbDevice| {
            shares
                .iter()
                .find(|sh| {
                    input::with_peer(host, &sh.claim)
                        .iter()
                        .any(|c| holds(c, d))
                })
                .map(Share::describe)
                .unwrap_or_default()
        };
        let list = match input::list(host) {
            Ok(l) => l,
            Err(e) => return Response::err(ErrorKind::Failed, e.to_string()),
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let main = input::main_inputs(host);
        let mut out: Vec<Device> = list
            .iter()
            .map(|d| {
                let id = device_string(&Claim::device(&d.id));
                let last = input::main_loses(&main, &input::with_peer(host, &Claim::device(&d.id)));
                Device {
                    name: d.name.clone(),
                    removable: format!("{:?}", d.removable).to_lowercase(),
                    selectable: last.is_none()
                        && input::resolve_claim(host, &Claim::device(&d.id)).is_ok(),
                    last: last.map(String::from),
                    hub: d.hub,
                    seat: held
                        .iter()
                        .find(|(c, _)| holds(c, d))
                        .map(|(_, s)| s.clone()),
                    shared: shared_of(d),
                    kinds: input::kinds(host, d)
                        .iter()
                        .map(|k| k.to_string())
                        .collect(),
                    present: true,
                    about: crate::about::about(d),
                    peer: input::peer_hub(host, d).map(|h| device_string(&Claim::device(&h.id))),
                    id,
                }
            })
            .collect();
        let unplugged: Vec<Device> = self.remember(|m| {
            let mut changed = false;
            for d in &out {
                let kinds: Vec<&str> = d.kinds.iter().map(String::as_str).collect();
                changed |= m.saw(&d.id, &d.name, &kinds, now);
            }
            let absent = claims
                .iter()
                .filter(|(c, _)| {
                    !input::with_peer(host, c)
                        .iter()
                        .any(|p| input::present(host, p).is_some())
                })
                .map(|(c, seat)| {
                    let id = device_string(c);
                    // a port: what was on it last (a Bluetooth address is a device)
                    let port = c.kind.is_none() && c.bluetooth().is_none();
                    let prefix = format!("{}:", c.port);
                    let known = match port {
                        false => m.devices.get(&id),
                        true => m
                            .devices
                            .iter()
                            .filter(|(k, _)| k.starts_with(&prefix))
                            .max_by_key(|(_, k)| k.seen)
                            .map(|(_, k)| k),
                    };
                    Device {
                        name: known.map(|k| k.name.clone()).unwrap_or_default(),
                        removable: "unknown".into(),
                        selectable: true,
                        last: None,
                        hub: known.is_some_and(|k| k.kinds.iter().any(|x| x == "hub")),
                        seat: Some(seat.clone()),
                        shared: shares
                            .iter()
                            .find(|sh| sh.claim == *c)
                            .map(Share::describe)
                            .unwrap_or_default(),
                        kinds: match (known, port) {
                            (Some(k), false) => k.kinds.clone(),
                            (None, false) => vec!["other".into()],
                            (k, true) => std::iter::once("port".to_string())
                                .chain(k.iter().flat_map(|k| k.kinds.clone()))
                                .collect(),
                        },
                        present: false,
                        about: None,
                        peer: None,
                        id,
                    }
                })
                .collect();
            (absent, changed)
        });
        out.extend(unplugged);
        Response {
            devices: Some(out),
            ..Response::ok()
        }
    }

    fn status(&self) -> Response {
        let seats = self.seats.lock().unwrap();
        let running: Vec<&str> = seats
            .values()
            .map(|e| e.spec.name.trim_start_matches("seat-hyprseat-"))
            .collect();
        let list = seats
            .values()
            .map(|e| {
                let name = e.spec.name.trim_start_matches("seat-hyprseat-").to_string();
                let look = self.remember(|m| {
                    let had = m.seats.contains_key(&name);
                    let l = m.look_of(&name, |s| running.contains(&s));
                    (l, !had && l.is_some())
                });
                (e, name, look)
            })
            .map(|(e, name, look)| SeatStatus {
                stopping: self.stopping.lock().unwrap().get(&e.spec.name).copied(),
                number: look.map_or(0, |l| l.number),
                colour: look.map_or(0, |l| l.colour),
                seat: name,
                user: e.user().unwrap_or_else(|| "-".into()),
                outputs: e.spec.outputs.clone(),
                devices: e.spec.devices.iter().map(device_string).collect(),
                state: match &e.state {
                    State::Starting => "starting".into(),
                    State::Running { live, .. } if !live.leased.load(Ordering::SeqCst) => {
                        "waiting".into()
                    }
                    State::Running { .. }
                        if self.unresponsive.lock().unwrap().contains(&e.spec.name) =>
                    {
                        "error".into()
                    }
                    State::Running { live, .. } if live.greeter.load(Ordering::SeqCst) => {
                        "greeter".into()
                    }
                    State::Running { .. } => "running".into(),
                },
                pid: match &e.state {
                    State::Running { live, .. } => {
                        Some(live.pid.load(Ordering::SeqCst)).filter(|p| *p != 0)
                    }
                    State::Starting => None,
                },
                hidden: false,
            })
            .collect();
        Response {
            seats: Some(list),
            ..Response::ok()
        }
    }

    /// Checks a start request against the policy and the seats already there; reserves the seat.
    fn authorize(
        &self,
        peer: unix::Peer,
        name: &str,
        user: Option<&str>,
        outputs: &[String],
        devices: &[String],
    ) -> Result<Spec, String> {
        if self.quitting.load(Ordering::SeqCst) {
            return Err("hyprseatd is stopping".into());
        }
        self.is_admin(peer)?;
        let user = match user {
            Some(user) => {
                if !self.policy.read().unwrap().users.iter().any(|u| u == user) {
                    return Err(format!("{user} may not use a seat (policy: user)"));
                }
                let user = User::by_name(user).ok_or(format!("no user {user}"))?;
                if user.uid == 0 || user.uid == peer.uid {
                    return Err("a secondary seat runs as another, unprivileged user".into());
                }
                Some(user)
            }
            None => {
                self.greeter_account()?;
                None
            }
        };
        let id = seat::seat_id(name).ok_or(format!("bad seat name {name:?}"))?;
        seat::check_outputs(outputs)?;
        if devices.is_empty() {
            return Err("a seat needs at least one input device".into());
        }
        let ids: Vec<Claim> = devices
            .iter()
            .map(|d| parse_device(d).ok_or(format!("bad device {d:?}")))
            .collect::<Result<_, _>>()?;
        let host = &self.cfg.host;
        // a port claim holds its connector: both its ports
        let overlap = |a: &Claim, b: &Claim| {
            let (a, b) = (input::with_peer(host, a), input::with_peer(host, b));
            a.iter().any(|x| b.iter().any(|y| x.overlaps(y)))
        };
        for (i, id) in ids.iter().enumerate() {
            input::resolve_claim(host, id).map_err(|e| e.to_string())?;
            if let Some(o) = ids[..i].iter().find(|o| overlap(o, id)) {
                return Err(format!("{id} and {o} overlap"));
            }
        }
        if let Some(k) =
            input::main_loses(&input::main_inputs(host), &input::with_peers(host, &ids))
        {
            return Err(main_keeps(k));
        }
        let mut seats = self.seats.lock().unwrap();
        if seats.contains_key(&id) {
            return Err(format!("seat {name} already exists"));
        }
        for e in seats.values() {
            if let Some(o) = outputs.iter().find(|o| e.spec.outputs.contains(o)) {
                return Err(format!("{o} already belongs to seat {}", e.spec.name));
            }
            if let Some(u) = user
                .as_ref()
                .filter(|u| e.user().as_deref() == Some(&u.name))
            {
                return Err(format!("{} already runs seat {}", u.name, e.spec.name));
            }
            if let Some(d) = ids
                .iter()
                .find(|d| e.spec.devices.iter().any(|c| overlap(c, d)))
            {
                return Err(format!(
                    "{} already belongs to seat {}",
                    device_string(d),
                    e.spec.name
                ));
            }
        }
        let spec = Spec {
            name: id.clone(),
            user,
            outputs: outputs.to_vec(),
            devices: ids,
            owner: peer.uid,
        };
        seats.insert(
            id,
            Entry {
                spec: spec.clone(),
                state: State::Starting,
            },
        );
        Ok(spec)
    }

    /// The account login screens run as.
    fn greeter_account(&self) -> Result<User, String> {
        let name = self
            .policy
            .read()
            .unwrap()
            .greeter
            .clone()
            .ok_or("no login screen: the policy names no greeter account (start --user)")?;
        let name = name.as_str();
        let u = User::by_name(name).ok_or(format!("no greeter account {name}"))?;
        if u.uid == 0 {
            return Err("the greeter account cannot be root".into());
        }
        Ok(u)
    }

    fn start(
        self: &Arc<Self>,
        peer: unix::Peer,
        name: &str,
        user: Option<&str>,
        outputs: &[String],
        devices: &[String],
    ) -> Response {
        let spec = match self.authorize(peer, name, user, outputs, devices) {
            Ok(s) => s,
            Err(m) => return Response::err(ErrorKind::Refused, m),
        };
        let id = spec.name.clone();
        let agent = match self.lease(peer.uid, outputs, name) {
            Ok(a) => a,
            Err(e) => {
                self.seats.lock().unwrap().remove(&id);
                self.gone.notify_all();
                return Response::err(ErrorKind::Refused, e.to_string());
            }
        };
        log(format!(
            "{id}: starting for {} on {} {}",
            peer.uid,
            outputs.join(","),
            user.map_or("with a login screen".into(), |u| format!("as {u}"))
        ));
        let greeter = if user.is_none() {
            self.greeter_account().ok()
        } else {
            None
        };
        let look = self.look(name, self.screen_name(outputs));
        let seat = match Seat::start(&self.cfg, spec, agent, greeter, look) {
            Ok(s) => s,
            Err(e) => {
                log(format!("{id}: {e}"));
                self.seats.lock().unwrap().remove(&id);
                self.gone.notify_all();
                let kind = if matches!(e, seat::Error::Refused(_)) {
                    ErrorKind::Refused
                } else {
                    ErrorKind::Failed
                };
                return Response::err(kind, e.to_string());
            }
        };
        log(format!("{id}: running ({})", seat.phases.summary()));
        match self.supervise(name, seat) {
            Ok(()) => Response::ok(),
            Err(e) => Response::err(ErrorKind::Failed, e.to_string()),
        }
    }

    /// Runs `seat` (named `name`, as `start` took it) in a thread of its own until it ends, or
    /// until the daemon hands it over; its entry is Running meanwhile. On failure the seat is
    /// stopped and its entry gone.
    fn supervise(self: &Arc<Self>, name: &str, mut seat: Seat) -> io::Result<()> {
        let id = seat.spec.name.clone();
        let (stop_r, stop_w, wake_r, wake_w, control_r, control_w) =
            match pipe().and_then(|(a, b)| {
                let (c, d) = pipe()?;
                let (e, f) = pipe()?;
                Ok((a, b, c, d, e, f))
            }) {
                Ok(p) => p,
                Err(e) => {
                    seat.stop(&self.cfg);
                    self.seats.lock().unwrap().remove(&id);
                    self.gone.notify_all();
                    return Err(e);
                }
            };
        if let Some(e) = self.seats.lock().unwrap().get_mut(&id) {
            e.state = State::Running {
                stop: stop_w,
                wake: wake_w,
                control: control_w,
                live: seat.live(),
            };
        }
        self.sync_audio();
        let d = Arc::clone(self);
        let port = Port {
            d: Arc::clone(self),
            id: id.clone(),
            name: name.to_string(),
            owner: seat.spec.owner,
            outputs: seat.spec.outputs.clone(),
        };
        let name = name.to_string();
        thread::spawn(move || {
            let why = seat.run(&d.cfg, &stop_r, &wake_r, &control_r, &port);
            // a seat asked to stop with grace stops: it was going to
            let stays = d.handing_over.load(Ordering::SeqCst)
                && !d.stopping.lock().unwrap().contains_key(&id)
                && d.keep(&name, &seat);
            if stays {
                log(format!("{id}: handed over to the next daemon"));
            } else {
                log(format!("{id}: ending: {why}"));
                d.forget(&id);
                seat.stop(&d.cfg);
            }
            d.seats.lock().unwrap().remove(&id);
            if let Some(b) = &d.cfg.audio {
                b.unroute_seat(&id);
            }
            d.gone.notify_all();
            if !stays {
                log(format!("{id}: ended ({})", seat.phases.summary()));
            }
            d.sync_audio();
        });
        Ok(())
    }

    /// Keeps what `seat` holds in systemd's store, and its record in the state file, as it is
    /// now: a daemon after this one takes it over even if this one dies. Only what changed is
    /// sent. False if it cannot be kept (nothing of it stays in the store then).
    fn keep(&self, name: &str, seat: &Seat) -> bool {
        if !self.keeping {
            return false;
        }
        let Some((record, fds)) = seat.handover(name) else {
            self.forget(&seat.spec.name);
            return false;
        };
        let now: Vec<(String, (u64, u64))> = fds
            .iter()
            .map(|(n, fd)| (n.clone(), identity(*fd)))
            .collect();
        let mut kept = self.kept.lock().unwrap();
        if kept
            .get(&record.id)
            .is_some_and(|k| k.record == record && k.fds == now)
        {
            return true;
        }
        let was = kept.remove(&record.id).map(|k| k.fds).unwrap_or_default();
        // gone, or another descriptor under the same name (the next compositor's): out first
        for (n, i) in &was {
            if !now.contains(&(n.clone(), *i)) {
                let _ = handover::unstore(n);
            }
        }
        let mut ok = true;
        for ((n, fd), (_, i)) in fds.iter().zip(&now) {
            if !was.contains(&(n.clone(), *i)) {
                ok &= matches!(handover::store(n, *fd), Ok(true));
            }
        }
        if !ok {
            log(format!("{}: systemd did not keep what it holds", record.id));
            for (n, _) in &now {
                let _ = handover::unstore(n);
            }
        } else {
            kept.insert(record.id.clone(), Kept { record, fds: now });
        }
        self.save_kept(&kept);
        ok
    }

    /// The seat ends: nothing of it is kept any more.
    fn forget(&self, id: &str) {
        let mut kept = self.kept.lock().unwrap();
        if let Some(k) = kept.remove(id) {
            for (n, _) in &k.fds {
                let _ = handover::unstore(n);
            }
            self.save_kept(&kept);
        }
    }

    fn save_kept(&self, kept: &BTreeMap<String, Kept>) {
        let path = self.cfg.run_dir.join(handover::FILE);
        let h = Handover {
            seats: kept.values().map(|k| k.record.clone()).collect(),
        };
        if let Err(e) = handover::save(&path, &h) {
            log(format!("{}: {e}", path.display()));
        }
    }

    /// Takes back the seats the daemon before handed over (`stop_all`): their records from the
    /// state file, their descriptors from systemd (`passed`, `handover::take_passed`). A seat that
    /// cannot be taken over ends as one whose daemon died: what it held closes here, its compositor
    /// and its lease agent end by themselves, and its input is released (`recover`).
    pub fn take_over(self: &Arc<Self>, mut passed: BTreeMap<String, OwnedFd>) {
        let path = self.cfg.run_dir.join(handover::FILE);
        let handed = match handover::take(&path) {
            Ok(h) => h.seats,
            Err(e) => {
                log(format!("{e}: the seats it names end"));
                Vec::new()
            }
        };
        let mut adopted = Vec::new();
        for rec in &handed {
            let prefix = format!("{}.", rec.id);
            let names: Vec<String> = passed
                .keys()
                .filter(|n| n.starts_with(&prefix))
                .cloned()
                .collect();
            match self.adopt(rec, &mut passed) {
                // its thread keeps it in the store from now on (`keep`)
                Ok(()) => {
                    log(format!("{}: taken over from the daemon before", rec.id));
                    adopted.push(rec.id.clone());
                }
                Err(why) => {
                    log(format!("{}: not taken over: {why}; it ends", rec.id));
                    for n in &names {
                        let _ = handover::unstore(n);
                    }
                }
            }
        }
        // what no record names: out of the store, and closed here
        for name in passed.keys() {
            let _ = handover::unstore(name);
        }
        drop(passed);
        self.recover_except(&adopted);
        // their sticks, unmounted when the daemon before ended (`stop_all`)
        if !adopted.is_empty() {
            self.sync_storage();
        }
    }

    fn adopt(
        self: &Arc<Self>,
        rec: &SeatRecord,
        fds: &mut BTreeMap<String, OwnedFd>,
    ) -> Result<(), String> {
        if seat::seat_id(&rec.name).as_deref() != Some(rec.id.as_str()) {
            return Err(format!("bad seat name {:?}", rec.name));
        }
        let look = self.look(&rec.name, self.screen_name(&rec.outputs));
        let seat = Seat::adopt(&self.cfg, rec, fds, look)?;
        {
            let mut seats = self.seats.lock().unwrap();
            if seats.contains_key(&rec.id) {
                return Err("named twice".into());
            }
            seats.insert(
                rec.id.clone(),
                Entry {
                    spec: seat.spec.clone(),
                    state: State::Starting,
                },
            );
        }
        self.supervise(&rec.name, seat).map_err(|e| e.to_string())
    }

    /// `assign`: the device leaves the seat that has it (if any) for `to` (None: its owner's own
    /// seat). Both seats must be the requester's (or root's) and running. The device is reserved
    /// for `to` meanwhile, so no seat starting can take it.
    fn assign(
        &self,
        peer: unix::Peer,
        device: &str,
        to: Option<&str>,
    ) -> Result<(), (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if peer.uid != 0 {
            self.is_admin(peer).map_err(refused)?;
        }
        let id = parse_device(device).ok_or_else(|| refused(format!("bad device {device:?}")))?;
        input::resolve_claim(&self.cfg.host, &id).map_err(|e| refused(e.to_string()))?;
        let to = match to {
            Some(n) => {
                Some(seat::seat_id(n).ok_or_else(|| refused(format!("bad seat name {n:?}")))?)
            }
            None => None,
        };
        // to a seat: from the main seat, maybe (a seat's own device has no node of the main seat's)
        if to.is_some() {
            let host = &self.cfg.host;
            if let Some(k) =
                input::main_loses(&input::main_inputs(host), &input::with_peer(host, &id))
            {
                return Err(refused(main_keeps(k)));
            }
        }
        let _one = self.assigning.lock().unwrap();
        // a shared device stops being shared, and is its owner's again, before it moves
        {
            let shares = self.shares.lock().unwrap();
            if let Some(sh) = shares.iter().find(|s| s.claim == id) {
                if peer.uid != 0 && peer.uid != sh.owner {
                    return Err(refused(format!("{id} is shared by someone else")));
                }
                let rest: Vec<Claim> = shares
                    .iter()
                    .filter(|s| s.claim != id)
                    .map(|s| s.claim.clone())
                    .collect();
                drop(shares);
                self.unshare(&id, &rest)
                    .map_err(|m| (ErrorKind::Failed, format!("ending its share: {m}")))?;
            } else if let Some(o) = shares.iter().find(|s| {
                input::with_peer(&self.cfg.host, &s.claim).iter().any(|x| {
                    input::with_peer(&self.cfg.host, &id)
                        .iter()
                        .any(|y| x.overlaps(y))
                })
            }) {
                return Err(refused(format!(
                    "{id} overlaps {}, which is shared: unshare it first",
                    o.claim
                )));
            }
        }
        let handle = |e: &Entry| -> Result<(Arc<Live>, OwnedFd), (ErrorKind, String)> {
            if peer.uid != 0 && peer.uid != e.spec.owner {
                return Err(refused(format!(
                    "seat {} belongs to someone else",
                    e.spec.name
                )));
            }
            match &e.state {
                State::Running { control, live, .. } => Ok((
                    Arc::clone(live),
                    control
                        .try_clone()
                        .map_err(|e| (ErrorKind::Failed, e.to_string()))?,
                )),
                State::Starting => Err(refused(format!("seat {} is still starting", e.spec.name))),
            }
        };
        let (from, target) = {
            let mut seats = self.seats.lock().unwrap();
            let from = seats
                .iter()
                .find(|(_, e)| e.spec.devices.contains(&id))
                .map(|(k, _)| k.clone());
            // a hub around a seat's device, or a port inside a seat's hub: one claim at a time
            if let Some((c, e)) = seats.values().find_map(|e| {
                e.spec
                    .devices
                    .iter()
                    .find(|c| {
                        **c != id
                            && input::with_peer(&self.cfg.host, c).iter().any(|x| {
                                input::with_peer(&self.cfg.host, &id)
                                    .iter()
                                    .any(|y| x.overlaps(y))
                            })
                    })
                    .map(|c| (c, e))
            }) {
                return Err(refused(format!(
                    "{id} overlaps {c} of seat {}: unassign it first",
                    e.spec.name
                )));
            }
            if from == to {
                return Ok(());
            }
            let from = match from {
                Some(k) => Some((k.clone(), handle(&seats[&k])?)),
                None => None,
            };
            let target = match &to {
                Some(k) => {
                    let e = seats
                        .get_mut(k)
                        .ok_or_else(|| refused(format!("no seat {k}")))?;
                    let h = handle(e)?;
                    e.spec.devices.push(id.clone());
                    Some((k.clone(), h))
                }
                None => None,
            };
            (from, target)
        };
        let unreserve = |k: &str| {
            if let Some(e) = self.seats.lock().unwrap().get_mut(k) {
                e.spec.devices.retain(|d| *d != id);
            }
        };
        log(format!(
            "assign {}: {} -> {} (by uid {})",
            device_string(&id),
            from.as_ref().map_or("admin", |f| f.0.as_str()),
            to.as_deref().unwrap_or("admin"),
            peer.uid
        ));
        if let Some((k, (live, control))) = &from {
            let r = ask(live, control, seat::Request::GiveBack(id.clone()));
            if let Err(m) = r {
                if let Some((t, _)) = &target {
                    unreserve(t);
                }
                return Err((ErrorKind::Failed, format!("taking it off {k}: {m}")));
            }
            unreserve(k);
        }
        if let Some((k, (live, control))) = &target {
            if let Err(m) = ask(live, control, seat::Request::Take(id.clone())) {
                unreserve(k);
                return Err((
                    ErrorKind::Failed,
                    format!("giving it to {k}: {m} (it is back with its owner)"),
                ));
            }
        }
        Ok(())
    }

    pub fn policy(&self) -> Policy {
        self.policy.read().unwrap().clone()
    }

    /// Keeps what seat users may not do to the computer in step with the policy's seat users (and
    /// the greeter account): polkit's rule, and the system bus's policy for BlueZ.
    pub fn sync_polkit(&self, policy: &Policy) {
        let users: Vec<String> = policy
            .users
            .iter()
            .chain(&policy.greeter)
            .cloned()
            .collect();
        if let Some(path) = &self.cfg.polkit_rules {
            match crate::polkit::write(path, &users) {
                Ok(true) => log(format!("polkit: {} written", path.display())),
                Ok(false) => {}
                // seats still work; only the computer is less protected: say so loudly
                Err(e) => log(format!(
                    "polkit: {}: {e} (seat users may suspend the computer)",
                    path.display()
                )),
            }
        }
        if let Some(path) = &self.cfg.bus_policy {
            match crate::dbus::write(path, &users).and_then(|new| {
                if new {
                    crate::dbus::reload()?;
                }
                Ok(new)
            }) {
                Ok(true) => log(format!("bus policy: {} written", path.display())),
                Ok(false) => {}
                Err(e) => log(format!(
                    "bus policy: {}: {e} (seat users may pair and unpair Bluetooth devices)",
                    path.display()
                )),
            }
        }
    }

    /// `policy-edit`, for admins and root: checked, written, then applied.
    fn edit_policy(&self, peer: unix::Peer, add: bool, role: &str, name: &str) -> Response {
        if peer.uid != 0 {
            if let Err(m) = self.is_admin(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
        }
        let Some(role) = Role::parse(role) else {
            return Response::err(
                ErrorKind::Refused,
                format!("unknown role {role:?} (admin, user, greeter, lender)"),
            );
        };
        let Some(path) = &self.policy_path else {
            return Response::err(ErrorKind::Refused, "this daemon's policy is not editable");
        };
        let mut policy = self.policy.write().unwrap();
        let new = match policy.edited(role, name, add) {
            Ok(p) => p,
            Err(e) => return Response::err(ErrorKind::Refused, e.to_string()),
        };
        if let Err(e) = new.save(path) {
            return Response::err(ErrorKind::Failed, format!("{}: {e}", path.display()));
        }
        self.sync_polkit(&new);
        log(format!(
            "policy: {} {role:?} {name} (by uid {})",
            if add { "added" } else { "removed" },
            peer.uid
        ));
        *policy = new;
        Response {
            policy: Some(policy.clone()),
            ..Response::ok()
        }
    }

    /// `login-screen`: the SDDM drop-in and the greeter's account as a lender, together.
    fn login_screen(&self, peer: unix::Peer, on: bool) -> Response {
        if peer.uid != 0 {
            if let Err(m) = self.is_admin(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
        }
        let Some(ls) = &self.cfg.login_screen else {
            return Response::err(
                ErrorKind::Refused,
                "this daemon leaves the login screen alone",
            );
        };
        if on && User::by_name(&ls.user).is_none() {
            return Response::err(
                ErrorKind::Refused,
                format!("no {} account: is SDDM the display manager?", ls.user),
            );
        }
        let lends = self.policy.read().unwrap().lenders.contains(&ls.user);
        // the file first when turning on (the lender alone does nothing), last when turning off
        if on {
            if let Err(m) = ls.write() {
                return Response::err(ErrorKind::Failed, m);
            }
        } else if let Err(m) = ls.remove() {
            return Response::err(ErrorKind::Failed, m);
        }
        if on != lends {
            let r = self.edit_policy(peer, on, "lender", &ls.user);
            if !r.ok {
                if on {
                    let _ = ls.remove();
                }
                return r;
            }
        }
        log(format!(
            "the login screen is {} (by uid {})",
            if on { "Hyprseat's" } else { "SDDM's own" },
            peer.uid
        ));
        // the app's System page asks hello again on the next policy event
        self.events.update("policy", &*self.policy.read().unwrap());
        Response {
            login_screen: Some(ls.is_on()),
            policy: Some(self.policy.read().unwrap().clone()),
            ..Response::ok()
        }
    }

    /// `recover`, for root and admins; not while a seat is starting (it may be
    /// replugging its devices right now).
    fn recover_op(&self, peer: unix::Peer) -> Response {
        if peer.uid != 0 {
            if let Err(m) = self.may_provide(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
        }
        // no device moves meanwhile; the shares' seat is in use while there are shares
        let _one = self.assigning.lock().unwrap();
        let shared = !self.shares.lock().unwrap().is_empty();
        let seats = self.seats.lock().unwrap();
        if seats.values().any(|e| matches!(e.state, State::Starting)) {
            return Response::err(ErrorKind::Refused, "a seat is starting: try again");
        }
        let mut running: Vec<String> = seats.keys().cloned().collect();
        if shared {
            running.push(SHARED.to_string());
        }
        // holding the lock: no seat starts meanwhile
        let done = self.recover_except(&running);
        Response {
            recovered: Some(done),
            ..Response::ok()
        }
    }

    /// `stop`, with `grace` or without (see `Op::Stop`).
    fn stop_with(self: &Arc<Self>, peer: unix::Peer, name: &str, grace: Option<u32>) -> Response {
        let Some(id) = seat::seat_id(name) else {
            return Response::err(ErrorKind::Refused, format!("bad seat name {name:?}"));
        };
        let Some(grace) = grace else {
            let r = self.stop(peer, name);
            if r.ok {
                self.stopping.lock().unwrap().remove(&id);
            }
            return r;
        };
        if !(1..=600).contains(&grace) {
            return Response::err(ErrorKind::Refused, "grace: 1 to 600 seconds");
        }
        {
            let seats = self.seats.lock().unwrap();
            match seats.get(&id) {
                None => return Response::err(ErrorKind::Refused, format!("no seat {name}")),
                Some(e) if peer.uid != 0 && peer.uid != e.spec.owner => {
                    return Response::err(
                        ErrorKind::Refused,
                        format!("seat {name} belongs to someone else"),
                    )
                }
                Some(Entry {
                    state: State::Starting,
                    ..
                }) => {
                    return Response::err(
                        ErrorKind::Refused,
                        format!("seat {name} is still starting"),
                    )
                }
                Some(_) => {}
            }
        }
        // nobody signed in there: nothing to save
        let Some(uid) = self.seat_user(&id) else {
            return self.stop(peer, name);
        };
        let until = crate::notices::now() + u64::from(grace);
        {
            let mut stopping = self.stopping.lock().unwrap();
            if let Some(u) = stopping.get(&id) {
                return Response {
                    until: Some(*u),
                    ..Response::ok()
                };
            }
            stopping.insert(id.clone(), until);
        }
        log(format!("stop {name} by uid {} in {grace} s", peer.uid));
        self.notify(
            uid,
            api::Notice {
                kind: "stopping".into(),
                seat: Some(name.to_string()),
                by: User::name_of(peer.uid),
                until: Some(until),
                ..Default::default()
            },
        );
        let d = Arc::downgrade(self);
        let name = name.to_string();
        thread::spawn(move || loop {
            thread::sleep(Duration::from_millis(500));
            let Some(d) = d.upgrade() else { return };
            if d.quitting.load(Ordering::SeqCst) {
                return;
            }
            // stopped now by someone meanwhile
            if !d.stopping.lock().unwrap().contains_key(&id) {
                return;
            }
            let signed_out = d.seat_user(&id) != Some(uid);
            if signed_out || crate::notices::now() >= until {
                let root = unix::Peer {
                    pid: 0,
                    uid: 0,
                    gid: 0,
                };
                let r = if d.seats.lock().unwrap().contains_key(&id) {
                    d.stop(root, &name)
                } else {
                    Response::ok()
                };
                d.stopping.lock().unwrap().remove(&id);
                log(format!(
                    "stop {name}: {}{}",
                    if signed_out {
                        "signed out"
                    } else {
                        "time is up"
                    },
                    r.error
                        .map(|e| format!(" ({})", e.message))
                        .unwrap_or_default()
                ));
                return;
            }
        });
        Response {
            until: Some(until),
            ..Response::ok()
        }
    }

    /// The uid of whoever is signed in at a seat (by id) now.
    fn seat_user(&self, id: &str) -> Option<u32> {
        let name = self.seats.lock().unwrap().get(id)?.user()?;
        User::by_name(&name).map(|u| u.uid)
    }

    /// The seat (by id) holding a claim, if any.
    fn holder_of(&self, c: &Claim) -> Option<String> {
        self.seats
            .lock()
            .unwrap()
            .values()
            .find(|e| e.spec.devices.contains(c))
            .map(|e| e.spec.name.clone())
    }

    /// What a device is called: as it says now, or as it was last seen.
    fn device_name(&self, c: &Claim) -> String {
        input::present(&self.cfg.host, c)
            .map(|d| d.name)
            .filter(|n| !n.is_empty())
            .or_else(|| {
                self.memory
                    .lock()
                    .unwrap()
                    .devices
                    .get(&device_string(c))
                    .map(|k| k.name.clone())
            })
            .unwrap_or_else(|| device_string(c))
    }

    /// Gives `uid` a notice, unless the admins turned notices off.
    fn notify(&self, uid: u32, n: api::Notice) {
        if self.memory.lock().unwrap().settings.notices {
            self.notices.add(uid, n);
        }
    }

    /// A drive can be unplugged: to whoever ejected it, and whose door it was.
    fn notify_unplug(&self, c: &Claim, by: u32, uid: u32) {
        let n = api::Notice {
            kind: "unplug".into(),
            device: Some(device_string(c)),
            name: self.device_name(c),
            ..Default::default()
        };
        if by != 0 {
            self.notify(by, n.clone());
        }
        if uid != by {
            self.notify(uid, n);
        }
    }

    /// A device moved from seat `before` (an id) to `to` (a name; absent: its owner's own).
    fn notify_moved(&self, device: &str, before: Option<String>, to: Option<&str>) {
        let Some(c) = parse_device(device) else {
            return;
        };
        let after = to.and_then(seat::seat_id);
        if before == after {
            return;
        }
        let name = self.device_name(&c);
        let short = |id: &str| id.trim_start_matches("seat-hyprseat-").to_string();
        for (id, kind) in [(before, "device-removed"), (after, "device-added")] {
            let Some(id) = id else { continue };
            if let Some(uid) = self.seat_user(&id) {
                self.notify(
                    uid,
                    api::Notice {
                        kind: kind.into(),
                        seat: Some(short(&id)),
                        device: Some(device_string(&c)),
                        name: name.clone(),
                        ..Default::default()
                    },
                );
            }
        }
    }

    /// A device is shared with seats: to whoever is signed in at each.
    fn notify_shared(&self, device: &str, with: &[String]) {
        let Some(c) = parse_device(device) else {
            return;
        };
        let name = self.device_name(&c);
        for w in with {
            let (seat, ro) = match w.strip_suffix(":ro") {
                Some(s) => (s, true),
                None => (w.as_str(), false),
            };
            let Some(id) = seat::seat_id(seat).filter(|_| seat != "seat0") else {
                continue;
            };
            if let Some(uid) = self.seat_user(&id) {
                self.notify(
                    uid,
                    api::Notice {
                        kind: "shared".into(),
                        seat: Some(seat.to_string()),
                        device: Some(device_string(&c)),
                        name: name.clone(),
                        readonly: Some(ro),
                        ..Default::default()
                    },
                );
            }
        }
    }

    fn stop(&self, peer: unix::Peer, name: &str) -> Response {
        let Some(id) = seat::seat_id(name) else {
            return Response::err(ErrorKind::Refused, format!("bad seat name {name:?}"));
        };
        let mut seats = self.seats.lock().unwrap();
        match seats.get(&id) {
            None => return Response::err(ErrorKind::Refused, format!("no seat {name}")),
            Some(e) if peer.uid != 0 && peer.uid != e.spec.owner => {
                return Response::err(
                    ErrorKind::Refused,
                    format!("seat {name} belongs to someone else"),
                );
            }
            Some(Entry {
                state: State::Starting,
                ..
            }) => {
                return Response::err(ErrorKind::Refused, format!("seat {name} is still starting"))
            }
            Some(Entry {
                state: State::Running { live, .. },
                spec,
            }) => {
                // first the seat says goodbye, then it ends
                let (live, outputs) = (Arc::clone(live), spec.outputs.clone());
                drop(seats);
                self.bye(name, &live, &outputs);
                seats = self.seats.lock().unwrap();
                if let Some(Entry {
                    state: State::Running { stop, .. },
                    ..
                }) = seats.get(&id)
                {
                    let _ = write_byte(stop);
                }
            }
        }
        while seats.contains_key(&id) {
            seats = self.gone.wait(seats).unwrap();
        }
        Response::ok()
    }
}

/// What `uid` has open on a claim's drives, as the API says it.
fn open_files(st: &storage::Storage, c: &Claim, uid: u32) -> Vec<api::OpenFile> {
    st.open_files(std::slice::from_ref(c), uid)
        .into_iter()
        .map(|o| api::OpenFile {
            program: o.program,
            pid: o.pid,
            path: o.path,
        })
        .collect()
}

/// Hands a request to a seat's thread and waits for its answer.
fn ask(live: &Live, control: &OwnedFd, req: seat::Request) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    live.requests.lock().unwrap().push((req, tx));
    write_byte(control).map_err(|e| format!("the seat: {e}"))?;
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(r) => r,
        Err(mpsc::RecvTimeoutError::Timeout) => Err("the seat did not answer within 60 s".into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("the seat ended".into()),
    }
}

fn setfacl(args: &[&str], path: &std::path::Path) {
    let _ = std::process::Command::new(SETFACL)
        .args(args)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn write_byte(fd: &OwnedFd) -> io::Result<()> {
    // SAFETY: writing one byte from a live buffer to our own pipe.
    if unsafe { libc::write(fd.as_raw_fd(), b"x".as_ptr().cast(), 1) } == 1 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Defaults for the real system: the helper is installed next to the daemon.
pub fn default_config() -> Config {
    let here = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/opt/hyprseat/bin"));
    Config {
        host: input::Host::real(),
        hyprland: PathBuf::from("/opt/hyprseat/bin/Hyprland"),
        run_dir: PathBuf::from("/run/hyprseat"),
        session_helper: here.join("hyprseat-session"),
        pam_confdir: None,
        greeter: PathBuf::from("/usr/bin/sddm-greeter-qt6"),
        sddm: crate::greeter::SddmConfig::system(),
        polkit_rules: Some(PathBuf::from(crate::polkit::PATH)),
        bus_policy: Some(PathBuf::from(crate::dbus::PATH)),
        audio: None,
        storage: None,
        setups: Some(PathBuf::from(setups::PATH)),
        memory: Some(PathBuf::from(crate::memory::PATH)),
        overlay: here.join("hyprseat-overlay"),
        panel: Some(here.join("hyprseat-app")).filter(|p| p.exists()),
        login_screen: Some(crate::greeter::LoginScreen {
            dropin: PathBuf::from(crate::greeter::LoginScreen::DROPIN),
            user: "sddm".into(),
            compositor: here.join("hyprseat-login-compositor"),
        }),
    }
}

/// How long the computer has slept since it booted: what CLOCK_BOOTTIME counts and
/// CLOCK_MONOTONIC does not.
fn slept_so_far() -> Duration {
    let read = |clock| {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: a valid timespec to fill.
        unsafe { libc::clock_gettime(clock, &mut t) };
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    };
    read(libc::CLOCK_BOOTTIME).saturating_sub(read(libc::CLOCK_MONOTONIC))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat(name: &str, user: &str, state: &str) -> SeatStatus {
        SeatStatus {
            seat: name.into(),
            user: user.into(),
            outputs: vec![format!("{name}-screen")],
            devices: vec![format!("{name}-mouse")],
            state: state.into(),
            pid: Some(42),
            number: 2,
            colour: 3,
            stopping: Some(1),
            hidden: false,
        }
    }

    fn device(id: &str, seat: Option<&str>, shared: &[&str]) -> Device {
        Device {
            id: id.into(),
            name: id.into(),
            removable: "removable".into(),
            selectable: true,
            last: None,
            hub: false,
            seat: seat.map(String::from),
            shared: shared.iter().map(|s| s.to_string()).collect(),
            kinds: vec!["pointer".into()],
            present: true,
            about: None,
            peer: None,
        }
    }

    fn output(name: &str, seat: Option<&str>) -> api::Output {
        api::Output {
            name: name.into(),
            card: "card0".into(),
            connected: true,
            enabled: true,
            maker: String::new(),
            model: String::new(),
            mode: None,
            seat: seat.map(String::from),
            size_mm: None,
        }
    }

    #[test]
    fn of_the_other_seats_only_name_number_colour_and_state_are_told() {
        let mut seats = vec![
            seat("tv", "ada", "running"),
            seat("desk", "bob", "running"),
            seat("door", "-", "greeter"),
        ];
        hide_others(&mut seats, &["tv".to_string()]);
        assert_eq!(
            seats[0],
            seat("tv", "ada", "running"),
            "one's own seat, as it is"
        );
        assert_eq!(
            seats[1],
            SeatStatus {
                seat: "desk".into(),
                user: String::new(),
                outputs: vec![],
                devices: vec![],
                state: "running".into(),
                pid: None,
                number: 2,
                colour: 3,
                stopping: None,
                hidden: true,
            }
        );
        // nobody in it: the state says so, the user is as empty as anyone's
        assert_eq!(
            (seats[2].user.as_str(), seats[2].state.as_str()),
            ("", "greeter")
        );
        assert!(seats[2].hidden);
        // in no seat: every one hidden
        let mut seats = vec![seat("tv", "ada", "running")];
        hide_others(&mut seats, &[]);
        assert!(seats[0].hidden && seats[0].user.is_empty());
    }

    #[test]
    fn the_other_seats_devices_and_screens_are_not_listed() {
        let mine = ["tv".to_string()];
        let seen = devices_seen_by(
            vec![
                // theirs: as it is, who else has it included
                device("mine", Some("tv"), &["desk"]),
                // another seat's
                device("desks", Some("desk"), &[]),
                // another seat's, shared with theirs: what is shared said of theirs only
                device("lent", Some("desk"), &["tv:ro", "door"]),
                // nobody's: shared with the main seat and another
                device("free", None, &["seat0", "door"]),
                // another seat's, unplugged
                Device {
                    present: false,
                    ..device("gone", Some("door"), &[])
                },
            ],
            &mine,
        );
        let ids: Vec<(&str, Vec<&str>)> = seen
            .iter()
            .map(|d| (d.id.as_str(), d.shared.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(
            ids,
            [
                ("mine", vec!["desk"]),
                ("lent", vec!["tv:ro"]),
                ("free", vec!["seat0"])
            ]
        );
        let names: Vec<String> = outputs_seen_by(
            vec![
                output("HDMI-A-1", Some("tv")),
                output("DP-1", Some("desk")),
                output("eDP-1", None),
            ],
            &mine,
        )
        .into_iter()
        .map(|o| o.name)
        .collect();
        assert_eq!(names, ["HDMI-A-1", "eDP-1"]);
    }
}
