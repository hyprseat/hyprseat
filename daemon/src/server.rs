//! The daemon: recovery at startup, the API socket, one thread per client and per seat.

use crate::adapters::Adapters;
use crate::api::{self, Device, ErrorKind, Op, Request, Response, SeatStatus};
use crate::broker;
use crate::events::Events;
use crate::guard;
use crate::handover::{self, Handover, SeatRecord};
use crate::identify;
use crate::input::{self, Claim};
use crate::outputs;
use crate::paired::{Known, Paired, Pairings};
use crate::policy::{Policy, Role};
use crate::provider::Providers;
use crate::seat::{self, Config, Live, Seat, Spec, User};
use crate::setups;
use crate::show;
use crate::storage;
use crate::unix;
use crate::volumes;
use std::collections::{btree_map, BTreeMap, BTreeSet};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, Instant};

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

/// Somebody's passphrase being tried (`unlock`): one at a time for each, for it takes the memory and
/// the time that the stick asks for.
struct Trying<'a>(&'a Mutex<BTreeSet<u32>>, u32);

impl<'a> Trying<'a> {
    /// None: one of theirs is being tried.
    fn start(now: &'a Mutex<BTreeSet<u32>>, uid: u32) -> Option<Self> {
        let first = now.lock().unwrap().insert(uid);
        first.then(|| Trying(now, uid))
    }
}

impl Drop for Trying<'_> {
    fn drop(&mut self) {
        self.0.lock().unwrap().remove(&self.1);
    }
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

    fn account(&self, user: &str) -> Result<User, String> {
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
        Ok(u)
    }

    fn claim(&self, user: &str) -> Result<(), String> {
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
                Ok(())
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
    /// The system bus has not read its policy as it is now, as far as this daemon knows: until it
    /// has answered a reload (`keep_off`).
    bus_behind: AtomicBool,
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
    /// Who `keep_off` last wrote in the system's rules; None until it has.
    limited: Mutex<Option<Vec<String>>>,
    /// Whose passphrase is being tried (`Trying`).
    trying: Mutex<BTreeSet<u32>>,
    /// Connections being served now (`Place`).
    clients: Mutex<Clients>,
    /// The admins' accounts, looked up beforehand: the thread that listens does not wait for them.
    admins: Mutex<BTreeSet<u32>>,
    /// Setups that start by themselves, since when: one that is no longer here stops trying.
    starting: Mutex<BTreeMap<String, Instant>>,
    /// The seat panels started: by seat, in which desktop (`Live::pid`, which its user cannot change).
    panels: Mutex<BTreeMap<String, u32>>,
    /// The desktops whose layout is followed (`sync_layouts`): by seat name, which desktop.
    following: Mutex<BTreeMap<String, String>>,
    /// What is remembered between runs (`memory`): written to `cfg.memory` on each change.
    memory: Mutex<crate::memory::Memory>,
    /// The Bluetooth devices paired with this computer (`cfg.bluetooth`).
    pairings: Pairings,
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
    /// "on", or why the seats are not kept from the other screens' pictures.
    guard: OnceLock<String>,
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

/// Connections to the API at the same time: for each user, for each admin, and for those who are not
/// admins together. Each is a thread and a descriptor of the service's, and anyone may open them.
const CLIENTS: usize = 64;
const CLIENTS_OF_AN_ADMIN: usize = 512;
const CLIENTS_OF_OTHERS: usize = 1024;
/// Screens whose place on a seat's desktop is kept (`layout`): many more than one ever has.
const MOST_PLACES: usize = 32;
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

/// `device`, as a setup names it, by the name that a seat or a share has it by now (`names`:
/// `Daemon::other_names`): only so are the two compared.
fn name_as_held(device: &mut String, names: &[(Claim, Claim)]) {
    let c = parse_device(device);
    if let Some((_, held)) = names.iter().find(|(n, _)| c.as_ref() == Some(n)) {
        *device = device_string(held);
    }
}

/// A setup with all it names as `name_as_held` has it.
fn as_held(setup: &api::Setup, names: &[(Claim, Claim)]) -> api::Setup {
    let mut setup = setup.clone();
    let devices = setup.seats.iter_mut().flat_map(|s| &mut s.devices);
    for d in devices.chain(setup.shares.iter_mut().map(|s| &mut s.device)) {
        name_as_held(d, names);
    }
    setup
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
/// not the other seats' devices, nor the paired Bluetooth ones that are off and no seat's.
fn devices_seen_by(list: Vec<Device>, mine: &[String]) -> Vec<Device> {
    let ours = |s: &str| mine.iter().any(|m| m == s.trim_end_matches(":ro"));
    list.into_iter()
        .filter_map(|mut d| {
            if d.seat.as_deref().is_some_and(ours) {
                return Some(d);
            }
            // paired with the computer, off, nobody's: for the admins to give
            if !d.present && d.seat.is_none() {
                return None;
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

/// The paired Bluetooth keyboards and mice that `listed` has not (connected, or a seat's): they are
/// off, and nobody's. An admin may give one to a seat, as a USB device not plugged in: its rules
/// wait for it. Not the last of the main seat (`main`: `Daemon::main_inputs`).
fn paired_off(
    paired: Vec<Paired>,
    listed: &[Device],
    shares: &[Share],
    main: &[input::MainInput],
) -> Vec<Device> {
    paired
        .into_iter()
        .map(|p| (device_string(&p.claim), p))
        .filter(|(id, _)| !listed.iter().any(|d| d.id == *id))
        .map(|(id, p)| {
            let last = input::main_loses(main, std::slice::from_ref(&p.claim));
            Device {
                id,
                name: p.name,
                removable: "removable".into(),
                selectable: last.is_none(),
                last: last.map(String::from),
                hub: false,
                seat: None,
                shared: shares
                    .iter()
                    .find(|sh| sh.claim == p.claim)
                    .map(Share::describe)
                    .unwrap_or_default(),
                kinds: p.kinds,
                present: false,
                unpaired: false,
                about: None,
                peer: None,
                claim: None,
                disks: Vec::new(),
            }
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

/// Who has connections to the API.
#[derive(Default)]
struct Clients {
    /// How many each user has, and whether the log has said that they get no more.
    of: BTreeMap<u32, (usize, bool)>,
    /// It has said so of all who are not admins together.
    full: bool,
}

/// A connection's place among those served at the same time: free again when it ends.
struct Place {
    d: Arc<Daemon>,
    uid: u32,
}

impl Place {
    /// Err: why there is none, for whoever asked.
    fn take(d: &Arc<Daemon>, uid: u32) -> Result<Place, &'static str> {
        let admins = d.admins.lock().unwrap();
        let admin = |uid: u32| uid == 0 || admins.contains(&uid);
        let mut clients = d.clients.lock().unwrap();
        let Clients { of, full } = &mut *clients;
        let others = of.iter().filter(|(u, _)| !admin(**u));
        let others: usize = others.map(|(_, (n, _))| n).sum();
        let most = if admin(uid) {
            CLIENTS_OF_AN_ADMIN
        } else {
            CLIENTS
        };
        if let Some((n, said)) = of.get_mut(&uid).filter(|(n, _)| *n >= most) {
            if !std::mem::replace(said, true) {
                log(format!("uid {uid} has {n} connections: no more for now"));
            }
            return Err("you have too many connections to the service: close some first");
        }
        if !admin(uid) && others >= CLIENTS_OF_OTHERS {
            // not the doing of whoever comes now
            if !std::mem::replace(full, true) {
                log(format!(
                    "{others} connections of those who are not admins: no more for now"
                ));
            }
            return Err("the service has too many connections: try again later");
        }
        // it is news again once there has been room for a while
        *full &= others >= CLIENTS_OF_OTHERS / 2;
        of.entry(uid).or_default().0 += 1;
        Ok(Place {
            d: Arc::clone(d),
            uid,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut clients = self.d.clients.lock().unwrap();
        if let btree_map::Entry::Occupied(mut e) = clients.of.entry(self.uid) {
            e.get_mut().0 -= 1;
            if e.get().0 == 0 {
                e.remove();
            }
        }
    }
}

pub(crate) fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: fds has room for both ends.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: new descriptors, ours.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

impl Daemon {
    pub fn new(cfg: Config, policy: Policy, policy_path: Option<PathBuf>) -> Arc<Self> {
        let adapters = match &cfg.bluetooth_adapters {
            Some(a) => Adapters::fixed(a.iter().cloned()),
            None => Adapters::kernel(cfg.host.sys.clone()),
        };
        let pairings = Pairings::new(cfg.bluetooth.clone(), adapters);
        Self::with(cfg, policy, policy_path, pairings)
    }

    fn with(
        mut cfg: Config,
        policy: Policy,
        policy_path: Option<PathBuf>,
        pairings: Pairings,
    ) -> Arc<Self> {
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
        Self::remembering(memory, cfg, policy, policy_path, pairings)
    }

    fn remembering(
        mut memory: crate::memory::Memory,
        mut cfg: Config,
        policy: Policy,
        policy_path: Option<PathBuf>,
        pairings: Pairings,
    ) -> Arc<Self> {
        // root's by hand: a change needs a restart
        cfg.host.allow_ports = policy.allow_ports.clone();
        cfg.host.halves = input::Halves::new(&memory.halves);
        let notices = crate::notices::Notices::with(std::mem::take(&mut memory.notices));
        let d = Arc::new(Daemon {
            cfg,
            policy: RwLock::new(policy),
            policy_path,
            bus_behind: AtomicBool::new(true),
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
            starting: Mutex::new(BTreeMap::new()),
            limited: Mutex::new(None),
            trying: Mutex::default(),
            clients: Mutex::default(),
            admins: Mutex::new(BTreeSet::new()),
            panels: Mutex::new(BTreeMap::new()),
            following: Mutex::new(BTreeMap::new()),
            memory: Mutex::new(memory),
            pairings,
            notices,
            stopping: Mutex::new(BTreeMap::new()),
            ejecting: Mutex::new(BTreeSet::new()),
            unresponsive: Mutex::new(BTreeSet::new()),
            keeping: handover::available(),
            kept: Mutex::new(BTreeMap::new()),
            handing_over: AtomicBool::new(false),
            guard: OnceLock::new(),
        });
        if let Some(why) = handover::unavailable() {
            log(why);
        }
        if let Some(path) = &d.cfg.setups {
            let loaded = setups::load(path).map_err(|e| e.to_string());
            if let Err(e) = &loaded {
                log(format!("setups: {e}; none can be saved until it is fixed"));
            }
            *d.setups.lock().unwrap() = loaded;
        }
        Self::watch(Arc::downgrade(&d));
        if let Some(st) = &d.cfg.storage {
            Self::watch_cards(Arc::downgrade(st));
        }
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
            let mut screens: Option<Vec<outputs::Connector>> = None;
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
                let now = outputs::list(&d.cfg.host);
                if (screens.as_ref()).is_some_and(|was| more_screens(was, &now, &d.held_outputs()))
                {
                    d.wake_all();
                }
                screens = Some(now);
                // not while a device moves: the move holds what it replugs
                if let Ok(one) = d.assigning.try_lock() {
                    d.align_shares(&one);
                    d.sync_storage(&one);
                    d.sync_shared();
                }
                d.setups_on_outputs();
                d.sync_seated();
                d.sync_panels();
                d.sync_layouts();
                d.sync_splash();
                drop(d);
                thread::sleep(Duration::from_secs(2));
            }
        });
    }

    /// Looks every 2 s at the cards that are mounted, and at once when the kernel tells that one was
    /// changed (somebody else opened its disk: see `volumes::Held`). On its own, as the rest of the
    /// daemon may be waiting for something. Ends with the storage.
    fn watch_cards(st: std::sync::Weak<storage::Storage>) {
        thread::spawn(move || {
            let events = unix::kernel_monitor()
                .inspect_err(|e| log(format!("the kernel's events: {e}")))
                .ok();
            let mut next = Duration::from_secs(2);
            loop {
                unix::sleep_or_card(events.as_ref(), next);
                let Some(st) = st.upgrade() else { return };
                next = st.look_at_cards();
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
        self.events.update("media", &self.media_and_whose(root));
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
                broker.bridge(&format!("share-{uid}"), *uid, broker::SHARED, eps);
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
                if still {
                    // a drive on the same hub is being formatted: at a later round, as it was not
                    // recorded that they lost it
                    if self.not_formatting(claim).is_err() {
                        continue;
                    }
                    if !replug.contains(claim) {
                        replug.push(claim.clone());
                    }
                }
            }
            granted.insert(path.clone(), (*id, users.clone()));
        }
        drop(granted);
        for c in replug {
            log(format!(
                "{c}: replugged, someone it is no longer shared with held it"
            ));
            // (a drive it also is, or that is on the same hub)
            let _hold = self
                .cfg
                .storage
                .as_ref()
                .map(|s| s.hold(std::slice::from_ref(&c)));
            if let Err(e) = input::replug(host, &c) {
                log(format!("{c}: {e}"));
            }
        }
    }

    /// The rules of what is shared, in line with the shares, as each seat's are with its devices
    /// (`Seat::reconcile`): a hub that was off as it was shared has two halves once it is there.
    fn align_shares(&self, _assigning: &MutexGuard<()>) {
        let shares = self.shares.lock().unwrap().clone();
        let claims: Vec<Claim> = shares.into_iter().map(|s| s.claim).collect();
        if claims.is_empty() {
            return;
        }
        let hold = |moving: &[Claim]| self.cfg.storage.as_ref().map(|s| s.hold(moving));
        if let Err(e) = input::align(&self.cfg.host, SHARED, &claims, SHARED_USER, hold) {
            log(format!("shared devices: {e}"));
        }
    }

    /// Opens and closes sticks as the seats and the shares are now. One at a time (`assigning`): the
    /// one that looked first would undo what the other has just opened.
    fn sync_storage(&self, _assigning: &MutexGuard<()>) {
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
        self.look_up_admins(&self.policy.read().unwrap());
        let mut failing = None;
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
                    failing = None;
                    self.admit(client);
                }
                Err(e) => {
                    // no descriptors left, most of all: who asks is still there the next moment
                    if failing != e.raw_os_error() {
                        log(format!("accept: {e}"));
                        failing = e.raw_os_error();
                    }
                    thread::sleep(Duration::from_millis(200));
                }
            }
        }
        self.stop_all();
        // the seats handed over go on, and the guard with them
        if !self.handing_over.load(Ordering::SeqCst) && !guard::leave() {
            log("a program left behind at a seat still has its screens' lease: the guard stays, in systemd's store");
        }
    }

    fn look_up_admins(&self, policy: &Policy) {
        let uids = policy.admins.iter().filter_map(|n| User::by_name(n));
        *self.admins.lock().unwrap() = uids.map(|u| u.uid).collect();
    }

    /// Serves a connection on a thread of its own, unless its user has too many.
    fn admit(self: &Arc<Self>, sock: OwnedFd) {
        let Ok(peer) = unix::peer(&sock) else { return };
        let place = match Place::take(self, peer.uid) {
            Ok(place) => place,
            Err(why) => {
                // the answer to whatever they ask (`unix::ask`): it waits for them
                let no = serde_json::to_vec(&Response::err(ErrorKind::Refused, why));
                let _ = unix::send(&sock, &no.unwrap_or_default(), &[]);
                return;
            }
        };
        let served = thread::Builder::new().spawn(move || {
            let d = Arc::clone(&place.d);
            d.client(sock, peer);
        });
        if let Err(e) = served {
            log(format!("a connection of uid {}: {e}", peer.uid));
        }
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
        if let Some(st) = &self.cfg.storage {
            st.last_formats();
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
        // the tools end with us, and a drive half formatted is no use to anyone
        if let Some(st) = &self.cfg.storage {
            st.wait_formatted(None);
        }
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

    fn client(self: Arc<Self>, sock: OwnedFd, peer: unix::Peer) {
        // an account of this computer's: a user has thousands of others in their containers
        if peer.uid != 0 && User::name_of(peer.uid).is_none() {
            return;
        }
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
                    match self.events.room(peer.uid, self.sees_all(peer)) {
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
                            | Op::SetupApply { plan: true, .. }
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
                if let Err(m) = self.events.add(sock, peer.uid, self.sees_all(peer)) {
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
        } else if peer.uid == 0 {
            // (what root asks and gets here is a start, or a setup to keep: both are for their owner)
            Err(
                "root is not an admin: a seat starts for who has a desktop here, ask without sudo"
                    .into(),
            )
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
            broker.bridge(&format!("admin-{uid}"), *uid, broker::ADMINS, &sinks);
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

    /// The outputs the seats have.
    fn held_outputs(&self) -> BTreeSet<String> {
        let seats = self.seats.lock().unwrap();
        seats
            .values()
            .flat_map(|e| e.spec.outputs.clone())
            .collect()
    }

    /// Every running seat's compositor restores its outputs (`seat::Seat::resumed`).
    fn resume_seats(&self) {
        for e in self.seats.lock().unwrap().values() {
            if let State::Running { wake, live, .. } = &e.state {
                live.resumed.store(true, Ordering::SeqCst);
                let _ = write_byte(wake);
            }
        }
    }

    /// Whether there is a guard (`guard::start`): from now on it is heard. Without one the seats
    /// work all the same, and `hello` says why there is none.
    pub fn guarded(self: &Arc<Self>, there: Result<(), String>) {
        let d = Arc::downgrade(self);
        let hear = move |p| {
            if let Some(d) = d.upgrade() {
                d.peeked(p);
            }
        };
        let on = there.and_then(|()| guard::listen(hear).map_err(|e| e.to_string()));
        if let Err(why) = &on {
            log(format!(
                "a program at a seat could read the other screens' pictures: no guard: {why}"
            ));
        }
        let _ = self.guard.set(on.err().unwrap_or_else(|| "on".into()));
    }

    /// A program at a seat went for a picture that is not its own. The guard killed it, and its seat
    /// ends the desktop it was part of; the admin whose seat it is hears of it.
    fn peeked(&self, p: guard::Peek) {
        let user = p.whose.as_ref().and_then(|w| w.user.clone());
        let who = User::name_of(p.uid).or(user);
        let who = who.unwrap_or_else(|| p.uid.to_string());
        let seat = p.whose.as_ref().map_or("a seat", |w| &w.seat);
        log(format!(
            "{seat}: a program of {who}'s (pid {}) went for another screen's picture: it was killed, {}",
            p.pid,
            match (p.ends, &p.whose) {
                (true, _) => "and the desktop there ends",
                (false, Some(_)) => "and the desktop it was part of is over",
                (false, None) => "left behind there by a desktop that ended before this service started",
            }
        ));
        let Some(whose) = p.whose else { return };
        // whatever the settings say of the seats' notices
        self.notices.add(
            whose.owner,
            api::Notice {
                kind: crate::notices::PEEKED.into(),
                seat: Some(whose.seat.trim_start_matches("seat-hyprseat-").to_string()),
                by: Some(who),
                ..Default::default()
            },
        );
        // also for the next daemon: an admin who is away may be back only then
        self.remember(|_| ((), true));
    }

    /// Tells the seats of `uid` waiting for their output that a provider is there.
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
                login_screen_problem: (self.cfg.login_screen.as_ref())
                    .filter(|l| l.is_on())
                    .and_then(|l| l.problem()),
                updated: unix::program_replaced(Path::new("/proc"), std::process::id()),
                guard: self.guard.get().cloned(),
                unprotected: self.unprotected(peer),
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
            Op::SetupApply { name, grace, plan } => {
                self.setup_apply(peer, &name, grace.unwrap_or(api::GRACE), plan)
            }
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
            } => self.start(peer, &seat, user.as_deref(), &outputs, &devices, false),
            Op::Stop { seat, grace } => self.stop_with(peer, &seat, grace),
            Op::Assign { device, seat } => match self.move_device(peer, &device, seat.as_deref()) {
                Ok(()) => Response::ok(),
                Err((kind, m)) => Response::err(kind, m),
            },
            Op::Share { device, with } => match self.share(peer, &device, &with, false) {
                Ok(()) => {
                    {
                        let one = self.assigning.lock().unwrap();
                        self.sync_storage(&one);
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
            Op::Format {
                device,
                fs,
                label,
                disk,
            } => self.format(peer, &device, fs.as_deref(), label.as_deref(), disk),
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
            self.keep_routes();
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

    /// Shares `device` with `with` (see `Op::Share`); an empty `with` ends its share. `by_itself`:
    /// as `known` has it.
    fn share(
        &self,
        peer: unix::Peer,
        device: &str,
        with: &[String],
        by_itself: bool,
    ) -> Result<(), (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        let failed = |m: String| (ErrorKind::Failed, m);
        if peer.uid != 0 {
            self.is_admin(peer).map_err(refused)?;
        }
        let id = parse_device(device).ok_or_else(|| refused(format!("bad device {device:?}")))?;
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
        let known = self.known(by_itself);
        let _one = self.assigning.lock().unwrap();
        let id = self.as_claimed(id);
        self.not_formatting(&id).map_err(refused)?;
        let host = &self.cfg.host;
        // judged to be shared, not to be shared with others or no more: a hub that was off then may
        // have turned out to have a half built in
        if !self.shares.lock().unwrap().iter().any(|s| s.claim == id) {
            input::resolve_claim(host, &id).map_err(|e| refused(e.to_string()))?;
        }
        let overlap = |a: &Claim, b: &Claim| {
            let (a, b) = (input::with_peer(host, a), input::with_peer(host, b));
            a.iter().any(|x| b.iter().any(|y| x.overlaps(y)))
        };
        let mut shares = self.shares.lock().unwrap();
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
            // its keyboard and mouse, if it has them, are nobody's while it is shared: they leave
            // the main seat even when it is one of those it is shared with
            if !targets.is_empty() {
                self.spare_main(&shares, &seats, std::slice::from_ref(&id), known.as_ref())
                    .map_err(refused)?;
            }
        }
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
        let free = |seats: &BTreeMap<String, Entry>| {
            let other = seats.values().find_map(|e| {
                let mut devices = e.spec.devices.iter();
                let c = devices.find(|c| **c != id && overlap(c, &id))?;
                Some((c.clone(), e.spec.name.clone()))
            });
            other.map_or(Ok(()), |(c, e)| {
                Err(refused(format!(
                    "{id} overlaps {c} of seat {e}: unassign it first"
                )))
            })
        };
        // a seat's device leaves it first
        let held = {
            let seats = self.seats.lock().unwrap();
            free(&seats)?;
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
            // it can take the seat long: what is shared is there to read meanwhile, and does not
            // change (`assigning`)
            drop(shares);
            ask(live, control, seat::Request::GiveBack(id.clone()))
                .map_err(|m| failed(format!("taking it off {k}: {m}")))?;
            shares = self.shares.lock().unwrap();
            let mut seats = self.seats.lock().unwrap();
            if let Some(e) = seats.get_mut(k) {
                e.spec.devices.retain(|d| *d != id);
            }
            // that seat ended, and another one started with it
            free(&seats)?;
            if seats.values().any(|e| e.spec.devices.contains(&id)) {
                return Err(refused(format!("{id} belongs to another seat now")));
            }
        }
        // from now on it is shared, though not moved yet: no seat starts with it
        let sh = Share {
            claim: id.clone(),
            owner: peer.uid,
            with: targets,
        };
        let how = sh.describe().join(" ");
        shares.push(sh);
        let all: Vec<Claim> = shares.iter().map(|s| s.claim.clone()).collect();
        drop(shares);
        let _hold = self
            .cfg
            .storage
            .as_ref()
            .map(|s| s.hold(std::slice::from_ref(&id)));
        let r = if all.len() == 1 {
            input::isolate(host, SHARED, &all, SHARED_USER)
        } else {
            input::take(host, SHARED, &all, &id, SHARED_USER)
        };
        if let Err(e) = r {
            self.shares.lock().unwrap().retain(|s| s.claim != id);
            return Err(failed(format!("{e} (it is back with its owner)")));
        }
        log(format!("share {id}: {how} (by uid {})", peer.uid));
        Ok(())
    }

    /// The other names of what seats and shares have, each with the one they have it by: a hub's other
    /// half, a connector's other port. They are one box, and the half that is there now need not be the
    /// one it was claimed by.
    fn other_names(&self) -> Vec<(Claim, Claim)> {
        let shares = self.shares.lock().unwrap().clone();
        let mut claims: Vec<Claim> = shares.into_iter().map(|s| s.claim).collect();
        let seats = self.seats.lock().unwrap();
        claims.extend(seats.values().flat_map(|e| e.spec.devices.clone()));
        drop(seats);
        let others = |c: Claim| {
            let names = input::whole(&self.cfg.host, &c).into_iter().skip(1);
            names.map(move |n| (n, c.clone()))
        };
        claims.into_iter().flat_map(others).collect()
    }

    /// `id`, or what a seat or a share has the same box by (`other_names`).
    fn as_claimed(&self, id: Claim) -> Claim {
        let mut names = self.other_names().into_iter();
        names.find(|(n, _)| *n == id).map_or(id, |(_, held)| held)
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
            let one = self.assigning.lock().unwrap();
            self.sync_storage(&one);
        }
        let devs: Vec<String> = storage::claim_filesystems(&self.cfg.host, &id)
            .iter()
            .map(|f| f.dev.display().to_string())
            .collect();
        let (mine, closed): (Vec<_>, Vec<_>) = self
            .media(peer)
            .into_iter()
            .filter(|m| devs.contains(&m.dev))
            .partition(|m| !m.doors.is_empty());
        if mine.is_empty() {
            let why = (closed.iter()).find_map(|m| m.problem.as_deref());
            return Response::err(
                ErrorKind::Refused,
                why.map_or("it is not yours to use any more", api::problem_line),
            );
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
            let why = match e.kind() {
                io::ErrorKind::ResourceBusy => e.to_string(),
                _ => format!("{}: {e}", self.cfg.overlay.display()),
            };
            (ErrorKind::Failed, why)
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
            if panels.get(&seat) == Some(&helper) {
                continue;
            }
            let Some(s) = show::session_of(Path::new("/proc"), Path::new("/run/user"), helper)
            else {
                continue;
            };
            if s.uid != uid {
                continue;
            }
            match show::start_panel(app, &s, &seat) {
                Ok(()) => {
                    log(format!("{seat}: panel started for {uid}"));
                    panels.insert(seat, helper);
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
            thread::spawn(move || Self::follow(d, &seat, &desk));
        }
    }

    fn follow(d: std::sync::Weak<Daemon>, seat: &str, desk: &crate::layout::Instance) {
        let id = desk.id();
        // its events first, then the layout: a screen that comes meanwhile is not missed
        if let Ok(lines) = desk.events() {
            if let Some(d) = d.upgrade() {
                d.put_layout(seat, false);
                d.put_keyboard(seat);
            }
            for line in lines {
                let Some(d) = d.upgrade() else { return };
                // someone else signed in there since: what is left of the one before
                if d.following.lock().unwrap().get(seat) != Some(&id) {
                    return;
                }
                let Some(line) = line.filter(|l| crate::layout::wants(l)) else {
                    continue;
                };
                d.put_layout(seat, false);
                // a reload drops it
                if line.starts_with("configreloaded") {
                    d.put_keyboard(seat);
                }
            }
        }
        // ended, or not answering yet: the next round looks again
        if let Some(d) = d.upgrade() {
            let mut following = d.following.lock().unwrap();
            if following.get(seat) == Some(&id) {
                following.remove(seat);
            }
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
        if let Err(m) = self.may_arrange(peer, seat) {
            return refused(m);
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
                    let kept = self.remember(|m| {
                        let l = m.layouts.entry(seat.to_string()).or_default();
                        if l.len() >= MOST_PLACES && !l.contains_key(output) {
                            return (false, false);
                        }
                        let same = l.get(output) == Some(&p);
                        l.insert(output.to_string(), p);
                        (true, !same)
                    });
                    if !kept {
                        return refused(format!(
                            "{seat} has the places of {MOST_PLACES} screens already: forget one first"
                        ));
                    }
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
        // whose each device is: what seats hold, and what is shared
        let claimed = || {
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
            (by_seat, self.shares.lock().unwrap().clone())
        };
        let free = || {
            let (by_seat, shares) = claimed();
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
            Ok(input::list(host)?
                .into_iter()
                // a hub's own nodes include what is plugged into it: those are listed by themselves
                .filter(|d| !d.hub)
                .filter(|d| !exclude.iter().any(|c| c.holds(d)))
                .filter(|d| held || !taken.iter().any(|c| c.holds(d)))
                .filter(|d| input::resolve_claim(host, &Claim::device(&d.id)).is_ok())
                .filter(keeps_main)
                .collect())
        };
        // a seat's devices are its compositor's alone: they are seen through what it has
        let given = || {
            let seats = self.seats.lock().unwrap();
            seats
                .values()
                .filter_map(|e| match &e.state {
                    State::Running { live, .. } => Some(live.inputs.lock().unwrap().clone()),
                    State::Starting => None,
                })
                .flatten()
                .collect()
        };
        let given = held.then_some(&given as &dyn Fn() -> _);
        let wait = Duration::from_secs(seconds.into());
        let found = identify::first_used(host, free, given, wait)
            .map_err(|e| (ErrorKind::Failed, e.to_string()))?;
        let (by_seat, shares) = claimed();
        Ok(found.map(|(d, kind)| {
            let device = device_string(&Claim::device(&d.id));
            log(format!("identify for uid {}: {device} ({kind})", peer.uid));
            api::Identified {
                seat: by_seat
                    .iter()
                    .find(|(c, _)| input::holds_now(host, c, &d))
                    .map(|(_, s)| s.clone()),
                shared: shares
                    .iter()
                    .find(|sh| input::holds_now(host, &sh.claim, &d))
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
        let (running, names) = (self.running_seats(), self.other_names());
        match &*self.setups.lock().unwrap() {
            Ok(list) => {
                let held: Vec<api::Setup> = list.iter().map(|s| as_held(s, &names)).collect();
                Response {
                    current: setups::current(&held, &running).map(|s| s.name.clone()),
                    setups: Some(list.clone()),
                    ..Response::ok()
                }
            }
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
        // one that starts by itself just now, and is not what it was, does no longer
        let same = |n: &String| new.iter().any(|s| s.name == *n && list.contains(s));
        self.starting.lock().unwrap().retain(|n, _| same(n));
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
        if peer.uid != 0 {
            if let Err(m) = self.is_admin(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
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
        let running = self.running_seats();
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
            // named must be in it; a seat may also be one that runs now, and joins it
            let check = |what: &str, have: Vec<&String>, want: &Option<Vec<String>>| match want
                .iter()
                .flatten()
                .find(|w| !have.contains(w))
            {
                Some(w) => Err(format!("{w} is not a {what} of setup {name:?}")),
                None => Ok(()),
            };
            check(
                "seat",
                s.seats.iter().chain(&running).map(|x| &x.seat).collect(),
                &seats,
            )?;
            check(
                "share",
                s.shares.iter().map(|x| &x.device).collect(),
                &shares,
            )?;
            check("audio", s.audio.iter().map(|x| &x.output).collect(), &audio)?;
            if let Some(k) = &seats {
                s.seats = setups::edited(&s.seats, k, &running);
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
            let id = parse_device(d).map(|c| self.as_claimed(c));
            let found = live_shares.iter().find(|s| Some(&s.claim) == id.as_ref());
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
        if peer.uid != 0 {
            if let Err(m) = self.is_admin(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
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
    fn setup_apply(
        self: &Arc<Self>,
        peer: unix::Peer,
        name: &str,
        grace: u32,
        plan: bool,
    ) -> Response {
        let setup = self
            .is_admin(peer)
            .and_then(|()| check_grace(grace))
            .and_then(|()| self.setup_named(name));
        let setup = match setup {
            Ok(s) => s,
            Err(m) => return Response::err(ErrorKind::Refused, m),
        };
        if plan {
            let who = |s: &str| self.seats.lock().unwrap().get(&seat::seat_id(s)?)?.user();
            let stop = setups::plan(&setup, &self.running_seats()).stop;
            let stops = stop.into_iter().map(|(seat, again)| api::SetupStop {
                user: who(&seat),
                seat,
                again,
            });
            return Response {
                stops: Some(stops.collect()),
                ..Response::ok()
            };
        }
        // what starts by itself no longer does: this is what is wanted now
        self.starting.lock().unwrap().clear();
        let _one = self.applying.lock().unwrap();
        log(format!("setup {name:?}: applied by uid {}", peer.uid));
        let mut problems = Vec::new();
        // all are told now, and have the same time
        let mut told = Vec::new();
        for (s, _) in setups::plan(&setup, &self.running_seats()).stop {
            let r = self.stop_with(peer, &s, Some(grace));
            if let Some(e) = r.error {
                problems.push(format!("stopping {s}: {}", e.message));
            } else if r.until.is_some() {
                told.extend(seat::seat_id(&s));
            }
        }
        while told
            .iter()
            .any(|id| self.stopping.lock().unwrap().contains_key(id))
        {
            if self.quitting.load(Ordering::SeqCst) {
                return Response::err(ErrorKind::Failed, "hyprseatd is stopping");
            }
            thread::sleep(Duration::from_millis(200));
        }
        // as things are now: that may have taken minutes
        let held = as_held(&setup, &self.other_names());
        let now = setups::plan(&held, &self.running_seats());
        for (d, to) in &now.moves {
            if let Err((_, m)) = self.move_device(peer, d, to.as_deref()) {
                let to = to.as_deref().unwrap_or("seat0");
                problems.push(format!("moving {d} to {to}: {m}"));
            }
        }
        problems.extend(self.bring_up(peer, &setup, &now.start));
        Response {
            problems: Some(problems),
            ..Response::ok()
        }
    }

    /// Makes the computer as `setup` says, but for the seats running that it does not have: the shares
    /// and audio routes not in it end, `start` (seats of it) start, its shares and its audio are made.
    /// Returns what could not be done.
    fn bring_up(
        self: &Arc<Self>,
        peer: unix::Peer,
        setup: &api::Setup,
        start: &[api::SetupSeat],
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let shared: Vec<String> = self
            .shares
            .lock()
            .unwrap()
            .iter()
            .map(|s| device_string(&s.claim))
            .collect();
        let held = as_held(setup, &self.other_names());
        // before its seats start: one of them may have the device
        for d in shared
            .iter()
            .filter(|d| !held.shares.iter().any(|s| s.device == **d))
        {
            if let Err((_, m)) = self.share(peer, d, &[], false) {
                problems.push(format!("ending the share of {d}: {m}"));
            }
        }
        for s in start {
            let user = s.user.as_deref();
            let r = self.start(peer, &s.seat, user, &s.outputs, &s.devices, false);
            if let Some(e) = r.error {
                problems.push(format!("starting {}: {}", s.seat, e.message));
            }
        }
        let routes = self
            .cfg
            .audio
            .as_ref()
            .map(|b| b.routes())
            .unwrap_or_default();
        for o in routes
            .keys()
            .filter(|o| !setup.audio.iter().any(|a| &a.output == *o))
        {
            if let Err((_, m)) = self.audio(peer, Some(o), None) {
                problems.push(format!("audio of {o}: {m}"));
            }
        }
        let (mut shares, mut audio) = (setup.shares.clone(), setup.audio.clone());
        problems.extend(self.make(peer, &mut shares, &mut audio, false));
        for p in &problems {
            log(format!("setup {:?}: {p}", setup.name));
        }
        problems
    }

    /// Makes these shares and audio routes (a setup's; `by_itself`: as `known` has it), and leaves in
    /// the lists those that could not be, whose problems it returns.
    fn make(
        self: &Arc<Self>,
        peer: unix::Peer,
        shares: &mut Vec<api::SetupShare>,
        audio: &mut Vec<api::SetupAudio>,
        by_itself: bool,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let live: Vec<(String, Vec<String>)> = self
            .shares
            .lock()
            .unwrap()
            .iter()
            .map(|s| (device_string(&s.claim), s.describe()))
            .collect();
        let names = self.other_names();
        for s in shares.iter_mut() {
            name_as_held(&mut s.device, &names);
        }
        shares.retain(|s| {
            if live.iter().any(|(d, w)| d == &s.device && w == &s.with) {
                return false;
            }
            let r = self.share(peer, &s.device, &s.with, by_itself);
            if let Err((_, m)) = &r {
                problems.push(format!("sharing {}: {m}", s.device));
            }
            r.is_err()
        });
        let one = self.assigning.lock().unwrap();
        self.sync_storage(&one);
        self.sync_shared();
        drop(one);
        let routes = self
            .cfg
            .audio
            .as_ref()
            .map(|b| b.routes())
            .unwrap_or_default();
        audio.retain(|a| {
            let now = routes
                .get(&a.output)
                .map(|t| t.trim_start_matches("seat-hyprseat-"));
            if now == Some(a.to.as_str()) {
                return false;
            }
            let r = self.audio(peer, Some(&a.output), Some(&a.to));
            if let Err((_, m)) = &r {
                problems.push(format!("audio of {}: {m}", a.output));
            }
            r.is_err()
        });
        problems
    }

    /// A setup starting by itself: its seats that do not run start, as its owner; nothing stops. What
    /// one lacks may be on its way (a screen just switched on, a desktop still coming up): it is
    /// tried for two minutes, then its owner hears why.
    fn autostart(self: &Arc<Self>, setup: api::Setup, why: &str) {
        let Some(owner) = User::by_name(&setup.owner) else {
            return;
        };
        let since = Instant::now();
        match self.starting.lock().unwrap().entry(setup.name.clone()) {
            btree_map::Entry::Occupied(_) => return,
            btree_map::Entry::Vacant(e) => e.insert(since),
        };
        log(format!("setup {:?}: starts by itself ({why})", setup.name));
        let d = Arc::clone(self);
        thread::spawn(move || {
            let peer = unix::Peer {
                pid: 0,
                uid: owner.uid,
                gid: owner.gid,
            };
            // each with when to try it again, how long to wait after that, and what it lacked
            let mut left: Vec<(api::SetupSeat, Instant, u64, String)> = setup
                .seats
                .iter()
                .map(|s| (s.clone(), since, 5, String::new()))
                .collect();
            // each made once: what an admin changes by hand later stays as they made it
            let (mut shares, mut audio) = (setup.shares.clone(), setup.audio.clone());
            // its shares and its sound: at first, then as its seats come
            let mut started = true;
            // until another is applied by hand, or this one changes, or everything stops
            let ours = || {
                d.starting.lock().unwrap().get(&setup.name) == Some(&since)
                    && !d.quitting.load(Ordering::SeqCst)
            };
            loop {
                {
                    let _one = d.applying.lock().unwrap();
                    let connected = outputs::list(&d.cfg.host);
                    let on = |o: &String| connected.iter().any(|c| c.connected && c.name == *o);
                    let running = d.running_seats();
                    // a seat of that name running otherwise is left as it is
                    left.retain(|(s, ..)| !running.iter().any(|r| r.seat == s.seat));
                    left.retain_mut(|(s, at, pause, lacks)| {
                        if !s.outputs.iter().any(on) {
                            *lacks = format!("{} is not connected", s.outputs.join(","));
                            return true;
                        }
                        if Instant::now() < *at || !ours() {
                            return true;
                        }
                        let user = s.user.as_deref();
                        let r = d.start(peer, &s.seat, user, &s.outputs, &s.devices, true);
                        started |= r.ok;
                        if let Some(e) = r.error {
                            log(format!("setup {:?}: {}: {}", setup.name, s.seat, e.message));
                            *lacks = e.message;
                            *at = Instant::now() + Duration::from_secs(*pause);
                            *pause *= 2;
                        }
                        !r.ok
                    });
                    if !ours() {
                        return;
                    }
                    if std::mem::take(&mut started) {
                        for p in d.make(peer, &mut shares, &mut audio, true) {
                            log(format!("setup {:?}: {p}", setup.name));
                        }
                        d.changed();
                    }
                }
                if left.is_empty() || since.elapsed() > STARTS_WITHIN {
                    break;
                }
                thread::sleep(Duration::from_secs(2));
            }
            {
                let mut starting = d.starting.lock().unwrap();
                if starting.get(&setup.name) != Some(&since) {
                    return; // since it was tried last
                }
                starting.remove(&setup.name);
            }
            for (s, _, _, lacks) in left {
                log(format!(
                    "setup {:?}: {} did not start by itself: {lacks}",
                    setup.name, s.seat
                ));
                // whatever the settings say of the seats' notices: this one is for who set it up
                d.notices.add(
                    owner.uid,
                    api::Notice {
                        kind: "not-started".into(),
                        seat: Some(s.seat),
                        name: setup.name.clone(),
                        reason: Some(lacks),
                        ..Default::default()
                    },
                );
            }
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

    /// What is on the seats' drives, open or not, and why not: everything for admins and root, for
    /// anyone else what is theirs.
    fn media(&self, peer: unix::Peer) -> Vec<api::Media> {
        let all = self.media_and_whose(peer).into_iter();
        all.map(|(m, _)| m).collect()
    }

    /// `media`, each with who else is told of it though it does not open for them: their answer
    /// changes with it, the caller's need not.
    fn media_and_whose(&self, peer: unix::Peer) -> Vec<(api::Media, Vec<u32>)> {
        let Some(st) = &self.cfg.storage else {
            return Vec::new();
        };
        let all = self.sees_all(peer);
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
                let theirs = m.ejected.contains(&peer.uid) || m.waiting.contains(&peer.uid);
                if !all && doors.is_empty() && !theirs {
                    return None;
                }
                let ejected: Vec<String> = m
                    .ejected
                    .iter()
                    .filter(|uid| all || **uid == peer.uid)
                    .map(|uid| User::name_of(*uid).unwrap_or_else(|| uid.to_string()))
                    .collect();
                let whose = m.waiting.clone();
                Some((self.media_of(m, doors, ejected), whose))
            })
            .chain(self.unopened_media(peer))
            .collect()
    }

    /// The drive a block device is on, as `devices` names it; empty once it is unplugged.
    fn drive_string(&self, sysfs: &Path) -> String {
        storage::drive_of(&self.cfg.host, sysfs)
            .map(|d| device_string(&Claim::device(&d.id)))
            .unwrap_or_default()
    }

    /// What does not open on the drives the caller may use (all, for admins): encrypted volumes
    /// nobody unlocked, and what is of a kind Hyprseat does not know. Each with who may use it.
    fn unopened_media(&self, peer: unix::Peer) -> Vec<(api::Media, Vec<u32>)> {
        let Some(st) = &self.cfg.storage else {
            return Vec::new();
        };
        let all = self.sees_all(peer);
        let host = &self.cfg.host;
        self.wanted_storage()
            .into_iter()
            .filter(|(_, doors)| all || doors.iter().any(|d| d.user.uid == peer.uid))
            .flat_map(|(c, doors)| {
                let whose: Vec<u32> = doors.iter().map(|d| d.user.uid).collect();
                let locked = storage::claim_blocks(host, &c)
                    .into_iter()
                    .filter(|b| b.locked() && !storage::gives_way(host, &b.sysfs))
                    .map(|b| {
                        let inside = st.inside(&b);
                        api::Media {
                            device: self.drive_string(&b.sysfs),
                            dev: b.dev.display().to_string(),
                            fstype: b.fstype,
                            label: b.label,
                            doors: Vec::new(),
                            size: Some(b.size),
                            used: None,
                            ejected: Vec::new(),
                            locked: true,
                            problem: inside.as_ref().map(|(p, _)| p.as_str().to_string()),
                            inside: inside.map(|(_, kind)| kind),
                        }
                    });
                let unknown = storage::claim_unknown(host, &c)
                    .into_iter()
                    .map(|m| self.media_of(m, Vec::new(), Vec::new()));
                let unopened = locked.chain(unknown);
                unopened.map(|m| (m, whose.clone())).collect::<Vec<_>>()
            })
            .collect()
    }

    /// `m` as the API says it, with those of its `doors` and of who `ejected` it that the caller
    /// sees.
    fn media_of(
        &self,
        m: storage::MediaInfo,
        doors: Vec<api::MediaDoor>,
        ejected: Vec<String>,
    ) -> api::Media {
        api::Media {
            device: self.drive_string(&m.sysfs),
            dev: m.dev.display().to_string(),
            fstype: m.fstype,
            label: m.label,
            doors,
            size: m.size,
            used: m.used,
            ejected,
            locked: false,
            problem: m.problem.map(|p| p.as_str().to_string()),
            inside: None,
        }
    }

    /// Refused while a drive that `c` has is being formatted: what is about to be done would replug it.
    fn not_formatting(&self, c: &Claim) -> Result<(), String> {
        match (self.cfg.storage.as_ref()).and_then(|st| st.being_formatted(c)) {
            Some(d) => Err(format!(
                "{} is being formatted: wait until it is ready",
                device_string(&Claim::device(&d.id))
            )),
            None => Ok(()),
        }
    }

    /// The drive `device` names (itself, or the port it is in), as it is plugged in now, if the caller
    /// may unlock or format it: admins and root; the users with a door to it (`only`: the one user
    /// with a writable door, nobody else having one). What else is on its seat's hub or port is not
    /// touched. Anyone else is told the same of any device: whether a seat holds it is not theirs to
    /// know.
    fn drive(
        &self,
        peer: unix::Peer,
        device: &str,
        only: bool,
    ) -> Result<input::UsbDevice, (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if self.cfg.storage.is_none() {
            return Err(refused("no storage here".into()));
        }
        let host = &self.cfg.host;
        let id = parse_device(device).ok_or_else(|| refused(format!("bad device {device:?}")))?;
        let all = self.sees_all(peer);
        let mut wanted = self.wanted_storage();
        wanted.retain(|(_, doors)| all || doors.iter().any(|d| d.user.uid == peer.uid));
        let not_theirs = || {
            refused(match all {
                true => format!("{device} is not on a seat that runs"),
                false => format!("{device} is not yours"),
            })
        };
        let about = |c: &Claim| input::with_peer(host, c).iter().any(|c| c.overlaps(&id));
        if !wanted.iter().any(|(c, _)| about(c)) {
            return Err(not_theirs());
        }
        let drive = input::plugged_in(host, &id)
            .ok_or_else(|| refused(format!("{device} is not plugged in")))?;
        if drive.hub {
            return Err(refused(format!("{device} is a hub: name the stick on it")));
        }
        let (_, doors) = (wanted.iter())
            .find(|(c, _)| input::holds_now(host, c, &drive))
            .ok_or_else(not_theirs)?;
        self.not_formatting(&Claim::device(&drive.id))
            .map_err(refused)?;
        if all {
            return Ok(drive);
        }
        let mine = doors.iter().any(|d| d.user.uid == peer.uid && !d.readonly);
        let others = doors.iter().any(|d| d.user.uid != peer.uid);
        if only && (!mine || others) {
            return Err(refused(format!("{device} is shared: an admin formats it")));
        }
        Ok(drive)
    }

    /// `unlock` (see `Op::Unlock`).
    fn unlock(
        &self,
        peer: unix::Peer,
        device: &str,
        volume: Option<&str>,
        passphrase: &api::Passphrase,
    ) -> Response {
        let drive = match self.drive(peer, device, false) {
            Ok(d) => d,
            Err((k, m)) => return Response::err(k, m),
        };
        let st = self.cfg.storage.as_ref().expect("checked");
        let locked: Vec<volumes::Block> = volumes::blocks(&self.cfg.host, &drive.sysfs)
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
        let Some(_trying) = Trying::start(&self.trying, peer.uid) else {
            return Response::err(
                ErrorKind::Refused,
                "a passphrase of yours is being tried already: wait for that one",
            );
        };
        let secret = crate::secret::Secret::new(passphrase.0.as_bytes().to_vec());
        match st.unlock(b, &secret) {
            Ok(()) => {}
            Err(volumes::UnlockError::Wrong) => {
                return Response::err(ErrorKind::Refused, "wrong passphrase")
            }
            Err(volumes::UnlockError::Other(e)) => return Response::err(ErrorKind::Failed, e),
        }
        log(format!("unlock {} by uid {}", b.dev.display(), peer.uid));
        {
            let one = self.assigning.lock().unwrap();
            self.sync_storage(&one);
        }
        let devs: Vec<String> = volumes::inside(&self.cfg.host, &b.sysfs)
            .iter()
            .map(|b| b.dev.display().to_string())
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
        seen: Option<u64>,
    ) -> Response {
        let fstype = fstype.unwrap_or("exfat");
        let label = match volumes::label_for(fstype, label.unwrap_or("")) {
            Ok(l) => l,
            Err(e) => return Response::err(ErrorKind::Refused, e),
        };
        // nothing moves until it is known to be formatted
        let one = self.assigning.lock().unwrap();
        // what is mounted, as it is now: a card may have been changed since the last look
        self.sync_storage(&one);
        let drive = match self.drive(peer, device, true) {
            Ok(d) => d,
            Err((k, m)) => return Response::err(k, m),
        };
        let st = self.cfg.storage.as_ref().expect("checked");
        let host = &self.cfg.host;
        let disks = storage::disks_of(host, &drive);
        let mut cards = disks.iter().filter(|d| d.size > 0);
        let disk = match (cards.next(), cards.next()) {
            (Some(d), None) => d,
            (Some(_), Some(_)) => {
                return Response::err(
                    ErrorKind::Refused,
                    format!("{device} has several disks (a card reader?): not formatted"),
                )
            }
            (None, _) if disks.is_empty() => {
                return Response::err(ErrorKind::Refused, format!("{device} has no disk"))
            }
            (None, _) => {
                return Response::err(ErrorKind::Refused, format!("there is no card in {device}"))
            }
        };
        if seen.is_some() && seen != disk.seq {
            return Response::err(ErrorKind::Refused, volumes::SWAPPED);
        }
        // nothing of anyone's open there
        let busy: Vec<String> = st
            .media()
            .iter()
            .filter(|m| storage::drive_of(host, &m.sysfs).is_some_and(|d| d.id == drive.id))
            .flat_map(|m| {
                m.doors
                    .iter()
                    .flat_map(|(uid, p, _)| {
                        storage::open_under(host, std::slice::from_ref(p), *uid)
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
        let formatting = match st.formatting(&drive) {
            Ok(f) => f,
            Err(e) => return Response::err(ErrorKind::Refused, e),
        };
        drop(one);
        log(format!(
            "format {} ({fstype}) of {device} by uid {}",
            disk.dev.display(),
            peer.uid
        ));
        let r = st.format(&formatting, disk, fstype, &label);
        drop(formatting);
        {
            let one = self.assigning.lock().unwrap();
            self.sync_storage(&one);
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
                m.notices = self.notices.to_keep();
                if let Err(e) = crate::memory::save(path, &m) {
                    log(format!("memory: {}: {e}", path.display()));
                }
            }
        }
        out
    }

    /// Writes down the USB 3 hubs seen whole (`input::Halves`), if there are new ones.
    fn remember_halves(&self) {
        let known = self.cfg.host.halves.known();
        self.remember(|m| {
            let new = m.halves != known;
            m.halves = known;
            ((), new)
        });
    }

    /// Remembers what a seat's devices were paired as, those given to it while off and never
    /// connected since: they keep their names when they are paired no more.
    fn remember_paired<'a>(&self, known: &Known, claims: impl IntoIterator<Item = &'a Claim>) {
        let new: Vec<Paired> = claims.into_iter().filter_map(|c| known.get(c)).collect();
        if new.is_empty() {
            return;
        }
        let now = crate::notices::now();
        self.remember(|m| {
            let mut changed = false;
            for p in &new {
                changed |= m.paired(p, now);
            }
            ((), changed)
        });
    }

    fn devices(&self) -> Response {
        let host = &self.cfg.host;
        // who has what: each seat's claims, and each share's; and what of each is there now
        let claims: Vec<(Claim, String)> = {
            let seats = self.seats.lock().unwrap();
            let name = |e: &Entry| e.spec.name.trim_start_matches("seat-hyprseat-").to_string();
            seats
                .values()
                .flat_map(|e| e.spec.devices.iter().map(move |c| (c.clone(), name(e))))
                .collect()
        };
        let shares = self.shares.lock().unwrap().clone();
        let held: Vec<Vec<Claim>> = claims.iter().map(|(c, _)| input::here(host, c)).collect();
        let lent: Vec<Vec<Claim>> = (shares.iter().map(|s| input::here(host, &s.claim))).collect();
        let has = |l: &[Vec<Claim>], d| l.iter().position(|cs| cs.iter().any(|c| c.holds(d)));
        let list = match input::list(host) {
            Ok(l) => l,
            Err(e) => return Response::err(ErrorKind::Failed, e.to_string()),
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let bluez = self.pairings.look();
        self.remember_paired(&bluez, claims.iter().map(|(c, _)| c));
        let main = self.main_inputs(&shares, &self.seats.lock().unwrap(), Some(&bluez));
        let mut out: Vec<Device> = list
            .iter()
            .map(|d| {
                let id = device_string(&Claim::device(&d.id));
                let kinds = input::kinds(host, d);
                let last = input::main_loses(&main, &input::with_peer(host, &Claim::device(&d.id)));
                let seat = has(&held, d).map(|i| &claims[i]);
                let share = has(&lent, d).map(|i| &shares[i]);
                let disks = if kinds.contains(&"storage") {
                    storage::disks_of(host, d)
                } else {
                    Vec::new()
                };
                Device {
                    name: d.name.clone(),
                    removable: format!("{:?}", d.removable).to_lowercase(),
                    selectable: last.is_none()
                        && input::resolve_claim(host, &Claim::device(&d.id)).is_ok(),
                    last: last.map(String::from),
                    hub: d.hub,
                    seat: seat.map(|(_, s)| s.clone()),
                    shared: share.map(Share::describe).unwrap_or_default(),
                    claim: seat
                        .map(|(c, _)| c)
                        .or(share.map(|s| &s.claim))
                        .map(device_string)
                        .filter(|c| *c != id),
                    disks: disks
                        .iter()
                        .filter_map(|b| {
                            Some(api::Disk {
                                seq: b.seq?,
                                size: b.size,
                            })
                        })
                        .collect(),
                    kinds: kinds.iter().map(|k| k.to_string()).collect(),
                    present: true,
                    unpaired: false,
                    about: crate::about::about(d),
                    peer: input::peer_hub(host, d).map(|h| device_string(&Claim::device(&h.id))),
                    id,
                }
            })
            .collect();
        self.remember_halves();
        let unplugged: Vec<Device> = self.remember(|m| {
            let mut changed = false;
            for d in &out {
                let kinds: Vec<&str> = d.kinds.iter().map(String::as_str).collect();
                changed |= m.saw(&d.id, &d.name, &kinds, now);
            }
            let absent = claims
                .iter()
                .filter(|(c, _)| self.is_absent(c))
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
                        // a Bluetooth device is never built in
                        removable: match c.bluetooth() {
                            Some(_) => "removable".into(),
                            None => "unknown".into(),
                        },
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
                        unpaired: bluez.unpaired(c),
                        about: None,
                        peer: None,
                        claim: None,
                        disks: Vec::new(),
                        id,
                    }
                })
                .collect();
            (absent, changed)
        });
        out.extend(unplugged);
        out.extend(paired_off(bluez.inputs(), &out, &shares, &main));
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

    /// The main seat's keyboards and pointers, for the rule that its last ones stay: those
    /// connected and, for a kind it has none of for certain, the paired Bluetooth ones that are off and
    /// nobody's (of those in `known`, if any): its own is asleep, not gone. What the `seats` have or
    /// are being given is not its own any more, nor is what is or is being shared, whatever udev says
    /// yet: of its last two keyboards moved at once, one stays.
    fn main_inputs(
        &self,
        shares: &[Share],
        seats: &BTreeMap<String, Entry>,
        known: Option<&Known>,
    ) -> Vec<input::MainInput> {
        let host = &self.cfg.host;
        let mut given: Vec<Claim> = shares.iter().map(|s| s.claim.clone()).collect();
        given.extend(seats.values().flat_map(|e| e.spec.devices.clone()));
        let given = input::with_peers(host, &given);
        let mut main = input::main_inputs(host);
        main.retain(|i| !i.under(&given));
        let keyboard = main.iter().any(|i| i.keyboard && !i.doubtful);
        let pointer = main.iter().any(|i| i.pointer);
        if keyboard && pointer {
            return main;
        }
        for p in known.map(Known::inputs).unwrap_or_default() {
            let is = |kind: &str| p.kinds.iter().any(|k| k == kind);
            let asleep = input::MainInput {
                keyboard: !keyboard && is("keyboard"),
                doubtful: false,
                pointer: !pointer && is("pointer"),
                usb: Vec::new(),
                bt: p.claim.bluetooth().map(String::from),
            };
            if (asleep.keyboard || asleep.pointer)
                && input::present(host, &p.claim).is_none()
                && !given.contains(&p.claim)
            {
                main.push(asleep);
            }
        }
        main
    }

    /// The paired Bluetooth devices, for the rule above. None for a setup that starts `by_itself`, at
    /// sign-in or as its screens come, when nothing may be awake yet: it takes what it was saved with,
    /// and of that only what is connected counts.
    fn known(&self, by_itself: bool) -> Option<Known> {
        (!by_itself).then(|| self.pairings.look())
    }

    /// Refuses a seat what would leave the main seat without a keyboard or a pointer (`main_inputs`).
    fn spare_main(
        &self,
        shares: &[Share],
        seats: &BTreeMap<String, Entry>,
        claims: &[Claim],
        known: Option<&Known>,
    ) -> Result<(), String> {
        let main = self.main_inputs(shares, seats, known);
        match input::main_loses(&main, &input::with_peers(&self.cfg.host, claims)) {
            Some(kind) => Err(main_keeps(kind)),
            None => Ok(()),
        }
    }

    /// Checks a start request against the policy and the seats already there; reserves the seat.
    /// `by_itself`: as `known` has it.
    fn authorize(
        &self,
        peer: unix::Peer,
        name: &str,
        user: Option<&str>,
        outputs: &[String],
        devices: &[String],
        by_itself: bool,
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
            self.not_formatting(id)?;
            input::resolve_claim(host, id).map_err(|e| e.to_string())?;
            if let Some(o) = ids[..i].iter().find(|o| overlap(o, id)) {
                return Err(format!("{id} and {o} overlap"));
            }
        }
        let known = self.known(by_itself);
        // what is shared stays shared (and nothing starts to be, until the seat has its devices)
        let shares = self.shares.lock().unwrap();
        for id in &ids {
            let Some(o) = shares.iter().find(|s| overlap(&s.claim, id)) else {
                continue;
            };
            return Err(if o.claim == *id {
                format!("{id} is shared: unshare it first")
            } else {
                format!(
                    "{id} overlaps {}, which is shared: unshare it first",
                    o.claim
                )
            });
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
        self.spare_main(&shares, &seats, &ids, known.as_ref())?;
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
        by_itself: bool,
    ) -> Response {
        let spec = match self.authorize(peer, name, user, outputs, devices, by_itself) {
            Ok(s) => s,
            Err(m) => return Response::err(ErrorKind::Refused, m),
        };
        self.remember_paired(&self.pairings.look(), &spec.devices);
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
            if !stays && d.cfg.audio.as_ref().is_some_and(|b| b.unroute_seat(&id)) {
                d.keep_routes();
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
        self.remember_halves();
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

    /// Where the outputs' audio was sent changed: the next daemon is to know.
    fn keep_routes(&self) {
        if self.keeping {
            self.save_kept(&self.kept.lock().unwrap());
        }
    }

    fn save_kept(&self, kept: &BTreeMap<String, Kept>) {
        let path = self.cfg.run_dir.join(handover::FILE);
        let h = Handover {
            seats: kept.values().map(|k| k.record.clone()).collect(),
            routes: self
                .cfg
                .audio
                .as_ref()
                .map_or_else(BTreeMap::new, |b| b.routes()),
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
        let Handover {
            seats: handed,
            mut routes,
        } = handover::take(&path).unwrap_or_else(|e| {
            log(format!("{e}: the seats it names end"));
            Handover::default()
        });
        // before the seats: their users' sound is right from the first bridge on
        if let Some(broker) = &self.cfg.audio {
            routes.retain(|_, to| to == "seat0" || handed.iter().any(|r| r.id == *to));
            broker.restore_routes(routes);
        }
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
                    if let Some(broker) = &self.cfg.audio {
                        broker.unroute_seat(&rec.id);
                        broker.seat_user(&rec.id, &rec.outputs, None);
                    }
                    for n in &names {
                        let _ = handover::unstore(n);
                    }
                }
            }
        }
        // (a seat's thread keeps them with its record; there may be none)
        if (self.cfg.audio.as_ref()).is_some_and(|b| !b.routes().is_empty()) {
            self.keep_routes();
        }
        // what no record names: out of the store, and closed here
        for name in passed.keys() {
            let _ = handover::unstore(name);
        }
        drop(passed);
        self.recover_except(&adopted);
        // their sticks, unmounted when the daemon before ended (`stop_all`)
        if !adopted.is_empty() {
            self.sync_storage(&self.assigning.lock().unwrap());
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

    /// `assign`, and a word to whoever is at the seat it leaves and at the one it reaches.
    fn move_device(
        &self,
        peer: unix::Peer,
        device: &str,
        to: Option<&str>,
    ) -> Result<(), (ErrorKind, String)> {
        let before = self.assign(peer, device, to)?;
        self.notify_moved(device, before, to);
        Ok(())
    }

    /// `assign`: the device leaves the seat that has it (if any; its id is what this returns) for `to`
    /// (None: its owner's own seat). Both seats must be the requester's (or root's) and running. The
    /// device is reserved for `to` meanwhile, so no seat starting can take it.
    fn assign(
        &self,
        peer: unix::Peer,
        device: &str,
        to: Option<&str>,
    ) -> Result<Option<String>, (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if peer.uid != 0 {
            self.is_admin(peer).map_err(refused)?;
        }
        let id = parse_device(device).ok_or_else(|| refused(format!("bad device {device:?}")))?;
        let to = match to {
            Some(n) => {
                Some(seat::seat_id(n).ok_or_else(|| refused(format!("bad seat name {n:?}")))?)
            }
            None => None,
        };
        // to a seat: from the main seat, maybe
        let known = to.as_ref().and_then(|_| self.known(false));
        let _one = self.assigning.lock().unwrap();
        let id = self.as_claimed(id);
        self.not_formatting(&id).map_err(refused)?;
        // judged to be taken, not to be given back: a hub that was off then may have turned out to
        // have a half built in
        if to.is_some() || !self.is_claimed(&id) {
            input::resolve_claim(&self.cfg.host, &id).map_err(|e| refused(e.to_string()))?;
        }
        let stays = |shares: &[Share], seats: &BTreeMap<String, Entry>| match to {
            Some(_) => self
                .spare_main(shares, seats, std::slice::from_ref(&id), known.as_ref())
                .map_err(refused),
            None => Ok(()),
        };
        // a shared device stops being shared, and is its owner's again, before it moves
        {
            let shares = self.shares.lock().unwrap();
            stays(&shares, &self.seats.lock().unwrap())?;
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
            let shares = self.shares.lock().unwrap().clone();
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
                return Ok(from);
            }
            // again, now that it is about to be the seat's: another one may be starting
            stays(&shares, &seats)?;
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
            self.remember_paired(&self.pairings.look(), [&id]);
        }
        Ok(from.map(|(k, _)| k))
    }

    pub fn policy(&self) -> Policy {
        self.policy.read().unwrap().clone()
    }

    /// Who is at a seat now. Never asked while holding `policy`.
    fn seated(&self) -> Vec<String> {
        let seats = self.seats.lock().unwrap();
        seats.values().filter_map(Entry::user).collect()
    }

    /// Who is kept off the whole computer: the policy's seat users and the greeter account; and who is
    /// at a seat, when the policy has lost them since. Taking a permission away is not to give more.
    fn kept_off(policy: &Policy, seated: Vec<String>) -> Vec<String> {
        let mut all: Vec<String> = policy.users.clone();
        for u in policy.greeter.iter().cloned().chain(seated) {
            if !all.contains(&u) {
                all.push(u);
            }
        }
        all
    }

    /// The files that keep them off and are not in place, or that the bus has not read (see
    /// `keep_off`). None where the daemon is told to write neither: then nothing is known of either.
    fn unprotected(&self, peer: unix::Peer) -> Option<Vec<String>> {
        let (polkit, bus) = (&self.cfg.polkit_rules, &self.cfg.bus_policy);
        if polkit.is_none() && bus.is_none() {
            return None;
        }
        // what the bus refused may have been put right since: asked again, for an admin
        if bus.is_some() && self.bus_behind.load(Ordering::SeqCst) && self.sees_all(peer) {
            let _not_edited_meanwhile = self.policy.read().unwrap();
            let _ = self.reload_bus();
        }
        let seated = self.seated();
        let users = Self::kept_off(&self.policy.read().unwrap(), seated);
        let polkit = polkit
            .iter()
            .filter(|p| !crate::polkit::in_place(p, &users));
        let behind = self.bus_behind.load(Ordering::SeqCst);
        let bus = bus
            .iter()
            .filter(|p| behind || !crate::dbus::in_place(p, &users));
        Some(polkit.chain(bus).map(|p| p.display().to_string()).collect())
    }

    /// Has the system bus read its policy as it is now.
    fn reload_bus(&self) -> io::Result<()> {
        let read = crate::dbus::reload();
        self.bus_behind.store(read.is_err(), Ordering::SeqCst);
        read
    }

    /// Writes what seat users may not do to the computer, whatever was there: when the daemon starts,
    /// once it knows who is at the seats.
    pub fn sync_polkit(&self) {
        let seated = self.seated();
        let policy = self.policy.read().unwrap();
        self.keep_off(Self::kept_off(&policy, seated));
    }

    /// The same, if who is at the seats has changed it: someone the policy had lost has left.
    fn sync_seated(&self) {
        let seated = self.seated();
        let policy = self.policy.read().unwrap();
        let now = Self::kept_off(&policy, seated);
        let last = self.limited.lock().unwrap().clone();
        if last.is_some_and(|l| l != now) {
            self.keep_off(now);
        }
    }

    /// Keeps `users` off what is not their seat's: polkit's rule, and the system bus's policy for
    /// BlueZ. With `policy` held, so that nothing older is written after.
    fn keep_off(&self, users: Vec<String>) {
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
            match crate::dbus::write(path, &users) {
                Ok(true) => {
                    log(format!("bus policy: {} written", path.display()));
                    self.bus_behind.store(true, Ordering::SeqCst);
                }
                Ok(false) => {}
                Err(e) => log(format!(
                    "bus policy: {}: {e} (seat users may pair and unpair Bluetooth devices)",
                    path.display()
                )),
            }
            // at the daemon's start too: the bus may have refused what the one before wrote
            if self.bus_behind.load(Ordering::SeqCst) {
                if let Err(e) = self.reload_bus() {
                    log(format!(
                        "bus policy: the system bus has not read {}: {e} (seat users may pair and unpair Bluetooth devices; why: journalctl -u dbus-broker)",
                        path.display()
                    ));
                }
            }
        }
        *self.limited.lock().unwrap() = Some(users);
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
        let seated = self.seated();
        let mut policy = self.policy.write().unwrap();
        // the file as it is now: what root wrote there by hand since it was read stays
        let new = Policy::load(path)
            .map_err(|e| format!("{}: {e}: nothing was changed", path.display()))
            .and_then(|p| p.edited(role, name, add).map_err(|e| e.to_string()));
        let new = match new {
            Ok(p) => p,
            Err(m) => return Response::err(ErrorKind::Refused, m),
        };
        if let Err(e) = new.save(path) {
            return Response::err(ErrorKind::Failed, format!("{}: {e}", path.display()));
        }
        self.keep_off(Self::kept_off(&new, seated));
        self.look_up_admins(&new);
        log(format!(
            "policy: {} {role:?} {name} (by uid {})",
            if add { "added" } else { "removed" },
            peer.uid
        ));
        // (the ports are those read at the start: `Daemon::new`)
        let allow_ports = std::mem::take(&mut policy.allow_ports);
        *policy = Policy { allow_ports, ..new };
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
            if let Err(m) = self.is_admin(peer) {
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
        if let Err(m) = check_grace(grace) {
            return Response::err(ErrorKind::Refused, m);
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

    /// Whether a seat has it, or it is shared.
    fn is_claimed(&self, id: &Claim) -> bool {
        let shared = self.shares.lock().unwrap().iter().any(|s| s.claim == *id);
        let seats = self.seats.lock().unwrap();
        shared || seats.values().any(|e| e.spec.devices.contains(id))
    }

    /// The uid of whoever is signed in at a seat (by id) now.
    fn seat_user(&self, id: &str) -> Option<u32> {
        let name = self.seats.lock().unwrap().get(id)?.user()?;
        User::by_name(&name).map(|u| u.uid)
    }

    /// Whether nothing is on a claim now (nor on its port's other half): its device is unplugged,
    /// or off.
    fn is_absent(&self, c: &Claim) -> bool {
        let host = &self.cfg.host;
        !input::with_peer(host, c)
            .iter()
            .any(|p| input::present(host, p).is_some())
    }

    /// What a device is called: as it says now, as it was last seen, or as it was paired.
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
            .or_else(|| self.pairings.look().get(c).map(|p| p.name))
            .filter(|n| !n.is_empty())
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
        // off, or unplugged: it does not arrive now (a port does, with nothing on it)
        let device = c.kind.is_some() || c.bluetooth().is_some();
        let later = after.is_some() && device && self.is_absent(&c);
        for (id, kind, present) in [
            (before, "device-removed", None),
            (after, "device-added", later.then_some(false)),
        ] {
            let Some(id) = id else { continue };
            if let Some(uid) = self.seat_user(&id) {
                self.notify(
                    uid,
                    api::Notice {
                        kind: kind.into(),
                        seat: Some(short(&id)),
                        device: Some(device_string(&c)),
                        name: name.clone(),
                        present,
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

/// How long whoever is signed in at a seat may be given before it stops.
fn check_grace(seconds: u32) -> Result<(), String> {
    if (1..=600).contains(&seconds) {
        Ok(())
    } else {
        Err("grace: 1 to 600 seconds".into())
    }
}

/// Whether a seat that was refused its screen may get it now: one was plugged in or switched on, or the
/// main desktop shows itself on one more (it lends no seat the only one it has). Not when it takes back
/// one of a seat's (`held`): that is what becomes of an attempt that failed.
fn more_screens(
    before: &[outputs::Connector],
    now: &[outputs::Connector],
    held: &BTreeSet<String>,
) -> bool {
    now.iter().any(|c| {
        let was = before
            .iter()
            .find(|b| (&b.card, &b.name) == (&c.card, &c.name));
        c.connected && !was.is_some_and(|w| w.connected)
            || c.enabled && !held.contains(&c.name) && !was.is_some_and(|w| w.enabled)
    })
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

/// How long a setup that starts by itself is tried.
const STARTS_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 120 });

/// How long a seat may be busy before what it is asked is withdrawn.
const PATIENCE: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 60_000 });

/// Hands a request to a seat's thread and waits for its answer. One it has not begun within a minute
/// (it is busy) is withdrawn: it is not done, nor will be. One it has begun is waited for to its end
/// (a slow stick is written until then): who has the device is known only then.
fn ask(live: &Live, control: &OwnedFd, req: seat::Request) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    {
        let mut asked = live.requests.lock().unwrap();
        if asked.closed {
            return Err("the seat is ending".into());
        }
        asked.waiting.push((req.clone(), tx));
    }
    write_byte(control).map_err(|e| format!("the seat: {e}"))?;
    if let Ok(done) = rx.recv_timeout(PATIENCE) {
        return done;
    }
    let mut asked = live.requests.lock().unwrap();
    let before = asked.waiting.len();
    asked.waiting.retain(|(r, _)| *r != req);
    if asked.waiting.len() < before {
        return Err("the seat does not answer".into());
    }
    drop(asked);
    // (or the seat ends, and nobody will answer)
    rx.recv().unwrap_or_else(|_| Err("the seat ended".into()))
}

fn setfacl(args: &[&str], path: &std::path::Path) {
    let _ = std::process::Command::new(SETFACL)
        .args(args)
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

pub(crate) fn write_byte(fd: &OwnedFd) -> io::Result<()> {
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
        bluetooth: Some(PathBuf::from(crate::paired::DIR)),
        bluetooth_adapters: None,
        overlay: here.join("hyprseat-overlay"),
        panel: Some(here.join("hyprseat-app")).filter(|p| p.exists()),
        login_screen: Some(crate::greeter::LoginScreen {
            dropin: PathBuf::from(crate::greeter::LoginScreen::DROPIN),
            user: "sddm".into(),
            compositor: here.join("hyprseat-login-compositor"),
            manager: PathBuf::from(crate::greeter::LoginScreen::MANAGER),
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
mod bluetooth_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_drives::{Drives, FOTO, LUKS};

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
            unpaired: false,
            about: None,
            peer: None,
            claim: None,
            disks: Vec::new(),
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
    fn one_passphrase_of_each_is_tried_at_a_time() {
        let now = Mutex::default();
        let first = Trying::start(&now, 1001);
        assert!(first.is_some());
        assert!(Trying::start(&now, 1001).is_none());
        // the one refused did not end the first
        assert!(Trying::start(&now, 1001).is_none());
        assert!(Trying::start(&now, 1002).is_some());
        drop(first);
        assert!(Trying::start(&now, 1001).is_some());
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

    impl Drives {
        /// The connector that `HALVES` is on, for what is plugged in.
        fn hubs_connector(&self) {
            self.connector(("3-7", "3-8"));
            for port in ["3-7", "3-8"] {
                let (_, n) = port.split_once('-').unwrap();
                let usb = Drives::dir(port);
                let (usb, _) = usb.rsplit_once('/').unwrap();
                let kind = format!("{usb}/3-0:1.0/usb3-port{n}/connect_type");
                self.write(&kind, "hotplug");
            }
        }

        /// The service, that has seen the hub `HALVES` whole, with one seat running, as `daemon`.
        fn daemon_that_knows(&self, claims: &[&str]) -> Arc<Daemon> {
            let memory = crate::memory::Memory {
                halves: vec![("2109:0815".into(), "2109:2815".into())],
                ..Default::default()
            };
            let pairings = Pairings::new(None, Adapters::fixed([]));
            let d = Daemon::remembering(memory, self.config(), Policy::default(), None, pairings);
            seat_of(&d, "desk", User::name_of(me().uid), claims);
            d
        }

        /// The service, with one seat running: `claims` are its devices, and it is this user's.
        fn daemon(&self, claims: &[&str]) -> Arc<Daemon> {
            self.daemon_with(claims, None, None)
        }

        /// The same, that writes its policy, and polkit's rule of it, where told.
        fn daemon_with(
            &self,
            claims: &[&str],
            policy: Option<PathBuf>,
            polkit_rules: Option<PathBuf>,
        ) -> Arc<Daemon> {
            let config = Config {
                polkit_rules,
                ..self.config()
            };
            let d = Daemon::new(config, Policy::default(), policy);
            seat_of(&d, "desk", User::name_of(me().uid), claims);
            d
        }

        /// A keyboard of the main seat's, with the event node `n`.
        fn keyboard(&self, id: &str, n: u32) {
            self.usb(id, "00");
            let port = id.split(':').next().unwrap();
            let dir = format!(
                "{}/{port}:1.0/0003:1.0001/input/input{n}/event{n}",
                Drives::dir(port)
            );
            let minor = 64 + n;
            self.write(
                &format!("{dir}/uevent"),
                &format!("MAJOR=13\nMINOR={minor}\nDEVNAME=input/event{n}\n"),
            );
            self.write(&format!("{dir}/dev"), &format!("13:{minor}\n"));
            let class = self.root.join("sys/class/input");
            std::fs::create_dir_all(&class).unwrap();
            std::os::unix::fs::symlink(self.root.join(dir), class.join(format!("event{n}")))
                .unwrap();
            self.write(&format!("udev/c13:{minor}"), Drives::KEYBOARD);
        }

        const KEYBOARD: &str = "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\n";

        /// From now on the seat of `d` takes what it is given, as a real one does: it takes it a
        /// moment, then udev says that the device is the seat's (`nodes`: its event node, by port).
        fn takes(&self, d: &Arc<Daemon>, nodes: &'static [(&'static str, u32)]) {
            let (asked, end) = pipe().unwrap();
            let mut seats = d.seats.lock().unwrap();
            let live = match &mut seats.get_mut("seat-hyprseat-desk").unwrap().state {
                State::Running { control, live, .. } => {
                    *control = end;
                    Arc::clone(live)
                }
                State::Starting => unreachable!(),
            };
            let udev = self.root.join("udev");
            // until the service, with the other end, is gone
            thread::spawn(move || loop {
                let mut b = [0u8; 1];
                let there = unix::readable(&asked, None).unwrap();
                // SAFETY: one byte into a live buffer.
                if !there || unsafe { libc::read(asked.as_raw_fd(), b.as_mut_ptr().cast(), 1) } != 1
                {
                    return;
                }
                for (req, reply) in std::mem::take(&mut live.requests.lock().unwrap().waiting) {
                    thread::sleep(Duration::from_millis(50));
                    if let seat::Request::Take(c) = &req {
                        let (_, n) = nodes.iter().find(|(port, _)| *port == c.port).unwrap();
                        let of = format!("{}E:ID_SEAT=seat-hyprseat-desk\n", Drives::KEYBOARD);
                        std::fs::write(udev.join(format!("c13:{}", 64 + n)), of).unwrap();
                    }
                    let _ = reply.send(Ok(()));
                }
            });
        }

        /// This user's desktop provides, and has no screen to lend: the seats it is asked for one for,
        /// each answered once there is something in the other end.
        fn provider(d: &Daemon) -> (mpsc::Receiver<String>, mpsc::Sender<()>) {
            let (ours, theirs) = unix::seqpacket_pair().unwrap();
            let ((asked, seats), (go, wait)) = (mpsc::channel(), mpsc::channel());
            d.providers.add(me().uid, ours, || {});
            thread::spawn(move || {
                while let Ok(r) = unix::recv(&theirs, api::MAX_MESSAGE, None) {
                    let Ok(r) = serde_json::from_slice::<api::ProviderRequest>(&r.data) else {
                        return;
                    };
                    if asked.send(r.seat).is_err() || wait.recv().is_err() {
                        return;
                    }
                    let no = Response::err(ErrorKind::Failed, "no screen to lend");
                    let _ = unix::send(&theirs, &serde_json::to_vec(&no).unwrap(), &[]);
                }
            });
            (seats, go)
        }

        /// A setup of this user's, saved: a seat on each of these screens, which are on, with the
        /// device; and what is shared.
        fn setup(&self, d: &Daemon, seats: &[(&str, &str)], shared: &[&str]) -> api::Setup {
            let seats = seats.iter().map(|(seat, device)| {
                self.write(&format!("sys/class/drm/card1-{seat}/status"), "connected\n");
                api::SetupSeat {
                    seat: seat.to_string(),
                    outputs: vec![seat.to_string()],
                    devices: vec![device.to_string()],
                    user: None,
                }
            });
            let setup = api::Setup {
                name: "evening".into(),
                owner: User::name_of(me().uid).unwrap(),
                seats: seats.collect(),
                shares: (shared.iter())
                    .map(|device| api::SetupShare {
                        device: device.to_string(),
                        with: vec!["seat0".into(), "desk".into()],
                    })
                    .collect(),
                audio: Vec::new(),
                starts: "manual".into(),
            };
            let saved = d.edit_setups(|list| {
                list.push(setup.clone());
                Ok(())
            });
            assert!(saved.ok, "{:?}", saved.error);
            setup
        }
    }

    /// One more seat that runs.
    fn seat_of(d: &Daemon, name: &str, user: Option<String>, claims: &[&str]) {
        let name = format!("seat-hyprseat-{name}");
        let end = || pipe().unwrap().1;
        // (the daemon's own round, every 2 s, is before it or after it: not on what was wanted before)
        let _one = d.assigning.lock().unwrap();
        d.seats.lock().unwrap().insert(
            name.clone(),
            Entry {
                spec: Spec {
                    name,
                    user: None,
                    outputs: Vec::new(),
                    devices: claims.iter().map(|c| Claim::parse(c).unwrap()).collect(),
                    owner: 0,
                },
                state: State::Running {
                    stop: end(),
                    wake: end(),
                    control: end(),
                    live: Arc::new(Live {
                        user: Mutex::new(user),
                        ..Default::default()
                    }),
                },
            },
        );
    }

    /// Who runs the tests; if that is root (in a container), somebody else, as root may do anything.
    fn me() -> unix::Peer {
        // SAFETY: plain query.
        let name = match unsafe { libc::getuid() } {
            0 => "bin".into(),
            uid => User::name_of(uid).unwrap(),
        };
        let User { uid, gid, .. } = User::by_name(&name).unwrap();
        unix::Peer { pid: 0, uid, gid }
    }

    fn my_name() -> String {
        User::name_of(me().uid).unwrap()
    }

    fn why(r: Response) -> String {
        r.error.expect("refused").message
    }

    const ROOT: unix::Peer = unix::Peer {
        pid: 0,
        uid: 0,
        gid: 0,
    };

    /// (seat, shared, claim)
    type Its = (Option<String>, Vec<String>, Option<String>);

    /// `devices`, each as `Its`, by id.
    fn holders(d: &Daemon) -> BTreeMap<String, Its> {
        (d.devices().devices.unwrap().into_iter())
            .map(|x| (x.id, (x.seat, x.shared, x.claim)))
            .collect()
    }

    fn share_of(d: &Daemon, claim: &str, with: &[&str]) {
        // (as in `seat_of`)
        let _one = d.assigning.lock().unwrap();
        d.shares.lock().unwrap().push(Share {
            claim: Claim::parse(claim).unwrap(),
            owner: 0,
            with: (with.iter())
                .map(|s| match s.strip_suffix(":ro") {
                    Some(s) => (format!("seat-hyprseat-{s}"), true),
                    None => (format!("seat-hyprseat-{s}"), false),
                })
                .collect(),
        });
    }

    #[test]
    fn a_drive_that_does_not_open_says_why() {
        let f = Drives::new("unopened");
        f.usb("3-2:05e3:0610", "09");
        // one that would open (nobody may mount anything here), one of a kind Hyprseat does not
        // know, one never formatted, swap space; and one that is not at the seat
        let has = |fs: &str, label: &str| {
            let usage = if fs == "swap" { "other" } else { "filesystem" };
            format!("E:ID_FS_USAGE={usage}\nE:ID_FS_TYPE={fs}\nE:ID_FS_LABEL={label}\n")
        };
        f.stick("3-2.1:0951:1666", "sda", 0, Some(1), &has("ext4", "ONE"));
        f.stick(
            "3-2.2:0951:1666",
            "sdb",
            16,
            Some(2),
            &has("hfsplus", "MAC"),
        );
        f.stick("3-2.3:0951:1666", "sdc", 32, Some(3), "");
        f.stick("3-2.4:0951:1666", "sdd", 48, Some(4), &has("swap", "SWAP"));
        f.stick(
            "3-4:0951:1666",
            "sde",
            64,
            Some(5),
            &has("hfsplus", "ELSEWHERE"),
        );
        let d = f.daemon(&["3-2:05e3:0610"]);
        let said = |peer| -> Vec<(String, String, Option<String>)> {
            let mut all: Vec<_> = d
                .media(peer)
                .into_iter()
                .inspect(|m| assert!(m.doors.is_empty() && !m.locked))
                .map(|m| (m.device, m.label, m.problem))
                .collect();
            all.sort();
            all
        };
        let one = |device: &str, label: &str, problem: &str| {
            (device.into(), label.into(), Some(problem.to_string()))
        };
        // (each reconcile tries again, a few times)
        for _ in 0..5 {
            d.sync_storage(&d.assigning.lock().unwrap());
            assert_eq!(
                said(me()),
                [
                    one("3-2.1:0951:1666", "ONE", "failed"),
                    one("3-2.2:0951:1666", "MAC", "unknown"),
                ]
            );
        }
        // of the other two nothing is known, which is said once udev has looked at all of them
        for disk in ["b8:32", "b8:48"] {
            f.write(&format!("udev/{disk}"), "E:ID_PART_TABLE_TYPE=dos\n");
        }
        assert_eq!(
            said(me())[2..],
            [
                one("3-2.3:0951:1666", "", "unrecognised"),
                one("3-2.4:0951:1666", "", "unrecognised"),
            ]
        );
        for disk in ["b8:32", "b8:48"] {
            std::fs::remove_file(f.root.join("udev").join(disk)).unwrap();
        }
        // whoever is at another seat is told nothing of them
        let other = unix::Peer {
            uid: me().uid + 1,
            ..me()
        };
        assert_eq!(said(other), []);
        // unplugged, it is gone from there too
        let _ = std::fs::remove_dir_all(f.root.join(Drives::dir("3-2.1")));
        d.sync_storage(&d.assigning.lock().unwrap());
        assert_eq!(said(me()), [one("3-2.2:0951:1666", "MAC", "unknown")]);
    }

    /// What an admin is told of a drive that does not open stays the same when one more may have it.
    #[test]
    fn whoever_is_given_a_drive_that_does_not_open_hears_of_it() {
        let f = Drives::new("hears");
        let mac = "E:ID_FS_USAGE=filesystem\nE:ID_FS_TYPE=hfsplus\nE:ID_FS_LABEL=MAC\n";
        f.stick("3-4:0951:1666", "sda", 0, Some(1), LUKS);
        f.stick("3-5:0951:1666", "sdb", 16, Some(2), mac);
        let d = f.daemon(&[]);
        for stick in ["3-4:0951:1666", "3-5:0951:1666"] {
            d.shares.lock().unwrap().push(Share {
                claim: Claim::parse(stick).unwrap(),
                owner: 0,
                with: vec![("seat0".into(), false)],
            });
            let (known, mine) = (d.media(ROOT), d.media(me()));
            d.describe_now();
            let (ours, theirs) = unix::seqpacket_pair().unwrap();
            d.events.add(ours, me().uid, false).unwrap();
            let with = ["seat0".to_string(), "desk".to_string()];
            assert_eq!(d.share(ROOT, stick, &with, false), Ok(()));
            d.describe_now();
            assert_eq!(d.media(ROOT), known);
            assert_ne!(d.media(me()), mine);
            loop {
                let e = unix::recv(&theirs, api::MAX_MESSAGE, Some(Duration::from_secs(5)));
                let e: api::Event = serde_json::from_slice(&e.expect(stick).data).unwrap();
                if e.event == "media" {
                    break;
                }
            }
        }
    }

    #[test]
    fn formatting_erases_the_stick_named_and_nothing_else_of_its_hub() {
        let f = Drives::new("format");
        f.usb("3-2:05e3:0610", "09");
        f.stick("3-2.1:0951:1666", "sda", 0, Some(11), FOTO);
        f.stick("3-2.2:0951:1666", "sdb", 16, None, "");
        f.usb("3-2.3:1532:0098", "00");
        f.stick("3-4:0951:1666", "sdc", 32, None, "");
        for held in ["3-2:05e3:0610", "3-2"] {
            let d = f.daemon(&[held]);
            let st = d.cfg.storage.as_ref().unwrap();
            let format = |device: &str, disk| d.format(me(), device, None, Some("FOTO"), disk);
            // pulled out, though others are there; another model; the hub itself; what is no drive;
            // what the seat does not have
            for (device, said) in [
                ("3-2.4:0951:1666", "is not plugged in"),
                ("3-2.1:0781:5581", "is not plugged in"),
                ("3-2:05e3:0610", "is a hub"),
                ("3-2", "is a hub"),
                ("3-2.3:1532:0098", "has no disk"),
                ("3-4:0951:1666", "is not yours"),
            ] {
                let e = why(format(device, None));
                assert!(e.contains(said), "{device}: {e}");
                assert_eq!(f.ran(), [""; 0], "{device}");
            }
            // another of the same model on the same port, since it was seen
            for stick in ["3-2.1:0951:1666", "3-2.2:0951:1666"] {
                assert_eq!(why(format(stick, Some(10))), volumes::SWAPPED);
            }
            // or since it was looked at just now (its node here is no disk, so not the one of sysfs)
            for seen in [None, Some(11)] {
                assert_eq!(why(format("3-2.1:0951:1666", seen)), volumes::SWAPPED);
            }
            assert_eq!(f.ran(), [""; 0]);
            // that one, by itself, open until the last tool is done; the other is not closed
            let other = Claim::parse("3-2.1").unwrap();
            st.as_if_mounted(&other, me().uid, Path::new("/nonexistent"));
            let r = format("3-2.2:0951:1666", None);
            assert!(r.ok, "{:?}", r.error);
            assert_eq!(
                f.ran(),
                [
                    "wipefs --all --quiet sdb (held)",
                    "sfdisk --quiet --wipe always --wipe-partitions always --label dos sdb (held)",
                    "mkfs.exfat -L FOTO sdb1 (held)",
                ]
            );
            let open: Vec<String> = d.media(me()).into_iter().map(|m| m.device).collect();
            assert_eq!(open, ["3-2.1:0951:1666"]);
        }
    }

    /// A seat remembers the device it had on a port. What is plugged there now, and what is on that, is
    /// somebody else's: the main seat's here, or another seat's.
    #[test]
    fn what_took_the_place_of_a_seats_device_is_not_the_seats() {
        let f = Drives::new("absent");
        let (hub, stick) = ("3-2:1a40:0101", "3-2.1:0951:1666");
        f.usb(hub, "09");
        f.stick(stick, "sda", 0, None, LUKS);
        let had = "3-2:1532:0098";
        let refused = |d: &Daemon, peer, why_: &str| {
            for r in [
                d.format(peer, stick, None, None, None),
                d.unlock(peer, stick, None, &api::Passphrase("x".into())),
            ] {
                let e = why(r);
                assert!(e.contains(why_), "{e}");
            }
            assert_eq!(f.ran(), [""; 0]);
        };
        let d = f.daemon(&[had]);
        let now = holders(&d);
        assert_eq!(now[stick], (None, vec![], None));
        assert_eq!(now[hub], (None, vec![], None));
        assert_eq!(now[had].0.as_deref(), Some("desk"), "it still waits for it");
        refused(&d, me(), "is not yours");
        refused(&d, ROOT, "is not on a seat");
        // shared, the same
        let d = f.daemon(&[]);
        share_of(&d, had, &["desk"]);
        assert_eq!(holders(&d)[stick], (None, vec![], None));
        refused(&d, me(), "is not yours");
        // another seat has the hub there now
        let d = f.daemon(&[had]);
        seat_of(&d, "tv", Some("root".into()), &[hub]);
        let its = (Some("tv".into()), vec![], Some(hub.into()));
        assert_eq!(holders(&d)[stick], its);
        refused(&d, me(), "is not yours");
        let r = d.format(ROOT, stick, None, None, None);
        assert!(r.ok, "{:?}", r.error);
    }

    /// A USB 3 connector is two ports, and what is in it shows up on either.
    #[test]
    fn a_usb3_stick_is_found_by_the_port_it_is_in() {
        let f = Drives::new("usb3");
        f.connector(("3-2", "4-2"));
        f.usb("3-4:05e3:0610", "09");
        f.usb("4-4:05e3:0620", "09");
        f.connector(("3-4", "4-4"));
        f.connector(("3-4.1", "4-4.1"));
        f.stick("4-2:0951:1666", "sda", 0, None, LUKS);
        f.stick("4-4.1:0951:1666", "sdb", 16, None, LUKS);
        // the seat has the port of the first, and the other half of the second's hub
        let d = f.daemon(&["3-2", "3-4:05e3:0610"]);
        for (named, disk) in [
            ("3-2", "sda"),
            ("4-2", "sda"),
            ("4-2:0951:1666", "sda"),
            ("3-4.1", "sdb"),
            ("4-4.1:0951:1666", "sdb"),
        ] {
            let r = d.unlock(me(), named, None, &api::Passphrase("x".into()));
            assert!(r.ok, "{named}: {:?}", r.error);
            let ran = f.ran();
            let open = format!("cryptsetup open --type luks --tries 1 {disk}1 ");
            assert!(ran[0].starts_with(&open), "{named}: {ran:?}");
            let r = d.format(me(), named, None, None, None);
            assert!(r.ok, "{named}: {:?}", r.error);
            let ran = f.ran();
            assert!(
                ran.contains(&format!("mkfs.exfat {disk}1 (held)")),
                "{named}: {ran:?}"
            );
        }
        for hub in ["3-4", "4-4"] {
            let e = why(d.format(me(), hub, None, None, None));
            assert!(e.contains("is a hub"), "{hub}: {e}");
        }
    }

    #[test]
    fn a_stick_others_have_too_is_formatted_by_an_admin() {
        let f = Drives::new("shared");
        f.stick("3-2:0951:1666", "sda", 0, None, LUKS);
        let format = |d: &Daemon, peer| d.format(peer, "3-2:0951:1666", None, None, None);
        let nobody = || Some("nobody".to_string());
        for (with, said) in [
            (vec!["desk", "tv"], "is shared: an admin formats it"),
            (vec!["desk:ro"], "is shared: an admin formats it"),
            (vec!["tv"], "is not yours"),
        ] {
            let d = f.daemon(&[]);
            seat_of(&d, "tv", nobody(), &[]);
            share_of(&d, "3-2:0951:1666", &with);
            let e = why(format(&d, me()));
            assert!(e.contains(said), "{with:?}: {e}");
            assert_eq!(f.ran(), [""; 0], "{with:?}");
            let r = format(&d, ROOT);
            assert!(r.ok, "{with:?}: {:?}", r.error);
            assert_eq!(f.ran().len(), 3);
        }
        // the only one who has it, and may write
        let d = f.daemon(&[]);
        share_of(&d, "3-2:0951:1666", &["desk"]);
        assert!(format(&d, me()).ok);
    }

    #[test]
    fn a_stick_with_files_open_is_not_formatted() {
        let f = Drives::new("open");
        let stick = "3-2:0951:1666";
        f.stick(stick, "sda", 0, None, FOTO);
        let d = f.daemon(&[stick]);
        let st = d.cfg.storage.as_ref().unwrap();
        let door = f.root.join("run/user-media/me/FOTO");
        st.as_if_mounted(&Claim::parse(stick).unwrap(), me().uid, &door);
        std::fs::create_dir_all(f.root.join("proc/42/fd")).unwrap();
        std::os::unix::fs::chown(f.root.join("proc/42"), Some(me().uid), None).unwrap();
        f.write("proc/42/comm", "soffice.bin\n");
        std::os::unix::fs::symlink(door.join("a.odt"), f.root.join("proc/42/fd/3")).unwrap();
        let e = why(d.format(me(), stick, None, None, None));
        assert_eq!(e, "open in soffice.bin (42): close it first");
        assert_eq!(f.ran(), [""; 0]);
    }

    #[test]
    fn a_card_reader_is_formatted_when_one_card_is_in_it() {
        let f = Drives::new("slots");
        let reader = "3-2:05e3:0749";
        f.stick(reader, "sda", 0, None, "");
        f.slot("3-2", 1, ("sdb", 16), None, "");
        let d = f.daemon(&[reader]);
        let size = |disk: &str, n: u32, sectors: &str| {
            f.write(&format!("{}/size", Drives::disk("3-2", n, disk)), sectors)
        };
        let format = || d.format(me(), reader, None, None, None);
        assert!(why(format()).contains("several disks"));
        size("sda", 0, "0\n");
        assert!(format().ok);
        assert!(f.ran().contains(&"mkfs.exfat sdb1 (held)".to_string()));
        size("sdb", 1, "0\n");
        assert_eq!(why(format()), format!("there is no card in {reader}"));
        assert_eq!(f.ran(), [""; 0]);
    }

    /// Whatever else the daemon is at, a seat that starts for one.
    #[test]
    fn a_card_is_let_go_of_while_something_else_moves() {
        let f = Drives::new("card-moves");
        let reader = "3-2:05e3:0749";
        f.stick(reader, "sda", 0, Some(14), FOTO);
        let d = f.daemon(&[reader]);
        let _moving = d.assigning.lock().unwrap();
        let st = d.cfg.storage.as_ref().unwrap();
        let door = Path::new("/nonexistent");
        st.as_if_mounted(&Claim::parse(reader).unwrap(), me().uid, door);
        let disk = Drives::disk("3-2", 0, "sda");
        f.write("dev/sda", "");
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while f.read(&format!("{disk}/../../delete")).is_empty() {
            assert!(std::time::Instant::now() < end, "still mounted");
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// `devices` tells which disk is in a drive, and what of it `share` and `assign` go by.
    #[test]
    fn devices_say_the_disk_and_what_it_was_given_with() {
        let f = Drives::new("claims");
        let hub = "3-2:05e3:0610";
        f.usb(hub, "09");
        f.stick("3-2.1:0951:1666", "sda", 0, Some(11), LUKS);
        f.stick("3-4:0781:5581", "sdb", 16, Some(12), LUKS);
        f.slot("3-4", 1, ("sdc", 32), Some(13), "");
        f.write(&format!("{}/size", Drives::disk("3-4", 1, "sdc")), "0\n");
        let on = |c: &str| Some(c.to_string());
        let seat = f.daemon(&[hub, "3-4"]);
        let desk = || Some("desk".to_string());
        let now = holders(&seat);
        assert_eq!(now[hub], (desk(), vec![], None));
        assert_eq!(now["3-2.1:0951:1666"], (desk(), vec![], on(hub)));
        assert_eq!(now["3-4:0781:5581"], (desk(), vec![], on("3-4")));
        let disks: Vec<Vec<(u64, u64)>> = (seat.devices().devices.unwrap().iter())
            .map(|x| x.disks.iter().map(|b| (b.seq, b.size)).collect())
            .collect();
        assert_eq!(
            disks,
            [vec![], vec![(11, 64 << 20)], vec![(12, 64 << 20), (13, 0)]]
        );
        // shared: ended by that, not by the stick
        let d = f.daemon(&[]);
        for (stick, claim) in [("3-2.1:0951:1666", hub), ("3-4:0781:5581", "3-4")] {
            share_of(&d, claim, &["desk"]);
            assert_eq!(holders(&d)[stick], (None, vec!["desk".into()], on(claim)));
            let e = d.share(ROOT, stick, &[], false).unwrap_err().1;
            assert!(e.contains("unshare it first"), "{e}");
            d.shares.lock().unwrap().clear();
        }
    }

    /// A `format` in the middle of its last tool, which goes on once `go` is there.
    fn formatting(f: &Drives, d: &Arc<Daemon>, named: &str) -> thread::JoinHandle<Response> {
        // (not for ever: what waits for it in turn must fail, not hang)
        let wait = "for i in $(seq 300); do [ -e GO ] && break; sleep 0.05; done";
        let go = f.root.join("go").display().to_string();
        f.on("mkfs.exfat", &wait.replace("GO", &go));
        let format = {
            let (d, named) = (Arc::clone(d), named.to_string());
            thread::spawn(move || d.format(ROOT, &named, None, None, None))
        };
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while !std::fs::read_to_string(f.root.join("ran")).is_ok_and(|r| r.contains("mkfs")) {
            assert!(std::time::Instant::now() < end, "{named}");
            thread::sleep(Duration::from_millis(20));
        }
        format
    }

    /// While a drive is formatted what would replug it is refused, and it is formatted once; and what is
    /// being replugged is not formatted.
    #[test]
    fn nothing_moves_a_drive_while_it_is_formatted() {
        let f = Drives::new("moves");
        let (hub, stick, other) = ("3-2:05e3:0610", "3-2.1:0951:1666", "3-4:0781:5581");
        f.usb(hub, "09");
        f.stick(stick, "sda", 0, None, LUKS);
        f.stick(other, "sdb", 16, None, LUKS);
        let d = f.daemon(&[hub]);
        share_of(&d, other, &["desk"]);
        let go = f.root.join("go");
        {
            let mut may = d.policy.write().unwrap();
            may.admins.push("root".into());
            may.users.push("nobody".into());
        }
        let start = |claim: &str| {
            let (screen, claim) = (["DP-1".to_string()], [claim.to_string()]);
            d.authorize(ROOT, "tv", Some("nobody"), &screen, &claim, false)
        };
        for (named, claim, ended) in [(stick, hub, false), (other, other, true)] {
            let format = formatting(&f, &d, named);
            let said = format!("{named} is being formatted: wait until it is ready");
            let desk = ["desk".to_string()];
            let tries = [
                start(claim).unwrap_err(),
                d.assign(ROOT, claim, None).unwrap_err().1,
                d.share(ROOT, claim, &desk, false).unwrap_err().1,
                d.share(ROOT, claim, &[], false).unwrap_err().1,
                why(d.format(ROOT, named, None, None, None)),
                why(d.unlock(ROOT, named, None, &api::Passphrase("x".into()))),
            ];
            assert!(tries.iter().all(|t| *t == said), "{tries:?}");
            std::fs::write(&go, "").unwrap();
            assert!(format.join().unwrap().ok);
            assert_eq!(f.ran().len(), 3, "{named}");
            std::fs::remove_file(&go).unwrap();
            // and then it may
            if ended {
                let r = d.share(ROOT, claim, &[], false);
                assert!(!r.is_err_and(|e| e.1.contains("formatted")));
            }
        }
        // (its seat ends, say)
        let hold = (d.cfg.storage.as_ref().unwrap()).hold(&[Claim::parse(hub).unwrap()]);
        let e = why(d.format(ROOT, stick, None, None, None));
        assert_eq!(e, format!("{stick} is being moved: try again in a moment"));
        assert_eq!(f.ran(), [""; 0]);
        drop(hold);
        std::fs::write(&go, "").unwrap();
        assert!(d.format(ROOT, stick, None, None, None).ok);
    }

    /// A daemon that stops tells its seats at once, whatever is being formatted; it ends once that is ready,
    /// and nothing else is begun.
    #[test]
    fn a_daemon_that_stops_ends_its_seats_and_then_waits_for_a_format() {
        let f = Drives::new("stops");
        let (stick, other) = ("3-2:0951:1666", "3-4:0781:5581");
        f.stick(stick, "sda", 0, None, LUKS);
        f.stick(other, "sdb", 16, None, LUKS);
        let d = f.daemon(&[stick, other]);
        let (told, tell) = pipe().unwrap();
        for e in d.seats.lock().unwrap().values_mut() {
            if let State::Running { stop, .. } = &mut e.state {
                *stop = tell.try_clone().unwrap();
            }
        }
        let format = formatting(&f, &d, stick);
        let stop = {
            let d = Arc::clone(&d);
            thread::spawn(move || d.stop_all())
        };
        let mut p = libc::pollfd {
            fd: told.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        assert_eq!(unsafe { libc::poll(&mut p, 1, 5000) }, 1, "not told");
        assert_eq!(
            why(d.format(ROOT, other, None, None, None)),
            "hyprseatd is stopping"
        );
        // the seat has ended
        d.seats.lock().unwrap().clear();
        d.gone.notify_all();
        thread::sleep(Duration::from_millis(500));
        assert!(!stop.is_finished());
        std::fs::write(f.root.join("go"), "").unwrap();
        assert!(format.join().unwrap().ok);
        stop.join().unwrap();
        assert_eq!(f.ran().len(), 3);
    }

    /// Somebody who signs out with a shared webcam open loses it: its hub is replugged, but not while a stick
    /// on it is being formatted, and not before the others on it are unmounted.
    #[test]
    fn the_end_of_a_share_waits_for_a_stick_to_be_formatted() {
        // a node of the test's own, a terminal
        // SAFETY: plain calls; the name fits, and is a string once it is written.
        let (terminal, name) = unsafe {
            let (fd, mut name) = (libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY), [0; 64]);
            if fd < 0 || libc::ptsname_r(fd, name.as_mut_ptr(), name.len()) != 0 {
                eprintln!("there are no terminals here: not tried");
                return;
            }
            let name = std::ffi::CStr::from_ptr(name.as_ptr()).to_str().unwrap();
            (OwnedFd::from_raw_fd(fd), name.to_string())
        };
        let f = Drives::new("share-ends");
        let (hub, stick) = ("3-2:05e3:0610", "3-2.1:0951:1666");
        f.usb(hub, "09");
        f.stick(stick, "sda", 0, None, "");
        f.link(f.webcam("3-2.2:046d:0825"), &name);
        f.stick("3-2.3:0781:5581", "sdb", 16, None, FOTO);
        let port = f.port("3-2");
        // one of theirs has it open
        f.link("proc/42/fd/3", &name);
        std::os::unix::fs::chown(f.root.join("proc/42"), Some(me().uid), None).unwrap();
        let d = f.daemon(&[]);
        seat_of(&d, "tv", Some("nobody".into()), &[]);
        share_of(&d, hub, &["desk", "tv"]);
        // (as every 2 s)
        let round = || {
            let _one = d.assigning.lock().unwrap();
            d.sync_shared();
        };
        let has_it = || -> Vec<usize> {
            (d.granted.lock().unwrap().values())
                .map(|(_, users)| users.len())
                .collect()
        };
        round();
        assert_eq!(has_it(), [2]);
        let st = d.cfg.storage.as_ref().unwrap();
        let open = Claim::parse("3-2.3").unwrap();
        st.as_if_mounted(&open, me().uid, std::path::Path::new("/nonexistent"));
        let drive = input::present(&d.cfg.host, &Claim::parse(stick).unwrap()).unwrap();
        let formatting = st.formatting(&drive).ok();
        assert!(formatting.is_some());
        if let State::Running { live, .. } = &d.seats.lock().unwrap()["seat-hyprseat-desk"].state {
            *live.user.lock().unwrap() = None;
        }
        for _ in 0..2 {
            round();
            assert_eq!((has_it(), f.read(&port)), (vec![2], "0".into()));
            assert_eq!(st.media().len(), 1);
        }
        drop(formatting);
        thread::scope(|s| {
            s.spawn(round);
            for (writes, there) in [("1", false), ("0", true)] {
                let end = std::time::Instant::now() + Duration::from_secs(4);
                while f.read(&port) != writes {
                    assert!(std::time::Instant::now() < end, "the port: {writes}");
                    thread::sleep(Duration::from_millis(20));
                }
                assert!(st.media().is_empty(), "still mounted");
                match there {
                    true => f.link("sys/bus/usb/devices/3-2", &Drives::dir("3-2")),
                    false => std::fs::remove_file(f.root.join("sys/bus/usb/devices/3-2")).unwrap(),
                }
            }
        });
        assert_eq!(has_it(), [1]);
        drop(terminal);
    }

    #[test]
    fn a_drive_is_named_by_itself_not_by_the_hub_or_port_its_seat_has() {
        let f = Drives::new("names");
        f.usb("3-2:05e3:0610", "09");
        f.stick("3-2.1:0951:1666", "sda", 0, Some(11), LUKS);
        f.stick("3-4:0781:5581", "sdb", 16, Some(12), LUKS);
        let d = f.daemon(&["3-2:05e3:0610", "3-4"]);
        let named: Vec<(String, String)> = d
            .media(me())
            .into_iter()
            .map(|m| (m.device, m.dev))
            .collect();
        let dev = |n: &str| f.root.join("dev").join(n).display().to_string();
        assert_eq!(
            named,
            [
                ("3-2.1:0951:1666".to_string(), dev("sda1")),
                ("3-4:0781:5581".to_string(), dev("sdb1")),
            ]
        );
        // what is in an encrypted volume is on the stick too
        let inside = "sys/devices/virtual/block/dm-3";
        f.write(&format!("{inside}/dev"), "254:3\n");
        std::fs::create_dir_all(f.root.join(inside).join("slaves")).unwrap();
        let sda1 = f.root.join(Drives::dir("3-2.1"));
        let sda1 = sda1.join("3-2.1:1.0/host6/target6:0:0/6:0:0:0/block/sda/sda1");
        std::os::unix::fs::symlink(&sda1, f.root.join(inside).join("slaves/sda1")).unwrap();
        for sysfs in [&sda1, &f.root.join(inside)] {
            let on = storage::drive_of(&d.cfg.host, sysfs).unwrap();
            assert_eq!(on.id.port, "3-2.1", "{}", sysfs.display());
        }
        assert!(storage::drive_of(&d.cfg.host, Path::new("/sys/block/x")).is_none());
    }

    /// Whoever runs the tests is an admin, and the login screens' account.
    fn lets_me_start(d: &Daemon) {
        let name = my_name();
        let mut p = d.policy.write().unwrap();
        p.admins = vec![name.clone()];
        p.greeter = Some(name);
    }

    /// Someone else's seat, whoever is there.
    fn also_at(d: &Arc<Daemon>, seat: &str, user: &str) {
        let end = || pipe().unwrap().1;
        let name = format!("seat-hyprseat-{seat}");
        let entry = Entry {
            spec: Spec {
                name: name.clone(),
                user: None,
                outputs: Vec::new(),
                devices: Vec::new(),
                owner: 0,
            },
            state: State::Running {
                stop: end(),
                wake: end(),
                control: end(),
                live: Arc::new(Live {
                    user: Mutex::new((!user.is_empty()).then(|| user.to_string())),
                    ..Default::default()
                }),
            },
        };
        d.seats.lock().unwrap().insert(name, entry);
    }

    #[test]
    fn who_is_at_which_seat_is_told_only_to_who_they_are() {
        let f = Drives::new("claim");
        let d = f.daemon(&[]); // whoever runs the tests is at the seat "desk"
        let me = my_name();
        also_at(&d, "tv", "");
        let tv = Port {
            d: Arc::clone(&d),
            id: "seat-hyprseat-tv".into(),
            name: "tv".into(),
            outputs: Vec::new(),
            owner: 0,
        };
        let account = |u: &str| crate::seat::Daemon::account(&tv, u).map(|u| u.name);
        assert!(account(&me).unwrap_err().contains("may not use"));
        d.policy.write().unwrap().users = vec![me.clone()];
        // their name alone says nothing of where they are, and changes nothing of the seat
        assert_eq!(account(&me).as_deref(), Ok(me.as_str()));
        let at_tv = || d.seats.lock().unwrap()["seat-hyprseat-tv"].user();
        assert_eq!(at_tv(), None);
        let claim = || crate::seat::Daemon::claim(&tv, &me);
        assert!(claim().unwrap_err().contains("already using seat desk"));
        assert_eq!(at_tv(), None);
        d.seats.lock().unwrap().remove("seat-hyprseat-desk");
        assert_eq!(claim(), Ok(()));
        assert_eq!(at_tv(), Some(me));
    }

    #[test]
    fn who_the_policy_loses_is_kept_off_while_they_are_at_their_seat() {
        let f = Drives::new("kept-off");
        let d = f.daemon(&[]);
        also_at(&d, "tv", "guest");
        let users = |guest| {
            let policy = Policy {
                users: if guest { vec!["guest".into()] } else { vec![] },
                greeter: Some("greeter".into()),
                ..Policy::default()
            };
            Daemon::kept_off(&policy, d.seated())
        };
        let me = my_name(); // at "desk", whatever the policy says
        assert_eq!(users(true), ["guest", "greeter", &me]);
        assert_eq!(users(false), ["greeter", &me, "guest"]);
        d.seats.lock().unwrap().remove("seat-hyprseat-tv");
        assert_eq!(users(false), ["greeter", &me]);
        // and nothing is written before the service has started
        d.sync_seated();
        assert_eq!(*d.limited.lock().unwrap(), None);
        d.sync_polkit();
        let first = d.limited.lock().unwrap().clone().unwrap();
        also_at(&d, "tv", "guest");
        d.sync_seated();
        let mut now = d.limited.lock().unwrap().clone().unwrap();
        assert_eq!(now.pop().as_deref(), Some("guest"));
        assert_eq!(now, first);
    }

    #[test]
    fn who_is_removed_from_the_policy_at_their_seat_gains_nothing() {
        let f = Drives::new("removed");
        let (policy, rules) = (f.root.join("policy.conf"), f.root.join("polkit.rules"));
        let d = f.daemon_with(&[], Some(policy.clone()), Some(rules.clone()));
        let me = my_name(); // at the seat "desk"
        let with_them = Policy {
            admins: vec!["root".into()],
            users: vec![me.clone()],
            ..Policy::default()
        };
        with_them.save(&policy).unwrap();
        *d.policy.write().unwrap() = with_them;
        d.sync_polkit();
        let kept_off = |who: &[String]| crate::polkit::in_place(&rules, who);
        let me = [me];
        assert!(kept_off(&me));
        let r = d.edit_policy(ROOT, false, "user", &me[0]);
        assert!(r.ok, "{:?}", r.error);
        assert_eq!(d.policy().users, [""; 0]);
        assert!(kept_off(&me), "they are still there");
        // they sign out: the service sees it by itself
        d.seats.lock().unwrap().remove("seat-hyprseat-desk");
        let until = Instant::now() + Duration::from_secs(20);
        while !kept_off(&[]) {
            assert!(Instant::now() < until, "still kept off");
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Every account may ask the service, and each connection costs it a thread and a descriptor.
    #[test]
    fn nobody_keeps_the_others_from_the_service() {
        let f = Drives::new("places");
        f.write("policy.conf", "");
        let d = f.daemon_with(&[], Some(f.root.join("policy.conf")), None);
        let (mine, too_many) = ("you have too many", "the service has too many");
        let take = |uid: u32, n: usize| -> Vec<Place> {
            let one = |_| Place::take(&d, uid).map_err(|why| format!("{uid}: {why}"));
            (0..n).map(one).collect::<Result<_, _>>().unwrap()
        };
        let refused = |uid: u32, why: &str| {
            let said = Place::take(&d, uid).err().unwrap_or("served");
            assert!(said.starts_with(why), "{uid}: {said}");
        };
        // accounts nobody has: 0 and 1 are admins'
        let user = |n: usize| 3_000_000_000 + n as u32;
        d.admins.lock().unwrap().extend([user(0), user(1)]);
        let mut open: Vec<Vec<Place>> = Vec::new();
        let accounts = CLIENTS_OF_OTHERS / CLIENTS;
        for n in 2..2 + accounts {
            open.push(take(user(n), CLIENTS));
        }
        refused(user(2), mine);
        // one who has none is not to blame: the log says it of everybody, and once
        refused(user(1000), too_many);
        let said = {
            let clients = d.clients.lock().unwrap();
            let of = clients.of.iter().filter(|(_, (_, said))| *said);
            (clients.full, of.map(|(uid, _)| *uid).collect())
        };
        assert_eq!(said, (true, vec![user(2)]));
        // whoever may change things is served, and is not counted among them
        for uid in [0, user(0), user(1)] {
            open.push(take(uid, CLIENTS_OF_AN_ADMIN));
            refused(uid, mine);
        }
        // who goes leaves their places
        open.remove(0);
        open.push(take(user(1000), CLIENTS));
        refused(user(1000), mine);
        refused(user(2), too_many);

        // an admin made now is served as one
        let r = d.edit_policy(ROOT, true, "admin", &my_name());
        assert!(r.ok, "{:?}", r.error);
        open.push(take(me().uid, CLIENTS + 1));
        drop(open);
        assert!(d.clients.lock().unwrap().of.is_empty());
        assert!(!take(user(2), 1).is_empty());
        assert!(!d.clients.lock().unwrap().full, "said again the next time");
    }

    /// The same as whoever asks finds it, with connections: the tests' own account's (root's in CI).
    #[test]
    fn who_has_too_many_connections_is_told() {
        let f = Drives::new("clients");
        let d = f.daemon(&[]);
        // SAFETY: a plain query.
        let uid = unsafe { libc::getuid() };
        let most = if uid == 0 {
            CLIENTS_OF_AN_ADMIN
        } else {
            CLIENTS
        };
        let hello = serde_json::to_vec(&Request {
            v: api::VERSION,
            op: Op::Hello,
        })
        .unwrap();
        let hello = |sock: &OwnedFd| -> Response {
            let five = Some(Duration::from_secs(5));
            let r = unix::ask(sock, &hello, api::MAX_MESSAGE, five).unwrap();
            serde_json::from_slice(&r.data).unwrap()
        };
        let ask = || {
            let (ours, theirs) = unix::seqpacket_pair().unwrap();
            d.admit(ours);
            let r = hello(&theirs);
            (r.ok.then_some(theirs), r.error.map(|e| e.message))
        };
        let mut taken: Vec<_> = (2..most).map(|_| Place::take(&d, uid).unwrap()).collect();
        let (one, two) = (ask().0.unwrap(), ask().0.unwrap());
        let (served, why) = ask();
        assert!(served.is_none());
        assert!(why.unwrap().starts_with("you have too many connections"));
        // those served are still heard, and one that ends leaves its place
        assert!(hello(&one).ok);
        drop(two);
        let until = Instant::now() + Duration::from_secs(10);
        while ask().0.is_none() {
            assert!(Instant::now() < until);
        }
        drop(one);
        taken.clear();
        while !d.clients.lock().unwrap().of.is_empty() {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Those who are not admins are counted together: an admin watches whatever they do.
    #[test]
    fn an_admin_watches_when_the_others_have_filled_it() {
        let f = Drives::new("watchers");
        let d = f.daemon(&[]);
        let mut held = Vec::new();
        for uid in 3_000_000_000u32.. {
            let (ours, theirs) = unix::seqpacket_pair().unwrap();
            held.push(theirs);
            if d.events.add(ours, uid, false).is_err() {
                break;
            }
        }
        let watch = || {
            let (ours, theirs) = unix::seqpacket_pair().unwrap();
            let served = Arc::clone(&d);
            let served = thread::spawn(move || served.client(ours, me()));
            let watch = serde_json::to_vec(&Request {
                v: api::VERSION,
                op: Op::Watch,
            });
            unix::send(&theirs, &watch.unwrap(), &[]).unwrap();
            let r = unix::recv(&theirs, api::MAX_MESSAGE, Some(Duration::from_secs(10)));
            let r: Response = serde_json::from_slice(&r.unwrap().data).unwrap();
            (r, served, theirs)
        };
        let (r, served, theirs) = watch();
        assert_eq!(why(r), "too many watchers");
        drop(theirs);
        served.join().unwrap();
        lets_me_start(&d);
        let (r, served, theirs) = watch();
        assert!(r.ok, "{:?}", r.error);
        served.join().unwrap();
        // and it is kept: its events come
        let now = unix::recv(&theirs, api::MAX_MESSAGE, Some(Duration::from_millis(1)));
        assert!(!now.is_ok_and(|e| e.hangup()));
    }

    /// The login screen's account lends the computer's screens, and changes nothing.
    #[test]
    fn only_admins_recover() {
        let f = Drives::new("recover");
        let d = f.daemon(&[]);
        for lender in [false, true] {
            if lender {
                d.policy.write().unwrap().lenders = vec![my_name()];
                assert_eq!(d.may_provide(me()), Ok(true));
            }
            let e = why(d.recover_op(me()));
            assert!(e.contains("is not an admin"), "{e}");
        }
    }

    #[test]
    fn a_seat_is_arranged_by_who_is_at_it() {
        let f = Drives::new("arranged");
        let d = f.daemon(&[]);
        also_at(&d, "tv", "guest");
        let place = || api::Place {
            position: Some("0x0".into()),
            ..Default::default()
        };
        let put = |seat: &str, n: usize| {
            let output = format!("DP-{n}");
            d.layout(me(), seat, Some(&output), Some(place()), false)
        };
        // another's: neither its keyboard nor its screens, not even to look
        for r in [
            d.keyboard(me(), "tv", None, None, false),
            d.keyboard(me(), "tv", None, None, true),
            d.layout(me(), "tv", None, None, false),
            put("tv", 1),
        ] {
            assert_eq!(why(r), "tv is not your seat");
        }
        assert!(d.keyboard(me(), "desk", None, None, false).ok);
        // their own, and only so many: they write the service's memory
        for n in 0..MOST_PLACES {
            let r = put("desk", n);
            assert!(r.ok, "{n}: {:?}", r.error);
        }
        assert!(why(put("desk", MOST_PLACES)).contains("forget one first"));
        assert!(put("desk", 3).ok, "one that is there may move");
        assert!(d.layout(me(), "desk", Some("DP-3"), None, true).ok);
        assert!(put("desk", MOST_PLACES).ok);
        assert_eq!(d.memory.lock().unwrap().layouts["desk"].len(), MOST_PLACES);
    }

    #[test]
    fn who_follows_a_desktop_leaves_it_to_the_next() {
        let f = Drives::new("next");
        let d = f.daemon(&[]);
        // (a socket's path has 107 characters at most, and TMPDIR may be long)
        std::fs::create_dir_all(f.root.join("hypr/1")).unwrap();
        let socket = f.root.join("hypr/1/.socket2.sock");
        let socket = unix::listen_stream(&socket, 0o600).unwrap();
        // SAFETY: a plain query.
        let uid = unsafe { libc::getuid() };
        let desk = crate::layout::Instance::new(&f.root, "1", uid).unwrap();
        let next = String::from("the next one's");
        d.following.lock().unwrap().insert("desk".into(), next);
        let (told, end) = mpsc::channel();
        let service = Arc::downgrade(&d);
        thread::spawn(move || {
            Daemon::follow(service, "desk", &desk);
            told.send(())
        });
        // what is left of the desktop before goes on, and says something now and then
        let events = unix::accept(&socket).unwrap();
        unix::send(&events, b"workspace>>2\n", &[]).unwrap();
        assert_eq!(end.recv_timeout(Duration::from_secs(10)), Ok(()));
    }

    #[test]
    fn of_two_keyboards_that_leave_together_the_main_seat_keeps_one() {
        let f = Drives::new("together");
        f.keyboard("3-1:046d:c31c", 1);
        f.keyboard("3-3:046d:c52b", 3);
        let d = f.daemon(&[]);
        f.takes(&d, &[("3-1", 1), ("3-3", 3)]);
        // as the interface moves two that are picked: one request each, at the same time
        let go = Arc::new(std::sync::Barrier::new(2));
        let moves = ["3-1:046d:c31c", "3-3:046d:c52b"].map(|device| {
            let (d, go) = (Arc::clone(&d), Arc::clone(&go));
            thread::spawn(move || {
                go.wait();
                d.assign(ROOT, device, Some("desk"))
            })
        });
        let mut said: Vec<_> = moves.into_iter().map(|t| t.join().unwrap()).collect();
        said.sort_by_key(|r| r.is_err());
        assert_eq!(said[0], Ok(None));
        assert_eq!(said[1], Err((ErrorKind::Refused, main_keeps("keyboard"))));
        assert_eq!(input::main_inputs(&d.cfg.host).len(), 1);
    }

    #[test]
    fn a_seat_that_starts_has_its_keyboard_already_when_another_is_moved() {
        let f = Drives::new("starting");
        f.keyboard("3-1:046d:c31c", 1);
        f.keyboard("3-3:046d:c52b", 3);
        let d = f.daemon(&[]);
        lets_me_start(&d);
        d.seats.lock().unwrap().clear();
        let start = |seat: &str, device: &str| {
            let out = [format!("{seat}-screen")];
            d.authorize(me(), seat, None, &out, &[device.to_string()], false)
                .map(|s| s.name)
        };
        assert_eq!(start("tv", "3-1:046d:c31c"), Ok("seat-hyprseat-tv".into()));
        // udev does not say so yet
        assert_eq!(input::main_inputs(&d.cfg.host).len(), 2);
        assert_eq!(start("couch", "3-3:046d:c52b"), Err(main_keeps("keyboard")));
    }

    /// A share is listed before its device moves, which takes its time: the port is turned off, and on
    /// again. Whoever starts a seat meanwhile does not get the other keyboard.
    #[test]
    fn a_seat_does_not_start_with_the_last_keyboard_as_the_other_one_is_shared() {
        let f = Drives::new("sharing");
        f.keyboard("3-1:046d:c31c", 1);
        f.keyboard("3-3:046d:c52b", 3);
        let port = f.port("3-1");
        let d = f.daemon(&[]);
        lets_me_start(&d);
        let d2 = Arc::clone(&d);
        let share = thread::spawn(move || d2.share(ROOT, "3-1:046d:c31c", &["desk".into()], false));
        let off = || f.read(&port) == "1";
        let until = Instant::now() + Duration::from_secs(10);
        while !off() {
            assert!(Instant::now() < until && !share.is_finished());
            thread::sleep(Duration::from_millis(1));
        }
        let out = ["tv-screen".to_string()];
        let other = ["3-3:046d:c52b".to_string()];
        let start = d.authorize(me(), "tv", None, &out, &other, false);
        assert_eq!(start.map(|s| s.name), Err(main_keeps("keyboard")));
        assert_eq!(
            input::main_inputs(&d.cfg.host).len(),
            2,
            "udev says both are"
        );
        // the port does as it is told, until the share has ended
        let there = f.root.join("sys/bus/usb/devices/3-1");
        let dir = std::fs::read_link(&there).unwrap();
        while !share.is_finished() {
            match (off(), there.exists()) {
                (true, true) => std::fs::remove_file(&there).unwrap(),
                (false, false) => std::os::unix::fs::symlink(&dir, &there).unwrap(),
                _ => thread::sleep(Duration::from_millis(1)),
            }
        }
        let _ = share.join().unwrap();
    }

    #[test]
    fn the_last_keyboard_is_not_shared_away() {
        let f = Drives::new("share");
        f.keyboard("3-1:046d:c31c", 1);
        let d = f.daemon(&[]);
        // with the main seat among them too: what is shared types for nobody
        for with in [&["desk"][..], &["seat0", "desk"]] {
            let with: Vec<String> = with.iter().map(|w| w.to_string()).collect();
            assert_eq!(
                d.share(ROOT, "3-1:046d:c31c", &with, false),
                Err((ErrorKind::Refused, main_keeps("keyboard"))),
                "{with:?}"
            );
        }
    }

    #[test]
    fn a_seat_does_not_start_with_what_is_shared() {
        let f = Drives::new("start-shared");
        f.usb("3-2:05e3:0610", "09");
        f.usb("3-2.1:0951:1666", "00");
        let d = f.daemon(&[]);
        lets_me_start(&d);
        d.shares.lock().unwrap().push(Share {
            claim: Claim::parse("3-2.1:0951:1666").unwrap(),
            owner: 0,
            with: vec![("seat0".into(), false)],
        });
        for device in ["3-2.1:0951:1666", "3-2:05e3:0610", "3-2"] {
            let out = ["HDMI-A-1".to_string()];
            let e = d
                .authorize(me(), "tv", None, &out, &[device.to_string()], false)
                .unwrap_err();
            assert!(e.ends_with("is shared: unshare it first"), "{e}");
        }
        assert_eq!(d.seats.lock().unwrap().len(), 1, "only the one there was");
    }

    #[test]
    fn paired_bluetooth_devices_are_listed_once_and_nobodys_off_ones_to_admins_only() {
        let paired: Vec<Paired> = (3..=5)
            .map(|n| Paired {
                claim: parse_device(&format!("bt:02:00:00:5e:00:0{n}")).unwrap(),
                name: format!("Test Keyboard {n}"),
                kinds: vec!["keyboard".into()],
            })
            .collect();
        let off = |id: &str, seat| Device {
            present: false,
            ..device(id, seat, &[])
        };
        let mut list = vec![
            // connected
            device("bt:02:00:00:5e:00:03", None, &[]),
            // a seat's, off
            off("bt:02:00:00:5e:00:04", Some("tv")),
        ];
        let shares = [Share {
            claim: parse_device("bt:02:00:00:5e:00:05").unwrap(),
            owner: 0,
            with: vec![("seat-hyprseat-tv".into(), false)],
        }];
        list.extend(paired_off(paired, &list, &shares, &[]));
        let of = |list: &[Device]| -> Vec<(String, bool)> {
            list.iter().map(|d| (d.id.clone(), d.present)).collect()
        };
        assert_eq!(
            of(&list),
            [
                ("bt:02:00:00:5e:00:03".to_string(), true),
                ("bt:02:00:00:5e:00:04".to_string(), false),
                ("bt:02:00:00:5e:00:05".to_string(), false),
            ]
        );
        let last = &list[2];
        assert_eq!(
            (last.name.as_str(), &last.seat, last.selectable),
            ("Test Keyboard 5", &None, true)
        );
        assert_eq!(
            (&last.kinds, &last.shared),
            (&vec!["keyboard".to_string()], &vec!["tv".to_string()])
        );
        // their seat's, off or not, is theirs to see; nobody's is not while it is off
        assert_eq!(
            of(&devices_seen_by(list.clone(), &["tv".to_string()])),
            [
                ("bt:02:00:00:5e:00:03".to_string(), true),
                ("bt:02:00:00:5e:00:04".to_string(), false),
            ]
        );
        assert_eq!(
            of(&devices_seen_by(list, &["desk".to_string()])),
            [("bt:02:00:00:5e:00:03".to_string(), true)]
        );
    }

    /// The two halves of a hub, on the ports of `Drives::hubs_connector`.
    const HALVES: (&str, &str) = ("3-7:2109:2815", "3-8:2109:0815");

    /// A hub of the seat's whose one half is off: it is the other one that is there to take, to move
    /// or to share. The service knew the two from before it started.
    #[test]
    fn either_half_of_a_hub_is_the_hub() {
        let f = Drives::new("halves");
        f.hubs_connector();
        let (this, other) = HALVES;
        f.usb(this, "09");
        let d = f.daemon_that_knows(&[other]);
        f.takes(&d, &[]);
        let has = |d: &Daemon| {
            d.seats.lock().unwrap()["seat-hyprseat-desk"]
                .spec
                .devices
                .len()
        };
        let rows = d.devices().devices.unwrap();
        assert_eq!(
            (rows[0].id.as_str(), rows[0].seat.as_deref()),
            (this, Some("desk"))
        );
        // the seat's: moved to where it is, nothing moves; then to the main desktop
        let desk = || Ok(Some("seat-hyprseat-desk".to_string()));
        assert_eq!(d.assign(ROOT, this, Some("desk")), desk());
        assert_eq!(has(&d), 1);
        assert_eq!(d.assign(ROOT, this, None), desk());
        assert_eq!(has(&d), 0);
        // shared, by the one, and no longer, by the other (off, nothing needs to be plugged again)
        std::fs::remove_file(f.root.join("sys/bus/usb/devices/3-7")).unwrap();
        let shared = |d: &Daemon| {
            d.shares
                .lock()
                .unwrap()
                .iter()
                .map(|s| s.claim.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(d.share(ROOT, other, &["desk".into()], false), Ok(()));
        assert_eq!(d.share(ROOT, this, &["seat0".into()], false), Ok(()));
        assert_eq!(shared(&d), [other]);
        assert_eq!(d.share(ROOT, this, &[], false), Ok(()));
        assert_eq!(shared(&d), [""; 0]);
    }

    /// A hub claimed while it was off can turn out to have a half that is built in. Nobody takes it
    /// again, by either of its names; by either it is given back, shared with others and shared no more.
    #[test]
    fn a_hub_with_a_half_built_in_can_be_given_back() {
        let (this, other) = HALVES;
        for by in [this, other] {
            let f = Drives::new("builtinhalf");
            f.hubs_connector();
            let d = f.daemon_that_knows(&[]);
            assert_eq!(d.share(ROOT, this, &["desk".into()], false), Ok(()));
            // (the half that is built in comes first: what is not there needs no replug)
            f.usb(other, "09");
            f.write(&format!("{}/removable", Drives::dir("3-8")), "fixed");
            let shared = || {
                let shares = d.shares.lock().unwrap();
                shares.first().map(|s| s.describe().join(" "))
            };
            assert_eq!(d.share(ROOT, by, &["seat0".into()], false), Ok(()));
            assert_eq!(shared().as_deref(), Some("seat0"));
            assert_eq!(d.share(ROOT, by, &[], false), Ok(()));
            assert_eq!(shared(), None);
            // a seat has it, from when it was off too
            let desk = "seat-hyprseat-desk";
            let claim = Claim::parse(this).unwrap();
            let has = |new: Option<Claim>| {
                let mut seats = d.seats.lock().unwrap();
                let devices = &mut seats.get_mut(desk).unwrap().spec.devices;
                devices.extend(new);
                devices.len()
            };
            assert_eq!(has(Some(claim)), 1);
            f.takes(&d, &[]);
            assert_eq!(d.assign(ROOT, by, None), Ok(Some(desk.into())));
            assert_eq!(has(None), 0);
            // nobody's now
            let no = format!("refused: {other} is built in");
            let no = (ErrorKind::Refused, no);
            assert_eq!(d.assign(ROOT, by, Some("desk")), Err(no.clone()));
            assert_eq!(d.assign(ROOT, by, None), Err(no.clone()));
            assert_eq!(d.share(ROOT, by, &[], false), Err(no.clone()));
            assert_eq!(d.share(ROOT, by, &["desk".into()], false), Err(no));
        }
    }

    /// Whoever is at the seat hears that the hub left it, whichever half it was moved by; and not that
    /// it came, when it was there already.
    #[test]
    fn who_loses_a_hub_is_told_whatever_it_is_called() {
        let (this, other) = HALVES;
        for (had, by) in [(this, this), (this, other), (other, this)] {
            for (to, told) in [(None, &["device-removed"][..]), (Some("desk"), &[])] {
                let f = Drives::new("told");
                f.hubs_connector();
                f.usb(this, "09");
                f.usb(other, "09");
                let d = f.daemon(&[had]);
                f.takes(&d, &[]);
                let (device, seat) = (by.to_string(), to.map(String::from));
                let r = d.handle(ROOT, Op::Assign { device, seat }, vec![]);
                assert!(r.ok, "{:?}", r.error);
                let kinds = d.notices.of(me().uid).into_iter().map(|n| n.kind);
                assert_eq!(kinds.collect::<Vec<_>>(), told, "{had} by {by} to {to:?}");
            }
        }
    }

    /// The app names a hub by the faster of its halves, a seat or a share by the one it was claimed by,
    /// a setup by either: it is the same hub, and nothing ends for it to be so.
    #[test]
    fn a_setup_knows_a_hub_by_either_half() {
        let (this, other) = HALVES;
        for (had, by) in [(this, other), (other, this)] {
            for shared in [false, true] {
                let f = Drives::new("setuphub");
                f.hubs_connector();
                f.usb(this, "09");
                f.usb(other, "09");
                let seats = if shared { vec![] } else { vec![had] };
                let d = f.daemon(&seats);
                lets_me_start(&d);
                let mut shares = Vec::new();
                if shared {
                    shares.push(by.to_string());
                    d.shares.lock().unwrap().push(Share {
                        claim: Claim::parse(had).unwrap(),
                        owner: 0,
                        with: vec![("seat-hyprseat-desk".into(), false)],
                    });
                }
                let r = d.setup_save(me(), "tv", &["desk".into()], &shares, &[], "manual");
                assert!(r.ok, "{:?}", r.error);
                let r = d.edit_setups(|list| {
                    let s = &mut list[0];
                    let devices = s.seats.iter_mut().flat_map(|s| &mut s.devices);
                    for d in devices.chain(s.shares.iter_mut().map(|s| &mut s.device)) {
                        assert_eq!(d, had);
                        *d = by.into();
                    }
                    Ok(())
                });
                assert!(r.ok, "{:?}", r.error);
                assert_eq!(d.setups_now().current.as_deref(), Some("tv"));
                assert_eq!(d.setup_apply(me(), "tv", 1, false).problems, Some(vec![]));
                let has = match d.shares.lock().unwrap().first() {
                    Some(s) => s.claim.to_string(),
                    None => d.running_seats()[0].devices[0].clone(),
                };
                assert_eq!(has, had);
            }
        }
    }

    /// A hub shared while it was off has two halves once it is there: what is on the one nobody named
    /// is shared too.
    #[test]
    fn what_is_shared_is_all_of_a_hub_once_it_is_there() {
        let f = Drives::new("sharedhub");
        f.hubs_connector();
        let d = f.daemon(&[]);
        let (other, hub) = HALVES;
        assert_eq!(d.share(ROOT, hub, &["desk".into()], false), Ok(()));
        let named = || {
            let rules = input::rules_path(&d.cfg.host, SHARED);
            input::parse_rules(&std::fs::read_to_string(rules).unwrap())
        };
        let claims =
            |all: &[&str]| -> Vec<Claim> { all.iter().map(|c| Claim::parse(c).unwrap()).collect() };
        assert_eq!(named(), claims(&[hub]));
        f.usb(other, "09");
        f.usb(hub, "09");
        // (its own round: every 2 s)
        let until = Instant::now() + Duration::from_secs(5);
        while named().len() < 2 && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(named(), claims(&[other, hub]));
    }

    /// A seat's thread can be at something else, or at what it was asked for longer than expected. Who
    /// asked hears what became of it, and not before.
    #[test]
    fn a_seat_does_what_it_is_asked_or_says_that_it_does_not() {
        let live = Arc::new(Live::default());
        let (_asked, control) = pipe().unwrap();
        let give_back = seat::Request::GiveBack(Claim::parse("3-8:0951:1666").unwrap());
        let go = || ask(&live, &control, give_back.clone());
        // never begun: it is not done later either
        assert_eq!(go(), Err("the seat does not answer".into()));
        assert!(live.requests.lock().unwrap().waiting.is_empty());
        // begun, and long at it; the second time it ends meanwhile
        let l = Arc::clone(&live);
        let seat = thread::spawn(move || {
            for ends in [false, true] {
                let begun = loop {
                    let r = std::mem::take(&mut l.requests.lock().unwrap().waiting);
                    if !r.is_empty() {
                        break r;
                    }
                    thread::sleep(Duration::from_millis(5));
                };
                thread::sleep(PATIENCE * 3);
                if !ends {
                    let _ = begun[0].1.send(Ok(()));
                }
            }
        });
        assert_eq!(go(), Ok(()));
        assert_eq!(go(), Err("the seat ended".into()));
        seat.join().unwrap();
        live.requests.lock().unwrap().closed = true;
        assert_eq!(go(), Err("the seat is ending".into()));
    }

    /// What is shared is there to read while a busy seat is asked for one of its devices.
    #[test]
    fn nobody_waits_for_a_seat_that_is_asked_for_a_device() {
        let f = Drives::new("busyseat");
        f.usb("3-2:05e3:0610", "09");
        f.hub_port("3-2", 5);
        let webcam = "3-2.5:046d:085e";
        std::fs::create_dir_all(f.root.join("rules")).unwrap();
        let d = f.daemon(&[webcam]);
        let (_asked, end) = pipe().unwrap();
        let mut seats = d.seats.lock().unwrap();
        let live = match &mut seats.get_mut("seat-hyprseat-desk").unwrap().state {
            State::Running { control, live, .. } => {
                *control = end;
                Arc::clone(live)
            }
            State::Starting => unreachable!(),
        };
        drop(seats);
        let d2 = Arc::clone(&d);
        let share = thread::spawn(move || d2.share(ROOT, webcam, &["seat0".into()], false));
        while live.requests.lock().unwrap().waiting.is_empty() {
            thread::sleep(Duration::from_millis(1));
        }
        let from = Instant::now();
        assert!(d.shares.lock().unwrap().is_empty());
        assert!(from.elapsed() < PATIENCE / 2, "{:?}", from.elapsed());
        let e = share.join().unwrap().unwrap_err().1;
        assert!(e.ends_with("the seat does not answer"), "{e}");
        let has = || {
            d.seats.lock().unwrap()["seat-hyprseat-desk"]
                .spec
                .devices
                .len()
        };
        assert_eq!((has(), d.shares.lock().unwrap().len()), (1, 0));
        // it gives it back, and another seat starts with it before it is shared
        let (desk, tv) = ("seat-hyprseat-desk", "seat-hyprseat-tv");
        let d2 = Arc::clone(&d);
        let answers = thread::spawn(move || loop {
            let asked = live.requests.lock().unwrap().waiting.pop();
            if let Some((_, reply)) = asked {
                let mut seats = d2.seats.lock().unwrap();
                let spec = seats[desk].spec.clone();
                let state = State::Starting;
                seats.insert(tv.into(), Entry { spec, state });
                return reply.send(Ok(())).unwrap();
            }
            thread::sleep(Duration::from_millis(1));
        });
        let e = d
            .share(ROOT, webcam, &["seat0".into()], false)
            .unwrap_err()
            .1;
        assert_eq!(e, format!("{webcam} belongs to another seat now"));
        answers.join().unwrap();
        assert_eq!((has(), d.shares.lock().unwrap().len()), (0, 0));
        let mut seats = d.seats.lock().unwrap();
        let spec = seats.remove(tv).unwrap().spec;
        seats.get_mut(desk).unwrap().spec = spec;
        drop(seats);
        // the seat answers now
        f.takes(&d, &[]);
        assert_eq!(d.share(ROOT, webcam, &["seat0".into()], false), Ok(()));
        assert_eq!((has(), d.shares.lock().unwrap().len()), (0, 1));
    }

    #[test]
    fn a_setup_that_does_not_start_by_itself_says_why() {
        let f = Drives::new("notstarted");
        for (n, port) in [(1, "3-1"), (3, "3-3"), (5, "3-5")] {
            f.keyboard(&format!("{port}:046d:c31c"), n);
        }
        let d = f.daemon(&[]);
        lets_me_start(&d);
        let mut setup = f.setup(
            &d,
            &[("tv", "3-1:046d:c31c"), ("couch", "3-3:046d:c31c")],
            &[],
        );
        setup.seats[1].outputs = vec!["DP-3".into()];
        // (that is of what the seats are told: this is for whoever set the setup up)
        d.memory.lock().unwrap().settings.notices = false;
        let (asked, go) = Drives::provider(&d);
        go.send(()).unwrap();
        d.autostart(setup, "a test");
        assert_eq!(asked.recv().unwrap(), "tv");
        let until = Instant::now() + STARTS_WITHIN * 3;
        while d.notices.of(me().uid).len() < 2 && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        let said: Vec<_> = (d.notices.of(me().uid).into_iter())
            .map(|n| (n.kind, n.name, n.seat.unwrap(), n.reason.unwrap()))
            .collect();
        let one = |seat: &str, why: &str| {
            let (kind, name) = ("not-started".to_string(), "evening".to_string());
            (kind, name, seat.to_string(), why.to_string())
        };
        assert_eq!(
            said,
            [
                one("tv", "the display provider: no screen to lend"),
                one("couch", "DP-3 is not connected"),
            ]
        );
        assert!(d.starting.lock().unwrap().is_empty());
    }

    /// One of its seats runs already, as somebody started it: nothing is left to start, and there is
    /// nothing to say.
    #[test]
    fn a_setup_leaves_a_seat_that_runs_as_it_is() {
        let f = Drives::new("runsalready");
        f.keyboard("3-1:046d:c31c", 1);
        f.keyboard("3-3:046d:c31c", 3);
        let d = f.daemon(&[]);
        lets_me_start(&d);
        let setup = f.setup(&d, &[("desk", "3-1:046d:c31c")], &[]);
        let runs = d.running_seats();
        assert_ne!(runs, setup.seats);
        d.autostart(setup, "a test");
        let from = Instant::now();
        while !d.starting.lock().unwrap().is_empty() {
            assert!(from.elapsed() < STARTS_WITHIN, "it goes on being tried");
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(d.notices.of(me().uid).len(), 0);
        assert_eq!(d.running_seats(), runs);
    }

    /// Deleted or changed while its first seat starts, a setup goes no further.
    #[test]
    fn a_setup_deleted_while_it_starts_stops_there() {
        let f = Drives::new("deleted");
        for (n, port) in [(1, "3-1"), (3, "3-3"), (5, "3-5")] {
            f.keyboard(&format!("{port}:046d:c31c"), n);
        }
        f.usb("3-2:05e3:0610", "09");
        f.hub_port("3-2", 5);
        std::fs::create_dir_all(f.root.join("rules")).unwrap();
        let d = f.daemon(&[]);
        lets_me_start(&d);
        let seats = [("tv", "3-1:046d:c31c"), ("couch", "3-3:046d:c31c")];
        let setup = f.setup(&d, &seats, &["3-2.5:046d:085e"]);
        let (asked, go) = Drives::provider(&d);
        d.autostart(setup, "a test");
        assert_eq!(asked.recv().unwrap(), "tv");
        assert!(d.setup_delete(me(), "evening").ok);
        go.send(()).unwrap();
        let next = asked.recv_timeout(STARTS_WITHIN + Duration::from_secs(3));
        assert!(next.is_err(), "{next:?} started too");
        assert!(d.shares.lock().unwrap().is_empty());
        assert_eq!(d.notices.of(me().uid).len(), 0);
    }

    /// An admin who does not wait, and applies the setup by hand while it is tried for the last time,
    /// is not told that it did not start.
    #[test]
    fn a_setup_applied_by_hand_no_longer_starts_by_itself() {
        let f = Drives::new("byhand");
        for (n, port) in [(1, "3-1"), (5, "3-5")] {
            f.keyboard(&format!("{port}:046d:c31c"), n);
        }
        let d = f.daemon(&[]);
        d.seats.lock().unwrap().clear();
        lets_me_start(&d);
        let setup = f.setup(&d, &[("tv", "3-1:046d:c31c")], &[]);
        let (asked, go) = Drives::provider(&d);
        d.autostart(setup, "a test");
        assert_eq!(asked.recv().unwrap(), "tv");
        let d2 = Arc::clone(&d);
        let apply = thread::spawn(move || d2.setup_apply(me(), "evening", 1, false));
        thread::sleep(STARTS_WITHIN + Duration::from_millis(500));
        go.send(()).unwrap();
        assert_eq!(asked.recv().unwrap(), "tv", "the one who applies it");
        go.send(()).unwrap();
        let problems = apply.join().unwrap().problems.unwrap();
        assert_eq!(problems.len(), 1, "{problems:?}");
        thread::sleep(Duration::from_secs(1));
        assert_eq!(d.notices.of(me().uid).len(), 0);
    }

    /// The share of a device that a seat of the setup has ends first, and what the setup shares is
    /// made once: what an admin does with it later stays.
    #[test]
    fn a_setup_ends_shares_before_and_makes_its_own_once() {
        let f = Drives::new("setupshares");
        f.usb("3-2:05e3:0610", "09");
        f.hub_port("3-2", 5);
        f.hub_port("3-2", 6);
        std::fs::create_dir_all(f.root.join("rules")).unwrap();
        let d = f.daemon(&[]);
        lets_me_start(&d);
        for e in d.seats.lock().unwrap().values_mut() {
            e.spec.owner = me().uid;
        }
        let (keys, webcam) = ("3-2.6:046d:c31c", "3-2.5:046d:085e");
        let setup = f.setup(&d, &[("tv", keys)], &[webcam]);
        assert_eq!(d.share(me(), keys, &["desk".into()], false), Ok(()));
        let (asked, go) = Drives::provider(&d);
        go.send(()).unwrap();
        let problems = d.bring_up(me(), &setup, &setup.seats);
        assert_eq!(asked.try_recv().as_deref(), Ok("tv"), "{problems:?}");
        let shared = || -> Vec<String> {
            let shares = d.shares.lock().unwrap();
            shares.iter().map(|s| s.claim.to_string()).collect()
        };
        assert_eq!(shared(), [webcam]);
        // by itself: made as it starts; the admin ends it; another seat of it comes
        assert_eq!(d.share(me(), webcam, &[], false), Ok(()));
        let (mut shares, mut audio) = (setup.shares.clone(), Vec::new());
        shares.push(api::SetupShare {
            device: keys.into(),
            with: vec!["couch".into()],
        });
        let problems = d.make(me(), &mut shares, &mut audio, true);
        assert_eq!(
            problems,
            [format!("sharing {keys}: no seat seat-hyprseat-couch")]
        );
        assert_eq!(shared(), [webcam]);
        assert_eq!(d.share(me(), webcam, &[], false), Ok(()));
        d.make(me(), &mut shares, &mut audio, true);
        assert_eq!(shared(), [""; 0]);
    }

    /// A seat that waits for its screen hears at once of what may give it one, as it asks by itself
    /// more and more seldom: the login screen, somebody who signs in and can lend it, a screen that
    /// comes on.
    #[test]
    fn a_seat_that_waits_is_woken() {
        use std::io::Read;
        let f = Drives::new("woken");
        let status = "sys/class/drm/card1-HDMI-A-1/status";
        f.write(status, "disconnected\n");
        let d = f.daemon(&[]);
        let (woken, end) = pipe().unwrap();
        let mut seats = d.seats.lock().unwrap();
        let desk = seats.get_mut("seat-hyprseat-desk").unwrap();
        desk.spec.owner = me().uid;
        match &mut desk.state {
            State::Running { wake, .. } => *wake = end,
            State::Starting => unreachable!(),
        }
        drop(seats);
        let mut woken = std::fs::File::from(woken);
        let mut hears = |within| {
            let hears = unix::readable(&woken, Some(within)).unwrap();
            if hears {
                woken.read_exact(&mut [0]).unwrap();
            }
            hears
        };
        let mut lends = |who| {
            let (ours, theirs) = unix::seqpacket_pair().unwrap();
            let d = Arc::clone(&d);
            let client = thread::spawn(move || d.client(ours, me()));
            let ask = Request {
                v: api::VERSION,
                op: Op::Provide,
            };
            unix::send(&theirs, &serde_json::to_vec(&ask).unwrap(), &[]).unwrap();
            assert!(hears(Duration::from_secs(5)), "{who}");
            client.join().unwrap();
        };
        d.policy.write().unwrap().lenders = vec![User::name_of(me().uid).unwrap()];
        lends("the login screen");
        lets_me_start(&d);
        lends("a provider");
        // (the service looks every 2 s; what it sees first was there before)
        let screen = ["connected", "disconnected", "connected"];
        let round = Duration::from_millis(3000);
        assert!(screen.iter().any(|s| {
            f.write(status, s);
            hears(round)
        }));
    }

    /// A screen that comes on wakes the seats that wait; one of a seat's that the main desktop takes
    /// back when an attempt fails does not.
    #[test]
    fn a_screen_more_is_one_to_ask_for() {
        let screen = |name: &str, connected, enabled| outputs::Connector {
            name: name.into(),
            card: "card1".into(),
            connected,
            enabled,
            monitor: None,
            mode: None,
        };
        let held = BTreeSet::from(["DP-1".to_string()]);
        let more = |before: [(bool, bool); 2], now: [(bool, bool); 2]| {
            let all = |s: [(bool, bool); 2]| {
                [
                    screen("DP-1", s[0].0, s[0].1),
                    screen("DP-2", s[1].0, s[1].1),
                ]
            };
            more_screens(&all(before), &all(now), &held)
        };
        let (off, dark, on) = ((false, false), (true, false), (true, true));
        assert!(more([off, on], [dark, on]), "plugged in");
        assert!(more([dark, dark], [dark, on]), "the main desktop's on");
        assert!(
            !more([dark, on], [on, on]),
            "the seat's, back on the main desktop"
        );
        assert!(!more([on, on], [dark, off]));
        assert!(!more([dark, on], [dark, on]));
        assert!(more_screens(&[], &[screen("DP-3", true, false)], &held));
    }
}
