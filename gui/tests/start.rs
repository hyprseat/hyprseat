//! `hyprseat-app` starting the interface: Quickshell runs `hyprctl` by name, so it must find the one
//! Hyprseat's compositor brings where no other is installed.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn quickshell_finds_hyprseats_own_hyprctl_last() {
    let dir = std::env::temp_dir().join(format!("hyprseat-start-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("path")).unwrap();
    // in Quickshell's place: no interface answers yet, and what it is started with is kept
    let qs = dir.join("path/qs");
    let said = dir.join("said");
    let body = format!(
        "#!/bin/sh\ncase \"$*\" in *' ipc '*) exit 1 ;; esac\necho \"$PATH\" >{}\n",
        said.display()
    );
    fs::write(&qs, body).unwrap();
    fs::set_permissions(&qs, fs::Permissions::from_mode(0o755)).unwrap();
    let app = fs::canonicalize(env!("CARGO_BIN_EXE_hyprseat-app")).unwrap();
    let ours = app.parent().unwrap().display();
    let path = dir.join("path").display().to_string();
    let given = |path: &str| {
        let out = Command::new(&app)
            .arg("--background")
            .env_clear()
            .env("HOME", &dir)
            .env("HYPRSEAT_SHELL", &dir)
            .env("PATH", path)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        fs::read_to_string(&said).unwrap().trim().to_string()
    };
    assert_eq!(given(&path), format!("{path}:{ours}"));
    // at a seat it is there already, first: once is enough
    let seat = format!("{ours}:{path}");
    assert_eq!(given(&seat), seat);
    fs::remove_dir_all(&dir).unwrap();
}
