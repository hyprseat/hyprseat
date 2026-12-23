//! What a seat claims of the USB tree (`Claim`): a port, and optionally the kind of device that
//! must be on it; the claim covers the whole subtree (a hub and everything plugged into it), with
//! every node the kernel gives it, of any subsystem (usbfs, input, hidraw, sound, video, block...).
//! See docs/design/m4.md.
//!
//! A claim is isolated for a seat by a runtime udev rule that moves its nodes off seat0 and makes
//! them root's (or, for what systemd would grant a seat's user, `uaccess`, the seat user's),
//! followed by a software unplug of its port: the device enumerates again as a new device, so every
//! descriptor opened before (by the desktop, or anyone else) belongs to a device that no longer
//! exists. Releasing it removes the rule and unplugs the port again. The physical device never
//! needs to be reconnected, and nothing above its port (hub, controller) is touched.
//!
//! Built-in devices are never claimed: a claim must sit below a removable device (an external
//! hub), or be a removable device or a hot-plug port itself. A port the firmware says nothing about
//! ("unknown") is refused unless root's policy names it.
//!
//! A Bluetooth keyboard or mouse (already paired) is claimed by its address: the rules match its
//! input devices and raw HID nodes by it, and the drivers of its HID devices are bound again in
//! place of the unplug, so the connection stays up.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

/// Where the kernel and udev state live. `Host::real()` is the running system; tests point it at
/// a fixture tree.
#[derive(Clone, Debug)]
pub struct Host {
    pub sys: PathBuf,
    pub dev: PathBuf,
    pub proc_: PathBuf,
    pub udev_data: PathBuf,
    pub rules_dir: PathBuf,
    /// `udevadm`, to reload rules, verify them and wait for events; None in fixtures.
    pub udevadm: Option<PathBuf>,
    /// Ports root allows although the firmware does not report them removable (never fixed ones).
    pub allow_ports: Vec<String>,
    /// The audio broker's uid: the sound cards of shared devices are its own.
    pub broker: Option<u32>,
}

/// The daemon's own seat, where shared devices are.
pub const SHARED_SEAT: &str = "seat-hyprseat-shared";

/// Who owns the nodes systemd would grant a seat's user (`uaccess`): the seat's user (nobody:
/// root's); of sound cards, the audio broker instead if set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Owners {
    pub user: Option<u32>,
    pub sound: Option<u32>,
}

impl From<Option<u32>> for Owners {
    fn from(user: Option<u32>) -> Owners {
        Owners { user, sound: None }
    }
}

impl Owners {
    /// The owners of `seat`'s nodes: shared devices' sound cards are the broker's.
    fn of(host: &Host, seat: &str, user: Option<u32>) -> Owners {
        Owners {
            user,
            sound: if seat == SHARED_SEAT {
                host.broker
            } else {
                None
            },
        }
    }
}

impl Host {
    pub fn real() -> Self {
        Host {
            sys: "/sys".into(),
            dev: "/dev".into(),
            proc_: "/proc".into(),
            udev_data: "/run/udev/data".into(),
            rules_dir: "/run/udev/rules.d".into(),
            udevadm: Some("/usr/bin/udevadm".into()),
            allow_ports: Vec::new(),
            broker: None,
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// The request is not acceptable (unknown or hardwired device, bad seat name...).
    Refused(String),
    /// The device did not go away or come back in time.
    Timeout(String),
    /// The postcondition does not hold; every violation found.
    Verify(Vec<String>),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused(m) => write!(f, "refused: {m}"),
            Error::Timeout(m) => write!(f, "timeout: {m}"),
            Error::Verify(v) => write!(f, "verification failed: {}", v.join("; ")),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// A USB device as the kernel names it: its port path (`3-7`, `1-2.4`), which survives a
/// re-enumeration, and its vendor:product, which makes sure it is still the same kind of device.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UsbId {
    pub port: String,
    pub vendor: String,
    pub product: String,
}

impl fmt::Display for UsbId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}:{})", self.port, self.vendor, self.product)
    }
}

/// What a seat claims: the USB subtree at `port`; with `kind` (vendor, product), only while that
/// kind of device is on the port. Written `3-7` (a port) or `3-7:1532:0098` (a device, or a hub
/// with everything plugged into it). A Bluetooth device is claimed by its address, wherever it
/// connects through: its `port` is `bt:<address>` (`bt:a4:c1:38:0e:5f:21`), with no kind.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Claim {
    pub port: String,
    pub kind: Option<(String, String)>,
}

/// The address in a Bluetooth device's `port` (`bt:<address>`).
pub fn bt_address(port: &str) -> Option<&str> {
    port.strip_prefix("bt:")
}

impl Claim {
    pub fn parse(s: &str) -> Option<Claim> {
        if let Some(a) = bt_address(s) {
            let c = Claim {
                port: format!("bt:{}", a.to_ascii_lowercase()),
                kind: None,
            };
            return check_claim(&c).ok().map(|_| c);
        }
        let mut it = s.split(':');
        let port = it.next()?.to_string();
        let kind = match (it.next(), it.next(), it.next()) {
            (None, ..) => None,
            (Some(v), Some(p), None) => Some((v.to_string(), p.to_string())),
            _ => return None,
        };
        let c = Claim { port, kind };
        check_claim(&c).ok().map(|_| c)
    }

    pub fn device(id: &UsbId) -> Claim {
        Claim {
            port: id.port.clone(),
            // a Bluetooth address is the device itself
            kind: bt_address(&id.port)
                .is_none()
                .then(|| (id.vendor.clone(), id.product.clone())),
        }
    }

    /// The Bluetooth device's address, for a Bluetooth claim.
    pub fn bluetooth(&self) -> Option<&str> {
        bt_address(&self.port)
    }

    /// The port is this claim's or below it.
    pub fn covers(&self, port: &str) -> bool {
        port == self.port
            || port
                .strip_prefix(self.port.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
    }

    /// Two claims that could hold the same device. Two kinds of device on one port never can: only
    /// one is plugged there at a time (a Yeti for one seat, a webcam for another).
    pub fn overlaps(&self, other: &Claim) -> bool {
        if let (Some(a), Some(b)) = (&self.kind, &other.kind) {
            if self.port == other.port && a != b {
                return false;
            }
        }
        self.covers(&other.port) || other.covers(&self.port)
    }

    /// The device on the port, if one is there and it is of the claimed kind.
    pub fn matches(&self, dev: &UsbDevice) -> bool {
        dev.id.port == self.port
            && self
                .kind
                .as_ref()
                .is_none_or(|(v, p)| dev.id.vendor == *v && dev.id.product == *p)
    }
}

impl fmt::Display for Claim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            Some((v, p)) => write!(f, "{}:{v}:{p}", self.port),
            None => write!(f, "{}", self.port),
        }
    }
}

/// The kernel's `removable` attribute, from the firmware's description of the port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removable {
    Removable,
    Fixed,
    Unknown,
}

/// A device a claim can hold. On USB: what is on `id.port`. A Bluetooth input device connected
/// now has `bt:<address>` for a port, the vendor and product it says it is, and its (first) HID
/// device for `sysfs`.
#[derive(Clone, Debug)]
pub struct UsbDevice {
    pub id: UsbId,
    pub name: String,
    pub removable: Removable,
    pub sysfs: PathBuf,
    pub hub: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NodeKind {
    Usbfs,
    Evdev,
    Mouse,
    Joystick,
    Hidraw,
    /// Anything else with a device node: sound, video, block, tty...
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Node {
    pub kind: NodeKind,
    pub path: PathBuf,
    pub major: u32,
    pub minor: u32,
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn valid_port(port: &str) -> bool {
    // <bus>-<port>[.<port>]*, digits only
    let Some((bus, path)) = port.split_once('-') else {
        return false;
    };
    !bus.is_empty()
        && bus.bytes().all(|b| b.is_ascii_digit())
        && !path.is_empty()
        && path
            .split('.')
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn valid_hex4(s: &str) -> bool {
    s.len() == 4
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Six lowercase hex pairs, as the kernel writes a Bluetooth address (`uniq`).
fn valid_bt(a: &str) -> bool {
    let parts: Vec<&str> = a.split(':').collect();
    parts.len() == 6
        && parts.iter().all(|p| {
            p.len() == 2
                && p.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

fn check_claim(c: &Claim) -> Result<()> {
    if let Some(a) = c.bluetooth() {
        return if valid_bt(a) && c.kind.is_none() {
            Ok(())
        } else {
            Err(Error::Refused(format!("malformed claim {c}")))
        };
    }
    let kind_ok = c
        .kind
        .as_ref()
        .is_none_or(|(v, p)| valid_hex4(v) && valid_hex4(p));
    if valid_port(&c.port) && kind_ok {
        Ok(())
    } else {
        Err(Error::Refused(format!("malformed claim {c}")))
    }
}

/// Seat names as logind accepts them, restricted to ours: `seat-hyprseat-<name>`.
pub fn valid_seat(seat: &str) -> bool {
    let Some(name) = seat.strip_prefix("seat-hyprseat-") else {
        return false;
    };
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The HID devices of the Bluetooth device at `address` that have input devices now (none while
/// it is not connected, or while their driver is being bound again), sorted. Classic ones hang from
/// the adapter's connection, Low Energy ones from uhid (bluetoothd makes them).
fn hid_dirs(host: &Host, address: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = bt_hids(host)
        .into_iter()
        .filter(|(a, ..)| a == address)
        .map(|(_, dir, _)| dir)
        .collect();
    out.sort();
    out
}

/// Every Bluetooth HID device with input devices: its address, its directory, its uevent.
fn bt_hids(host: &Host) -> Vec<(String, PathBuf, BTreeMap<String, String>)> {
    let Ok(rd) = fs::read_dir(host.sys.join("bus/hid/devices")) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let dir = fs::canonicalize(e.path()).ok()?;
            let ev = parse_uevent(&dir.join("uevent"));
            // HID_ID is <bus>:<vendor>:<product>, bus 0005 Bluetooth
            ev.get("HID_ID")?.strip_prefix("0005:")?;
            let address = ev.get("HID_UNIQ")?.to_ascii_lowercase();
            (valid_bt(&address) && dir.join("input").is_dir()).then_some((address, dir, ev))
        })
        .collect()
}

/// The Bluetooth input device at `address`, if it is connected.
fn bt_device(host: &Host, address: &str) -> Option<UsbDevice> {
    let dir = hid_dirs(host, address).into_iter().next()?;
    let ev = parse_uevent(&dir.join("uevent"));
    let mut id = ev.get("HID_ID")?.split(':').skip(1);
    // 0000046D: the low four digits, as USB writes them
    let mut hex4 = || {
        let v = id.next()?.to_ascii_lowercase();
        Some(v[v.len().checked_sub(4)?..].to_string())
    };
    Some(UsbDevice {
        id: UsbId {
            port: format!("bt:{address}"),
            vendor: hex4()?,
            product: hex4()?,
        },
        name: ev.get("HID_NAME").cloned().unwrap_or_default(),
        removable: Removable::Removable,
        sysfs: dir,
        hub: false,
    })
}

fn device_at(host: &Host, port: &str) -> Option<UsbDevice> {
    if let Some(a) = bt_address(port) {
        return bt_device(host, a);
    }
    let link = host.sys.join("bus/usb/devices").join(port);
    let vendor = read_trim(&link.join("idVendor"))?;
    let product = read_trim(&link.join("idProduct"))?;
    Some(UsbDevice {
        id: UsbId {
            port: port.to_string(),
            vendor,
            product,
        },
        name: read_trim(&link.join("product")).unwrap_or_default(),
        removable: match read_trim(&link.join("removable")).as_deref() {
            Some("removable") => Removable::Removable,
            Some("fixed") => Removable::Fixed,
            _ => Removable::Unknown,
        },
        hub: read_trim(&link.join("bDeviceClass")).as_deref() == Some("09"),
        sysfs: fs::canonicalize(&link).unwrap_or(link),
    })
}

/// Every USB device, hubs included, sorted by port; then the Bluetooth input devices connected now,
/// by address.
pub fn list(host: &Host) -> io::Result<Vec<UsbDevice>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(host.sys.join("bus/usb/devices"))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if !valid_port(&name) {
            continue; // root hubs (usbN) and interfaces (3-7:1.0)
        }
        if let Some(d) = device_at(host, &name) {
            out.push(d);
        }
    }
    let addresses: BTreeSet<String> = bt_hids(host).into_iter().map(|(a, ..)| a).collect();
    out.extend(addresses.iter().filter_map(|a| bt_device(host, a)));
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// The port's own directory under its hub (`.../usb3-port7`, `.../3-1-port2`), present with or
/// without a device on it.
fn port_dir(host: &Host, port: &str) -> Option<PathBuf> {
    let (parent, n) = match port.rsplit_once('.') {
        Some((parent, n)) => (parent.to_string(), n),
        None => {
            let (bus, n) = port.split_once('-')?;
            (format!("usb{bus}"), n)
        }
    };
    let hub = host.sys.join("bus/usb/devices").join(&parent);
    let iface = match parent.strip_prefix("usb") {
        Some(bus) => format!("{bus}-0:1.0"),
        None => format!("{parent}:1.0"),
    };
    let dir = hub.join(iface).join(format!("{parent}-port{n}"));
    dir.exists().then_some(dir)
}

/// The port a port shares its connector with: a USB 3 connector is a USB 2 port and a USB 3 port,
/// on two buses (`usb3-port6` and `usb4-port2`), and what is plugged there shows up on either.
pub fn peer_port(host: &Host, port: &str) -> Option<String> {
    let peer = fs::canonicalize(port_dir(host, port)?.join("peer")).ok()?;
    let name = peer.file_name()?.to_str()?;
    let (parent, n) = name.rsplit_once("-port")?;
    let p = match parent.strip_prefix("usb") {
        Some(bus) => format!("{bus}-{n}"),
        None => format!("{parent}.{n}"),
    };
    valid_port(&p).then_some(p)
}

/// The other half of a USB 3 hub: one is a USB 3 hub and one a USB 2 hub, on the two ports of
/// one connector, and they are one box (what is plugged into it shows up on either).
pub fn peer_hub(host: &Host, dev: &UsbDevice) -> Option<UsbDevice> {
    if !dev.hub {
        return None;
    }
    device_at(host, &peer_port(host, &dev.id.port)?).filter(|p| p.hub)
}

/// A claim and what else it means: a port claim holds its connector, so its peer port too; a
/// hub's claim, its other half.
pub fn with_peer(host: &Host, c: &Claim) -> Vec<Claim> {
    let mut out = vec![c.clone()];
    match &c.kind {
        None => {
            if let Some(p) = peer_port(host, &c.port) {
                out.push(Claim {
                    port: p,
                    kind: None,
                });
            }
        }
        Some(_) => {
            if let Some(h) = device_at(host, &c.port)
                .filter(|d| c.matches(d))
                .and_then(|d| peer_hub(host, &d))
            {
                out.push(Claim::device(&h.id));
            }
        }
    }
    out
}

/// `claims` with their peers, once each.
pub fn with_peers(host: &Host, claims: &[Claim]) -> Vec<Claim> {
    let mut out: Vec<Claim> = Vec::new();
    for c in claims.iter().flat_map(|c| with_peer(host, c)) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// Whether a claim may be taken: below a removable device (an external hub), or itself a
/// removable device or a hot-plug port; an unknown one only if root's policy allows it.
pub fn resolve_claim(host: &Host, c: &Claim) -> Result<()> {
    check_claim(c)?;
    if c.bluetooth().is_some() {
        return Ok(()); // never built in; paired or not, connected or not
    }
    let here = device_at(host, &c.port);
    // a device claim may name a device not plugged in now (another may be on its port): what is
    // judged then is the port, as for a port claim
    if here.is_none() && port_dir(host, &c.port).is_none() {
        return Err(Error::Refused(format!("no port {}", c.port)));
    }
    // inside an external hub: everything below it can be plugged and unplugged
    let mut up = c.port.as_str();
    while let Some((parent, _)) = up.rsplit_once('.') {
        if device_at(host, parent).is_some_and(|d| d.removable == Removable::Removable) {
            return Ok(());
        }
        up = parent;
    }
    let allowed = || host.allow_ports.contains(&c.port);
    match here.map(|d| d.removable) {
        Some(Removable::Removable) => return Ok(()),
        Some(Removable::Fixed) => return Err(Error::Refused(format!("{c} is built in"))),
        _ => {}
    }
    let connect = port_dir(host, &c.port).and_then(|d| read_trim(&d.join("connect_type")));
    match connect.as_deref() {
        Some("hotplug") => Ok(()),
        Some("hardwired") | Some("not used") => {
            Err(Error::Refused(format!("{c}: a built-in port")))
        }
        _ if allowed() => Ok(()),
        _ => Err(Error::Refused(format!(
            "{c}: the firmware does not say whether its port is removable"
        ))),
    }
}

fn parse_uevent(p: &Path) -> BTreeMap<String, String> {
    fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            l.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect()
}

fn node_from(host: &Host, dir: &Path, kind: NodeKind) -> Option<Node> {
    let ev = parse_uevent(&dir.join("uevent"));
    let devname = ev.get("DEVNAME")?;
    if devname
        .split('/')
        .any(|c| c.is_empty() || c == "." || c == "..")
    {
        return None;
    }
    Some(Node {
        kind,
        path: host.dev.join(devname),
        major: ev.get("MAJOR")?.parse().ok()?,
        minor: ev.get("MINOR")?.parse().ok()?,
    })
}

fn kind_of(name: &str) -> Option<NodeKind> {
    let num = |p: &str| {
        name.strip_prefix(p)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if num("event") {
        Some(NodeKind::Evdev)
    } else if num("mouse") {
        Some(NodeKind::Mouse)
    } else if num("js") {
        Some(NodeKind::Joystick)
    } else if num("hidraw") {
        Some(NodeKind::Hidraw)
    } else {
        None
    }
}

/// Every device node of a USB device and of whatever is plugged into it (a hub's subtree): usbfs
/// nodes, and every node of every subsystem below them. Of a Bluetooth device, those of all its
/// HID devices.
pub fn nodes(host: &Host, dev: &UsbDevice) -> io::Result<Vec<Node>> {
    let mut out = Vec::new();
    if let Some(n) = node_from(host, &dev.sysfs, NodeKind::Usbfs) {
        out.push(n);
    }
    let mut stack = match bt_address(&dev.id.port) {
        Some(a) => hid_dirs(host, a),
        None => vec![dev.sysfs.clone()],
    };
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue; // symlinks (subsystem, driver, port...) lead out of the device
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = if valid_port(&name) {
                Some(NodeKind::Usbfs) // a device plugged into a hub
            } else {
                kind_of(&name)
            };
            if entry.path().join("dev").exists() {
                out.extend(node_from(
                    host,
                    &entry.path(),
                    kind.unwrap_or(NodeKind::Other),
                ));
            }
            stack.push(entry.path());
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// What a USB device is, for people: the first kind is the one to show it as, the others are
/// what else it does (a receiver is a keyboard and a mouse; a headset is audio and has keys).
/// Kinds: "hub", "keyboard", "pointer" (a mouse), "touchpad", "controller", "audio", "webcam",
/// "storage", "other". From its USB interfaces, and from udev's view of its input nodes.
pub fn kinds(host: &Host, dev: &UsbDevice) -> Vec<&'static str> {
    if dev.hub {
        return vec!["hub"];
    }
    const ORDER: [&str; 7] = [
        "keyboard",
        "pointer",
        "touchpad",
        "controller",
        "audio",
        "webcam",
        "storage",
    ];
    let mut found: BTreeSet<&'static str> = BTreeSet::new();
    // the boot protocol of the first HID interface: what the maker says the device is (a gaming
    // mouse also has a keyboard interface, for its macros)
    let mut boot: Option<&'static str> = None;
    let prefix = format!("{}:", dev.id.port);
    let mut ifaces: Vec<PathBuf> = fs::read_dir(&dev.sysfs)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    ifaces.sort();
    for i in &ifaces {
        match read_trim(&i.join("bInterfaceClass"))
            .unwrap_or_default()
            .as_str()
        {
            "01" => {
                found.insert("audio");
            }
            "0e" => {
                found.insert("webcam");
            }
            "08" => {
                found.insert("storage");
            }
            "03" if boot.is_none()
                && read_trim(&i.join("bInterfaceSubClass")).as_deref() == Some("01") =>
            {
                boot = match read_trim(&i.join("bInterfaceProtocol")).as_deref() {
                    Some("01") => Some("keyboard"),
                    Some("02") => Some("pointer"),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    for n in nodes(host, dev).unwrap_or_default() {
        if n.kind != NodeKind::Evdev {
            continue;
        }
        let rec = udev_record(host, &n);
        let on = |k: &str| rec.props.get(k).is_some_and(|v| v == "1");
        if on("ID_INPUT_KEYBOARD") {
            found.insert("keyboard");
        }
        if on("ID_INPUT_TOUCHPAD") {
            found.insert("touchpad");
        } else if on("ID_INPUT_MOUSE") || on("ID_INPUT_POINTINGSTICK") || on("ID_INPUT_TABLET") {
            found.insert("pointer");
        }
        if on("ID_INPUT_JOYSTICK") {
            found.insert("controller");
        }
    }
    // a controller or a webcam may have keys too: they come first; then the boot protocol
    let first = ["controller", "webcam"]
        .into_iter()
        .find(|k| found.contains(k))
        .or(boot.filter(|b| found.contains(b) || found.is_empty()));
    let mut out: Vec<&'static str> = first.into_iter().collect();
    out.extend(
        ORDER
            .iter()
            .copied()
            .filter(|k| found.contains(k) && Some(*k) != first),
    );
    if out.is_empty() {
        out.push("other");
    }
    out
}

/// The devices of a claim that are there now: the claimed device (or whatever is on a claimed
/// port), the root of the claimed subtree.
pub fn present(host: &Host, c: &Claim) -> Option<UsbDevice> {
    device_at(host, &c.port).filter(|d| c.matches(d))
}

/// A keyboard or pointer the main seat has: an input node no seat holds, of a real device (not a
/// virtual one: uinput, a remote desktop's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainInput {
    pub keyboard: bool,
    /// A mouse, touchpad, pointing stick or tablet.
    pub pointer: bool,
    /// The USB devices it hangs from, nearest first (its own, then the hubs up to the root):
    /// empty when it is not on USB (built in, PS/2, I2C, Bluetooth), where no USB claim reaches.
    pub usb: Vec<UsbId>,
    /// Its address, for a Bluetooth device.
    pub bt: Option<String>,
}

/// The address of a Bluetooth input device (`inputN`), from its bus and `uniq`.
fn input_bt(input: &Path) -> Option<String> {
    (read_trim(&input.join("id/bustype"))? == "0005").then_some(())?;
    let a = read_trim(&input.join("uniq"))?.to_ascii_lowercase();
    valid_bt(&a).then_some(a)
}

/// The main seat's keyboards and pointers now.
pub fn main_inputs(host: &Host) -> Vec<MainInput> {
    let Ok(rd) = fs::read_dir(host.sys.join("class/input")) else {
        return Vec::new();
    };
    let devices = host.sys.join("devices");
    let virt = fs::canonicalize(&devices)
        .unwrap_or(devices)
        .join("virtual");
    let mut out = Vec::new();
    for e in rd.flatten() {
        if kind_of(&e.file_name().to_string_lossy()) != Some(NodeKind::Evdev) {
            continue;
        }
        let Ok(dir) = fs::canonicalize(e.path()) else {
            continue;
        };
        // Bluetooth Low Energy devices are uhid's, so virtual ones too: they are real
        let bt = dir.parent().and_then(input_bt);
        if dir.starts_with(&virt) && bt.is_none() {
            continue;
        }
        let Some(node) = node_from(host, &dir, NodeKind::Evdev) else {
            continue;
        };
        let rec = udev_record(host, &node);
        if rec.props.get("ID_SEAT").is_some_and(|s| s != "seat0") {
            continue; // a seat's, or shared
        }
        let on = |k: &str| rec.props.get(k).is_some_and(|v| v == "1");
        let keyboard = on("ID_INPUT_KEYBOARD");
        let pointer = ["MOUSE", "TOUCHPAD", "POINTINGSTICK", "TABLET"]
            .iter()
            .any(|k| on(&format!("ID_INPUT_{k}")));
        if keyboard || pointer {
            let usb = dir
                .ancestors()
                .filter_map(|a| {
                    let port = a.file_name()?.to_str()?;
                    valid_port(port).then_some(())?;
                    Some(UsbId {
                        port: port.to_string(),
                        vendor: read_trim(&a.join("idVendor"))?,
                        product: read_trim(&a.join("idProduct"))?,
                    })
                })
                .collect();
            out.push(MainInput {
                keyboard,
                pointer,
                usb,
                bt,
            });
        }
    }
    out
}

/// What taking `claims` (with their peers) off the main seat would leave it without: "keyboard"
/// or "pointer", when it has one now and would have none. Its last ones stay, as its last screen
/// does: they are the way back in.
pub fn main_loses(main: &[MainInput], claims: &[Claim]) -> Option<&'static str> {
    let taken = |i: &MainInput| {
        claims.iter().any(|c| match c.bluetooth() {
            Some(a) => i.bt.as_deref() == Some(a),
            None => i.usb.iter().any(|id| {
                id.port == c.port
                    && c.kind
                        .as_ref()
                        .is_none_or(|(v, p)| id.vendor == *v && id.product == *p)
            }),
        })
    };
    let loses = |is: fn(&MainInput) -> bool| {
        main.iter().any(is) && !main.iter().any(|i| is(i) && !taken(i))
    };
    if loses(|i| i.keyboard) {
        Some("keyboard")
    } else if loses(|i| i.pointer) {
        Some("pointer")
    } else {
        None
    }
}

/// udev's view of a node: its properties and current tags.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UdevRecord {
    pub props: BTreeMap<String, String>,
    pub current_tags: BTreeSet<String>,
}

pub fn udev_record(host: &Host, node: &Node) -> UdevRecord {
    let mut rec = UdevRecord::default();
    let text = fs::read_to_string(
        host.udev_data
            .join(format!("c{}:{}", node.major, node.minor)),
    )
    .unwrap_or_default();
    for line in text.lines() {
        if let Some(kv) = line.strip_prefix("E:") {
            if let Some((k, v)) = kv.split_once('=') {
                rec.props.insert(k.to_string(), v.to_string());
            }
        } else if let Some(tag) = line.strip_prefix("Q:") {
            rec.current_tags.insert(tag.to_string());
        }
    }
    rec
}

/// What a node looks like on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeState {
    pub char_device: bool,
    pub rdev: (u32, u32),
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
    pub has_acl: bool,
}

fn has_acl(path: &Path) -> bool {
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return true;
    };
    let name = c"system.posix_acl_access";
    // SAFETY: both strings are NUL-terminated; a NULL buffer of size 0 only queries the size.
    let r = unsafe { libc::getxattr(c.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
    r >= 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ENODATA)
}

pub fn node_state(node: &Node) -> io::Result<NodeState> {
    let m = fs::metadata(&node.path)?;
    let rdev = m.rdev();
    Ok(NodeState {
        char_device: m.file_type().is_char_device(),
        rdev: (libc::major(rdev), libc::minor(rdev)),
        uid: m.uid(),
        gid: m.gid(),
        mode: m.mode() & 0o7777,
        has_acl: has_acl(&node.path),
    })
}

/// A device node as a file: the device it stands for and the inode it is. A node is created anew
/// when its device enumerates again, so descriptors of a previous generation, which may carry the
/// same (reused) device number, never match the current one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NodeIdentity {
    pub rdev: (u32, u32),
    pub dev: u64,
    pub ino: u64,
}

impl NodeIdentity {
    pub fn of(path: &Path) -> io::Result<Self> {
        let m = fs::metadata(path)?;
        Ok(NodeIdentity {
            rdev: (libc::major(m.rdev()), libc::minor(m.rdev())),
            dev: m.dev(),
            ino: m.ino(),
        })
    }
}

/// Processes holding a descriptor on any of these nodes: pid -> nodes.
pub fn holders(
    host: &Host,
    nodes: &BTreeSet<NodeIdentity>,
) -> BTreeMap<u32, BTreeSet<NodeIdentity>> {
    let mut out: BTreeMap<u32, BTreeSet<NodeIdentity>> = BTreeMap::new();
    let Ok(procs) = fs::read_dir(&host.proc_) else {
        return out;
    };
    for p in procs.flatten() {
        let Ok(pid) = p.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(fds) = fs::read_dir(p.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(m) = fs::metadata(fd.path()) else {
                continue;
            };
            if !m.file_type().is_char_device() {
                continue;
            }
            let id = NodeIdentity {
                rdev: (libc::major(m.rdev()), libc::minor(m.rdev())),
                dev: m.dev(),
                ino: m.ino(),
            };
            if nodes.contains(&id) {
                out.entry(pid).or_default().insert(id);
            }
        }
    }
    out
}

/// The isolation postcondition for one node: root-only, no ACL, assigned to `seat`, held by no
/// process other than the allowed ones. Returns every violation.
pub fn judge_isolated(
    node: &Node,
    st: &NodeState,
    rec: &UdevRecord,
    seat: &str,
    foreign_holders: &[u32],
    owners: impl Into<Owners>,
) -> Vec<String> {
    let owner = expected_owner(rec, owners.into());
    let p = node.path.display();
    let mut v = Vec::new();
    if !st.char_device || st.rdev != (node.major, node.minor) {
        v.push(format!(
            "{p}: not the character device {}:{}",
            node.major, node.minor
        ));
    }
    if st.uid != owner || st.gid != 0 {
        v.push(format!(
            "{p}: owned by {}:{}, not {owner}:0",
            st.uid, st.gid
        ));
    }
    if st.mode != 0o600 {
        v.push(format!("{p}: mode {:o}, not 600", st.mode));
    }
    if st.has_acl {
        v.push(format!("{p}: has an ACL"));
    }
    if rec.props.get("ID_SEAT").map(String::as_str) != Some(seat) {
        v.push(format!("{p}: not assigned to {seat}"));
    }
    for tag in ["uaccess", "seat0"] {
        if rec.current_tags.contains(tag) {
            v.push(format!("{p}: still tagged {tag}"));
        }
    }
    if !foreign_holders.is_empty() {
        v.push(format!("{p}: held by pid {foreign_holders:?}"));
    }
    v
}

/// Who must own a node: what systemd grants a seat's user is the seat user's (root's while nobody
/// is logged in), a shared sound card the broker's, anything else root's.
fn expected_owner(rec: &UdevRecord, owners: Owners) -> u32 {
    let marked = |k: &str| rec.props.get(k).map(String::as_str) == Some("1");
    if marked(BROKER_NODE) {
        owners.sound.unwrap_or(0)
    } else if marked(USER_NODE) {
        owners.user.unwrap_or(0)
    } else {
        0
    }
}

/// The release postcondition: the node is no longer assigned to `seat`.
pub fn judge_released(node: &Node, rec: &UdevRecord, seat: &str) -> Vec<String> {
    match rec.props.get("ID_SEAT") {
        Some(s) if s == seat => vec![format!("{}: still assigned to {seat}", node.path.display())],
        _ => Vec::new(),
    }
}

/// The udev property marking a node the seat's user owns (systemd tagged it `uaccess`).
pub const USER_NODE: &str = "HYPRSEAT_USER_NODE";

/// The udev property marking a shared sound card's node, the audio broker's.
pub const BROKER_NODE: &str = "HYPRSEAT_BROKER_NODE";

/// The udev rules isolating `claims` for `seat`: every node of every subsystem in a claimed subtree
/// leaves seat0 and becomes root's, 0600; with `user`, those systemd would grant a seat's user
/// (`uaccess`) become theirs. They match by port (and the kind of device on it), so they keep
/// applying across re-enumerations and never to another device plugged into a device claim's port.
pub fn rules(seat: &str, claims: &[Claim], owners: impl Into<Owners>) -> Result<String> {
    let owners = owners.into();
    if !valid_seat(seat) {
        return Err(Error::Refused(format!("bad seat name {seat:?}")));
    }
    let tail = format!(
        "ENV{{ID_SEAT}}=\"{seat}\", TAG-=\"seat\", TAG-=\"seat0\", TAG-=\"uaccess\", TAG-=\"master-of-seat\", \
         TAG-=\"power-switch\", ENV{{UDISKS_IGNORE}}=\"1\", OWNER:=\"root\", GROUP:=\"root\", \
         MODE:=\"0600\""
    );
    let mut out =
        format!("# hyprseat: devices isolated for {seat}. Written and removed by hyprseatd.\n");
    // a raw HID node (hidraw) has no address of its own: its HID device's is brought in
    if claims.iter().any(|c| c.bluetooth().is_some()) {
        out += &format!("ACTION!=\"remove\", {BT_HIDRAW}, IMPORT{{parent}}=\"HID_UNIQ\"\n");
    }
    for c in claims {
        check_claim(c)?;
        let parents = match c.bluetooth() {
            // its input devices, which carry its address, and its raw HID nodes
            Some(a) => vec![
                format!(
                    "SUBSYSTEMS==\"input\", ATTRS{{uniq}}==\"{a}\", ATTRS{{id/bustype}}==\"0005\""
                ),
                format!("{BT_HIDRAW}, ENV{{HID_UNIQ}}==\"{a}\""),
            ],
            None => {
                let mut parent = format!("KERNELS==\"{}\"", c.port);
                if let Some((v, p)) = &c.kind {
                    parent += &format!(", ATTRS{{idVendor}}==\"{v}\", ATTRS{{idProduct}}==\"{p}\"");
                }
                vec![parent]
            }
        };
        for parent in parents {
            // the first OWNER:= wins: the broker's sound cards, then the user's nodes, then root's
            if let Some(uid) = owners.sound {
                out += &format!(
                    "ACTION!=\"remove\", {parent}, SUBSYSTEM==\"sound\", TAG==\"uaccess\", ENV{{{BROKER_NODE}}}=\"1\", OWNER:=\"{uid}\"\n"
                );
            }
            if let Some(uid) = owners.user {
                out += &format!(
                    "ACTION!=\"remove\", {parent}, TAG==\"uaccess\", ENV{{{USER_NODE}}}=\"1\", OWNER:=\"{uid}\"\n"
                );
            }
            out += &format!("ACTION!=\"remove\", {parent}, {tail}\n");
        }
    }
    Ok(out)
}

/// A raw HID node of a Bluetooth HID device.
const BT_HIDRAW: &str = "SUBSYSTEM==\"hidraw\", SUBSYSTEMS==\"hid\", KERNELS==\"0005:*\"";

/// The claims of a rules file we wrote (and of the M2 format, one device per `usb` line).
pub fn parse_rules(text: &str) -> Vec<Claim> {
    let field = |line: &str, key: &str| -> Option<String> {
        let start = line.find(key)? + key.len();
        let rest = &line[start..];
        Some(rest[..rest.find('"')?].to_string())
    };
    let mut out: Vec<Claim> = text
        .lines()
        .filter_map(|l| {
            let bt = field(l, "ATTRS{uniq}==\"").or_else(|| field(l, "ENV{HID_UNIQ}==\""));
            let (port, v, p) = if let Some(a) = bt.filter(|_| l.contains("ENV{ID_SEAT}")) {
                (format!("bt:{a}"), None, None)
            } else if l.starts_with("SUBSYSTEM==\"usb\"") {
                (
                    field(l, "KERNEL==\"")?,
                    field(l, "ATTR{idVendor}==\""),
                    field(l, "ATTR{idProduct}==\""),
                )
            } else if l.contains("KERNELS==\"") && l.contains("ENV{ID_SEAT}") {
                (
                    field(l, "KERNELS==\"")?,
                    field(l, "ATTRS{idVendor}==\""),
                    field(l, "ATTRS{idProduct}==\""),
                )
            } else {
                return None;
            };
            let c = Claim {
                port,
                kind: v.zip(p),
            };
            check_claim(&c).ok().map(|_| c)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Seats with isolated input, as the rules files in place say: what a daemon that just started
/// has to release unless it runs them.
pub fn isolated_seats(host: &Host) -> io::Result<BTreeMap<String, Vec<Claim>>> {
    let mut out = BTreeMap::new();
    let entries = match fs::read_dir(&host.rules_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        let Some(seat) = name
            .strip_prefix("72-")
            .and_then(|n| n.strip_suffix(".rules"))
        else {
            continue;
        };
        if !valid_seat(seat) {
            continue;
        }
        let text = fs::read_to_string(host.rules_dir.join(&name))?;
        out.insert(seat.to_string(), parse_rules(&text));
    }
    Ok(out)
}

pub fn rules_path(host: &Host, seat: &str) -> PathBuf {
    // 72: after 70-uaccess and 71-seat, before 73-seat-late applies the ACLs
    host.rules_dir.join(format!("72-{seat}.rules"))
}

fn udevadm(host: &Host, args: &[&str]) -> Result<()> {
    let Some(bin) = &host.udevadm else {
        return Ok(());
    };
    let out = Command::new(bin).args(args).output()?;
    if !out.status.success() {
        return Err(Error::Io(io::Error::other(format!(
            "udevadm {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))));
    }
    Ok(())
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// A software unplug and replug of the claim's port: the device there is removed and enumerates
/// again. Returns once it is back and udev has processed its events.
pub fn replug(host: &Host, c: &Claim) -> Result<()> {
    check_claim(c)?;
    if let Some(a) = c.bluetooth() {
        rebind(host, a)?;
        return udevadm(host, &["settle", "--timeout=10"]);
    }
    let port = fs::canonicalize(host.sys.join("bus/usb/devices").join(&c.port).join("port"))?;
    let present = || present(host, c).is_some();

    // a port left disabled is a dead device until someone replugs it: should we die in between,
    // the next start finds this and enables the port again (enable_pending_ports)
    let pending = pending_path(host, &c.port);
    let rel = port
        .strip_prefix(&host.sys)
        .map_err(|_| Error::Refused(format!("{}: port outside sysfs", port.display())))?;
    fs::write(&pending, rel.as_os_str().as_encoded_bytes())?;
    fs::write(port.join("disable"), "1")?;
    if !wait_until(Duration::from_secs(5), || !present()) {
        let _ = fs::write(port.join("disable"), "0");
        let _ = fs::remove_file(&pending);
        return Err(Error::Timeout(format!("{c} did not go away")));
    }
    fs::write(port.join("disable"), "0")?;
    let _ = fs::remove_file(&pending);
    if !wait_until(Duration::from_secs(10), present) {
        return Err(Error::Timeout(format!("{c} did not come back")));
    }
    udevadm(host, &["settle", "--timeout=10"])
}

/// A Bluetooth device's replug: the drivers of its HID devices let them go and take them again,
/// so their input devices and raw nodes are made anew (and descriptors of the old ones are dead)
/// while the connection stays up. Returns once they are back.
fn rebind(host: &Host, address: &str) -> Result<()> {
    let dirs = hid_dirs(host, address);
    for dir in &dirs {
        let name = dir.file_name().unwrap_or_default();
        // as for a port: should we die in between, the next start binds it again
        let pending = host.rules_dir.join(format!(
            "72-hyprseat-rebind-{}.pending",
            name.to_string_lossy()
        ));
        fs::write(&pending, name.as_encoded_bytes())?;
        if let Ok(driver) = fs::canonicalize(dir.join("driver")) {
            fs::write(driver.join("unbind"), name.as_encoded_bytes())?;
        }
        fs::write(
            host.sys.join("bus/hid/drivers_probe"),
            name.as_encoded_bytes(),
        )?;
        let _ = fs::remove_file(&pending);
    }
    if !wait_until(Duration::from_secs(10), || {
        dirs.iter().all(|d| d.join("input").is_dir())
    }) {
        return Err(Error::Timeout(format!("bt:{address} did not come back")));
    }
    Ok(())
}

/// `replug` of several claims at once: their ports go down together and come back together, so a
/// start or a stop waits for one enumeration, not one per claim (a USB 3 hub is two). A claim on
/// a port below another's comes back with it. Bluetooth devices are bound again first.
pub fn replug_all(host: &Host, claims: &[Claim]) -> Result<()> {
    for a in claims.iter().filter_map(Claim::bluetooth) {
        rebind(host, a)?;
    }
    let below = |c: &Claim| {
        claims
            .iter()
            .any(|p| p.port != c.port && c.port.starts_with(&format!("{}.", p.port)))
    };
    let here: Vec<&Claim> = claims
        .iter()
        .filter(|c| c.bluetooth().is_none() && present(host, c).is_some() && !below(c))
        .collect();
    let mut ports = Vec::new();
    for c in &here {
        check_claim(c)?;
        let port = fs::canonicalize(host.sys.join("bus/usb/devices").join(&c.port).join("port"))?;
        let rel = port
            .strip_prefix(&host.sys)
            .map_err(|_| Error::Refused(format!("{}: port outside sysfs", port.display())))?
            .to_path_buf();
        ports.push((pending_path(host, &c.port), port, rel));
    }
    let up = |ports: &[(PathBuf, PathBuf, PathBuf)]| {
        for (pending, port, _) in ports {
            let _ = fs::write(port.join("disable"), "0");
            let _ = fs::remove_file(pending);
        }
    };
    for (i, (pending, port, rel)) in ports.iter().enumerate() {
        // as in `replug`: a port left disabled is enabled again at the next start
        let down = fs::write(pending, rel.as_os_str().as_encoded_bytes())
            .and_then(|()| fs::write(port.join("disable"), "1"));
        if let Err(e) = down {
            up(&ports[..=i]);
            return Err(e.into());
        }
    }
    if !wait_until(Duration::from_secs(5), || {
        here.iter().all(|c| present(host, c).is_none())
    }) {
        up(&ports);
        return Err(Error::Timeout(format!(
            "{} did not go away",
            here.iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    up(&ports);
    if !wait_until(Duration::from_secs(10), || {
        here.iter().all(|c| present(host, c).is_some())
    }) {
        let gone: Vec<String> = here
            .iter()
            .filter(|c| present(host, c).is_none())
            .map(|c| c.to_string())
            .collect();
        return Err(Error::Timeout(format!(
            "{} did not come back",
            gone.join(", ")
        )));
    }
    udevadm(host, &["settle", "--timeout=10"])
}

fn pending_path(host: &Host, port: &str) -> PathBuf {
    // not a .rules file: udev never reads it
    host.rules_dir
        .join(format!("72-hyprseat-replug-{port}.pending"))
}

/// Whether `name` is a Bluetooth HID device's, as the kernel names them: `0005:046D:B342.0004`.
fn valid_bt_hid(name: &str) -> bool {
    let Some((ids, n)) = name.rsplit_once('.') else {
        return false;
    };
    let hex = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit());
    let parts: Vec<&str> = ids.split(':').collect();
    parts.len() == 3 && parts[0] == "0005" && hex(parts[1], 4) && hex(parts[2], 4) && hex(n, 4)
}

/// Enables again the ports a replug left disabled (the process doing it died in between), and waits
/// for their devices to come back; binds again the Bluetooth HID devices a rebind left without a
/// driver. Returns the ports it enabled and the devices (`bt:<address>`) it bound.
pub fn enable_pending_ports(host: &Host) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for e in fs::read_dir(&host.rules_dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(hid) = name
            .strip_prefix("72-hyprseat-rebind-")
            .and_then(|n| n.strip_suffix(".pending"))
        {
            let dir = host.sys.join("bus/hid/devices").join(hid);
            if valid_bt_hid(hid) && dir.exists() && !dir.join("driver").exists() {
                fs::write(host.sys.join("bus/hid/drivers_probe"), hid)?;
                let ev = parse_uevent(&dir.join("uevent"));
                let address = ev.get("HID_UNIQ").map(|a| a.to_ascii_lowercase());
                done.push(format!("bt:{}", address.unwrap_or_else(|| hid.to_string())));
            }
            let _ = fs::remove_file(e.path());
            continue;
        }
        let Some(port) = name
            .strip_prefix("72-hyprseat-replug-")
            .and_then(|n| n.strip_suffix(".pending"))
        else {
            continue;
        };
        let rel = fs::read_to_string(e.path())?;
        let path = host.sys.join(rel.trim());
        // only a USB port's own directory under sysfs, named as the kernel names ports
        let leaf = path
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let is_port = leaf.starts_with("usb")
            && leaf.contains("-port")
            && !rel.contains("..")
            && rel.trim().starts_with("devices/");
        if !is_port || !path.join("disable").exists() {
            let _ = fs::remove_file(e.path());
            continue;
        }
        fs::write(path.join("disable"), "0")?;
        // a device on the port shows up as the port's `device` link
        wait_until(Duration::from_secs(10), || path.join("device").exists());
        let _ = fs::remove_file(e.path());
        done.push(port.to_string());
    }
    if !done.is_empty() {
        udevadm(host, &["settle", "--timeout=10"])?;
    }
    Ok(done)
}

fn write_rules(host: &Host, seat: &str, text: &str) -> Result<()> {
    let path = rules_path(host, seat);
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    if let Err(e) = udevadm(
        host,
        &["verify", "--no-style", tmp.to_str().unwrap_or_default()],
    ) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, &path)?;
    udevadm(host, &["control", "--reload"])
}

/// Every violation of the isolation postcondition for `dev`; `allowed` may hold its nodes.
pub fn check_isolated(
    host: &Host,
    dev: &UsbDevice,
    seat: &str,
    allowed: &[u32],
    owners: impl Into<Owners>,
) -> Result<Vec<String>> {
    let owners = owners.into();
    let nodes = nodes(host, dev)?;
    if nodes.is_empty() {
        return Ok(vec![format!("{}: no device nodes", dev.id)]);
    }
    let ids: Vec<Option<NodeIdentity>> = nodes
        .iter()
        .map(|n| NodeIdentity::of(&n.path).ok())
        .collect();
    let held = holders(host, &ids.iter().flatten().copied().collect());
    let mut v = Vec::new();
    for (n, id) in nodes.iter().zip(&ids) {
        let rec = udev_record(host, n);
        // a node may already be open by its owner (the seat user's PipeWire, the broker, take a
        // new sound card at once): that is where it was meant to go
        let owner = expected_owner(&rec, owners);
        let theirs = |pid: u32| {
            owner != 0
                && fs::metadata(host.proc_.join(pid.to_string()))
                    .ok()
                    .map(|m| m.uid())
                    == Some(owner)
        };
        let foreign: Vec<u32> = held
            .iter()
            .filter(|(pid, held)| {
                !allowed.contains(pid) && !theirs(**pid) && id.is_some_and(|id| held.contains(&id))
            })
            .map(|(pid, _)| *pid)
            .collect();
        match node_state(n) {
            Ok(st) => v.extend(judge_isolated(n, &st, &rec, seat, &foreign, owners)),
            Err(e) => v.push(format!("{}: {e}", n.path.display())),
        }
    }
    Ok(v)
}

pub fn check_released(host: &Host, dev: &UsbDevice, seat: &str) -> Result<Vec<String>> {
    Ok(nodes(host, dev)?
        .iter()
        .flat_map(|n| judge_released(n, &udev_record(host, n), seat))
        .collect())
}

/// Isolates `claims` for `seat` (`user` owns what systemd would grant them). All or nothing: on
/// any failure the devices are released again. Claims with nothing on them now apply when
/// something is plugged in.
pub fn isolate(host: &Host, seat: &str, claims: &[Claim], user: Option<u32>) -> Result<()> {
    let claims = &with_peers(host, claims);
    let text = rules(seat, claims, Owners::of(host, seat, user))?;
    for c in claims {
        resolve_claim(host, c)?;
    }
    if rules_path(host, seat).exists() {
        return Err(Error::Refused(format!(
            "{seat} already has isolated devices"
        )));
    }
    let result = (|| {
        write_rules(host, seat, &text)?;
        replug_all(host, claims)?;
        for c in claims {
            check_taken(host, seat, c, user)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = release(host, seat, claims);
    }
    result
}

/// Replugs what is on a claim into rules already in place, and checks it came back isolated.
fn take_over(host: &Host, seat: &str, c: &Claim, user: Option<u32>) -> Result<()> {
    if present(host, c).is_none() {
        return Ok(());
    }
    replug(host, c)?;
    check_taken(host, seat, c, user)
}

/// Whether what is on a claim, replugged into the seat's rules, came back isolated.
fn check_taken(host: &Host, seat: &str, c: &Claim, user: Option<u32>) -> Result<()> {
    let Some(dev) = present(host, c) else {
        return Ok(());
    };
    let v = check_isolated(host, &dev, seat, &[], Owners::of(host, seat, user))?;
    if v.is_empty() {
        Ok(())
    } else {
        Err(Error::Verify(v))
    }
}

/// Gives `claims` back to seat0: removes the seat's rules and unplugs their ports again. Tries
/// every claim even after a failure; idempotent. A claim with nothing on it needs nothing.
pub fn release(host: &Host, seat: &str, claims: &[Claim]) -> Result<()> {
    if !valid_seat(seat) {
        return Err(Error::Refused(format!("bad seat name {seat:?}")));
    }
    for c in claims {
        check_claim(c)?;
    }
    let claims = &with_peers(host, claims);
    match fs::remove_file(rules_path(host, seat)) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    udevadm(host, &["control", "--reload"])?;
    let mut first_err = None;
    let mut v = Vec::new();
    // all at once; one by one if that fails, so that each still gets its chance
    if replug_all(host, claims).is_ok() {
        for c in claims {
            if let Some(dev) = present(host, c) {
                match check_released(host, &dev, seat) {
                    Ok(left) => v.extend(left),
                    Err(e) => {
                        first_err.get_or_insert(e);
                    }
                }
            }
        }
    } else {
        for c in claims {
            if let Err(e) = hand_back(host, seat, c, &mut v) {
                first_err.get_or_insert(e);
            }
        }
    }
    match first_err {
        Some(e) => Err(e),
        None if !v.is_empty() => Err(Error::Verify(v)),
        None => Ok(()),
    }
}

/// Replugs what is on a claim out of rules already gone, collecting what is still the seat's.
fn hand_back(host: &Host, seat: &str, c: &Claim, v: &mut Vec<String>) -> Result<()> {
    if present(host, c).is_none() {
        return Ok(());
    }
    replug(host, c)?;
    let dev = present(host, c).ok_or_else(|| Error::Timeout(format!("{c} is gone")))?;
    v.extend(check_released(host, &dev, seat)?);
    Ok(())
}

/// Adds `c` to a seat that already has isolated devices: `all` (which includes it) becomes the
/// seat's rules, and what is on it is replugged into them. On failure it goes back to seat0.
pub fn take(host: &Host, seat: &str, all: &[Claim], c: &Claim, user: Option<u32>) -> Result<()> {
    resolve_claim(host, c)?;
    let text = rules(seat, &with_peers(host, all), Owners::of(host, seat, user))?;
    let result = write_rules(host, seat, &text).and_then(|()| {
        with_peer(host, c)
            .iter()
            .try_for_each(|c| take_over(host, seat, c, user))
    });
    if result.is_err() {
        let rest: Vec<Claim> = all.iter().filter(|d| *d != c).cloned().collect();
        let _ = give_back(host, seat, &rest, c, user);
    }
    result
}

/// Takes `c` off a seat whose other claims stay isolated (`rest`): the rules lose it, and what is
/// on it is replugged back to seat0.
pub fn give_back(
    host: &Host,
    seat: &str,
    rest: &[Claim],
    c: &Claim,
    user: Option<u32>,
) -> Result<()> {
    check_claim(c)?;
    write_rules(
        host,
        seat,
        &rules(seat, &with_peers(host, rest), Owners::of(host, seat, user))?,
    )?;
    let mut v = Vec::new();
    for c in with_peer(host, c) {
        hand_back(host, seat, &c, &mut v)?;
    }
    if v.is_empty() {
        Ok(())
    } else {
        Err(Error::Verify(v))
    }
}

/// The seat's user changes (login, logout): the rules give what systemd would grant a seat's user
/// to `user` (nobody: root). The nodes there now follow at once; descriptors the previous user
/// still holds are the caller's business (`replug`).
pub fn set_user(host: &Host, seat: &str, claims: &[Claim], user: Option<u32>) -> Result<()> {
    let claims = &with_peers(host, claims);
    write_rules(
        host,
        seat,
        &rules(seat, claims, Owners::of(host, seat, user))?,
    )?;
    for c in claims {
        if let Some(dev) = present(host, c) {
            let sysfs = dev.sysfs.to_string_lossy().into_owned();
            udevadm(
                host,
                &["trigger", "--action=change", "--parent-match", &sysfs],
            )?;
        }
    }
    udevadm(host, &["settle", "--timeout=10"])
}

/// Whether anything of the claim is the seat user's now: a node systemd granted them.
pub fn has_user_nodes(host: &Host, c: &Claim) -> bool {
    with_peer(host, c)
        .iter()
        .any(|c| has_user_nodes_here(host, c))
}

fn has_user_nodes_here(host: &Host, c: &Claim) -> bool {
    present(host, c).is_some_and(|dev| {
        nodes(host, &dev).unwrap_or_default().iter().any(|n| {
            udev_record(host, n)
                .props
                .get(USER_NODE)
                .map(String::as_str)
                == Some("1")
        })
    })
}

/// The evdev nodes of a claim udev has isolated for `seat`, as they are now: what the seat's
/// compositor may have. Nothing there, or not yet processed by udev: none.
pub fn seat_evdev(host: &Host, seat: &str, c: &Claim) -> Vec<(Node, NodeIdentity)> {
    with_peer(host, c)
        .iter()
        .flat_map(|c| seat_evdev_here(host, seat, c))
        .collect()
}

fn seat_evdev_here(host: &Host, seat: &str, c: &Claim) -> Vec<(Node, NodeIdentity)> {
    let Some(dev) = present(host, c) else {
        return Vec::new();
    };
    nodes(host, &dev)
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n.kind == NodeKind::Evdev)
        .filter(|n| {
            udev_record(host, n)
                .props
                .get("ID_SEAT")
                .map(String::as_str)
                == Some(seat)
        })
        .filter_map(|n| NodeIdentity::of(&n.path).ok().map(|i| (n, i)))
        .collect()
}
