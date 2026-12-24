use hyprseatd::input::Host;
use hyprseatd::outputs::{self, Monitor};
use std::fs;
use std::path::{Path, PathBuf};

struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hyprseat-outputs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sys/class/drm")).unwrap();
        Fixture { root }
    }

    fn host(&self) -> Host {
        Host {
            sys: self.root.join("sys"),
            dev: self.root.join("dev"),
            proc_: self.root.join("proc"),
            udev_data: self.root.join("udev"),
            rules_dir: self.root.join("rules"),
            udevadm: None,
            allow_ports: Vec::new(),
            broker: None,
            halves: Default::default(),
        }
    }

    fn connector(&self, file: &str, status: &str, enabled: &str, modes: &str, edid: &[u8]) {
        let d = self.root.join("sys/class/drm").join(file);
        fs::create_dir_all(&d).unwrap();
        let w = |f: &str, b: &[u8]| fs::write(d.join(f), b).unwrap();
        w("status", format!("{status}\n").as_bytes());
        w("enabled", format!("{enabled}\n").as_bytes());
        w("modes", modes.as_bytes());
        w("edid", edid);
    }
}

/// A base EDID block naming its maker and model.
fn edid(maker: &str, model: &str) -> Vec<u8> {
    let mut e = vec![0u8; 128];
    e[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    let b = maker.as_bytes();
    let id = ((b[0] - b'@') as u16) << 10 | ((b[1] - b'@') as u16) << 5 | (b[2] - b'@') as u16;
    e[8..10].copy_from_slice(&id.to_be_bytes());
    e[54] = 1; // a timing descriptor first
    let d = 72;
    e[d + 3] = 0xfc;
    let mut text = model.as_bytes().to_vec();
    text.push(b'\n');
    text.resize(13, b' ');
    e[d + 5..d + 18].copy_from_slice(&text);
    e
}

#[test]
fn connectors_monitors_and_modes() {
    let f = Fixture::new("list");
    f.connector(
        "card1-HDMI-A-1",
        "connected",
        "enabled",
        "3840x2160\n1920x1080\n",
        &edid("SAM", "SAMSUNG"),
    );
    f.connector("card1-DP-1", "disconnected", "disabled", "", &[]);
    f.connector(
        "card1-DP-2",
        "connected",
        "disabled",
        "1920x1080\n",
        &edid("DEL", "DELL P2419H"),
    );
    // not connectors
    fs::create_dir_all(f.root.join("sys/class/drm/card1")).unwrap();
    fs::create_dir_all(f.root.join("sys/class/drm/renderD128")).unwrap();
    fs::write(f.root.join("sys/class/drm/version"), "drm 1.1.0").unwrap();

    let list = outputs::list(&f.host());
    let names: Vec<&str> = list.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["DP-1", "DP-2", "HDMI-A-1"]);

    let tv = &list[2];
    assert!(tv.connected && tv.enabled);
    assert_eq!(tv.card, "card1");
    assert_eq!(tv.mode.as_deref(), Some("3840x2160"));
    assert_eq!(
        tv.monitor,
        Some(Monitor {
            maker: "SAM".into(),
            model: "SAMSUNG".into(),
            serial: String::new(),
            size_mm: None,
        })
    );

    let off = &list[1];
    assert!(off.connected && !off.enabled);
    assert_eq!(
        off.monitor.as_ref().map(|m| m.model.as_str()),
        Some("DELL P2419H")
    );

    let empty = &list[0];
    assert!(!empty.connected);
    assert_eq!(empty.monitor, None);
    assert_eq!(empty.mode, None);
}

#[test]
fn no_drm_at_all() {
    let f = Fixture::new("none");
    fs::remove_dir_all(f.root.join("sys/class/drm")).unwrap();
    assert!(outputs::list(&f.host()).is_empty());
}

/// The computer's own connectors, printed: `cargo test --test outputs -- --ignored --nocapture`.
#[test]
#[ignore]
fn this_computer() {
    let host = Host {
        sys: Path::new("/sys").into(),
        dev: Path::new("/dev").into(),
        proc_: Path::new("/proc").into(),
        udev_data: Path::new("/run/udev/data").into(),
        rules_dir: Path::new("/run/udev/rules.d").into(),
        udevadm: None,
        allow_ports: Vec::new(),
        broker: None,
        halves: Default::default(),
    };
    for c in outputs::list(&host) {
        println!("{c:?}");
    }
}
