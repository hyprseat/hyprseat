//! The login screen's drop-in: written, recognized and removed as Hyprseat's, and nothing else
//! touched.

use std::fs;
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

fn screen(d: &std::path::Path) -> LoginScreen {
    let compositor = d.join("hyprseat-login-compositor");
    fs::write(&compositor, "#!/bin/sh\n").unwrap();
    LoginScreen {
        dropin: d.join("sddm.conf.d/hyprseat.conf"),
        user: "sddm".into(),
        compositor,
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
