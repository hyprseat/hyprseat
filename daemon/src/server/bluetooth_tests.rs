//! The daemon with Bluetooth devices, on a computer made up for each test: its `/sys`, its `/dev`,
//! udev's records and BlueZ's directory, all of the test's own. Names and addresses are invented.

use super::*;
use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, DirBuilderExt, OpenOptionsExt};
use std::time::Instant;

const ADAPTER: &str = "00:11:22:33:44:55";
const KEYBOARD: &str = "bt:02:00:00:5e:00:03";
const MOUSE: &str = "bt:02:00:00:5e:00:04";
const SPARE: &str = "bt:02:00:00:5e:00:05";
const OWN: &str = "bt:02:00:00:5e:00:09";
/// Paired with nothing, held by nobody.
const NOBODYS: &str = "bt:02:00:00:5e:00:99";
const CLASS_KEYBOARD: &str = "0x002540";
const CLASS_MOUSE: &str = "0x002580";

struct Computer {
    root: PathBuf,
    d: Arc<Daemon>,
}

impl Drop for Computer {
    fn drop(&mut self) {
        self.d.quitting.store(true, Ordering::SeqCst);
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn root() -> unix::Peer {
    peer("root")
}

fn peer(user: &str) -> unix::Peer {
    let u = User::by_name(user).unwrap();
    unix::Peer {
        pid: 1,
        uid: u.uid,
        gid: u.gid,
    }
}

impl Computer {
    fn new(name: &str) -> Computer {
        let root = std::env::temp_dir().join(format!("hyprseat-bt-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in [
            "sys/bus/usb/devices",
            "sys/bus/hid/devices",
            "sys/class/input",
            "udev",
            "rules",
            "proc",
            "dev",
            "run",
        ] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let host = input::Host {
            sys: root.join("sys"),
            dev: root.join("dev"),
            proc_: root.join("proc"),
            udev_data: root.join("udev"),
            rules_dir: root.join("rules"),
            udevadm: None,
            allow_ports: Vec::new(),
            broker: None,
            halves: Default::default(),
        };
        let storage = storage::Config {
            user_media: root.join("media"),
            ..storage::Config::system(&root.join("run"))
        };
        let cfg = Config {
            storage: Some(storage::Storage::new(storage, host.clone()).unwrap()),
            host,
            run_dir: root.join("run"),
            polkit_rules: None,
            bus_policy: None,
            setups: None,
            memory: None,
            bluetooth: None,
            panel: None,
            login_screen: None,
            ..default_config()
        };
        let policy = Policy {
            admins: vec!["root".into()],
            users: vec!["nobody".into(), "daemon".into()],
            ..Default::default()
        };
        // of whoever runs the tests: the daemon's own take only root's
        let pairings = Pairings::of_tests(root.join("bluetooth"), &[ADAPTER]);
        Computer {
            d: Daemon::with(cfg, policy, None, pairings),
            root,
        }
    }

    /// Paired, as BlueZ writes it down; `class`: what the device says it is.
    fn pair(&self, claim: &str, name: &str, class: &str) {
        let dir = self.info(claim);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .unwrap();
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join("info"))
            .unwrap()
            .write_all(
                format!("[General]\nName={name}\nClass={class}\n[LinkKey]\nKey=00\n").as_bytes(),
            )
            .unwrap();
    }

    fn unpair(&self, claim: &str) {
        fs::remove_dir_all(self.info(claim)).unwrap();
    }

    fn info(&self, claim: &str) -> PathBuf {
        let address = claim.trim_start_matches("bt:").to_uppercase();
        self.root.join("bluetooth").join(ADAPTER).join(address)
    }

    /// Connected, as the kernel and udev show it: `what` is udev's word for it. Its node is a pipe,
    /// for the test to press its keys (`press`).
    fn connect(&self, claim: &str, name: &str, what: &str) {
        let (hid, n) = Self::hid(claim);
        let address = claim.trim_start_matches("bt:");
        let dir = self.root.join("sys/devices/virtual/misc/uhid").join(&hid);
        let input = dir.join(format!("input/input{n}"));
        let event = input.join(format!("event{n}"));
        put(&input.join("id/bustype"), "0005\n");
        put(&input.join("uniq"), &format!("{address}\n"));
        put(&event.join("dev"), &format!("13:{n}\n"));
        put(
            &event.join("uevent"),
            &format!("MAJOR=13\nMINOR={n}\nDEVNAME=input/event{n}\n"),
        );
        let node = self.root.join(format!("dev/input/event{n}"));
        fs::create_dir_all(node.parent().unwrap()).unwrap();
        let path = CString::new(node.as_os_str().as_bytes()).unwrap();
        // SAFETY: a path of ours.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        put(
            &self.root.join(format!("udev/c13:{n}")),
            &format!("E:ID_INPUT=1\nE:{what}=1\n"),
        );
        symlink(&event, self.root.join(format!("sys/class/input/event{n}"))).unwrap();
        put(
            &dir.join("uevent"),
            &format!("HID_ID=0005:00001234:00005678\nHID_NAME={name}\nHID_UNIQ={address}\n"),
        );
        symlink(&dir, self.root.join("sys/bus/hid/devices").join(&hid)).unwrap();
    }

    /// Turned off.
    fn disconnect(&self, claim: &str) {
        let (hid, n) = Self::hid(claim);
        fs::remove_file(self.root.join("sys/bus/hid/devices").join(&hid)).unwrap();
        for p in ["sys/class/input/event", "dev/input/event", "udev/c13:"] {
            fs::remove_file(self.root.join(format!("{p}{n}"))).unwrap();
        }
        fs::remove_dir_all(self.root.join("sys/devices/virtual/misc/uhid").join(hid)).unwrap();
    }

    fn hid(claim: &str) -> (String, u32) {
        let n = u32::from_str_radix(claim.rsplit(':').next().unwrap(), 16).unwrap();
        (format!("0005:1234:5678.{n:04X}"), 64 + n)
    }

    /// KEY_A pressed on it, if anyone listens. The end of the pipe is to be kept: once it closes,
    /// the device looks unplugged, and what was pressed is lost with it.
    fn press(&self, claim: &str) -> Option<fs::File> {
        let node = format!("dev/input/event{}", Self::hid(claim).1);
        let mut event = vec![0u8; std::mem::size_of::<libc::timeval>()];
        event.extend(1u16.to_ne_bytes());
        event.extend(30u16.to_ne_bytes());
        event.extend(1i32.to_ne_bytes());
        let mut node = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(self.root.join(node))
            .ok()?;
        node.write_all(&event).ok()?;
        Some(node)
    }

    /// A running seat with `user` signed in, that does what the daemon asks of it.
    fn seat(&self, name: &str, user: &str, claims: &[&str]) {
        let live = Arc::new(Live::default());
        *live.user.lock().unwrap() = Some(user.into());
        let (stop, wake, control) = (pipe().unwrap(), pipe().unwrap(), pipe().unwrap());
        self.d.seats.lock().unwrap().insert(
            seat::seat_id(name).unwrap(),
            Entry {
                spec: Spec {
                    name: seat::seat_id(name).unwrap(),
                    user: User::by_name(user),
                    outputs: vec![],
                    devices: claims.iter().map(|c| parse_device(c).unwrap()).collect(),
                    owner: 0,
                },
                state: State::Running {
                    stop: stop.1,
                    wake: wake.1,
                    control: control.1,
                    live: Arc::clone(&live),
                },
            },
        );
        let live = Arc::downgrade(&live);
        thread::spawn(move || {
            let _ends = (stop.0, wake.0, control.0);
            while let Some(live) = live.upgrade() {
                for (_, answer) in live.requests.lock().unwrap().waiting.drain(..) {
                    let _ = answer.send(Ok(()));
                }
                drop(live);
                thread::sleep(Duration::from_millis(2));
            }
        });
    }

    fn devices(&self) -> Vec<Device> {
        self.d.handle(root(), Op::Devices, vec![]).devices.unwrap()
    }

    fn device(&self, claim: &str) -> Device {
        let list = self.devices();
        let found: Vec<&Device> = list.iter().filter(|d| d.id == claim).collect();
        assert_eq!(found.len(), 1, "{claim} in {list:?}");
        found[0].clone()
    }

    /// What `assign` answers: why not, or nothing.
    fn assign(&self, claim: &str, seat: &str) -> Option<String> {
        let op = Op::Assign {
            device: claim.into(),
            seat: Some(seat.into()),
        };
        self.d.handle(root(), op, vec![]).error.map(|e| e.message)
    }

    /// Whether `start` would take them, or a setup that starts by itself.
    fn start(&self, claims: &[&str], by_itself: bool) -> Result<(), String> {
        let claims: Vec<String> = claims.iter().map(|c| c.to_string()).collect();
        let outputs = ["HDMI-A-9".to_string()];
        let r = (self.d).authorize(root(), "new", Some("nobody"), &outputs, &claims, by_itself);
        self.d.seats.lock().unwrap().remove("seat-hyprseat-new");
        r.map(|_| ())
    }
}

const NO_KEYBOARD: &str = "that would leave the main seat without a keyboard: its last one stays";

#[test]
fn the_main_seats_last_keyboard_stays_while_it_is_off() {
    let c = Computer::new("last");
    c.pair(KEYBOARD, "Test Keyboard", CLASS_KEYBOARD);
    c.pair(MOUSE, "Test Mouse", CLASS_MOUSE);
    c.connect(KEYBOARD, "Test Keyboard", "ID_INPUT_KEYBOARD");
    c.connect(MOUSE, "Test Mouse", "ID_INPUT_MOUSE");
    c.seat("tv", "daemon", &[]);
    let refused = |when: &str| {
        let d = c.device(KEYBOARD);
        assert_eq!(
            (d.last.as_deref(), d.selectable),
            (Some("keyboard"), false),
            "{when}"
        );
        assert_eq!(
            c.assign(KEYBOARD, "tv").as_deref(),
            Some(NO_KEYBOARD),
            "{when}"
        );
        assert_eq!(
            c.start(&[KEYBOARD], false),
            Err(NO_KEYBOARD.into()),
            "{when}"
        );
    };
    refused("on");
    // it sleeps; the mouse is still there
    c.disconnect(KEYBOARD);
    assert!(!c.device(KEYBOARD).present);
    refused("off");
    // not the one of a setup that starts by itself: nothing may be awake yet
    assert_eq!(c.start(&[KEYBOARD], true), Ok(()));
    // nor to be shared away
    let share = |with: &str| {
        let op = Op::Share {
            device: KEYBOARD.into(),
            with: vec![with.into()],
        };
        c.d.handle(root(), op, vec![]).error.map(|e| e.message)
    };
    assert_eq!(share("tv").as_deref(), Some(NO_KEYBOARD));
    // another that is off too: either may go, not both
    c.pair(SPARE, "Spare Keyboard", CLASS_KEYBOARD);
    for one in [KEYBOARD, SPARE] {
        let d = c.device(one);
        assert_eq!((d.last, d.selectable), (None, true), "{one}");
        assert_eq!(c.start(&[one], false), Ok(()));
    }
    assert_eq!(c.start(&[KEYBOARD, SPARE], false), Err(NO_KEYBOARD.into()));
    assert_eq!(c.assign(SPARE, "tv"), None);
    refused("the other is a seat's");
    // the main seat has another, connected: any that is off may go
    c.connect(OWN, "Own Keyboard", "ID_INPUT_KEYBOARD");
    let d = c.device(KEYBOARD);
    assert_eq!((d.last, d.selectable), (None, true));
    assert_eq!(c.assign(KEYBOARD, "tv"), None);
    // nor is it about what the main seat never had: no mouse is connected, none is paired but one
    c.disconnect(MOUSE);
    assert_eq!(c.device(MOUSE).last.as_deref(), Some("pointer"));
    assert_eq!(c.device(OWN).last.as_deref(), Some("keyboard"));
}

#[test]
fn a_seats_device_keeps_its_name_and_says_when_it_is_paired_no_more() {
    let c = Computer::new("unpaired");
    c.connect(OWN, "Own Keyboard", "ID_INPUT_KEYBOARD");
    c.pair(KEYBOARD, "Test Keyboard", CLASS_KEYBOARD);
    // not a keyboard or a mouse: given by its address
    c.pair(SPARE, "Test Gamepad", "0x002508");
    c.seat("tv", "daemon", &[]);
    assert_eq!(c.assign(KEYBOARD, "tv"), None);
    assert_eq!(c.assign(SPARE, "tv"), None);
    // before anyone lists it
    c.unpair(KEYBOARD);
    let d = c.device(KEYBOARD);
    assert_eq!(
        (d.name.as_str(), d.seat.as_deref(), d.unpaired),
        ("Test Keyboard", Some("tv"), true)
    );
    assert_eq!(d.kinds, ["keyboard"]);
    let d = c.device(SPARE);
    assert_eq!((d.name.as_str(), d.unpaired), ("Test Gamepad", false));
    assert_eq!(d.kinds, ["other"]);
    // paired again; on, whether BlueZ has it paired or not
    c.pair(KEYBOARD, "Test Keyboard", CLASS_KEYBOARD);
    assert!(!c.device(KEYBOARD).unpaired);
    c.unpair(KEYBOARD);
    c.connect(KEYBOARD, "Test Keyboard", "ID_INPUT_KEYBOARD");
    let d = c.device(KEYBOARD);
    assert!(d.present && !d.unpaired);
}

/// Whether a seat holds a device is for root, admins and whoever sits there.
#[test]
fn a_stranger_is_answered_the_same_about_any_address() {
    let c = Computer::new("stranger");
    c.pair(KEYBOARD, "Test Keyboard", CLASS_KEYBOARD);
    c.seat("tv", "daemon", &[]);
    let answers = |claim: &str| -> Vec<String> {
        let device = claim.to_string();
        let seat = Some("tv".to_string());
        [
            Op::Assign {
                device: device.clone(),
                seat,
            },
            Op::Assign {
                device: device.clone(),
                seat: None,
            },
            Op::Share {
                device: device.clone(),
                with: vec!["seat0".into()],
            },
            Op::Identify {
                exclude: vec![device.clone()],
                seconds: Some(1),
                held: true,
            },
            Op::Eject {
                device: device.clone(),
                force: false,
                user: None,
                wait: false,
            },
            Op::Mount {
                device: device.clone(),
            },
            Op::Unlock {
                device: device.clone(),
                volume: None,
                passphrase: api::Passphrase("x".into()),
            },
            Op::Format {
                device: device.clone(),
                fs: None,
                label: None,
                disk: None,
            },
        ]
        .into_iter()
        .map(|op| {
            let e = c.d.handle(peer("nobody"), op, vec![]).error.unwrap();
            e.message.replace(claim, "it")
        })
        .collect()
    };
    let nobodys = answers(KEYBOARD);
    assert_eq!(nobodys[6..], ["it is not yours", "it is not yours"]);
    assert_eq!(nobodys, answers(NOBODYS));
    c.d.seats.lock().unwrap().clear();
    c.seat("tv", "daemon", &[KEYBOARD]);
    assert_eq!(nobodys, answers(KEYBOARD), "a seat holds it");
    assert_eq!(nobodys, answers(NOBODYS));
    let seen =
        c.d.handle(peer("nobody"), Op::Devices, vec![])
            .devices
            .unwrap();
    assert!(seen.is_empty(), "{seen:?}");
    // an admin is told why
    let op = Op::Format {
        device: NOBODYS.into(),
        fs: None,
        label: None,
        disk: None,
    };
    let e = c.d.handle(root(), op, vec![]).error.unwrap();
    assert_eq!(e.message, format!("{NOBODYS} is not on a seat that runs"));
}

#[test]
fn whoever_sits_there_is_told_when_the_device_is_not_there_yet() {
    let c = Computer::new("notice");
    c.connect(OWN, "Own Keyboard", "ID_INPUT_KEYBOARD");
    c.pair(KEYBOARD, "Test Keyboard", CLASS_KEYBOARD);
    c.pair(SPARE, "Spare Keyboard", CLASS_KEYBOARD);
    c.connect(SPARE, "Spare Keyboard", "ID_INPUT_KEYBOARD");
    c.seat("tv", "daemon", &[]);
    assert_eq!(c.assign(KEYBOARD, "tv"), None);
    assert_eq!(c.assign(SPARE, "tv"), None);
    let op = Op::Assign {
        device: KEYBOARD.into(),
        seat: None,
    };
    assert!(c.d.handle(root(), op, vec![]).error.is_none());
    let told: Vec<(String, String, Option<bool>)> =
        (c.d.notices.of(peer("daemon").uid).into_iter())
            .map(|n| (n.kind, n.name, n.present))
            .collect();
    let notice = |kind: &str, name: &str, present| (kind.to_string(), name.to_string(), present);
    assert_eq!(
        told,
        [
            notice("device-added", "Test Keyboard", Some(false)),
            notice("device-added", "Spare Keyboard", None),
            notice("device-removed", "Test Keyboard", None),
        ]
    );
}

#[test]
fn a_keyboard_turned_on_while_it_listens_is_heard() {
    let c = Computer::new("listen");
    c.connect(OWN, "Own Keyboard", "ID_INPUT_KEYBOARD");
    c.pair(KEYBOARD, "Test Keyboard", CLASS_KEYBOARD);
    let identify = |seconds: u32| {
        let op = Op::Identify {
            exclude: vec![],
            seconds: Some(seconds),
            held: false,
        };
        let r = c.d.handle(root(), op, vec![]);
        assert!(r.error.is_none(), "{r:?}");
        r.identified
    };
    // the main seat's only keyboard is not one to take: nothing to hear, for all the time asked
    let t = Instant::now();
    assert_eq!(identify(1), None);
    assert!(t.elapsed() >= Duration::from_secs(1), "{:?}", t.elapsed());
    let found = thread::scope(|s| {
        let found = s.spawn(|| identify(20));
        thread::sleep(Duration::from_millis(200));
        c.connect(KEYBOARD, "Test Keyboard", "ID_INPUT_KEYBOARD");
        let mut pressed = Vec::new();
        while !found.is_finished() {
            thread::sleep(Duration::from_millis(100));
            pressed.extend(c.press(KEYBOARD));
        }
        found.join().unwrap()
    })
    .expect("not heard");
    assert_eq!(
        (
            found.device.as_str(),
            found.name.as_str(),
            found.kind.as_str()
        ),
        (KEYBOARD, "Test Keyboard", "keyboard")
    );
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}
