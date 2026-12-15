//! hyprseatd: the privileged daemon (root). See docs/design/hyprseatd.md.
//!
//!   hyprseatd [--socket PATH] [--policy PATH] [--run-dir DIR] [--hyprland PATH]
//!             [--session-helper PATH] [--pam-confdir DIR] [--greeter PATH]
//!             [--polkit-rules PATH|none]

use hyprseatd::{api, policy, server, unix};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;
use std::process::ExitCode;

/// SIGTERM and SIGINT as a readable descriptor; blocked for every thread spawned after this.
fn signals() -> std::io::Result<OwnedFd> {
    // SAFETY: plain signal-set manipulation on the main thread, before any other thread exists.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

fn run() -> Result<(), String> {
    let mut cfg = server::default_config();
    let mut socket = PathBuf::from(api::SOCKET);
    let mut policy_path = PathBuf::from(policy::PATH);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--socket" => socket = value()?.into(),
            "--policy" => policy_path = value()?.into(),
            "--run-dir" => cfg.run_dir = value()?.into(),
            "--hyprland" => cfg.hyprland = value()?.into(),
            "--session-helper" => cfg.session_helper = value()?.into(),
            "--pam-confdir" => cfg.pam_confdir = Some(value()?.into()),
            "--greeter" => cfg.greeter = value()?.into(),
            "--polkit-rules" => {
                let v = value()?;
                cfg.polkit_rules = (v != "none").then(|| v.into());
            }
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    // SAFETY: plain query.
    if unsafe { libc::geteuid() } != 0 {
        return Err("must run as root".into());
    }
    let quit = signals().map_err(|e| format!("signals: {e}"))?;
    let policy = policy::Policy::load(&policy_path).map_err(|e| format!("policy: {e}"))?;
    for dir in [
        &cfg.run_dir,
        &socket.parent().map(PathBuf::from).unwrap_or_default(),
    ] {
        if !dir.as_os_str().is_empty() && !dir.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o755)
                .create(dir)
                .map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    std::fs::set_permissions(&cfg.run_dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;

    let daemon = server::Daemon::new(cfg, policy, Some(policy_path));
    daemon.sync_polkit(&daemon.policy());
    daemon.recover();
    // anyone may connect: what they may do is the policy's business
    let listener =
        unix::listen(&socket, 0o666).map_err(|e| format!("{}: {e}", socket.display()))?;
    eprintln!("hyprseatd: listening on {}", socket.display());
    daemon.serve(listener, &quit);
    let _ = std::fs::remove_file(&socket);
    eprintln!("hyprseatd: stopped");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hyprseatd: {e}");
            ExitCode::FAILURE
        }
    }
}
