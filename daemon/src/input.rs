//! Physical input groups: a USB device on a removable port, with every node the kernel gives it
//! (usbfs, evdev, legacy mouse/joystick, hidraw).
//!
//! A group is isolated for a seat by a runtime udev rule that makes its nodes root-only and moves
//! them off seat0, followed by a software unplug of its port: the device enumerates again as a new
//! device, so every descriptor opened before (by the desktop, or anyone else) belongs to a device
//! that no longer exists. Releasing it removes the rule and unplugs the port again. The physical
//! device never needs to be reconnected, and nothing above its port (hub, controller) is touched.
//!
//! Only devices the firmware reports as removable are selected: integrated keyboards, touchpads,
//! cameras and the like are reported fixed and always refused. A port the firmware says nothing
//! about ("unknown") is refused unless root's policy names it.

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

/// The kernel's `removable` attribute, from the firmware's description of the port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removable {
    Removable,
    Fixed,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct UsbDevice {
    pub id: UsbId,
    pub name: String,
    pub removable: Removable,
    pub sysfs: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NodeKind {
    Usbfs,
    Evdev,
    Mouse,
    Joystick,
    Hidraw,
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

fn check_id(id: &UsbId) -> Result<()> {
    if valid_port(&id.port) && valid_hex4(&id.vendor) && valid_hex4(&id.product) {
        Ok(())
    } else {
        Err(Error::Refused(format!("malformed device {id}")))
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

fn device_at(host: &Host, port: &str) -> Option<UsbDevice> {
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
        sysfs: fs::canonicalize(&link).unwrap_or(link),
    })
}

/// Every USB device that is not a hub, sorted by port.
pub fn list(host: &Host) -> io::Result<Vec<UsbDevice>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(host.sys.join("bus/usb/devices"))? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if !valid_port(&name) {
            continue; // root hubs (usbN) and interfaces (3-7:1.0)
        }
        let link = host.sys.join("bus/usb/devices").join(&name);
        if read_trim(&link.join("bDeviceClass")).as_deref() == Some("09") {
            continue;
        }
        if let Some(d) = device_at(host, &name) {
            out.push(d);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Resolves a request against the live devices: the port must hold a device of that kind, on a
/// removable port (or an unknown one root allows).
pub fn resolve(host: &Host, id: &UsbId) -> Result<UsbDevice> {
    check_id(id)?;
    let dev = device_at(host, &id.port)
        .ok_or_else(|| Error::Refused(format!("no device at {}", id.port)))?;
    if dev.id != *id {
        return Err(Error::Refused(format!(
            "{} holds {}:{}, not {}:{}",
            id.port, dev.id.vendor, dev.id.product, id.vendor, id.product
        )));
    }
    match dev.removable {
        Removable::Removable => {}
        Removable::Unknown if host.allow_ports.contains(&id.port) => {}
        Removable::Unknown => {
            return Err(Error::Refused(format!(
                "{id}: the firmware does not say whether its port is removable"
            )))
        }
        Removable::Fixed => return Err(Error::Refused(format!("{id} is built in"))),
    }
    Ok(dev)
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

/// Every device node of a USB device: its usbfs node and those of its interfaces.
pub fn nodes(host: &Host, dev: &UsbDevice) -> io::Result<Vec<Node>> {
    let mut out = Vec::new();
    if let Some(n) = node_from(host, &dev.sysfs, NodeKind::Usbfs) {
        out.push(n);
    }
    let mut stack = vec![dev.sysfs.clone()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue; // symlinks (subsystem, driver, port...) lead out of the device
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            // a hub's child devices are groups of their own
            if valid_port(&name) {
                continue;
            }
            match kind_of(&name) {
                Some(kind) => out.extend(node_from(host, &entry.path(), kind)),
                None => stack.push(entry.path()),
            }
        }
    }
    out.sort();
    Ok(out)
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
) -> Vec<String> {
    let p = node.path.display();
    let mut v = Vec::new();
    if !st.char_device || st.rdev != (node.major, node.minor) {
        v.push(format!(
            "{p}: not the character device {}:{}",
            node.major, node.minor
        ));
    }
    if st.uid != 0 || st.gid != 0 {
        v.push(format!(
            "{p}: owned by {}:{}, not root:root",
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

/// The release postcondition: the node is no longer assigned to `seat`.
pub fn judge_released(node: &Node, rec: &UdevRecord, seat: &str) -> Vec<String> {
    match rec.props.get("ID_SEAT") {
        Some(s) if s == seat => vec![format!("{}: still assigned to {seat}", node.path.display())],
        _ => Vec::new(),
    }
}

/// The udev rules isolating `devices` for `seat`. They match the port and the kind of device, so
/// they keep applying across re-enumerations and never to another device plugged in that port.
pub fn rules(seat: &str, devices: &[UsbId]) -> Result<String> {
    if !valid_seat(seat) {
        return Err(Error::Refused(format!("bad seat name {seat:?}")));
    }
    let tail = format!(
        "ENV{{ID_SEAT}}=\"{seat}\", TAG-=\"seat\", TAG-=\"seat0\", TAG-=\"uaccess\", TAG-=\"master-of-seat\", \
         TAG-=\"power-switch\", OWNER:=\"root\", GROUP:=\"root\", MODE:=\"0600\""
    );
    let mut out =
        format!("# hyprseat: input isolated for {seat}. Written and removed by hyprseatd.\n");
    for id in devices {
        check_id(id)?;
        let (p, v, pr) = (&id.port, &id.vendor, &id.product);
        let parent =
            format!("KERNELS==\"{p}\", ATTRS{{idVendor}}==\"{v}\", ATTRS{{idProduct}}==\"{pr}\"");
        out += &format!("SUBSYSTEM==\"usb\", ENV{{DEVTYPE}}==\"usb_device\", KERNEL==\"{p}\", ATTR{{idVendor}}==\"{v}\", ATTR{{idProduct}}==\"{pr}\", {tail}\n");
        out += &format!("SUBSYSTEM==\"input\", {parent}, {tail}\n");
        out += &format!("SUBSYSTEM==\"hidraw\", {parent}, {tail}\n");
    }
    Ok(out)
}

/// The devices named by a rules file we wrote, from its `usb` lines.
pub fn parse_rules(text: &str) -> Vec<UsbId> {
    let field = |line: &str, key: &str| -> Option<String> {
        let start = line.find(key)? + key.len();
        let rest = &line[start..];
        Some(rest[..rest.find('"')?].to_string())
    };
    let mut out: Vec<UsbId> = text
        .lines()
        .filter(|l| l.starts_with("SUBSYSTEM==\"usb\""))
        .filter_map(|l| {
            let id = UsbId {
                port: field(l, "KERNEL==\"")?,
                vendor: field(l, "ATTR{idVendor}==\"")?,
                product: field(l, "ATTR{idProduct}==\"")?,
            };
            check_id(&id).ok().map(|_| id)
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Seats with isolated input, as the rules files in place say: what a daemon that just started
/// has to release unless it runs them.
pub fn isolated_seats(host: &Host) -> io::Result<BTreeMap<String, Vec<UsbId>>> {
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

/// A software unplug and replug of the port holding `id`: the device is removed and enumerates
/// again. Returns once it is back and udev has processed its events.
pub fn replug(host: &Host, id: &UsbId) -> Result<()> {
    check_id(id)?;
    let port = fs::canonicalize(host.sys.join("bus/usb/devices").join(&id.port).join("port"))?;
    let present = || device_at(host, &id.port).is_some_and(|d| d.id == *id);

    // a port left disabled is a dead device until someone replugs it: should we die in between,
    // the next start finds this and enables the port again (enable_pending_ports)
    let pending = pending_path(host, &id.port);
    let rel = port
        .strip_prefix(&host.sys)
        .map_err(|_| Error::Refused(format!("{}: port outside sysfs", port.display())))?;
    fs::write(&pending, rel.as_os_str().as_encoded_bytes())?;
    fs::write(port.join("disable"), "1")?;
    if !wait_until(Duration::from_secs(5), || !present()) {
        let _ = fs::write(port.join("disable"), "0");
        let _ = fs::remove_file(&pending);
        return Err(Error::Timeout(format!("{id} did not go away")));
    }
    fs::write(port.join("disable"), "0")?;
    let _ = fs::remove_file(&pending);
    if !wait_until(Duration::from_secs(10), present) {
        return Err(Error::Timeout(format!("{id} did not come back")));
    }
    udevadm(host, &["settle", "--timeout=10"])
}

fn pending_path(host: &Host, port: &str) -> PathBuf {
    // not a .rules file: udev never reads it
    host.rules_dir
        .join(format!("72-hyprseat-replug-{port}.pending"))
}

/// Enables again the ports a replug left disabled (the process doing it died in between), and waits
/// for their devices to come back. Returns the ports it enabled.
pub fn enable_pending_ports(host: &Host) -> Result<Vec<String>> {
    let mut done = Vec::new();
    for e in fs::read_dir(&host.rules_dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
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
) -> Result<Vec<String>> {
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
        let foreign: Vec<u32> = held
            .iter()
            .filter(|(pid, held)| !allowed.contains(pid) && id.is_some_and(|id| held.contains(&id)))
            .map(|(pid, _)| *pid)
            .collect();
        match node_state(n) {
            Ok(st) => v.extend(judge_isolated(
                n,
                &st,
                &udev_record(host, n),
                seat,
                &foreign,
            )),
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

/// Isolates `ids` for `seat`. All or nothing: on any failure the devices are released again.
pub fn isolate(host: &Host, seat: &str, ids: &[UsbId]) -> Result<Vec<UsbDevice>> {
    let text = rules(seat, ids)?;
    for id in ids {
        resolve(host, id)?;
    }
    if rules_path(host, seat).exists() {
        return Err(Error::Refused(format!("{seat} already has isolated input")));
    }
    let result = (|| {
        write_rules(host, seat, &text)?;
        let mut devs = Vec::new();
        for id in ids {
            replug(host, id)?;
            devs.push(resolve(host, id)?);
        }
        let mut v = Vec::new();
        for d in &devs {
            v.extend(check_isolated(host, d, seat, &[])?);
        }
        if v.is_empty() {
            Ok(devs)
        } else {
            Err(Error::Verify(v))
        }
    })();
    if result.is_err() {
        let _ = release(host, seat, ids);
    }
    result
}

/// Gives `ids` back to seat0: removes the seat's rules and unplugs their ports again. Tries every
/// device even after a failure; idempotent. Only ports holding that same kind of device are
/// touched; a device that is gone needs nothing.
pub fn release(host: &Host, seat: &str, ids: &[UsbId]) -> Result<()> {
    if !valid_seat(seat) {
        return Err(Error::Refused(format!("bad seat name {seat:?}")));
    }
    for id in ids {
        check_id(id)?;
    }
    match fs::remove_file(rules_path(host, seat)) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    udevadm(host, &["control", "--reload"])?;
    let mut first_err = None;
    let mut v = Vec::new();
    for id in ids {
        if device_at(host, &id.port).is_none_or(|d| d.id != *id) {
            continue;
        }
        let r = replug(host, id).and_then(|_| {
            let dev =
                device_at(host, &id.port).ok_or_else(|| Error::Timeout(format!("{id} is gone")))?;
            v.extend(check_released(host, &dev, seat)?);
            Ok(())
        });
        if let Err(e) = r {
            first_err.get_or_insert(e);
        }
    }
    match first_err {
        Some(e) => Err(e),
        None if !v.is_empty() => Err(Error::Verify(v)),
        None => Ok(()),
    }
}

/// Adds `id` to a seat that already has isolated input: `all` (which includes it) becomes the
/// seat's rules, and the device is replugged into them. On failure it goes back to seat0.
pub fn take(host: &Host, seat: &str, all: &[UsbId], id: &UsbId) -> Result<UsbDevice> {
    resolve(host, id)?;
    let text = rules(seat, all)?;
    let result = (|| {
        write_rules(host, seat, &text)?;
        replug(host, id)?;
        let dev = resolve(host, id)?;
        let v = check_isolated(host, &dev, seat, &[])?;
        if v.is_empty() {
            Ok(dev)
        } else {
            Err(Error::Verify(v))
        }
    })();
    if result.is_err() {
        let rest: Vec<UsbId> = all.iter().filter(|d| *d != id).cloned().collect();
        let _ = give_back(host, seat, &rest, id);
    }
    result
}

/// Takes `id` off a seat whose other devices stay isolated (`rest`): the rules lose it, and the
/// device is replugged back to seat0. A device that is gone needs only the rules.
pub fn give_back(host: &Host, seat: &str, rest: &[UsbId], id: &UsbId) -> Result<()> {
    check_id(id)?;
    write_rules(host, seat, &rules(seat, rest)?)?;
    if device_at(host, &id.port).is_none_or(|d| d.id != *id) {
        return Ok(());
    }
    replug(host, id)?;
    let dev = device_at(host, &id.port).ok_or_else(|| Error::Timeout(format!("{id} is gone")))?;
    let v = check_released(host, &dev, seat)?;
    if v.is_empty() {
        Ok(())
    } else {
        Err(Error::Verify(v))
    }
}

/// The evdev nodes of `id` udev has isolated for `seat`, as they are now: what the seat's
/// compositor may have. A device that is gone, or not yet processed by udev, has none.
pub fn seat_evdev(host: &Host, seat: &str, id: &UsbId) -> Vec<(Node, NodeIdentity)> {
    let Some(dev) = device_at(host, &id.port).filter(|d| d.id == *id) else {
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
