//! Showing a seat's name on its screens: `hyprseat-overlay` in the seat's own session, as the
//! user its compositor runs as, on the compositor's Wayland socket.

use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The Wayland session of a seat's compositor.
#[derive(Debug, PartialEq, Eq)]
pub struct Session {
    pub uid: u32,
    pub gid: u32,
    pub runtime: PathBuf,
    pub display: String,
    /// The compositor's instance (`HYPRLAND_INSTANCE_SIGNATURE`): its directory in `runtime/hypr`.
    pub instance: String,
}

/// The parent of `pid`, from `/proc/<pid>/stat` (after the command name, which may hold anything).
fn parent_in(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

fn parent(proc_: &Path, pid: u32) -> Option<u32> {
    parent_in(&fs::read_to_string(proc_.join(pid.to_string()).join("stat")).ok()?)
}

fn descends(proc_: &Path, mut pid: u32, ancestor: u32) -> bool {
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
    let (uid, gid) = fs::read_dir(proc_)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&p| parent(proc_, p) == Some(helper))
        .find_map(|p| ids(proc_, p).filter(|(u, _)| *u != 0))?;
    let runtime = user_runtime.join(uid.to_string());
    let (instance, display) = fs::read_dir(runtime.join("hypr"))
        .ok()?
        .flatten()
        .filter_map(|e| {
            let t = read_theirs(&e.path().join("hyprland.lock"), uid)?;
            let (pid, display) = parse_lock(&t)?;
            Some((e.file_name().to_str()?.to_string(), pid, display))
        })
        .find(|(_, pid, _)| descends(proc_, *pid, helper))
        .map(|(i, _, d)| (i, d))?;
    Some(Session {
        uid,
        gid,
        runtime,
        display,
        instance,
    })
}

/// Runs `overlay` in `s` showing `title` on `outputs` for `seconds`, and reaps it (killed if it
/// outlives them by much).
/// Starts the seat panel (`app --panel --background`) in the session `s`, detached: it ends with
/// the session's compositor. Next to `app` come the tools it runs (hyprctl).
pub fn start_panel(app: &Path, s: &Session) -> io::Result<()> {
    let name = crate::seat::User::name_of(s.uid).unwrap_or_default();
    let home = crate::seat::User::by_name(&name)
        .map(|u| u.home)
        .unwrap_or_else(|| PathBuf::from("/"));
    let dir = app.parent().unwrap_or(Path::new("/"));
    let mut c = Command::new(app);
    c.args(["--panel", "--background"])
        .env_clear()
        .env("PATH", format!("{}:/usr/bin", dir.display()))
        .env("HOME", &home)
        .env("USER", &name)
        .env("XDG_RUNTIME_DIR", &s.runtime)
        .env("WAYLAND_DISPLAY", &s.display)
        .env("HYPRLAND_INSTANCE_SIGNATURE", &s.instance)
        .env("XDG_SESSION_TYPE", "wayland")
        .uid(s.uid)
        .gid(s.gid)
        .current_dir(&home)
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
    // SAFETY: setsid is async-signal-safe; a session of its own, away from the daemon's signals.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = c.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub fn spawn(
    overlay: &Path,
    s: &Session,
    title: &str,
    outputs: &[String],
    seconds: u32,
) -> io::Result<()> {
    let mut c = Command::new(overlay);
    c.arg("--title")
        .arg(title)
        .arg("--seconds")
        .arg(seconds.to_string());
    for o in outputs {
        c.arg("--output").arg(o);
    }
    c.env_clear()
        .env("PATH", "/usr/bin")
        .env("XDG_RUNTIME_DIR", &s.runtime)
        .env("WAYLAND_DISPLAY", &s.display)
        .uid(s.uid)
        .gid(s.gid)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = c.spawn()?;
    let limit = Duration::from_secs(seconds as u64 + 10);
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(st)) if !st.success() => {
                    let mut e = String::new();
                    if let Some(mut err) = child.stderr.take() {
                        let _ = err.read_to_string(&mut e);
                    }
                    eprintln!("hyprseatd: overlay: {st}: {}", e.trim());
                    return;
                }
                Ok(Some(_)) | Err(_) => return,
                Ok(None) if start.elapsed() > limit => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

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
}
