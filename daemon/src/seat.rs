//! A secondary seat: isolated input, a lease of some of the primary session's outputs, and a
//! supervised compositor that gets both as descriptors: the login screen (as the greeter account),
//! then the desktop of the user who logged in (B); or directly a user's desktop (`start --user`).
//!
//! `start` either returns a running seat or undoes everything it did. A running seat is watched by
//! `run`, which forwards the lease's comings and goings to the compositor, logs users in and out,
//! and ends the seat when a stop request (or a compositor that cannot be replaced) says so.
//! `Seat::stop` undoes everything, in the reverse order of `start`.

use crate::channels::{Agent, AgentEvent, Card, Supervisor};
use crate::greeter::{self, SddmConfig};
use crate::handover::{self, SeatRecord};
use crate::input::{self, Claim, Host, NodeIdentity};
use crate::sddm::{self, DaemonMessage, GreeterMessage};
use crate::secret::Secret;
use crate::unix;
use std::collections::BTreeMap;
use std::ffi::CString;
use std::fmt;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum Error {
    Refused(String),
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused(m) => write!(f, "refused: {m}"),
            Error::Failed(m) => write!(f, "failed: {m}"),
        }
    }
}

impl From<input::Error> for Error {
    fn from(e: input::Error) -> Self {
        match e {
            input::Error::Refused(m) => Error::Refused(m),
            e => Error::Failed(e.to_string()),
        }
    }
}

fn failed(what: &str) -> impl FnOnce(io::Error) -> Error + '_ {
    move |e| Error::Failed(format!("{what}: {e}"))
}

pub type Result<T> = std::result::Result<T, Error>;

/// What the daemon needs to know to run seats, beyond the policy.
#[derive(Clone, Debug)]
pub struct Config {
    pub host: Host,
    /// The compositor B runs.
    pub hyprland: PathBuf,
    /// Seat logs live here (root's, 0755).
    pub run_dir: PathBuf,
    /// hyprseat-session, which opens B's PAM session and runs B in it.
    pub session_helper: PathBuf,
    /// Where the PAM service files are, instead of /etc/pam.d (tests).
    pub pam_confdir: Option<PathBuf>,
    /// The login screen's greeter (SDDM's), and SDDM's settings for it.
    pub greeter: PathBuf,
    pub sddm: SddmConfig,
    /// The polkit rule that keeps seat users from stopping the computer; None: not written (tests).
    pub polkit_rules: Option<PathBuf>,
    /// The system bus's policy that keeps seat users off BlueZ; None: not written (tests).
    pub bus_policy: Option<PathBuf>,
    /// The audio broker, if the daemon runs one.
    pub audio: Option<std::sync::Arc<crate::broker::Broker>>,
    /// Mounts the filesystems of seats and shares; None: none are mounted (tests without it).
    pub storage: Option<std::sync::Arc<crate::storage::Storage>>,
    /// Where the setups are kept; None: no setups.
    pub setups: Option<PathBuf>,
    /// What the daemon remembers between runs (devices seen, seats' numbers and colours, settings
    /// for the whole computer); None: remembered only while it runs (tests).
    pub memory: Option<PathBuf>,
    /// hyprseat-overlay, which shows a seat's name on its screens.
    pub overlay: PathBuf,
    /// hyprseat-app, which starts Hyprseat's interface (`--panel --background`: the icon, the
    /// panel, the notices) in the desktop of whoever signs in at a seat; None: not started.
    pub panel: Option<PathBuf>,
    /// This computer's own login screen, which admins may put on Hyprseat's compositor; None:
    /// this daemon leaves SDDM alone.
    pub login_screen: Option<crate::greeter::LoginScreen>,
}

/// Hyprseat's desktop (`apps::desktop_config`) for a user without a Hyprland configuration of
/// their own, written for this seat: its path; None when they have one, or without Hyprseat's
/// interface (its launcher is the desktop's).
fn default_desktop(cfg: &Config, seat: &str, u: &User) -> Result<Option<PathBuf>> {
    let Some(app) = &cfg.panel else {
        return Ok(None);
    };
    if crate::apps::has_own_config(&u.home) {
        return Ok(None);
    }
    let lua = crate::apps::desktop_config(app, &crate::apps::Keyboard::system());
    let path = cfg.run_dir.join(format!("{seat}.desktop.lua"));
    write_root_file(&path, &lua, 0o644).map_err(failed("desktop config"))?;
    Ok(Some(path))
}

/// The PAM service of logins from the login screen (`hyprseat`, without authentication, is the
/// one of sessions the policy authorizes by itself).
pub const LOGIN_SERVICE: &str = "hyprseat-login";

/// A request for a seat, already authorized.
#[derive(Clone, Debug)]
pub struct Spec {
    pub name: String,
    /// None: the seat shows a login screen.
    pub user: Option<User>,
    /// Leased together: those connected now, the others as they are connected.
    pub outputs: Vec<String>,
    /// What the seat holds of the USB tree (devices, hubs, ports).
    pub devices: Vec<Claim>,
    /// Who asked: only they (or root) may stop it.
    pub owner: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
}

impl User {
    pub fn by_name(name: &str) -> Option<User> {
        let c = CString::new(name).ok()?;
        // SAFETY: getpwnam_r with buffers we own; the result points into them.
        lookup(|pw, buf, len, out| unsafe { libc::getpwnam_r(c.as_ptr(), pw, buf, len, out) })
    }

    pub fn name_of(uid: u32) -> Option<String> {
        // SAFETY: as in by_name.
        lookup(|pw, buf, len, out| unsafe { libc::getpwuid_r(uid, pw, buf, len, out) })
            .map(|u| u.name)
    }
}

/// The reentrant passwd lookups: the daemon looks users up from several threads at once.
fn lookup(
    f: impl Fn(*mut libc::passwd, *mut libc::c_char, usize, *mut *mut libc::passwd) -> libc::c_int,
) -> Option<User> {
    let mut buf = vec![0 as libc::c_char; 4096];
    loop {
        // SAFETY: passwd is plain data, filled by f.
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut out = std::ptr::null_mut();
        match f(&mut pw, buf.as_mut_ptr(), buf.len(), &mut out) {
            libc::ERANGE if buf.len() < 1 << 20 => buf.resize(buf.len() * 2, 0),
            0 if !out.is_null() => {
                // SAFETY: on success the strings point into buf, NUL-terminated.
                let s = |p: *const libc::c_char| {
                    unsafe { std::ffi::CStr::from_ptr(p) }
                        .to_string_lossy()
                        .into_owned()
                };
                return Some(User {
                    name: s(pw.pw_name),
                    uid: pw.pw_uid,
                    gid: pw.pw_gid,
                    home: s(pw.pw_dir).into(),
                });
            }
            _ => return None,
        }
    }
}

/// A seat name as the API uses it: `[a-z0-9-]`, which makes the logind seat `seat-hyprseat-<name>`.
pub fn seat_id(name: &str) -> Option<String> {
    // the daemon's own: where shared devices are
    if name == "shared" {
        return None;
    }
    let id = format!("seat-hyprseat-{name}");
    input::valid_seat(&id).then_some(id)
}

/// Output names as compositors spell them (`HDMI-A-1`, `DP-2`, `Virtual-1`).
pub fn valid_output(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The most outputs a seat can have (the lease agent's limit).
pub const MAX_OUTPUTS: usize = 16;

/// A seat's outputs: at least one, at most `MAX_OUTPUTS`, each named once.
pub fn check_outputs(outputs: &[String]) -> std::result::Result<(), String> {
    if outputs.is_empty() {
        return Err("a seat needs an output".into());
    }
    if outputs.len() > MAX_OUTPUTS {
        return Err(format!("a seat has {MAX_OUTPUTS} outputs at most"));
    }
    for (i, o) in outputs.iter().enumerate() {
        if !valid_output(o) {
            return Err(format!("bad output name {o:?}"));
        }
        if outputs[..i].contains(o) {
            return Err(format!("{o} is named twice"));
        }
    }
    Ok(())
}

/// One input device given to a compositor: our copy of its descriptor, so we can revoke it.
struct GivenInput {
    id: u32,
    fd: OwnedFd,
    device: Claim,
    node: NodeIdentity,
}

/// A supervised compositor on the seat: the login screen or a user's desktop.
struct Compositor {
    /// None when a previous daemon started it (`Seat::adopt`): not our child, `pidfd` watches it.
    child: Option<Child>,
    /// Its session helper's, which leads the session's process group.
    pid: u32,
    supervisor: Supervisor,
    pidfd: OwnedFd,
    inputs: Vec<GivenInput>,
    /// The protocol's input ids are never reused.
    next_input: u32,
    /// Nodes it ignored (libinput declined them): not offered again.
    declined: Vec<NodeIdentity>,
    /// What it understands beyond the base protocol (its HELLO).
    features: u32,
    /// It runs a configuration Hyprseat wrote (see `Live::ours`).
    ours: bool,
    /// The cards it was given a lease of, by slot (the protocol's number for a card: the first
    /// one draws for the others), and whether it holds that lease now.
    cards: Vec<(Card, bool)>,
}

/// What the daemon asks of a running seat, answered on the channel that comes with it.
#[derive(Debug)]
pub enum Request {
    /// The device becomes the seat's: isolated, replugged, given to the compositor.
    Take(Claim),
    /// The device goes back to seat0: taken from the compositor, released, replugged.
    GiveBack(Claim),
}

pub type Reply = mpsc::Sender<std::result::Result<(), String>>;

/// What others may read of a running seat (`status`, uniqueness checks).
#[derive(Debug, Default)]
pub struct Live {
    /// The compositor drives the output now: false while the seat waits for the primary session.
    pub leased: AtomicBool,
    /// The login screen is showing.
    pub greeter: AtomicBool,
    /// The user the seat runs for (or is logging in), if any.
    pub user: Mutex<Option<String>>,
    /// The compositor's session helper, 0 if none.
    pub pid: AtomicU32,
    /// Requests for the seat's thread, which a byte on its control pipe announces.
    pub requests: Mutex<Vec<(Request, Reply)>>,
    /// What its screens show while a compositor of it starts and ends; None: black (the
    /// transition setting is off). The daemon keeps it up to date.
    pub splash: Mutex<Option<crate::show::Splash>>,
    /// Back from a suspend: the seat's compositor restores its outputs (the wake byte announces
    /// it).
    pub resumed: AtomicBool,
    /// Its compositor runs a configuration Hyprseat wrote (its login screen, or Hyprseat's
    /// desktop): the seat's keyboard is put in it.
    pub ours: AtomicBool,
}

/// What a seat asks of the daemon while it runs.
pub trait Daemon {
    /// The daemon's end of a new lease agent for the seat's output, from its owner's provider.
    fn new_agent(&self) -> io::Result<OwnedFd>;
    /// Someone logs in on the seat: allowed (policy, not on another seat), and from now on this
    /// seat's user. Err: why not, for the login screen.
    fn claim(&self, user: &str) -> std::result::Result<User, String>;
    /// The seat as it is now, between two of the events it handles: kept for a daemon after this
    /// one (`Seat::handover`, docs/design/restart.md). Nothing by default.
    fn keep(&self, _seat: &Seat) {}
}

/// The login screen's end of the SDDM protocol.
struct Greeter {
    account: User,
    socket: PathBuf,
    listener: OwnedFd,
    conn: Option<OwnedFd>,
    buf: Vec<u8>,
}

pub struct Seat {
    pub spec: Spec,
    compositor: Option<Compositor>,
    /// The lease agent in the primary session; None while the seat waits for its output (the
    /// primary session is gone).
    agent: Option<Agent>,
    live: Arc<Live>,
    /// Our input isolation is in place.
    isolated: bool,
    /// When the seat last asked for a new agent by itself (not woken by a provider).
    last_retry: Option<Instant>,
    /// Present on a seat with a login screen (started without a user).
    greeter: Option<Greeter>,
    /// udev's events: a device of the seat may have come back (a replug, a resume).
    udev: Option<OwnedFd>,
    /// How long each step of the start (then of the stop) took, for the log: where a slow start
    /// or stop spends its time.
    pub phases: Phases,
}

const EVIOCREVOKE: libc::c_ulong = 0x4004_4591; // _IOW('E', 0x91, int)

/// The card a DRM descriptor is of (its device number), None if it is not one.
fn drm_card(fd: &OwnedFd) -> Option<Card> {
    // SAFETY: stat is plain data, fstat fills it.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fd is open.
    let ok = unsafe {
        libc::fstat(fd.as_raw_fd(), &mut st) == 0
            && st.st_mode & libc::S_IFMT == libc::S_IFCHR
            && libc::major(st.st_rdev) == 226
    };
    ok.then_some(st.st_rdev)
}

/// The steps of a start and how long each took.
#[derive(Debug, Default)]
pub struct Phases {
    steps: Vec<(&'static str, Duration)>,
    since: Option<Instant>,
}

impl Phases {
    /// Starts timing the next step.
    pub fn begin(&mut self) {
        self.since = Some(Instant::now());
    }

    /// Ends the step begun last, under `name`, and begins the next.
    pub fn mark(&mut self, name: &'static str) {
        let now = Instant::now();
        if let Some(t) = self.since {
            self.steps.push((name, now - t));
        }
        self.since = Some(now);
    }

    /// "3.6 s: input 0.1, session 2.2, lease 1.1, devices 0.2".
    pub fn summary(&self) -> String {
        let total: Duration = self.steps.iter().map(|(_, d)| *d).sum();
        let steps: Vec<String> = self
            .steps
            .iter()
            .map(|(n, d)| format!("{n} {:.2}", d.as_secs_f64()))
            .collect();
        format!("{:.2} s: {}", total.as_secs_f64(), steps.join(", "))
    }
}

/// Why `run` returned.
enum Event {
    End(String),
    /// The compositor is gone (or going).
    CompositorGone(String),
}

impl Seat {
    /// Starts a seat: the login screen if the spec names no user, otherwise that user's desktop.
    /// `agent` is our end of the agent's channel.
    pub fn start(
        cfg: &Config,
        spec: Spec,
        agent: OwnedFd,
        greeter: Option<User>,
        splash: Option<crate::show::Splash>,
    ) -> Result<Seat> {
        let mut phases = Phases::default();
        phases.begin();
        // all or nothing by itself
        let uid = spec.user.as_ref().map(|u| u.uid);
        input::isolate(&cfg.host, &spec.name, &spec.devices, uid)?;
        phases.mark("input");
        let live = Arc::new(Live::default());
        *live.user.lock().unwrap() = spec.user.as_ref().map(|u| u.name.clone());
        *live.splash.lock().unwrap() = splash;
        let mut seat = Seat {
            spec,
            compositor: None,
            agent: Some(Agent::new(agent)),
            live,
            isolated: true,
            last_retry: None,
            greeter: None,
            // without it, a device that comes back stays isolated but unused until the next login
            udev: unix::udev_monitor()
                .inspect_err(|e| eprintln!("hyprseatd: udev monitor: {e}"))
                .ok(),
            phases,
        };
        let started = match (&seat.spec.user, greeter) {
            (Some(u), _) => {
                let u = u.clone();
                spawn(cfg, &seat.spec.name, &u, Role::Desktop)
                    .and_then(|c| seat.bring_up(cfg, c))
                    .inspect(|_| seat.splash(cfg, Some(&u.name)))
                    .inspect(|_| seat.audio_follows_user(cfg, Some(u.uid)))
            }
            (None, Some(account)) => seat.show_greeter(cfg, account),
            (None, None) => Err(Error::Refused("no greeter account in the policy".into())),
        };
        if let Err(e) = started {
            seat.stop(cfg);
            return Err(e);
        }
        Ok(seat)
    }

    pub fn live(&self) -> Arc<Live> {
        Arc::clone(&self.live)
    }

    /// Opens the login screen's socket and starts its compositor.
    fn show_greeter(&mut self, cfg: &Config, account: User) -> Result<()> {
        let socket = cfg.run_dir.join(format!("{}.greeter", self.spec.name));
        let _ = fs::remove_file(&socket);
        let listener = unix::listen_stream(&socket, 0o600).map_err(failed("greeter socket"))?;
        let path = CString::new(socket.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid path; only the greeter account (and root) may connect.
        if unsafe { libc::chown(path.as_ptr(), account.uid, account.gid) } != 0 {
            return Err(failed("greeter socket")(io::Error::last_os_error()));
        }
        let command = cfg.sddm.command(&cfg.greeter, &socket);
        let lua = greeter::compositor_config(&command)
            .ok_or_else(|| Error::Failed("the greeter command cannot be quoted".into()))?;
        let config = cfg.run_dir.join(format!("{}.greeter.lua", self.spec.name));
        write_root_file(&config, &lua, 0o644).map_err(failed("greeter config"))?;
        self.greeter = Some(Greeter {
            account: account.clone(),
            socket,
            listener,
            conn: None,
            buf: Vec::new(),
        });
        let c = spawn(cfg, &self.spec.name, &account, Role::Greeter(config))?;
        self.bring_up(cfg, c)?;
        self.live.greeter.store(true, Ordering::SeqCst);
        self.splash(cfg, None);
        Ok(())
    }

    /// The seat's screen while what its compositor runs comes up: `user`'s desktop, or the login
    /// screen. It ends by itself once that draws.
    fn splash(&self, cfg: &Config, user: Option<&str>) {
        let Some(look) = self.live.splash.lock().unwrap().clone() else {
            return;
        };
        let pid = self.live.pid.load(Ordering::SeqCst);
        // the compositor says hello before its session is all there (its lock, its socket)
        let deadline = Instant::now() + Duration::from_secs(3);
        let s = loop {
            match crate::show::session_of(Path::new("/proc"), Path::new("/run/user"), pid) {
                Some(s) => break s,
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                None => {
                    eprintln!("hyprseatd: {}: no session for the splash", self.spec.name);
                    return;
                }
            }
        };
        let name = self.spec.name.trim_start_matches("seat-hyprseat-");
        let phase = if user.is_some() { "start" } else { "login" };
        if let Err(e) = crate::show::splash(
            &cfg.overlay,
            &s,
            phase,
            name,
            user,
            &look,
            &self.spec.outputs,
        ) {
            eprintln!("hyprseatd: {}: splash: {e}", self.spec.name);
        }
    }

    /// Waits for `c`'s hello, gets it the lease and the seat's input; it becomes the seat's
    /// compositor (also on failure, so that `stop` ends it).
    fn bring_up(&mut self, cfg: &Config, c: Compositor) -> Result<()> {
        self.live.ours.store(c.ours, Ordering::SeqCst);
        self.live.pid.store(c.pid, Ordering::SeqCst);
        self.compositor = Some(c);
        let c = self.compositor.as_mut().unwrap();
        c.features = c
            .supervisor
            .hello(Duration::from_secs(10))
            .map_err(failed("the compositor did not start"))?;
        // the session helper, PAM (and the user's systemd), the compositor's own start
        self.phases.mark("session");
        let agent = self.agent.as_ref().ok_or_else(|| {
            Error::Failed(format!(
                "{} is not available now",
                self.spec.outputs.join(",")
            ))
        })?;
        agent.request().map_err(failed("the agent"))?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let agent = self.agent.as_ref().unwrap();
            match agent.next(Some(left)).map_err(failed("the agent"))? {
                // the first card's lease; another card's comes while the seat runs (`agent_event`)
                Some(AgentEvent::Granted(card, lease)) => {
                    // the primary session's side: its screens off, the lease made
                    self.phases.mark("lease");
                    self.give_lease(card, lease)?;
                    self.phases.mark("handed");
                    break;
                }
                Some(AgentEvent::Denied(_)) => {
                    return Err(Error::Refused(format!(
                        "the primary session refused to lease {}",
                        self.spec.outputs.join(",")
                    )))
                }
                Some(AgentEvent::Finished(_)) => continue,
                None => {
                    return Err(Error::Failed(format!(
                        "no lease of {} within 15 s",
                        self.spec.outputs.join(",")
                    )))
                }
            }
        }
        // what is already back from the replug; the rest as udev says it comes (`run`)
        self.reconcile(cfg);
        self.phases.mark("devices");
        Ok(())
    }

    /// Hands the compositor the lease of `card`: in the card's slot, a new one for a card it has
    /// not had yet.
    fn give_lease(&mut self, card: Card, lease: OwnedFd) -> Result<()> {
        if drm_card(&lease) != Some(card) {
            return Err(Error::Failed(
                "the agent sent something that is not the DRM device it named".into(),
            ));
        }
        let Some(c) = &mut self.compositor else {
            return Ok(()); // nobody to show it: the agent keeps it until asked
        };
        let slot = match c.cards.iter().position(|(k, _)| *k == card) {
            Some(slot) => slot,
            None if c.cards.is_empty() || c.features & Supervisor::FEATURE_DRM_SLOTS != 0 => {
                c.cards.push((card, false));
                c.cards.len() - 1
            }
            None => {
                // an older compositor: the outputs of the other card stay off
                eprintln!(
                    "hyprseatd: {}: the compositor drives one graphics card: the outputs on another stay dark",
                    self.spec.name
                );
                return Ok(());
            }
        };
        c.supervisor
            .request(Supervisor::DRM_DEVICE, Some(&lease), slot as u32)
            .map_err(failed("the compositor refused the lease"))?;
        c.cards[slot].1 = true;
        self.live.leased.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Gives the compositor one evdev node; false if it ignores it: libinput takes only pointers,
    /// keyboards, touch devices and the like, and a USB device usually has other interfaces too
    /// (vendor controls, a bare `ID_INPUT` node), which every compositor ignores, A included.
    fn give_input(
        &mut self,
        path: &std::path::Path,
        device: &Claim,
        node: NodeIdentity,
    ) -> Result<bool> {
        let c = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| Error::Failed("bad node path".into()))?;
        // SAFETY: c is a valid path; the result is checked.
        let fd = unsafe {
            libc::open(
                c.as_ptr(),
                libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY,
            )
        };
        if fd < 0 {
            return Err(Error::Failed(format!(
                "{}: {}",
                path.display(),
                io::Error::last_os_error()
            )));
        }
        // SAFETY: just opened, ours.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let comp = self
            .compositor
            .as_mut()
            .expect("a compositor to give input to");
        // what we opened must be what udev isolated, not a node that came after it
        if NodeIdentity::of(path).ok() != Some(node) {
            return Ok(false);
        }
        comp.next_input += 1;
        let id = comp.next_input;
        match comp
            .supervisor
            .request(Supervisor::INPUT_ADD, Some(&fd), id)
        {
            Ok(()) => {
                comp.inputs.push(GivenInput {
                    id,
                    fd,
                    device: device.clone(),
                    node,
                });
                Ok(true)
            }
            // Aquamarine's answer when libinput declines the device (protocol: INPUT_ADD)
            Err(e) if e.raw_os_error() == Some(libc::EIO) => {
                comp.declined.push(node);
                Ok(false)
            }
            Err(e) => Err(Error::Failed(format!(
                "the compositor refused {}: {e}",
                path.display()
            ))),
        }
    }

    /// Ends the compositor and takes back everything it was given, before anything goes to the
    /// next one: its input is revoked, its process group reaped, its lease retired (the primary
    /// session revokes it).
    fn retire(&mut self) {
        let Some(mut c) = self.compositor.take() else {
            return;
        };
        for given in c.inputs.drain(..) {
            revoke(&mut c.supervisor, given);
        }
        c.end();
        self.live.pid.store(0, Ordering::SeqCst);
        self.phases.mark("session");
        if self.live.leased.swap(false, Ordering::SeqCst) {
            if let Some(agent) = &self.agent {
                let _ = agent.release();
                // every card's lease ends
                let mut held: Vec<Card> = c
                    .cards
                    .iter()
                    .filter(|(_, h)| *h)
                    .map(|(k, _)| *k)
                    .collect();
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    match agent.next(Some(left)) {
                        Ok(Some(AgentEvent::Finished(card))) => {
                            held.retain(|k| *k != card);
                            if held.is_empty() {
                                break;
                            }
                        }
                        Ok(Some(_)) => continue,
                        Ok(None) | Err(_) => {
                            eprintln!(
                                "hyprseatd: {}: the lease of {} did not end within 5 s",
                                self.spec.name,
                                self.spec.outputs.join(",")
                            );
                            break;
                        }
                    }
                }
            }
        }
        // the primary session's side: the lease ended, its screens back
        self.phases.mark("lease");
        self.live.greeter.store(false, Ordering::SeqCst);
    }

    /// Brings the compositor's input in line with the seat's devices as they are now: nodes udev
    /// isolated for the seat and not given yet are given (a device replugged, back from a resume,
    /// just assigned), nodes that are gone are taken back. Idempotent.
    fn reconcile(&mut self, cfg: &Config) {
        let Some(c) = &mut self.compositor else {
            return;
        };
        let now: Vec<(Claim, input::Node, NodeIdentity)> = self
            .spec
            .devices
            .iter()
            .flat_map(|id| {
                input::seat_evdev(&cfg.host, &self.spec.name, id)
                    .into_iter()
                    .map(move |(n, i)| (id.clone(), n, i))
            })
            .collect();
        let (keep, gone): (Vec<_>, Vec<_>) = c
            .inputs
            .drain(..)
            .partition(|g| now.iter().any(|(id, _, i)| *id == g.device && *i == g.node));
        c.inputs = keep;
        for g in gone {
            revoke(&mut c.supervisor, g);
        }
        c.declined.retain(|d| now.iter().any(|(_, _, i)| i == d));
        let new: Vec<_> = now
            .into_iter()
            .filter(|(_, _, i)| !c.inputs.iter().any(|g| g.node == *i) && !c.declined.contains(i))
            .collect();
        for (id, node, ident) in new {
            match self.give_input(&node.path, &id, ident) {
                Ok(true) => eprintln!(
                    "hyprseatd: {}: {} given ({})",
                    self.spec.name,
                    node.path.display(),
                    id.port
                ),
                Ok(false) => {}
                Err(e) => eprintln!("hyprseatd: {}: {e}", self.spec.name),
            }
        }
    }

    /// Carries out what the daemon asked (`assign`).
    fn handle_requests(&mut self, cfg: &Config) {
        let pending = std::mem::take(&mut *self.live.requests.lock().unwrap());
        for (req, reply) in pending {
            let r = match &req {
                Request::Take(id) => self.take(cfg, id),
                Request::GiveBack(id) => self.give_back(cfg, id),
            };
            eprintln!(
                "hyprseatd: {}: {req:?}: {}",
                self.spec.name,
                r.as_ref().err().map_or("done", String::as_str)
            );
            let _ = reply.send(r);
        }
    }

    fn take(&mut self, cfg: &Config, id: &Claim) -> std::result::Result<(), String> {
        if self.spec.devices.contains(id) {
            return Ok(());
        }
        let mut all = self.spec.devices.clone();
        all.push(id.clone());
        input::take(&cfg.host, &self.spec.name, &all, id, self.user_uid())
            .map_err(|e| e.to_string())?;
        self.spec.devices = all;
        self.reconcile(cfg);
        Ok(())
    }

    fn give_back(&mut self, cfg: &Config, id: &Claim) -> std::result::Result<(), String> {
        if let Some(c) = &mut self.compositor {
            let (mine, rest): (Vec<_>, Vec<_>) = c.inputs.drain(..).partition(|g| g.device == *id);
            c.inputs = rest;
            for g in mine {
                revoke(&mut c.supervisor, g);
            }
        }
        self.spec.devices.retain(|d| d != id);
        // unmounted before it is replugged, and not mounted again meanwhile
        let _hold = cfg
            .storage
            .as_ref()
            .map(|s| s.hold(std::slice::from_ref(id)));
        input::give_back(
            &cfg.host,
            &self.spec.name,
            &self.spec.devices,
            id,
            self.user_uid(),
        )
        .map_err(|e| e.to_string())
    }

    /// The uid of the user logged in on the seat (or named at start), who owns what systemd would
    /// grant a seat's user.
    fn user_uid(&self) -> Option<u32> {
        let name = self.live.user.lock().unwrap().clone()?;
        User::by_name(&name).map(|u| u.uid)
    }

    /// The seat's devices follow its user: at login what systemd would grant them becomes theirs;
    /// at logout it goes back to root, and devices the old user had nodes of are replugged, which
    /// ends every descriptor their processes (their PipeWire, say) still hold.
    /// The audio of the seat's output (from the broker) follows its user into their own PipeWire.
    fn audio_follows_user(&self, cfg: &Config, uid: Option<u32>) {
        if let Some(broker) = &cfg.audio {
            broker.seat_user(&self.spec.name, &self.spec.outputs, uid);
        }
    }

    fn devices_follow_user(&mut self, cfg: &Config, uid: Option<u32>) {
        let had: Vec<Claim> = if uid.is_none() {
            self.spec
                .devices
                .iter()
                .filter(|c| input::has_user_nodes(&cfg.host, c))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if let Err(e) = input::set_user(&cfg.host, &self.spec.name, &self.spec.devices, uid) {
            eprintln!(
                "hyprseatd: {}: devices to the new user: {e}",
                self.spec.name
            );
        }
        for c in had {
            if let Err(e) = input::replug(&cfg.host, &c) {
                eprintln!("hyprseatd: {}: {c}: {e}", self.spec.name);
            }
        }
    }

    /// The compositor loses the outputs on `card`, or on every card (the lease ended, or its
    /// agent is gone): it runs without them meanwhile, headless if it has none left.
    fn lose_output(&mut self, card: Option<Card>) -> std::result::Result<(), String> {
        let Some(c) = &mut self.compositor else {
            self.live.leased.store(false, Ordering::SeqCst);
            return Ok(());
        };
        for (slot, (k, held)) in c.cards.iter_mut().enumerate() {
            if *held && card.is_none_or(|x| x == *k) {
                *held = false;
                c.supervisor
                    .request(Supervisor::DRM_REVOKED, None, slot as u32)
                    .map_err(|e| format!("the compositor: {e}"))?;
            }
        }
        let any = c.cards.iter().any(|(_, held)| *held);
        self.live.leased.store(any, Ordering::SeqCst);
        Ok(())
    }

    /// Back from a suspend. While the computer slept the console had the screens and may have
    /// bound them to other CRTCs (nvidia: HDMI on the panel's, the panel on the leased one); the
    /// primary session, back on its VT, unbinds what is not where it keeps it (aquamarine 0009).
    /// The compositor has no VT to tell it: the supervisor does, and it restores its outputs as
    /// after a VT switch (0010).
    fn resumed(&mut self) -> std::result::Result<(), String> {
        if !self.live.leased.load(Ordering::SeqCst) {
            return Ok(());
        }
        let Some(c) = &mut self.compositor else {
            return Ok(());
        };
        // it can set modes only once the primary session is the device's master again (back on
        // its VT, which may take a moment after a resume): until then it answers EAGAIN
        let since = Instant::now();
        let deadline = since + Duration::from_secs(15);
        loop {
            match c.supervisor.request(Supervisor::RESUMED, None, 0) {
                Ok(()) => {
                    eprintln!(
                        "hyprseatd: {}: back from a suspend: {} restored ({:.2} s waiting for the primary session)",
                        self.spec.name,
                        self.spec.outputs.join(","),
                        since.elapsed().as_secs_f64()
                    );
                    return Ok(());
                }
                Err(e) if e.raw_os_error() == Some(libc::EAGAIN) && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(250))
                }
                Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => {
                    eprintln!(
                        "hyprseatd: {}: the primary session did not take its screens back within 15 s",
                        self.spec.name
                    );
                    return Ok(());
                }
                // a compositor that does not know it: it goes on as it was
                Err(e) if e.raw_os_error() == Some(libc::EPROTO) => return Ok(()),
                Err(e) => return Err(format!("the compositor: {e}")),
            }
        }
    }

    /// Asks the primary session for the output again, through a new agent.
    fn find_output(&mut self, daemon: &dyn Daemon) {
        match daemon.new_agent() {
            Ok(fd) => {
                let agent = Agent::new(fd);
                match agent.request() {
                    Ok(()) => {
                        eprintln!(
                            "hyprseatd: {}: asking for {} again",
                            self.spec.name,
                            self.spec.outputs.join(",")
                        );
                        self.agent = Some(agent);
                    }
                    Err(e) => eprintln!("hyprseatd: {}: the new agent: {e}", self.spec.name),
                }
            }
            Err(e) => eprintln!(
                "hyprseatd: {}: waiting for {}: {e}",
                self.spec.name,
                self.spec.outputs.join(",")
            ),
        }
    }

    /// Watches the seat until it must end, and returns why. Forwards lease changes to the
    /// compositor on the way. Losing the agent (the primary session is gone) does not end the
    /// seat: the compositor runs headless, and when `wake` becomes readable (a display provider of
    /// the owner connected) the daemon is asked for a new agent. On a seat with a login screen,
    /// logins go from the login screen to the user's desktop and logouts back; elsewhere the
    /// compositor exiting ends the seat.
    pub fn run(
        &mut self,
        cfg: &Config,
        stop: &OwnedFd,
        wake: &OwnedFd,
        control: &OwnedFd,
        daemon: &dyn Daemon,
    ) -> String {
        loop {
            match self.watch(cfg, stop, wake, control, daemon) {
                Event::End(why) => return why,
                Event::CompositorGone(why) => {
                    let Some(account) = self.greeter.as_ref().map(|g| g.account.clone()) else {
                        return why;
                    };
                    if self.live.greeter.load(Ordering::SeqCst) {
                        return format!("the login screen ended: {why}");
                    }
                    let user = self.live.user.lock().unwrap().take();
                    eprintln!(
                        "hyprseatd: {}: {} logged out ({why})",
                        self.spec.name,
                        user.unwrap_or_default()
                    );
                    self.retire();
                    self.close_greeter();
                    self.devices_follow_user(cfg, None);
                    self.audio_follows_user(cfg, None);
                    if let Err(e) = self.show_greeter(cfg, account) {
                        return format!("the login screen: {e}");
                    }
                }
            }
        }
    }

    fn watch(
        &mut self,
        cfg: &Config,
        stop: &OwnedFd,
        wake: &OwnedFd,
        control: &OwnedFd,
        daemon: &dyn Daemon,
    ) -> Event {
        loop {
            daemon.keep(self);
            let Some(c) = &self.compositor else {
                return Event::End("no compositor".into());
            };
            let mut fds = vec![
                pollfd(stop),
                pollfd(&c.pidfd),
                pollfd(c.supervisor.socket()),
                pollfd(wake),
                pollfd(control),
            ];
            let udev_at = self.udev.as_ref().map(|u| {
                fds.push(pollfd(u));
                fds.len() - 1
            });
            let agent_at = self.agent.as_ref().map(|a| {
                fds.push(pollfd(a.socket()));
                fds.len() - 1
            });
            let (listener_at, conn_at) = match &self.greeter {
                Some(g) if self.live.greeter.load(Ordering::SeqCst) => {
                    fds.push(pollfd(&g.listener));
                    let l = fds.len() - 1;
                    let c = g.conn.as_ref().map(|c| {
                        fds.push(pollfd(c));
                        fds.len() - 1
                    });
                    (Some(l), c)
                }
                _ => (None, None),
            };
            // SAFETY: fds is a valid array of pollfds.
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) } < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Event::End(format!("poll: {}", io::Error::last_os_error()));
            }
            let ready = |i: Option<usize>| i.is_some_and(|i| fds[i].revents != 0);
            if ready(Some(0)) {
                return Event::End("stop requested".into());
            }
            if ready(Some(1)) {
                return Event::CompositorGone("the compositor exited".into());
            }
            if ready(Some(2)) {
                // the compositor sends nothing unasked: this is it going away
                return Event::CompositorGone(
                    "the compositor closed its supervisor channel".into(),
                );
            }
            if ready(Some(3)) {
                drain(wake);
                if self.live.resumed.swap(false, Ordering::SeqCst) {
                    if let Err(why) = self.resumed() {
                        return Event::End(why);
                    }
                } else if self.agent.is_none() {
                    self.find_output(daemon);
                }
            }
            if ready(Some(4)) {
                drain(control);
                self.handle_requests(cfg);
            }
            if ready(udev_at) && self.udev.as_ref().is_some_and(unix::udev_input_events) {
                self.reconcile(cfg);
            }
            if ready(agent_at) {
                if let Err(why) = self.agent_event(daemon) {
                    return Event::End(why);
                }
            }
            if ready(listener_at) {
                self.accept_greeter();
            }
            if ready(conn_at) {
                if let Some(e) = self.greeter_input(cfg, daemon) {
                    return e;
                }
            }
        }
    }

    fn agent_event(&mut self, daemon: &dyn Daemon) -> std::result::Result<(), String> {
        let Some(agent) = &self.agent else {
            return Ok(());
        };
        match agent.next(Some(Duration::ZERO)) {
            Ok(Some(AgentEvent::Granted(card, lease))) => {
                self.give_lease(card, lease).map_err(|e| e.to_string())
            }
            // the primary took a card's outputs back: the compositor runs without them until they
            // are offered again, and the agent asks for them again by itself
            Ok(Some(AgentEvent::Finished(card))) => self.lose_output(Some(card)),
            Ok(Some(AgentEvent::Denied(_))) | Ok(None) => Ok(()),
            Err(e) => {
                // the primary session is gone (or its agent): wait for it
                eprintln!(
                    "hyprseatd: {}: lost {}: {e}",
                    self.spec.name,
                    self.spec.outputs.join(",")
                );
                self.agent = None;
                self.lose_output(None)?;
                // the provider may still be there (only the agent died); but a provider whose
                // session is gone would hand out agents that die at once: retry by ourselves at
                // most every few seconds, otherwise wait to be woken
                let now = Instant::now();
                if self
                    .last_retry
                    .is_none_or(|t| now - t > Duration::from_secs(5))
                {
                    self.last_retry = Some(now);
                    self.find_output(daemon);
                }
                Ok(())
            }
        }
    }

    /// A greeter connects: it replaces the previous connection. Only the greeter account (or
    /// root) can reach the socket, and only they are accepted.
    fn accept_greeter(&mut self) {
        let Some(g) = &mut self.greeter else { return };
        let Ok(conn) = unix::accept(&g.listener) else {
            return;
        };
        match unix::peer(&conn) {
            Ok(p) if p.uid == g.account.uid || p.uid == 0 => {
                eprintln!(
                    "hyprseatd: {}: a greeter connected (pid {})",
                    self.spec.name, p.pid
                );
                g.conn = Some(conn);
                wipe(&mut g.buf);
            }
            _ => {}
        }
    }

    fn greeter_send(&self, msg: DaemonMessage) {
        if let Some(conn) = self.greeter.as_ref().and_then(|g| g.conn.as_ref()) {
            let bytes = msg.encode();
            // SAFETY: a live buffer to our own socket; a greeter that does not read loses it.
            unsafe {
                libc::send(
                    conn.as_raw_fd(),
                    bytes.as_ptr().cast(),
                    bytes.len(),
                    libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
                )
            };
        }
    }

    /// Reads what the greeter sent and acts on every complete message. Some(event) if the seat
    /// must leave `watch` (a login changed its compositor, or failed for good).
    fn greeter_input(&mut self, cfg: &Config, daemon: &dyn Daemon) -> Option<Event> {
        let g = self.greeter.as_mut()?;
        let conn = g.conn.as_ref()?;
        let mut chunk = [0u8; 4096];
        // SAFETY: reading into a live buffer from our own socket.
        let n = unsafe {
            libc::recv(
                conn.as_raw_fd(),
                chunk.as_mut_ptr().cast(),
                chunk.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if n <= 0 {
            if n == 0 || io::Error::last_os_error().kind() != io::ErrorKind::WouldBlock {
                g.conn = None; // the greeter went away; it may connect again
                wipe(&mut g.buf);
            }
            return None;
        }
        g.buf.extend_from_slice(&chunk[..n as usize]);
        chunk.fill(0);
        loop {
            let g = self.greeter.as_mut()?;
            match sddm::parse(&g.buf) {
                Ok(None) => return None,
                Err(sddm::ParseError::Invalid(why)) => {
                    eprintln!("hyprseatd: {}: the greeter: {why}", self.spec.name);
                    g.conn = None;
                    wipe(&mut g.buf);
                    return None;
                }
                Ok(Some((msg, used))) => {
                    // the consumed bytes may hold a password: wipe them before dropping them
                    g.buf[..used].fill(0);
                    g.buf.drain(..used);
                    match msg {
                        GreeterMessage::Connect => {
                            self.greeter_send(DaemonMessage::Capabilities(0));
                            self.greeter_send(DaemonMessage::HostName(hostname()));
                        }
                        GreeterMessage::Power(_) => {
                            self.greeter_send(DaemonMessage::InformationMessage(
                                "A secondary seat cannot power the computer off".into(),
                            ))
                        }
                        GreeterMessage::Login { user, password, .. } => {
                            if let Some(e) = self.log_in(cfg, daemon, &user, password) {
                                return Some(e);
                            }
                        }
                    }
                }
            }
        }
    }

    /// A login from the greeter. On success the user's desktop replaces the login screen.
    fn log_in(
        &mut self,
        cfg: &Config,
        daemon: &dyn Daemon,
        name: &str,
        password: Secret,
    ) -> Option<Event> {
        let user = match daemon.claim(name) {
            Ok(u) => u,
            Err(why) => {
                eprintln!(
                    "hyprseatd: {}: login of {name:?} refused: {why}",
                    self.spec.name
                );
                self.greeter_send(DaemonMessage::InformationMessage(why));
                self.greeter_send(DaemonMessage::LoginFailed);
                return None;
            }
        };
        // claim made it this seat's user already
        let unclaim = |seat: &mut Seat| *seat.live.user.lock().unwrap() = None;
        let (c, login) = match spawn_with_login(cfg, &self.spec.name, &user, Role::Login) {
            Ok((c, Some(login))) => (c, login),
            Ok((mut c, None)) => {
                c.end();
                unclaim(self);
                return None;
            }
            Err(e) => {
                eprintln!("hyprseatd: {}: login of {}: {e}", self.spec.name, user.name);
                unclaim(self);
                self.greeter_send(DaemonMessage::LoginFailed);
                return None;
            }
        };
        let mut c = c;
        // the helper answers after PAM's own delay on a wrong password (a few seconds)
        let verdict = unix::send(&login, password.as_bytes(), &[])
            .and_then(|()| unix::recv(&login, 512, Some(Duration::from_secs(30))));
        drop(password);
        match verdict {
            Ok(d) if d.data == b"ok" => {}
            other => {
                let why = match other {
                    Ok(d) if !d.hangup() => String::from_utf8_lossy(&d.data).into_owned(),
                    Ok(_) => "the session helper exited".into(),
                    Err(e) => e.to_string(),
                };
                eprintln!(
                    "hyprseatd: {}: login of {}: {why}",
                    self.spec.name, user.name
                );
                drop(login);
                c.end();
                unclaim(self);
                self.greeter_send(DaemonMessage::LoginFailed);
                return None;
            }
        }
        eprintln!("hyprseatd: {}: {} logged in", self.spec.name, user.name);
        self.greeter_send(DaemonMessage::LoginSucceeded);
        // retire before grant: nothing of the login screen keeps the screen or the input
        self.retire();
        self.close_greeter();
        self.devices_follow_user(cfg, Some(user.uid));
        self.audio_follows_user(cfg, Some(user.uid));
        if unix::send(&login, b"go", &[]).is_err() {
            c.end();
            return Some(Event::CompositorGone("the session helper exited".into()));
        }
        drop(login);
        if let Err(e) = self.bring_up(cfg, c) {
            eprintln!(
                "hyprseatd: {}: {}'s desktop: {e}",
                self.spec.name, user.name
            );
            return Some(Event::CompositorGone(e.to_string()));
        }
        self.splash(cfg, Some(&user.name));
        None
    }

    /// Closes the login screen's socket (its compositor is retired separately).
    fn close_greeter(&mut self) {
        if let Some(g) = &mut self.greeter {
            g.conn = None;
            wipe(&mut g.buf);
        }
    }

    /// What the next daemon needs to take the seat over, and the descriptors for systemd's store
    /// with their names (docs/design/restart.md). The seat is left running as it is; None: there
    /// is no compositor to hand over, or it holds more than the store keeps for a seat.
    pub fn handover(&self, name: &str) -> Option<(SeatRecord, Vec<(String, RawFd)>)> {
        let c = self.compositor.as_ref()?;
        let id = &self.spec.name;
        let fd = |what: &str, fd: &OwnedFd| (handover::fd_name(id, what), fd.as_raw_fd());
        let mut fds = vec![
            fd("pidfd", &c.pidfd),
            fd("supervisor", c.supervisor.socket()),
        ];
        fds.extend(self.agent.as_ref().map(|a| fd("agent", a.socket())));
        fds.extend(c.inputs.iter().map(|g| fd(&input_name(c.pid, g.id), &g.fd)));
        if let Some(g) = &self.greeter {
            fds.push(fd("greeter", &g.listener));
            fds.extend(g.conn.as_ref().map(|conn| fd("conn", conn)));
        }
        if fds.len() > handover::MAX_FDS_PER_SEAT {
            return None;
        }
        let node = |n: &NodeIdentity| (n.rdev.0, n.rdev.1, n.dev, n.ino);
        let rec = SeatRecord {
            id: id.clone(),
            name: name.to_string(),
            user: self.spec.user.as_ref().map(|u| u.name.clone()),
            outputs: self.spec.outputs.clone(),
            devices: self.spec.devices.iter().map(Claim::to_string).collect(),
            owner: self.spec.owner,
            signed_in: self.live.user.lock().unwrap().clone(),
            greeter: self.greeter.as_ref().map(|g| g.account.name.clone()),
            showing: self.live.greeter.load(Ordering::SeqCst),
            leased: self.live.leased.load(Ordering::SeqCst),
            ours: c.ours,
            pid: c.pid,
            features: c.features,
            next_input: c.next_input,
            declined: c.declined.iter().map(node).collect(),
            inputs: c
                .inputs
                .iter()
                .map(|g| (g.id, g.device.to_string(), node(&g.node)))
                .collect(),
            cards: c.cards.clone(),
            agent: self.agent.is_some(),
            conn: self.greeter.as_ref().is_some_and(|g| g.conn.is_some()),
        };
        Some((rec, fds))
    }

    /// Takes over a seat the daemon before handed over (`handover`): its compositor still runs,
    /// and what it held came back from systemd's store (taken out of `fds`). Its input is still
    /// isolated, its lease still its own. Err: why not, and the seat ends as one would whose
    /// daemon died.
    pub fn adopt(
        cfg: &Config,
        rec: &SeatRecord,
        fds: &mut BTreeMap<String, OwnedFd>,
        splash: Option<crate::show::Splash>,
    ) -> std::result::Result<Seat, String> {
        // systemd drops from its store what hangs up or fails (an agent that ended, a login screen
        // that went away, an unplugged device): only the compositor's own must be back
        let mut maybe = |what: &str| fds.remove(&handover::fd_name(&rec.id, what));
        let pidfd = maybe("pidfd").ok_or("its pidfd did not come back")?;
        if pidfd_pid(&pidfd) != Some(rec.pid) {
            return Err("its compositor ended while no daemon watched it".into());
        }
        let supervisor = maybe("supervisor").ok_or("its supervisor channel did not come back")?;
        let supervisor = Supervisor::new(supervisor);
        // without it, the seat asks for its output again (`find_output`)
        let agent = maybe("agent").filter(|_| rec.agent).map(Agent::new);
        let claim = |c: &str| Claim::parse(c).ok_or(format!("bad claim {c:?}"));
        let node = |n: &handover::Node| NodeIdentity {
            rdev: (n.0, n.1),
            dev: n.2,
            ino: n.3,
        };
        let mut inputs = Vec::new();
        for (iid, device, n) in &rec.inputs {
            // gone with its device: the compositor's copy is dead too
            let Some(fd) = maybe(&input_name(rec.pid, *iid)) else {
                continue;
            };
            inputs.push(GivenInput {
                id: *iid,
                fd,
                device: claim(device)?,
                node: node(n),
            });
        }
        let greeter = match &rec.greeter {
            Some(account) => Some(Greeter {
                account: User::by_name(account).ok_or(format!("no account {account}"))?,
                socket: cfg.run_dir.join(format!("{}.greeter", rec.id)),
                listener: maybe("greeter").ok_or("its login screen's socket did not come back")?,
                // a login screen that went away connects again
                conn: maybe("conn").filter(|_| rec.conn),
                buf: Vec::new(),
            }),
            None => None,
        };
        let user = match &rec.user {
            Some(n) => Some(User::by_name(n).ok_or(format!("no user {n}"))?),
            None => None,
        };
        let spec = Spec {
            name: rec.id.clone(),
            user,
            outputs: rec.outputs.clone(),
            devices: rec
                .devices
                .iter()
                .map(|d| claim(d))
                .collect::<std::result::Result<_, _>>()?,
            owner: rec.owner,
        };
        let live = Arc::new(Live::default());
        *live.user.lock().unwrap() = rec.signed_in.clone();
        *live.splash.lock().unwrap() = splash;
        live.greeter.store(rec.showing, Ordering::SeqCst);
        live.leased.store(rec.leased, Ordering::SeqCst);
        live.ours.store(rec.ours, Ordering::SeqCst);
        live.pid.store(rec.pid, Ordering::SeqCst);
        let mut seat = Seat {
            spec,
            compositor: Some(Compositor {
                child: None,
                pid: rec.pid,
                supervisor,
                pidfd,
                inputs,
                next_input: rec.next_input,
                declined: rec.declined.iter().map(node).collect(),
                features: rec.features,
                ours: rec.ours,
                cards: rec.cards.clone(),
            }),
            agent,
            live,
            isolated: true,
            last_retry: None,
            greeter,
            udev: unix::udev_monitor()
                .inspect_err(|e| eprintln!("hyprseatd: udev monitor: {e}"))
                .ok(),
            phases: Phases::default(),
        };
        // what was plugged or unplugged while nobody watched
        seat.reconcile(cfg);
        Ok(seat)
    }

    /// Ends the seat; every step is attempted. Idempotent on what it already undid.
    pub fn stop(&mut self, cfg: &Config) {
        self.phases = Phases::default();
        self.phases.begin();
        // nobody will carry out what is still asked: whoever waits hears so
        self.live.requests.lock().unwrap().clear();
        self.audio_follows_user(cfg, None);
        self.phases.mark("audio");
        // marks "session" and "lease"
        self.retire();
        if let Some(agent) = self.agent.take() {
            let _ = agent.release();
        }
        self.live.leased.store(false, Ordering::SeqCst);
        if let Some(g) = self.greeter.take() {
            let _ = fs::remove_file(&g.socket);
        }
        if self.isolated {
            let _hold = cfg.storage.as_ref().map(|s| s.hold(&self.spec.devices));
            if let Err(e) = input::release(&cfg.host, &self.spec.name, &self.spec.devices) {
                eprintln!("hyprseatd: {}: releasing input: {e}", self.spec.name);
            }
            self.isolated = false;
        }
        self.phases.mark("devices");
    }
}

/// Takes a node back from the compositor: revoked first, so that it is ours alone even if the
/// compositor does not answer.
fn revoke(supervisor: &mut Supervisor, given: GivenInput) {
    // SAFETY: an ioctl on our own descriptor; failure only means the device is gone.
    unsafe { libc::ioctl(given.fd.as_raw_fd(), EVIOCREVOKE, 0) };
    let _ = supervisor.request(Supervisor::INPUT_REMOVE, None, given.id);
}

fn pollfd(fd: &impl AsRawFd) -> libc::pollfd {
    libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    }
}

fn wipe(buf: &mut Vec<u8>) {
    buf.fill(0);
    buf.clear();
}

fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: a live buffer of its length.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// Writes a file of root's in one go: a new file renamed over the old one.
fn write_root_file(path: &std::path::Path, text: &str, mode: u32) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)?;
    io::Write::write_all(&mut f, text.as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, path)
}

fn drain(fd: &OwnedFd) {
    let mut buf = [0u8; 64];
    // SAFETY: reading into a live buffer from our own non-blocking pipe.
    while unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
}

/// The store's name of our copy of input `id` given to the compositor `pid` leads: each compositor
/// numbers its input from 1, and the nodes are the same files, so the name tells them apart.
fn input_name(pid: u32, id: u32) -> String {
    format!("input.{pid}.{id}")
}

/// The process a pidfd is of, None once it has exited (its fdinfo says -1 then).
fn pidfd_pid(fd: &OwnedFd) -> Option<u32> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd())).ok()?;
    let pid = info.lines().find_map(|l| l.strip_prefix("Pid:"))?.trim();
    pid.parse::<i64>().ok().filter(|p| *p > 0).map(|p| p as u32)
}

fn pidfd_open(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: plain syscall; the result is checked.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) } as RawFd;
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new descriptor, ours.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

impl Compositor {
    /// Ends it (`stop_child`); one a previous daemon started is asked through its pidfd, then its
    /// process group killed while the pidfd says the group's leader is still the same process.
    fn end(&mut self) {
        if let Some(child) = &mut self.child {
            return stop_child(child);
        }
        let gone = |fd: &OwnedFd| {
            let mut p = [pollfd(fd)];
            // SAFETY: a valid pollfd.
            unsafe { libc::poll(p.as_mut_ptr(), 1, 0) > 0 }
        };
        if gone(&self.pidfd) {
            return;
        }
        // SAFETY: a signal through our pidfd: it cannot reach another process.
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.pidfd.as_raw_fd(),
                libc::SIGTERM,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if gone(&self.pidfd) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // SAFETY: the group the helper leads: it still runs, so the group is still its.
        unsafe { libc::kill(-(self.pid as libc::pid_t), libc::SIGKILL) };
    }
}

fn stop_child(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    // SAFETY: signalling our own child, which has not been reaped (try_wait above).
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // the session helper leads its own process group: the compositor goes with it
    // SAFETY: signalling the process group our unreaped child leads.
    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
    let _ = child.wait();
}

/// What a compositor of the seat is for.
enum Role {
    /// A user's desktop the policy authorized (`start --user`): their own Hyprland config.
    Desktop,
    /// A user's desktop after a login: as `Desktop`, once the helper authenticated them.
    Login,
    /// The login screen, as the greeter account, with the configuration at this path.
    Greeter(PathBuf),
}

/// Starts a compositor as `user` in a PAM session of its own (through the session helper), with no
/// supplementary groups, holding the other end of the supervisor channel. For a login, also returns
/// our end of the helper's login channel: the compositor starts only once the helper has
/// authenticated the user and we said `go`.
fn spawn(cfg: &Config, seat: &str, user: &User, role: Role) -> Result<Compositor> {
    spawn_with_login(cfg, seat, user, role).map(|(c, _)| c)
}

fn spawn_with_login(
    cfg: &Config,
    seat: &str,
    u: &User,
    role: Role,
) -> Result<(Compositor, Option<OwnedFd>)> {
    let log_name = match role {
        Role::Greeter(_) => format!("{seat}.greeter.log"),
        _ => format!("{seat}.log"),
    };
    // root's: it outlives the seat, for whoever debugs it
    let log = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(cfg.run_dir.join(log_name))
        .map_err(failed("compositor log"))?;

    let (ours, theirs) = unix::seqpacket_pair().map_err(failed("socketpair"))?;
    let child_fd = theirs.as_raw_fd();
    let login = match role {
        Role::Login => Some(unix::seqpacket_pair().map_err(failed("socketpair"))?),
        _ => None,
    };
    let login_fd = login.as_ref().map(|(_, theirs)| theirs.as_raw_fd());
    let mut cmd = Command::new(&cfg.session_helper);
    cmd.arg(&u.name);
    if let Some(d) = &cfg.pam_confdir {
        cmd.arg("--pam-confdir").arg(d);
    }
    match &role {
        Role::Greeter(_) => {
            cmd.args(["--class", "greeter"]);
        }
        Role::Login => {
            cmd.args(["--service", LOGIN_SERVICE, "--login-fd"])
                .arg(login_fd.unwrap().to_string());
        }
        Role::Desktop => {}
    }
    cmd.arg("--").arg(&cfg.hyprland);
    let written = if let Role::Greeter(config) = &role {
        cmd.arg("--config").arg(config);
        true
    } else if let Some(config) = default_desktop(cfg, seat, u)? {
        cmd.arg("--config").arg(config);
        true
    } else {
        false
    };
    cmd.env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin")
        .env("HOME", &u.home)
        .env("USER", &u.name)
        .env("LOGNAME", &u.name)
        .env("AQ_SUPERVISOR_FD", child_fd.to_string())
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(failed("compositor log"))?)
        .stderr(log);
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            for fd in [Some(child_fd), login_fd].into_iter().flatten() {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(failed("starting the session helper"))?;
    drop(theirs);
    let pidfd = match pidfd_open(child.id()) {
        Ok(p) => p,
        Err(e) => {
            stop_child(&mut child);
            return Err(failed("watching the compositor")(e));
        }
    };
    let c = Compositor {
        pid: child.id(),
        child: Some(child),
        supervisor: Supervisor::new(ours),
        pidfd,
        inputs: Vec::new(),
        next_input: 0,
        declined: Vec::new(),
        features: 0,
        ours: written,
        cards: Vec::new(),
    };
    Ok((c, login.map(|(ours, _)| ours)))
}
