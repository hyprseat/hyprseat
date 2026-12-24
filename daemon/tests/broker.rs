//! The audio broker's bridges, with stand-ins for its programs and a user whose PipeWire is only a
//! socket: what becomes of one bridge is nobody else's business.

use hyprseatd::broker::{Broker, Config};
use hyprseatd::input::Host;
use hyprseatd::seat::User;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// The stand-in for `pipewire`. A bridge says that it starts, and whether the one before it was still
/// there; then it does what `<its key>.does` says, else it waits until it is ended.
const PIPEWIRE: &str = r#"
key=${2##*/bridge-}
[ "$key" != "$2" ] || exec sleep 600
key=${key%.conf}
cd WORLD
[ -e "$2" ] || echo "$key: no config" >>said
if [ -e "$key.pid" ] && kill -0 "$(cat "$key.pid")" 2>/dev/null; then echo "$key: two" >>said; fi
echo $$ >"$key.pid"
echo "$key" >>said
[ ! -e "$key.does" ] || . "./$key.does"
exec sleep 600
"#;

const SOON: Duration = Duration::from_secs(3);

struct World {
    dir: PathBuf,
    uid: u32,
    broker: Arc<Broker>,
}

impl World {
    /// None as root, saying so: the broker never runs as root.
    fn new(name: &str) -> Option<World> {
        // SAFETY: plain query.
        let uid = unsafe { libc::getuid() };
        if uid == 0 {
            println!("skipped: the sound broker does not run as root");
            return None;
        }
        let dir =
            std::env::temp_dir().join(format!("hyprseat-broker-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for d in ["sys/class/sound", "sys/class/drm", "dev/snd", "rules"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        fs::create_dir_all(dir.join(format!("run/{uid}"))).unwrap();
        let program = |name: &str, body: &str| {
            let p = dir.join(name);
            let body = body.replace("WORLD", &dir.display().to_string());
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let cfg = Config {
            config_dir: dir.join("config"),
            run_dir: dir.join("broker"),
            user_runtime: dir.join("run"),
            pipewire: program("pipewire", PIPEWIRE),
            wireplumber: program("wireplumber", "exec sleep 600"),
            pw_dump: "/bin/false".into(),
            pw_cli: "/bin/false".into(),
            setfacl: program("setfacl", "echo \"$1 $2\" >>WORLD/acl"),
            take_cards: false,
            outputs: ["DP-1", "DP-2", "DP-3"]
                .map(|o| (o.to_string(), format!("node-{o}")))
                .into(),
            ..Config::system(&User::name_of(uid).unwrap())
        };
        let host = Host {
            sys: dir.join("sys"),
            dev: dir.join("dev"),
            rules_dir: dir.join("rules"),
            udevadm: None,
            ..Host::real()
        };
        let broker = Broker::start(cfg, host).unwrap();
        Some(World { dir, uid, broker })
    }

    fn socket(&self) -> PathBuf {
        self.dir.join(format!("run/{}/pipewire-0", self.uid))
    }

    /// The user's PipeWire: a socket, and somebody listening there.
    fn pipewire(&self) -> UnixListener {
        let _ = fs::remove_file(self.socket());
        UnixListener::bind(self.socket()).unwrap()
    }

    /// It ends, and leaves its socket behind. (A program another test is starting has a copy of what
    /// listened until it runs.)
    fn ends(&self, pipewire: UnixListener) {
        drop(pipewire);
        wait_for("a PipeWire's end", SOON, || {
            UnixStream::connect(self.socket()).is_err()
        });
    }

    /// The user signs in at the seat `key`, on `outputs`.
    fn sign_in(&self, key: &str, outputs: &[&str]) {
        let outputs: Vec<String> = outputs.iter().map(|o| o.to_string()).collect();
        self.broker.seat_user(key, &outputs, Some(self.uid));
    }

    fn sign_out(&self, key: &str) {
        self.broker.seat_user(key, &[], None);
    }

    /// What the bridge of `key` does once it has started (sh).
    fn does(&self, key: &str, what: &str) {
        fs::write(self.dir.join(format!("{key}.does")), what).unwrap();
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.dir.join(file)).unwrap_or_default()
    }

    /// How many bridges of `key` have started.
    fn starts(&self, key: &str) -> usize {
        self.read("said").lines().filter(|l| *l == key).count()
    }

    /// The last one's process.
    fn pid(&self, key: &str) -> u32 {
        self.read(&format!("{key}.pid")).trim().parse().unwrap()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.broker.stop();
        if !thread::panicking() {
            fs::remove_dir_all(&self.dir).unwrap();
        }
    }
}

/// Whether there is such a process, be it one that has ended and that nobody has waited for.
fn there(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn wait_for(what: &str, limit: Duration, mut yes: impl FnMut() -> bool) {
    let since = Instant::now();
    while !yes() {
        assert!(since.elapsed() < limit, "{what}: not within {limit:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

const STUBBORN: &str = "trap '' TERM; while :; do sleep 0.1; done";

#[test]
fn a_bridge_that_does_not_want_to_end_keeps_nobody_waiting() {
    let Some(w) = World::new("stubborn") else {
        return;
    };
    let _pipewire = w.pipewire();
    w.does("tv", STUBBORN);
    w.sign_in("tv", &["DP-1"]);
    wait_for("a bridge", SOON, || w.starts("tv") == 1);
    let first = w.pid("tv");

    // signed out there; somebody signs in elsewhere, and there again
    let since = Instant::now();
    w.sign_out("tv");
    w.sign_in("desk", &["DP-2"]);
    w.sign_in("tv", &["DP-1"]);
    w.broker.sync_seats();
    let took = since.elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
    wait_for("sound at the other seat", SOON, || w.starts("desk") == 1);
    assert!(there(first), "it was to take its time");
    // the next one there has its names: it starts when that one is gone
    wait_for("the next one", 3 * SOON, || w.starts("tv") == 2);
    assert!(!there(first));

    // the broker ends: not one after the other
    w.does("desk", STUBBORN);
    w.sign_out("desk");
    w.sign_in("desk", &["DP-2"]);
    wait_for("another", SOON, || w.starts("desk") == 2);
    let left = [w.pid("tv"), w.pid("desk")];
    let since = Instant::now();
    w.broker.stop();
    let took = since.elapsed();
    assert!(took < Duration::from_secs(6), "{took:?}");
    assert!(!left.into_iter().any(there), "left behind");
    // the way in is closed behind them, and nobody goes in any more
    let out = format!("-x u:{}", w.uid);
    assert_eq!(w.read("acl").lines().last(), Some(out.as_str()));
    w.sign_in("tv", &["DP-1"]);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(w.starts("tv"), 2);
    let said = w.read("said");
    assert!(!said.contains(':'), "{said}");
}

/// Not a test: what the bridge of the next one becomes. A process of its own traces it, so it does
/// not end at a SIGTERM; and once killed it is still there until that process lets go of it, as one
/// is that waits for a file of its user's to close.
#[test]
#[ignore = "it is the bridge of the test after it"]
fn held() {
    // SAFETY: system calls only, in the child too, which is alone with a copy of our memory.
    unsafe {
        const ANY: libc::c_ulong = libc::c_ulong::MAX;
        libc::prctl(libc::PR_SET_PTRACER, ANY, 0, 0, 0);
        let me = libc::getpid();
        if libc::fork() == 0 {
            let none = std::ptr::null_mut::<libc::c_void>();
            let name = match libc::ptrace(libc::PTRACE_SEIZE, me, none, none) {
                0 => c"held",
                _ => c"not-held",
            };
            libc::creat(name.as_ptr(), 0o600);
            for _ in 0..600 {
                if libc::access(c"let-go".as_ptr(), libc::F_OK) == 0 {
                    break;
                }
                libc::usleep(50_000);
            }
            libc::_exit(0);
        }
    }
    thread::sleep(Duration::from_secs(60));
}

#[test]
fn a_bridge_that_is_there_even_when_killed_keeps_nobody_waiting() {
    let Some(w) = World::new("held") else {
        return;
    };
    let _pipewire = w.pipewire();
    let me = std::env::current_exe().unwrap();
    let held = format!("exec '{}' --exact held --ignored", me.display());
    w.does("tv", &held);
    w.sign_in("tv", &["DP-1"]);
    let is = |f: &str| w.dir.join(f).exists();
    wait_for("a bridge", 2 * SOON, || is("held") || is("not-held"));
    if is("not-held") {
        println!("skipped: a program may not trace another here (kernel.yama.ptrace_scope)");
        return;
    }
    let pid = w.pid("tv");

    let since = Instant::now();
    w.sign_out("tv");
    w.sign_in("desk", &["DP-2"]);
    wait_for("sound at the other seat", SOON, || w.starts("desk") == 1);
    w.broker.stop();
    let took = since.elapsed();
    assert!(took < Duration::from_secs(8), "{took:?}");
    let state = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    assert!(state.contains(") Z "), "killed, and still there: {state}");
    // whoever keeps it lets go: it is not left for ever
    fs::write(w.dir.join("let-go"), "").unwrap();
    wait_for("its end", SOON, || !there(pid));
}

/// A PipeWire that ended may leave its socket behind: a bridge would end as soon as it starts, and be
/// started again for as long as its user is at the seat.
#[test]
fn a_pipewire_that_is_gone_gets_no_bridge() {
    let Some(w) = World::new("gone") else {
        return;
    };
    w.ends(w.pipewire());
    w.sign_in("tv", &["DP-1"]);
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(w.starts("tv"), 0);
    let theirs = w.pipewire();
    wait_for("a bridge", 4 * SOON, || w.starts("tv") == 1);

    // it ends: the bridge is connected to nobody, as this stand-in always is
    let first = w.pid("tv");
    w.ends(theirs);
    wait_for("the bridge's end", 4 * SOON, || {
        w.broker.sync_seats();
        !there(first)
    });
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(w.starts("tv"), 1);
    let _another = w.pipewire();
    wait_for("another bridge", 4 * SOON, || w.starts("tv") == 2);
}

/// The daemon blocks SIGTERM, which it reads from a descriptor, and what it starts would begin so.
#[test]
fn the_broker_ends_at_once_when_nobody_minds() {
    // SAFETY: this test's own thread, which ends with it, and those it starts.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
    let Some(w) = World::new("signals") else {
        return;
    };
    let _pipewire = w.pipewire();
    w.sign_in("tv", &["DP-1"]);
    wait_for("a bridge", SOON, || w.starts("tv") == 1);
    let since = Instant::now();
    w.broker.stop();
    let took = since.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
}

/// The first output is the one that plays for a user who has chosen none.
#[test]
fn a_seats_own_outputs_come_first() {
    let Some(w) = World::new("order") else {
        return;
    };
    let _pipewire = w.pipewire();
    w.broker.route("DP-1", Some("tv".into()));
    w.sign_in("tv", &["DP-3", "DP-2"]);
    wait_for("a bridge", SOON, || w.starts("tv") == 1);
    let config = w.read("broker/bridge-tv.conf");
    let after = |key: &str| -> Vec<String> {
        let found = config.split(key).skip(1);
        found
            .map(|rest| rest.split_whitespace().next().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        after("target.object = "),
        ["\"node-DP-3\"", "\"node-DP-2\"", "\"node-DP-1\""]
    );
    assert_eq!(after("priority.session = "), ["900", "899", "898"]);
}
