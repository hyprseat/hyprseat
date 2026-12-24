//! hyprseat-app: what Hyprseat's interface (Quickshell, `quickshell/hyprseat`) needs of a program
//! of its own, and the way to open it. Nothing here is privileged.
//!
//!   hyprseat-app [--page <page>[:<what>]] [--new-seat] [--seat <seat>]
//!   hyprseat-app --panel
//!   hyprseat-app --background
//!   hyprseat-app --bridge [--lang <lang>]
//!   hyprseat-app --launcher | --terminal | --browser
//!
//! The first three open the interface at a page of its window (seats, screens, devices, drives,
//! setups, people, system, settings), at the new seat's steps, at a seat's own page, or its panel:
//! in the interface already running, else starting it. `--background` runs the interface without
//! opening anything (the session's start, `hyprseat-panel.service`, and the daemon at a seat:
//! `--panel --background` says the same); if it already runs, nothing. `--bridge` speaks JSON
//! lines for the interface (bridge.rs), and keeps its icon in the bar's tray (tray.rs).
//!
//! The last three are the keys of Hyprseat's desktop for someone without a Hyprland configuration
//! of their own (`hyprseatd::apps`): the interface's app launcher; the terminal the settings name
//! (`hyprseat settings terminal`), else the first installed; the user's browser (their default
//! for https), else the first installed.
//!
//! The interface is `$HYPRSEAT_SHELL`, else /etc/xdg/quickshell/hyprseat, else the user's own
//! `~/.config/quickshell/hyprseat`; Quickshell is `qs`. $HYPRSEAT_SOCKET is the service's socket
//! (/run/hyprseat/api.sock).

mod apple;
mod bridge;
mod recent;
mod sessions;
mod tray;

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: hyprseat-app [--page <page>] [--new-seat] [--seat <seat>] | --panel | --background | --bridge [--lang <lang>] | --launcher | --terminal | --browser | --version";

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Ask {
    /// The interface's IPC call: `window <page>`, `seat <seat>`, `panel`.
    Call(Vec<String>),
    /// The interface running, nothing opened.
    Background,
    Bridge(Option<String>),
    Terminal,
    Browser,
    Version,
    Help,
}

fn parse(args: &[String]) -> Option<Ask> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    Some(match a[..] {
        [] => Ask::Call(vec!["window".into(), "seats".into()]),
        ["--page", page] => Ask::Call(vec!["window".into(), page.into()]),
        ["--new-seat"] => Ask::Call(vec!["window".into(), "new-seat".into()]),
        ["--seat", seat] => Ask::Call(vec!["seat".into(), seat.into()]),
        ["--panel"] => Ask::Call(vec!["panel".into()]),
        ["--launcher"] => Ask::Call(vec!["launcher".into()]),
        ["--terminal"] => Ask::Terminal,
        ["--browser"] => Ask::Browser,
        ["--background"] | ["--panel", "--background"] => Ask::Background,
        ["--bridge"] => Ask::Bridge(None),
        ["--bridge", "--lang", lang] => Ask::Bridge(Some(lang.into())),
        ["--version"] => Ask::Version,
        ["--help" | "-h"] => Ask::Help,
        _ => return None,
    })
}

/// Where the interface is.
fn shell() -> Option<PathBuf> {
    if let Some(s) = std::env::var_os("HYPRSEAT_SHELL") {
        return Some(PathBuf::from(s));
    }
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("quickshell/hyprseat"));
    [Some(PathBuf::from("/etc/xdg/quickshell/hyprseat")), user]
        .into_iter()
        .flatten()
        .find(|d| d.join("shell.qml").exists())
}

/// The interface's IPC: true if it answered.
fn call(shell: &Path, args: &[&str]) -> bool {
    Command::new("qs")
        .arg("-p")
        .arg(shell)
        .args(["ipc", "call", "hyprseat"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Quickshell on the interface. It runs `hyprctl` by name, and without the stock Hyprland the only
/// one is the one beside this program, which Hyprseat's compositor brings: PATH ends there.
fn quickshell(shell: &Path) -> Command {
    let mut c = Command::new("qs");
    c.arg("-p").arg(shell).arg("--no-duplicate");
    let me = std::env::current_exe().unwrap_or_default();
    if let (Some(ours), Some(path)) = (me.parent(), std::env::var_os("PATH")) {
        let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
        if !dirs.iter().any(|d| d == ours) {
            dirs.push(ours.into());
        }
        if let Ok(path) = std::env::join_paths(dirs) {
            c.env("PATH", path);
        }
    }
    c
}

/// The user's home, where a program started from a key begins.
fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn installed() -> Result<PathBuf, ExitCode> {
    shell().ok_or_else(|| {
        eprintln!(
            "hyprseat-app: Hyprseat's interface is not installed (/etc/xdg/quickshell/hyprseat)"
        );
        ExitCode::FAILURE
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(ask) = parse(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    match ask {
        Ask::Bridge(lang) => {
            // the interface's language, for the service's messages and the icon's menu
            hyprseatd::i18n::choose(lang.as_deref());
            bridge::run()
        }
        Ask::Terminal => {
            // the settings' choice (the service may be away: then the first installed)
            let chosen = bridge::ask(
                hyprseatd::api::Op::Settings {
                    transition: None,
                    notices: None,
                    countdown: None,
                    hue: None,
                    terminal: None,
                },
                Duration::from_secs(3),
            )
            .ok()
            .and_then(|r| r.settings)
            .and_then(|s| s.terminal);
            let Some(t) = hyprseatd::apps::terminal(chosen.as_deref()) else {
                eprintln!("hyprseat-app: no terminal is installed");
                return ExitCode::FAILURE;
            };
            let e = Command::new(t).current_dir(home()).exec();
            eprintln!("hyprseat-app: terminal: {e}");
            ExitCode::FAILURE
        }
        Ask::Browser => {
            use gio::prelude::AppInfoExt;
            if let Some(a) = gio::AppInfo::default_for_uri_scheme("https") {
                match a.launch(&[], gio::AppLaunchContext::NONE) {
                    Ok(()) => return ExitCode::SUCCESS,
                    Err(e) => eprintln!("hyprseat-app: {}: {e}", a.name()),
                }
            }
            let Some(b) = hyprseatd::apps::browser() else {
                eprintln!("hyprseat-app: no browser is installed");
                return ExitCode::FAILURE;
            };
            let e = Command::new(b).current_dir(home()).exec();
            eprintln!("hyprseat-app: browser: {e}");
            ExitCode::FAILURE
        }
        Ask::Version => {
            println!("hyprseat-app {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ask::Help => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ask::Background => {
            let shell = match installed() {
                Ok(s) => s,
                Err(c) => return c,
            };
            if call(&shell, &["where"]) {
                return ExitCode::SUCCESS;
            }
            // the daemon starts us in /, and what is opened from the interface starts where it is
            let _ = std::env::set_current_dir(home());
            // Quickshell in our place: the unit (or the daemon) keeps it
            let e = quickshell(&shell).exec();
            eprintln!("hyprseat-app: qs: {e}");
            ExitCode::FAILURE
        }
        Ask::Call(what) => {
            let shell = match installed() {
                Ok(s) => s,
                Err(c) => return c,
            };
            let what: Vec<&str> = what.iter().map(String::as_str).collect();
            if call(&shell, &what) {
                return ExitCode::SUCCESS;
            }
            // not running: started on its own, away from us, then asked
            let mut c = quickshell(&shell);
            c.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // SAFETY: setsid is async-signal-safe.
            unsafe {
                c.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
            if let Err(e) = c.spawn() {
                eprintln!("hyprseat-app: qs: {e}");
                return ExitCode::FAILURE;
            }
            let until = Instant::now() + Duration::from_secs(15);
            while Instant::now() < until {
                std::thread::sleep(Duration::from_millis(150));
                if call(&shell, &what) {
                    return ExitCode::SUCCESS;
                }
            }
            eprintln!("hyprseat-app: Hyprseat's interface did not start");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(a: &[&str]) -> Option<Ask> {
        parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn what_each_start_asks() {
        assert_eq!(
            p(&[]),
            Some(Ask::Call(vec!["window".into(), "seats".into()]))
        );
        assert_eq!(
            p(&["--page", "screens:HDMI-A-1"]),
            Some(Ask::Call(vec!["window".into(), "screens:HDMI-A-1".into()]))
        );
        assert_eq!(
            p(&["--seat", "tv"]),
            Some(Ask::Call(vec!["seat".into(), "tv".into()]))
        );
        assert_eq!(p(&["--panel"]), Some(Ask::Call(vec!["panel".into()])));
        assert_eq!(p(&["--launcher"]), Some(Ask::Call(vec!["launcher".into()])));
        assert_eq!(p(&["--terminal"]), Some(Ask::Terminal));
        assert_eq!(p(&["--browser"]), Some(Ask::Browser));
        assert_eq!(p(&["--terminal", "foot"]), None);
        assert_eq!(p(&["--panel", "--background"]), Some(Ask::Background));
        assert_eq!(
            p(&["--bridge", "--lang", "it"]),
            Some(Ask::Bridge(Some("it".into())))
        );
        assert_eq!(p(&["--page"]), None);
        assert_eq!(p(&["--nope"]), None);
    }
}
