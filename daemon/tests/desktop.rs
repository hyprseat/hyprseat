//! Your compositor's `hyprctl`, as Hyprseat's programs find it: the one asked for, else PATH's,
//! else the one beside them. Hyprseat's compositor brings its own, and a computer without the
//! stock Hyprland has no other.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One test at a time: a program one of them starts has, for a moment, the files the other is
/// writing, and one that is being written does not run ("Text file busy").
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn program(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn hyprctl_is_the_one_beside_the_program_where_path_has_none() {
    let _alone = alone();
    let dir = std::env::temp_dir().join(format!("hyprseat-hyprctl-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("empty")).unwrap();
    let hyprseat = dir.join("bin/hyprseat");
    fs::create_dir_all(dir.join("bin")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_hyprseat"), &hyprseat).unwrap();
    // `sign-out` is one call of hyprctl: which one says so
    let used = |path: &str, asked: Option<&str>| {
        let said = dir.join("said");
        let _ = fs::remove_file(&said);
        let mut c = Command::new(&hyprseat);
        c.arg("sign-out").env_clear().env("PATH", dir.join(path));
        if let Some(a) = asked {
            c.env("HYPRSEAT_HYPRCTL", dir.join(a));
        }
        let out = c.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        fs::read_to_string(said).unwrap().trim().to_string()
    };
    for place in ["bin", "path", "asked"] {
        let say = format!("echo {place} >{}/said; echo ok", dir.display());
        program(&dir.join(place).join("hyprctl"), &say);
    }
    assert_eq!(used("empty", None), "bin");
    assert_eq!(used("path", None), "path");
    assert_eq!(used("path", Some("asked/hyprctl")), "asked");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_screen_that_is_off_is_a_seat_s_all_the_same() {
    use hyprseatd::desktop;
    let _alone = alone();
    let dir = std::env::temp_dir().join(format!("hyprseat-lend-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    // what the compositor is asked, and what it refuses
    let hyprctl = dir.join("hyprctl");
    program(
        &hyprctl,
        &format!(
            r#"cd {}
            case "$*" in
                "-j monitors all") cat monitors ;;
                "-j workspaces") echo "[]" ;;
                eval*) echo "$2" >> asked; case "$2" in *"$(cat refused)"*) echo "error: no" ;; *) echo ok ;; esac ;;
            esac"#,
            dir.display()
        ),
    );
    // (nothing else here reads them: the other test's programs have their own)
    std::env::set_var("HYPRSEAT_HYPRCTL", &hyprctl);
    std::env::set_var("XDG_STATE_HOME", &dir);
    let set = |file: &str, text: &str| fs::write(dir.join(file), text).unwrap();
    let asked = || {
        let said = fs::read_to_string(dir.join("asked")).unwrap_or_default();
        let _ = fs::remove_file(dir.join("asked"));
        said.lines().map(str::to_string).collect::<Vec<_>>()
    };
    set("refused", "nothing");
    set(
        "monitors",
        r#"[{"name":"eDP-1","width":1920,"height":1080},{"name":"HDMI-A-1","x":1920,"width":1920,"height":1080}]"#,
    );
    // one screen stays with whoever is there: refused before any of them goes
    let refused = |outputs: &[&str]| {
        let outputs: Vec<String> = outputs.iter().map(|o| o.to_string()).collect();
        let why = desktop::lend_for_seat(&outputs).unwrap_err();
        assert_eq!(asked(), [""; 0], "{why}");
        why
    };
    let why = refused(&["eDP-1", "HDMI-A-1", "DP-1"]);
    assert_eq!(
        why,
        "eDP-1, HDMI-A-1 are all the screens of this session: one stays"
    );
    let both = fs::read_to_string(dir.join("monitors")).unwrap();
    set(
        "monitors",
        r#"[{"name":"eDP-1","width":1920,"height":1080},{"name":"HDMI-A-1","disabled":true}]"#,
    );
    let why = refused(&["DP-1", "eDP-1"]);
    assert_eq!(why, "eDP-1 is the only screen of this session: it stays");
    set("monitors", &both);
    // the desktop knows nothing of DP-1: it is off. It would take it as it comes on
    desktop::lend_for_seat(&["DP-1".into()]).unwrap();
    let lent = r#"hl.monitor({ inherit = true, output = "DP-1", leasable = true })"#;
    assert_eq!(asked(), [lent]);
    // and does again, if the other screen of the seat cannot be lent
    set("refused", r#"output = "HDMI-A-1", leasable = true"#);
    desktop::lend_for_seat(&["DP-1".into(), "HDMI-A-1".into()]).unwrap_err();
    let back = r#"hl.monitor({ inherit = true, output = "DP-1", leasable = false })"#;
    let said = asked();
    assert_eq!(
        (said.first(), said.last()),
        (Some(&lent.into()), Some(&back.into()))
    );
    // or if it is taken back: before it comes on, or after, where the configuration has it
    set("refused", "nothing");
    desktop::reclaim("DP-1").unwrap();
    assert_eq!(asked(), [back]);
    set(
        "monitors",
        r#"[{"name":"eDP-1","width":1920,"height":1080},{"name":"DP-1","disabled":true}]"#,
    );
    desktop::reclaim("DP-1").unwrap();
    assert_eq!(
        asked().last().map(String::as_str),
        Some(
            r#"hl.monitor({ inherit = true, output = "DP-1", leasable = false, disabled = false })"#
        )
    );
    fs::remove_dir_all(&dir).unwrap();
}
