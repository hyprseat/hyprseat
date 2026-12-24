//! A secondary seat: isolated input, a lease of some of the primary session's outputs, and a
//! supervised compositor that gets both as descriptors: the login screen (as the greeter account),
//! then the desktop of the user who logged in (B); or directly a user's desktop (`start --user`).
//!
//! `start` either returns a running seat or undoes everything it did. A running seat is watched by
//! `run`, which forwards the lease's comings and goings to the compositor, logs users in and out,
//! and ends the seat when a stop request (or a compositor that cannot be replaced) says so.
//! `Seat::stop` undoes everything, in the reverse order of `start`.

use crate::channels::{Agent, AgentEvent, Asked, Card, Supervisor};
use crate::greeter::{self, SddmConfig};
use crate::guard;
use crate::handover::{self, SeatRecord};
use crate::hold::{self, Keeper};
use crate::input::{self, Claim, Host, NodeIdentity, SeatNode};
use crate::outputs;
use crate::sddm::{self, DaemonMessage, GreeterMessage};
use crate::secret::Secret;
use crate::show;
use crate::unix;
use std::collections::BTreeMap;
use std::ffi::{CString, OsStr, OsString};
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
    /// BlueZ's directory (/var/lib/bluetooth), for the paired Bluetooth keyboards and mice that
    /// are off: `devices` lists them to admins. Of each the name and the kind are taken, never the
    /// keys (`paired`). None: not read (tests give one of their own).
    pub bluetooth: Option<PathBuf>,
    /// The addresses of the Bluetooth adapters this computer has; None: as the kernel says
    /// (tests, which leave the computer's own alone, give some).
    pub bluetooth_adapters: Option<Vec<String>>,
    /// hyprseat-overlay, which shows a seat's name on its screens.
    pub overlay: PathBuf,
    /// hyprseat-app, which starts Hyprseat's interface (`--panel --background`: the icon, the
    /// panel, the notices) in the desktop of whoever signs in at a seat; None: not started.
    pub panel: Option<PathBuf>,
    /// This computer's own login screen, which admins may put on Hyprseat's compositor; None:
    /// this daemon leaves SDDM alone.
    pub login_screen: Option<crate::greeter::LoginScreen>,
}

/// Hyprseat's desktop (`apps::desktop_config`), written for this seat: its path. It is for a user
/// without a Hyprland configuration of their own, which only the session helper can tell: root may
/// not see into their home, and it may open only with the login. None without Hyprseat's interface
/// (its launcher is the desktop's).
fn default_desktop(cfg: &Config, seat: &str) -> Result<Option<PathBuf>> {
    let Some(app) = &cfg.panel else {
        return Ok(None);
    };
    let lua = crate::apps::desktop_config(app, &crate::apps::Keyboard::system());
    let path = cfg.run_dir.join(format!("{seat}.desktop.lua"));
    write_root_file(&path, &lua, 0o644).map_err(failed("desktop config"))?;
    Ok(Some(path))
}

/// The PAM service of logins from the login screen (`hyprseat`, without authentication, is the
/// one of sessions the policy authorizes by itself).
pub const LOGIN_SERVICE: &str = "hyprseat-login";

/// Who signs in has this long to answer PAM, whose modules may want more of them than a password: a
/// finger on a reader, a second factor.
const LOGIN: Duration = Duration::from_secs(120);
/// What a user's shell sets at login is waited for this long, by the session helper.
pub const PROFILE: Duration = Duration::from_secs(5);
/// And a compositor, from when its session may open.
const HELLO: Duration = Duration::from_secs(PROFILE.as_secs() + 10);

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
    pub shell: PathBuf,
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

/// Whether a variable of the environment says a language (locale(7)).
pub fn is_language(name: &OsStr) -> bool {
    name.to_str()
        .is_some_and(|k| k == "LANG" || k == "LANGUAGE" || k.starts_with("LC_"))
}

/// The computer's language, as systemd gives it to its services (`/etc/locale.conf`): the sessions of
/// a login manager start with it.
fn language() -> impl Iterator<Item = (OsString, OsString)> {
    std::env::vars_os().filter(|(k, _)| is_language(k))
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
                let shell = s(pw.pw_shell);
                return Some(User {
                    name: s(pw.pw_name),
                    uid: pw.pw_uid,
                    gid: pw.pw_gid,
                    home: s(pw.pw_dir).into(),
                    // passwd(5): none is /bin/sh
                    shell: if shell.is_empty() { "/bin/sh" } else { &shell }.into(),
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
    fd: Arc<OwnedFd>,
    device: Claim,
    node: NodeIdentity,
    /// False: it is to be held for the compositor alone, and is not yet (`hold_given`).
    held: bool,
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
    /// Inputs unplugged while no daemon ran (`Seat::adopt`), by id: its copy is dead too, but until it
    /// lets go of it, it refuses the same device plugged in again, which has the same name.
    gone: Vec<u32>,
    /// What it understands beyond the base protocol (its HELLO).
    features: u32,
    /// The configuration Hyprseat wrote for it: gone by the time it says hello if its user has one of
    /// their own (hyprseat-session, `--default-config`).
    config: Option<PathBuf>,
    /// It runs that (see `Live::ours`).
    ours: bool,
    /// Where its session is (`session_scope`), of one a previous daemon started: once that has ended
    /// there is nobody left to ask.
    scope: Option<PathBuf>,
    /// The cards it was given a lease of, by slot (the protocol's number for a card: the first
    /// one draws for the others), and whether it holds that lease now.
    cards: Vec<(Card, bool)>,
}

/// What the daemon asks of a running seat, answered on the channel that comes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// The device becomes the seat's: isolated, replugged, given to the compositor.
    Take(Claim),
    /// The device goes back to seat0: taken from the compositor, released, replugged.
    GiveBack(Claim),
}

pub type Reply = mpsc::Sender<std::result::Result<(), String>>;

/// The requests a seat has not begun to carry out.
#[derive(Debug, Default)]
pub struct Requests {
    pub waiting: Vec<(Request, Reply)>,
    /// The seat is ending: nobody carries out any more.
    pub closed: bool,
}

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
    pub requests: Mutex<Requests>,
    /// What its screens show while a compositor of it starts and ends; None: black (the
    /// transition setting is off). The daemon keeps it up to date.
    pub splash: Mutex<Option<crate::show::Splash>>,
    /// Back from a suspend: the seat's compositor restores its outputs (the wake byte announces
    /// it).
    pub resumed: AtomicBool,
    /// Its compositor runs a configuration Hyprseat wrote (its login screen, or Hyprseat's
    /// desktop): the seat's keyboard is put in it.
    pub ours: AtomicBool,
    /// The input its compositor has, and the descriptors it reads: to see that a device is used
    /// (`identify::first_used`), never to read from them.
    pub inputs: Mutex<Vec<(NodeIdentity, Arc<OwnedFd>)>>,
}

/// What a seat asks of the daemon while it runs.
pub trait Daemon {
    /// The daemon's end of a new lease agent for the seat's output, from its owner's provider.
    fn new_agent(&self) -> io::Result<OwnedFd>;
    /// Whom the policy lets sign in at a seat by this name. Err: why not, for the login screen.
    fn account(&self, user: &str) -> std::result::Result<User, String>;
    /// They have proved who they are: from now on this seat's user, unless they are at another. Err:
    /// why not, for them alone to read.
    fn claim(&self, user: &str) -> std::result::Result<(), String>;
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

/// Somebody signs in at the login screen: PAM has them, for as long as its modules take, and the seat
/// goes on meanwhile.
struct Login {
    user: User,
    /// Their desktop, once they have.
    desktop: Compositor,
    /// Our end of the session helper's login channel.
    helper: OwnedFd,
    /// What PAM told them last.
    told: Vec<String>,
    until: Instant,
}

impl Login {
    /// They do not. No session is open yet: the helper goes at once, with what PAM's modules started.
    fn end(self) {
        if let Some(mut child) = self.desktop.child {
            let pid = child.id() as libc::pid_t;
            kill_tree(pid);
            // SAFETY: the process group our unreaped child leads, for what is no descendant any more.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = child.wait();
        }
    }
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
    /// Without an agent, when it asks for one again by itself (None: now), and how long it waits after
    /// that.
    asks_at: Option<Instant>,
    pause: Duration,
    /// Why there was none, for the log: said once.
    waiting_for: Option<String>,
    /// Present on a seat with a login screen (started without a user).
    greeter: Option<Greeter>,
    login: Option<Login>,
    /// udev's events: a device of the seat may have come back (a replug, a resume).
    udev: Option<OwnedFd>,
    /// Back from a suspend since then, and its screens not restored yet (`resumed`).
    resuming: Option<Instant>,
    /// Holds the seat's input while no compositor has it.
    keeper: Keeper,
    /// How long each step of the start (then of the stop) took, for the log: where a slow start
    /// or stop spends its time.
    pub phases: Phases,
}

/// How long a seat without an agent waits before it asks for one again by itself: at first, and at most.
const SOON: Duration = Duration::from_secs(5);
const LATER: Duration = Duration::from_secs(60);

/// How often its login screen may end by itself within a minute: once more, and the seat ends.
const FALLS: usize = 3;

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
#[derive(Debug)]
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
        // before its devices are the seat's: they do not all come back at once
        let keeper = Keeper::start(&cfg.host, &spec.name, Vec::new())
            .map_err(failed("holding its input"))?;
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
            asks_at: None,
            pause: SOON,
            waiting_for: None,
            greeter: None,
            login: None,
            // without it, a device that comes back stays isolated but unused until the next login
            udev: unix::udev_monitor()
                .inspect_err(|e| eprintln!("hyprseatd: udev monitor: {e}"))
                .ok(),
            resuming: None,
            keeper,
            phases,
        };
        let started = match (&seat.spec.user, greeter) {
            (Some(u), _) => {
                let u = u.clone();
                spawn(cfg, &seat.spec.name, &u, Role::Desktop)
                    .and_then(|c| seat.bring_up(c))
                    .and_then(|()| seat.first_screen(cfg))
                    .inspect(|()| seat.audio_follows_user(cfg, Some(u.uid)))
            }
            (None, Some(account)) => seat
                .show_greeter(cfg, account)
                .and_then(|()| seat.first_screen(cfg)),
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
        self.bring_up(c)?;
        self.live.greeter.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// The seat's screen while what its compositor runs comes up: its user's desktop, or the login
    /// screen. It ends by itself once that draws.
    fn splash(&self, cfg: &Config) {
        let Some(look) = self.live.splash.lock().unwrap().clone() else {
            return;
        };
        let user = self.live.user.lock().unwrap().clone();
        let pid = self.live.pid.load(Ordering::SeqCst);
        // the compositor says hello before its session is all there (its lock, its socket)
        let deadline = Instant::now() + Duration::from_secs(3);
        let s = loop {
            match crate::show::session_of(Path::new("/proc"), Path::new("/run/user"), pid) {
                Some(s) => break s,
                None if self.compositor.as_ref().is_some_and(Compositor::gone) => return,
                // (one that has to end has no use of it: `watch` is next)
                None if Instant::now() < deadline && !guard::peeked(pid) => {
                    std::thread::sleep(Duration::from_millis(50))
                }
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
            user.as_deref(),
            &look,
            &self.spec.outputs,
        ) {
            eprintln!("hyprseatd: {}: splash: {e}", self.spec.name);
        }
    }

    /// `c` becomes the seat's compositor (also on failure, so that `stop` ends it): once it said
    /// hello, the primary session is asked for its outputs. It goes no further without one, for as
    /// long as that takes: someone may sign out of a seat whose screen is off, or with nobody there
    /// to lend it (`agent_event`).
    fn bring_up(&mut self, c: Compositor) -> Result<()> {
        let user = self.live.user.lock().unwrap().clone();
        let greeter = self.greeter.as_ref().map(|g| g.account.name.clone());
        let whose = guard::Whose {
            seat: self.spec.name.clone(),
            owner: self.spec.owner,
            user: user.or(greeter),
        };
        guard::desktop(c.pid, whose, c.supervisor.channel());
        let c = self.compositor.insert(c);
        c.features = c
            .supervisor
            .hello(HELLO)
            .map_err(failed("the compositor did not start"))?;
        c.ours = c.config.as_ref().is_some_and(|f| f.exists());
        // whoever finds it knows whose configuration it runs
        self.live.ours.store(c.ours, Ordering::SeqCst);
        self.live.pid.store(c.pid, Ordering::SeqCst);
        // the session helper, PAM (and the user's systemd), the compositor's own start
        self.phases.mark("session");
        if let Some(agent) = &self.agent {
            // one that is gone is replaced once `watch` sees it is
            let _ = agent.request();
        }
        Ok(())
    }

    /// The first output of a seat that starts: whoever starts it hears it within 15 s, or why not.
    fn first_screen(&mut self, cfg: &Config) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let agent = self.agent.as_ref().unwrap();
            match agent.next(Some(left)).map_err(failed("the agent"))? {
                // the first card's lease; another card's comes while the seat runs (`agent_event`)
                Some(AgentEvent::Granted(card, lease)) => {
                    // the primary session's side: its screens off, the lease made
                    self.phases.mark("lease");
                    if !self.give_lease(cfg, card, lease)? {
                        return Err(Error::Failed("the compositor does not answer".into()));
                    }
                    return self.outlived_its_start(cfg);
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
    }

    /// A compositor that cannot use the card it was given ends as it is told of it: the seat did not
    /// start, and whoever starts it hears why.
    fn outlived_its_start(&self, cfg: &Config) -> Result<()> {
        if !self.compositor.as_ref().is_some_and(Compositor::gone) {
            return Ok(());
        }
        let blind = outputs::without_render_node(&cfg.host, &self.spec.outputs);
        Err(Error::Failed(if blind.is_empty() {
            "the seat's desktop ended as it started".into()
        } else {
            format!(
                "a seat cannot use {}: its graphics card only shows pictures, it does not draw them (as a USB dock's)",
                blind.join(", ")
            )
        }))
    }

    /// Hands the compositor the lease of `card`: in the card's slot, a new one for a card it has
    /// not had yet. With the first it goes on to run its desktop, and gets the seat's input. False if
    /// it has not answered in its time: it has the lease, and takes it once it can.
    fn give_lease(&mut self, cfg: &Config, card: Card, lease: OwnedFd) -> Result<bool> {
        if drm_card(&lease) != Some(card) {
            return Err(Error::Failed(
                "the agent sent something that is not the DRM device it named".into(),
            ));
        }
        let Some(c) = &mut self.compositor else {
            return Ok(true); // nobody to show it: the agent keeps it until asked
        };
        let first = !c.has_run();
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
                return Ok(true);
            }
        };
        // from the agent it is the seat's, also if the compositor does not get to say that it has it:
        // `retire` gives it back
        c.cards[slot].1 = true;
        self.live.leased.store(true, Ordering::SeqCst);
        guard::name(&lease, c.pid).map_err(failed("the lease has no guard"))?;
        let answered = in_time(c.supervisor.request(
            Supervisor::DRM_DEVICE,
            Some(&lease),
            slot as u32,
        ))
        .map_err(failed("the compositor refused the lease"))?;
        if first && answered {
            self.phases.mark("handed");
            // what is already back from the replug; the rest as udev says it comes (`run`)
            self.reconcile(cfg);
            self.phases.mark("devices");
            self.splash(cfg);
        }
        Ok(answered)
    }

    /// The seat's input nodes as they are now, each with the claim it is part of.
    fn nodes(&self, cfg: &Config) -> Vec<(Claim, SeatNode)> {
        let nodes = |c: &Claim| input::seat_evdev(&cfg.host, &self.spec.name, c);
        self.spec
            .devices
            .iter()
            .flat_map(|c| nodes(c).into_iter().map(|n| (c.clone(), n)))
            .collect()
    }

    /// Gives the compositor one evdev node; false if it ignores it: libinput takes only pointers,
    /// keyboards, touch devices and the like, and a USB device usually has other interfaces too
    /// (vendor controls, a bare `ID_INPUT` node), which every compositor ignores, A included.
    /// It is held for the compositor alone before it has it; a hold that fails is said, and the
    /// compositor gets the node all the same.
    fn give_input(&mut self, device: &Claim, n: &SeatNode) -> Result<bool> {
        let path = n.node.path.display();
        let given = self.keeper.give(n);
        let Some((fd, held)) = given.map_err(|e| Error::Failed(format!("{path}: {e}")))? else {
            return Ok(false);
        };
        if let Err(e) = &held {
            let why = hold::unheld(e);
            eprintln!("hyprseatd: {}: {path}: {why}", self.spec.name);
        }
        let comp = self
            .compositor
            .as_mut()
            .expect("a compositor to give input to");
        comp.next_input += 1;
        let id = comp.next_input;
        let answer = comp
            .supervisor
            .request(Supervisor::INPUT_ADD, Some(&fd), id);
        if answer.is_err() {
            // it was sent the descriptor all the same: a copy it kept would read what the seat's
            // next user types, and hold the node against their compositor
            self.keeper.take_back([(n.id, &fd)]);
        }
        match answer {
            Ok(()) => {
                comp.inputs.push(GivenInput {
                    id,
                    fd: Arc::new(fd),
                    device: device.clone(),
                    node: n.id,
                    held: held.is_ok(),
                });
                Ok(true)
            }
            // Aquamarine's answer when libinput declines the device (protocol: INPUT_ADD)
            Err(e) if e.raw_os_error() == Some(libc::EIO) => {
                comp.declined.push(n.id);
                Ok(false)
            }
            Err(e) => Err(Error::Failed(format!("the compositor refused {path}: {e}"))),
        }
    }

    /// Holds for the compositor alone what it has, should have so and has not yet: another program
    /// had the node first, or a daemon that held nothing gave it. `adopted`, once: its inputs are as
    /// the daemon before says it left them, and what cannot be held is said.
    fn hold_given(&mut self, cfg: &Config, adopted: bool) {
        if !adopted && !self.compositor.as_ref().is_some_and(Compositor::shares) {
            return;
        }
        let now = self.nodes(cfg);
        let given = self.compositor.iter_mut().flat_map(|c| &mut c.inputs);
        for g in given.filter(|g| adopted || !g.held) {
            let Some((_, n)) = now.iter().find(|(_, n)| n.id == g.node) else {
                continue; // gone: `reconcile` takes it back
            };
            // a controller is not held: its user's games read it too
            g.held = !n.alone || (g.held && hold::still_held(&g.fd));
            if g.held {
                continue;
            }
            let what = match hold::hold_in_use(n, &g.fd) {
                Ok(()) => {
                    g.held = true;
                    "held for the seat alone now".into()
                }
                Err(e) if adopted => hold::unheld(&e),
                Err(_) => continue,
            };
            let path = n.node.path.display();
            eprintln!("hyprseatd: {}: {path}: {what}", self.spec.name);
        }
    }

    /// Ends the compositor and takes back everything it was given, before anything goes to the
    /// next one: its input is revoked, its process group reaped, its lease retired (the primary
    /// session revokes it).
    fn retire(&mut self) {
        let Some(mut c) = self.compositor.take() else {
            return;
        };
        // another screen's picture may be on its screens: they go first, not once all else has ended
        if guard::peeked(c.pid) {
            c.kill();
            self.end_lease(&c.cards);
        }
        // without telling it: it goes now, and one that hangs would keep everybody waiting
        self.keeper
            .take_back(c.inputs.iter().map(|g| (g.node, &*g.fd)));
        c.inputs.clear();
        if !c.has_run() {
            // it waits for its first screen, and hears nothing else
            c.supervisor.hang_up();
        }
        c.end();
        self.live.pid.store(0, Ordering::SeqCst);
        self.phases.mark("session");
        self.end_lease(&c.cards);
        // the primary session's side: the lease ended, its screens back
        self.phases.mark("lease");
        self.live.greeter.store(false, Ordering::SeqCst);
    }

    /// Gives the lease of every one of `cards` back to the primary session, and waits for it.
    fn end_lease(&self, cards: &[(Card, bool)]) {
        if !self.live.leased.swap(false, Ordering::SeqCst) {
            return;
        }
        let Some(agent) = &self.agent else {
            return;
        };
        let _ = agent.release();
        // every card's lease ends
        let mut held: Vec<Card> = cards.iter().filter(|(_, h)| *h).map(|(k, _)| *k).collect();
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

    /// Brings the compositor's input in line with the seat's devices as they are now: nodes udev
    /// isolated for the seat and not given yet are given (a device replugged, back from a resume,
    /// just assigned), nodes that are gone are taken back. Idempotent.
    fn reconcile(&mut self, cfg: &Config) {
        if self.isolated {
            let (name, devices) = (&self.spec.name, &self.spec.devices);
            let hold = |moving: &[Claim]| cfg.storage.as_ref().map(|s| s.hold(moving));
            if let Err(e) = input::align(&cfg.host, name, devices, self.user_uid(), hold) {
                eprintln!("hyprseatd: {name}: its devices: {e}");
            }
        }
        let now = self.nodes(cfg);
        let Some(c) = self.compositor.as_mut().filter(|c| c.has_run()) else {
            return;
        };
        for id in std::mem::take(&mut c.gone) {
            let _ = c.supervisor.request(Supervisor::INPUT_REMOVE, None, id);
        }
        let (keep, gone): (Vec<_>, Vec<_>) = c.inputs.drain(..).partition(|g| {
            now.iter()
                .any(|(claim, n)| *claim == g.device && n.id == g.node)
        });
        c.inputs = keep;
        revoke(&self.keeper, &mut c.supervisor, gone);
        c.declined.retain(|d| now.iter().any(|(_, n)| n.id == *d));
        let new: Vec<_> = now
            .into_iter()
            .filter(|(_, n)| {
                !c.inputs.iter().any(|g| g.node == n.id) && !c.declined.contains(&n.id)
            })
            .collect();
        for (claim, n) in new {
            // one that does not answer gets them once it does (`answered_late`)
            if self
                .compositor
                .as_ref()
                .is_some_and(|c| c.supervisor.busy())
            {
                break;
            }
            match self.give_input(&claim, &n) {
                Ok(true) => eprintln!(
                    "hyprseatd: {}: {} given ({})",
                    self.spec.name,
                    n.node.path.display(),
                    claim.port
                ),
                Ok(false) => {}
                Err(e) => eprintln!("hyprseatd: {}: {e}", self.spec.name),
            }
        }
    }

    /// Carries out what the daemon asked (`assign`).
    fn handle_requests(&mut self, cfg: &Config) {
        let pending = std::mem::take(&mut self.live.requests.lock().unwrap().waiting);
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
            revoke(&self.keeper, &mut c.supervisor, mine);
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
        // (a stick on the same hub is unmounted first, or formatted to the end)
        let _hold = cfg.storage.as_ref().map(|s| s.hold(&had));
        for c in had {
            // (a drive it also is, or that is on the same hub)
            let _hold = (cfg.storage.as_ref()).map(|s| s.hold(std::slice::from_ref(&c)));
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
                in_time(
                    c.supervisor
                        .request(Supervisor::DRM_REVOKED, None, slot as u32),
                )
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
    /// after a VT switch (0010). It can set modes only once the primary session is the device's
    /// master again, which takes a moment, or as long as someone else's is in front: until then it
    /// answers EAGAIN, and is asked again (`watch`).
    fn resumed(&mut self, since: Instant) -> std::result::Result<(), String> {
        self.resuming = None;
        if !self.live.leased.load(Ordering::SeqCst) {
            return Ok(()); // a new lease comes with its modes set anew
        }
        let Some(c) = &mut self.compositor else {
            return Ok(());
        };
        match c.supervisor.request(Supervisor::RESUMED, None, 0) {
            Ok(()) => {
                eprintln!(
                    "hyprseatd: {}: back from a suspend: {} restored ({:.2} s waiting for the primary session)",
                    self.spec.name,
                    self.spec.outputs.join(","),
                    since.elapsed().as_secs_f64()
                );
                Ok(())
            }
            Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => {
                self.resuming = Some(since);
                Ok(())
            }
            // a compositor that does not know it: it goes on as it was; one that is not done yet
            // says so when it is (`answered_late`)
            Err(e) if e.raw_os_error() == Some(libc::EPROTO) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(()),
            Err(e) => Err(format!("the compositor: {e}")),
        }
    }

    /// Asks the primary session for the output again, through a new agent. If there is none it does so
    /// again after a while (`watch`), and after a longer one each time: what was in the way (nobody to
    /// lend it, the only screen of a session whose own is off) may be over with nobody to tell.
    fn find_output(&mut self, daemon: &dyn Daemon) {
        let agent = daemon.new_agent().map(Agent::new);
        // from the end of it: a desktop that does not answer takes its time not to
        self.asks_at = Some(Instant::now() + self.pause);
        self.pause = (self.pause * 2).min(LATER);
        match agent.and_then(|a| a.request().map(|()| a)) {
            Ok(agent) => {
                eprintln!(
                    "hyprseatd: {}: asking for {} again",
                    self.spec.name,
                    self.spec.outputs.join(",")
                );
                self.agent = Some(agent);
                self.waiting_for = None;
            }
            Err(e) => {
                let why = e.to_string();
                if self.waiting_for.as_ref() != Some(&why) {
                    eprintln!(
                        "hyprseatd: {}: waiting for {}: {why}",
                        self.spec.name,
                        self.spec.outputs.join(",")
                    );
                    self.waiting_for = Some(why);
                }
            }
        }
    }

    /// How long until a seat without an agent asks for one again by itself; None while it has one.
    fn asks_in(&self) -> Option<Duration> {
        if self.agent.is_some() {
            return None;
        }
        Some(self.asks_at.map_or(Duration::ZERO, |t| {
            t.saturating_duration_since(Instant::now())
        }))
    }

    /// Watches the seat until it must end, and returns why. Forwards lease changes to the
    /// compositor on the way. Losing the agent (the primary session is gone) does not end the
    /// seat: the compositor runs headless, and when `wake` becomes readable (a display provider of
    /// the owner connected) the daemon is asked for a new agent; every now and then too. On a seat with
    /// a login screen, logins go from the login screen to the user's desktop and logouts back, and a
    /// login screen that ends by itself starts again; elsewhere the compositor exiting ends the seat.
    pub fn run(
        &mut self,
        cfg: &Config,
        stop: &OwnedFd,
        wake: &OwnedFd,
        control: &OwnedFd,
        daemon: &dyn Daemon,
    ) -> String {
        // one taken over (`adopt`): what was plugged or unplugged while nobody watched. Not before, for
        // the service's start waits for no compositor: one that does not answer takes ten seconds
        daemon.keep(self);
        self.reconcile(cfg);
        // when the login screen ended by itself, or did not start
        let mut falls: Vec<Instant> = Vec::new();
        let why = 'seat: loop {
            let mut why = match self.watch(cfg, stop, wake, control, daemon) {
                Event::End(why) => break why,
                Event::CompositorGone(why) => why,
            };
            let Some(account) = self.greeter.as_ref().map(|g| g.account.clone()) else {
                break why;
            };
            let mut fell = self.live.greeter.load(Ordering::SeqCst);
            if !fell {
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
            }
            loop {
                if fell {
                    // its screen may have gone just as it came up, or its card be at something else: the
                    // next one, a little later, finds it settled
                    falls.retain(|t| t.elapsed() < Duration::from_secs(60));
                    if falls.len() == FALLS {
                        break 'seat format!("the login screen keeps ending: {why}");
                    }
                    falls.push(Instant::now());
                    eprintln!(
                        "hyprseatd: {}: the login screen ended: {why}: starting it again",
                        self.spec.name
                    );
                    self.retire();
                    self.close_greeter();
                    if unix::readable(stop, Some(Duration::from_secs(falls.len() as u64)))
                        .unwrap_or(true)
                    {
                        break 'seat "stop requested".into();
                    }
                }
                match self.show_greeter(cfg, account.clone()) {
                    Ok(()) => break,
                    Err(e) => (why, fell) = (e.to_string(), true),
                }
            }
        };
        // whoever was signing in hears that they do not: a login screen that stays may wait for it
        if let Some(login) = self.login.take() {
            login.end();
            self.greeter_send(DaemonMessage::LoginFailed);
        }
        // whoever asked something meanwhile hears that nobody will do it
        *self.live.requests.lock().unwrap() = Requests {
            waiting: Vec::new(),
            closed: true,
        };
        why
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
            self.hold_given(cfg, false);
            daemon.keep(self);
            while let Some((asked, answer)) = self
                .compositor
                .as_mut()
                .and_then(|c| c.supervisor.overheard())
            {
                if let Err(why) = self.answered_late(cfg, asked, answer) {
                    return self.went_wrong(why);
                }
            }
            // as soon as it has none (only its agent may have ended), then every now and then
            if self.asks_in() == Some(Duration::ZERO) {
                self.find_output(daemon);
            }
            let Some(c) = &self.compositor else {
                return Event::End("no compositor".into());
            };
            *self.live.inputs.lock().unwrap() = c
                .inputs
                .iter()
                .map(|g| (g.node, Arc::clone(&g.fd)))
                .collect();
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
            let login_at = self.login.as_ref().map(|l| {
                fds.push(pollfd(&l.helper));
                fds.len() - 1
            });
            // while its screens come back: soon at first, then less and less often, a sixtieth of how
            // long it has been
            let restores_in = self.resuming.map(|since| {
                (since.elapsed() / 60).clamp(Duration::from_millis(250), Duration::from_secs(10))
            });
            let holds_in = c.shares().then_some(hold::AGAIN);
            let login = self.login.as_ref();
            let login_in = login.map(|l| l.until.saturating_duration_since(Instant::now()));
            let wait = [restores_in, self.asks_in(), holds_in, login_in];
            // (rounded up, or it would go round and round for the last millisecond)
            let wait = wait.into_iter().flatten().min();
            let wait = wait.map_or(-1, |d| d.as_millis() as i32 + 1);
            // SAFETY: fds is a valid array of pollfds.
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, wait) } < 0 {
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
                // the compositor says nothing unasked: this is a late answer, or it going away
                match self.compositor.as_mut().map(|c| c.supervisor.heard()) {
                    Some(Ok(None)) => {}
                    Some(Ok(Some((asked, answer)))) => {
                        if let Err(why) = self.answered_late(cfg, asked, answer) {
                            return self.went_wrong(why);
                        }
                    }
                    _ => {
                        return Event::CompositorGone(
                            "the compositor closed its supervisor channel".into(),
                        )
                    }
                }
            }
            if ready(Some(3)) {
                drain(wake);
                if self.live.resumed.swap(false, Ordering::SeqCst) {
                    self.resuming = Some(Instant::now());
                }
                // one byte may say both: back from a suspend, and somebody to ask for its screen
                if self.agent.is_none() {
                    self.pause = SOON;
                    self.find_output(daemon);
                }
            }
            if let Some(since) = self.resuming {
                if let Err(why) = self.resumed(since) {
                    return self.went_wrong(why);
                }
            }
            if ready(Some(4)) {
                drain(control);
                self.handle_requests(cfg);
            }
            if ready(udev_at) && self.udev.as_ref().is_some_and(unix::udev_events) {
                self.reconcile(cfg);
            }
            if ready(agent_at) {
                if let Err(why) = self.agent_event(cfg) {
                    return self.went_wrong(why);
                }
            }
            if ready(listener_at) {
                self.accept_greeter();
            }
            if ready(login_at) {
                if let Some(e) = self.login_says(cfg, daemon) {
                    return e;
                }
            }
            if let Some(l) = self.login.take_if(|l| Instant::now() >= l.until) {
                let name = l.user.name.clone();
                l.end();
                let why = "The login took too long: try again";
                self.refuse(&name, why, &[why.into()]);
            }
            if ready(conn_at) {
                self.greeter_input(cfg, daemon);
            }
        }
    }

    /// What `why`, something wrong with the compositor, comes to: it went away, as it may at any time, while
    /// it was being told something; or it is there, and does what it must not.
    fn went_wrong(&self, why: String) -> Event {
        match &self.compositor {
            Some(c) if c.supervisor.hung_up() => Event::CompositorGone(why),
            _ => Event::End(why),
        }
    }

    /// The compositor answers what it was asked, after the time it had: it was busy (`request`), and
    /// goes on.
    fn answered_late(
        &mut self,
        cfg: &Config,
        asked: Asked,
        answer: io::Result<()>,
    ) -> std::result::Result<(), String> {
        eprintln!(
            "hyprseatd: {}: the compositor answers again",
            self.spec.name
        );
        let held = self.compositor.as_ref().is_some_and(|c| {
            c.cards
                .get(asked.device as usize)
                .is_some_and(|(_, held)| *held)
        });
        match (asked.kind, answer) {
            // not one that ended meanwhile
            (Supervisor::DRM_DEVICE, Err(e)) if held => {
                return Err(format!("the compositor refused the lease: {e}"))
            }
            (Supervisor::RESUMED, Err(e)) if e.raw_os_error() == Some(libc::EAGAIN) => {
                self.resuming = Some(Instant::now())
            }
            // what it takes now was taken back when its time was up (`give_input`)
            (Supervisor::INPUT_ADD, Ok(())) => {
                if let Some(c) = &mut self.compositor {
                    let _ = c
                        .supervisor
                        .request(Supervisor::INPUT_REMOVE, None, asked.device);
                }
            }
            _ => {}
        }
        // the devices it was not given meanwhile
        self.reconcile(cfg);
        Ok(())
    }

    fn agent_event(&mut self, cfg: &Config) -> std::result::Result<(), String> {
        let Some(agent) = &self.agent else {
            return Ok(());
        };
        match agent.next(Some(Duration::ZERO)) {
            Ok(Some(AgentEvent::Granted(card, lease))) => {
                // this agent is a good one: if it ends, another is asked for soon
                self.pause = SOON;
                self.asks_at = self.asks_at.map(|t| t.min(Instant::now() + SOON));
                // one that has not answered yet takes it when it can (`answered_late`)
                self.give_lease(cfg, card, lease)
                    .map(drop)
                    .map_err(|e| e.to_string())
            }
            // the primary took a card's outputs back: the compositor runs without them until they
            // are offered again, and the agent asks for them again by itself
            Ok(Some(AgentEvent::Finished(card))) => self.lose_output(Some(card)),
            Ok(Some(AgentEvent::Denied(_))) => {
                eprintln!(
                    "hyprseatd: {}: the primary session refused to lease {}: waiting for it",
                    self.spec.name,
                    self.spec.outputs.join(",")
                );
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(e) => {
                // the primary session is gone, or only its agent: `watch` asks again, but not at once if
                // it just did (a provider whose session is gone hands out agents that die at once)
                eprintln!(
                    "hyprseatd: {}: lost {}: {e}",
                    self.spec.name,
                    self.spec.outputs.join(",")
                );
                self.agent = None;
                self.lose_output(None)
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

    /// Reads what the greeter sent and acts on every complete message.
    fn greeter_input(&mut self, cfg: &Config, daemon: &dyn Daemon) {
        let Some(g) = &mut self.greeter else { return };
        let Some(conn) = &g.conn else { return };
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
            return;
        }
        g.buf.extend_from_slice(&chunk[..n as usize]);
        chunk.fill(0);
        while let Some(g) = &mut self.greeter {
            match sddm::parse(&g.buf) {
                Ok(None) => return,
                Err(sddm::ParseError::Invalid(why)) => {
                    eprintln!("hyprseatd: {}: the greeter: {why}", self.spec.name);
                    g.conn = None;
                    wipe(&mut g.buf);
                    return;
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
                            let why = "A secondary seat cannot power the computer off";
                            let why = crate::i18n::service(why);
                            self.greeter_send(DaemonMessage::InformationMessage(why))
                        }
                        GreeterMessage::Login { user, password, .. } => {
                            self.log_in(cfg, daemon, &user, password)
                        }
                    }
                }
            }
        }
    }

    /// A login from the greeter: the session helper asks PAM, and `login_says` hears what comes of it.
    fn log_in(&mut self, cfg: &Config, daemon: &dyn Daemon, name: &str, mut password: Secret) {
        if self.login.is_some() {
            // as SDDM does: whoever is at it is answered, and nobody tries the next password sooner
            eprintln!(
                "hyprseatd: {}: login of {name:?} while another is under way",
                self.spec.name
            );
            return;
        }
        let user = match daemon.account(name) {
            Ok(u) => u,
            Err(why) => return self.refuse(name, &why, std::slice::from_ref(&why)),
        };
        let (desktop, helper) = match spawn_with_login(cfg, &self.spec.name, &user, Role::Login) {
            Ok((c, Some(helper))) => (c, helper),
            Ok((mut c, None)) => return c.end(),
            Err(e) => return self.refuse(name, &e.to_string(), &[]),
        };
        // with its end marked: an empty one is not our going away
        password.extend(b"\0");
        // one that cannot be sent finds the helper gone, which `login_says` hears too
        let _ = unix::send(&helper, password.as_bytes(), &[]);
        self.login = Some(Login {
            user,
            desktop,
            helper,
            told: Vec::new(),
            until: Instant::now() + LOGIN,
        });
    }

    /// The session helper says something of the login under way: what PAM tells them, or how it ended.
    /// On success the user's desktop replaces the login screen. Some(event) if the seat must leave
    /// `watch`.
    fn login_says(&mut self, cfg: &Config, daemon: &dyn Daemon) -> Option<Event> {
        let login = self.login.as_mut()?;
        let refused = match unix::recv(&login.helper, 4096, Some(Duration::ZERO)) {
            Ok(d) if d.data == b"ok" => None,
            Ok(d) if !d.hangup() => {
                let said = String::from_utf8_lossy(&d.data);
                if let Some(line) = said.strip_prefix("told: ") {
                    // at once: it may be what they have to do
                    if login.told.len() == 4 {
                        login.told.remove(0);
                    }
                    login.told.push(line.into());
                    let line = crate::i18n::service(line);
                    self.greeter_send(DaemonMessage::InformationMessage(line));
                    return None;
                }
                Some(said.strip_prefix("refused: ").unwrap_or(&said).to_string())
            }
            Ok(_) => Some("the session helper exited".into()),
            Err(e) => Some(e.to_string()),
        };
        let login = self.login.take()?;
        let name = login.user.name.clone();
        let refused = match refused {
            Some(why) => Err((why, login.told.clone())),
            // who is at which seat is told, and changed, only by who they are; and the policy may
            // have changed meanwhile
            None => daemon
                .account(&name)
                .and_then(|_| daemon.claim(&name))
                .map_err(|why| (why.clone(), vec![why])),
        };
        if let Err((why, told)) = refused {
            login.end();
            self.refuse(&name, &why, &told);
            return None;
        }
        let Login {
            user,
            desktop: mut c,
            helper,
            ..
        } = login;
        eprintln!("hyprseatd: {}: {} logged in", self.spec.name, user.name);
        self.greeter_send(DaemonMessage::LoginSucceeded);
        // retire before grant: nothing of the login screen keeps the screen or the input
        self.retire();
        self.close_greeter();
        self.devices_follow_user(cfg, Some(user.uid));
        self.audio_follows_user(cfg, Some(user.uid));
        if unix::send(&helper, b"go", &[]).is_err() {
            c.end();
            return Some(Event::CompositorGone("the session helper exited".into()));
        }
        drop(helper);
        if let Err(e) = self.bring_up(c) {
            eprintln!(
                "hyprseatd: {}: {}'s desktop: {e}",
                self.spec.name, user.name
            );
            return Some(Event::CompositorGone(e.to_string()));
        }
        None
    }

    /// Nobody signs in: `why`, and what they are told, which is the login screen's to show, translated.
    /// It comes after the failure, whose words the themes write in the same place. Both are for the log:
    /// some themes show neither.
    fn refuse(&mut self, name: &str, why: &str, told: &[String]) {
        let mut line = why.to_string();
        for (n, t) in told.iter().filter(|t| *t != why).enumerate() {
            line.push_str(if n == 0 { ": " } else { " " });
            line.push_str(t);
        }
        eprintln!(
            "hyprseatd: {}: login of {name:?} refused: {line}",
            self.spec.name
        );
        self.greeter_send(DaemonMessage::LoginFailed);
        if !told.is_empty() {
            let told: Vec<String> = told.iter().map(|t| crate::i18n::service(t)).collect();
            self.greeter_send(DaemonMessage::InformationMessage(told.join(" ")));
        }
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
            held: c.inputs.iter().filter(|g| g.held).map(|g| g.id).collect(),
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
        let pidfd = maybe("pidfd");
        let supervisor = maybe("supervisor").map(Supervisor::taken_over);
        // also one that is over: the guard may have ended it, and the admin is told whose it was
        let channel = supervisor.as_ref().map(Supervisor::channel);
        guard::desktop(rec.pid, rec.whose(), channel.unwrap_or_default());
        let pidfd = pidfd.ok_or("its pidfd did not come back")?;
        if pidfd_pid(&pidfd) != Some(rec.pid) {
            return Err("its compositor ended while no daemon watched it".into());
        }
        // still its: it has not ended since
        let scope = opened_by(rec.pid).filter(|_| pidfd_pid(&pidfd) == Some(rec.pid));
        let supervisor = supervisor.ok_or("its supervisor channel did not come back")?;
        // without it, the seat asks for its output again (`find_output`)
        let agent = maybe("agent").filter(|_| rec.agent).map(Agent::new);
        let claim = |c: &str| Claim::parse(c).ok_or(format!("bad claim {c:?}"));
        let node = |n: &handover::Node| NodeIdentity {
            rdev: (n.0, n.1),
            dev: n.2,
            ino: n.3,
        };
        let (mut inputs, mut gone) = (Vec::new(), Vec::new());
        for (iid, device, n) in &rec.inputs {
            let Some(fd) = maybe(&input_name(rec.pid, *iid)) else {
                gone.push(*iid);
                continue;
            };
            inputs.push(GivenInput {
                id: *iid,
                fd: Arc::new(fd),
                device: claim(device)?,
                node: node(n),
                held: rec.held.contains(iid),
            });
        }
        let given = inputs.iter().map(|g| g.node).collect();
        let keeper = Keeper::start(&cfg.host, &rec.id, given)
            .map_err(|e| format!("holding its input: {e}"))?;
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
        let leased = rec.cards.iter().any(|(_, leased)| *leased);
        guard::name_held(&rec.id, rec.pid, leased);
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
                gone,
                features: rec.features,
                config: None,
                ours: rec.ours,
                scope,
                cards: rec.cards.clone(),
            }),
            agent,
            live,
            isolated: true,
            asks_at: None,
            pause: SOON,
            waiting_for: None,
            greeter,
            login: None,
            udev: unix::udev_monitor()
                .inspect_err(|e| eprintln!("hyprseatd: udev monitor: {e}"))
                .ok(),
            resuming: None,
            keeper,
            phases: Phases::default(),
        };
        seat.hold_given(cfg, true);
        // the broker of the daemon before ended with it: this one's hears who is there from here
        if let Some(uid) = seat.user_uid() {
            seat.audio_follows_user(cfg, Some(uid));
        }
        Ok(seat)
    }

    /// Ends the seat; every step is attempted. Idempotent on what it already undid.
    pub fn stop(&mut self, cfg: &Config) {
        self.phases = Phases::default();
        self.phases.begin();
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
        self.keeper.end();
        self.phases.mark("devices");
    }
}

/// Takes nodes back from the compositor: ours before it is asked to let go, for it may be slow to
/// answer, or never do.
fn revoke(keeper: &Keeper, supervisor: &mut Supervisor, given: Vec<GivenInput>) {
    if given.is_empty() {
        return;
    }
    keeper.take_back(given.iter().map(|g| (g.node, &*g.fd)));
    for g in given {
        let _ = supervisor.request(Supervisor::INPUT_REMOVE, None, g.id);
    }
}

/// Whether the compositor answered in its time (`Supervisor::patience`).
fn in_time(answer: io::Result<()>) -> io::Result<bool> {
    match answer {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(false),
        Err(e) => Err(e),
    }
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

/// Sends a signal through a pidfd: it cannot reach another process.
fn signal(pidfd: &OwnedFd, sig: libc::c_int) {
    // SAFETY: plain syscall on our pidfd, without a siginfo.
    unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            sig,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
}

/// Whether the process a pidfd is of ends within `wait`.
fn ends(pidfd: &OwnedFd, wait: Duration) -> bool {
    unix::readable(pidfd, Some(wait)).unwrap_or(false)
}

pub(crate) fn pidfd_open(pid: u32) -> io::Result<OwnedFd> {
    // SAFETY: plain syscall; the result is checked.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) } as RawFd;
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new descriptor, ours.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

impl Compositor {
    /// It has a node that is to be its alone, and is not yet.
    fn shares(&self) -> bool {
        self.inputs.iter().any(|g| !g.held)
    }

    /// Whether it had an output, now or before: until its first it only waits for one, and hears
    /// nothing else.
    fn has_run(&self) -> bool {
        !self.cards.is_empty()
    }

    /// Whether it ended, or is about to: it closed its end of our channel.
    fn gone(&self) -> bool {
        let mut p = [pollfd(self.supervisor.socket()), pollfd(&self.pidfd)];
        // SAFETY: two valid pollfds.
        unsafe { libc::poll(p.as_mut_ptr(), 2, 0) };
        p[0].revents & (libc::POLLHUP | libc::POLLERR) != 0 || p[1].revents != 0
    }

    /// Ends it, and whatever is left of its session: a helper that was killed (by the guard, say) has
    /// ended nothing, and what its user's programs started may have left its process group.
    fn end(&mut self) {
        // before it is reaped, while the kernel still says where it was
        let scope = match &self.child {
            Some(child) => opened_by(child.id()),
            None => self.scope.take(),
        };
        match &mut self.child {
            Some(child) => stop_child(child),
            None => self.stop_adopted(),
        }
        if let Some(scope) = scope {
            match fs::write(scope.join("cgroup.kill"), "1") {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    eprintln!("hyprseatd: {}: {e}", scope.display())
                }
                _ => {} // or it is gone, with its last process
            }
        }
    }

    /// As `stop_child`, through the pidfd: its process group is killed while that says the group's
    /// leader is still the same process.
    fn stop_adopted(&self) {
        if ends(&self.pidfd, Duration::ZERO) {
            return;
        }
        signal(&self.pidfd, libc::SIGTERM);
        if ends(&self.pidfd, Duration::from_secs(5)) {
            return;
        }
        // SAFETY: the group the helper leads: it still runs, so the group is still its.
        unsafe { libc::kill(-(self.pid as libc::pid_t), libc::SIGKILL) };
    }

    /// Ends the compositor alone, whatever it does against it. Its session helper goes on: it ends
    /// what the session left running and closes it, as after a sign out (`end` waits for that).
    fn kill(&self) {
        if ends(&self.pidfd, Duration::ZERO) {
            return;
        }
        let proc_ = Path::new("/proc");
        for pid in show::children(proc_, self.pid) {
            let Ok(process) = pidfd_open(pid) else {
                continue;
            };
            // still the helper's, now that the number cannot become another's
            if show::parent(proc_, pid) == Some(self.pid) {
                signal(&process, libc::SIGKILL);
                // and its lease with it, if nobody else has that
                ends(&process, Duration::from_secs(1));
            }
        }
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

/// Kills `pid`, our unreaped child, and what it started wherever that went: pam_exec gives its program
/// a session of its own. Each is stopped first: it starts nothing more, and what it started, even if it
/// ends, keeps its pid.
fn kill_tree(pid: libc::pid_t) {
    // SAFETY: plain signal; the pid is ours, or its stopped parent has not reaped it.
    unsafe { libc::kill(pid, libc::SIGSTOP) };
    let threads = fs::read_dir(format!("/proc/{pid}/task"));
    for thread in threads.into_iter().flatten().flatten() {
        let children = fs::read_to_string(thread.path().join("children")).unwrap_or_default();
        for child in children.split_whitespace().filter_map(|p| p.parse().ok()) {
            kill_tree(child);
        }
    }
    // SAFETY: as above.
    unsafe { libc::kill(pid, libc::SIGKILL) };
}

/// Where the kernel has the processes of the logind session `pid` is in. None if it is in none (a
/// service, a computer without pam_systemd): what is there is not a session's to end.
pub fn session_scope(pid: u32) -> Option<PathBuf> {
    let cgroup = fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = scope_in(&cgroup)?;
    Some(Path::new("/sys/fs/cgroup").join(path))
}

fn scope_in(cgroup: &str) -> Option<&str> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::/"))?;
    let (above, leaf) = path.rsplit_once('/')?;
    let of_a_user = above
        .split('/')
        .any(|c| c.starts_with("user-") && c.ends_with(".slice"));
    (of_a_user
        && leaf.starts_with("session-")
        && leaf.ends_with(".scope")
        && !path.split('/').any(|c| c == ".."))
    .then_some(path)
}

/// The session a helper opened, for us to end. None while it is still where we are ourselves, which
/// may be somebody's session too (whoever starts this by hand).
fn opened_by(helper: u32) -> Option<PathBuf> {
    session_scope(helper).filter(|s| session_scope(std::process::id()).as_ref() != Some(s))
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
    // a login screen is no desktop: the user services that go with one (a bar somebody enabled for
    // everybody) are not started, which Hyprland would do
    let bare = matches!(role, Role::Greeter(_)).then_some(("HYPRLAND_NO_SD_TARGET", "1"));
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
            cmd.args(["--service", LOGIN_SERVICE, "--tell", "--login-fd"])
                .arg(login_fd.unwrap().to_string());
        }
        Role::Desktop => {}
    }
    let config = if let Role::Greeter(config) = role {
        cmd.arg("--")
            .arg(&cfg.hyprland)
            .arg("--config")
            .arg(&config);
        Some(config)
    } else {
        // what a user's programs write has no end: not in a file of root's, on /run
        cmd.args(["--journal", seat]);
        let config = default_desktop(cfg, seat)?;
        if let Some(config) = &config {
            cmd.arg("--default-config").arg(config);
        }
        cmd.arg("--").arg(&cfg.hyprland);
        config
    };
    cmd.env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin")
        .env("HOME", &u.home)
        .env("USER", &u.name)
        .env("LOGNAME", &u.name)
        .env("SHELL", &u.shell)
        .envs(language())
        .envs(bare)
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
        gone: Vec::new(),
        features: 0,
        config,
        ours: false,
        scope: None,
        cards: Vec::new(),
    };
    Ok((c, login.map(|(ours, _)| ours)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{default_config, pipe, write_byte};
    use crate::test_drives::Drives;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::thread;

    /// The daemon of a seat alone, whom nobody lends anything: who may sign in there, and what it was
    /// asked.
    #[derive(Default)]
    struct Alone {
        /// What `claim` answers: None, that they may.
        at_another: Option<String>,
        asked: Mutex<Vec<String>>,
        /// How often somebody was asked to lend.
        agents: AtomicU32,
    }

    impl Daemon for Alone {
        fn new_agent(&self) -> io::Result<OwnedFd> {
            self.agents.fetch_add(1, Ordering::SeqCst);
            Err(io::Error::other("no provider"))
        }
        fn account(&self, name: &str) -> std::result::Result<User, String> {
            self.asked.lock().unwrap().push(format!("account {name}"));
            Ok(User {
                name: name.into(),
                uid: 4242,
                gid: 4242,
                home: "/nonexistent".into(),
                shell: "/bin/sh".into(),
            })
        }
        fn claim(&self, name: &str) -> std::result::Result<(), String> {
            self.asked.lock().unwrap().push(format!("claim {name}"));
            self.at_another.clone().map_or(Ok(()), Err)
        }
    }

    /// A directory of a test's.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let name = format!("hyprseat-seat-{name}-{}", std::process::id());
            let d = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Scratch(d)
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.0.join(name)).unwrap_or_default()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_a_session_is_ended_as_one() {
        for (cgroup, scope) in [
            (
                "0::/user.slice/user-1002.slice/session-31.scope\n",
                Some("user.slice/user-1002.slice/session-31.scope"),
            ),
            // a helper that has not opened it yet is in the service's own
            ("0::/system.slice/hyprseatd.service\n", None),
            (
                "0::/user.slice/user-1002.slice/user@1002.service/app.slice/a.scope\n",
                None,
            ),
            (
                "0::/user.slice/user-1002.slice/../../session-1.scope\n",
                None,
            ),
            ("0::/session-1.scope\n", None),
            ("0::/\n", None),
            ("", None),
        ] {
            assert_eq!(scope_in(cgroup), scope, "{cgroup}");
        }
    }

    /// A seat whose screen is on, and its compositor's end of the channel: the test speaks for it (a
    /// process that does nothing runs in its place).
    fn seat() -> (Seat, OwnedFd) {
        let (ours, theirs) = unix::seqpacket_pair().unwrap();
        let child = Command::new("/usr/bin/sleep").arg("60").spawn().unwrap();
        let mut supervisor = Supervisor::new(ours);
        supervisor.patience = Duration::from_millis(300);
        let seat = Seat {
            spec: Spec {
                name: "seat-hyprseat-test".into(),
                user: None,
                outputs: vec!["HDMI-A-1".into()],
                devices: Vec::new(),
                owner: 0,
            },
            compositor: Some(Compositor {
                pid: child.id(),
                pidfd: pidfd_open(child.id()).unwrap(),
                child: Some(child),
                supervisor,
                inputs: Vec::new(),
                next_input: 0,
                declined: Vec::new(),
                gone: Vec::new(),
                features: 0,
                config: None,
                ours: false,
                scope: None,
                cards: vec![(57856, true)],
            }),
            agent: None,
            live: Arc::default(),
            isolated: false,
            asks_at: None,
            pause: SOON,
            waiting_for: None,
            greeter: None,
            login: None,
            udev: None,
            resuming: None,
            keeper: Keeper::start(&default_config().host, "seat-hyprseat-test", Vec::new())
                .unwrap(),
            phases: Phases::default(),
        };
        seat.live.leased.store(true, Ordering::SeqCst);
        (seat, theirs)
    }

    /// Answers the compositor's next request, and says which it was.
    fn answer(theirs: &OwnedFd, status: i32) -> u16 {
        let mut m = unix::recv(theirs, 64, Some(Duration::from_secs(5)))
            .unwrap()
            .data;
        let kind = u16::from_le_bytes([m[6], m[7]]);
        m[6..8].copy_from_slice(&Supervisor::ACK.to_le_bytes());
        m[16..20].copy_from_slice(&status.to_le_bytes());
        unix::send(theirs, &m, &[]).unwrap();
        kind
    }

    /// Runs `seat` until `other`, what happens around it, is over and asks it to stop. How it ended.
    fn run<T: Send>(
        seat: &mut Seat,
        wake: OwnedFd,
        other: impl FnOnce() -> T + Send,
    ) -> (String, T) {
        run_with(seat, &default_config(), &Alone::default(), wake, other)
    }

    fn run_with<T: Send>(
        seat: &mut Seat,
        cfg: &Config,
        daemon: &dyn Daemon,
        wake: OwnedFd,
        other: impl FnOnce() -> T + Send,
    ) -> (String, T) {
        let ((stop, end), (control, _asks)) = (pipe().unwrap(), pipe().unwrap());
        thread::scope(|s| {
            let other = s.spawn(move || {
                let r = other();
                let _ = write_byte(&end);
                (r, end)
            });
            let why = seat.run(cfg, &stop, &wake, &control, daemon);
            (why, other.join().unwrap().0)
        })
    }

    /// Waits until `done`, for `time` at most; whether it is.
    fn within(time: Duration, done: impl Fn() -> bool) -> bool {
        let until = Instant::now() + time;
        while !done() && Instant::now() < until {
            thread::sleep(Duration::from_millis(20));
        }
        done()
    }

    /// A script to run. Written by another process: a child that another test starts meanwhile would
    /// have ours open, and it could not be run.
    fn write_program(at: &Path, text: &str) {
        let mut sh = Command::new("/bin/sh")
            .args(["-c", "cat > \"$0\" && chmod +x \"$0\""])
            .arg(at)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        sh.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
        assert!(sh.wait().unwrap().success());
    }

    /// `seat` with a login screen (the user signed in, whose desktop `seat` has, is on it), and the
    /// configuration it starts: `script` runs in place of the session helper, compositor and all.
    fn with_login_screen(seat: &mut Seat, name: &str, script: &str) -> (Config, PathBuf) {
        let dir = std::env::temp_dir().join(format!("hyprseat-seat-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        let helper = dir.join("helper");
        write_program(&helper, &format!("#!/bin/bash\n{script}"));
        let socket = dir.join("socket");
        seat.greeter = Some(Greeter {
            // SAFETY: getuid and getgid cannot fail.
            account: unsafe {
                User {
                    uid: libc::getuid(),
                    gid: libc::getgid(),
                    ..Alone::default().account("greeter").unwrap()
                }
            },
            listener: unix::listen_stream(&socket, 0o600).unwrap(),
            socket,
            conn: None,
            buf: Vec::new(),
        });
        let cfg = Config {
            run_dir: dir.clone(),
            session_helper: helper,
            panel: None,
            ..default_config()
        };
        (cfg, dir)
    }

    /// What a compositor says first (`Supervisor::hello`), from a script: `HELLO`, without features.
    const HELLO: &str = r"
        printf 'AQSV\1\0\200\0\0\0\0\0\0\0\0\0\0\0\0\0' >&$AQ_SUPERVISOR_FD
        exec sleep ${up:-60}";

    /// What a service that ended in the middle of a move left is put right by the seat itself.
    #[test]
    fn a_seats_rules_name_what_it_has() {
        let (mut seat, _theirs) = seat();
        let dir = std::env::temp_dir().join(format!("hyprseat-seat-rules-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("rules")).unwrap();
        let cfg = Config {
            host: input::Host {
                sys: dir.join("sys"),
                dev: dir.join("dev"),
                proc_: dir.join("proc"),
                udev_data: dir.join("udev"),
                rules_dir: dir.join("rules"),
                udevadm: None,
                ..input::Host::real()
            },
            ..default_config()
        };
        let (had, has) = ("3-8:046d:c31c", "3-9:1532:0098");
        let claims = |c| vec![Claim::parse(c).unwrap()];
        input::set_user(&cfg.host, &seat.spec.name, &claims(had), None).unwrap();
        seat.spec.devices = claims(has);
        let named = |kind: &str| {
            let rules = input::rules_path(&cfg.host, "seat-hyprseat-test");
            fs::read_to_string(rules).unwrap().contains(kind)
        };
        // (until it has taken its devices they are not its own)
        for isolated in [false, true] {
            seat.isolated = isolated;
            seat.reconcile(&cfg);
            assert_eq!((named("046d"), named("1532")), (!isolated, isolated));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_desktop_that_was_busy_goes_on() {
        let (mut seat, theirs) = seat();
        // its mouse is unplugged, and it does not say that it heard
        let c = seat.compositor.as_mut().unwrap();
        c.inputs.push(GivenInput {
            id: 1,
            fd: Arc::new(fs::File::open("/dev/null").unwrap().into()),
            device: Claim::parse("3-1:046d:c077").unwrap(),
            node: NodeIdentity {
                rdev: (13, 65),
                dev: 0,
                ino: 1,
            },
            held: true,
        });
        seat.reconcile(&default_config());
        let (wake, _w) = pipe().unwrap();
        let (why, asked) = run(&mut seat, wake, || {
            let asked = answer(&theirs, 0);
            thread::sleep(Duration::from_millis(200));
            asked
        });
        assert_eq!(asked, Supervisor::INPUT_REMOVE);
        assert_eq!(why, "stop requested");
        // whoever asks it something now is not kept waiting
        assert!(seat.live.requests.lock().unwrap().closed);
        seat.retire();
    }

    #[test]
    fn back_from_a_suspend_it_is_asked_until_its_screens_are_restored() {
        let (mut seat, theirs) = seat();
        let (wake, w) = pipe().unwrap();
        seat.live.resumed.store(true, Ordering::SeqCst);
        write_byte(&w).unwrap();
        // the main desktop is not in front yet, twice
        let (why, asked) = run(&mut seat, wake, || {
            let asked = [-libc::EAGAIN, -libc::EAGAIN, 0].map(|status| answer(&theirs, status));
            // and no more after that
            let more = unix::readable(&theirs, Some(Duration::from_millis(600))).unwrap();
            (asked, more)
        });
        assert_eq!(asked, ([Supervisor::RESUMED; 3], false));
        assert_eq!(why, "stop requested");
        seat.retire();
    }

    /// A hub is replugged when its seat's user signs out, for what they still hold of it, and when the
    /// seat ends: not in the middle of formatting a stick on it, and nobody begins to, meanwhile.
    #[test]
    fn a_sign_out_and_a_stop_wait_for_a_stick_to_be_formatted() {
        let f = Drives::new("seat");
        let hub = "3-2:05e3:0610";
        f.usb(hub, "09");
        f.stick("3-2.1:0951:1666", "sda", 0, Some(1), "");
        f.webcam("3-2.2:046d:0825");
        let port = f.port("3-2");
        f.pipe(&port);
        let cfg = Arc::new(f.config());
        let st = cfg.storage.as_ref().unwrap();
        let claim = |c: &str| Claim::parse(c).unwrap();
        let drive = input::present(&cfg.host, &claim("3-2.1")).unwrap();
        let seat = Arc::new(Mutex::new(Seat {
            spec: Spec {
                name: "seat-hyprseat-desk".into(),
                user: None,
                outputs: Vec::new(),
                devices: vec![claim(hub)],
                owner: 0,
            },
            compositor: None,
            agent: None,
            live: Arc::default(),
            isolated: true,
            asks_at: None,
            pause: SOON,
            waiting_for: None,
            greeter: None,
            login: None,
            udev: None,
            resuming: None,
            keeper: Keeper::start(&cfg.host, "seat-hyprseat-desk", Vec::new()).unwrap(),
            phases: Phases::default(),
        }));
        let refused = || (st.formatting(&drive)).is_err_and(|e| e.contains("is being moved"));
        for signs_out in [true, false] {
            let formatting = st.formatting(&drive).ok();
            assert!(formatting.is_some(), "signs out: {signs_out}");
            let ends = {
                let (seat, cfg) = (Arc::clone(&seat), Arc::clone(&cfg));
                std::thread::spawn(move || match signs_out {
                    true => seat.lock().unwrap().devices_follow_user(&cfg, None),
                    false => seat.lock().unwrap().stop(&cfg),
                })
            };
            std::thread::sleep(Duration::from_millis(300));
            assert!(!ends.is_finished(), "signs out: {signs_out}");
            assert!(refused(), "signs out: {signs_out}");
            drop(formatting);
            // the port goes off (who does it waits for who reads that), and on
            for (writes, plugged) in [("1", false), ("0", true)] {
                assert_eq!(f.given(&port), writes);
                assert!(refused() || plugged, "signs out: {signs_out}");
                let device = "sys/bus/usb/devices/3-2";
                match plugged {
                    true => f.link(device, &Drives::dir("3-2")),
                    false => fs::remove_file(f.root.join(device)).unwrap(),
                }
            }
            ends.join().unwrap();
            assert!(!refused(), "signs out: {signs_out}");
        }
    }

    #[test]
    fn what_is_left_of_a_session_ends_with_its_desktop() {
        let d = Scratch::new("left");
        // another daemon started it, and it was killed with its helper, which ended nothing
        let (mut seat, _theirs) = seat();
        let c = seat.compositor.as_mut().unwrap();
        let mut child = c.child.take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        c.scope = Some(d.0.clone());
        seat.retire();
        assert_eq!(d.read("cgroup.kill"), "1");
    }

    /// A seat whose login screen shows; the screen's end of its connection, and its compositor's. In
    /// place of the session helper runs a script, which `does` this in `d` once it has the password;
    /// `$fd` is its channel.
    fn login_screen(d: &Scratch, does: &str) -> (Seat, Config, UnixStream, OwnedFd) {
        let helper = d.0.join("helper");
        let text = [
            "#!/usr/bin/setsid /bin/sh",
            &format!("cd '{}' || exit", d.0.display()),
            "echo \"$*\" > args",
            "while [ \"$1\" != --login-fd ]; do shift; done; fd=$2",
            "dd bs=2048 count=1 <&$fd 2>/dev/null | tr '\\0' . >> passwords",
            does,
        ];
        write_program(&helper, &text.join("\n"));
        let host = Host {
            sys: d.0.join("sys"),
            dev: d.0.join("dev"),
            proc_: d.0.join("proc"),
            udev_data: d.0.join("udev"),
            rules_dir: d.0.join("rules"),
            udevadm: None,
            ..Host::real()
        };
        let cfg = Config {
            host,
            run_dir: d.0.clone(),
            session_helper: helper,
            panel: Some("/usr/bin/hyprseat-app".into()),
            ..default_config()
        };
        let (mut seat, theirs) = seat();
        let (screen, ours) = UnixStream::pair().unwrap();
        let within = Some(Duration::from_secs(10));
        screen.set_read_timeout(within).unwrap();
        let socket = d.0.join("greeter");
        seat.greeter = Some(Greeter {
            account: Alone::default().account("greeter").unwrap(),
            listener: unix::listen_stream(&socket, 0o600).unwrap(),
            socket,
            conn: Some(ours.into()),
            buf: Vec::new(),
        });
        seat.live.greeter.store(true, Ordering::SeqCst);
        (seat, cfg, screen, theirs)
    }

    /// Somebody types this at the login screen.
    fn types(mut screen: &UnixStream, name: &str, password: &str) {
        let login = sddm::encode_login(name, password, (1, "hyprland.desktop"));
        screen.write_all(&login).unwrap();
    }

    /// The next thing the login screen hears.
    fn hears(mut screen: &UnixStream) -> DaemonMessage {
        let mut n = [0u8; 4];
        screen.read_exact(&mut n).unwrap();
        match u32::from_be_bytes(n) {
            2 => DaemonMessage::LoginSucceeded,
            3 => DaemonMessage::LoginFailed,
            4 => {
                screen.read_exact(&mut n).unwrap();
                let mut b = vec![0; u32::from_be_bytes(n) as usize];
                screen.read_exact(&mut b).unwrap();
                let units = b.as_chunks().0.iter().map(|c| u16::from_be_bytes(*c));
                DaemonMessage::InformationMessage(
                    char::decode_utf16(units).map(|c| c.unwrap()).collect(),
                )
            }
            k => panic!("message {k}"),
        }
    }

    fn told(what: &str) -> DaemonMessage {
        DaemonMessage::InformationMessage(what.into())
    }

    /// Whether a process runs. One that has ended is still in the list where nobody asks how it did:
    /// in a container whose first program does not.
    fn runs(pid: u32) -> bool {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        stat.rsplit_once(") ")
            .is_some_and(|(_, s)| !s.starts_with(['Z', 'X']))
    }

    #[test]
    fn a_seat_goes_on_while_somebody_signs_in() {
        let d = Scratch::new("waits");
        // as pam_exec starts one: in a session of its own
        let finger = "setsid sh -c 'echo $$ > waits; exec sleep 600' &\n\
                      until [ -s waits ]; do sleep 0.01; done\n\
                      printf 'told: Place your finger' >&$fd; wait";
        let (mut seat, cfg, screen, _c) = login_screen(&d, finger);
        let (wake, _w) = pipe().unwrap();
        let since = Instant::now();
        let (why, ()) = run_with(&mut seat, &cfg, &Alone::default(), wake, || {
            types(&screen, "anna", "synthetic");
            // at once, not when it is over: it is what they have to do
            assert_eq!(hears(&screen), told("Place your finger"));
            // whoever types meanwhile waits for how it ends
            types(&screen, "anna", "another");
            // (it has been read by the time what comes after it is answered)
            (&screen).write_all(&2u32.to_be_bytes()).unwrap();
            assert_eq!(
                hears(&screen),
                told("A secondary seat cannot power the computer off")
            );
        });
        // the seat is asked to stop: they hear it, and nothing stays behind
        assert_eq!(why, "stop requested");
        assert!(since.elapsed() < LOGIN / 4);
        assert_eq!(hears(&screen), DaemonMessage::LoginFailed);
        assert_eq!(d.read("passwords"), "synthetic.");
        let waits = d.read("waits").trim().parse().unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while runs(waits) {
            assert!(Instant::now() < until, "what PAM started still runs");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_seat_that_waits_for_its_screen_asks_for_it_again() {
        let (mut seat, _theirs) = seat();
        let alone = Alone::default();
        // by itself, after a longer time each time: at once, after 0.2 s, 0.4 s, 0.8 s
        seat.pause = Duration::from_millis(200);
        let (wake, _w) = pipe().unwrap();
        run_with(&mut seat, &default_config(), &alone, wake, || {
            thread::sleep(Duration::from_millis(1000));
        });
        assert_eq!(alone.agents.load(Ordering::SeqCst), 3);
        // a minute at most
        seat.pause = LATER;
        seat.find_output(&alone);
        let left = seat.asks_in().unwrap();
        assert!(left > LATER - SOON && left <= LATER, "{left:?}");
        assert_eq!(seat.pause, LATER);
        // when somebody who lends comes, whatever else the byte is for
        alone.agents.store(0, Ordering::SeqCst);
        let (wake, w) = pipe().unwrap();
        seat.live.resumed.store(true, Ordering::SeqCst);
        seat.live.leased.store(false, Ordering::SeqCst);
        write_byte(&w).unwrap();
        run_with(&mut seat, &default_config(), &alone, wake, || {
            thread::sleep(Duration::from_millis(300));
        });
        assert_eq!(alone.agents.load(Ordering::SeqCst), 1);
        assert_eq!(seat.pause, SOON * 2);
        seat.retire();
    }

    #[test]
    fn a_desktop_that_goes_while_it_is_told_something_is_gone_and_no_more() {
        let how = |seat: &mut Seat, wake: &OwnedFd| {
            let ((stop, _s), (control, _c)) = (pipe().unwrap(), pipe().unwrap());
            seat.watch(&default_config(), &stop, wake, &control, &Alone::default())
        };
        let dies_at = |theirs: OwnedFd, kind: u16| {
            thread::spawn(move || {
                let m = unix::recv(&theirs, 64, Some(Duration::from_secs(5))).unwrap();
                assert_eq!(m.data[6..8], kind.to_le_bytes());
            })
        };
        // its screen goes
        let ((mut seat, theirs), (wake, w)) = (seat(), pipe().unwrap());
        let (ours, agent) = unix::seqpacket_pair().unwrap();
        seat.agent = Some(Agent::new(ours));
        let mut m = [0u8; 16];
        m[0..4].copy_from_slice(&Agent::MAGIC.to_ne_bytes());
        m[4..8].copy_from_slice(&Agent::FINISHED.to_ne_bytes());
        m[8..16].copy_from_slice(&57856u64.to_ne_bytes());
        unix::send(&agent, &m, &[]).unwrap();
        let t = dies_at(theirs, Supervisor::DRM_REVOKED);
        let e = how(&mut seat, &wake);
        assert!(matches!(e, Event::CompositorGone(_)), "{e:?}");
        t.join().unwrap();
        seat.retire();
        // the computer is back from a suspend
        let (mut seat, theirs) = self::seat();
        seat.live.resumed.store(true, Ordering::SeqCst);
        write_byte(&w).unwrap();
        let t = dies_at(theirs, Supervisor::RESUMED);
        let e = how(&mut seat, &wake);
        assert!(matches!(e, Event::CompositorGone(_)), "{e:?}");
        t.join().unwrap();
        seat.retire();
        // one that is there, and answers what it must not
        let (mut seat, theirs) = self::seat();
        seat.live.resumed.store(true, Ordering::SeqCst);
        write_byte(&w).unwrap();
        let t = thread::spawn(move || {
            unix::recv(&theirs, 64, Some(Duration::from_secs(5))).unwrap();
            unix::send(&theirs, b"what?", &[]).unwrap();
            theirs
        });
        let e = how(&mut seat, &wake);
        assert!(matches!(e, Event::End(_)), "{e:?}");
        drop(t.join().unwrap());
        seat.retire();
    }

    #[test]
    fn who_does_not_sign_in_hears_why() {
        let d = Scratch::new("refused");
        let locked = "for i in 1 2 3 4 5; do printf \"told: line $i\" >&$fd; done\n\
                      printf 'refused: authentication: failure' >&$fd; exec sleep 600";
        let (mut seat, cfg, screen, _c) = login_screen(&d, locked);
        let daemon = Alone::default();
        let (wake, _w) = pipe().unwrap();
        run_with(&mut seat, &cfg, &daemon, wake, || {
            types(&screen, "anna", "");
            for i in 1..6 {
                assert_eq!(hears(&screen), told(&format!("line {i}")));
            }
            assert_eq!(hears(&screen), DaemonMessage::LoginFailed);
            // again, after the failure: a theme writes one over the other
            assert_eq!(hears(&screen), told("line 2 line 3 line 4 line 5"));
        });
        assert_eq!(d.read("passwords"), ".");
        // where they are was not asked: they have not proved who they are
        assert_eq!(*daemon.asked.lock().unwrap(), ["account anna"]);

        // one that never ends
        let (wake, _w) = pipe().unwrap();
        seat.log_in(&cfg, &daemon, "anna", Secret::new(b"synthetic".to_vec()));
        seat.login.as_mut().unwrap().until = Instant::now();
        let late = "The login took too long: try again";
        run_with(&mut seat, &cfg, &daemon, wake, || {
            let mut heard = Vec::new();
            while heard.last() != Some(&told(late)) {
                heard.push(hears(&screen));
            }
            assert_eq!(heard[heard.len() - 2], DaemonMessage::LoginFailed);
        });
        seat.retire();
    }

    #[test]
    fn where_somebody_is_is_told_only_to_who_they_are() {
        let d = Scratch::new("proved");
        let (mut seat, cfg, screen, _c) = login_screen(&d, "printf ok >&$fd; exec sleep 600");
        let at_another = "anna is already using seat den";
        let daemon = Alone {
            at_another: Some(at_another.into()),
            ..Alone::default()
        };
        let (wake, _w) = pipe().unwrap();
        run_with(&mut seat, &cfg, &daemon, wake, || {
            types(&screen, "anna", "synthetic");
            assert_eq!(hears(&screen), DaemonMessage::LoginFailed);
            assert_eq!(hears(&screen), told(at_another));
        });
        // the policy may have changed while PAM had them
        let asked = ["account anna", "account anna", "claim anna"];
        assert_eq!(*daemon.asked.lock().unwrap(), asked);
        seat.retire();
    }

    #[test]
    fn whose_configuration_a_desktop_runs_is_known_when_it_is_there() {
        for (theirs, ours) in [("", true), ("rm \"$lua\";", false)] {
            let d = Scratch::new(if ours { "ours" } else { "theirs" });
            // the compositor's HELLO, once the daemon says go
            let hello = r"AQSV\001\000\200\000\000\000\000\000\000\000\000\000\000\000\000\000";
            let does = format!(
                "printf ok >&$fd; dd bs=16 count=1 <&$fd 2>/dev/null > go; lua=$(echo *.desktop.lua)\n\
                 {theirs} printf '{hello}' >&$AQ_SUPERVISOR_FD; exec sleep 600"
            );
            let (mut seat, cfg, screen, _c) = login_screen(&d, &does);
            let live = seat.live();
            let (wake, _w) = pipe().unwrap();
            let (why, ()) = run_with(&mut seat, &cfg, &Alone::default(), wake, || {
                types(&screen, "anna", "synthetic");
                assert_eq!(hears(&screen), DaemonMessage::LoginSucceeded);
                let until = Instant::now() + Duration::from_secs(10);
                while live.greeter.load(Ordering::SeqCst) || live.pid.load(Ordering::SeqCst) == 0 {
                    assert!(Instant::now() < until);
                    thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(live.ours.load(Ordering::SeqCst), ours);
            });
            assert_eq!(why, "stop requested");
            assert_eq!(d.read("go"), "go");
            let lua = d.0.join("seat-hyprseat-test.desktop.lua");
            let asked = format!("--default-config {} -- ", lua.display());
            assert!(d.read("args").contains(&asked), "{}", d.read("args"));
            seat.retire();
        }
    }

    #[test]
    fn a_login_screen_that_ends_starts_again() {
        let (mut seat, theirs) = seat();
        // the first does not come up; the second does, and ends a moment later
        let script = format!(
            r#"starts=$(dirname "$0")/starts; echo >> "$starts"
            case $(wc -l < "$starts") in 1) exit 1;; 2) up=0.3;; esac{HELLO}"#
        );
        let (cfg, dir) = with_login_screen(&mut seat, "again", &script);
        seat.live.user.lock().unwrap().replace("me".into());
        drop(theirs); // the user signs out
        let live = Arc::clone(&seat.live);
        let (wake, _w) = pipe().unwrap();
        let (why, shows) = run_with(&mut seat, &cfg, &Alone::default(), wake, || {
            within(Duration::from_secs(20), || {
                let starts = fs::read(dir.join("starts")).unwrap_or_default();
                starts.len() == 3 && live.greeter.load(Ordering::SeqCst)
            })
        });
        assert!(shows, "{why}");
        assert_eq!(why, "stop requested");
        seat.retire();
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_login_screen_that_keeps_ending_ends_the_seat() {
        let (mut seat, theirs) = seat();
        let count = "echo >> \"$(dirname \"$0\")/falls\"";
        let (cfg, dir) = with_login_screen(&mut seat, "falls", count);
        drop(theirs);
        let live = Arc::clone(&seat.live);
        let (wake, _w) = pipe().unwrap();
        let (why, ()) = run_with(&mut seat, &cfg, &Alone::default(), wake, || {
            within(Duration::from_secs(20), || {
                live.requests.lock().unwrap().closed
            });
        });
        assert!(why.starts_with("the login screen keeps ending: "), "{why}");
        // the one after the user, and one more after each of its falls but the last
        assert_eq!(fs::read(dir.join("falls")).unwrap().len(), FALLS + 1);
        seat.retire();
        fs::remove_dir_all(dir).unwrap();
    }
}
