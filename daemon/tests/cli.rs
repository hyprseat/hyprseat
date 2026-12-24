//! hyprseat(1)'s words, against a stand-in for the service that writes down what it is asked: options
//! count wherever they are, and an argument a command does not know stops it before it does anything.

use hyprseatd::{api, unix};
use serde_json::{json, Value};
use std::os::fd::OwnedFd;
use std::os::unix::fs::chown;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The service: it says yes to everything, and that a setup stops two seats, one with anna in it. It
/// asks whoever provides for a screen, and writes down the answer.
struct Service {
    dir: PathBuf,
    asked: Arc<Mutex<Vec<Value>>>,
}

/// Who runs the command where the tests are root's (CI's container): root has no desktop, and `doctor`
/// tells it other things.
fn somebody() -> Option<u32> {
    // SAFETY: plain query.
    (unsafe { libc::getuid() } == 0).then_some(4242)
}

impl Service {
    fn new(name: &str) -> Service {
        let dir = std::env::temp_dir().join(format!("hyprseat-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        chown(&dir, somebody(), somebody()).unwrap();
        let listener = unix::listen(&dir.join("socket"), 0o666).unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let book = asked.clone();
        std::thread::spawn(move || {
            while let Ok(c) = unix::accept(&listener) {
                let Ok(d) = unix::recv(&c, api::MAX_MESSAGE, Some(Duration::from_secs(10))) else {
                    continue;
                };
                if let Ok(mut r) = serde_json::from_slice::<Value>(&d.data) {
                    let mut yes = json!({"ok": true});
                    if r["plan"] == true {
                        let tv = json!({"seat": "tv", "user": "anna", "again": false});
                        yes["stops"] = json!([tv, {"seat": "desk", "again": true}]);
                    }
                    if r["op"] == "hello" {
                        yes["provider"] = true.into();
                    }
                    let provides = r["op"] == "provide";
                    r.as_object_mut().unwrap().remove("v");
                    book.lock().unwrap().push(r);
                    let _ = unix::send(&c, yes.to_string().as_bytes(), &[]);
                    if provides {
                        let lease = json!({"lease": ["DP-1"], "seat": "tv"}).to_string();
                        let _ = unix::send(&c, lease.as_bytes(), &[]);
                        let wait = Some(Duration::from_secs(10));
                        let said = unix::recv(&c, api::MAX_MESSAGE, wait).unwrap();
                        let said = serde_json::from_slice(&said.data).unwrap();
                        book.lock().unwrap().push(said);
                    }
                }
            }
        });
        Service { dir, asked }
    }

    /// Runs `hyprseat <line>`: how it ended, and what it asked meanwhile. It is far from the desktop
    /// of whoever runs the tests: no compositor, no hyprlock or loginctl to lock or end it with.
    fn hyprseat(&self, line: &str) -> (Output, Vec<Value>) {
        self.hyprseat_in(line, None)
    }

    /// As `hyprseat`, by a program of logind's session `session`.
    fn hyprseat_in(&self, line: &str, session: Option<&str>) -> (Output, Vec<Value>) {
        self.asked.lock().unwrap().clear();
        let mut hyprseat = Command::new(env!("CARGO_BIN_EXE_hyprseat"));
        if let Some(id) = somebody() {
            hyprseat.uid(id).gid(id);
        }
        let out = hyprseat
            .arg("--socket")
            .arg(self.dir.join("socket"))
            .args(line.split_whitespace())
            .env_clear()
            .env("PATH", self.dir.join("nothing"))
            .env("HYPRSEAT_HYPRCTL", self.dir.join("nothing/hyprctl"))
            .env("WAYLAND_DISPLAY", self.dir.join("wayland"))
            .env("HOME", &self.dir)
            .envs(session.map(|id| ("XDG_SESSION_ID", id)))
            .current_dir(&self.dir)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let asked = self.asked.lock().unwrap().clone();
        (out, asked)
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Every command, with all the arguments it can have (`share` takes any number of seats).
const WHOLE: &[&str] = &[
    "status",
    "devices",
    "outputs",
    "identify --seconds 1",
    "notices",
    "show DP-1 --seconds 1",
    "lend DP-1",
    "reclaim DP-1",
    "start tv --output DP-1 --device 3-7 --user anna",
    "stop tv",
    "lock",
    "sign-out",
    "assign 3-7 tv",
    "unassign 3-7",
    "share",
    "unshare 3-7",
    "media",
    "eject 3-7",
    "mount 3-7",
    "unlock 3-7 sda1",
    "format 3-7 --yes",
    "audio DP-1 tv",
    "setups",
    "setup save evening --seat tv",
    "setup edit evening --no-audio",
    "setup apply evening",
    "setup delete evening",
    "settings notices on",
    "colour tv 3",
    "layout tv DP-1 --forget",
    "keyboard tv it intl",
    "watch",
    "provide",
    "policy add user anna",
    "login-screen on",
    "recover",
    "doctor --json",
    "report report.txt",
    "pieces --conf",
    "help stop",
    "on-main-seat",
    "version",
];

#[test]
fn an_argument_a_command_does_not_know_stops_it() {
    let service = Service::new("unknown");
    let (help, _) = service.hyprseat("help");
    let help = String::from_utf8(help.stdout).unwrap();
    let commands: Vec<&str> = help
        .lines()
        .filter_map(|l| l.strip_prefix("  "))
        .filter(|l| !l.starts_with(' '))
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert!(commands.len() > 30, "{commands:?}");
    for c in &commands {
        let known = WHOLE.iter().any(|w| w.split(' ').next() == Some(c));
        assert!(known, "{c} is not among those tried here");
    }
    let mut wrong = Vec::new();
    for whole in WHOLE {
        let command = whole.split(' ').next().unwrap();
        let mut tries = vec![format!("{whole} --surplus"), format!("{whole} surplus")];
        if command == "share" {
            tries = vec!["share 3-7 tv --surplus".into()];
        }
        for line in tries {
            let given = line.rsplit(' ').next().unwrap();
            let (out, asked) = service.hyprseat(&line);
            let said = String::from_utf8(out.stderr).unwrap();
            // what `layout` changes, it looks at first
            let changes = asked
                .iter()
                .any(|r| *r != json!({"op": "layout", "seat": "tv"}));
            if out.status.success()
                || changes
                || !out.stdout.is_empty()
                || !said.contains(&format!("unknown argument {given}\n"))
                || !said.contains(&format!("usage: hyprseat {command}"))
            {
                wrong.push(format!("{line}: {}, asked {asked:?}: {said}", out.status));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_options_of_stop_and_eject_count_in_any_place() {
    let service = Service::new("options");
    let stop = json!({"op": "stop", "seat": "tv", "grace": 120});
    let theirs = json!({"op": "eject", "device": "3-7", "user": "anna", "wait": true});
    let forced = json!({"op": "eject", "device": "3-7", "force": true});
    for (line, want) in [
        ("stop tv", json!({"op": "stop", "seat": "tv"})),
        ("stop --grace 120 tv", stop.clone()),
        ("stop tv --grace 120", stop),
        ("eject --user anna --wait 3-7", theirs.clone()),
        ("eject 3-7 --user anna --wait", theirs.clone()),
        ("eject --wait 3-7 --user anna", theirs),
        ("eject 3-7 --force", forced),
    ] {
        let (out, asked) = service.hyprseat(line);
        assert!(out.status.success(), "{line}: {out:?}");
        assert_eq!(asked, [want], "{line}");
    }
    // an option left without its value, or with a wrong one, stops nothing
    for line in [
        "stop",
        "stop --grace 120",
        "stop tv --grace",
        "stop tv --grace soon",
        "eject",
        "eject 3-7 --user",
        "eject 3-7 --wait",
    ] {
        let (out, asked) = service.hyprseat(line);
        assert!(!out.status.success(), "{line}: {out:?}");
        assert!(asked.is_empty(), "{line}: {asked:?}");
    }
}

#[test]
fn applying_a_setup_says_first_which_seats_stop() {
    let service = Service::new("setup");
    let plan = |grace: Option<u32>| {
        let mut r = json!({"op": "setup-apply", "name": "evening", "plan": true});
        if let Some(g) = grace {
            r["grace"] = g.into();
        }
        r
    };
    let apply = |grace: Option<u32>| {
        let mut r = plan(grace);
        r.as_object_mut().unwrap().remove("plan");
        r
    };
    for (line, grace) in [
        ("setup apply evening", None),
        ("setup apply --grace 20 evening", Some(20)),
        ("setup apply evening --grace 20", Some(20)),
    ] {
        let (out, asked) = service.hyprseat(line);
        assert!(out.status.success(), "{line}: {out:?}");
        assert_eq!(asked, [plan(grace), apply(grace)], "{line}");
        let said = format!(
            "seat tv stops: anna has {} s to save\nseat desk starts again\nsetup evening applied\n",
            grace.unwrap_or(60)
        );
        assert_eq!(String::from_utf8(out.stdout).unwrap(), said, "{line}");
    }
    let (out, asked) = service.hyprseat("setup delete evening --grace 20");
    assert!(!out.status.success() && asked.is_empty(), "{out:?}");
}

/// Puts `script` where the command looks for the program `name`. Written by another process: a child
/// that another test starts meanwhile would have ours open, and it could not be run.
fn program(service: &Service, name: &str, script: &str) {
    let bin = service.dir.join("nothing");
    std::fs::create_dir_all(&bin).unwrap();
    let written = Command::new("/bin/sh")
        .args([
            "-c",
            "printf '#!/bin/sh\\n%s\\n' \"$1\" >\"$0\" && chmod 755 \"$0\"",
        ])
        .arg(bin.join(name))
        .arg(script)
        .status();
    assert!(written.unwrap().success());
}

/// A desktop whose compositor answers every question with `answer`.
fn desktop(service: &Service, answer: &str) -> OwnedFd {
    program(service, "hyprctl", &format!("echo '{answer}'"));
    unix::listen_stream(&service.dir.join("wayland"), 0o666).unwrap()
}

/// What a person runs with their desktop (`on-main-seat`, for the user services) is not for a seat,
/// nor for a login screen: SDDM's is on seat0, as the desktop is.
#[test]
fn what_goes_with_a_desktop_stays_off_the_seats_and_the_login_screen() {
    let service = Service::new("main-seat");
    for (sessions, is_a_desktop) in [
        (&[("seat0", "user"), ("", "manager")][..], true),
        // a program over ssh is of no seat, and the desktop is there all the same
        (&[("", "user"), ("seat0", "user")], true),
        (&[("", "user"), ("", "manager")], false),
        (&[("seat0", "greeter"), ("", "manager-early")], false),
        (&[("", "greeter")], false),
        // logind cannot tell
        (&[("", "manager")], true),
        (&[], true),
    ] {
        let (mut all, mut each) = (String::new(), String::new());
        for (i, (seat, class)) in sessions.iter().enumerate() {
            all += &format!(" c{i}");
            each += &format!("'show-session c{i} '*) echo Seat={seat}; echo Class={class} ;;\n");
        }
        program(
            &service,
            "loginctl",
            &format!("case $* in\nshow-user*) echo{all} ;;\n{each}*) exit 1 ;;\nesac"),
        );
        let (out, _) = service.hyprseat("on-main-seat");
        assert_eq!(out.status.success(), is_a_desktop, "{sessions:?}: {out:?}");
        // from the session itself
        for (i, (seat, class)) in sessions.iter().enumerate() {
            if class.starts_with("manager") {
                continue;
            }
            let (out, _) = service.hyprseat_in("on-main-seat", Some(&format!("c{i}")));
            let theirs = (*seat, *class) == ("seat0", "user");
            assert_eq!(out.status.success(), theirs, "{seat} {class}: {out:?}");
        }
    }
}

#[test]
fn a_session_that_cannot_lend_its_screens_says_so() {
    let service = Service::new("lend");
    let why = "pick Hyprland (Hyprseat) at the login screen";
    let line = |out: Output| {
        let out = String::from_utf8(out.stdout).unwrap();
        let line = out
            .lines()
            .find(|l| l.contains("this session"))
            .unwrap_or(&out);
        line.to_string()
    };

    // the stock Hyprland, asked what only Hyprseat's knows
    let _session = desktop(&service, "unknown request");
    let l = line(service.hyprseat("doctor").0);
    assert!(l.starts_with("FAIL") && l.contains(why), "{l}");
    let (out, asked) = service.hyprseat("provide");
    // once in the journal, and again to whoever starts a seat
    let said = String::from_utf8(out.stderr).unwrap();
    assert_eq!(said.matches(why).count(), 2, "{said}");
    assert!(!said.contains("providing"), "{said}");
    let refused = asked[1]["error"]["message"].as_str().unwrap();
    assert!(refused.contains(why), "{asked:?}");
    // and to whoever lends one by hand
    let (out, _) = service.hyprseat("lend DP-1");
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(!out.status.success() && said.contains(why), "{said}");

    // Hyprseat's; and one that does not answer has not said no
    for answer in ["[]", ""] {
        let _session = desktop(&service, answer);
        let l = line(service.hyprseat("doctor").0);
        assert!(l.starts_with("ok"), "{answer:?}: {l}");
        let (out, _) = service.hyprseat("provide");
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(
            said.contains("providing") && !said.contains(why),
            "{answer:?}: {said}"
        );
    }
}
