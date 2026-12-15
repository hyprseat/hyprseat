//! hyprseat-session: runs one program as a user inside a PAM (logind) session. Started by hyprseatd
//! (root) for each seat, so that the session's leader is this process and not the daemon.
//!
//!   hyprseat-session <user> [--service NAME] [--class user|greeter] [--login-fd N]
//!                    [--pam-confdir DIR] -- <program> [args...]
//!
//! `--login-fd`: a SOCK_SEQPACKET socket to the daemon, for a login. The daemon sends the password
//! (one datagram); this process authenticates the user with it and answers `ok` or `refused: why`;
//! after `ok` it opens the session and runs the program only when the daemon sends `go` (the daemon
//! first takes the screen and input away from the login screen). EOF instead of `go` ends it there.
//! Without `--login-fd` nobody is authenticated: the daemon's policy authorized the session.
//!
//! The program gets this process's environment plus what the PAM modules set up
//! (`XDG_RUNTIME_DIR`, `XDG_SESSION_ID`...), the user's uid and gid and no supplementary groups.
//! Inherited descriptors stay inherited; if `AQ_SUPERVISOR_FD` names one, this process closes its
//! own copy once the program runs, so the program's exit is the supervisor's EOF.
//! SIGTERM, SIGINT and SIGHUP are passed on to the program. When it exits, whatever it left running
//! in the session (programs it started, which may have left its process group) is ended too, the
//! session is closed, and this process exits with the program's status.

use hyprseatd::pam;
use hyprseatd::seat::User;
use hyprseatd::secret::Secret;
use hyprseatd::unix;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

const SERVICE: &str = "hyprseat";
const MAX_PASSWORD: usize = 1024;

fn signals() -> Result<OwnedFd, String> {
    // SAFETY: plain signal-set calls in a single-threaded process.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, s);
        }
        if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

fn run() -> Result<ExitCode, String> {
    let mut args = std::env::args().skip(1);
    let user = args
        .next()
        .ok_or("usage: hyprseat-session <user> [--pam-confdir DIR] -- <program>...")?;
    let mut confdir = None;
    let mut service = SERVICE.to_string();
    let mut class = "user".to_string();
    let mut login: Option<OwnedFd> = None;
    loop {
        match args.next().as_deref() {
            Some("--pam-confdir") => {
                confdir = Some(PathBuf::from(
                    args.next().ok_or("--pam-confdir needs a directory")?,
                ))
            }
            Some("--service") => service = args.next().ok_or("--service needs a name")?,
            Some("--class") => {
                class = args.next().ok_or("--class needs a value")?;
                if class != "user" && class != "greeter" {
                    return Err(format!("bad class {class}"));
                }
            }
            Some("--login-fd") => {
                let fd: i32 = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|fd| *fd > 2)
                    .ok_or("--login-fd needs a descriptor")?;
                // SAFETY: inherited from the daemon for us alone; we own it from here on.
                let fd = unsafe { OwnedFd::from_raw_fd(fd) };
                // SAFETY: plain fcntl on our own descriptor: the program must not inherit it.
                unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
                login = Some(fd);
            }
            Some("--") => break,
            _ => return Err("expected -- before the program".into()),
        }
    }
    let program: Vec<String> = args.collect();
    if program.is_empty() {
        return Err("no program".into());
    }
    // SAFETY: plain query.
    if unsafe { libc::geteuid() } != 0 {
        return Err("must run as root".into());
    }
    let u = User::by_name(&user).ok_or(format!("no user {user}"))?;
    if u.uid == 0 {
        return Err("refusing to run a session as root".into());
    }
    // our own process group: the daemon can end everything at once if it must
    // SAFETY: plain call; failing means we already lead a session, which is fine.
    unsafe { libc::setsid() };
    let sig = signals()?;

    let mut pam_env = vec![
        "XDG_SESSION_TYPE=wayland".to_string(),
        format!("XDG_SESSION_CLASS={class}"),
        "XDG_SESSION_DESKTOP=Hyprland".to_string(),
    ];
    if let Ok(seat) = std::env::var("XDG_SEAT") {
        pam_env.push(format!("XDG_SEAT={seat}"));
    }
    let session = match &login {
        None => pam::Session::open(&service, &user, confdir.as_deref(), &pam_env)?,
        Some(sock) => match log_in(sock, &service, &user, confdir.as_deref(), &pam_env)? {
            Some(session) => session,
            None => return Ok(ExitCode::from(1)),
        },
    };
    drop(login);
    let env = session.env();
    if !env.iter().any(|(k, _)| k == "XDG_RUNTIME_DIR") {
        return Err("the PAM session set no XDG_RUNTIME_DIR (is pam_systemd in the stack?)".into());
    }

    let mut cmd = Command::new(&program[0]);
    cmd.args(&program[1..])
        .envs(env)
        .uid(u.uid)
        .gid(u.gid)
        .current_dir("/");
    // the program starts with signals unblocked
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", program[0]))?;
    if let Some(fd) = std::env::var("AQ_SUPERVISOR_FD")
        .ok()
        .and_then(|v| v.parse::<i32>().ok())
    {
        if fd > 2 {
            // SAFETY: our inherited copy, not used by us.
            unsafe { libc::close(fd) };
        }
    }

    // SAFETY: plain syscall on our child's pid.
    let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0) } as i32;
    if pidfd < 0 {
        let _ = child.kill();
    }
    let status = loop {
        let mut fds = [
            libc::pollfd {
                fd: sig.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: pidfd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: a valid array of pollfds.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if fds[0].revents != 0 {
            let mut info = [0u8; 128]; // struct signalfd_siginfo
                                       // SAFETY: reading one siginfo into a buffer of its size.
            if unsafe { libc::read(sig.as_raw_fd(), info.as_mut_ptr().cast(), info.len()) } == 128 {
                let signo = i32::from_ne_bytes(info[0..4].try_into().unwrap());
                // SAFETY: signalling our own child, not yet reaped.
                unsafe { libc::kill(child.id() as libc::pid_t, signo) };
            }
        }
        if let Ok(Some(status)) = child.try_wait() {
            break status;
        }
    };
    end_session_processes();
    drop(session); // closes the logind session
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    Ok(ExitCode::from(code.clamp(0, 255) as u8))
}

/// Ends every other process of our logind session (its scope's cgroup): SIGTERM, then SIGKILL after
/// a second (the daemon gives us five in all). Only if our cgroup is a session scope of a user slice: anywhere else (no
/// pam_systemd) the cgroup is not the session's, and nothing is touched.
fn end_session_processes() {
    let Ok(cg) = std::fs::read_to_string("/proc/self/cgroup") else {
        return;
    };
    let Some(path) = cg.lines().find_map(|l| l.strip_prefix("0::")) else {
        return;
    };
    let leaf = path.rsplit('/').next().unwrap_or("");
    let in_user_slice = path
        .split('/')
        .any(|c| c.starts_with("user-") && c.ends_with(".slice"));
    if !in_user_slice
        || !leaf.starts_with("session-")
        || !leaf.ends_with(".scope")
        || path.contains("..")
    {
        return;
    }
    let procs = PathBuf::from("/sys/fs/cgroup")
        .join(path.trim_start_matches('/'))
        .join("cgroup.procs");
    // SAFETY: plain query.
    let me = unsafe { libc::getpid() };
    let start = std::time::Instant::now();
    loop {
        let others: Vec<i32> = std::fs::read_to_string(&procs)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .filter(|&p| p != me)
            .collect();
        if others.is_empty() || start.elapsed() > std::time::Duration::from_secs(2) {
            return;
        }
        let sig = if start.elapsed() < std::time::Duration::from_secs(1) {
            libc::SIGTERM
        } else {
            libc::SIGKILL
        };
        for p in others {
            // SAFETY: signalling a process of our own session, which we are ending.
            unsafe { libc::kill(p, sig) };
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// The daemon's side of a login: the password in, the verdict out, then `go`. None: refused, or the
/// daemon changed its mind.
fn log_in(
    sock: &OwnedFd,
    service: &str,
    user: &str,
    confdir: Option<&std::path::Path>,
    env: &[String],
) -> Result<Option<pam::Session>, String> {
    let d = unix::recv(sock, MAX_PASSWORD, None).map_err(|e| e.to_string())?;
    if d.hangup() || d.truncated {
        return Err("no password from the daemon".into());
    }
    let password = Secret::new(d.data);
    let verdict =
        pam::Session::begin(service, user, confdir, env, Some(password)).and_then(|mut s| {
            s.authenticate()?;
            s.account()?;
            Ok(s)
        });
    let session = match verdict {
        Ok(s) => s,
        Err(why) => {
            let _ = unix::send(sock, format!("refused: {why}").as_bytes(), &[]);
            return Ok(None);
        }
    };
    unix::send(sock, b"ok", &[]).map_err(|e| e.to_string())?;
    let d = unix::recv(sock, 16, None).map_err(|e| e.to_string())?;
    if d.data != b"go" {
        return Ok(None); // EOF: the session is never opened
    }
    let mut session = session;
    session.open_session()?;
    Ok(Some(session))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("hyprseat-session: {e}");
            ExitCode::FAILURE
        }
    }
}
