use hyprseatd::input::*;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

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
            halves: Default::default(),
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

    /// The directory of a port made by `port`.
    fn port_dir(&self, port: &str) -> PathBuf {
        let bus = self.root.join("sys/bus/usb/devices");
        let dir = match port.rsplit_once('.') {
            Some((hub, n)) => bus.join(format!("{hub}/{hub}:1.0/{hub}-port{n}")),
            None => {
                let (n, p) = port.split_once('-').unwrap();
                bus.join(format!("usb{n}/{n}-0:1.0/usb{n}-port{p}"))
            }
        };
        fs::canonicalize(dir).unwrap()
    }

    /// Two ports of one connector, or of one hub: the kernel links them.
    fn peers(&self, a: &str, b: &str) {
        let (x, y) = (self.port_dir(a), self.port_dir(b));
        symlink(&y, x.join("peer")).unwrap();
        symlink(&x, y.join("peer")).unwrap();
    }

    /// A USB 3 connector, 3-7 and 4-5, whose ports the firmware calls so.
    fn connector(&self, usb2: &str, usb3: &str) {
        self.port("usb3", "3-7", usb2);
        self.port("usb4", "4-5", usb3);
        self.peers("3-7", "4-5");
    }

    /// A USB 3 hub in it: its two halves.
    fn hub(&self) -> (Claim, Claim) {
        for (bus, port, product, minor) in
            [("usb3", "3-7", "2815", 300), ("usb4", "4-5", "0815", 301)]
        {
            let fixed = self.port_dir(port).join("connect_type");
            let fixed = fs::read_to_string(fixed).unwrap().starts_with("hardwired");
            let removable = if fixed { "fixed" } else { "removable" };
            let hub = self.device(bus, port, "2109", product, removable, "09", (189, minor));
            symlink(self.port_dir(port), hub.join("port")).unwrap();
        }
        (id("3-7", "2109", "2815"), id("4-5", "2109", "0815"))
    }

    /// The kernel: what is on a port goes, what hangs from it too. What is returned brings it back.
    fn off(&self, port: &str) -> impl FnOnce() {
        let bus = self.root.join("sys/bus/usb/devices");
        // the ports of a hub have no peers while its other half is off
        let peers = ["3-7", "4-5"]
            .into_iter()
            .flat_map(|hub| (1..8).map(move |n| format!("{hub}/{hub}:1.0/{hub}-port{n}/peer")));
        let below = format!("{port}.");
        let devices = fs::read_dir(&bus).unwrap().flatten();
        let devices = devices
            .map(|e| e.file_name().into_string().unwrap())
            .filter(|n| n == port || n.starts_with(&below));
        let gone: Vec<(PathBuf, PathBuf)> = peers
            .chain(devices)
            .map(|name| bus.join(name))
            .filter_map(|link| Some((fs::read_link(&link).ok()?, link)))
            .collect();
        for (_, link) in &gone {
            fs::remove_file(link).unwrap();
        }
        move || {
            for (to, link) in gone.into_iter().rev() {
                symlink(to, link).unwrap();
            }
        }
    }

    /// The rules of a seat, as they are written now.
    fn rules(&self, seat: &str) -> Vec<Claim> {
        let text = fs::read_to_string(rules_path(&self.host(), seat)).unwrap_or_default();
        parse_rules(&text)
    }

    /// The kernel, while `act` runs: what is on these ports goes when they are disabled and is back
    /// when they are enabled. How often each went.
    fn replugging<const N: usize>(&self, ports: [&str; N], act: impl FnOnce()) -> [u32; N] {
        let done = AtomicBool::new(false);
        let bus = self.root.join("sys/bus/usb/devices");
        let kernel = |port: &str| {
            let (dir, link) = (self.port_dir(port), bus.join(port));
            let mut times = 0;
            let Ok(there) = fs::read_link(&link) else {
                return times;
            };
            while !done.load(Ordering::SeqCst) {
                let off = fs::read_to_string(dir.join("disable")).is_ok_and(|s| s == "1");
                if off && link.exists() {
                    fs::remove_file(&link).unwrap();
                    times += 1;
                } else if !off && !link.exists() {
                    symlink(&there, &link).unwrap();
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            times
        };
        std::thread::scope(|s| {
            let ports = ports.map(|p| s.spawn(move || kernel(p)));
            act();
            done.store(true, Ordering::SeqCst);
            ports.map(|p| p.join().unwrap())
        })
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
    // on a hub that is off, which goes on a port of the computer or of another hub; that hub has no
    // port 9, though, and what is behind a built-in port is built in
    for ok in ["3-9.2", "3-9.2.4", "3-1.3.1"] {
        assert!(resolve_claim(&h, &id(ok, "046d", "c31c")).is_ok(), "{ok}");
    }
    for bad in ["3-1.9", "3-11.1", "3-12.1", "9-1.1"] {
        assert!(
            resolve_claim(&h, &id(bad, "046d", "c31c")).is_err(),
            "{bad}"
        );
    }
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

/// What a seat waits for (a keyboard that is off, by its address) is not everyone's to know.
#[test]
fn only_root_reads_a_seats_rules() {
    let f = Fixture::new("rules-mode");
    let h = f.host();
    let off = Claim::parse("bt:02:00:00:5e:00:01").unwrap();
    let path = rules_path(&h, "seat-hyprseat-b");
    // one left there by a daemon that died, for all to read
    let left = path.with_extension("tmp");
    fs::write(&left, "").unwrap();
    fs::set_permissions(&left, fs::Permissions::from_mode(0o644)).unwrap();
    isolate(&h, "seat-hyprseat-b", std::slice::from_ref(&off), None).unwrap();
    assert_eq!(isolated_seats(&h).unwrap()["seat-hyprseat-b"], [off]);
    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "{mode:o}");
}

#[test]
fn rules_pass_udevadm_verify() {
    let there = Command::new("udevadm").arg("--version").output();
    if !there.is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: udevadm is not installed");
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
fn a_seats_input_is_its_compositors_alone_but_a_controller_its_user_has() {
    let f = Fixture::new("alone");
    let h = f.host();
    let d = f.device("usb3", "3-7", "1209", "5ef3", "removable", "00", (189, 300));
    let seat = "seat-hyprseat-b";
    let mine = format!("ID_SEAT={seat}");
    let theirs = "HYPRSEAT_USER_NODE=1";
    let nodes = [
        // a keyboard, whoever has its node; a mouse; a vendor's controls: held
        (
            30,
            vec![mine.as_str(), "ID_INPUT_KEYBOARD=1", "ID_INPUT_KEY=1"],
        ),
        (31, vec![&mine, theirs, "ID_INPUT_KEYBOARD=1"]),
        (32, vec![&mine, "ID_INPUT_MOUSE=1"]),
        (33, vec![&mine, "ID_INPUT=1"]),
        // a controller with volume keys, as its user has it, and before anyone signed in
        (
            34,
            vec![&mine, theirs, "ID_INPUT_JOYSTICK=1", "ID_INPUT_KEY=1"],
        ),
        (35, vec![&mine, "ID_INPUT_JOYSTICK=1", "ID_INPUT_KEY=1"]),
        // another seat's; one udev has not come to yet
        (36, vec!["ID_SEAT=seat-hyprseat-c", "ID_INPUT_KEYBOARD=1"]),
        (37, vec![]),
    ];
    let class = f.root.join("sys/class/input");
    fs::create_dir_all(&class).unwrap();
    let node = |d: &Path, n: u32, props: &[&str]| {
        let name = format!("input/event{n}");
        let rel = format!("1.0/input/input{n}/event{n}");
        f.class_node(d, &rel, &name, (13, 64 + n));
        symlink(d.join(rel), class.join(format!("event{n}"))).unwrap();
        write(&h.dev.join(name), "");
        if !props.is_empty() {
            let record: String = props.iter().map(|p| format!("E:{p}\n")).collect();
            write(&f.root.join(format!("udev/c13:{}", 64 + n)), &record);
        }
    };
    for (n, props) in &nodes {
        node(&d, *n, props);
    }
    // on another port of the seat's
    let other = f.device("usb3", "3-8", "1209", "5ef4", "removable", "00", (189, 301));
    node(&other, 38, &[&mine, "ID_INPUT_KEYBOARD=1"]);
    let seen = |nodes: Vec<SeatNode>| {
        let mut seen: Vec<(u32, bool)> = nodes
            .iter()
            .map(|n| {
                assert_eq!(n.id, NodeIdentity::of(&n.node.path).unwrap());
                (n.node.minor - 64, n.alone)
            })
            .collect();
        seen.sort();
        seen
    };
    let mut want = vec![
        (30, true),
        (31, true),
        (32, true),
        (33, true),
        (34, false),
        (35, true),
    ];
    assert_eq!(seen(seat_evdev(&h, seat, &port("3-7"))), want);
    // all the seat's, whichever claim they are of
    want.push((38, true));
    assert_eq!(seen(seat_nodes(&h, seat)), want);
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

/// A hub (a monitor's, a dock's, a KVM switch's) that is off, or half connected as with a poor
/// cable, is still the seat's, both its halves: its keyboard hangs from the USB 2 one, and the
/// interface names the other.
#[test]
fn a_usb3_hub_is_the_seats_while_a_half_of_it_is_off() {
    let f = Fixture::new("hubhalves");
    let root = f.root.join("sys/devices/pci0000:00/0000:00:14.0");
    let (two, three) = ("usb3/3-0:1.0/usb3-port7", "usb4/4-0:1.0/usb4-port5");
    f.port("usb3", "3-7", "hotplug");
    f.port("usb4", "4-5", "hotplug");
    symlink(root.join(three), root.join(two).join("peer")).unwrap();
    symlink(root.join(two), root.join(three).join("peer")).unwrap();
    f.device("usb3", "3-7", "2109", "2815", "removable", "09", (189, 300));
    f.device("usb4", "4-5", "2109", "0815", "removable", "09", (189, 301));
    let k = f.device(
        "usb3/3-7",
        "3-7.1",
        "046d",
        "c31c",
        "removable",
        "00",
        (189, 302),
    );
    let event = "3-7.1:1.0/0003:046D:C31C.0001/input/input1/event1";
    f.class_node(&k, event, "input/event1", (13, 65));
    write(&f.root.join("dev/input/event1"), "");
    let seat = "seat-hyprseat-tv";
    write(&f.root.join("udev/c13:65"), &format!("E:ID_SEAT={seat}\n"));

    let mut h = f.host();
    let (hub, other) = (id("4-5", "2109", "0815"), id("3-7", "2109", "2815"));
    let bus = f.root.join("sys/bus/usb/devices");
    let off = |port: &str| {
        let link = bus.join(port);
        let there = fs::read_link(&link).unwrap();
        fs::remove_file(&link).unwrap();
        move || symlink(there, link).unwrap()
    };
    let rules = |h: &Host| {
        set_user(h, seat, std::slice::from_ref(&hub), None).unwrap();
        parse_rules(&fs::read_to_string(rules_path(h, seat)).unwrap())
    };
    let given = |h: &Host| seat_evdev(h, seat, &hub).len();
    // never seen whole: nobody knows that it has another half
    let (on2, on3) = (off("3-7"), off("4-5"));
    assert_eq!(rules(&h), std::slice::from_ref(&hub));
    on2();
    on3();
    assert_eq!(rules(&h), [other.clone(), hub.clone()]);
    assert_eq!(given(&h), 1);
    // the daemon after this one, which reads what was remembered, meets it half connected
    h.halves = Halves::new(&h.halves.known());
    let on = off("4-5");
    assert_eq!(given(&h), 1, "its keyboard is still there");
    assert_eq!(rules(&h), [other.clone(), hub.clone()]);
    // and off
    let on2 = off("3-7");
    assert_eq!(rules(&h), [other.clone(), hub.clone()]);
    on();
    on2();
    // another device in its connector is not half of it, nor is a hub of another model
    assert_eq!(with_peer(&h, &id("4-5", "046d", "085e")).len(), 1);
    // the ports of a hub that is off: the two halves number them alike
    let _on = (off("4-5"), off("3-7"));
    assert_eq!(peer_port(&h, "4-5.2").as_deref(), Some("3-7.2"));
    assert_eq!(
        with_peer(&h, &port("4-5.2")),
        [port("4-5.2"), port("3-7.2")]
    );
    assert_eq!(peer_port(&h, "9-1.2"), None);
}

/// A seat's rules name what is its own: also the half of a hub that nobody had seen whole when they
/// were written, and not what a daemon that died while it moved a device left in them.
#[test]
fn a_seats_rules_are_brought_in_line_with_its_devices() {
    let f = Fixture::new("align");
    let root = f.root.join("sys/devices/pci0000:00/0000:00:14.0");
    let (two, three) = ("usb3/3-0:1.0/usb3-port7", "usb4/4-0:1.0/usb4-port5");
    f.port("usb3", "3-7", "hotplug");
    f.port("usb4", "4-5", "hotplug");
    f.port("usb3", "3-8", "hotplug");
    symlink(root.join(three), root.join(two).join("peer")).unwrap();
    symlink(root.join(two), root.join(three).join("peer")).unwrap();
    let h = f.host();
    let seat = "seat-hyprseat-tv";
    let (hub, other) = (id("4-5", "2109", "0815"), id("3-7", "2109", "2815"));
    let moved = id("3-8", "046d", "c31c");
    let named = |h: &Host| parse_rules(&fs::read_to_string(rules_path(h, seat)).unwrap());
    // no seat, no rules
    align(&h, seat, std::slice::from_ref(&hub), None, |_| ()).unwrap();
    assert!(!rules_path(&h, seat).exists());
    // written while the hub was off, and with a device that never became the seat's
    set_user(&h, seat, &[hub.clone(), moved.clone()], None).unwrap();
    assert_eq!(named(&h), [moved.clone(), hub.clone()]);
    align(&h, seat, std::slice::from_ref(&hub), Some(1001), |_| ()).unwrap();
    assert_eq!(named(&h), std::slice::from_ref(&hub));
    // the hub comes: both its halves are the seat's
    for (parent, port, product, minor) in
        [("usb3", "3-7", "2815", 300), ("usb4", "4-5", "0815", 301)]
    {
        f.device(
            parent,
            port,
            "2109",
            product,
            "removable",
            "09",
            (189, minor),
        );
    }
    let up = root.join("usb3/3-7/port/disable");
    let _ = fs::remove_file(&up);
    let found = align(&h, seat, std::slice::from_ref(&hub), Some(1001), |_| ());
    assert_eq!(named(&h), [other.clone(), hub.clone()], "{found:?}");
    let text = fs::read_to_string(rules_path(&h, seat)).unwrap();
    assert!(text.contains("OWNER:=\"1001\""), "{text}");
    // a daemon that has not seen it whole does not give a half of it away
    let mut h = f.host();
    h.halves = Halves::default();
    fs::remove_file(f.root.join("sys/bus/usb/devices/3-7")).unwrap();
    align(&h, seat, std::slice::from_ref(&hub), None, |_| ()).unwrap();
    assert_eq!(named(&h), [other, hub]);
}

/// Who signs out keeps nothing open on the seat's devices: a webcam hangs from the USB 2 half of a
/// hub claimed by its USB 3 half, or is on the USB 2 port of a claimed connector.
#[test]
fn a_replug_takes_away_what_is_on_the_other_half() {
    let f = Fixture::new("halves");
    f.connector("hotplug", "hotplug");
    let (_, hub) = f.hub();
    // how often each half went while `c` was replugged
    let went = |c: Claim| f.replugging(["3-7", "4-5"], || replug(&f.host(), &c).unwrap());
    assert_eq!(went(hub), [1, 1]);
    // a USB 2 webcam in the connector: nothing on its other port
    fs::remove_file(f.root.join("sys/bus/usb/devices/4-5")).unwrap();
    assert_eq!(went(port("4-5")), [1, 0]);
}

/// The ports of a hub that a seat has: a USB 3 stick goes there on one bus, a keyboard on the other.
#[test]
fn a_port_of_a_hub_is_two_while_a_half_of_the_hub_is_off() {
    let f = Fixture::new("hubports");
    f.connector("hotplug", "hotplug");
    f.hub();
    f.port("usb3/3-7", "3-7.2", "unknown");
    f.port("usb4/4-5", "4-5.2", "unknown");
    f.peers("3-7.2", "4-5.2");
    let h = f.host();
    let seat = "seat-hyprseat-tv";
    let both = [port("3-7.2"), port("4-5.2")];
    // someone signs in: the rules are written again
    let rules = || {
        set_user(&h, seat, &both[..1], Some(1001)).unwrap();
        f.rules(seat)
    };
    assert_eq!(rules(), both);
    let on = f.off("4-5");
    assert_eq!(rules(), both, "its USB 3 half is off, the other is there");
    on();
    // a hub in the hub, claimed by its USB 2 half
    let inner = [id("3-7.2", "05e3", "0610"), id("4-5.2", "05e3", "0620")];
    for (hub, c, minor) in [("usb3/3-7", &inner[0], 306), ("usb4/4-5", &inner[1], 307)] {
        let (vendor, product) = c.kind.clone().unwrap();
        f.device(
            hub,
            &c.port,
            &vendor,
            &product,
            "removable",
            "09",
            (189, minor),
        );
    }
    assert_eq!(with_peer(&h, &inner[0]), inner);
    let _on = f.off("4-5");
    assert_eq!(with_peer(&h, &inner[0]), inner);
    // a hub of two halves has the ports that both have: 7 on one and 4 on the other
    let f = Fixture::new("hubports2");
    f.connector("hotplug", "hotplug");
    f.hub();
    f.port("usb3/3-7", "3-7.5", "unknown");
    assert_eq!(peer_port(&f.host(), "3-7.5"), None);
    resolve_claim(&f.host(), &port("3-7.5")).unwrap();
}

/// Hubs of two makes with the same chip for USB 2: each keeps its own USB 3 half. And however many
/// hubs a device that lies has been, the next one is learnt.
#[test]
fn a_half_of_a_hub_can_have_several_others() {
    let f = Fixture::new("hubmodels");
    f.port("usb3", "3-6", "hotplug");
    f.port("usb4", "4-2", "hotplug");
    f.peers("3-6", "4-2");
    f.connector("hotplug", "hotplug");
    let two = |port| id(port, "05e3", "0610");
    let three = [id("4-2", "05e3", "0612"), id("4-5", "05e3", "0626")];
    f.device("usb3", "3-6", "05e3", "0610", "removable", "09", (189, 300));
    f.device("usb4", "4-2", "05e3", "0612", "removable", "09", (189, 301));
    f.device("usb3", "3-7", "05e3", "0610", "removable", "09", (189, 302));
    f.device("usb4", "4-5", "05e3", "0626", "removable", "09", (189, 303));
    let mut h = f.host();
    let lies: Vec<Pair> = (0..200)
        .map(|n| ("1d6b:0002".to_string(), format!("ffff:{n:04x}")))
        .collect();
    h.halves = Halves::new(&lies);
    for d in list(&h).unwrap() {
        with_peer(&h, &Claim::device(&d.id));
    }
    let _on = (f.off("4-2"), f.off("4-5"));
    for (this, other) in [("3-6", &three[0]), ("3-7", &three[1])] {
        let named = with_peer(&h, &two(this));
        assert!(named.contains(other), "{named:?}");
        assert!(named.iter().all(|c| c.port == this || c.port == other.port));
        assert!(named.len() <= 3, "{named:?}");
    }
    assert!(h.halves.known().len() <= 200);
}

/// The half of a hub that is on a port the firmware calls built in is nobody's to take: the hub is
/// refused, and stays the main desktop's in part when that turns out later.
#[test]
fn a_half_that_is_built_in_is_never_taken() {
    let f = Fixture::new("builtinhalf");
    f.connector("hardwired", "hotplug");
    let seat = "seat-hyprseat-tv";
    let claim = [id("4-5", "2109", "0815")];
    // off as the seat starts, and never seen: only its port is judged
    isolate(&f.host(), seat, &claim, None).unwrap();
    let (built_in, _) = f.hub();
    let h = f.host();
    let refused = |r: Result<()>| assert!(matches!(r, Err(Error::Refused(_))), "{r:?}");
    refused(resolve_claim(&h, &claim[0]));
    refused(isolate(&h, "seat-hyprseat-other", &claim, None));
    let went = f.replugging(["3-7", "4-5"], || {
        refused(take(&h, "seat-hyprseat-other", &claim, &claim[0], None));
        align(&h, seat, &claim, None, |_| ()).unwrap();
        set_user(&h, seat, &claim, Some(1001)).unwrap();
        assert_eq!(f.rules(seat), claim);
        // what an earlier service took of it goes back
        let named = [rules(seat, &claim, None), rules(seat, &[built_in], None)];
        let named = named.map(|r| r.unwrap()).concat();
        fs::write(rules_path(&h, seat), named).unwrap();
        align(&h, seat, &claim, None, |_| ()).unwrap();
        assert_eq!(f.rules(seat), claim);
        release(&h, seat, &claim).unwrap();
    });
    assert_eq!(went, [1, 1]);
}

/// A USB-C connector whose USB 2 port is the chipset's and whose USB 3 port is the processor's: the
/// firmware says that they are in one place, the kernel links the ports of one controller only.
#[test]
fn a_connector_can_be_of_two_controllers() {
    let f = Fixture::new("usbc");
    let dir = |port: &str| f.port_dir(port);
    for (bus, port, speed, place) in [
        ("usb2", "2-1", "20000", "0x80000001"),
        ("usb2", "2-2", "20000", "0x80000000"),
        ("usb3", "3-1", "480", "0x80000001"),
        ("usb3", "3-2", "480", "0x80000000"),
        ("usb3", "3-3", "480", "0x80000003"),
        ("usb3", "3-4", "480", "0x80000003"),
        ("usb5", "5-1", "480", "0x00000000"),
        ("usb6", "6-1", "5000", "0x00000000"),
    ] {
        f.port(bus, port, "hotplug");
        write(&dir(port).join("location"), &format!("{place}\n"));
        let root = fs::canonicalize(f.root.join("sys/bus/usb/devices").join(bus)).unwrap();
        write(&root.join("speed"), &format!("{speed}\n"));
    }
    let h = f.host();
    assert_eq!(peer_port(&h, "3-1").as_deref(), Some("2-1"));
    assert_eq!(peer_port(&h, "2-1").as_deref(), Some("3-1"));
    // the same place for two ports of a kind, or none said, says nothing
    for alone in ["2-2", "3-2", "3-3", "3-4", "5-1", "6-1"] {
        assert_eq!(peer_port(&h, alone), None, "{alone}");
    }
    // a hub in it, and a port of the hub
    f.device("usb3", "3-1", "2109", "2817", "removable", "09", (189, 300));
    f.device("usb2", "2-1", "2109", "0817", "removable", "09", (189, 301));
    f.port("usb3/3-1", "3-1.2", "unknown");
    f.port("usb2/2-1", "2-1.2", "unknown");
    let halves = [id("3-1", "2109", "2817"), id("2-1", "2109", "0817")];
    assert_eq!(with_peer(&h, &halves[0]), halves);
    assert_eq!(peer_port(&h, "2-1.2").as_deref(), Some("3-1.2"));
    // the same place for more than two ports: whose the third is, nobody knows
    write(&dir("3-3").join("location"), "0x80000001\n");
    assert_eq!(peer_port(&h, "3-1"), None);
}

/// The service is another one after an update, and the USB 3 half of a seat's hub is off: the rules
/// written before name both halves, and what is on the other one is the seat's still.
#[test]
fn a_seats_rules_say_what_the_halves_of_its_hub_are() {
    let f = Fixture::new("fromrules");
    f.connector("hotplug", "hotplug");
    let (other, hub) = f.hub();
    let k = f.device(
        "usb3/3-7",
        "3-7.1",
        "046d",
        "c31c",
        "removable",
        "00",
        (189, 302),
    );
    let event = "3-7.1:1.0/0003:046D:C31C.0001/input/input1/event1";
    f.class_node(&k, event, "input/event1", (13, 65));
    write(&f.root.join("dev/input/event1"), "");
    let seat = "seat-hyprseat-tv";
    write(&f.root.join("udev/c13:65"), &format!("E:ID_SEAT={seat}\n"));
    let claim = std::slice::from_ref(&hub);
    set_user(&f.host(), seat, claim, Some(1001)).unwrap();
    let _on = f.off("4-5");
    let h = f.host();
    align(&h, seat, claim, Some(1001), |_| ()).unwrap();
    assert_eq!(seat_evdev(&h, seat, &hub).len(), 1, "its keyboard");
    set_user(&h, seat, claim, None).unwrap();
    assert_eq!(f.rules(seat), [other, hub]);
}

/// One device that does not go back does not keep another from the seat.
#[test]
fn what_is_missing_of_a_seat_comes_whatever_does_not_go_back() {
    let f = Fixture::new("alignall");
    f.connector("hotplug", "hotplug");
    f.port("usb3", "3-8", "hotplug");
    f.port("usb3", "3-9", "hotplug");
    let seat = "seat-hyprseat-tv";
    let moved = id("3-8", "046d", "c31c");
    set_user(&f.host(), seat, std::slice::from_ref(&moved), None).unwrap();
    // without the link to its port it cannot be replugged
    f.device("usb3", "3-8", "046d", "c31c", "removable", "00", (189, 310));
    let mouse = f.device("usb3", "3-9", "1532", "0098", "removable", "00", (189, 311));
    symlink(f.port_dir("3-9"), mouse.join("port")).unwrap();
    let went = f.replugging(["3-9"], || {
        let r = align(&f.host(), seat, &[id("3-9", "1532", "0098")], None, |_| ());
        assert!(matches!(r, Err(Error::Io(_))), "{r:?}");
    });
    assert_eq!(went, [1]);
}

/// Root's policy names the port of a device in a hub, or the hub's: with the hub off too.
#[test]
fn a_port_the_policy_names_is_allowed_while_its_hub_is_off() {
    let f = Fixture::new("policyport");
    f.port("usb5", "5-1", "unknown");
    f.port("usb5", "5-2", "hardwired");
    let hubs = [("5-1", 400), ("5-2", 401)];
    for (hub, minor) in hubs {
        f.device("usb5", hub, "05e3", "0608", "unknown", "09", (189, minor));
        f.port(&format!("usb5/{hub}"), &format!("{hub}.2"), "unknown");
    }
    let mut h = f.host();
    let judged = |h: &Host| {
        ["5-1.2", "5-1.3", "5-2.2"].map(|p| resolve_claim(h, &id(p, "046d", "c31c")).is_ok())
    };
    h.allow_ports = vec!["5-1.2".into(), "5-2.2".into()];
    assert_eq!(judged(&h), [true, false, true]);
    for (hub, _) in hubs {
        fs::remove_file(f.root.join("sys/bus/usb/devices").join(hub)).unwrap();
    }
    // the port of the second hub is known to be built in
    assert_eq!(judged(&h), [true, false, false]);
    h.allow_ports = vec!["5-1".into()];
    assert_eq!(judged(&h), [true, true, false]);
    // a USB 3 connector is two ports, and a hub in it two halves: either port is for both
    f.connector("unknown", "unknown");
    f.device("usb3", "3-7", "2109", "2815", "unknown", "09", (189, 402));
    f.device("usb4", "4-5", "2109", "0815", "unknown", "09", (189, 403));
    let all = [
        id("3-7", "2109", "2815"),
        id("4-5", "2109", "0815"),
        port("3-7"),
        port("4-5"),
    ];
    for (named, allowed) in [("3-7", true), ("4-5", true), ("5-1", false)] {
        h.allow_ports = vec![named.into()];
        for c in &all {
            assert_eq!(resolve_claim(&h, c).is_ok(), allowed, "{c}, {named} named");
        }
    }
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

#[test]
fn a_gaming_mouse_is_no_keyboard_and_a_knob_no_mouse_of_the_main_seats() {
    let f = Fixture::new("mouse-keys");
    let h = f.host();
    fs::create_dir_all(f.root.join("sys/class/input")).unwrap();
    let keys = "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\n";
    let moves = "E:ID_INPUT=1\nE:ID_INPUT_MOUSE=1\n";
    // a device with a mouse and a keyboard interface, in the order given
    let device = |port: &str, product: &str, name: &str, minor: u32, first: &str| {
        let d = f.device(
            "usb3",
            port,
            "046d",
            product,
            "removable",
            "00",
            (189, minor),
        );
        write(&d.join("product"), &format!("{name}\n"));
        let of = |what: &str| match what {
            "mouse" => (("03", "01", "02"), moves),
            _ => (("03", "01", "01"), keys),
        };
        let second = if first == "mouse" { "keys" } else { "mouse" };
        for (n, what) in [first, second].into_iter().enumerate() {
            let (class, props) = of(what);
            let n = n as u32 + (minor - 300) * 2;
            iface(&f, &d, port, n, class, props);
            let node = 100 + n + 10 * port.len() as u32;
            symlink(
                d.join(format!("{port}:1.{n}/input/input{node}/event{node}")),
                f.root.join(format!("sys/class/input/event{node}")),
            )
            .unwrap();
        }
    };
    let count = |h: &Host| {
        let m = main_inputs(h);
        (
            m.iter().filter(|i| i.keyboard).count(),
            m.iter().filter(|i| i.pointer).count(),
        )
    };
    let without =
        |port: &str, product: &str| main_loses(&main_inputs(&h), &[id(port, "046d", product)]);
    // one keyboard, and a mouse with keys for its macros
    device("3-1", "c07d", "Gaming Mouse G502", 300, "mouse");
    assert_eq!(count(&h), (0, 1));
    // (its knob moves a mouse)
    device("3-2", "c31c", "Wireless Keyboard", 301, "keys");
    assert_eq!(count(&h), (1, 1));
    assert_eq!(
        without("3-2", "c31c"),
        Some("keyboard"),
        "nobody types on a mouse"
    );
    assert_eq!(
        without("3-1", "c07d"),
        Some("pointer"),
        "nor points with a knob"
    );
    // a mouse that may have a keyboard, by its name, is not one to be left with: a wireless one on its
    // cable, a receiver, whichever it names first; or one with no name
    device("3-3", "c539", "Wireless Gaming Mouse", 302, "mouse");
    device("3-4", "c53a", "Lightspeed Receiver", 303, "mouse");
    device("3-5", "c540", "", 304, "mouse");
    assert_eq!(count(&h), (4, 4));
    assert_eq!(without("3-2", "c31c"), Some("keyboard"));
    assert_eq!(without("3-4", "c53a"), None);
    // without another, it counts: it may be the only one
    fs::remove_file(f.root.join("sys/class/input/event132")).unwrap();
    assert_eq!(count(&h), (3, 4));
    let doubtful = ["3-3", "3-4", "3-5"].map(port);
    assert_eq!(main_loses(&main_inputs(&h), &doubtful), Some("keyboard"));
    assert_eq!(main_loses(&main_inputs(&h), &doubtful[..2]), None);
    // a set with one receiver has both
    device("3-6", "c534", "USB Receiver", 305, "keys");
    device("3-7", "c535", "Mouse and Keyboard Combo", 306, "mouse");
    assert_eq!(count(&h), (5, 6));
    assert_eq!(without("3-6", "c534"), None);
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

/// The name is the device's to choose, and it is shown on a line with other words.
#[test]
fn names_do_not_break_the_line_nor_turn_the_text_around() {
    let f = Fixture::new("names");
    let h = f.host();
    let k = bt_hid(
        &f,
        "virtual/misc/uhid",
        "0005:1234:5678.0001",
        "02:00:00:5e:00:01",
        20,
        "E:ID_INPUT=1\nE:ID_INPUT_KEYBOARD=1\n",
    );
    let u = f.device("usb3", "3-1", "1234", "5678", "removable", "00", (189, 300));
    let called = |name: &[u8]| -> Vec<String> {
        let mut uevent = b"HID_ID=0005:00001234:00005678\nHID_NAME=".to_vec();
        uevent.extend_from_slice(name);
        uevent.extend_from_slice(b"\nHID_UNIQ=02:00:00:5e:00:01\n");
        fs::write(k.join("uevent"), uevent).unwrap();
        fs::write(u.join("product"), name).unwrap();
        list(&h).unwrap().into_iter().map(|d| d.name).collect()
    };
    let odd = "Test\u{202e} keys\u{2066}\u{2028}\u{7} \u{1f469}\u{200d}\u{1f4bb}";
    let shown = "Test keys \u{1f469}\u{200d}\u{1f4bb}";
    assert_eq!(called(odd.as_bytes()), [shown, shown]);
    // cut by the kernel inside a character: it is still there
    let cut = &"\u{e9}".repeat(70).into_bytes()[..127];
    let names = called(cut);
    assert_eq!(names.len(), 2);
    assert!(names[1].starts_with("\u{e9}\u{e9}"), "{names:?}");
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
