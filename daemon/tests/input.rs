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
            broker: None,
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
        write(&dir.join("dev"), &format!("{}:{}\n", usbfs.0, usbfs.1));
        symlink(&dir, self.root.join("sys/bus/usb/devices").join(port)).unwrap();
        dir
    }

    fn class_node(&self, under: &Path, rel: &str, devname: &str, rdev: (u32, u32)) {
        write(
            &under.join(rel).join("uevent"),
            &format!("MAJOR={}\nMINOR={}\nDEVNAME={devname}\n", rdev.0, rdev.1),
        );
        write(
            &under.join(rel).join("dev"),
            &format!("{}:{}\n", rdev.0, rdev.1),
        );
    }

    /// The port directory of a hub (`usb3-port7`, `3-1-port2`), with its firmware connect type.
    fn port(&self, hub: &str, port: &str, connect: &str) {
        let (iface, name) = match hub.rsplit('/').next().unwrap().strip_prefix("usb") {
            Some(bus) => (
                format!("{bus}-0:1.0"),
                format!("{hub}-port{}", port.rsplit(['-', '.']).next().unwrap()),
            ),
            None => {
                let h = hub.rsplit('/').next().unwrap();
                (
                    format!("{h}:1.0"),
                    format!("{h}-port{}", port.rsplit('.').next().unwrap()),
                )
            }
        };
        let name = name.rsplit('/').next().unwrap().to_string();
        let dir = self
            .root
            .join("sys/devices/pci0000:00/0000:00:14.0")
            .join(hub)
            .join(iface)
            .join(name);
        write(&dir.join("connect_type"), &format!("{connect}\n"));
        let root = hub.split('/').next().unwrap();
        let link = self.root.join("sys/bus/usb/devices").join(root);
        if !link.exists() {
            symlink(
                self.root
                    .join("sys/devices/pci0000:00/0000:00:14.0")
                    .join(root),
                link,
            )
            .unwrap();
        }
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

fn id(port: &str, v: &str, p: &str) -> Claim {
    Claim {
        port: port.into(),
        kind: Some((v.into(), p.into())),
    }
}

fn port(port: &str) -> Claim {
    Claim {
        port: port.into(),
        kind: None,
    }
}

fn resolve(h: &Host, c: &Claim) -> Result<UsbDevice> {
    resolve_claim(h, c)?;
    present(h, c).ok_or_else(|| Error::Refused("nothing there".into()))
}

#[test]
fn lists_devices_and_hubs() {
    let f = Fixture::new("list");
    sample(&f);
    let devs = list(&f.host()).unwrap();
    let ports: Vec<_> = devs
        .iter()
        .map(|d| (d.id.port.as_str(), d.removable, d.hub))
        .collect();
    assert_eq!(
        ports,
        [
            ("3-1", Removable::Removable, true),
            ("3-1.2", Removable::Removable, false),
            ("3-11", Removable::Fixed, false),
            ("3-7", Removable::Removable, false)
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
fn a_hub_holds_the_nodes_of_everything_plugged_into_it() {
    let f = Fixture::new("hub");
    sample(&f);
    let h = f.host();
    let hub = resolve(&h, &id("3-1", "05e3", "0608")).unwrap();
    let kbd = resolve(&h, &id("3-1.2", "3938", "1150")).unwrap();
    assert_eq!(nodes(&h, &kbd).unwrap().len(), 1); // its usbfs node
    assert_eq!(nodes(&h, &hub).unwrap().len(), 2); // the hub's and the keyboard's
}

#[test]
fn claims_cover_their_subtree_only() {
    let hub = id("3-1", "05e3", "0608");
    assert!(hub.covers("3-1") && hub.covers("3-1.2") && hub.covers("3-1.2.4"));
    assert!(!hub.covers("3-10") && !hub.covers("3-11.1") && !hub.covers("3"));
    assert!(hub.overlaps(&port("3-1.2")) && port("3-1.2").overlaps(&hub));
    assert!(!port("3-1.2").overlaps(&port("3-1.3")));
    // two kinds of device on one port: never there together
    let (yeti, cam) = (id("3-8", "046d", "0aaf"), id("3-8", "12d1", "4321"));
    assert!(!yeti.overlaps(&cam) && !cam.overlaps(&yeti));
    assert!(yeti.overlaps(&yeti) && yeti.overlaps(&port("3-8")) && port("3-8").overlaps(&cam));
    assert_eq!(Claim::parse("3-1.2"), Some(port("3-1.2")));
    assert_eq!(
        Claim::parse("3-7:1532:0098"),
        Some(id("3-7", "1532", "0098"))
    );
    for bad in [
        "3-7:1532",
        "3-7:1532:0098:x",
        "3-7/..",
        "usb3",
        "3-7:153G:0098",
        "",
    ] {
        assert_eq!(Claim::parse(bad), None, "{bad}");
    }
    assert_eq!(id("3-7", "1532", "0098").to_string(), "3-7:1532:0098");
}

#[test]
fn a_port_claim_holds_its_connector_both_ports() {
    let f = Fixture::new("peers");
    f.port("usb3", "3-6", "hotplug");
    f.port("usb4", "4-2", "hotplug");
    let root = f.root.join("sys/devices/pci0000:00/0000:00:14.0");
    symlink(
        root.join("usb4/4-0:1.0/usb4-port2"),
        root.join("usb3/3-0:1.0/usb3-port6/peer"),
    )
    .unwrap();
    symlink(
        root.join("usb3/3-0:1.0/usb3-port6"),
        root.join("usb4/4-0:1.0/usb4-port2/peer"),
    )
    .unwrap();
    let h = f.host();
    assert_eq!(peer_port(&h, "3-6").as_deref(), Some("4-2"));
    assert_eq!(peer_port(&h, "4-2").as_deref(), Some("3-6"));
    assert_eq!(with_peer(&h, &port("3-6")), [port("3-6"), port("4-2")]);
    // a device is on one of them only: its claim stays its own
    assert_eq!(
        with_peer(&h, &id("3-6", "1532", "0098")),
        [id("3-6", "1532", "0098")]
    );
    assert_eq!(
        with_peers(&h, &[port("3-6"), port("4-2")]),
        [port("3-6"), port("4-2")]
    );
}

#[test]
fn port_claims_need_a_port_that_is_not_built_in() {
    let f = Fixture::new("ports");
    sample(&f);
    f.port("usb3", "3-7", "hotplug");
    f.port("usb3", "3-11", "hardwired");
    f.port("usb3", "3-9", "hotplug"); // empty
    f.port("usb3/3-1", "3-1.3", "unknown"); // a free port of the external hub
    let h = f.host();
    for ok in ["3-7", "3-9", "3-1.3", "3-1.2"] {
        assert!(resolve_claim(&h, &port(ok)).is_ok(), "{ok}");
    }
    for bad in ["3-11", "3-12"] {
        assert!(
            matches!(resolve_claim(&h, &port(bad)), Err(Error::Refused(_))),
            "{bad}"
        );
    }
    // a device the hub calls fixed (a card reader inside it) is still in a removable hub
    f.device(
        "usb3/3-1",
        "3-1.4",
        "0bda",
        "0129",
        "fixed",
        "00",
        (189, 304),
    );
    assert!(resolve_claim(&h, &id("3-1.4", "0bda", "0129")).is_ok());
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

/// An interface of `dev` with its class triple, and an evdev node under it that udev describes
/// with `props`.
fn iface(f: &Fixture, dev: &Path, port: &str, n: u32, class: (&str, &str, &str), props: &str) {
    let i = dev.join(format!("{port}:1.{n}"));
    write(&i.join("bInterfaceClass"), &format!("{}\n", class.0));
    write(&i.join("bInterfaceSubClass"), &format!("{}\n", class.1));
    write(&i.join("bInterfaceProtocol"), &format!("{}\n", class.2));
    if !props.is_empty() {
        let minor = 100 + n + 10 * port.len() as u32;
        f.class_node(
            &i,
            &format!("input/input{minor}/event{minor}"),
            &format!("input/event{minor}"),
            (13, minor),
        );
        write(&f.root.join(format!("udev/c13:{minor}")), props);
    }
}

#[test]
fn tells_what_a_device_is() {
    let f = Fixture::new("kinds");
    let h = f.host();
    let at = |port: &str| {
        list(&h)
            .unwrap()
            .into_iter()
            .find(|d| d.id.port == port)
            .unwrap()
    };
    // a gaming mouse: a boot mouse, and a keyboard interface for its macros
    let m = f.device("usb3", "3-7", "1532", "0098", "removable", "00", (189, 300));
    iface(
        &f,
        &m,
        "3-7",
        0,
        ("03", "01", "02"),
        "E:ID_INPUT=1\nE:ID_INPUT_MOUSE=1\n",
    );
    iface(
        &f,
        &m,
        "3-7",
        1,
        ("03", "01", "01"),
        "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\n",
    );
    assert_eq!(kinds(&h, &at("3-7")), ["pointer", "keyboard"]);
    // a receiver: a keyboard first, and a mouse
    let r = f.device("usb3", "3-8", "046d", "c52b", "removable", "00", (189, 301));
    iface(
        &f,
        &r,
        "3-8",
        0,
        ("03", "01", "01"),
        "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\n",
    );
    iface(
        &f,
        &r,
        "3-8",
        1,
        ("03", "01", "02"),
        "E:ID_INPUT=1\nE:ID_INPUT_MOUSE=1\n",
    );
    assert_eq!(kinds(&h, &at("3-8")), ["keyboard", "pointer"]);
    // a headset: audio, and volume keys that do not make it a keyboard
    let a = f.device("usb3", "3-9", "0b0e", "245e", "removable", "00", (189, 302));
    iface(&f, &a, "3-9", 0, ("01", "01", "00"), "");
    iface(
        &f,
        &a,
        "3-9",
        3,
        ("03", "00", "00"),
        "E:ID_INPUT=1\nE:ID_INPUT_KEY=1\n",
    );
    assert_eq!(kinds(&h, &at("3-9")), ["audio"]);
    // a pad with keys
    let p = f.device(
        "usb3",
        "3-10",
        "054c",
        "0ce6",
        "removable",
        "00",
        (189, 303),
    );
    iface(
        &f,
        &p,
        "3-10",
        0,
        ("03", "00", "00"),
        "E:ID_INPUT=1\nE:ID_INPUT_JOYSTICK=1\nE:ID_INPUT_KEYBOARD=1\n",
    );
    assert_eq!(kinds(&h, &at("3-10")), ["controller", "keyboard"]);
    // a touchpad, a webcam, a stick, a hub, and something unknown
    let t = f.device(
        "usb3",
        "3-11",
        "06cb",
        "0001",
        "removable",
        "00",
        (189, 304),
    );
    iface(
        &f,
        &t,
        "3-11",
        0,
        ("03", "00", "00"),
        "E:ID_INPUT=1\nE:ID_INPUT_TOUCHPAD=1\nE:ID_INPUT_MOUSE=1\n",
    );
    assert_eq!(kinds(&h, &at("3-11")), ["touchpad"]);
    let c = f.device("usb3", "3-12", "5986", "11ad", "fixed", "ef", (189, 305));
    iface(&f, &c, "3-12", 0, ("0e", "01", "00"), "");
    iface(&f, &c, "3-12", 1, ("0e", "02", "00"), "");
    assert_eq!(kinds(&h, &at("3-12")), ["webcam"]);
    let s = f.device(
        "usb3",
        "3-13",
        "0781",
        "5581",
        "removable",
        "00",
        (189, 306),
    );
    iface(&f, &s, "3-13", 0, ("08", "06", "50"), "");
    assert_eq!(kinds(&h, &at("3-13")), ["storage"]);
    f.device("usb3", "3-1", "05e3", "0608", "removable", "09", (189, 307));
    assert_eq!(kinds(&h, &at("3-1")), ["hub"]);
    let o = f.device("usb3", "3-14", "8087", "0026", "fixed", "e0", (189, 308));
    iface(&f, &o, "3-14", 0, ("e0", "01", "01"), "");
    assert_eq!(kinds(&h, &at("3-14")), ["other"]);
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
    assert!(judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[], None).is_empty());

    let cases: Vec<(&str, Mutation)> = vec![
        (
            "not the character device",
            Box::new(|s, _, _| s.rdev = (13, 91)),
        ),
        (
            "not the character device",
            Box::new(|s, _, _| s.char_device = false),
        ),
        ("not 0:0", Box::new(|s, _, _| s.uid = 1000)),
        ("not 0:0", Box::new(|s, _, _| s.gid = 995)),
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
        let v = judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &held, None);
        assert!(v.len() == 1 && v[0].contains(want), "{want}: {v:?}");
    }

    // a node systemd grants a seat's user: theirs while they are logged in, root's otherwise
    let (mut st, mut rec) = good();
    rec.props.insert(USER_NODE.into(), "1".into());
    assert!(judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[], None).is_empty());
    st.uid = 1002;
    assert!(judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[], Some(1002)).is_empty());
    assert!(!judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[], Some(1003)).is_empty());
    // any other node stays root's even with a user
    rec.props.remove(USER_NODE);
    assert!(!judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[], Some(1002)).is_empty());
    // a shared sound card: the broker's, whoever the seat user is
    rec.props.insert(BROKER_NODE.into(), "1".into());
    st.uid = 951;
    let shared = Owners {
        user: Some(0),
        sound: Some(951),
    };
    assert!(judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[], shared).is_empty());
    st.uid = 0;
    assert!(!judge_isolated(&node(), &st, &rec, "seat-hyprseat-b", &[], shared).is_empty());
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
    let claims = [id("3-7", "1532", "0098"), port("3-1.2")];
    let text = rules("seat-hyprseat-b", &claims, None).unwrap();
    let lines: Vec<_> = text.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(lines.len(), 2);
    // no subsystem filter: everything below the claim
    assert!(lines.iter().all(|l| !l.contains("SUBSYSTEM")
        && l.ends_with("MODE:=\"0600\"")
        && l.contains("OWNER:=\"root\"")
        && l.contains("TAG-=\"uaccess\"")
        && l.contains("ENV{ID_SEAT}=\"seat-hyprseat-b\"")));
    assert!(lines[0]
        .contains("KERNELS==\"3-7\", ATTRS{idVendor}==\"1532\", ATTRS{idProduct}==\"0098\""));
    assert!(lines[1].contains("KERNELS==\"3-1.2\",") && !lines[1].contains("ATTRS"));

    // with a user, what systemd grants a seat's user is theirs, before the general line
    let text = rules("seat-hyprseat-b", &claims[..1], Some(1002)).unwrap();
    let lines: Vec<_> = text.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("TAG==\"uaccess\"") && lines[0].ends_with("OWNER:=\"1002\""));
    assert!(lines[0].contains("ENV{HYPRSEAT_USER_NODE}=\"1\""));
    assert_eq!(parse_rules(&text), claims[..1]);

    assert!(rules("seat0", &[], None).is_err());
    // shared: the sound cards are the broker's, before anything else; the rest root's
    let shared = rules(
        "seat-hyprseat-shared",
        &claims[..1],
        Owners {
            user: Some(0),
            sound: Some(951),
        },
    )
    .unwrap();
    let lines: Vec<&str> = shared.lines().skip(1).collect();
    assert_eq!(lines.len(), 3, "{shared}");
    assert!(lines[0].contains(
        "SUBSYSTEM==\"sound\", TAG==\"uaccess\", ENV{HYPRSEAT_BROKER_NODE}=\"1\", OWNER:=\"951\""
    ));
    assert!(lines[1].contains("ENV{HYPRSEAT_USER_NODE}=\"1\", OWNER:=\"0\""));
    assert!(lines[2].contains("OWNER:=\"root\""));
    assert!(rules("seat-hyprseat-b", &[port("3-7\", RUN+=\"/bin/sh")], None).is_err());
}

#[test]
fn the_rules_files_tell_which_seats_hold_which_devices() {
    let f = Fixture::new("isolated");
    let h = f.host();
    let devs = [id("3-7", "1532", "0098"), id("3-1.2", "3938", "1150")];
    fs::write(
        rules_path(&h, "seat-hyprseat-b"),
        rules("seat-hyprseat-b", &devs, None).unwrap(),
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
        rules(
            "seat-hyprseat-b",
            &[id("3-7", "1532", "0098"), port("3-1.3")],
            // a user every system has (nobody): udevadm resolves it
            Some(65534),
        )
        .unwrap(),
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
    // a Bluetooth device's: by address, its raw HID nodes through their parent
    fs::write(
        &p,
        rules(
            "seat-hyprseat-b",
            &[Claim::parse("bt:02:00:00:5e:00:01").unwrap()],
            Some(65534),
        )
        .unwrap(),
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
        assert!(matches!(
            isolate(&h, seat, &ids, None),
            Err(Error::Refused(_))
        ));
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

    // a Bluetooth HID device a rebind left without its driver is bound again; only such a name
    // is ever written to drivers_probe
    let hid = "0005:046D:B342.0004";
    let dir = f.root.join("sys/devices/virtual/misc/uhid").join(hid);
    write(
        &dir.join("uevent"),
        "HID_ID=0005:0000046D:0000B342\nHID_UNIQ=02:00:00:5E:00:01\n",
    );
    fs::create_dir_all(f.root.join("sys/bus/hid/devices")).unwrap();
    symlink(&dir, f.root.join("sys/bus/hid/devices").join(hid)).unwrap();
    let probe = f.root.join("sys/bus/hid/drivers_probe");
    write(&probe, "");
    for name in [hid, "0005:046D:B342", "0003:046D:C31C.0001"] {
        write(
            &host
                .rules_dir
                .join(format!("72-hyprseat-rebind-{name}.pending")),
            name,
        );
    }
    assert_eq!(
        enable_pending_ports(&host).unwrap(),
        ["bt:02:00:00:5e:00:01"]
    );
    assert_eq!(fs::read_to_string(&probe).unwrap(), hid);
    assert_eq!(fs::read_dir(&host.rules_dir).unwrap().count(), 0);
}

#[test]
fn a_usb3_hub_is_one_box_with_two_halves() {
    let f = Fixture::new("hubpeers");
    f.port("usb3", "3-7", "hotplug");
    f.port("usb4", "4-5", "hotplug");
    let root = f.root.join("sys/devices/pci0000:00/0000:00:14.0");
    symlink(
        root.join("usb4/4-0:1.0/usb4-port5"),
        root.join("usb3/3-0:1.0/usb3-port7/peer"),
    )
    .unwrap();
    symlink(
        root.join("usb3/3-0:1.0/usb3-port7"),
        root.join("usb4/4-0:1.0/usb4-port5/peer"),
    )
    .unwrap();
    f.device("usb3", "3-7", "2109", "2815", "removable", "09", (189, 300));
    f.device("usb4", "4-5", "2109", "0815", "removable", "09", (189, 301));
    let h = f.host();
    let usb2 = id("3-7", "2109", "2815");
    let usb3 = id("4-5", "2109", "0815");
    // either half's claim holds the other, and with it what is plugged into either
    assert_eq!(with_peer(&h, &usb2), [usb2.clone(), usb3.clone()]);
    assert_eq!(with_peer(&h, &usb3), [usb3.clone(), usb2.clone()]);
    assert_eq!(with_peers(&h, &[usb2.clone(), usb3.clone()]).len(), 2);
    let d = resolve(&h, &usb2).unwrap();
    assert_eq!(peer_hub(&h, &d).map(|p| p.id.port), Some("4-5".into()));
    // a claim of another kind than what is there holds nothing more
    assert_eq!(
        with_peer(&h, &id("3-7", "1532", "0098")),
        [id("3-7", "1532", "0098")]
    );
}

#[test]
fn the_main_seat_keeps_its_last_keyboard_and_pointer() {
    let f = Fixture::new("main-inputs");
    let h = f.host();
    fs::create_dir_all(f.root.join("sys/class/input")).unwrap();
    // an evdev node under `under`, with udev's properties, linked from /sys/class/input
    let event = |under: &Path, rel: &str, n: u32, props: &str| {
        f.class_node(under, rel, &format!("input/event{n}"), (13, 64 + n));
        write(&f.root.join("udev").join(format!("c13:{}", 64 + n)), props);
        symlink(
            under.join(rel),
            f.root.join("sys/class/input").join(format!("event{n}")),
        )
        .unwrap();
    };
    let keyboard = "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\n";
    let mouse = "E:ID_INPUT=1\nE:ID_INPUT_MOUSE=1\n";
    // a keyboard on 3-1, a mouse behind a hub on 3-2
    let k = f.device("usb3", "3-1", "046d", "c31c", "removable", "00", (189, 300));
    event(
        &k,
        "3-1:1.0/0003:046D:C31C.0001/input/input1/event1",
        1,
        keyboard,
    );
    f.device("usb3", "3-2", "05e3", "0608", "removable", "09", (189, 301));
    let m = f.device(
        "usb3/3-2",
        "3-2.1",
        "1532",
        "0098",
        "removable",
        "00",
        (189, 302),
    );
    event(
        &m,
        "3-2.1:1.0/0003:1532:0098.0002/input/input2/event2",
        2,
        mouse,
    );
    // a virtual keyboard (uinput, a remote desktop's) is nobody's way back in
    let virt = f.root.join("sys/devices/virtual/input/input9");
    event(&virt, "event9", 9, keyboard);
    let main = main_inputs(&h);
    assert_eq!(main.len(), 2, "{main:?}");
    let kb = id("3-1", "046d", "c31c");
    assert_eq!(
        main_loses(&main, std::slice::from_ref(&kb)),
        Some("keyboard")
    );
    assert_eq!(main_loses(&main, &[port("3-1")]), Some("keyboard"));
    // the mouse, its hub, or the hub's port
    assert_eq!(
        main_loses(&main, &[id("3-2.1", "1532", "0098")]),
        Some("pointer")
    );
    assert_eq!(
        main_loses(&main, &[id("3-2", "05e3", "0608")]),
        Some("pointer")
    );
    assert_eq!(main_loses(&main, &[port("3-2")]), Some("pointer"));
    // another kind of device on those ports, or another port: nothing of the main seat's
    assert_eq!(main_loses(&main, &[id("3-1", "ffff", "0001")]), None);
    assert_eq!(main_loses(&main, &[port("3-3"), port("3-2.2")]), None);
    // a second keyboard: either may go, not both
    let k2 = f.device("usb3", "3-3", "046d", "c52b", "removable", "00", (189, 303));
    event(
        &k2,
        "3-3:1.0/0003:046D:C52B.0003/input/input3/event3",
        3,
        keyboard,
    );
    let main = main_inputs(&h);
    assert_eq!(main_loses(&main, std::slice::from_ref(&kb)), None);
    assert_eq!(main_loses(&main, &[port("3-3")]), None);
    assert_eq!(
        main_loses(&main, &[kb.clone(), port("3-3")]),
        Some("keyboard")
    );
    // ...unless a seat has the second one already (its rules gave it the seat's ID_SEAT)
    write(
        &f.root.join("udev/c13:67"),
        "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\nE:ID_SEAT=seat-hyprseat-tv\n",
    );
    let main = main_inputs(&h);
    assert_eq!(
        main_loses(&main, std::slice::from_ref(&kb)),
        Some("keyboard")
    );
    // a built-in keyboard (PS/2: not on USB, where no claim reaches) stays whatever goes
    let ps2 = f
        .root
        .join("sys/devices/platform/i8042/serio0/input/input0");
    event(&ps2, "event0", 0, keyboard);
    let main = main_inputs(&h);
    assert_eq!(main_loses(&main, &[kb, port("3-3")]), None);
    // a seat-less device with no keyboard or pointer is not counted
    assert!(main.iter().all(|i| i.keyboard || i.pointer));
}

/// A Bluetooth HID device as the kernel shows it: under `parent` (uhid for Low Energy, the
/// adapter's connection for classic ones), with an input device of `props` (udev's) and a raw node.
fn bt_hid(f: &Fixture, parent: &str, hid: &str, address: &str, n: u32, props: &str) -> PathBuf {
    let dir = f.root.join("sys/devices").join(parent).join(hid);
    let (vendor, product) = (&hid[5..9], &hid[10..14]);
    write(
        &dir.join("uevent"),
        &format!(
            "HID_ID=0005:0000{vendor}:0000{product}\nHID_NAME=Test keys {n}\nHID_UNIQ={address}\n"
        ),
    );
    let input = dir.join(format!("input/input{n}"));
    write(&input.join("id/bustype"), "0005\n");
    write(&input.join("uniq"), &format!("{address}\n"));
    f.class_node(
        &input,
        &format!("event{n}"),
        &format!("input/event{n}"),
        (13, 64 + n),
    );
    write(&f.root.join("udev").join(format!("c13:{}", 64 + n)), props);
    f.class_node(
        &dir,
        &format!("hidraw/hidraw{n}"),
        &format!("hidraw{n}"),
        (240, n),
    );
    fs::create_dir_all(f.root.join("sys/bus/hid/devices")).unwrap();
    symlink(&dir, f.root.join("sys/bus/hid/devices").join(hid)).unwrap();
    fs::create_dir_all(f.root.join("sys/class/input")).unwrap();
    symlink(
        input.join(format!("event{n}")),
        f.root.join("sys/class/input").join(format!("event{n}")),
    )
    .unwrap();
    dir
}

#[test]
fn bluetooth_devices_are_claimed_by_address() {
    let f = Fixture::new("bluetooth");
    let h = f.host();
    let kb = Claim::parse("bt:02:00:00:5E:00:01").unwrap();
    assert_eq!(kb.to_string(), "bt:02:00:00:5e:00:01");
    assert_eq!(kb.bluetooth(), Some("02:00:00:5e:00:01"));
    assert_eq!(Claim::parse(&kb.to_string()), Some(kb.clone()));
    for bad in [
        "bt:02:00:00:5e:00",
        "bt:02:00:00:5e:00:0g",
        "bt:02:00:00:5e:00:01:046d:b342",
        "bt:",
    ] {
        assert_eq!(Claim::parse(bad), None, "{bad}");
    }
    // a Low Energy keyboard (uhid's, so under virtual) with a battery, a classic mouse
    let keyboard = "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\n";
    let k = bt_hid(
        &f,
        "virtual/misc/uhid",
        "0005:046D:B342.0004",
        "02:00:00:5e:00:01",
        20,
        keyboard,
    );
    let battery = k.join("power_supply/hid-02:00:00:5e:00:01-battery");
    write(&battery.join("scope"), "Device\n");
    write(&battery.join("type"), "Battery\n");
    write(&battery.join("capacity"), "73\n");
    write(&battery.join("status"), "Discharging\n");
    bt_hid(
        &f,
        "pci0000:00/0000:00:14.0/usb1/1-5/1-5:1.0/bluetooth/hci0/hci0:256",
        "0005:05AC:030D.0005",
        "02:00:00:5e:00:02",
        21,
        "E:ID_INPUT=1\nE:ID_INPUT_MOUSE=1\n",
    );
    let list = list(&h).unwrap();
    let ports: Vec<&str> = list.iter().map(|d| d.id.port.as_str()).collect();
    assert_eq!(ports, ["bt:02:00:00:5e:00:01", "bt:02:00:00:5e:00:02"]);
    let d = present(&h, &kb).unwrap();
    assert_eq!(
        (d.id.vendor.as_str(), d.id.product.as_str(), d.name.as_str()),
        ("046d", "b342", "Test keys 20")
    );
    assert_eq!(Claim::device(&d.id), kb);
    assert!(resolve_claim(&h, &kb).is_ok());
    let kinds_of: Vec<NodeKind> = nodes(&h, &d).unwrap().iter().map(|n| n.kind).collect();
    assert_eq!(kinds_of, [NodeKind::Evdev, NodeKind::Hidraw]);
    assert_eq!(kinds(&h, &d), ["keyboard"]);
    assert_eq!(list[1].name, "Test keys 21");
    assert_eq!(kinds(&h, &list[1]), ["pointer"]);
    assert_eq!(
        hyprseatd::about::about(&d).and_then(|a| a.battery),
        Some(73)
    );
    // not connected: nothing there, still a claim that may be taken
    let off = Claim::parse("bt:02:00:00:5e:00:09").unwrap();
    assert!(present(&h, &off).is_none());
    assert!(resolve_claim(&h, &off).is_ok());
    // the rules match by address; the files in place tell the claims back
    let text = rules(
        "seat-hyprseat-b",
        &[kb.clone(), id("3-7", "1532", "0098")],
        None,
    )
    .unwrap();
    assert!(
        text.contains("ATTRS{uniq}==\"02:00:00:5e:00:01\""),
        "{text}"
    );
    assert!(text.contains("IMPORT{parent}=\"HID_UNIQ\""), "{text}");
    assert!(
        text.contains("ENV{HID_UNIQ}==\"02:00:00:5e:00:01\""),
        "{text}"
    );
    assert_eq!(parse_rules(&text), [id("3-7", "1532", "0098"), kb.clone()]);
    // the main seat's last keyboard is the Bluetooth one, its last pointer the classic mouse
    let main = main_inputs(&h);
    assert_eq!(main.len(), 2, "{main:?}");
    assert_eq!(
        main_loses(&main, std::slice::from_ref(&kb)),
        Some("keyboard")
    );
    let mouse = Claim::parse("bt:02:00:00:5e:00:02").unwrap();
    assert_eq!(
        main_loses(&main, std::slice::from_ref(&mouse)),
        Some("pointer")
    );
    assert_eq!(main_loses(&main, &[off]), None);
    // a USB keyboard too: either may go
    let u = f.device("usb3", "3-1", "046d", "c31c", "removable", "00", (189, 300));
    f.class_node(
        &u,
        "3-1:1.0/0003:046D:C31C.0001/input/input1/event1",
        "input/event1",
        (13, 65),
    );
    write(&f.root.join("udev/c13:65"), keyboard);
    symlink(
        u.join("3-1:1.0/0003:046D:C31C.0001/input/input1/event1"),
        f.root.join("sys/class/input/event1"),
    )
    .unwrap();
    let main = main_inputs(&h);
    assert_eq!(main_loses(&main, std::slice::from_ref(&kb)), None);
    assert_eq!(
        main_loses(&main, &[kb, id("3-1", "046d", "c31c")]),
        Some("keyboard")
    );
}
