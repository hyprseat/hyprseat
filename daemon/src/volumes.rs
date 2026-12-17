//! What a seat's stick holds besides filesystems: the whole disk (to format it) and encrypted
//! volumes (LUKS) that its user unlocks. An unlocked volume is a device-mapper device named
//! `hyprseat-<uuid>`, whose filesystem `storage` finds through the volume's holders and mounts as
//! any other; it is closed again when nobody has a door to it, when the stick moves or goes.
//! See docs/design/m4.md.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::input::Host;
use crate::secret::Secret;

/// Device-mapper names of the volumes Hyprseat opened.
pub const PREFIX: &str = "hyprseat-";

/// A block device under a stick, as sysfs and udev see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// `/dev/sda1`.
    pub dev: PathBuf,
    pub sysfs: PathBuf,
    pub major: u32,
    pub minor: u32,
    /// Bytes.
    pub size: u64,
    /// A partition (else the whole disk).
    pub partition: bool,
    pub fstype: String,
    pub label: String,
    pub uuid: String,
}

impl Block {
    /// An encrypted volume nobody has opened.
    pub fn locked(&self) -> bool {
        self.fstype == "crypto_LUKS" && holders(&self.sysfs).is_empty()
    }

    /// Its name once opened.
    pub fn mapping(&self) -> String {
        let id: String = self
            .uuid
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(40)
            .collect();
        if id.is_empty() {
            format!("{PREFIX}{}-{}", self.major, self.minor)
        } else {
            format!("{PREFIX}{id}")
        }
    }
}

fn udev_props(host: &Host, major: u32, minor: u32) -> Vec<(String, String)> {
    fs::read_to_string(host.udev_data.join(format!("b{major}:{minor}")))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("E:")?.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn dev_numbers(dir: &Path) -> Option<(u32, u32)> {
    let s = fs::read_to_string(dir.join("dev")).ok()?;
    let (a, b) = s.trim().split_once(':')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn is_block(dir: &Path) -> bool {
    fs::read_link(dir.join("subsystem"))
        .ok()
        .is_some_and(|l| l.file_name().is_some_and(|n| n == "block"))
}

/// The block device at a sysfs directory.
pub fn block_at(host: &Host, dir: &Path) -> Option<Block> {
    if !is_block(dir) {
        return None;
    }
    let (major, minor) = dev_numbers(dir)?;
    let name = fs::read_to_string(dir.join("uevent")).ok().and_then(|u| {
        u.lines()
            .find_map(|l| l.strip_prefix("DEVNAME=").map(str::to_string))
    })?;
    let props = udev_props(host, major, minor);
    let prop = |k: &str| {
        props
            .iter()
            .find(|(p, _)| p == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let sectors: u64 = fs::read_to_string(dir.join("size"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    Some(Block {
        dev: host.dev.join(name),
        sysfs: dir.to_path_buf(),
        major,
        minor,
        size: sectors * 512,
        partition: dir.join("partition").exists(),
        fstype: prop("ID_FS_TYPE"),
        label: prop("ID_FS_LABEL"),
        uuid: prop("ID_FS_UUID"),
    })
}

/// The block devices below `dev` (a USB device's sysfs directory), disks and partitions.
pub fn blocks(host: &Host, dev: &Path) -> Vec<Block> {
    let mut out = Vec::new();
    let mut stack = vec![dev.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(entries) = fs::read_dir(&dir) {
            for e in entries.flatten() {
                // real directories only: sysfs links lead out of the subtree
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    stack.push(e.path());
                }
            }
        }
        out.extend(block_at(host, &dir));
    }
    out.sort_by(|a, b| a.dev.cmp(&b.dev));
    out
}

/// The sysfs directories of what holds a block device (device-mapper devices on it).
pub fn holders(sysfs: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(sysfs.join("holders")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| fs::canonicalize(e.path()).ok())
        .collect()
}

/// A device-mapper device's name.
pub fn dm_name(sysfs: &Path) -> Option<String> {
    fs::read_to_string(sysfs.join("dm/name"))
        .ok()
        .map(|s| s.trim().to_string())
}

/// The volumes Hyprseat opened that are open now: (name, sysfs directory, whether what it is on is
/// still there).
pub fn mappings(host: &Host) -> Vec<(String, PathBuf, bool)> {
    let Ok(entries) = fs::read_dir(host.sys.join("block")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("dm-"))
        .filter_map(|e| {
            let dir = fs::canonicalize(e.path()).ok()?;
            let name = dm_name(&dir)?;
            if !name.starts_with(PREFIX) {
                return None;
            }
            let on = fs::read_dir(dir.join("slaves"))
                .map(|mut d| d.next().is_some())
                .unwrap_or(false);
            Some((name, dir, on))
        })
        .collect()
}

/// The tools: `cryptsetup`, and what makes each filesystem.
#[derive(Clone, Debug)]
pub struct Tools {
    pub cryptsetup: PathBuf,
    pub wipefs: PathBuf,
    pub sfdisk: PathBuf,
    /// Where `mkfs.<type>` are.
    pub sbin: PathBuf,
    pub udevadm: Option<PathBuf>,
}

impl Tools {
    pub fn system() -> Tools {
        Tools {
            cryptsetup: PathBuf::from("/usr/bin/cryptsetup"),
            wipefs: PathBuf::from("/usr/bin/wipefs"),
            sfdisk: PathBuf::from("/usr/bin/sfdisk"),
            sbin: PathBuf::from("/usr/bin"),
            udevadm: Some(PathBuf::from("/usr/bin/udevadm")),
        }
    }
}

fn last_line(stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr);
    err.lines()
        .rfind(|l| !l.trim().is_empty())
        .unwrap_or("failed")
        .trim()
        .to_string()
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let name = Path::new(cmd.get_program())
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(format!("{name}: {}", last_line(&out.stderr)))
}

/// Why a volume was not unlocked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnlockError {
    Wrong,
    Other(String),
}

/// Opens `b` with `passphrase` (given to cryptsetup on its standard input, never in its arguments)
/// as `b.mapping()`; waits a moment for udev to probe what is in it.
pub fn unlock(tools: &Tools, b: &Block, passphrase: &Secret) -> Result<(), UnlockError> {
    let name = b.mapping();
    let mut child = Command::new(&tools.cryptsetup)
        .args(["open", "--type", "luks", "--tries", "1"])
        .arg(&b.dev)
        .arg(&name)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| UnlockError::Other(format!("cryptsetup: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        // a line, as cryptsetup reads a passphrase that is not from a terminal
        let _ = stdin.write_all(passphrase.as_bytes());
        let _ = stdin.write_all(b"\n");
    }
    let out = child
        .wait_with_output()
        .map_err(|e| UnlockError::Other(format!("cryptsetup: {e}")))?;
    match out.status.code() {
        Some(0) => {}
        // no key slot takes this passphrase
        Some(2) => return Err(UnlockError::Wrong),
        _ => {
            return Err(UnlockError::Other(format!(
                "cryptsetup: {}",
                last_line(&out.stderr)
            )))
        }
    }
    if let Some(u) = &tools.udevadm {
        let _ = Command::new(u)
            .args(["settle", "--timeout=5"])
            .stdin(Stdio::null())
            .output();
    }
    Ok(())
}

/// Closes a volume Hyprseat opened; if something still has it (a lazily unmounted filesystem),
/// once that lets go.
pub fn lock(tools: &Tools, name: &str) -> Result<(), String> {
    if !name.starts_with(PREFIX) {
        return Err(format!("{name} is not Hyprseat's"));
    }
    run(Command::new(&tools.cryptsetup).args(["close", name]))
        .or_else(|_| run(Command::new(&tools.cryptsetup).args(["close", "--deferred", name])))
}

/// The filesystems a stick can be formatted with: (name, mkfs program, MBR partition type, the
/// longest label).
pub const FORMATS: &[(&str, &str, &str, usize)] = &[
    ("exfat", "mkfs.exfat", "7", 15),
    ("vfat", "mkfs.fat", "c", 11),
    ("ext4", "mkfs.ext4", "83", 16),
];

/// Checks a label for `fstype`: printable, not too long; FAT's in capitals, as it keeps them.
pub fn label_for(fstype: &str, label: &str) -> Result<String, String> {
    let (_, _, _, max) = FORMATS
        .iter()
        .find(|f| f.0 == fstype)
        .ok_or_else(|| format!("no filesystem {fstype:?} (exfat, vfat or ext4)"))?;
    let label = label.trim();
    if label.chars().any(|c| c.is_control() || c == '/') {
        return Err("the name has a character it cannot hold".into());
    }
    if fstype == "vfat" && !label.is_ascii() {
        return Err("a FAT name is plain letters and digits".into());
    }
    let label = if fstype == "vfat" {
        label.to_uppercase()
    } else {
        label.to_string()
    };
    let len = if fstype == "ext4" {
        label.len()
    } else {
        label.encode_utf16().count()
    };
    if len > *max {
        return Err(format!("the name is too long ({max} at most)"));
    }
    Ok(label)
}

/// Erases `disk` (a whole disk) and makes one partition on it with a new `fstype` filesystem named
/// `label`. Nothing on it may be mounted or open: the caller holds it.
pub fn format(tools: &Tools, disk: &Block, fstype: &str, label: &str) -> Result<(), String> {
    if disk.partition {
        return Err(format!("{} is a partition, not a disk", disk.dev.display()));
    }
    let (_, mkfs, kind, _) = FORMATS
        .iter()
        .find(|f| f.0 == fstype)
        .ok_or_else(|| format!("no filesystem {fstype:?} (exfat, vfat or ext4)"))?;
    let mkfs = tools.sbin.join(mkfs);
    if !mkfs.exists() {
        return Err(format!("{} is not installed", mkfs.display()));
    }
    run(Command::new(&tools.wipefs)
        .args(["--all", "--quiet"])
        .arg(&disk.dev))?;
    // one partition over the whole disk, as a stick comes
    let mut sf = Command::new(&tools.sfdisk)
        .args(["--quiet", "--wipe", "always", "--label", "dos"])
        .arg(&disk.dev)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("sfdisk: {e}"))?;
    if let Some(mut i) = sf.stdin.take() {
        let _ = writeln!(i, "start=2048, type={kind}");
    }
    let out = sf.wait_with_output().map_err(|e| format!("sfdisk: {e}"))?;
    if !out.status.success() {
        return Err(format!("sfdisk: {}", last_line(&out.stderr)));
    }
    let part = partition_node(&disk.dev);
    if let Some(u) = &tools.udevadm {
        let _ = Command::new(u)
            .args(["settle", "--timeout=10"])
            .arg(format!("--exit-if-exists={}", part.display()))
            .stdin(Stdio::null())
            .output();
    }
    let until = Instant::now() + Duration::from_secs(10);
    while !part.exists() {
        if Instant::now() > until {
            return Err(format!("{} did not come", part.display()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut c = Command::new(&mkfs);
    match (fstype, label.is_empty()) {
        ("exfat", false) => c.args(["-L", label]),
        ("vfat", false) => c.args(["-F", "32", "-n", label]),
        ("vfat", true) => c.args(["-F", "32"]),
        ("ext4", false) => c.args(["-q", "-F", "-L", label]),
        ("ext4", true) => c.args(["-q", "-F"]),
        _ => &mut c,
    };
    run(c.arg(&part))?;
    if let Some(u) = &tools.udevadm {
        // what the new filesystem is, probed
        let _ = Command::new(u)
            .args(["trigger", "--settle", "--action=change"])
            .arg(&part)
            .stdin(Stdio::null())
            .output();
    }
    Ok(())
}

/// The first partition's node of a disk: `/dev/sdb1`, `/dev/mmcblk0p1`.
pub fn partition_node(disk: &Path) -> PathBuf {
    let s = disk.display().to_string();
    if s.ends_with(|c: char| c.is_ascii_digit()) {
        PathBuf::from(format!("{s}p1"))
    } else {
        PathBuf::from(format!("{s}1"))
    }
}
