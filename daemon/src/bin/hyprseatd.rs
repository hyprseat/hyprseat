//! hyprseatd: the privileged daemon (root). See docs/design/hyprseatd.md.
//!
//!   hyprseatd [--socket PATH] [--policy PATH] [--run-dir DIR] [--hyprland PATH]
//!             [--session-helper PATH] [--pam-confdir DIR] [--greeter PATH]
//!             [--polkit-rules PATH|none] [--bus-policy PATH|none]
//!             [--audio USER|none] [--audio-config DIR] [--audio-run-dir DIR]
//!             [--audio-output OUTPUT=NODE]... [--audio-device PORT=NODE[,NODE]...]...
//!             [--audio-no-cards] [--audio-user-runtime DIR]
//!             [--user-media DIR] [--setups PATH|none] [--memory PATH|none] [--overlay PATH]
//!             [--panel PATH|none] [--guard none] [--bluetooth-dir DIR|none]
//!             [--bluetooth-adapter ADDRESS]...
//!             [--login-screen PATH|none] [--login-screen-user NAME] [--login-screen-compositor PATH]
//!             [--login-screen-manager PATH]
//!
//! `--polkit-rules` (/etc/polkit-1/rules.d/50-hyprseat.rules) and `--bus-policy`
//! (/etc/dbus-1/system.d/hyprseat.conf) keep seat users off the whole computer; `none`: neither
//! is written (tests).
//! The audio broker runs as USER (default `hyprseat-audio`, when that account exists).
//! `--audio-output` names the broker node of an output's audio instead of finding it, and
//! `--audio-device` the nodes of a shared device on a port instead of its sound cards' (tests);
//! `--audio-no-cards` leaves the HDMI cards to the seats; `--audio-user-runtime` is where the users'
//! runtime directories are (/run/user): both for tests, which must not touch the desktop's audio.
//! Filesystems of seats and shares are mounted in RUN-DIR/media, root's only, and shown to their
//! users in `--user-media` (/run/media) as udisks would. Setups are kept in `--setups`
//! (/var/lib/hyprseat/setups.json); what it remembers between runs (devices seen, seats' numbers and
//! colours, settings for the whole computer, what an admin must hear within a day) in `--memory`
//! (/var/lib/hyprseat/memory.json).
//! `--bluetooth-dir` is BlueZ's (/var/lib/bluetooth; `none`: not read): the keyboards and mice
//! paired there, through an adapter the computer has, that are off are listed to admins; of each
//! the name and the kind are taken, never the keys. `--bluetooth-adapter` names the adapters there
//! are instead of asking the kernel. Tests give both: they leave the computer's own alone.
//! `--overlay` is hyprseat-overlay (next to the daemon), which seats'
//! users run to show a seat's name on its screens. `--panel` is hyprseat-app (next to the daemon, if
//! there), which starts Hyprseat's interface in the desktop of whoever signs in at a seat. `--login-screen` is
//! the SDDM drop-in that puts this computer's login screen on Hyprseat's compositor when an admin
//! asks (/etc/sddm.conf.d/hyprseat.conf; `none`: never), for SDDM's account (`sddm`), running
//! hyprseat-login-compositor (next to the daemon), where the display manager's link
//! (/etc/systemd/system/display-manager.service) is to SDDM.
//! `--guard none`: nothing in the kernel keeps the seats from the other screens' pictures (guard.rs).

use hyprseatd::{api, broker, handover, input, policy, server, storage, unix};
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
    // sixteen seats, their sticks and who asks about them: a service is given 1024
    if let Err(e) = unix::limit_files(16384) {
        eprintln!("hyprseatd: the limit of open files: {e}");
    }
    // what systemd kept of the seats a previous daemon handed over: ours before anything is started
    let mut passed = handover::take_passed();
    let mut cfg = server::default_config();
    let mut socket = PathBuf::from(api::SOCKET);
    let mut policy_path = PathBuf::from(policy::PATH);
    let mut audio = Some(broker::Config::system("hyprseat-audio"));
    let mut audio_asked = false;
    let mut user_media = None;
    let mut guard = true;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--version" | "-V" => {
                println!("hyprseatd {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!("usage: hyprseatd [--socket PATH] [--policy PATH] ... (man 8 hyprseatd)");
                return Ok(());
            }
            "--socket" => socket = value()?.into(),
            "--policy" => policy_path = value()?.into(),
            "--run-dir" => cfg.run_dir = value()?.into(),
            "--hyprland" => cfg.hyprland = value()?.into(),
            "--session-helper" => cfg.session_helper = value()?.into(),
            "--overlay" => cfg.overlay = value()?.into(),
            "--panel" => {
                let v = value()?;
                cfg.panel = (v != "none").then(|| v.into());
            }
            "--pam-confdir" => cfg.pam_confdir = Some(value()?.into()),
            // the login screen's drop-in, or none (the daemon leaves SDDM alone); its account,
            // its compositor, and the link that says whether SDDM is the display manager
            "--login-screen" => {
                let v = value()?;
                cfg.login_screen = match (v.as_str(), cfg.login_screen.take()) {
                    ("none", _) => None,
                    (_, Some(l)) => Some(hyprseatd::greeter::LoginScreen {
                        dropin: v.into(),
                        ..l
                    }),
                    (_, None) => return Err(format!("{a} after --login-screen none")),
                };
            }
            "--login-screen-user" | "--login-screen-compositor" | "--login-screen-manager" => {
                let v = value()?;
                let Some(l) = cfg.login_screen.as_mut() else {
                    return Err(format!("{a} after --login-screen none"));
                };
                match a.as_str() {
                    "--login-screen-user" => l.user = v,
                    "--login-screen-compositor" => l.compositor = v.into(),
                    _ => l.manager = v.into(),
                }
            }
            "--greeter" => cfg.greeter = value()?.into(),
            "--user-media" => user_media = Some(PathBuf::from(value()?)),
            "--setups" => {
                let v = value()?;
                cfg.setups = (v != "none").then(|| v.into());
            }
            "--memory" => {
                let v = value()?;
                cfg.memory = (v != "none").then(|| v.into());
            }
            "--bluetooth-dir" => {
                let v = value()?;
                cfg.bluetooth = (v != "none").then(|| v.into());
            }
            "--bluetooth-adapter" => {
                let v = value()?;
                let address = input::Claim::parse(&format!("bt:{v}"))
                    .and_then(|c| c.bluetooth().map(String::from))
                    .ok_or(format!("{a} {v}: an address, as 00:11:22:33:44:55"))?;
                cfg.bluetooth_adapters.get_or_insert_default().push(address);
            }
            "--polkit-rules" => {
                let v = value()?;
                cfg.polkit_rules = (v != "none").then(|| v.into());
            }
            "--bus-policy" => {
                let v = value()?;
                cfg.bus_policy = (v != "none").then(|| v.into());
            }
            "--guard" => guard = value()? != "none",
            "--audio" => {
                let v = value()?;
                audio_asked = true;
                audio = (v != "none").then(|| broker::Config::system(&v));
            }
            "--audio-no-cards" => match audio.as_mut() {
                Some(c) => c.take_cards = false,
                None => return Err(format!("{a} without an audio broker")),
            },
            "--audio-config"
            | "--audio-run-dir"
            | "--audio-output"
            | "--audio-device"
            | "--audio-user-runtime" => {
                let v = value()?;
                let Some(c) = audio.as_mut() else {
                    return Err(format!("{a} without an audio broker"));
                };
                match a.as_str() {
                    "--audio-config" => c.config_dir = v.into(),
                    "--audio-run-dir" => c.run_dir = v.into(),
                    "--audio-user-runtime" => c.user_runtime = v.into(),
                    "--audio-device" => {
                        let (port, nodes) = v
                            .split_once('=')
                            .filter(|(p, n)| !p.is_empty() && n.split(',').all(broker::valid_node))
                            .ok_or(format!("--audio-device {v}: PORT=NODE[,NODE]"))?;
                        c.devices
                            .insert(port.into(), nodes.split(',').map(String::from).collect());
                    }
                    _ => {
                        let (output, node) = v
                            .split_once('=')
                            .filter(|(o, n)| !o.is_empty() && broker::valid_node(n))
                            .ok_or(format!("--audio-output {v}: OUTPUT=NODE"))?;
                        c.outputs.insert(output.into(), node.into());
                    }
                }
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
    // udev's runtime rules (/run/udev/rules.d) are there only once someone wrote one: after a
    // boot, nobody has
    for dir in [
        &cfg.run_dir,
        &socket.parent().map(PathBuf::from).unwrap_or_default(),
        &cfg.host.rules_dir,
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

    // without its account, no broker: unless it was asked for by name
    if let Some(c) = audio.take() {
        if !audio_asked && hyprseatd::seat::User::by_name(&c.user).is_none() {
            eprintln!("hyprseatd: no {} account: no audio broker", c.user);
        } else {
            let b = broker::Broker::start(c, cfg.host.clone())
                .map_err(|e| format!("audio broker: {e}"))?;
            eprintln!("hyprseatd: audio broker running");
            // shared devices' sound cards are the broker's
            cfg.host.broker = Some(b.uid());
            cfg.audio = Some(b);
        }
    }
    let broker = cfg.audio.clone();
    let mut sc = storage::Config::system(&cfg.run_dir);
    if let Some(d) = user_media {
        sc.user_media = d;
    }
    cfg.storage =
        Some(storage::Storage::new(sc, cfg.host.clone()).map_err(|e| format!("storage: {e}"))?);

    let daemon = server::Daemon::new(cfg, policy, Some(policy_path));
    // before any seat gets a lease
    let guard = match guard {
        true => hyprseatd::guard::start(&mut passed).map_err(|e| e.to_string()),
        false => Err(hyprseatd::guard::TURNED_OFF.into()),
    };
    // the seats a previous daemon handed over, then what no seat holds any more
    daemon.take_over(passed);
    daemon.sync_polkit();
    // with those back: what the guard has to tell may be about one of them
    daemon.guarded(guard);
    // anyone may connect: what they may do is the policy's business
    let listener =
        unix::listen(&socket, 0o666).map_err(|e| format!("{}: {e}", socket.display()))?;
    eprintln!("hyprseatd: listening on {}", socket.display());
    // under systemd (Type=notify): started
    if let Err(e) = handover::notify("READY=1", &[]) {
        eprintln!("hyprseatd: telling systemd: {e}");
    }
    daemon.serve(listener, &quit);
    let _ = std::fs::remove_file(&socket);
    if let Some(b) = broker {
        b.stop();
    }
    eprintln!("hyprseatd: stopped");
    Ok(())
}

fn main() -> ExitCode {
    // Login passwords and sticks' passphrases pass through: never into a core dump
    if let Err(e) = hyprseatd::secret::undumpable() {
        eprintln!("hyprseatd: PR_SET_DUMPABLE: {e}");
        return ExitCode::FAILURE;
    }
    // A thread that panics may leave a lock poisoned and the service half working, refusing
    // everything while systemd sees it running. The whole service ends instead, and systemd starts
    // it again (Restart=on-failure): it recovers from the real state (docs/design/hyprseatd.md).
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        eprintln!("hyprseatd: a thread panicked: the service ends, to start again clean");
        std::process::abort();
    }));
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hyprseatd: {e}");
            ExitCode::FAILURE
        }
    }
}
