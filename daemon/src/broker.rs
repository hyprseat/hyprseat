//! The audio broker (docs/design/m4.md): a PipeWire of the system user `hyprseat-audio` that owns the
//! HDMI audio of discrete GPUs, and the bridges that bring the sinks a session is given into that
//! session's own PipeWire.
//!
//! The broker's sockets live in its runtime directory (0700): nothing but the broker reaches it. A
//! bridge is a PipeWire client process running as the broker, connected to the user's PipeWire
//! (which the broker may reach through an ACL while the user is on a seat: `user_pipewire.rs`); its
//! pulse tunnels each send to one node of the broker, named in its config. hyprseatd keeps every
//! process running, and starts a bridge again when the user's PipeWire has started over.

use crate::audio::SharedOutput;
use crate::input::Host;
use crate::seat::User;
use crate::unix;
use crate::user_pipewire::UserPipeWire;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The broker's settings.
#[derive(Clone, Debug)]
pub struct Config {
    /// Its system user.
    pub user: String,
    /// Its configuration: `pipewire.conf`, `pipewire-pulse.conf` (with their `.conf.d`), and
    /// `wireplumber/` (WirePlumber's, as an XDG config home).
    pub config_dir: PathBuf,
    /// Its runtime directory (sockets, bridge configs): created 0700, the broker's.
    pub run_dir: PathBuf,
    /// Where the users' runtime directories are (`/run/user`).
    pub user_runtime: PathBuf,
    pub pipewire: PathBuf,
    pub wireplumber: PathBuf,
    pub pw_dump: PathBuf,
    pub pw_cli: PathBuf,
    pub setfacl: PathBuf,
    /// Whether it takes the HDMI cards (not in tests, which must leave the desktop's audio alone).
    pub take_cards: bool,
    /// Outputs whose audio is a node named here rather than found through the monitors (an output
    /// two twin monitors confuse, or a test's null sink).
    pub outputs: BTreeMap<String, String>,
    /// Ports whose shared audio is the nodes named here rather than their sound cards' (tests).
    pub devices: BTreeMap<String, Vec<String>>,
}

/// A node of the broker brought into a user's PipeWire: a sink (played into) or a source (a
/// microphone, recorded from).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub node: String,
    pub description: String,
    pub source: bool,
}

impl Endpoint {
    pub fn sink(node: impl Into<String>, description: impl Into<String>) -> Endpoint {
        Endpoint {
            node: node.into(),
            description: description.into(),
            source: false,
        }
    }
}

impl Config {
    pub fn system(user: &str) -> Self {
        Config {
            user: user.into(),
            config_dir: "/opt/hyprseat/share/hyprseat/audio".into(),
            run_dir: "/run/hyprseat-audio".into(),
            user_runtime: "/run/user".into(),
            pipewire: "/usr/bin/pipewire".into(),
            wireplumber: "/usr/bin/wireplumber".into(),
            pw_dump: "/usr/bin/pw-dump".into(),
            pw_cli: "/usr/bin/pw-cli".into(),
            setfacl: "/usr/bin/setfacl".into(),
            take_cards: true,
            outputs: BTreeMap::new(),
            devices: BTreeMap::new(),
        }
    }
}

/// A process kept running until stopped: restarted when it exits, a little later each time it
/// exits soon after starting.
struct Kept {
    stop: Arc<AtomicBool>,
    /// What runs now, and since when.
    child: Arc<Mutex<Option<Child>>>,
    since: Arc<Mutex<Instant>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Kept {
    /// Keeps running what `make` makes, once `before` is over.
    fn start(
        name: String,
        before: Option<thread::JoinHandle<()>>,
        make: impl Fn() -> io::Result<Command> + Send + 'static,
    ) -> Kept {
        let stop = Arc::new(AtomicBool::new(false));
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let since = Arc::new(Mutex::new(Instant::now()));
        let (s, c, at) = (Arc::clone(&stop), Arc::clone(&child), Arc::clone(&since));
        let thread = thread::spawn(move || {
            if let Some(t) = before {
                let _ = t.join();
            }
            let mut backoff = Duration::from_millis(200);
            let mut said = String::new();
            while !s.load(Ordering::SeqCst) {
                let started = Instant::now();
                *at.lock().unwrap() = started;
                match make().and_then(|mut c| c.spawn()) {
                    Ok(ch) => {
                        *c.lock().unwrap() = Some(ch);
                        said.clear();
                    }
                    // once: it is tried for as long as it takes
                    Err(e) if said == e.to_string() => {}
                    Err(e) => {
                        said = e.to_string();
                        eprintln!("hyprseatd: audio: {name}: {said}");
                    }
                }
                // wait for it without holding the lock for long; told to stop, it ends it (a child
                // spawned while `stop` ran is ended too, never left behind)
                loop {
                    if s.load(Ordering::SeqCst) {
                        let ch = c.lock().unwrap().take();
                        if let Some(ch) = ch {
                            terminate(ch);
                        }
                        return;
                    }
                    let mut g = c.lock().unwrap();
                    match g.as_mut().map(|ch| ch.try_wait()) {
                        Some(Ok(None)) => {}
                        Some(Ok(Some(st))) => {
                            eprintln!("hyprseatd: audio: {name} ended ({st})");
                            *g = None;
                            break;
                        }
                        _ => {
                            *g = None;
                            break;
                        }
                    }
                    drop(g);
                    thread::sleep(Duration::from_millis(100));
                }
                if started.elapsed() > Duration::from_secs(30) {
                    backoff = Duration::from_millis(200);
                } else {
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                }
                let until = Instant::now() + backoff;
                while Instant::now() < until && !s.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        });
        Kept {
            stop,
            child,
            since,
            thread: Some(thread),
        }
    }

    /// Whether it runs and is connected to nobody (its stderr aside), some seconds after it started:
    /// a bridge whose user's PipeWire has gone. Its tunnels end then, their connections to the broker
    /// too, and the process stays.
    fn cut_off(&self, proc_: &Path) -> bool {
        if self.since.lock().unwrap().elapsed() < Duration::from_secs(5) {
            return false;
        }
        let Some(pid) = self.child.lock().unwrap().as_ref().map(Child::id) else {
            return false;
        };
        fs::read_dir(proc_.join(pid.to_string()).join("fd")).is_ok_and(|fds| {
            !fds.flatten().any(|fd| {
                fd.file_name() != "2"
                    && fs::read_link(fd.path())
                        .is_ok_and(|to| to.to_string_lossy().starts_with("socket:"))
            })
        })
    }

    /// Ends what runs: another takes its place.
    fn again(&self) {
        if let Some(ch) = &*self.child.lock().unwrap() {
            // SAFETY: signalling our own unreaped child.
            unsafe { libc::kill(ch.id() as libc::pid_t, libc::SIGTERM) };
        }
    }

    /// Has it end, soon: `stop` waits for it.
    fn tell(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Ends it: its thread ends the child (whatever it was doing) and returns.
    fn stop(&mut self) {
        self.tell();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        // the thread could not start (or panicked): nothing is left running all the same
        let ch = self.child.lock().unwrap().take();
        if let Some(ch) = ch {
            terminate(ch);
        }
    }
}

/// SIGTERM, then SIGKILL after 3 s; reaped. A process that was killed is there until all it holds
/// has closed, and that may take as long as somebody likes: a user's PipeWire gives its bridge what
/// it wants to hold, a file of their own filesystem too. It is waited for a second here, then on a
/// thread of its own.
fn terminate(mut ch: Child) {
    let ends_within = |ch: &mut Child, time: Duration| {
        let deadline = Instant::now() + time;
        while matches!(ch.try_wait(), Ok(None)) {
            if Instant::now() > deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
        true
    };
    // SAFETY: signalling our own unreaped child.
    unsafe { libc::kill(ch.id() as libc::pid_t, libc::SIGTERM) };
    if ends_within(&mut ch, Duration::from_secs(3)) {
        return;
    }
    let _ = ch.kill();
    if !ends_within(&mut ch, Duration::from_secs(1)) {
        thread::spawn(move || ch.wait());
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A node name as the broker's configs may carry it.
pub fn valid_node(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

/// A node's description without what the pro-audio profile adds to its nodes (`….pro-output-0`:
/// "Yeti X Pro", "… Controller Pro 7"): the device's name, as the desktop shows it. Others keep
/// theirs ("AirPods Pro").
pub fn plain_description(node: &str, d: &str) -> String {
    if !node.contains(".pro-output-") && !node.contains(".pro-input-") {
        return d.to_string();
    }
    let words: Vec<&str> = d.split(' ').collect();
    let cut = match words.as_slice() {
        [.., "Pro", n] if n.chars().all(|c| c.is_ascii_digit()) => 2,
        [.., "Pro"] => 1,
        _ => 0,
    };
    if cut == 0 || words.len() <= cut {
        return d.to_string();
    }
    words[..words.len() - cut].join(" ")
}

/// Which output plays for a user who has chosen none: the one of the highest `priority.session`, and
/// of two that say the same, whichever came first that time. What is plugged in at a seat has more
/// (WirePlumber's: 1000 for a card's first output, for a USB card's others 844 less 16 for each before
/// them); under it come the seat's screens, its own before what was sent to it, then what is shared
/// with it. A bridge's first endpoint has the number, those after it one less each.
pub const SCREENS: u32 = 700;
pub const SHARED: u32 = 600;
/// An admin's desktop has its own cards, and the least of them, an HDMI, has more than this: an output
/// no seat holds any more takes nobody's sound.
pub const ADMINS: u32 = 500;

/// The config of a bridge: a pulse tunnel per endpoint, a sink or a source, from the priority `first`
/// down. Each has a name for what it plays too: their WirePlumber keeps its volume under that, and
/// the tunnels' own is the same for all.
pub fn bridge_config(pulse: &Path, first: u32, endpoints: &[Endpoint]) -> String {
    let mut s = String::from(
        "# Written by hyprseatd: a seat's bridge, running as the audio broker in the user's PipeWire.\n\
         context.properties = { support.dbus = false core.daemon = false }\n\
         context.spa-libs = {\n    audio.convert.* = audioconvert/libspa-audioconvert\n    support.* = support/libspa-support\n}\n\
         context.modules = [\n    { name = libpipewire-module-protocol-native }\n    { name = libpipewire-module-client-node }\n    { name = libpipewire-module-adapter }\n",
    );
    for (
        i,
        Endpoint {
            node,
            description,
            source,
        },
    ) in endpoints.iter().enumerate()
    {
        let priority = first - i.min(99) as u32;
        let mode = if *source { "source" } else { "sink" };
        let desc: String = description
            .chars()
            .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
            .collect();
        s.push_str(&format!(
            "    {{ name = libpipewire-module-pulse-tunnel\n      args = {{\n        tunnel.mode = {mode}\n        \
             pulse.server.address = \"unix:{}\"\n        target.object = \"{node}\"\n        \
             reconnect.interval.ms = 1000\n        \
             stream.props = {{ node.name = \"hyprseat.{node}\" node.description = \"{desc}\"\n          \
             media.name = \"hyprseat.{node}\" priority.session = {priority} }}\n      }} }}\n",
            pulse.display()
        ));
    }
    s.push_str("]\n");
    s
}

/// A command run as the broker, in its runtime directory, with its configuration.
fn command(cfg: &Config, user: &User, bin: &Path) -> Command {
    let mut c = Command::new(bin);
    c.env_clear()
        .env("PATH", "/usr/bin")
        .env("HOME", &cfg.run_dir)
        .env("XDG_RUNTIME_DIR", &cfg.run_dir)
        .env("PIPEWIRE_RUNTIME_DIR", &cfg.run_dir)
        .env("PIPEWIRE_CONFIG_DIR", &cfg.config_dir)
        .env("XDG_CONFIG_HOME", &cfg.config_dir)
        .env("DISABLE_RTKIT", "1")
        // what it says goes where `log` says, once; and a connection of its own to the journal
        // would hide that a bridge has lost the others (`Kept::cut_off`)
        .env("PIPEWIRE_LOG_SYSTEMD", "false")
        .current_dir(&cfg.run_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        // (with a uid to change to, std drops every supplementary group first)
        .uid(user.uid)
        .gid(user.gid);
    // (WirePlumber ends at a SIGTERM only if it hears it)
    unix::hears_signals(&mut c);
    c
}

/// What the broker's programs say goes to the journal, each one's under a name of its own
/// (`hyprseat-audio-pipewire`). As debug: should one say too much, the journal leaves out its lines
/// and not the daemon's. (WirePlumber sees that it is the journal, and writes there itself, as
/// `wireplumber`.)
fn log(name: &str) -> Stdio {
    unix::journal(&format!("hyprseat-audio-{name}"), 7).map_or_else(|_| Stdio::null(), Stdio::from)
}

/// Writes a file in the broker's directory: a new one, put in its place. What is there already may
/// be a link the broker's account made.
fn write_new(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("new");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::File::options()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.set_permissions(fs::Permissions::from_mode(0o644))?;
    fs::rename(&tmp, path)
}

/// The broker, running.
pub struct Broker {
    cfg: Config,
    host: Host,
    user: User,
    procs: Mutex<Vec<Kept>>,
    bridges: Mutex<BTreeMap<String, Bridge>>,
    /// Held while a bridge changes, and never while one ends. Whether the broker stopped: no bridge
    /// starts any more.
    changing: Mutex<bool>,
    /// What sees to the end of the bridges that are gone, by key: the next one of the same key, which
    /// has the same names, starts after it.
    ending: Mutex<BTreeMap<String, thread::JoinHandle<()>>>,
    /// The HDMI audio of each output, as last seen: an output nobody drives has no ELD, and its
    /// audio is still where it was.
    known: Mutex<BTreeMap<String, String>>,
    /// The HDMI cards it took (PCI addresses).
    cards: Vec<String>,
    /// Outputs whose audio was detached from their monitor: to a seat, or `seat0` (the admins).
    routes: Mutex<BTreeMap<String, String>>,
    /// The seats with a user logged in: their outputs and the user. Held while their bridges change.
    seats: Mutex<BTreeMap<String, (Vec<String>, u32)>>,
    /// The integrated GPU's HDMI PCMs it plays on now (a seat's user hears their output), by node.
    pcms: Mutex<BTreeMap<String, Taken>>,
    /// The outputs whose audio is such a PCM, as last seen (until a discrete GPU's has them): the
    /// desktop plays on them itself.
    shared: Mutex<BTreeSet<String>>,
}

/// A PCM of a card the desktop keeps, taken while a seat's user hears it: the broker may open it
/// (an ACL beside the desktop's user, on it and its card's control), and a node of the broker
/// plays on it for as long as the process that made it runs.
struct Taken {
    out: SharedOutput,
    kept: Kept,
}

/// Whether `path`'s ACL lets `uid` read and write (an entry of its own: `system.posix_acl_access`,
/// version 2, then 8-byte entries: tag, permissions, id).
pub(crate) fn acl_has(path: &Path, uid: u32) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut buf = [0u8; 2048];
    // SAFETY: c is a NUL-terminated path, buf is ours and its length is given.
    let n = unsafe {
        libc::getxattr(
            c.as_ptr(),
            c"system.posix_acl_access".as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if n < 4 {
        return false;
    }
    const ACL_USER: u16 = 2;
    buf[4..n as usize].as_chunks::<8>().0.iter().any(|e| {
        u16::from_le_bytes([e[0], e[1]]) == ACL_USER
            && u16::from_le_bytes([e[2], e[3]]) & 6 == 6
            && u32::from_le_bytes([e[4], e[5], e[6], e[7]]) == uid
    })
}

/// Where an output's audio goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Seat(String),
    /// The admins' own sessions.
    Admins,
    /// Nobody: its seat shows the login screen.
    Nobody,
}

/// Where the audio of an output goes: where it was detached to (`route`: a seat while its user is
/// logged in, else the admins), else to the seat holding its monitor (`holder`) while its user is
/// logged in, else, when no seat holds it, to the admins.
pub fn route_of(
    route: Option<&str>,
    holder: Option<&str>,
    logged_in: impl Fn(&str) -> bool,
) -> Target {
    match (route, holder) {
        (Some("seat0"), _) => Target::Admins,
        (Some(s), _) if logged_in(s) => Target::Seat(s.to_string()),
        (Some(_), _) => Target::Admins,
        (None, Some(s)) if logged_in(s) => Target::Seat(s.to_string()),
        (None, Some(_)) => Target::Nobody,
        (None, None) => Target::Admins,
    }
}

fn sink(output: &str, node: String) -> Endpoint {
    Endpoint::sink(node, format!("{output} (Hyprseat)"))
}

struct Bridge {
    uid: u32,
    endpoints: Vec<Endpoint>,
    /// The PipeWire it was let into last.
    into: Arc<Mutex<Option<UserPipeWire>>>,
    kept: Kept,
}

impl std::fmt::Debug for Broker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Broker")
            .field("user", &self.cfg.user)
            .field("cards", &self.cards)
            .finish_non_exhaustive()
    }
}

const RULES: &str = "72-hyprseat-audio.rules";

impl Broker {
    fn pulse(&self) -> PathBuf {
        self.cfg.run_dir.join("pulse/native")
    }

    fn base_command(&self, bin: &Path) -> Command {
        command(&self.cfg, &self.user, bin)
    }

    /// Starts the broker: takes the HDMI cards, then runs PipeWire, WirePlumber and pipewire-pulse.
    pub fn start(cfg: Config, host: Host) -> io::Result<Arc<Broker>> {
        let user = User::by_name(&cfg.user).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("no user {}", cfg.user))
        })?;
        if user.uid == 0 {
            return Err(io::Error::other("the audio broker cannot be root"));
        }
        if !cfg.run_dir.exists() {
            fs::DirBuilder::new().mode(0o700).create(&cfg.run_dir)?;
        }
        std::os::unix::fs::chown(&cfg.run_dir, Some(user.uid), Some(user.gid))?;
        fs::set_permissions(&cfg.run_dir, fs::Permissions::from_mode(0o700))?;
        let cards: Vec<String> = if cfg.take_cards {
            crate::audio::hdmi_cards(&host)?
                .into_iter()
                .map(|c| c.pci)
                .collect()
        } else {
            Vec::new()
        };
        let b = Arc::new(Broker {
            cfg,
            host,
            user,
            procs: Mutex::new(Vec::new()),
            bridges: Mutex::new(BTreeMap::new()),
            changing: Mutex::new(false),
            ending: Mutex::new(BTreeMap::new()),
            known: Mutex::new(BTreeMap::new()),
            cards,
            routes: Mutex::new(BTreeMap::new()),
            seats: Mutex::new(BTreeMap::new()),
            pcms: Mutex::new(BTreeMap::new()),
            shared: Mutex::new(BTreeSet::new()),
        });
        if !b.cards.is_empty() {
            b.take_cards()?;
        }
        let socket = b.cfg.run_dir.join("pipewire-0");
        let mut procs = Vec::new();
        {
            let me = Arc::clone(&b);
            procs.push(Kept::start("pipewire".into(), None, move || {
                let mut c = me.base_command(&me.cfg.pipewire);
                c.arg("-c").arg("pipewire.conf").stderr(log("pipewire"));
                Ok(c)
            }));
        }
        // WirePlumber and the pulse server start over until PipeWire's socket is there
        for (name, bin, conf) in [
            ("wireplumber", b.cfg.wireplumber.clone(), None),
            (
                "pipewire-pulse",
                b.cfg.pipewire.clone(),
                Some("pipewire-pulse.conf"),
            ),
        ] {
            let me = Arc::clone(&b);
            let socket = socket.clone();
            procs.push(Kept::start(name.into(), None, move || {
                let mut c = me.base_command(&bin);
                match conf {
                    Some(conf) => c.arg("-c").arg(conf),
                    None => c.args(["-p", "hyprseat-broker"]),
                };
                c.env("PIPEWIRE_REMOTE", &socket).stderr(log(name));
                Ok(c)
            }));
        }
        *b.procs.lock().unwrap() = procs;
        Ok(b)
    }

    fn rules_path(&self) -> PathBuf {
        self.host.rules_dir.join(RULES)
    }

    /// The broker's HDMI cards: theirs alone, no seat's (no ACL for the active session).
    fn take_cards(&self) -> io::Result<()> {
        let mut text = String::from("# Written by hyprseatd: the HDMI audio of discrete GPUs belongs to the audio broker.\n");
        for pci in &self.cards {
            if !pci
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b":.".contains(&b))
            {
                continue;
            }
            text.push_str(&format!(
                "SUBSYSTEM==\"sound\", KERNELS==\"{pci}\", TAG-=\"uaccess\", TAG-=\"seat\", \
                 OWNER:=\"{}\", GROUP:=\"root\", MODE:=\"0600\"\n",
                self.user.uid
            ));
        }
        let path = self.rules_path();
        let tmp = path.with_extension("new");
        fs::File::create(&tmp)?.write_all(text.as_bytes())?;
        fs::rename(&tmp, &path)?;
        self.retrigger()?;
        // what logind granted before the rule stays until removed
        for n in self.card_nodes() {
            let _ = Command::new(&self.cfg.setfacl).arg("-b").arg(&n).status();
        }
        Ok(())
    }

    fn card_nodes(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in fs::read_dir(self.host.sys.join("class/sound"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Ok(dev) = fs::canonicalize(e.path()) else {
                continue;
            };
            let on_card = self
                .cards
                .iter()
                .any(|p| dev.components().any(|c| c.as_os_str() == p.as_str()));
            let name = e.file_name().to_string_lossy().into_owned();
            if on_card && !name.starts_with("card") {
                out.push(self.host.dev.join("snd").join(name));
            }
        }
        out
    }

    fn retrigger(&self) -> io::Result<()> {
        let Some(udevadm) = &self.host.udevadm else {
            return Ok(());
        };
        Command::new(udevadm)
            .args(["control", "--reload"])
            .status()?;
        for pci in &self.cards {
            let dev = self.host.sys.join("bus/pci/devices").join(pci);
            Command::new(udevadm)
                .args([
                    "trigger",
                    "--action=change",
                    "--subsystem-match=sound",
                    "--parent-match",
                ])
                .arg(&dev)
                .status()?;
        }
        Command::new(udevadm)
            .args(["settle", "--timeout=10"])
            .status()?;
        Ok(())
    }

    /// The integrated GPU's HDMI PCMs that play on a connector (none in tests: they leave the
    /// desktop's audio alone).
    fn shared_outputs(&self) -> Vec<SharedOutput> {
        if !self.cfg.take_cards {
            return Vec::new();
        }
        crate::audio::shared_outputs(&self.host, |card, pcm| {
            crate::audio::read_eld(&self.host, card, pcm).ok()
        })
        .unwrap_or_default()
    }

    /// The integrated GPU's HDMI PCMs: the broker plays on one while a seat's user hears its
    /// output (`seats`: those logged in); else it is the desktop's alone again. The desktop's user
    /// keeps their access all along: without it their PipeWire would drop the whole card, the
    /// speakers too. Whoever opens the PCM first plays on it.
    fn share_pcms(&self, seats: &BTreeMap<String, (Vec<String>, u32)>) {
        let routes = self.routes();
        let want: Vec<SharedOutput> = if seats.is_empty() {
            Vec::new()
        } else {
            self.shared_outputs()
        }
        .into_iter()
        .filter(|o| {
            let holder = seats
                .iter()
                .find(|(_, (own, _))| own.contains(&o.connector))
                .map(|(s, _)| s.as_str());
            matches!(
                route_of(routes.get(&o.connector).map(String::as_str), holder, |s| {
                    seats.contains_key(s)
                }),
                Target::Seat(_)
            )
        })
        .collect();
        let mut taken = self.pcms.lock().unwrap();
        let gone: Vec<String> = taken
            .iter()
            .filter(|(_, t)| !want.contains(&t.out))
            .map(|(n, _)| n.clone())
            .collect();
        for n in gone {
            if let Some(mut t) = taken.remove(&n) {
                t.kept.stop();
                let [pcm, control] = t.out.nodes();
                self.acl(&pcm, false);
                // the card's control, unless another of its PCMs is still taken
                if !taken.values().any(|o| o.out.card == t.out.card) {
                    self.acl(&control, false);
                }
                eprintln!("hyprseatd: audio: {} back to the desktop", t.out.connector);
            }
        }
        for o in want {
            // (again each time: logind may have rewritten the ACLs)
            for n in o.nodes() {
                self.acl(&n, true);
            }
            if let std::collections::btree_map::Entry::Vacant(e) = taken.entry(o.node()) {
                eprintln!(
                    "hyprseatd: audio: {} played by the broker (hw:{},{})",
                    o.connector, o.id, o.pcm
                );
                let kept = self.pcm_node(&o);
                e.insert(Taken { out: o, kept });
            }
        }
    }

    /// Gives (or takes back) the broker an ACL entry on a sound device node (`pcmC2D3p`).
    fn acl(&self, node: &str, on: bool) {
        let path = self.host.dev.join("snd").join(node);
        let uid = self.user.uid;
        if acl_has(&path, uid) == on {
            return;
        }
        let mut c = Command::new(&self.cfg.setfacl);
        match on {
            true => c.arg("-m").arg(format!("u:{uid}:rw")),
            false => c.arg("-x").arg(format!("u:{uid}")),
        };
        if let Err(e) = c.arg(&path).stderr(Stdio::null()).status() {
            eprintln!("hyprseatd: audio: setfacl {}: {e}", path.display());
        }
    }

    /// The broker's node for a PCM of a card it does not own: made by a `pw-cli` that keeps it
    /// while it runs (without WirePlumber, which would set up the whole card).
    fn pcm_node(&self, o: &SharedOutput) -> Kept {
        let (cfg, user) = (self.cfg.clone(), self.user.clone());
        let socket = cfg.run_dir.join("pipewire-0");
        let props = format!(
            "{{ factory.name = api.alsa.pcm.sink node.name = \"{}\" node.description = \"{}\" \
             media.class = Audio/Sink api.alsa.path = \"hw:{},{}\" }}",
            o.node(),
            o.connector,
            o.id,
            o.pcm
        );
        let node = o.node();
        Kept::start(format!("{} audio", o.connector), None, move || {
            let mut c = command(&cfg, &user, &cfg.pw_cli);
            // a client: the system's client.conf, not the broker's server configs
            c.env_remove("PIPEWIRE_CONFIG_DIR")
                .arg("-r")
                .arg(&socket)
                .arg("-m")
                .args(["create-node", "adapter"])
                .arg(&props)
                .stderr(log(&node));
            Ok(c)
        })
    }

    /// The outputs with audio in the broker: (output, the broker's node), named ones first.
    pub fn outputs(&self) -> Vec<(String, String)> {
        let live: BTreeMap<String, String> = crate::audio::hdmi_outputs(&self.host, |card, pcm| {
            crate::audio::read_eld(&self.host, card, pcm).ok()
        })
        .unwrap_or_default()
        .into_iter()
        .map(|o| (o.connector.clone(), o.node()))
        .collect();
        let mut live = live;
        let shared = self.shared_outputs();
        {
            // remembered as the known nodes are: a monitor nobody drives has no ELD
            let mut s = self.shared.lock().unwrap();
            s.retain(|o| !live.contains_key(o));
            s.extend(shared.iter().map(|o| o.connector.clone()));
        }
        live.extend(shared.iter().map(|o| (o.connector.clone(), o.node())));
        let mut known = self.known.lock().unwrap();
        // what another output shows now is no longer the remembered one's
        known.retain(|o, n| live.contains_key(o) || !live.values().any(|l| l == n));
        known.extend(live);
        let mut out = known.clone();
        out.extend(self.cfg.outputs.clone());
        out.into_iter().collect()
    }

    /// Detaches the audio of `output` from its monitor, to `to` (a seat, `seat0` for the admins), or
    /// (None) lets it follow its monitor again; the seats' bridges follow at once.
    pub fn route(self: &Arc<Self>, output: &str, to: Option<String>) {
        {
            let mut r = self.routes.lock().unwrap();
            match to {
                Some(t) => r.insert(output.to_string(), t),
                None => r.remove(output),
            };
        }
        self.sync_seats();
    }

    /// The outputs whose audio was detached, and where to.
    pub fn routes(&self) -> BTreeMap<String, String> {
        self.routes.lock().unwrap().clone()
    }

    /// The outputs whose audio was detached under the daemon before (`routes`).
    pub fn restore_routes(&self, routes: BTreeMap<String, String>) {
        *self.routes.lock().unwrap() = routes;
    }

    /// Forgets the routes to `seat` (it ended); whether there were any.
    pub fn unroute_seat(&self, seat: &str) -> bool {
        let mut r = self.routes.lock().unwrap();
        let before = r.len();
        r.retain(|_, t| t != seat);
        r.len() < before
    }

    /// Whether `seat` has a user logged in, as the broker knows.
    pub fn logged_in(&self, seat: &str) -> bool {
        self.seats.lock().unwrap().contains_key(seat)
    }

    /// The user of `seat`, on `outputs`, logged in (Some) or out: its bridge follows.
    pub fn seat_user(self: &Arc<Self>, seat: &str, outputs: &[String], uid: Option<u32>) {
        let mut seats = self.seats.lock().unwrap();
        match uid {
            Some(u) => seats.insert(seat.to_string(), (outputs.to_vec(), u)),
            None => seats.remove(seat),
        };
        self.bridge_seats(&seats, Some(seat));
    }

    /// Brings each logged-in seat's bridge up to date: what is routed to it, and its own outputs'
    /// audio unless detached.
    pub fn sync_seats(self: &Arc<Self>) {
        let seats = self.seats.lock().unwrap();
        self.bridge_seats(&seats, None);
    }

    fn bridge_seats(
        self: &Arc<Self>,
        seats: &BTreeMap<String, (Vec<String>, u32)>,
        only: Option<&str>,
    ) {
        self.share_pcms(seats);
        if let Some(s) = only.filter(|s| !seats.contains_key(*s)) {
            self.unbridge(s);
            return;
        }
        let routes = self.routes();
        let outputs = self.outputs();
        for (seat, (own, uid)) in seats.iter().filter(|(s, _)| only.is_none_or(|o| o == *s)) {
            let mut hears: Vec<&(String, String)> = outputs
                .iter()
                .filter(|(o, _)| {
                    route_of(
                        routes.get(o).map(String::as_str),
                        own.contains(o).then_some(seat.as_str()),
                        |s| seats.contains_key(s),
                    ) == Target::Seat(seat.clone())
                })
                .collect();
            // its own first, in its order: the first is the one that plays
            hears.sort_by_key(|(o, _)| own.iter().position(|s| s == o).unwrap_or(own.len()));
            let sinks: Vec<Endpoint> = hears.into_iter().map(|(o, n)| sink(o, n.clone())).collect();
            self.bridge(seat, *uid, SCREENS, &sinks);
        }
    }

    /// What the admins hear: the outputs whose audio goes to them, `holders` being which seat
    /// holds which output's monitor.
    pub fn admin_sinks(&self, holders: &BTreeMap<String, String>) -> Vec<Endpoint> {
        let routes = self.routes();
        let outputs = self.outputs();
        // the desktop plays on an integrated GPU's HDMI itself
        let shared = self.shared.lock().unwrap().clone();
        outputs
            .into_iter()
            .filter(|(o, _)| !shared.contains(o))
            .filter(|(o, _)| {
                route_of(
                    routes.get(o).map(String::as_str),
                    holders.get(o).map(String::as_str),
                    |s| self.logged_in(s),
                ) == Target::Admins
            })
            .map(|(o, n)| sink(&o, n))
            .collect()
    }

    /// The broker's own uid.
    pub fn uid(&self) -> u32 {
        self.user.uid
    }

    /// Brings `endpoints` into the PipeWire of `uid`, under `seat` (a key: a seat, an admin, a
    /// user's shares), replacing what that key had; the first of them has the priority `first`.
    pub fn bridge(self: &Arc<Self>, seat: &str, uid: u32, first: u32, endpoints: &[Endpoint]) {
        let stopped = self.changing.lock().unwrap();
        if *stopped {
            return;
        }
        let endpoints: Vec<Endpoint> = endpoints
            .iter()
            .filter(|e| valid_node(&e.node))
            .cloned()
            .collect();
        // the same bridge already runs: left alone, not a glitch in the user's audio
        if let Some(b) = (self.bridges.lock().unwrap().get(seat))
            .filter(|b| b.uid == uid && b.endpoints == endpoints)
        {
            // unless their PipeWire ended: what it played into went with it, and another may be there
            if b.kept.cut_off(&self.host.proc_) {
                eprintln!("hyprseatd: {seat}: audio: their PipeWire ended");
                b.kept.again();
            }
            return;
        }
        self.unbridge_locked(seat);
        if endpoints.is_empty() {
            return;
        }
        let before = self.ending.lock().unwrap().remove(seat);
        let runtime = self.runtime(uid);
        let conf = self.conf(seat);
        let config = bridge_config(&self.pulse(), first, &endpoints);
        let (cfg, user) = (self.cfg.clone(), self.user.clone());
        let name = format!("bridge-{seat}");
        let into: Arc<Mutex<Option<UserPipeWire>>> = Arc::default();
        let last = Arc::clone(&into);
        let kept = Kept::start(format!("bridge of {seat}"), before, move || {
            write_new(&conf, &config)?;
            // the broker may reach the user's PipeWire while they are on the seat (again each
            // time: their PipeWire may come up after the bridge, or start over)
            let theirs = UserPipeWire::open(&runtime, uid)?;
            theirs.answers()?;
            theirs.admit(&cfg.setfacl, user.uid, true)?;
            let mut c = command(&cfg, &user, &cfg.pipewire);
            c.arg("-c")
                .arg(&conf)
                .env("PIPEWIRE_REMOTE", theirs.path())
                .stderr(log(&name));
            theirs.give(&mut c);
            // open for as long as the command needs it, and to take the permission back
            *last.lock().unwrap() = Some(theirs);
            Ok(c)
        });
        self.bridges.lock().unwrap().insert(
            seat.to_string(),
            Bridge {
                uid,
                endpoints,
                into,
                kept,
            },
        );
    }

    /// The runtime directory of a user.
    fn runtime(&self, uid: u32) -> PathBuf {
        self.cfg.user_runtime.join(uid.to_string())
    }

    /// The configuration of the bridge of `seat`.
    fn conf(&self, seat: &str) -> PathBuf {
        self.cfg.run_dir.join(format!("bridge-{seat}.conf"))
    }

    /// The broker's nodes of a device: those named for its port (`devices`), else those of its
    /// sound cards (`cards`). Read from the broker's PipeWire as it is now: none until its
    /// WirePlumber has set the cards up.
    pub fn device_endpoints(&self, port: &str, cards: &[u32]) -> Vec<Endpoint> {
        let named = self.cfg.devices.get(port);
        if named.is_none() && cards.is_empty() {
            return Vec::new();
        }
        let out = match self
            .base_command(&self.cfg.pw_dump)
            .env("PIPEWIRE_REMOTE", self.cfg.run_dir.join("pipewire-0"))
            // a client: the system's client.conf, not the broker's server configs
            .env_remove("PIPEWIRE_CONFIG_DIR")
            // (the broker's commands write nowhere by default)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(o) if o.status.success() => o.stdout,
            Ok(o) => {
                eprintln!(
                    "hyprseatd: audio: pw-dump: {}: {}",
                    o.status,
                    String::from_utf8_lossy(&o.stderr).trim()
                );
                return Vec::new();
            }
            Err(e) => {
                eprintln!("hyprseatd: audio: pw-dump: {e}");
                return Vec::new();
            }
        };
        let Ok(serde_json::Value::Array(objects)) = serde_json::from_slice(&out) else {
            return Vec::new();
        };
        let mut eps = Vec::new();
        for o in &objects {
            if o["type"] != "PipeWire:Interface:Node" {
                continue;
            }
            let props = &o["info"]["props"];
            let text = |k: &str| match &props[k] {
                serde_json::Value::String(s) => Some(s.clone()),
                serde_json::Value::Number(n) => Some(n.to_string()),
                _ => None,
            };
            let Some(name) = text("node.name") else {
                continue;
            };
            let class = text("media.class").unwrap_or_default();
            let source = match class.as_str() {
                "Audio/Sink" => false,
                "Audio/Source" | "Audio/Source/Virtual" => true,
                _ => continue,
            };
            let mine = match named {
                Some(n) => n.contains(&name),
                None => ["alsa.card", "api.alsa.pcm.card", "api.alsa.card"]
                    .iter()
                    .filter_map(|k| text(k)?.parse::<u32>().ok())
                    .any(|c| cards.contains(&c)),
            };
            if mine {
                eps.push(Endpoint {
                    description: text("node.description")
                        .map(|d| plain_description(&name, &d))
                        .unwrap_or_else(|| name.clone()),
                    node: name,
                    source,
                });
            }
        }
        eps.sort_by(|a, b| a.node.cmp(&b.node));
        eps
    }

    /// Has the bridge of `seat` end, and the broker's way into its user's PipeWire with it.
    pub fn unbridge(self: &Arc<Self>, seat: &str) {
        let _one = self.changing.lock().unwrap();
        self.unbridge_locked(seat);
    }

    /// With `changing` held, which its end is not waited for with: that may take a user as long as
    /// they like (`terminate`), and everybody else's sound would wait too.
    fn unbridge_locked(self: &Arc<Self>, seat: &str) {
        let Some(mut b) = self.bridges.lock().unwrap().remove(seat) else {
            return;
        };
        b.kept.tell();
        let (me, conf) = (Arc::clone(self), self.conf(seat));
        let end = thread::spawn(move || {
            b.kept.stop();
            let _ = fs::remove_file(conf);
            // (one that did not get there may have come after one that did)
            let into = (b.into.lock().unwrap().take())
                .or_else(|| UserPipeWire::open(&me.runtime(b.uid), b.uid).ok());
            let _one = me.changing.lock().unwrap();
            let still = (me.bridges.lock().unwrap().values()).any(|o| o.uid == b.uid);
            if let Some(theirs) = into.filter(|_| !still) {
                let _ = theirs.admit(&me.cfg.setfacl, me.user.uid, false);
            }
        });
        let mut ending = self.ending.lock().unwrap();
        ending.retain(|_, t| !t.is_finished());
        ending.insert(seat.to_string(), end);
    }

    /// Ends the bridges whose key `gone` says are gone.
    pub fn unbridge_others(self: &Arc<Self>, gone: impl Fn(&str) -> bool) {
        let keys: Vec<String> = self
            .bridges
            .lock()
            .unwrap()
            .keys()
            .filter(|k| gone(k))
            .cloned()
            .collect();
        for k in keys {
            self.unbridge(&k);
        }
    }

    /// Stops everything and gives the HDMI cards back to the seats.
    pub fn stop(self: &Arc<Self>) {
        {
            let mut stopped = self.changing.lock().unwrap();
            *stopped = true;
            let seats: Vec<String> = self.bridges.lock().unwrap().keys().cloned().collect();
            for s in seats {
                self.unbridge_locked(&s);
            }
        }
        // all at the same time: a few seconds, however many do not want to
        let ending = std::mem::take(&mut *self.ending.lock().unwrap());
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until && !ending.values().all(|t| t.is_finished()) {
            thread::sleep(Duration::from_millis(20));
        }
        self.share_pcms(&BTreeMap::new());
        for mut k in self.procs.lock().unwrap().drain(..).rev() {
            k.stop();
        }
        if self.cards.is_empty() {
            return;
        }
        let _ = fs::remove_file(self.rules_path());
        if let Err(e) = self.retrigger() {
            eprintln!("hyprseatd: audio: giving the HDMI cards back: {e}");
        }
        // udev sets no owner on a change without our rule: the nodes would stay the broker's
        for n in self.card_nodes() {
            let _ = std::os::unix::fs::chown(&n, Some(0), None);
        }
    }
}
