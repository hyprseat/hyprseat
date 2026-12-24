//! What Hyprseat wrote for the whole computer can be there and do nothing: the bus policy that the
//! system bus refused to read, the login screen's drop-in where SDDM is not the display manager.
//! `hyprseat` says so. Asked of the service itself, which runs here without root, with files of the
//! test's own and a `busctl` that stands for the system bus.

use hyprseatd::greeter::LoginScreen;
use hyprseatd::policy::Policy;
use hyprseatd::seat::User;
use hyprseatd::{server, unix};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

fn login_screen(dir: &Path) -> LoginScreen {
    LoginScreen {
        dropin: dir.join("sddm.conf.d/hyprseat.conf"),
        user: "sddm".into(),
        compositor: dir.join("hyprseat-login-compositor"),
        manager: dir.join("display-manager.service"),
    }
}

struct Service {
    dir: PathBuf,
    stop: std::io::PipeWriter,
    serving: std::thread::JoinHandle<()>,
}

impl Service {
    fn start(dir: &Path, admins: &[String], users: &[&str]) -> Service {
        let mut cfg = server::default_config();
        cfg.run_dir = dir.join("run");
        cfg.polkit_rules = Some(dir.join("hyprseat.rules"));
        cfg.bus_policy = Some(dir.join("hyprseat.conf"));
        cfg.login_screen = Some(login_screen(dir));
        (cfg.setups, cfg.memory, cfg.panel) = (None, None, None);
        let policy = Policy {
            admins: admins.to_vec(),
            users: users.iter().map(|u| u.to_string()).collect(),
            ..Default::default()
        };
        let service = server::Daemon::new(cfg, policy, None);
        service.sync_polkit();
        let listener = unix::listen(&dir.join("socket"), 0o600).unwrap();
        let (quit, stop) = std::io::pipe().unwrap();
        Service {
            dir: dir.into(),
            stop,
            serving: std::thread::spawn(move || service.serve(listener, &quit.into())),
        }
    }

    /// What `hyprseat <command>` prints.
    fn hyprseat(&self, command: &str) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_hyprseat"))
            .arg("--socket")
            .arg(self.dir.join("socket"))
            .arg(command)
            // no desktop: nothing of whoever runs the tests is asked
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("HOME", &self.dir)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    }

    /// The line of `hyprseat doctor` about `what`, if it has one.
    fn doctor(&self, what: &str) -> Option<String> {
        let said = self.hyprseat("doctor");
        said.lines().find(|l| l.contains(what)).map(String::from)
    }

    fn stop(self) {
        drop(self.stop);
        self.serving.join().unwrap();
    }
}

/// One test: it changes this process's PATH.
#[test]
fn what_is_written_and_does_nothing_is_said() {
    let dir = std::env::temp_dir().join(format!("hyprseat-hello-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bin")).unwrap();
    let busctl = dir.join("bin/busctl");
    fs::write(
        &busctl,
        "#!/bin/sh\n\
         [ ! -e \"$0.refuses\" ] || { echo 'Call failed: Config invalid. Reload ignored.' >&2; exit 1; }\n",
    )
    .unwrap();
    fs::set_permissions(&busctl, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    std::env::set_var("PATH", format!("{}:{path}", dir.join("bin").display()));
    let policy = dir.join("hyprseat.conf").display().to_string();

    // a file of another package's is not well formed: dbus-broker reads none again. The policy is
    // there from the first start on, and holds for nobody
    let refuses = dir.join("bin/busctl.refuses");
    fs::write(&refuses, "").unwrap();
    for start in ["first", "second"] {
        let s = Service::start(&dir, &[], &["bob"]);
        let l = s.doctor("kept off").unwrap();
        assert!(l.starts_with("FAIL"), "{start} start: {l}");
        assert!(l.contains(&policy), "{start} start: {l}");
        s.stop();
    }
    // it is put right: the next start has the bus read it
    fs::remove_file(&refuses).unwrap();
    let s = Service::start(&dir, &[], &["bob"]);
    let l = s.doctor("kept off").unwrap();
    assert!(l.starts_with("ok"), "{l}");
    s.stop();
    // put right while the service runs: an admin's doctor finds it so, without a restart
    // SAFETY: no arguments, no pointers, never fails
    let me = User::name_of(unsafe { libc::getuid() }).unwrap();
    fs::write(&refuses, "").unwrap();
    let s = Service::start(&dir, &[me], &["bob", "carol"]);
    let l = s.doctor("kept off").unwrap();
    assert!(l.starts_with("FAIL"), "{l}");
    fs::remove_file(&refuses).unwrap();
    let l = s.doctor("kept off").unwrap();
    assert!(l.starts_with("ok"), "{l}");

    // the login screen is SDDM's own, then Hyprseat's: nothing to say of the display manager
    let ls = login_screen(&dir);
    assert!(s.hyprseat("login-screen").starts_with("off"));
    fs::write(&ls.compositor, "").unwrap();
    symlink("/usr/lib/systemd/system/sddm.service", &ls.manager).unwrap();
    ls.write().unwrap();
    assert!(s.hyprseat("login-screen").starts_with("on: "));
    assert_eq!(s.doctor("display manager"), None);
    // another display manager came: the drop-in is there and nothing reads it
    fs::remove_file(&ls.manager).unwrap();
    symlink("/usr/lib/systemd/system/gdm.service", &ls.manager).unwrap();
    let l = s.doctor("display manager").unwrap();
    assert!(l.starts_with("warn"), "{l}");
    for said in [s.hyprseat("login-screen"), l] {
        assert!(said.contains("on, but it lends nothing"), "{said}");
        assert!(said.contains("systemctl enable --force sddm"), "{said}");
    }
    // off, where nothing would read it anyway
    ls.remove().unwrap();
    assert!(s.hyprseat("login-screen").starts_with("off"));
    assert_eq!(s.doctor("display manager"), None);
    s.stop();
    fs::remove_dir_all(&dir).unwrap();
}
