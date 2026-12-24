//! The login screen's drop-in: written, recognized and removed as Hyprseat's, and nothing else
//! touched.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use hyprseatd::greeter::LoginScreen;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "hyprseat-login-screen-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// A computer whose display manager is SDDM, as `systemctl enable sddm` leaves it.
fn screen(d: &std::path::Path) -> LoginScreen {
    let compositor = d.join("hyprseat-login-compositor");
    fs::write(&compositor, "#!/bin/sh\n").unwrap();
    let manager = d.join("display-manager.service");
    symlink("/usr/lib/systemd/system/sddm.service", &manager).unwrap();
    LoginScreen {
        dropin: d.join("sddm.conf.d/hyprseat.conf"),
        user: "sddm".into(),
        compositor,
        manager,
    }
}

#[test]
fn on_and_off_again() {
    let d = scratch("onoff");
    let l = screen(&d);
    assert!(!l.is_on());
    l.write().unwrap();
    assert!(l.is_on());
    let text = fs::read_to_string(&l.dropin).unwrap();
    assert!(text.contains("DisplayServer=wayland"));
    assert!(text.contains(&format!("CompositorCommand={}", l.compositor.display())));
    // twice is the same
    l.write().unwrap();
    l.remove().unwrap();
    assert!(!l.dropin.exists());
    // nothing there: nothing to do
    l.remove().unwrap();
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_file_of_someone_else_is_left_alone() {
    let d = scratch("foreign");
    let l = screen(&d);
    fs::create_dir_all(l.dropin.parent().unwrap()).unwrap();
    fs::write(&l.dropin, "[General]\nDisplayServer=x11\n").unwrap();
    assert!(!l.is_on());
    assert!(l.write().unwrap_err().contains("left alone"));
    assert!(l.remove().unwrap_err().contains("left alone"));
    assert_eq!(
        fs::read_to_string(&l.dropin).unwrap(),
        "[General]\nDisplayServer=x11\n"
    );
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn not_without_the_compositor() {
    let d = scratch("nocomp");
    let mut l = screen(&d);
    l.compositor = d.join("missing");
    assert!(l.write().unwrap_err().contains("install Hyprseat"));
    assert!(!l.dropin.exists());
    fs::remove_dir_all(&d).unwrap();
}

/// The drop-in as 1.0.0-beta.1 wrote it: an upgrade finds it on many computers.
const OF_THE_BETA: &str = "\
# Hyprseat: this computer's login screen runs on Hyprseat's compositor, which lends the seats
# their screens while nobody is signed in. Written by `hyprseat login-screen on` (or the app's
# Settings); `hyprseat login-screen off` removes it, and SDDM's own login screen is back the
# next time it starts. By hand, from a text console: remove this file.
[General]
DisplayServer=wayland

[Wayland]
CompositorCommand=";

#[test]
fn the_drop_in_of_another_version_is_hyprseats_too() {
    let d = scratch("beta");
    let l = screen(&d);
    let beta = format!("{OF_THE_BETA}{}\n", l.compositor.display());
    let put = |text: &str| {
        fs::create_dir_all(l.dropin.parent().unwrap()).unwrap();
        fs::write(&l.dropin, text).unwrap();
    };
    put(&beta);
    assert!(l.is_on(), "on before the upgrade, on after it");
    l.remove().unwrap();
    assert!(!l.dropin.exists());
    // turned on again, it says what this version says
    put(&beta);
    l.write().unwrap();
    assert_eq!(fs::read_to_string(&l.dropin).unwrap(), l.text());
    // whoever set something in it made it theirs
    put(&format!("{beta}GreeterEnvironment=A=b\n"));
    assert!(!l.is_on());
    assert!(l.remove().unwrap_err().contains("left alone"));
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn only_where_sddm_is_the_display_manager() {
    let d = scratch("manager");
    let l = screen(&d);
    // nothing else reads the drop-in: another manager's login screen, a text console
    for other in [Some("gdm.service"), Some("greetd.service"), None] {
        fs::remove_file(&l.manager).unwrap_or_default();
        if let Some(unit) = other {
            symlink(format!("/usr/lib/systemd/system/{unit}"), &l.manager).unwrap();
        }
        let e = l.write().unwrap_err();
        assert!(
            e.contains("systemctl enable --force sddm"),
            "{other:?}: {e}"
        );
        assert!(!l.dropin.exists(), "{other:?}");
    }
    symlink("/usr/lib/systemd/system/sddm.service", &l.manager).unwrap();
    l.write().unwrap();
    // off goes back whatever manages the login screen by then
    fs::remove_file(&l.manager).unwrap();
    assert!(l.is_on());
    l.remove().unwrap();
    assert!(!l.dropin.exists());
    fs::remove_dir_all(&d).unwrap();
}

/// Hyprland starts the user services that go with a desktop, unless it is told not to: at a login
/// screen they would be the greeter's account's.
#[test]
fn the_login_screen_starts_nothing_of_a_desktops() {
    let d = scratch("bare");
    // written by another process: a child that another test starts meanwhile would have ours open, and
    // it could not be run
    let written = std::process::Command::new("/bin/sh")
        .args(["-c", "cat >\"$0\" <<'EOF' && chmod 755 \"$0\"\n#!/bin/sh\n[ \"$1\" = --version ] || echo \"without: $HYPRLAND_NO_SD_TARGET, $*\"\nEOF"])
        .arg(d.join("Hyprland"))
        .status();
    assert!(written.unwrap().success());
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../packaging/sddm/hyprseat-login-compositor"
    );
    let out = std::process::Command::new("/bin/sh")
        .arg(script)
        .env("HYPRSEAT_BIN", &d)
        .env("XDG_RUNTIME_DIR", &d)
        .output()
        .unwrap();
    let conf = d.join("hyprseat-login.lua");
    let want = format!("without: 1, --config {}\n", conf.display());
    assert_eq!(String::from_utf8(out.stdout).unwrap(), want);
    fs::remove_dir_all(&d).unwrap();
}

/// The keyboard of the computer's login screen is the one SDDM's X11 one had, with the keys that
/// change layout: whoever has two may need the other to write their password.
#[test]
fn the_login_screen_keeps_the_keys_that_change_layout() {
    let d = scratch("keyboard");
    let conf = d.join("00-keyboard.conf");
    fs::write(
        &conf,
        "Section \"InputClass\"\n        Option \"XkbLayout\" \"ru,us\"\n        \
         Option \"XkbModel\" \"pc105\"\n        \
         Option \"XkbOptions\" \"grp:alt_shift_toggle,compose:ralt\"\nEndSection\n",
    )
    .unwrap();
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../packaging/sddm/hyprseat-login-compositor"
    );
    let out = std::process::Command::new("/bin/sh")
        .arg(script)
        .env("HYPRSEAT_CONFIG_ONLY", "1")
        .env("HYPRSEAT_XKB_CONF", &conf)
        .env("HYPRSEAT_BIN", d.join("none"))
        .env("XDG_RUNTIME_DIR", &d)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    for want in [
        "kb_layout = \"ru,us\"",
        "kb_model = \"pc105\"",
        "kb_options = \"grp:alt_shift_toggle,compose:ralt\"",
    ] {
        assert!(text.contains(want), "{want} in {text}");
    }
    fs::remove_dir_all(&d).unwrap();
}
