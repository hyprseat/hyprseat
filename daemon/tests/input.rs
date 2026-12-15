use hyprseatd::input::*;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hyprseat-input-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["sys/bus/usb/devices", "udev", "rules", "proc"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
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
        }
    }

    /// A USB device at `parent/port`, linked from /sys/bus/usb/devices.
    #[allow(clippy::too_many_arguments)]
    fn device(
        &self,
        parent: &str,
        port: &str,
        vid: &str,
        pid: &str,
        removable: &str,
        class: &str,
        usbfs: (u32, u32),
    ) -> PathBuf {
        let dir = self
            .root
            .join("sys/devices/pci0000:00/0000:00:14.0")
            .join(parent)
            .join(port);
        write(&dir.join("idVendor"), &format!("{vid}\n"));
        write(&dir.join("idProduct"), &format!("{pid}\n"));
        write(&dir.join("product"), "Test device\n");
        write(&dir.join("removable"), &format!("{removable}\n"));
        write(&dir.join("bDeviceClass"), &format!("{class}\n"));
        write(
            &dir.join("uevent"),
            &format!(
                "MAJOR={}\nMINOR={}\nDEVNAME=bus/usb/003/{:03}\nDEVTYPE=usb_device\n",
                usbfs.0,
                usbfs.1,
                usbfs.1 - 299
            ),
        );
        symlink(&dir, self.root.join("sys/bus/usb/devices").join(port)).unwrap();
        dir
    }

    fn class_node(&self, under: &Path, rel: &str, devname: &str, rdev: (u32, u32)) {
        write(
            &under.join(rel).join("uevent"),
            &format!("MAJOR={}\nMINOR={}\nDEVNAME={devname}\n", rdev.0, rdev.1),
        );
    }
}

fn sample(f: &Fixture) {
    // a removable mouse: evdev + legacy mouse + hidraw
    let m = f.device("usb3", "3-7", "1532", "0098", "removable", "00", (189, 300));
    f.class_node(
        &m,
        "3-7:1.0/0003:1532:0098.0001/input/input5/event26",
        "input/event26",
        (13, 90),
    );
    f.class_node(
        &m,
        "3-7:1.0/0003:1532:0098.0001/input/input5/mouse3",
        "input/mouse3",
        (13, 35),
    );
    f.class_node(
        &m,
        "3-7:1.0/0003:1532:0098.0001/hidraw/hidraw5",
        "hidraw5",
        (240, 5),
    );
    // a hardwired camera
    f.device("usb3", "3-11", "5986", "11ad", "fixed", "ef", (189, 301));
    // a hub with a keyboard behind it
    f.device("usb3", "3-1", "05e3", "0608", "removable", "09", (189, 302));
    f.device(
        "usb3/3-1",
        "3-1.2",
        "3938",
        "1150",
        "removable",
        "00",
        (189, 303),
    );
}

fn id(port: &str, v: &str, p: &str) -> UsbId {
    UsbId {
        port: port.into(),
        vendor: v.into(),
        product: p.into(),
    }
}

#[test]
fn lists_devices_but_not_hubs() {
    let f = Fixture::new("list");
    sample(&f);
    let devs = list(&f.host()).unwrap();
    let ports: Vec<_> = devs
        .iter()
        .map(|d| (d.id.port.as_str(), d.removable))
        .collect();
    assert_eq!(
        ports,
        [
            ("3-1.2", Removable::Removable),
            ("3-11", Removable::Fixed),
            ("3-7", Removable::Removable)
        ]
    );
}

#[test]
fn resolve_refuses_hardwired_wrong_and_malformed_devices() {
    let f = Fixture::new("resolve");
    sample(&f);
    let h = f.host();
    assert!(resolve(&h, &id("3-7", "1532", "0098")).is_ok());
    assert!(resolve(&h, &id("3-1.2", "3938", "1150")).is_ok());
    for bad in [
        id("3-11", "5986", "11ad"), // hardwired
        id("3-7", "3938", "1150"),  // another device on that port
        id("3-9", "1532", "0098"),  // nothing there
        id("3-7/../3-11", "1532", "0098"),
        id("3-7", "1532", "0098\n"),
        id("3-7", "153G", "0098"),
        id("usb3", "1d6b", "0002"),
    ] {
        assert!(
            matches!(resolve(&h, &bad), Err(Error::Refused(_))),
            "{bad:?} accepted"
        );
    }
}

#[test]
fn unknown_ports_need_roots_policy_fixed_ones_are_never_allowed() {
    let f = Fixture::new("unknown");
    f.device("usb5", "5-1", "1209", "5eee", "unknown", "00", (189, 400));
    let mut h = f.host();
    let gadget = id("5-1", "1209", "5eee");
    assert!(matches!(resolve(&h, &gadget), Err(Error::Refused(_))));
    h.allow_ports = vec!["5-1".into()];
    assert!(resolve(&h, &gadget).is_ok());

    sample(&f);
    h.allow_ports.push("3-11".into());
    assert!(matches!(
        resolve(&h, &id("3-11", "5986", "11ad")),
        Err(Error::Refused(_))
    ));
}

#[test]
fn finds_every_node_of_a_device() {
    let f = Fixture::new("nodes");
    sample(&f);
    let h = f.host();
    let d = resolve(&h, &id("3-7", "1532", "0098")).unwrap();
    let got: Vec<_> = nodes(&h, &d)
        .unwrap()
        .into_iter()
        .map(|n| {
            (
                n.kind,
                n.path.strip_prefix(&h.dev).unwrap().to_owned(),
                n.major,
                n.minor,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (NodeKind::Usbfs, PathBuf::from("bus/usb/003/001"), 189, 300),
            (NodeKind::Evdev, PathBuf::from("input/event26"), 13, 90),
            (NodeKind::Mouse, PathBuf::from("input/mouse3"), 13, 35),
            (NodeKind::Hidraw, PathBuf::from("hidraw5"), 240, 5),
        ]
    );
}

#[test]
fn a_hub_does_not_own_the_nodes_of_its_children() {
    let f = Fixture::new("hub");
    sample(&f);
    let h = f.host();
    assert!(list(&h).unwrap().iter().all(|d| d.id.port != "3-1"));
    let kbd = resolve(&h, &id("3-1.2", "3938", "1150")).unwrap();
    assert_eq!(nodes(&h, &kbd).unwrap().len(), 1); // its usbfs node only
}

#[test]
fn node_paths_cannot_escape_dev() {
    let f = Fixture::new("escape");
    let m = f.device("usb3", "3-7", "1532", "0098", "removable", "00", (189, 300));
    f.class_node(
        &m,
        "3-7:1.0/input/input5/event26",
        "../etc/shadow",
        (13, 90),
    );
    let h = f.host();
    let d = resolve(&h, &id("3-7", "1532", "0098")).unwrap();
    assert!(nodes(&h, &d)
        .unwrap()
        .iter()
        .all(|n| n.kind == NodeKind::Usbfs));
}

#[test]
fn reads_udev_records() {
    let f = Fixture::new("udev");
    write(
        &f.root.join("udev/c13:90"),
        "S:input/by-id/x\nE:ID_SEAT=seat-hyprseat-b\nE:ID_INPUT=1\nG:seat\nQ:power-switch\n",
    );
    let rec = udev_record(&f.host(), &node());
    assert_eq!(rec.props.get("ID_SEAT").unwrap(), "seat-hyprseat-b");
    assert_eq!(
        rec.current_tags,
        BTreeSet::from(["power-switch".to_string()])
    );
}

fn node() -> Node {
    Node {
        kind: NodeKind::Evdev,
        path: "/dev/input/event26".into(),
        major: 13,
        minor: 90,
    }
}

fn good() -> (NodeState, UdevRecord) {
    let st = NodeState {
        char_device: true,
        rdev: (13, 90),
        uid: 0,
        gid: 0,
        mode: 0o600,
        has_acl: false,
    };
    let mut rec = UdevRecord::default();
    rec.props.insert("ID_SEAT".into(), "seat-hyprseat-b".into());
    (st, rec)
}

type Mutation = Box<dyn Fn(&mut NodeState, &mut UdevRecord, &mut Vec<u32>)>;

#[test]
fn isolation_postcondition_accepts_only_a_root_only_node_of_the_seat() {
    let (st, rec) = good();
    assert!(judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[]).is_empty());

    let cases: Vec<(&str, Mutation)> = vec![
        (
            "not the character device",
            Box::new(|s, _, _| s.rdev = (13, 91)),
        ),
        (
            "not the character device",
            Box::new(|s, _, _| s.char_device = false),
        ),
        ("not root:root", Box::new(|s, _, _| s.uid = 1000)),
        ("not root:root", Box::new(|s, _, _| s.gid = 995)),
        ("mode 660", Box::new(|s, _, _| s.mode = 0o660)),
        ("has an ACL", Box::new(|s, _, _| s.has_acl = true)),
        (
            "not assigned",
            Box::new(|_, r, _| {
                r.props.remove("ID_SEAT");
            }),
        ),
        (
            "not assigned",
            Box::new(|_, r, _| {
                r.props.insert("ID_SEAT".into(), "seat0".into());
            }),
        ),
        (
            "tagged uaccess",
            Box::new(|_, r, _| {
                r.current_tags.insert("uaccess".into());
            }),
        ),
        ("held by pid [4242]", Box::new(|_, _, h| h.push(4242))),
    ];
    for (want, mutate) in cases {
        let (mut st, mut rec) = good();
        let mut held = Vec::new();
        mutate(&mut st, &mut rec, &mut held);
        let v = judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &held);
        assert!(v.len() == 1 && v[0].contains(want), "{want}: {v:?}");
    }
}

#[test]
fn release_postcondition() {
    let (_, rec) = good();
    assert_eq!(judge_released(&node(), &rec, "seat-hyprseat-b").len(), 1);
    assert!(judge_released(&node(), &UdevRecord::default(), "seat-hyprseat-b").is_empty());
}

#[test]
fn seat_names() {
    for ok in ["seat-hyprseat-b", "seat-hyprseat-tv-1"] {
        assert!(valid_seat(ok), "{ok}");
    }
    for bad in [
        "seat0",
        "seat-hyprseat-",
        "seat-hyprseat-B",
        "seat-hyprseat-a/b",
        "seat-hyprseat-a\"",
        "hyprseat-b",
    ] {
        assert!(!valid_seat(bad), "{bad}");
    }
}

#[test]
fn rules_cover_every_node_kind_and_refuse_bad_input() {
    let text = rules(
        "seat-hyprseat-b",
        &[id("3-7", "1532", "0098"), id("3-1.2", "3938", "1150")],
    )
    .unwrap();
    assert_eq!(text.lines().filter(|l| !l.starts_with('#')).count(), 6);
    for sub in [
        "SUBSYSTEM==\"usb\"",
        "SUBSYSTEM==\"input\"",
        "SUBSYSTEM==\"hidraw\"",
    ] {
        assert_eq!(text.matches(sub).count(), 2, "{sub}");
    }
    assert!(text.lines().skip(1).all(|l| l.ends_with("MODE:=\"0600\"")
        && l.contains("TAG-=\"uaccess\"")
        && l.contains("ENV{ID_SEAT}=\"seat-hyprseat-b\"")));
    assert!(rules("seat0", &[]).is_err());
    assert!(rules(
        "seat-hyprseat-b",
        &[id("3-7\", RUN+=\"/bin/sh", "1532", "0098")]
    )
    .is_err());
}

#[test]
fn the_rules_files_tell_which_seats_hold_which_devices() {
    let f = Fixture::new("isolated");
    let h = f.host();
    let devs = [id("3-7", "1532", "0098"), id("3-1.2", "3938", "1150")];
    fs::write(
        rules_path(&h, "seat-hyprseat-b"),
        rules("seat-hyprseat-b", &devs).unwrap(),
    )
    .unwrap();
    fs::write(
        h.rules_dir.join("72-hyprseat-test.rules"),
        "SUBSYSTEM==\"drm\"\n",
    )
    .unwrap(); // not ours
    fs::write(h.rules_dir.join("99-other.rules"), "").unwrap();
    let seats = isolated_seats(&h).unwrap();
    assert_eq!(seats.len(), 1);
    let mut want = devs.to_vec();
    want.sort();
    assert_eq!(seats["seat-hyprseat-b"], want);
    // a tampered line naming something malformed is ignored
    assert!(parse_rules("SUBSYSTEM==\"usb\", KERNEL==\"3-7/..\", ATTR{idVendor}==\"1532\", ATTR{idProduct}==\"0098\"").is_empty());
}

#[test]
fn rules_pass_udevadm_verify() {
    let Ok(out) = Command::new("udevadm").arg("--version").output() else {
        return;
    };
    if !out.status.success() {
        return;
    }
    let f = Fixture::new("verify");
    let p = f.root.join("rules/72-seat-hyprseat-b.rules");
    fs::write(
        &p,
        rules("seat-hyprseat-b", &[id("3-7", "1532", "0098")]).unwrap(),
    )
    .unwrap();
    let out = Command::new("udevadm")
        .args(["verify", "--no-style"])
        .arg(&p)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn isolate_refuses_before_touching_anything() {
    let f = Fixture::new("refuse");
    sample(&f);
    let h = f.host();
    for (seat, ids) in [
        ("seat-hyprseat-b", vec![id("3-11", "5986", "11ad")]),
        ("seat0", vec![id("3-7", "1532", "0098")]),
        (
            "seat-hyprseat-b",
            vec![id("3-7", "1532", "0098"), id("3-9", "1532", "0098")],
        ),
    ] {
        assert!(matches!(isolate(&h, seat, &ids), Err(Error::Refused(_))));
        assert_eq!(fs::read_dir(&h.rules_dir).unwrap().count(), 0);
    }
}

#[test]
fn release_refuses_malformed_devices_and_leaves_other_devices_alone() {
    let f = Fixture::new("release");
    sample(&f);
    let h = f.host();
    // a malformed id must not reach the port of 3-10 (nor any other)
    let bad = id("3-7", "1532", "0098 3-1.2:3938:1150");
    assert!(matches!(
        release(&h, "seat-hyprseat-b", &[bad]),
        Err(Error::Refused(_))
    ));
    // another kind of device on that port, or nothing there: nothing to give back, nothing touched
    // (the fixture has no port to unplug, so touching it would fail)
    release(
        &h,
        "seat-hyprseat-b",
        &[id("3-7", "3938", "1150"), id("3-9", "1532", "0098")],
    )
    .unwrap();
}

#[test]
fn holders_finds_descriptors_by_device_number() {
    let f = Fixture::new("holders");
    // a real character device behind a fake /proc/<pid>/fd
    fs::create_dir_all(f.root.join("proc/77/fd")).unwrap();
    symlink("/dev/null", f.root.join("proc/77/fd/3")).unwrap();
    symlink("/dev/zero", f.root.join("proc/77/fd/4")).unwrap();
    fs::create_dir_all(f.root.join("proc/self/fd")).unwrap();
    let null = NodeIdentity::of(Path::new("/dev/null")).unwrap();
    let h = holders(&f.host(), &BTreeSet::from([null]));
    assert_eq!(h.keys().copied().collect::<Vec<_>>(), [77]);
    assert_eq!(h[&77], BTreeSet::from([null]));

    // same device number, another node (a previous generation of the device): not a holder
    let stale = NodeIdentity {
        ino: null.ino + 1,
        ..null
    };
    assert!(holders(&f.host(), &BTreeSet::from([stale])).is_empty());
}

#[test]
fn ports_a_dead_replug_left_disabled_are_enabled_again() {
    let f = Fixture::new("pending");
    let host = f.host();
    let port = f
        .root
        .join("sys/devices/pci0000:00/usb3/3-0:1.0/usb3-port7");
    write(&port.join("disable"), "1");
    write(&port.join("device"), ""); // the device is back as soon as the port is enabled
    write(
        &host.rules_dir.join("72-hyprseat-replug-3-7.pending"),
        "devices/pci0000:00/usb3/3-0:1.0/usb3-port7",
    );
    // anything that is not a port, or points out of sysfs, is dropped untouched
    let outside = f.root.join("victim");
    write(&outside.join("disable"), "1");
    write(
        &host.rules_dir.join("72-hyprseat-replug-3-8.pending"),
        "../victim",
    );
    write(
        &host.rules_dir.join("72-hyprseat-replug-3-9.pending"),
        "devices/pci0000:00/usb3/3-0:1.0",
    );

    assert_eq!(enable_pending_ports(&host).unwrap(), ["3-7"]);
    assert_eq!(fs::read_to_string(port.join("disable")).unwrap(), "0");
    assert_eq!(fs::read_to_string(outside.join("disable")).unwrap(), "1");
    assert_eq!(fs::read_dir(&host.rules_dir).unwrap().count(), 0);
    assert!(enable_pending_ports(&host).unwrap().is_empty());
}
