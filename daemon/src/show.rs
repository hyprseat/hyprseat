//! A seat's screens show it: `hyprseat-overlay` (its card on `show`, its splash while a compositor
//! of it starts and ends) in the seat's own session, as the
//! user its compositor runs as, on the compositor's Wayland socket.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::channels::{Agent, AgentEvent};
use crate::unix;

/// The Wayland session of a seat's compositor.
#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    pub uid: u32,
    pub gid: u32,
    pub runtime: PathBuf,
    pub display: String,
    /// The compositor's instance (`HYPRLAND_INSTANCE_SIGNATURE`): its directory in `runtime/hypr`.
    pub instance: String,
    /// The compositor's process.
    pub pid: u32,
}

/// The parent of `pid`, from `/proc/<pid>/stat` (after the command name, which may hold anything).
fn parent_in(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

pub(crate) fn parent(proc_: &Path, pid: u32) -> Option<u32> {
    parent_in(&fs::read_to_string(proc_.join(pid.to_string()).join("stat")).ok()?)
}

/// The processes whose parent is `pid`.
pub(crate) fn children(proc_: &Path, pid: u32) -> Vec<u32> {
    let all = fs::read_dir(proc_).into_iter().flatten().flatten();
    all.filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&p| parent(proc_, p) == Some(pid))
        .collect()
}

pub(crate) fn descends(proc_: &Path, mut pid: u32, ancestor: u32) -> bool {
    for _ in 0..16 {
        if pid == ancestor {
            return true;
        }
        match parent(proc_, pid) {
            Some(p) if p > 1 => pid = p,
            _ => return false,
        }
    }
    false
}

/// The real uid and gid of `pid` (its `Uid:` and `Gid:` lines).
fn ids(proc_: &Path, pid: u32) -> Option<(u32, u32)> {
    let s = fs::read_to_string(proc_.join(pid.to_string()).join("status")).ok()?;
    let field = |k: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix(k))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    Some((field("Uid:")?, field("Gid:")?))
}

/// A `hyprland.lock`: the compositor's pid, then its Wayland socket's name.
fn parse_lock(text: &str) -> Option<(u32, String)> {
    let mut lines = text.lines();
    let pid = lines.next()?.trim().parse().ok()?;
    let display = lines.next()?.trim().to_string();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    (!display.is_empty() && display.len() <= 64 && display.chars().all(plain))
        .then_some((pid, display))
}

/// A file of the user's, read as root: only a regular file that is theirs, not through a link.
fn read_theirs(path: &Path, uid: u32) -> Option<String> {
    let mut f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let m = f.metadata().ok()?;
    if !m.file_type().is_file() || m.uid() != uid || m.len() > 4096 {
        return None;
    }
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

/// The session of the compositor that `helper` (a seat's session helper) runs.
pub fn session_of(proc_: &Path, user_runtime: &Path, helper: u32) -> Option<Session> {
    if helper == 0 {
        return None;
    }
    // the helper's child runs as the session's user (the helper itself is root's)
    let (uid, gid) = children(proc_, helper)
        .into_iter()
        .find_map(|p| ids(proc_, p).filter(|(u, _)| *u != 0))?;
    let runtime = user_runtime.join(uid.to_string());
    let (instance, pid, display) = fs::read_dir(runtime.join("hypr"))
        .ok()?
        .flatten()
        .filter_map(|e| {
            let t = read_theirs(&e.path().join("hyprland.lock"), uid)?;
            let (pid, display) = parse_lock(&t)?;
            Some((e.file_name().to_str()?.to_string(), pid, display))
        })
        .find(|(_, pid, _)| descends(proc_, *pid, helper))?;
    Some(Session {
        uid,
        gid,
        runtime,
        display,
        instance,
        pid,
    })
}

/// What the compositor of `s` started with: the session's environment, with the language and what the
/// user's shell sets at login (hyprseat-session). Theirs to change, like all of that process.
fn environment(s: &Session) -> Vec<(OsString, OsString)> {
    let all = read_in_time(format!("/proc/{}/environ", s.pid).into(), s.uid);
    let part = |b: &[u8]| OsString::from_vec(b.to_vec());
    all.split(|b| *b == 0)
        .filter_map(|kv| {
            let eq = kv.iter().position(|b| *b == b'=').filter(|n| *n > 0)?;
            Some((part(&kv[..eq]), part(&kv[eq + 1..])))
        })
        // a descriptor of the compositor's alone
        .filter(|(k, _)| k != "AQ_SUPERVISOR_FD")
        .collect()
}

/// What is in a file that is memory of a process of `uid`'s. They may hold it up for as long as they
/// like: it is waited for a second at most, by whoever asks, and by a few threads at a time for each.
fn read_in_time(path: PathBuf, uid: u32) -> Vec<u8> {
    static WAITING: Mutex<BTreeMap<u32, u32>> = Mutex::new(BTreeMap::new());
    let mut waiting = WAITING.lock().unwrap();
    let theirs = waiting.entry(uid).or_default();
    if *theirs == 4 {
        return Vec::new();
    }
    *theirs += 1;
    drop(waiting);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = Vec::new();
        if let Ok(f) = fs::File::open(path) {
            let _ = f.take(1 << 20).read_to_end(&mut all);
        }
        if let Some(theirs) = WAITING.lock().unwrap().get_mut(&uid) {
            *theirs -= 1;
        }
        let _ = tx.send(all);
    });
    rx.recv_timeout(Duration::from_secs(1)).unwrap_or_default()
}

/// Starts the seat panel (`app --panel --background`) in the session `s` at `seat` (its logind
/// seat, `seat-hyprseat-…`: the interface knows by it which seat it is at), detached: it ends
/// with the session's compositor. Next to `app` come the tools it runs (hyprctl). It goes to its
/// user's home by itself: whoever waited for it to start would wait for the home too, and that may be
/// a filesystem of theirs that never answers.
pub fn start_panel(app: &Path, s: &Session, seat: &str) -> io::Result<()> {
    let name = crate::seat::User::name_of(s.uid).unwrap_or_default();
    let home = crate::seat::User::by_name(&name)
        .map(|u| u.home)
        .unwrap_or_else(|| PathBuf::from("/"));
    let dir = app.parent().unwrap_or(Path::new("/"));
    let env = environment(s);
    let theirs = env.iter().find(|(k, _)| k == "PATH");
    let mut path = dir.as_os_str().to_owned();
    path.push(":");
    path.push(theirs.map_or(OsStr::new("/usr/bin"), |(_, v)| v));
    let mut c = Command::new(app);
    c.args(["--panel", "--background"])
        .env_clear()
        .envs(env)
        .env("PATH", path)
        .env("HOME", &home)
        .env("USER", &name)
        .env("XDG_RUNTIME_DIR", &s.runtime)
        .env("WAYLAND_DISPLAY", &s.display)
        .env("HYPRLAND_INSTANCE_SIGNATURE", &s.instance)
        .env("XDG_SESSION_TYPE", "wayland")
        .env("XDG_SEAT", seat)
        .uid(s.uid)
        .gid(s.gid)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let bus = s.runtime.join("bus");
    if bus.exists() {
        c.env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", bus.display()),
        );
    }
    // (what the user opens from the panel starts as the panel does)
    unix::hears_signals(&mut c);
    // SAFETY: async-signal-safe calls. A session of its own, away from the daemon's signals; and what
    // is opened from the panel may open the files it can anywhere else, not the daemon's many.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            crate::unix::limit_files(1024)
        });
    }
    let mut child = c.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// What a seat's screens show of it: its number and colour, and the name of its screen; None
/// with the transition setting off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splash {
    pub number: u32,
    /// "#rrggbb"
    pub colour: String,
    pub footer: String,
}

/// The seat's card (`show`): its name, number and colour on `outputs` for `seconds`.
pub fn card(
    overlay: &Path,
    s: &Session,
    seat: &str,
    look: Option<&Splash>,
    outputs: &[String],
    seconds: u32,
) -> io::Result<()> {
    let mut args = vec!["--title".to_string(), seat.to_string()];
    if let Some(l) = look {
        args.extend([
            "--number".into(),
            l.number.to_string(),
            "--colour".into(),
            l.colour.clone(),
        ]);
        if let Some(o) = outputs.first() {
            let detail = if l.footer.is_empty() || l.footer == *o {
                o.clone()
            } else {
                format!("{} • {o}", l.footer)
            };
            args.extend(["--detail".into(), detail]);
        }
    }
    args.extend(["--seconds".into(), seconds.to_string()]);
    spawn(overlay, s, &args, outputs, seconds, true)
}

/// A free screen to show: its output, its maker and model (may be empty), for how long.
pub struct Free {
    pub output: String,
    pub model: String,
    pub seconds: u32,
}

/// A free screen's card (`show` of a screen nobody drives): `agent` leases it, `hyprseat-overlay
/// --drm-fd` draws on it as `user` for `seconds` (or until `stop`), then the lease is given back.
/// `started` learns whether the lease came and the overlay runs.
pub fn free_card(
    overlay: &Path,
    agent: &Agent,
    user: &crate::seat::User,
    screen: &Free,
    stop: &AtomicBool,
    started: impl FnOnce(Result<(), String>),
) -> Result<(), String> {
    let Free {
        output,
        model,
        seconds,
    } = screen;
    let (output, model, seconds) = (output.as_str(), model.as_str(), *seconds);
    let mut started = Some(started);
    let mut tell = |r: Result<(), String>| {
        if let Some(s) = started.take() {
            s(r)
        }
    };
    if let Err(e) = agent.request() {
        let e = format!("the display provider: {e}");
        tell(Err(e.clone()));
        return Err(e);
    }
    let lease = loop {
        match agent.next(Some(Duration::from_secs(8))) {
            Ok(Some(AgentEvent::Granted(_, fd))) => break fd,
            Ok(Some(AgentEvent::Finished(_))) => continue,
            Ok(Some(AgentEvent::Denied(_))) => {
                let e = format!("the desktop refused to lend {output}");
                tell(Err(e.clone()));
                return Err(e);
            }
            Ok(None) => {
                let e = format!("no lease of {output} within 8 s");
                tell(Err(e.clone()));
                return Err(e);
            }
            Err(e) => {
                let e = format!("the display provider: {e}");
                tell(Err(e.clone()));
                return Err(e);
            }
        }
    };
    let raw = lease.as_raw_fd();
    let mut c = Command::new(overlay);
    c.args(["--drm-fd", "3", "--seconds", &seconds.to_string()]);
    if model.is_empty() {
        c.args(["--title", output]);
    } else {
        c.args(["--title", model, "--detail", output]);
    }
    c.env_clear()
        .env("PATH", "/usr/bin")
        .uid(user.uid)
        .gid(user.gid)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    unix::hears_signals(&mut c);
    // SAFETY: only dup2 between fork and exec.
    unsafe {
        c.pre_exec(move || {
            // dup2 onto itself would keep close-on-exec
            let r = if raw == 3 {
                libc::fcntl(3, libc::F_SETFD, 0)
            } else {
                libc::dup2(raw, 3)
            };
            if r < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let r = match c.spawn() {
        Ok(mut child) => {
            drop(lease);
            tell(Ok(()));
            let limit = Instant::now() + Duration::from_secs(seconds as u64 + 10);
            loop {
                match child.try_wait() {
                    Ok(Some(st)) if !st.success() => {
                        break Err(format!("{st}: {}", last_words(&mut child)));
                    }
                    Ok(Some(_)) => break Ok(()),
                    Err(e) => break Err(e.to_string()),
                    Ok(None) if stop.load(Ordering::SeqCst) || Instant::now() > limit => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Ok(());
                    }
                    Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        }
        Err(e) => {
            let e = format!("{}: {e}", overlay.display());
            tell(Err(e.clone()));
            Err(e)
        }
    };
    // given back: the screen off and free, as it was
    let _ = agent.release();
    let until = Instant::now() + Duration::from_secs(5);
    while let Ok(Some(ev)) = agent.next(Some(until.saturating_duration_since(Instant::now()))) {
        if matches!(ev, AgentEvent::Finished(_)) {
            break;
        }
    }
    r
}

/// The seat's screen while its compositor comes and goes (`phase`: start, login or stop), for
/// `user` if anyone; it ends by itself (see `hyprseat-overlay`).
pub fn splash(
    overlay: &Path,
    s: &Session,
    phase: &str,
    seat: &str,
    user: Option<&str>,
    look: &Splash,
    outputs: &[String],
) -> io::Result<()> {
    let mut args: Vec<String> = ["--splash", phase, "--title", seat, "--number"]
        .iter()
        .map(|a| a.to_string())
        .collect();
    args.extend([
        look.number.to_string(),
        "--colour".into(),
        look.colour.clone(),
    ]);
    if let Some(u) = user {
        args.extend(["--user".into(), u.to_string()]);
    }
    if !look.footer.is_empty() {
        args.extend(["--footer".into(), look.footer.clone()]);
    }
    args.extend(["--seconds".into(), "20".into()]);
    spawn(overlay, s, &args, outputs, 20, false)
}

/// The cards on show, by screen: one that comes takes the place of the one there (Show pressed
/// again starts its five seconds over, not a second card over the first).
static CARDS: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);

/// Runs `overlay` in `s` with `args` on `outputs`, in its person's language, and reaps it (killed if it
/// outlives `seconds` by much).
fn spawn(
    overlay: &Path,
    s: &Session,
    args: &[String],
    outputs: &[String],
    seconds: u32,
    card: bool,
) -> io::Result<()> {
    let gone = Arc::new(AtomicBool::new(false));
    if card {
        let mut cards = CARDS.lock().unwrap();
        let cards = cards.get_or_insert_with(HashMap::new);
        for o in outputs {
            if let Some(old) = cards.insert(o.clone(), gone.clone()) {
                old.store(true, Ordering::SeqCst);
            }
        }
    }
    let mut c = Command::new(overlay);
    c.args(args);
    for o in outputs {
        c.arg("--output").arg(o);
    }
    // the one they chose in Hyprseat, which is in their home, else their session's
    let language = environment(s)
        .into_iter()
        .filter(|(k, _)| crate::seat::is_language(k) || k == "HOME" || k == "XDG_CONFIG_HOME");
    c.env_clear()
        .envs(language)
        .env("PATH", "/usr/bin")
        .env("XDG_RUNTIME_DIR", &s.runtime)
        .env("WAYLAND_DISPLAY", &s.display)
        .env("HYPRLAND_INSTANCE_SIGNATURE", &s.instance)
        .uid(s.uid)
        .gid(s.gid)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    unix::hears_signals(&mut c);
    let mut child = c.spawn()?;
    let limit = Duration::from_secs(seconds as u64 + 10);
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(st)) if !st.success() => {
                    eprintln!("hyprseatd: overlay: {st}: {}", last_words(&mut child));
                    return;
                }
                Ok(Some(_)) | Err(_) => return,
                Ok(None) if start.elapsed() > limit || gone.load(Ordering::SeqCst) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            }
        }
    });
    Ok(())
}

/// What a program that ended had said of why (its stderr, a pipe), on one line. Not more than is
/// there now, and not much of it: it ran as a seat's user, whose other programs may hold the pipe
/// open and write to it for ever.
fn last_words(child: &mut Child) -> String {
    let Some(mut err) = child.stderr.take() else {
        return String::new();
    };
    // SAFETY: a flag of our own end of the pipe.
    unsafe { libc::fcntl(err.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
    let mut buf = [0u8; 512];
    let n = err.read(&mut buf).unwrap_or(0);
    crate::one_line(&String::from_utf8_lossy(&buf[..n]), buf.len())
}

/// The compositor of `s` answers on its IPC socket within two seconds (Hyprland's `version`).
pub fn answers(s: &Session) -> bool {
    use std::io::Write;
    let sock = s
        .runtime
        .join("hypr")
        .join(&s.instance)
        .join(".socket.sock");
    let Ok(mut c) = crate::unix::connect_within(&sock, Duration::from_secs(2)) else {
        return false;
    };
    if c.write_all(b"j/version").is_err() {
        return false;
    }
    let mut out = [0u8; 64];
    matches!(crate::unix::Answers::of(c).read(&mut out), Ok(n) if n > 0)
}

/// The hue (OKLCh, degrees) of Hyprseat's own primary: the seats' colours turn from it when no
/// admin's desktop has said which palette it shows.
pub const DEFAULT_HUE: f64 = 242.08;

/// Seat colour `colour` (1..=16) of the palette turned from `hue`, as the interface draws it on a
/// dark background ("#rrggbb"): the same lightness and chroma for all, the hue turned by the
/// golden angle.
pub fn seat_colour(hue: f64, colour: u32) -> String {
    let h = (hue + (colour.clamp(1, 16) - 1) as f64 * 137.508).rem_euclid(360.0);
    let (l, c) = (0.82f64, 0.1f64);
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let l_ = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m_ = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s_ = (l - 0.0894841775 * a - 1.291485548 * b).powi(3);
    let rgb = [
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_,
    ];
    let gam = |x: f64| {
        let x = x.clamp(0.0, 1.0);
        let v = if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    format!("#{:02x}{:02x}{:02x}", gam(rgb[0]), gam(rgb[1]), gam(rgb[2]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_program_left_behind_does_not_keep_the_service_listening() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "sleep 5 & printf 'no\\ndisplay\\n' >&2; exit 3"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.wait().unwrap();
        let since = Instant::now();
        assert_eq!(last_words(&mut child), "no display");
        assert!(since.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_file_that_does_not_answer_is_not_waited_for() {
        let t = std::env::temp_dir().join(format!("hyprseat-environ-{}", std::process::id()));
        let path = std::ffi::CString::new(t.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid path; the result is checked.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let whose = 4242;
        let since = Instant::now();
        let waits: Vec<_> = (0..4)
            .map(|_| {
                let t = t.clone();
                std::thread::spawn(move || read_in_time(t, whose))
            })
            .collect();
        for w in waits {
            assert!(w.join().unwrap().is_empty());
        }
        assert!(since.elapsed() < Duration::from_secs(5));
        // no more of theirs, even what would answer; another's does
        let plain = PathBuf::from("/proc/self/environ");
        assert!(read_in_time(plain.clone(), whose).is_empty());
        assert!(!read_in_time(plain.clone(), whose + 1).is_empty());
        // it ends: they may be asked again
        drop(fs::OpenOptions::new().write(true).open(&t).unwrap());
        while read_in_time(plain.clone(), whose).is_empty() {
            assert!(since.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        fs::remove_file(&t).unwrap();
    }

    /// Asked every few seconds, of every seat, by one thread.
    #[test]
    fn a_compositor_that_accepts_nobody_does_not_answer() {
        let t = std::env::temp_dir().join(format!("hyprseat-deaf-{}", std::process::id()));
        fs::create_dir_all(t.join("hypr/b")).unwrap();
        let _full = crate::unix::listens_to_nobody(&t.join("hypr/b/.socket.sock"));
        let s = Session {
            uid: 0,
            gid: 0,
            runtime: t.clone(),
            display: "wayland-7".into(),
            instance: "b".into(),
            pid: 0,
        };
        let (told, end) = std::sync::mpsc::channel();
        std::thread::spawn(move || told.send(answers(&s)));
        assert_eq!(end.recv_timeout(Duration::from_secs(8)), Ok(false));
        fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_card_is_in_the_language_of_who_reads_it() {
        let t = std::env::temp_dir().join(format!("hyprseat-card-{}", std::process::id()));
        fs::create_dir_all(&t).unwrap();
        let mut desktop = Command::new("/usr/bin/sleep")
            .arg("60")
            .env_clear()
            .envs([
                ("LANG", "it_IT.UTF-8"),
                ("LANGUAGE", "it"),
                ("LC_TIME", "C"),
            ])
            .envs([
                ("HOME", "/home/anna"),
                ("XDG_CONFIG_HOME", "/home/anna/etc"),
            ])
            .envs([("AQ_SUPERVISOR_FD", "7"), ("LD_PRELOAD", "/nowhere.so")])
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // (until it is that program its environment is this one's, or empty)
        let since = Instant::now();
        let its = format!("/proc/{}/environ", desktop.id());
        while !fs::read_to_string(&its).is_ok_and(|e| e.contains("nowhere.so")) {
            assert!(since.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        // SAFETY: plain queries.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let s = Session {
            uid,
            gid,
            runtime: t.clone(),
            display: "wayland-7".into(),
            instance: "b".into(),
            pid: desktop.id(),
        };
        // the card is a shell, and its arguments what it runs
        let does =
            "env > \"$XDG_RUNTIME_DIR/now\"; mv \"$XDG_RUNTIME_DIR/now\" \"$XDG_RUNTIME_DIR/env\"";
        spawn(
            Path::new("/bin/sh"),
            &s,
            &["-c".into(), does.into()],
            &[],
            1,
            false,
        )
        .unwrap();
        let env = loop {
            if let Ok(env) = fs::read_to_string(t.join("env")) {
                break env;
            }
            assert!(since.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        };
        desktop.kill().unwrap();
        desktop.wait().unwrap();
        fs::remove_dir_all(&t).unwrap();
        for has in [
            "LANG=it_IT.UTF-8",
            "LANGUAGE=it",
            "LC_TIME=C",
            "HOME=/home/anna",
            "XDG_CONFIG_HOME=/home/anna/etc",
            "WAYLAND_DISPLAY=wayland-7",
        ] {
            assert!(env.lines().any(|l| l == has), "no {has} in {env}");
        }
        assert!(
            !env.contains("AQ_SUPERVISOR_FD") && !env.contains("LD_PRELOAD"),
            "{env}"
        );
    }

    #[test]
    fn seat_colours_as_the_interface() {
        // colour.js seats("#86cbff", true), Hyprseat's own palette
        let js = ["#88ccff", "#feaaaa", "#8cd8aa", "#c8b8ff"];
        for (i, c) in js.iter().enumerate() {
            let ours = seat_colour(DEFAULT_HUE, i as u32 + 1);
            let near = (1..7).step_by(2).all(|k| {
                let a = u8::from_str_radix(&ours[k..k + 2], 16).unwrap() as i32;
                let b = u8::from_str_radix(&c[k..k + 2], 16).unwrap() as i32;
                (a - b).abs() <= 1
            });
            assert!(near, "seat {}: {ours} and {c}", i + 1);
        }
        assert_eq!(seat_colour(0.0, 17), seat_colour(0.0, 16));
    }

    #[test]
    fn stat_and_lock() {
        assert_eq!(parent_in("42 (Hyprland) S 41 42 42 0"), Some(41));
        assert_eq!(parent_in("42 (a) b) (c) S 7 42"), Some(7));
        assert_eq!(parent_in("garbage"), None);
        assert_eq!(
            parse_lock("1234\nwayland-1\n"),
            Some((1234, "wayland-1".into()))
        );
        assert_eq!(parse_lock("1234\n../../x\n"), None);
        assert_eq!(parse_lock("root:x:0:0\nbin:x\n"), None);
        assert_eq!(parse_lock("1234\n"), None);
    }

    fn proc_entry(root: &Path, pid: u32, ppid: u32, uid: u32) {
        let d = root.join(pid.to_string());
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("stat"), format!("{pid} (x) S {ppid} 0 0")).unwrap();
        fs::write(
            d.join("status"),
            format!(
                "Name:\tx\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{}\t0\t0\t0\n",
                uid + 1
            ),
        )
        .unwrap();
    }

    #[test]
    fn finds_the_seats_compositor() {
        // the seat's user is never root: as root (CI), another uid, its files given to it
        let root = unsafe { libc::getuid() } == 0;
        let me = if root {
            4242
        } else {
            unsafe { libc::getuid() }
        };
        let t = std::env::temp_dir().join(format!("hyprseat-show-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let (p, run) = (t.join("proc"), t.join("run"));
        // helper 100 (root) runs start-hyprland 101 as `me`, which runs Hyprland 102
        proc_entry(&p, 100, 1, 0);
        proc_entry(&p, 101, 100, me);
        proc_entry(&p, 102, 101, me);
        proc_entry(&p, 200, 1, me); // another of the user's compositors
        let hypr = run.join(me.to_string()).join("hypr");
        for (sig, pid, d) in [("a", 200, "wayland-1"), ("b", 102, "wayland-2")] {
            fs::create_dir_all(hypr.join(sig)).unwrap();
            let lock = hypr.join(sig).join("hyprland.lock");
            fs::write(&lock, format!("{pid}\n{d}\n")).unwrap();
            if root {
                std::os::unix::fs::chown(&lock, Some(me), Some(me)).unwrap();
            }
        }
        let s = session_of(&p, &run, 100).unwrap();
        assert_eq!(
            (s.uid, s.gid, s.display.as_str()),
            (me, me + 1, "wayland-2")
        );
        assert_eq!(s.runtime, run.join(me.to_string()));
        assert_eq!(session_of(&p, &run, 0), None);
        assert_eq!(session_of(&p, &run, 999), None);

        // a link in place of the lock is not followed
        fs::remove_file(hypr.join("b").join("hyprland.lock")).unwrap();
        fs::write(t.join("elsewhere"), "102\nwayland-2\n").unwrap();
        symlink(t.join("elsewhere"), hypr.join("b").join("hyprland.lock")).unwrap();
        assert_eq!(session_of(&p, &run, 100), None);
        fs::remove_dir_all(&t).unwrap();
    }

    /// What the daemon starts at a seat, from a thread that hears no signals, as all of its are: one
    /// that would not end when asked would hold up the end of the service, and the next one's start.
    #[test]
    fn all_that_runs_at_a_seat_can_be_asked_to_end() {
        let t = std::env::temp_dir().join(format!("hyprseat-asked-{}", std::process::id()));
        fs::create_dir_all(&t).unwrap();
        // it says what it does not hear, under its first argument. Another program writes it: open
        // for writing here, it could not start while some other test starts something
        let program = t.join("program");
        let what = format!(
            "#!/bin/sh\ngrep SigBlk /proc/self/status >'{0}/now'$1 && mv '{0}/now'$1 '{0}/said'$1\n",
            t.display()
        );
        let written = Command::new("/bin/sh")
            .args(["-c", "printf %s \"$1\" >\"$0\" && chmod +x \"$0\""])
            .args([program.as_os_str(), OsStr::new(&what)])
            .status();
        assert!(written.unwrap().success());

        // the desktop lends a screen at once, and has it back
        let (ours, theirs) = unix::seqpacket_pair().unwrap();
        let lease = fs::File::open("/dev/null").unwrap();
        for (kind, with) in [
            (Agent::GRANTED, &[lease.as_raw_fd()][..]),
            (Agent::FINISHED, &[]),
        ] {
            let mut m = [0u8; 16];
            m[0..4].copy_from_slice(&Agent::MAGIC.to_ne_bytes());
            m[4..8].copy_from_slice(&kind.to_ne_bytes());
            unix::send(&theirs, &m, with).unwrap();
        }
        // SAFETY: plain queries.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let s = Session {
            uid,
            gid,
            runtime: t.clone(),
            display: "wayland-7".into(),
            instance: "b".into(),
            pid: std::process::id(),
        };
        let deaf = std::thread::spawn(move || {
            // SAFETY: this thread's own mask, on a set of its own.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigfillset(&mut set);
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            }
            start_panel(&program, &s, "seat-hyprseat-x").unwrap();
            card(&program, &s, "x", None, &[], 1).unwrap();
            let user = crate::seat::User {
                name: String::new(),
                uid,
                gid,
                home: "/".into(),
                shell: "/bin/sh".into(),
            };
            let screen = Free {
                output: "HDMI-A-1".into(),
                model: String::new(),
                seconds: 1,
            };
            let stop = AtomicBool::new(false);
            free_card(&program, &Agent::new(ours), &user, &screen, &stop, |r| {
                r.unwrap()
            })
        });
        deaf.join().unwrap().unwrap();
        for what in ["--panel", "--title", "--drm-fd"] {
            let since = Instant::now();
            let said = loop {
                match fs::read_to_string(t.join(format!("said{what}"))) {
                    Ok(s) => break s,
                    Err(e) => assert!(since.elapsed() < Duration::from_secs(10), "{what}: {e}"),
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            assert_eq!(said, "SigBlk:\t0000000000000000\n", "{what}");
        }
        fs::remove_dir_all(&t).unwrap();
    }
}
