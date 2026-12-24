//! `hyprseat doctor`, against a service of the test's own: what it says of the service, and what it
//! tells an admin to do.

use hyprseatd::{api, unix};
use std::process::Command;
use std::time::Duration;

/// What `doctor` prints, and whether it finds everything in order, when `hello` answers `hello`.
/// Its other checks look at this computer: only what `hello` decides is looked at here.
fn doctor(name: &str, hello: serde_json::Value) -> (String, bool) {
    let dir = std::env::temp_dir().join(format!("hyprseat-doctor-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("socket");
    let service = unix::listen(&socket, 0o600).unwrap();
    std::thread::spawn(move || {
        while let Ok(c) = unix::accept(&service) {
            let Ok(d) = unix::recv(&c, api::MAX_MESSAGE, Some(Duration::from_secs(10))) else {
                continue;
            };
            let request: serde_json::Value = serde_json::from_slice(&d.data).unwrap();
            let answer = if request["op"] == "hello" {
                hello.clone()
            } else {
                serde_json::json!({"ok": false, "error": {"kind": "refused", "message": "a test's"}})
            };
            unix::send(&c, answer.to_string().as_bytes(), &[]).unwrap();
        }
    });
    let out = Command::new(env!("CARGO_BIN_EXE_hyprseat"))
        .arg("--socket")
        .arg(&socket)
        .arg("doctor")
        // no desktop: nothing of whoever runs the tests is asked
        .env_clear()
        .env("PATH", "/usr/bin")
        .env("HOME", &dir)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    (String::from_utf8(out.stdout).unwrap(), out.status.success())
}

fn line<'a>(out: &'a str, about: &str) -> Option<&'a str> {
    out.lines().find(|l| l.contains(about))
}

#[test]
fn what_keeps_seat_users_off_the_computer_must_be_in_place() {
    let hello = |files: Option<Vec<&str>>| {
        let mut h =
            serde_json::json!({"ok": true, "version": 1, "daemon": "1.0.0", "provider": true});
        if let Some(f) = files {
            h["unprotected"] = f.into();
        }
        h
    };
    let bus = "/etc/dbus-1/system.d/hyprseat.conf";
    let (out, good) = doctor("missing", hello(Some(vec![bus])));
    let l = line(&out, bus).unwrap_or_else(|| panic!("{out}"));
    assert!(
        l.starts_with("FAIL") && l.contains("journalctl -u hyprseatd"),
        "{l}"
    );
    assert!(!good);
    let (out, _) = doctor("there", hello(Some(vec![])));
    let l = line(&out, "seat users are kept off").unwrap_or_else(|| panic!("{out}"));
    assert!(l.starts_with("ok"), "{l}");
    // a service of before says nothing of them: neither does doctor
    let (out, _) = doctor("older", hello(None));
    assert_eq!(line(&out, "kept off"), None, "{out}");
}

#[test]
fn a_restart_of_the_service_keeps_the_seats_since_the_beta() {
    let hello = |v: &str| serde_json::json!({"ok": true, "version": 1, "daemon": v, "provider": true, "updated": true});
    let (out, _) = doctor("beta", hello("1.0.0-beta.1"));
    let l = line(&out, "was updated").unwrap_or_else(|| panic!("{out}"));
    assert!(l.contains("sudo systemctl restart hyprseatd"), "{l}");
    assert!(l.contains("the seats keep running"), "{l}");
    assert!(!l.contains("when no seat runs"), "{l}");
    // the service that stops is the one that runs: one of before cannot hand its seats over
    let (out, _) = doctor("alpha", hello("0.3.3-alpha"));
    let l = line(&out, "was updated").unwrap_or_else(|| panic!("{out}"));
    assert!(l.contains("when no seat runs"), "{l}");
    assert!(!l.contains("keep running"), "{l}");
}

#[test]
fn nobody_is_sent_to_a_script_the_packages_do_not_have() {
    let (out, _) = doctor("words", serde_json::json!({"ok": true, "version": 1}));
    assert!(!out.contains("scripts/"), "{out}");
}
