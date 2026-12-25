//! hyprseat-session: runs one program as a user inside a PAM (logind) session. Started by hyprseatd
//! (root) for each seat, so that the session's leader is this process and not the daemon.
//!
//!   hyprseat-session <user> [--service NAME] [--class user|greeter] [--login-fd N] [--tell]
//!                    [--default-config FILE] [--journal NAME] [--pam-confdir DIR]
//!                    -- <program> [args...]
//!
//! `--login-fd`: a SOCK_SEQPACKET socket to the daemon, for a login. The daemon sends the password
//! (one datagram, with a NUL at its end: an empty one is not the daemon gone); this process
//! authenticates the user with it and answers `ok`, or `refused: why`; after `ok` it opens the session
//! and runs the program only when the daemon sends `go` (the daemon first takes the screen and input
//! away from the login screen). EOF instead of `go` ends it there. With `--tell`, what PAM tells the
//! person meanwhile comes before the answer, as PAM says it: `told: <line>` (a daemon an upgrade has
//! not restarted yet does not know of it).
//! Without `--login-fd` nobody is authenticated: the daemon's policy authorized the session.
//!
//! The program gets this process's environment plus what the PAM modules set up
//! (`XDG_RUNTIME_DIR`, `XDG_SESSION_ID`...) and, in a user's session (not a greeter's), what the
//! user's shell sets at login, their language before the computer's, their umask and limits; the
//! user's uid and gid and no supplementary groups; and starts in their home. With `--default-config`
//! it runs with that configuration (`--config FILE`) if they have none of their own for Hyprland; if
//! they have, the file is removed, and so the daemon knows whose configuration runs.
//! With `--journal` what it writes to stdout and stderr goes to the system's journal, under that name
//! and as the user's: the journal limits it, a file of root's would not. Our own are ours alone then:
//! nothing else that runs in the session has them.
//! Inherited descriptors stay inherited; if `AQ_SUPERVISOR_FD` names one, this process closes its
//! own copy once the program runs, so the program's exit is the supervisor's EOF.
//! SIGTERM, SIGINT and SIGHUP are passed on to the program, which is killed if it has not ended a
//! little later. When it exits, whatever it left running in the session (programs it started, which
//! may have left its process group) is ended too, the session is closed, and this process exits with
//! the program's status.

use hyprseatd::pam;
use hyprseatd::seat::{is_language, session_scope, User, PROFILE};
use hyprseatd::secret::{self, Secret};
use hyprseatd::unix;
use std::collections::BTreeMap;
use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const SERVICE: &str = "hyprseat";
const MAX_PASSWORD: usize = 1024;
/// What the shell sets at login may be this much.
const MAX_PROFILE: usize = 1 << 20;
/// A program asked to end that has not is killed after this: the daemon gives us five seconds, and
/// what it left running needs its own.
const ENDS: Duration = Duration::from_millis(2500);

type Environment = BTreeMap<OsString, OsString>;

/// Prints, after a NUL, the umask and the limits the user's shell sets at login, and after another its
/// environment: as SDDM starts a session (its wayland-session script). Its own names are ones no
/// profile has: `env` and `shell` are somebody's.
const READ_PROFILE: &str = r#"
_hyprseat_shell=$SHELL
_hyprseat_print='/usr/bin/printf "\0"; /usr/bin/cat /proc/self/status /proc/self/limits; /usr/bin/printf "\0"; exec /usr/bin/env -0'
case $_hyprseat_shell in
*/bash | */zsh) exec "$_hyprseat_shell" --login -c "$_hyprseat_print" ;;
*/csh | */tcsh)
    exec "$_hyprseat_shell" -c "if (-f /etc/csh.login) source /etc/csh.login; if (-f ~/.login) source ~/.login; $_hyprseat_print"
    ;;
esac
[ -f /etc/profile ] && . /etc/profile
[ -f "$HOME/.profile" ] && . "$HOME/.profile"
case $_hyprseat_shell in
*/fish) exec "$_hyprseat_shell" --login -c "$_hyprseat_print" ;;
esac
eval "$_hyprseat_print"
"#;

/// Prints something if there is a Hyprland configuration where Hyprland looks for its user's (a link
/// that leads nowhere is theirs too), or they say where it is.
const OWN_CONFIG: &str = r#"
[ -z "$HYPRLAND_CONFIG" ] || echo theirs
for d in "${XDG_CONFIG_HOME:-$HOME/.config}" "$HOME/.config"; do
    f=$d/hypr/hyprland.lua
    if [ -e "$f" ] || [ -L "$f" ]; then echo theirs; fi
done
"#;

/// What asks us to end.
const ENDING: [libc::c_int; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];

/// One of them came while PAM opened the session.
static ASKED_TO_END: AtomicBool = AtomicBool::new(false);

extern "C" fn asked_to_end(_: libc::c_int) {
    ASKED_TO_END.store(true, Ordering::SeqCst);
}

/// They come to us (`SIG_UNBLOCK`) or wait to be read (`SIG_BLOCK`).
fn mask(how: libc::c_int) -> Result<libc::sigset_t, String> {
    // SAFETY: plain signal-set calls in a single-threaded process.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in ENDING {
            libc::sigaddset(&mut set, s);
        }
        if libc::sigprocmask(how, &set, std::ptr::null_mut()) != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(set)
    }
}

/// From here on what asks us to end is read from the descriptor.
fn signals() -> Result<OwnedFd, String> {
    let set = mask(libc::SIG_BLOCK)?;
    // SAFETY: a valid signal set; the result is checked.
    let fd = unsafe { libc::signalfd(-1, &set, libc::SFD_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    // SAFETY: a new descriptor, ours.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Opens the session, whole whatever comes meanwhile, and returns what `signals` does. Until then a
/// signal that asks us to end does, there is nothing to undo; now it is noted, by a handler. They are
/// not blocked yet: what a module starts (a keyring's daemon) would have them blocked for ever, and
/// could only be killed.
fn open(session: &mut pam::Session) -> Result<OwnedFd, String> {
    let on = |handler: libc::sighandler_t| {
        for s in ENDING {
            // SAFETY: the default, or a handler that only stores a flag.
            unsafe { libc::signal(s, handler) };
        }
    };
    on(asked_to_end as *const () as libc::sighandler_t);
    session.open_session()?;
    let sig = signals()?;
    on(libc::SIG_DFL);
    if ASKED_TO_END.load(Ordering::SeqCst) {
        return Err("asked to end while the session opened".into());
    }
    Ok(sig)
}

/// Nothing of this process in a core dump: the password a login screen sends, and what PAM's modules
/// keep of it. Again after each of PAM's steps: a module that becomes the user for a moment
/// (pam_mail, say) undoes it, as any change of credentials does.
fn undumpable() -> Result<(), String> {
    secret::undumpable().map_err(|e| format!("PR_SET_DUMPABLE: {e}"))
}

/// What the daemon gave us as stderr, once it is ours alone (`keep_log`).
static LOG: OnceLock<File> = OnceLock::new();

/// Our own words, for the daemon's log of the seat.
fn say(what: &str) {
    let line = format!("hyprseat-session: {what}\n");
    let _ = match LOG.get() {
        Some(mut log) => log.write_all(line.as_bytes()),
        None => io::stderr().write_all(line.as_bytes()),
    };
}

/// Keeps that log, a file of root's on /run, for our words. A program of the user's that had it could
/// fill the memory there with it, and what runs in the session has our stdout and stderr unless it is
/// given others: also what a module of PAM's starts (KDE's wallet). They lead nowhere from here on.
fn keep_log() -> io::Result<()> {
    let ours = io::stderr().as_fd().try_clone_to_owned()?;
    let nowhere = File::options().write(true).open("/dev/null")?;
    for fd in [1, 2] {
        // SAFETY: a plain call on descriptors of our own.
        if unsafe { libc::dup2(nowhere.as_raw_fd(), fd) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let _ = LOG.set(ours.into());
    std::panic::set_hook(Box::new(|why| say(&why.to_string())));
    Ok(())
}

fn run() -> Result<ExitCode, String> {
    undumpable()?;
    // what any session starts from (the service raised its own); PAM may say otherwise
    let _ = hyprseatd::unix::limit_files(1024);
    let mut args = std::env::args().skip(1);
    let user = args
        .next()
        .ok_or("usage: hyprseat-session <user> [--pam-confdir DIR] -- <program>...")?;
    let mut confdir = None;
    let mut service = SERVICE.to_string();
    let mut class = "user".to_string();
    let mut login: Option<OwnedFd> = None;
    let mut tell = false;
    let mut default_config = None;
    let mut journal = None;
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
            Some("--tell") => tell = true,
            Some("--default-config") => {
                default_config = Some(args.next().ok_or("--default-config needs a file")?)
            }
            Some("--journal") => journal = Some(args.next().ok_or("--journal needs a name")?),
            Some("--") => break,
            _ => return Err("expected -- before the program".into()),
        }
    }
    if journal.is_some() {
        keep_log().map_err(|e| format!("its log: {e}"))?;
    }
    let mut program: Vec<String> = args.collect();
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
    // the daemon reads its own signals, and what it starts has them blocked
    mask(libc::SIG_UNBLOCK)?;

    let mut pam_env = vec![
        "XDG_SESSION_TYPE=wayland".to_string(),
        format!("XDG_SESSION_CLASS={class}"),
        "XDG_SESSION_DESKTOP=Hyprland".to_string(),
    ];
    if let Ok(seat) = std::env::var("XDG_SEAT") {
        pam_env.push(format!("XDG_SEAT={seat}"));
    }
    let confdir = confdir.as_deref();
    let session = log_in(login.as_ref(), tell, &service, &user, confdir, &pam_env)?;
    drop(login);
    let Some(mut session) = session else {
        return Ok(ExitCode::from(1));
    };
    let sig = open(&mut session)?;
    undumpable()?;
    let pams = session.env().into_iter();
    let pams: Environment = pams.map(|(k, v)| (k.into(), v.into())).collect();
    if !pams.contains_key(OsStr::new("XDG_RUNTIME_DIR")) {
        return Err("the PAM session set no XDG_RUNTIME_DIR (is pam_systemd in the stack?)".into());
    }
    let ours = std::env::vars_os().collect();
    let shell = (class == "user").then_some(Shell {
        journal: journal.as_deref(),
        signals: &sig,
        within: PROFILE,
    });
    let (env, leaves) = environment(&u, ours, pams, shell);
    if let Some(ours) = default_config {
        if has_own_config(&u, &env, &sig) {
            std::fs::remove_file(&ours).map_err(|e| format!("{ours}: {e}"))?;
        } else {
            program.extend(["--config".into(), ours]);
        }
    }

    let journal = journal.as_deref().map(|name| (name, &[1, 2][..]));
    let mut cmd = as_user(&program[0], &u, &env, journal);
    leaves.to(&mut cmd);
    cmd.args(&program[1..]);
    let mut child = cmd.spawn().map_err(|e| format!("{}: {e}", program[0]))?;
    if let Some(fd) = supervisor(&env) {
        // SAFETY: our inherited copy, not used by us.
        unsafe { libc::close(fd) };
    }

    // SAFETY: plain syscall on our child's pid.
    let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0) } as i32;
    if pidfd < 0 {
        let _ = child.kill();
    }
    let mut kill_at: Option<Instant> = None;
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
        let left =
            kill_at.map(|t| t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1);
        // SAFETY: a valid array of pollfds.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, left.unwrap_or(-1)) };
        if kill_at.is_some_and(|t| Instant::now() >= t) {
            let _ = child.kill(); // hung, or stopped
            kill_at = Some(Instant::now() + Duration::from_millis(100));
        }
        if fds[0].revents != 0 {
            let mut info = [0u8; 128]; // struct signalfd_siginfo
                                       // SAFETY: reading one siginfo into a buffer of its size.
            if unsafe { libc::read(sig.as_raw_fd(), info.as_mut_ptr().cast(), info.len()) } == 128 {
                let signo = i32::from_ne_bytes(info[0..4].try_into().unwrap());
                // SAFETY: signalling our own child, not yet reaped.
                unsafe { libc::kill(child.id() as libc::pid_t, signo) };
                kill_at.get_or_insert_with(|| Instant::now() + ENDS);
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

/// `program` as the user, with `env` and nothing else of ours, in their home. `to_journal`: which of
/// its stdout and stderr go to the journal, under a name.
fn as_user(
    program: &str,
    u: &User,
    env: &Environment,
    to_journal: Option<(&str, &'static [i32])>,
) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear()
        .envs(env)
        .uid(u.uid)
        .gid(u.gid)
        .current_dir("/");
    let home = CString::new(u.home.as_os_str().as_bytes()).unwrap_or_default();
    let journal = to_journal.map(|(name, fds)| (name.to_string(), fds));
    // SAFETY: this process has one thread, so what runs between fork and exec may do what it could.
    unsafe {
        cmd.pre_exec(move || {
            // it starts with signals unblocked
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            // by now as the user: root may not go where they can. In / if there is no home
            libc::chdir(home.as_ptr());
            if let Some((name, fds)) = &journal {
                let to = unix::journal(name, 6).or_else(|_| {
                    File::options()
                        .write(true)
                        .open("/dev/null")
                        .map(OwnedFd::from)
                })?;
                for fd in *fds {
                    if libc::dup2(to.as_raw_fd(), *fd) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            Ok(())
        });
    }
    cmd
}

/// What a shell leaves to what it starts, besides its environment.
#[derive(Clone, Debug, Default, PartialEq)]
struct Leaves {
    umask: Option<libc::mode_t>,
    /// Soft and hard, by resource: each is a `RLIMIT_*`, in their order.
    limits: Vec<(libc::rlim_t, libc::rlim_t)>,
}

impl Leaves {
    /// From `/proc/<pid>/status` and `limits`, one after the other.
    fn read(text: &str) -> Leaves {
        let umask = text.lines().find_map(|l| l.strip_prefix("Umask:"));
        let limit = |v: &str| match v {
            "unlimited" => Some(libc::RLIM_INFINITY),
            n => n.parse().ok(),
        };
        Leaves {
            umask: umask.and_then(|v| libc::mode_t::from_str_radix(v.trim(), 8).ok()),
            // `Max core file size        0                    unlimited            bytes`
            limits: text
                .lines()
                .filter_map(|l| {
                    let mut v = l.strip_prefix("Max ")?.split_whitespace();
                    let soft = v.by_ref().find_map(limit)?;
                    Some((soft, v.next().and_then(limit)?))
                })
                .collect(),
        }
    }

    /// `cmd` starts with them. It is the user's by then: what they may not have, they do not get.
    fn to(self, cmd: &mut Command) {
        // SAFETY: plain calls on the child itself, with a valid rlimit.
        unsafe {
            cmd.pre_exec(move || {
                if let Some(umask) = self.umask {
                    libc::umask(umask);
                }
                for (resource, (soft, hard)) in self.limits.iter().enumerate() {
                    let l = libc::rlimit {
                        rlim_cur: *soft,
                        rlim_max: *hard,
                    };
                    libc::setrlimit(resource as _, &l);
                }
                Ok(())
            });
        }
    }
}

/// How a shell of the user's is run for what it prints.
struct Shell<'a> {
    /// The name its complaints have in the journal; without one they go where ours do.
    journal: Option<&'a str>,
    /// It is given up when we are asked to end, and when it has not ended in this time.
    signals: &'a OwnedFd,
    within: Duration,
}

/// What the session starts with: `ours`, from the service; `pams`, what PAM's modules set up; and with
/// a `shell`, what the user's sets at login. A person's own language comes before the computer's, which
/// is in `ours`: a profile looks for theirs only while there is none.
fn environment(
    u: &User,
    ours: Environment,
    pams: Environment,
    shell: Option<Shell>,
) -> (Environment, Leaves) {
    let (language, mut env): (Environment, Environment) =
        ours.into_iter().partition(|(k, _)| is_language(k));
    env.extend(pams);
    let mut leaves = Leaves::default();
    match shell.map(|s| at_login(u, &env, s)) {
        Some(Ok((theirs, left))) => (env, leaves) = (with_profile(env, theirs), left),
        Some(Err(e)) => say(&format!(
            "{}'s login shell: {e}: without what it sets",
            u.name
        )),
        None => {}
    }
    // the computer's times and numbers do not go with somebody's own language
    if !env.contains_key(OsStr::new("LANG")) {
        for (k, v) in language {
            env.entry(k).or_insert(v);
        }
    }
    (env, leaves)
}

/// What the user's shell sets at login: the environment, and the rest. What a profile leaves running
/// (an ssh-agent) stays in the session; one that does not end is killed.
fn at_login(u: &User, env: &Environment, sh: Shell) -> Result<(Environment, Leaves), String> {
    printed(&said(u, env, READ_PROFILE, sh)?).ok_or("it did not get to the end".into())
}

/// Whether Hyprland would find a configuration of theirs. Looked for as they would, by now: root may
/// not see into their home, and it may open only with the login. If it cannot be told, theirs is left
/// to Hyprland.
fn has_own_config(u: &User, env: &Environment, signals: &OwnedFd) -> bool {
    let sh = Shell {
        journal: None,
        signals,
        within: Duration::from_secs(2),
    };
    said(u, env, OWN_CONFIG, sh).map_or(true, |theirs| !theirs.is_empty())
}

/// What `script` prints, run as the user.
fn said(u: &User, env: &Environment, script: &str, sh: Shell) -> Result<Vec<u8>, String> {
    let supervisor = supervisor(env);
    let to_journal = sh.journal.map(|name| (name, &[2][..]));
    let mut cmd = as_user("/bin/sh", u, env, to_journal);
    cmd.args(["-c", script])
        .env_remove("AQ_SUPERVISOR_FD")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0);
    // SAFETY: a flag of the child's own copy: the channel is the program's alone.
    unsafe {
        cmd.pre_exec(move || {
            if let Some(fd) = supervisor {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut from = child.stdout.take().unwrap();
    // SAFETY: a flag of our own end of the pipe.
    unsafe { libc::fcntl(from.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
    let until = Instant::now() + sh.within;
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    let why = loop {
        // looked at first: what it had written is all read by the time its end counts. The pipe's own
        // end may never come, with a program left running that holds it
        let ended = matches!(child.try_wait(), Ok(Some(_)));
        match from.read(&mut buf) {
            Ok(n) if out.len() + n > MAX_PROFILE => break "it sets too much",
            Ok(n) if n > 0 => {
                out.extend(&buf[..n]);
                continue;
            }
            _ if ended => return Ok(out),
            _ => {}
        }
        if Instant::now() > until {
            break "it does not end";
        }
        let mut p = libc::pollfd {
            fd: sh.signals.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: a valid pollfd.
        if unsafe { libc::poll(&mut p, 1, 5) } > 0 {
            break "stopped";
        }
    };
    // SAFETY: the process group our unreaped child leads.
    unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
    let _ = child.wait();
    Err(why.into())
}

/// What READ_PROFILE printed, after whatever the profile did.
fn printed(out: &[u8]) -> Option<(Environment, Leaves)> {
    let mut parts = out.splitn(3, |b| *b == 0).skip(1);
    let leaves = Leaves::read(&String::from_utf8_lossy(parts.next()?));
    let env: Environment = parts
        .next()?
        .split(|b| *b == 0)
        .filter_map(|kv| {
            let eq = kv.iter().position(|b| *b == b'=').filter(|n| *n > 0)?;
            let part = |b: &[u8]| OsString::from_vec(b.to_vec());
            Some((part(&kv[..eq]), part(&kv[eq + 1..])))
        })
        .collect();
    (!env.is_empty()).then_some((env, leaves))
}

/// The session's environment: `theirs`, that the profile made of `ours`, but for what the session
/// hangs on.
fn with_profile(ours: Environment, mut theirs: Environment) -> Environment {
    // the shell's own, and what would send the compositor to another display or card than its seat's
    for k in [
        "_",
        "OLDPWD",
        "PWD",
        "SHLVL",
        "AQ_DRM_DEVICES",
        "DISPLAY",
        "HYPRLAND_INSTANCE_SIGNATURE",
        "WAYLAND_DISPLAY",
    ] {
        theirs.remove(OsStr::new(k));
    }
    let ours = ours.into_iter().filter(|(k, _)| {
        k.to_str().is_some_and(|k| {
            k.starts_with("XDG_SESSION_")
                || [
                    "AQ_SUPERVISOR_FD",
                    "HOME",
                    "LOGNAME",
                    "SHELL",
                    "USER",
                    "XDG_RUNTIME_DIR",
                    "XDG_SEAT",
                ]
                .contains(&k)
        })
    });
    theirs.extend(ours);
    theirs
}

/// The descriptor that is the program's supervisor channel.
fn supervisor(env: &Environment) -> Option<i32> {
    let fd = env.get(OsStr::new("AQ_SUPERVISOR_FD"))?;
    let fd = fd.to_str()?.parse().ok()?;
    (fd > 2).then_some(fd)
}

/// Ends every other process of our logind session (its scope's cgroup): SIGTERM, then SIGKILL after
/// a second (the daemon gives us five in all). Only if our cgroup is a session scope of a user slice: anywhere else (no
/// pam_systemd) the cgroup is not the session's, and nothing is touched.
fn end_session_processes() {
    // SAFETY: plain query.
    let me = unsafe { libc::getpid() };
    let Some(scope) = session_scope(me as u32) else {
        return;
    };
    let procs = scope.join("cgroup.procs");
    let start = Instant::now();
    loop {
        let others: Vec<i32> = std::fs::read_to_string(&procs)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse().ok())
            .filter(|&p| p != me)
            .collect();
        if others.is_empty() || start.elapsed() > Duration::from_secs(2) {
            return;
        }
        let sig = if start.elapsed() < Duration::from_secs(1) {
            libc::SIGTERM
        } else {
            libc::SIGKILL
        };
        for p in others {
            // SAFETY: signalling a process of our own session, which we are ending.
            unsafe { libc::kill(p, sig) };
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The session of a user PAM lets in, not open yet. The daemon's policy authorized it, or a `login`
/// does, whose other end is the daemon's: the password in, what PAM tells the person (with `tell`) and
/// the verdict out, then `go`. None: refused, or the daemon changed its mind.
fn log_in(
    login: Option<&OwnedFd>,
    tell: bool,
    service: &str,
    user: &str,
    confdir: Option<&Path>,
    env: &[String],
) -> Result<Option<pam::Session>, String> {
    let Some(sock) = login else {
        let mut s = pam::Session::begin(service, user, confdir, env, None)?;
        s.account()?;
        return Ok(Some(s));
    };
    let mut d = unix::recv(sock, MAX_PASSWORD + 1, None).map_err(|e| e.to_string())?;
    if d.hangup() || d.truncated {
        return Err("no password from the daemon".into());
    }
    d.data.pop_if(|end| *end == 0);
    let password = Secret::new(d.data);
    let to = sock.try_clone().map_err(|e| e.to_string())?;
    let tell: pam::Tell = Box::new(move |line| {
        if tell {
            let _ = unix::send(&to, format!("told: {line}").as_bytes(), &[]);
        }
    });
    let verdict = pam::Session::begin(service, user, confdir, env, Some((password, tell)))
        .and_then(|mut s| {
            s.authenticate()?;
            undumpable()?;
            s.account()?;
            undumpable()?;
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
    // EOF: the session is never opened
    Ok((d.data == b"go").then_some(session))
}

fn main() -> ExitCode {
    // what PAM's modules say, in the computer's language
    // SAFETY: before anything else; no other thread.
    unsafe { libc::setlocale(libc::LC_ALL, c"".as_ptr()) };
    match run() {
        Ok(code) => code,
        Err(e) => {
            say(&e);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A new directory of the test's, for `f` alone.
    fn in_a_dir<T>(name: &str, f: impl FnOnce(&Path) -> T) -> T {
        let d = std::env::temp_dir().join(format!("hyprseat-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let r = f(&d);
        std::fs::remove_dir_all(&d).unwrap();
        r
    }

    fn write(d: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let f = d.join(name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, text).unwrap();
        }
    }

    /// Whoever runs the tests, with this home and shell.
    fn me(home: &Path, shell: &str) -> User {
        // SAFETY: plain query.
        let me = User::name_of(unsafe { libc::getuid() }).unwrap();
        User {
            home: home.into(),
            shell: shell.into(),
            ..User::by_name(&me).unwrap()
        }
    }

    fn env(all: &[(&str, &str)]) -> Environment {
        all.iter().map(|(k, v)| (k.into(), v.into())).collect()
    }

    fn get<'a>(env: &'a Environment, k: &str) -> &'a str {
        env.get(OsStr::new(k)).map_or("", |v| v.to_str().unwrap())
    }

    /// What a session of `shell` starts with in the home `d`, on a computer whose language is C, if
    /// its profile ends within `secs`.
    fn session(d: &Path, shell: &str, fd: i32, secs: u64) -> (Environment, Leaves) {
        let ours = env(&[
            ("PATH", "/usr/bin"),
            ("LANG", "C.UTF-8"),
            ("LC_PAPER", "C.UTF-8"),
            ("SHELL", shell),
            ("HOME", d.to_str().unwrap()),
            ("AQ_SUPERVISOR_FD", &fd.to_string()),
        ]);
        let (signals, _never) = unix::seqpacket_pair().unwrap();
        let sh = Shell {
            journal: None,
            signals: &signals,
            within: Duration::from_secs(secs),
        };
        environment(
            &me(d, shell),
            ours,
            env(&[("XDG_SESSION_ID", "42")]),
            Some(sh),
        )
    }

    #[test]
    fn a_session_has_what_the_users_shell_sets_at_login() {
        // with names of its own that others use, and a language of theirs: as /etc/profile.d finds it
        // on some computers, and here if nothing there does
        let sh = r#"
echo 'Welcome back!'
env=~/.ssh/agent.env; shell=$(/usr/bin/basename "$SHELL")
export GREETING='due
righe'
PATH=$HOME/bin:$PATH; export PATH
LANG=${LANG:-it_IT.UTF-8}; export LANG
umask 027; ulimit -n 512
"#;
        let fish =
            "echo 'Welcome back!'\nset -gx GREETING due\\nrighe\nset -gx PATH $HOME/bin $PATH\n\
            umask 027; ulimit -n 512\n";
        let csh =
            "echo 'Welcome back!'\nsetenv GREETING \"due\\\nrighe\"\nsetenv PATH $HOME/bin:$PATH\n\
            if (! $?LANG) setenv LANG it_IT.UTF-8\numask 027; limit descriptors 512\n";
        // what the computer sets for everybody, wherever home is (Arch adds to PATH)
        let mut everybody = Command::new("/bin/sh");
        everybody
            .args(["-c", ". /etc/profile >&2; printf %s \"$PATH\""])
            .env_clear()
            .envs([("PATH", "/usr/bin"), ("HOME", "/nonexistent")])
            .stderr(Stdio::null());
        let everybody = String::from_utf8(everybody.output().unwrap().stdout).unwrap();
        let everybody = everybody
            .split(':')
            .filter(|d| !d.starts_with("/nonexistent"));
        let mut tried = 0;
        for (shell, files) in [
            ("/bin/bash", [(".bash_profile", sh), (".x", "")]),
            ("/usr/bin/zsh", [(".zprofile", sh), (".x", "")]),
            // any other's
            ("/usr/bin/nologin", [(".profile", sh), (".x", "")]),
            (
                "/usr/bin/fish",
                [
                    (
                        ".profile",
                        "shell=fish; env=x\n: ${LANG:=it_IT.UTF-8}; export LANG\n",
                    ),
                    (".config/fish/config.fish", fish),
                ],
            ),
            ("/usr/bin/tcsh", [(".login", csh), (".x", "")]),
        ] {
            if !Path::new(shell).exists() {
                // straight to the terminal: cargo hides what a test that passes prints
                let _ = writeln!(io::stderr(), "{shell} is not here: not tried");
                continue;
            }
            let (env, leaves) = in_a_dir("profile", |d| {
                write(d, &[(".config/locale.conf", "LANG=it_IT.UTF-8\n")]);
                write(d, &files);
                // (csh reads the whole of /usr/bin at every change of PATH: slow on some computers)
                session(d, shell, 3, 60)
            });
            assert_eq!(get(&env, "GREETING"), "due\nrighe", "{shell}");
            assert!(get(&env, "PATH").contains("/bin:"), "{shell}: {env:?}");
            // (csh has a file of its own for it)
            for dir in everybody.clone().filter(|_| !shell.ends_with("csh")) {
                let mut path = get(&env, "PATH").split(':');
                assert!(path.any(|d| d == dir), "{shell}: no {dir}: {env:?}");
            }
            assert_eq!(get(&env, "XDG_SESSION_ID"), "42", "{shell}");
            // theirs, whole: not with the computer's sheets of paper
            assert_eq!(get(&env, "LANG"), "it_IT.UTF-8", "{shell}");
            assert_eq!(get(&env, "LC_PAPER"), "", "{shell}");
            let mut cmd = Command::new("/bin/sh");
            leaves.to(cmd.args(["-c", "umask; ulimit -n"]));
            let left = cmd.output().unwrap().stdout;
            assert_eq!(String::from_utf8_lossy(&left), "0027\n512\n", "{shell}");
            tried += 1;
        }
        assert!(tried > 0);
    }

    #[test]
    fn a_profile_that_goes_wrong_does_not_keep_anybody_out() {
        // the profile of `shell`: how long it took, and what is left of it
        let after = |shell: &str, rc: &str, profile: &str| {
            in_a_dir("gone-wrong", |d| {
                write(d, &[(rc, profile)]);
                let since = Instant::now();
                let (env, _) = session(d, shell, 3, 2);
                (since.elapsed(), env)
            })
        };
        // it leaves a program running, which holds what we read from
        let (took, env) = after("/bin/sh", ".profile", "export A=b\nsleep 7 &\n");
        assert_eq!(get(&env, "A"), "b");
        assert!(took < Duration::from_secs(3), "{took:?}");
        // it goes elsewhere, or waits for ever: the session is the service's and PAM's
        for (shell, rc, profile) in [
            ("/bin/bash", ".bash_login", "export A=b\nexit 0\n"),
            ("/bin/sh", ".profile", "export A=b\nsleep 600\n"),
        ] {
            let (took, env) = after(shell, rc, profile);
            assert!(took < Duration::from_secs(5), "{took:?}");
            let has = ["A", "LANG", "LC_PAPER", "XDG_SESSION_ID"].map(|k| get(&env, k));
            assert_eq!(has, ["", "C.UTF-8", "C.UTF-8", "42"], "{profile}");
        }
    }

    #[test]
    fn what_a_profile_runs_does_not_hold_the_compositors_channel() {
        // what it left running would, and the compositor's end would not be the channel's
        let (_ours, channel) = unix::seqpacket_pair().unwrap();
        let fd = channel.as_raw_fd();
        // SAFETY: a flag of our own descriptor, which we were given to pass on.
        unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
        let held = in_a_dir("channel", |d| {
            write(
                d,
                &[(".profile", "/usr/bin/ls -l /proc/self/fd > ~/held\n")],
            );
            session(d, "/bin/sh", fd, 60);
            std::fs::read_to_string(d.join("held")).unwrap()
        });
        let channel = std::fs::read_link(format!("/proc/self/fd/{fd}")).unwrap();
        assert!(held.contains(" 1 -> "), "{held}");
        assert!(!held.contains(channel.to_str().unwrap()), "{held}");
    }

    #[test]
    fn a_profile_does_not_move_a_session_off_its_seat() {
        let seats = [
            ("AQ_SUPERVISOR_FD", "7"),
            ("HOME", "/home/anna"),
            ("XDG_RUNTIME_DIR", "/run/user/1002"),
            ("XDG_SEAT", "seat-hyprseat-tv"),
            ("XDG_SESSION_ID", "42"),
        ];
        let ours = [&seats[..], &[("EDITOR", "nano")]].concat();
        let theirs = env(&[
            ("HOME", "/tmp"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("XDG_SEAT", "seat0"),
            ("XDG_SESSION_ID", "1"),
            ("AQ_DRM_DEVICES", "/dev/dri/card1"),
            ("DISPLAY", ":0"),
            ("HYPRLAND_INSTANCE_SIGNATURE", "main"),
            ("WAYLAND_DISPLAY", "wayland-1"),
            ("SHLVL", "1"),
            ("EDITOR", "vim"),
        ]);
        let want = [&seats[..], &[("EDITOR", "vim")]].concat();
        assert_eq!(with_profile(env(&ours), theirs), env(&want));
    }

    #[test]
    fn whose_configuration_runs_is_what_hyprland_would_find() {
        let own = |files: &[(&str, &str)], link: Option<&str>, said: Option<(&str, &str)>| {
            in_a_dir("config", |d| {
                write(d, files);
                if let Some(l) = link {
                    let l = d.join(l);
                    std::fs::create_dir_all(l.parent().unwrap()).unwrap();
                    std::os::unix::fs::symlink("/nowhere", l).unwrap();
                }
                let mut env = env(&[("PATH", "/usr/bin"), ("HOME", d.to_str().unwrap())]);
                if let Some((name, at)) = said {
                    env.insert(name.into(), d.join(at).into());
                }
                let (signals, _never) = unix::seqpacket_pair().unwrap();
                has_own_config(&me(d, "/bin/sh"), &env, &signals)
            })
        };
        let elsewhere = Some(("XDG_CONFIG_HOME", "etc"));
        assert!(!own(&[], None, None));
        assert!(!own(
            &[(".config/hypr/hyprpaper.conf", "")],
            None,
            elsewhere
        ));
        assert!(!own(&[("etc/hypr/hyprland.lua", "")], None, None));
        // one that Hyprland no longer reads
        assert!(!own(&[(".config/hypr/hyprland.conf", "")], None, None));
        assert!(own(&[(".config/hypr/hyprland.lua", "")], None, None));
        assert!(own(&[(".config/hypr/hyprland.lua", "")], None, elsewhere));
        assert!(own(&[("etc/hypr/hyprland.lua", "")], None, elsewhere));
        // a link of theirs is theirs, wherever it leads
        assert!(own(&[], Some(".config/hypr/hyprland.lua"), None));
        // and the one their profile names comes before any other
        assert!(own(&[], None, Some(("HYPRLAND_CONFIG", "dots/desk.lua"))));
        // what cannot be told is theirs: nobody can be who this is
        let (signals, _never) = unix::seqpacket_pair().unwrap();
        let nobody = User {
            uid: u32::MAX,
            ..me(Path::new("/"), "/bin/sh")
        };
        assert!(has_own_config(&nobody, &env(&[]), &signals));
    }

    #[test]
    fn what_pam_starts_can_be_asked_to_end_and_so_can_we() {
        in_a_dir("open", |d| {
            let user = me(d, "/bin/sh").name;
            let start = d.join("start");
            let module = format!("pam_exec.so quiet /bin/sh {}", start.display());
            let service = format!("session required {module}\n");
            write(d, &[("seat", &service)]);
            // a session a module of which does this when it opens (it runs when it closes, too)
            let begin = |does: &str| {
                let does = format!("[ $PAM_TYPE = open_session ] || exit 0\n{does}\n");
                write(d, &[("start", &does)]);
                pam::Session::begin("seat", &user, Some(d), &[], None).unwrap()
            };
            let status = d.join("status");
            let mut session = begin(&format!("cat /proc/self/status > {}", status.display()));
            let asks = open(&mut session).unwrap();
            let status = std::fs::read_to_string(status).unwrap();
            let blocked = status.lines().find_map(|l| l.strip_prefix("SigBlk:"));
            let blocked = u64::from_str_radix(blocked.unwrap().trim(), 16).unwrap();
            assert_eq!(blocked, 0);
            // from now on they are read
            // SAFETY: a signal to this thread, which has it blocked.
            unsafe { libc::raise(libc::SIGTERM) };
            let mut info = [0u8; 128];
            assert_eq!(File::from(asks).read(&mut info).unwrap(), 128);
            assert_eq!(info[0], libc::SIGTERM as u8);
            // one that comes while it opens is not lost. To this thread: the helper has no other, and
            // one of the tests' could take it too late
            // SAFETY: a plain query.
            let us = unsafe { libc::gettid() };
            mask(libc::SIG_UNBLOCK).unwrap();
            let e = open(&mut begin(&format!("kill -TERM {us}"))).unwrap_err();
            assert!(e.contains("asked to end"), "{e}");
        });
    }

    /// A login at this PAM service with this password, as the daemon sends it: what the helper says, and
    /// whether there is a session to open once the daemon has answered its `ok` with `then`.
    fn login(
        name: &str,
        service: &str,
        tell: bool,
        password: &[u8],
        then: &[u8],
    ) -> (Vec<String>, bool) {
        in_a_dir(name, |d| {
            let check = d.join("check");
            let module = "pam_exec.so quiet expose_authtok /bin/sh";
            let service = service.replace("CHECK", &format!("{module} {}", check.display()));
            let theirs = "[ \"$(tr -d '\\0')\" = synthetic ]\n";
            write(d, &[("check", theirs), ("seat", &service)]);
            let user = me(d, "/bin/sh").name;
            let (ours, helpers) = unix::seqpacket_pair().unwrap();
            unix::send(&ours, password, &[]).unwrap();
            std::thread::scope(|s| {
                let daemon = s.spawn(|| {
                    let mut said = Vec::new();
                    loop {
                        let m = unix::recv(&ours, 4096, Some(Duration::from_secs(10))).unwrap();
                        if m.hangup() {
                            return said;
                        }
                        if m.data == b"ok" {
                            unix::send(&ours, then, &[]).unwrap();
                        }
                        said.push(String::from_utf8(m.data).unwrap());
                    }
                });
                let session = log_in(Some(&helpers), tell, "seat", &user, Some(d), &[]);
                let there = matches!(session, Ok(Some(_)));
                drop((session, helpers));
                (daemon.join().unwrap(), there)
            })
        })
    }

    #[test]
    fn a_login_says_what_pam_does_and_how_it_ends() {
        let finger = "auth optional pam_echo.so Place your finger on the reader\n\
            auth required CHECK\naccount required pam_permit.so\n";
        let told = "told: Place your finger on the reader";
        // the daemon's end of the password is not a part of it: one from before did not have it
        for password in [&b"synthetic\0"[..], b"synthetic"] {
            let (said, session) = login("right", finger, true, password, b"go");
            assert_eq!((said, session), (vec![told.into(), "ok".into()], true));
        }
        // an empty one is one, and not the daemon that went away
        for password in [&b"wrong\0"[..], b"\0"] {
            let (said, session) = login("wrong", finger, true, password, b"go");
            assert_eq!(said[0], told);
            assert!(said[1].starts_with("refused: authentication: "), "{said:?}");
            assert_eq!((said.len(), session), (2, false));
        }
        // a daemon that did not ask is told nothing it does not know
        let (said, session) = login("before", finger, false, b"synthetic", b"go");
        assert_eq!((said, session), (vec!["ok".into()], true));
        // and one that thinks better of it
        let (said, session) = login("changed", finger, true, b"synthetic\0", b"no");
        assert_eq!((said.last().unwrap().as_str(), session), ("ok", false));
    }

    /// Who somebody is does not say whether they may still come in: here, a password that has expired.
    #[test]
    fn who_is_let_in_no_more_gets_no_session() {
        let expired = "account required pam_debug.so acct=new_authtok_reqd\n";
        let service = format!("auth required CHECK\n{expired}");
        let (said, session) = login("expired", &service, false, b"synthetic\0", b"go");
        assert!(said[0].starts_with("refused: account: "), "{said:?}");
        assert_eq!((said.len(), session), (1, false));
        // also where the daemon's policy says who they are
        in_a_dir("let-in", |d| {
            write(
                d,
                &[("no", expired), ("yes", "account required pam_permit.so\n")],
            );
            let user = me(d, "/bin/sh").name;
            let of = |service: &str| log_in(None, false, service, &user, Some(d), &[]);
            let why = of("no").err().unwrap();
            assert!(why.starts_with("account: "), "{why}");
            assert!(of("yes").unwrap().is_some());
        });
    }

    #[test]
    fn our_log_has_our_words_alone() {
        let here = "HYPRSEAT_TEST_LOGS_IN";
        if let Some(d) = std::env::var_os(here) {
            // this test again, by itself, as the helper: its stdout and stderr are the log
            let d = Path::new(&d);
            keep_log().unwrap();
            let writes = "for fd in 1 2 3 4 5 6 7 8 9; do echo theirs >&$fd; done";
            Command::new("/bin/sh")
                .args(["-c", writes])
                .status()
                .unwrap();
            // this one is said to be missing by every program the shell starts, and by the shell
            let theirs = env(&[("HOME", d.to_str().unwrap()), ("LD_PRELOAD", "/theirs.so")]);
            let (signals, _never) = unix::seqpacket_pair().unwrap();
            assert!(!has_own_config(&me(d, "/bin/sh"), &theirs, &signals));
            say("ours");
            panic!("also ours");
        }
        let said = in_a_dir("log", |d| {
            let log = File::create(d.join("log")).unwrap();
            let again = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::our_log_has_our_words_alone",
                    "--nocapture",
                ])
                .env(here, d)
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .status();
            assert!(!again.unwrap().success());
            std::fs::read_to_string(d.join("log")).unwrap()
        });
        let ours = said.split_once("hyprseat-session: ours\n").unwrap().1;
        assert!(ours.contains("also ours"), "{said}");
        assert!(!said.contains("theirs"), "{said}");
    }
}
