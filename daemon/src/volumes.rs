//! What a seat's stick holds besides filesystems: the whole disk (to format it) and encrypted
//! volumes (LUKS) that its user unlocks. An unlocked volume is a device-mapper device named
//! `hyprseat-<uuid>`, whose filesystem `storage` finds through the volume's holders and mounts as
//! any other; it is closed again when nobody has a door to it, when the stick moves or goes.
//! See docs/design/m4.md.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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
    /// The kernel's number for its disk, never given to another (`diskseq`). A card reader has a new
    /// one each time its card is changed, or may have been.
    pub seq: Option<u64>,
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

fn number(file: &Path) -> Option<u64> {
    fs::read_to_string(file).ok()?.trim().parse().ok()
}

fn inode(dir: &Path) -> Option<u64> {
    Some(fs::metadata(dir).ok()?.ino())
}

/// The sysfs directory of the whole disk a block device (`dir`) is, or is a partition of.
fn disk_dir(dir: &Path) -> &Path {
    match dir.parent() {
        Some(disk) if dir.join("partition").exists() => disk,
        _ => dir,
    }
}

/// The block device an encrypted volume is on; any other one, itself (sysfs directories).
pub fn under(sysfs: &Path) -> PathBuf {
    fs::read_dir(sysfs.join("slaves"))
        .ok()
        .and_then(|mut d| d.next()?.ok())
        .and_then(|e| fs::canonicalize(e.path()).ok())
        .unwrap_or_else(|| sysfs.to_path_buf())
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
    Some(Block {
        dev: host.dev.join(name),
        sysfs: dir.to_path_buf(),
        major,
        minor,
        size: number(&dir.join("size")).unwrap_or(0) * 512,
        partition: dir.join("partition").exists(),
        fstype: prop("ID_FS_TYPE"),
        label: prop("ID_FS_LABEL"),
        uuid: prop("ID_FS_UUID"),
        seq: number(&disk_dir(dir).join("diskseq")),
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

/// What is in the encrypted volume on a block device (`sysfs`: its directory), if Hyprseat opened it.
pub fn inside(host: &Host, sysfs: &Path) -> Vec<Block> {
    holders(sysfs)
        .iter()
        .filter(|h| dm_name(h).is_some_and(|n| n.starts_with(PREFIX)))
        .filter_map(|h| block_at(host, h))
        .collect()
}

/// Whether udev has looked at what is on a block device yet.
pub fn probed(host: &Host, b: &Block) -> bool {
    let record = format!("b{}:{}", b.major, b.minor);
    host.udev_data.join(record).exists()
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

/// What a filesystem was found on. A card can be taken out of its reader, and another one put in,
/// while the reader stays: the kernel then keeps the partitions of the first for as long as something
/// is mounted from them, and what is written there lands on the second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Medium {
    /// The partition or disk (an encrypted volume's: the one it is on), and its whole disk.
    on: Block,
    disk: Block,
    /// Which directory of /sys its disk is: a stick that is plugged in again has another, at the same
    /// path and with the same numbers if nothing of it was in use.
    inode: u64,
    /// Of a disc written more than once, where the last session begins, in bytes: the one that is read.
    session: u64,
    /// Since when its drive has not said what is in it.
    silent: Option<Instant>,
}

/// How long a drive has to say what is in it: a card may take a second to start, a disc has to spin.
pub const CARD: Duration = Duration::from_secs(2);
pub const DISC: Duration = Duration::from_secs(20);

/// What became of a `Medium`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Became {
    /// It is there.
    Same,
    /// Its drive does not say what is in it, for now.
    Unsure,
    /// It went with its drive, unplugged.
    Unplugged,
    /// The drive is there without it: a reader with no card in it, or another one.
    TakenOut,
}

impl Medium {
    /// What the block device at `sysfs` is on, as it is now.
    pub fn of(host: &Host, sysfs: &Path) -> Option<Medium> {
        let on = block_at(host, &under(sysfs))?;
        let disk = block_at(host, disk_dir(&on.sysfs))?;
        let inode = inode(&disk.sysfs)?;
        let session = (udev_props(host, disk.major, disk.minor).iter())
            .find(|(k, _)| k == "ID_CDROM_MEDIA_SESSION_LAST_OFFSET")
            .and_then(|(_, at)| at.parse().ok())
            .unwrap_or(0);
        Some(Medium {
            on,
            disk,
            inode,
            session,
            silent: None,
        })
    }

    pub fn dev(&self) -> &Path {
        &self.on.dev
    }

    /// The whole disk it is on.
    pub fn disk(&self) -> &Block {
        &self.disk
    }

    /// Whether it is there, as far as the kernel has noticed: its disk has a size (an empty reader's
    /// has none) and the number it had. Not while its drive does not say what is in it.
    pub fn untouched(&self) -> bool {
        self.silent.is_none()
            && number(&self.disk.sysfs.join("size")).is_some_and(|s| s > 0)
            && number(&self.disk.sysfs.join("diskseq")) == self.disk.seq
    }

    /// What became of it. Another number does not say that the card is another: a reader that was
    /// reset, as when the computer wakes up, has a new one too. What is on the card says it, once the
    /// reader has found it: it has `patience` to.
    pub fn now(&mut self, held: Option<&Held>, patience: Duration) -> Became {
        if self.untouched() && !held.is_some_and(|h| h.refused.load(Ordering::SeqCst)) {
            return Became::Same;
        }
        if !self.on.sysfs.exists() || inode(&self.disk.sysfs) != Some(self.inode) {
            return Became::Unplugged;
        }
        let uuid = match held {
            Some(h) => self.uuid(|at| read_past(&h.disk, at)),
            // (opened to wait for its disc, a drive closes its tray: on who ejected it to take it out)
            None => fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&self.disk.dev)
                .and_then(|disk| self.uuid(|at| read_past(&disk, at))),
        };
        match uuid {
            Ok(Some(u)) if !u.is_empty() && u == self.on.uuid => self.silent = None,
            Err(_) if self.silent.get_or_insert_with(Instant::now).elapsed() < patience => {
                return Became::Unsure
            }
            _ => return Became::TakenOut,
        }
        // The same card. Opened, the kernel takes note, and reads and writes there again.
        let _ = fs::File::open(&self.disk.dev);
        // (another one, a copy)
        if number(&self.disk.sysfs.join("size")) != Some(self.disk.size / 512) {
            return Became::TakenOut;
        }
        self.disk.seq = number(&self.disk.sysfs.join("diskseq"));
        if let Some(h) = held {
            h.refused.store(false, Ordering::SeqCst);
        }
        Became::Same
    }

    /// The UUID of what is where this was, by `read` (4 KiB, at a byte of the disk); None if it is not known
    /// how to tell.
    fn uuid(&self, read: impl Fn(u64) -> io::Result<Box<Sectors>>) -> io::Result<Option<String>> {
        let start = number(&self.on.sysfs.join("start")).unwrap_or(0) * 512;
        let read = |at| read(start + at);
        let at = match self.on.fstype.as_str() {
            "udf" => return udf_uuid(read, self.session),
            "iso9660" => self.session + 32768,
            "btrfs" => 65536,
            _ => 0,
        };
        Ok(uuid_in(&self.on.fstype, &read(at)?.0))
    }

    /// Makes the kernel give up its disk, and with it whatever was still to be written there: it must
    /// not land on the card that is in the reader now. `look_again` at what this returns finds that
    /// one. The other slots of the reader are left alone.
    pub fn forget(&self) -> io::Result<PathBuf> {
        // .../host6/target6:0:0/6:0:0:0/block/sda: a slot is a SCSI device of its own
        let slot = fs::canonicalize(self.disk.sysfs.join("device"))?;
        let host = slot
            .ancestors()
            .find(|d| d.join("scsi_host").is_dir())
            .and_then(|d| Some(d.join("scsi_host").join(d.file_name()?)))
            // (every USB disk has one)
            .ok_or(io::ErrorKind::Unsupported)?;
        write_attr(&slot.join("delete"), "1")?;
        Ok(host.join("scan"))
    }
}

/// Whether a disk (`dir`: its sysfs directory) can lose its card: a reader's, and most sticks say so of
/// themselves too.
fn has_cards(dir: &Path) -> bool {
    let is_sd = (dir.file_name()).is_some_and(|n| n.as_encoded_bytes().starts_with(b"sd"));
    is_sd && number(&dir.join("removable")) == Some(1)
}

/// How often the kernel looks by itself whether the card in a reader was changed: "0" is never, "-1" as
/// often as in any other.
const LOOKS: &str = "events_poll_msecs";

/// Makes the kernel look by itself again at the readers a daemon held when it was killed, or nobody would
/// notice a card that is put in there. Not at those `held` now.
pub fn look_by_itself(host: &Host, held: &[&Path]) {
    let disks = fs::read_dir(host.sys.join("block")).into_iter().flatten();
    for dir in disks.filter_map(|e| fs::canonicalize(e.ok()?.path()).ok()) {
        let looks = dir.join(LOOKS);
        if has_cards(&dir) && number(&looks) == Some(0) && !held.contains(&dir.as_path()) {
            let _ = fs::write(looks, "-1");
        }
    }
}

/// How many `Held` each disk has (by its sysfs directory): each partition that is mounted has one, and who
/// formats it, or is still looking at it. A lock each, as a reader may take its time.
static HOLDERS: Mutex<BTreeMap<PathBuf, Arc<Mutex<usize>>>> = Mutex::new(BTreeMap::new());

/// The disk of a card that something is mounted from, or that is being formatted, held open meanwhile.
///
/// Once its card was changed the kernel refuses to read and write there, until somebody opens the disk
/// or it looks at the reader by itself, as it does every two seconds: from then on what is still to be
/// written to the first card goes to the next one. So for as long as one of these is there the kernel does
/// not look by itself, nobody here opens a mounted disk, and what is in the reader is read past the refusal
/// (`read_past`).
pub struct Held {
    disk: fs::File,
    sysfs: PathBuf,
    holders: Arc<Mutex<usize>>,
    /// How many commands had got an error at the last look; at first, no number there is.
    errors: AtomicU64,
    /// Whether the last look found the disk refused.
    refused: AtomicBool,
}

impl Held {
    /// None for what has no card to lose, or cannot be read.
    pub fn new(disk: &Block) -> Option<Held> {
        if !has_cards(&disk.sysfs) {
            return None;
        }
        let open = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECT)
            .open(&disk.dev)
            .ok()?;
        let holders = {
            let mut disks = HOLDERS.lock().unwrap();
            disks.retain(|_, holders| Arc::strong_count(holders) > 1);
            Arc::clone(disks.entry(disk.sysfs.clone()).or_default())
        };
        let held = Held {
            disk: open,
            sysfs: disk.sysfs.clone(),
            holders,
            errors: AtomicU64::new(u64::MAX),
            refused: AtomicBool::new(false),
        };
        let mut holders = held.holders.lock().unwrap();
        *holders += 1;
        held.alone();
        drop(holders);
        Some(held)
    }

    /// The kernel does not look by itself (nor if somebody else told it to, meanwhile).
    fn alone(&self) {
        let looks = self.sysfs.join(LOOKS);
        if number(&looks) != Some(0) {
            let _ = fs::write(looks, "0");
        }
    }

    /// Looks whether the card is still there. The first command after it was changed gets that as an error,
    /// whosever it is, and from then on the kernel refuses (`Medium::now` looks why). A stick that is being
    /// written answers late.
    pub fn look(&self) {
        self.alone();
        // as the kernel says it: 0x1f
        let count = |of: &str| {
            let said = fs::read_to_string(self.sysfs.join("device").join(of)).ok()?;
            u64::from_str_radix(said.trim().strip_prefix("0x")?, 16).ok()
        };
        // A command that reads nothing, or a stick's light would blink for as long as it is mounted: to
        // lock its door, as the kernel did when it was opened. What has none to lock is not sent it.
        const SCSI_IOCTL_DOORLOCK: libc::Ioctl = 0x5380;
        let sent = count("iorequest_cnt");
        // SAFETY: it takes no argument.
        unsafe { libc::ioctl(self.disk.as_raw_fd(), SCSI_IOCTL_DOORLOCK) };
        let errors = count("ioerr_cnt").unwrap_or(u64::MAX);
        let answered = sent.is_some() && sent != count("iorequest_cnt");
        if self.errors.swap(errors, Ordering::SeqCst) == errors && answered {
            return;
        }
        if self.disk.read_exact_at(&mut Sectors::new().0, 0).is_err() {
            self.refused.store(true, Ordering::SeqCst);
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut holders = self.holders.lock().unwrap();
        *holders -= 1;
        if *holders == 0 {
            let _ = fs::write(self.sysfs.join(LOOKS), "-1");
        }
    }
}

/// 4 KiB of a disk, where the kernel can read them straight from it.
#[repr(C, align(4096))]
struct Sectors([u8; 4096]);

impl Sectors {
    fn new() -> Box<Sectors> {
        Box::new(Sectors([0; 4096]))
    }
}

/// Reads 4 KiB at the byte `at` of `disk` with a SCSI command of ours: the kernel carries it out also while
/// it refuses to read there, as the card was changed.
fn read_past(disk: &fs::File, at: u64) -> io::Result<Box<Sectors>> {
    /// `struct sg_io_hdr` (scsi/sg.h).
    #[repr(C)]
    struct Command {
        interface_id: libc::c_int,
        direction: libc::c_int,
        cmd_len: u8,
        sense_len: u8,
        iovec_count: u16,
        len: u32,
        data: *mut libc::c_void,
        cmd: *mut libc::c_void,
        sense: *mut libc::c_void,
        timeout: u32,
        flags: u32,
        pack_id: libc::c_int,
        usr_ptr: *mut libc::c_void,
        status: u8,
        masked_status: u8,
        msg_status: u8,
        sense_written: u8,
        host_status: u16,
        driver_status: u16,
        resid: libc::c_int,
        duration: u32,
        info: u32,
    }
    const SG_IO: libc::Ioctl = 0x2285;
    const FROM_DEVICE: libc::c_int = -3;
    const BLKSSZGET: libc::Ioctl = 0x1268;
    let mut to = Sectors::new();
    let mut block: libc::c_int = 0;
    // SAFETY: it writes one int.
    if unsafe { libc::ioctl(disk.as_raw_fd(), BLKSSZGET, &mut block) } != 0 {
        // not a disk (the tests)
        disk.read_exact_at(&mut to.0, at)?;
        return Ok(to);
    }
    let first = u32::try_from(at / block as u64).map_err(io::Error::other)?;
    let blocks = (4096 / block) as u8;
    // READ(10)
    let [a, b, c, d] = first.to_be_bytes();
    let mut cmd = [0x28, 0, a, b, c, d, 0, 0, blocks, 0];
    let mut sense = [0u8; 32];
    // a card just put in answers the first command only by saying so
    for _ in 0..3 {
        let mut c = Command {
            interface_id: libc::c_int::from(b'S'),
            direction: FROM_DEVICE,
            cmd_len: cmd.len() as u8,
            sense_len: sense.len() as u8,
            iovec_count: 0,
            len: to.0.len() as u32,
            data: to.0.as_mut_ptr().cast(),
            cmd: cmd.as_mut_ptr().cast(),
            sense: sense.as_mut_ptr().cast(),
            // as long as the kernel waits for its own
            timeout: 30_000,
            flags: 0,
            pack_id: 0,
            usr_ptr: std::ptr::null_mut(),
            status: 0,
            masked_status: 0,
            msg_status: 0,
            sense_written: 0,
            host_status: 0,
            driver_status: 0,
            resid: 0,
            duration: 0,
            info: 0,
        };
        // SAFETY: the header and the three buffers it points to outlive the call, with their lengths.
        if unsafe { libc::ioctl(disk.as_raw_fd(), SG_IO, &mut c) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if c.status == 0 && c.host_status == 0 {
            return Ok(to);
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

/// The UUID of the filesystem, or encrypted volume, that has `start` at its start (btrfs: 64 KiB after it),
/// as udev says it. None for the ones not known here.
fn uuid_in(fstype: &str, start: &[u8; 4096]) -> Option<String> {
    // a serial number, from its last byte to the first
    let serial = |at: usize, n: usize| -> String {
        (start[at..at + n].iter().rev())
            .map(|b| format!("{b:02X}"))
            .collect()
    };
    let uuid = |at: usize| -> String {
        (start[at..at + 16].iter().enumerate())
            .map(|(i, b)| {
                format!(
                    "{}{b:02x}",
                    if matches!(i, 4 | 6 | 8 | 10) { "-" } else { "" }
                )
            })
            .collect()
    };
    let short = |s: String| format!("{}-{}", &s[..4], &s[4..]);
    // sixteen digits, unless they are all 0: year, month, day, hour, minute, second, hundredth
    let date = |at: usize| -> Option<String> {
        let digits = &start[at..at + 16];
        let dash = |i: usize| (i >= 4 && i.is_multiple_of(2)).then_some('-');
        (start[at..at + 17] != *b"0000000000000000\0").then(|| {
            (digits.iter().enumerate())
                .flat_map(|(i, b)| dash(i).into_iter().chain([char::from(*b)]))
                .collect()
        })
    };
    Some(match fstype {
        // FAT32 does not say how long a table is where the older ones do, and has more before its serial
        "vfat" if start[22..24] == [0, 0] => short(serial(67, 4)),
        "vfat" => short(serial(39, 4)),
        "exfat" => short(serial(100, 4)),
        "ntfs" => serial(72, 8),
        "ext2" | "ext3" | "ext4" => uuid(1024 + 104),
        "f2fs" => uuid(1024 + 108),
        "xfs" | "btrfs" => uuid(32),
        "crypto_LUKS" => String::from_utf8_lossy(&start[168..208])
            .trim_end_matches('\0')
            .to_string(),
        // when it was last changed, or made
        "iso9660" if start[..6] == *b"\x01CD001" => date(830).or_else(|| date(813))?,
        _ => return None,
    })
}

/// The same for UDF, where it comes from the name of the set the volume is of.
fn udf_uuid(
    read: impl Fn(u64) -> io::Result<Box<Sectors>>,
    session: u64,
) -> io::Result<Option<String>> {
    let int = |d: &Sectors, at: usize, bytes: usize| {
        (d.0[at..at + bytes].iter().rev()).fold(0, |all, b| (all << 8) | u64::from(*b))
    };
    // how big a block is, is not said: it is what finds the first descriptor at the 256th, or at the
    // 512th of a disc that was not closed
    for block in [512, 1024, 2048, 4096] {
        // (each says what it is, and which block it is in)
        let descriptor = |what: u64, at: u64| -> io::Result<Option<Box<Sectors>>> {
            let d = read(at * block)?;
            Ok((int(&d, 0, 2) == what && int(&d, 12, 4) == at).then_some(d))
        };
        let anchor = match descriptor(2, session / block + 256)? {
            None => descriptor(2, session / block + 512)?,
            found => found,
        };
        let Some(anchor) = anchor else {
            continue;
        };
        // where the others are; the volume's own is one of them
        let (first, blocks) = (int(&anchor, 20, 4), int(&anchor, 16, 4) / block);
        for at in first..first + blocks.min(64) {
            if let Some(volume) = descriptor(1, at)? {
                return Ok(set_uuid(&volume.0[72..200]));
            }
        }
        return Ok(None);
    }
    Ok(None)
}

/// What blkid makes of that name (128 bytes: how its letters are written, the letters, how many bytes that
/// is). It should begin with sixteen hexadecimal digits that no other has; for letters that are not digits,
/// their codes.
fn set_uuid(name: &[u8]) -> Option<String> {
    let used = &name[1..usize::from(name[127]).clamp(1, 127)];
    let letters: String = match name[0] {
        8 => used.iter().map(|b| char::from(*b)).collect(),
        16 => {
            let units = used.as_chunks().0.iter().map(|b| u16::from_be_bytes(*b));
            char::decode_utf16(units).map_while(Result::ok).collect()
        }
        _ => return None,
    };
    let b = letters.split('\0').next().unwrap_or_default().as_bytes();
    if b.len() < 8 {
        return None;
    }
    let mut start = [0; 16];
    let n = b.len().min(16);
    start[..n].copy_from_slice(&b[..n]);
    let digits = start.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    let as_is = |b: &[u8]| String::from_utf8_lossy(b).to_lowercase();
    let codes = |b: &[u8]| -> String { b.iter().map(|b| format!("{b:02x}")).collect() };
    Some(match digits {
        0..8 => codes(&start[..8]),
        8..16 => as_is(&start[..8]) + &codes(&start[8..12]),
        _ => as_is(&start),
    })
}

/// Makes the kernel look for what a drive has, after `Medium::forget`.
pub fn look_again(scan: &Path) -> io::Result<()> {
    write_attr(scan, "- - -")
}

fn write_attr(file: &Path, value: &str) -> io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .open(file)?
        .write_all(value.as_bytes())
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
        // names in any language, whatever the service was started with
        .env("LC_ALL", "C.UTF-8")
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

/// The most time and memory to try a passphrase in. The volume itself says how much each of its key
/// slots takes, and whoever made the stick wrote that: up to hours and 4 GB, as root. cryptsetup asks
/// for about two seconds a slot, and at most 1 GiB, on the computer the volume is made on.
const UNLOCK_TIME: Duration = Duration::from_secs(90);
const UNLOCK_MEMORY: u64 = (1 << 30) + (256 << 20);

/// Opens `b` with `passphrase` (given to cryptsetup on its standard input, never in its arguments)
/// as `b.mapping()`; waits a moment for udev to probe what is in it.
pub fn unlock(tools: &Tools, b: &Block, passphrase: &Secret) -> Result<(), UnlockError> {
    unlock_within(tools, b, passphrase, UNLOCK_TIME)
}

fn unlock_within(
    tools: &Tools,
    b: &Block,
    passphrase: &Secret,
    most: Duration,
) -> Result<(), UnlockError> {
    let name = b.mapping();
    let mut cmd = Command::new(&tools.cryptsetup);
    cmd.args(["open", "--type", "luks", "--tries", "1"])
        .arg(&b.dev)
        .arg(&name)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            let most = libc::rlimit {
                rlim_cur: UNLOCK_MEMORY,
                rlim_max: UNLOCK_MEMORY,
            };
            if libc::setrlimit(libc::RLIMIT_DATA, &most) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // after whatever else the computer does
            libc::nice(10);
            Ok(())
        });
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| UnlockError::Other(format!("cryptsetup: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        // a line, as cryptsetup reads a passphrase that is not from a terminal
        let _ = stdin.write_all(passphrase.as_bytes());
        let _ = stdin.write_all(b"\n");
    }
    // (what it says, a line or two, waits in the pipe meanwhile)
    let ended =
        crate::seat::pidfd_open(child.id()).and_then(|p| crate::unix::readable(&p, Some(most)));
    if !matches!(ended, Ok(true)) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(UnlockError::Other(match ended {
            Ok(_) => {
                "its passphrase takes too long to try here: open it on the computer it was made on"
                    .into()
            }
            Err(e) => format!("cryptsetup: {e}"),
        }));
    }
    let out = child
        .wait_with_output()
        .map_err(|e| UnlockError::Other(format!("cryptsetup: {e}")))?;
    match out.status.code() {
        Some(0) => {}
        // no key slot takes this passphrase
        Some(2) => return Err(UnlockError::Wrong),
        // out of memory: ours, or the computer's
        Some(3) => {
            return Err(UnlockError::Other(
                "its passphrase takes too much memory to try here: open it on the computer it was made on"
                    .into(),
            ))
        }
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

/// The filesystems a stick can be formatted with: (name, mkfs program, MBR and GPT partition types,
/// the longest name).
pub const FORMATS: &[(&str, &str, &str, &str, usize)] = &[
    ("exfat", "mkfs.exfat", "7", BASIC_DATA, 11),
    ("vfat", "mkfs.fat", "c", BASIC_DATA, 11),
    ("ext4", "mkfs.ext4", "83", LINUX_DATA, 16),
];
const BASIC_DATA: &str = "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7";
const LINUX_DATA: &str = "0FC63DAF-8483-4772-8E79-3D69D8477DE4";

/// As far as an MBR partition reaches: 2^32 sectors.
const MBR_REACH: u64 = 512 << 32;

/// Checks a name for `fstype`: printable, not too long, with nothing its mkfs refuses (that comes
/// after what was there is erased); FAT's in capitals, as it keeps them.
pub fn label_for(fstype: &str, label: &str) -> Result<String, String> {
    let (.., max) = FORMATS
        .iter()
        .find(|f| f.0 == fstype)
        .ok_or_else(|| format!("no filesystem {fstype:?} (exfat, vfat or ext4)"))?;
    let label = label.trim();
    if label.chars().any(|c| c.is_control() || c == '/') {
        return Err("the name has a character it cannot hold".into());
    }
    if fstype == "vfat"
        && (!label.is_ascii() || label.contains(|c| "*?.,;:\\|+=<>[]\"".contains(c)))
    {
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
        // (its bytes, in UTF-8)
        return Err(if fstype == "ext4" {
            format!("the name is too long ({max} letters at most, an accented one counts as two)")
        } else {
            format!("the name is too long ({max} at most)")
        });
    }
    Ok(label)
}

/// The disk an open descriptor is on: its `diskseq` (None: not a disk, or a kernel without it).
fn seq_of(f: &fs::File) -> Option<u64> {
    const BLKGETDISKSEQ: libc::Ioctl = 0x8008_1280_u32 as libc::Ioctl;
    let mut seq = 0u64;
    // SAFETY: the call writes a u64 there.
    (unsafe { libc::ioctl(f.as_raw_fd(), BLKGETDISKSEQ, &mut seq) } == 0).then_some(seq)
}

/// Why `format` erased nothing: the disk seen is not the one there now.
pub const SWAPPED: &str = "it was unplugged, or another one is in its place: nothing was erased";

/// Why what `format` made is not to be used: from its first step to its last, the disk must be there.
/// (Not that it is another card: a reader that was reset looks the same.)
pub const LOST: &str =
    "it was taken out, or its connection was lost, before it was ready: it is erased, format it again";

/// Opens `disk`, if it is still the one that was seen. At each open the kernel looks whether the card
/// in a reader was changed.
fn open_seen(disk: &Block) -> Result<fs::File, String> {
    let f = fs::File::open(&disk.dev).map_err(|e| match e.raw_os_error() {
        Some(libc::ENOENT | libc::ENXIO | libc::ENODEV | libc::ENOMEDIUM) => SWAPPED.into(),
        _ => format!("{}: {e}", disk.dev.display()),
    })?;
    if seq_of(&f) == disk.seq {
        Ok(f)
    } else {
        Err(SWAPPED.into())
    }
}

/// Between a tool and the next: whether the disk is still that one.
fn still_there(disk: &Block) -> Result<(), String> {
    open_seen(disk).map(drop).map_err(|_| LOST.into())
}

/// Erases `disk` (a whole disk) and makes one partition on it with a new `fstype` filesystem named
/// `label` (see `label_for`). Nothing on it may be mounted or open: the caller holds it.
pub fn format(tools: &Tools, disk: &Block, fstype: &str, label: &str) -> Result<(), String> {
    if disk.partition {
        return Err(format!("{} is a partition, not a disk", disk.dev.display()));
    }
    let (_, mkfs, mbr, gpt, _) = FORMATS
        .iter()
        .find(|f| f.0 == fstype)
        .ok_or_else(|| format!("no filesystem {fstype:?} (exfat, vfat or ext4)"))?;
    let mkfs = tools.sbin.join(mkfs);
    if !mkfs.exists() {
        return Err(format!("{} is not installed", mkfs.display()));
    }
    // an MBR as far as it reaches: what reads sticks (TVs, cameras) knows it best
    let table = if disk.size <= MBR_REACH {
        ("dos", *mbr)
    } else if fstype == "vfat" {
        return Err("FAT32 goes up to 2 TB: choose another filesystem".into());
    } else {
        ("gpt", *gpt)
    };
    // The tools go by its name (`/dev/sda`), which the kernel gives to the next stick once this one
    // is pulled out, but not while it is open: it stays open until they are done, and what they find
    // under that name is this stick or nothing. A card in a reader is not held by that: `make` looks
    // again before each tool, and what one writes once the card was changed is refused.
    let open = (open_seen(disk)?, Held::new(disk));
    let r = make(tools, disk, table, fstype, &mkfs, label);
    // whatever a tool said, or not, of a disk that went away under it
    let there = still_there(disk);
    drop(open);
    there.and(r)
}

/// What `format` does once it is sure of the disk: `table` is the kind of partition table and the
/// partition's type in it.
fn make(
    tools: &Tools,
    disk: &Block,
    table: (&str, &str),
    fstype: &str,
    mkfs: &Path,
    label: &str,
) -> Result<(), String> {
    run(Command::new(&tools.wipefs)
        .args(["--all", "--quiet"])
        .arg(&disk.dev))?;
    still_there(disk)?;
    // one partition over the whole disk, as a stick comes; what an older one there had goes too
    let mut sf = Command::new(&tools.sfdisk)
        .args(["--quiet", "--wipe", "always", "--wipe-partitions", "always"])
        .args(["--label", table.0])
        .arg(&disk.dev)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("sfdisk: {e}"))?;
    if let Some(mut i) = sf.stdin.take() {
        let _ = writeln!(i, "start=2048, type={}", table.1);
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
        if Instant::now() > until || !disk.sysfs.exists() {
            return Err(format!("{} did not come", part.display()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    still_there(disk)?;
    run(mkfs_command(mkfs, fstype, label).arg(&part))?;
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

/// What makes a `fstype` filesystem named `label`, but for where.
fn mkfs_command(mkfs: &Path, fstype: &str, label: &str) -> Command {
    let mut c = Command::new(mkfs);
    match fstype {
        "vfat" => c.args(["-F", "32"]),
        // anyone's to use, as a stick is expected to be, on computers that open it without doors
        "ext4" => c.args(["-q", "-F", "-E", "root_perms=0777"]),
        _ => &mut c,
    };
    if !label.is_empty() {
        c.args([if fstype == "vfat" { "-n" } else { "-L" }, label]);
    }
    c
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

#[cfg(test)]
impl Medium {
    /// As if its drive had said nothing for `time` more.
    pub(crate) fn silent_for(&mut self, time: Duration) {
        if let Some(since) = &mut self.silent {
            *since -= time;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_drives::Drives;

    /// An empty file as big as a disk, to try the tools on; gone at the end.
    struct Image(PathBuf);

    impl Image {
        fn new(name: &str, size: u64) -> Image {
            let p = std::env::temp_dir().join(format!("hyprseat-{name}-{}", std::process::id()));
            fs::File::create(&p).unwrap().set_len(size).unwrap();
            Image(p)
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    fn installed(tool: &str) -> bool {
        let there = Tools::system().sbin.join(tool).exists();
        if !there {
            eprintln!("skipped: {tool} is not installed");
        }
        there
    }

    /// A volume on nothing, and tools whose cryptsetup is this script.
    fn with_cryptsetup(name: &str, does: &str) -> (Image, Tools, Block) {
        use std::os::unix::fs::PermissionsExt;
        let script = Image::new(name, 0);
        fs::write(&script.0, format!("#!/bin/sh\n{does}\n")).unwrap();
        fs::set_permissions(&script.0, fs::Permissions::from_mode(0o755)).unwrap();
        let tools = Tools {
            cryptsetup: script.0.clone(),
            udevadm: None,
            ..Tools::system()
        };
        let b = Block {
            dev: "/dev/null".into(),
            sysfs: std::env::temp_dir(),
            major: 0,
            minor: 0,
            size: 0,
            partition: false,
            fstype: "crypto_LUKS".into(),
            label: String::new(),
            uuid: "0-1".into(),
            seq: None,
        };
        (script, tools, b)
    }

    /// Tries a passphrase; again while another test's child, between its fork and its program, still
    /// has the script open to write.
    fn try_it(tools: &Tools, b: &Block, most: Duration) -> Result<(), UnlockError> {
        let secret = Secret::new(b"synthetic".to_vec());
        loop {
            match unlock_within(tools, b, &secret, most) {
                Err(UnlockError::Other(e)) if e.contains("Text file busy") => continue,
                r => return r,
            }
        }
    }

    #[test]
    fn a_passphrase_is_tried_for_so_long_and_in_so_much_memory() {
        let most = Duration::from_secs(20);
        let (_script, tools, b) = with_cryptsetup("slow", "exec sleep 60");
        let began = Instant::now();
        let e = try_it(&tools, &b, Duration::from_millis(300)).unwrap_err();
        assert!(
            matches!(&e, UnlockError::Other(e) if e.contains("too long")),
            "{e:?}"
        );
        assert!(began.elapsed() < Duration::from_secs(10));

        // cryptsetup's own 1 GiB, and what it needs besides
        let (_script, tools, b) = with_cryptsetup("big", "ulimit -d >&2; exit 1");
        let e = try_it(&tools, &b, most).unwrap_err();
        assert_eq!(e, UnlockError::Other("cryptsetup: 1310720".into()));
        // what it answers when that is not enough
        let (_script, tools, b) = with_cryptsetup("bigger", "exit 3");
        let e = try_it(&tools, &b, most).unwrap_err();
        assert!(
            matches!(&e, UnlockError::Other(e) if e.contains("too much memory")),
            "{e:?}"
        );

        // it has what was typed, and the answer is its own
        let (_script, tools, b) =
            with_cryptsetup("wrong", "read -r p && [ \"$p\" = synthetic ] && exit 2");
        assert_eq!(try_it(&tools, &b, most), Err(UnlockError::Wrong));
        let (_script, tools, b) = with_cryptsetup("right", "exit 0");
        assert_eq!(try_it(&tools, &b, most), Ok(()));
    }

    #[test]
    fn a_name_is_refused_before_what_was_there_is_erased() {
        for (fs, name, said) in [
            ("exfat", "Foto di Natale", "too long (11 at most)"),
            ("vfat", "FOTO+VIDEO", "plain letters"),
            ("vfat", "Città", "plain letters"),
            (
                "ext4",
                "Fotografie di Natale",
                "too long (16 letters at most",
            ),
            // 16 letters, 17 bytes
            ("ext4", "Foto di papà 026", "an accented one counts as two"),
            ("exfat", "a/b", "cannot hold"),
            ("ntfs", "Foto", "no filesystem"),
        ] {
            let e = label_for(fs, name).unwrap_err();
            assert!(e.contains(said), "{fs} {name:?}: {e}");
        }
        assert_eq!(label_for("vfat", " Foto 1 ").unwrap(), "FOTO 1");
        assert_eq!(label_for("exfat", "Perché no?").unwrap(), "Perché no?");
    }

    /// Whatever name `label_for` accepts, the tool takes: every character one can type, and the
    /// longest name.
    #[test]
    fn every_name_accepted_makes_a_filesystem() {
        for (fstype, mkfs, .., max) in FORMATS.iter().filter(|f| installed(f.1)) {
            let mut names = vec![
                "X".repeat(*max),
                "-n".into(),
                "Perché ñ".into(),
                "照片".into(),
            ];
            let typed: Vec<char> = (' '..='~')
                .filter(|c| label_for(fstype, &format!("a{c}a")).is_ok())
                .collect();
            assert!(typed.len() > 60, "{fstype}: {typed:?}");
            names.extend(
                typed
                    .chunks(max - 2)
                    .map(|c| format!("a{}a", c.iter().collect::<String>())),
            );
            for name in names {
                let Ok(label) = label_for(fstype, &name) else {
                    continue;
                };
                let img = Image::new(&format!("label-{fstype}"), 48 << 20);
                let r =
                    run(mkfs_command(&Tools::system().sbin.join(mkfs), fstype, &label).arg(&img.0));
                assert_eq!(r, Ok(()), "{fstype} {label:?}");
            }
        }
    }

    #[test]
    fn a_disk_an_mbr_cannot_reach_the_end_of_gets_a_gpt() {
        if !["wipefs", "sfdisk", "mkfs.ext4", "mkfs.fat"]
            .iter()
            .all(|t| installed(t))
        {
            return;
        }
        let tools = Tools {
            udevadm: None,
            ..Tools::system()
        };
        for (size, table) in [(64 << 20, "dos"), (4 << 40, "gpt")] {
            let disk = Image::new(&format!("{table}-"), size);
            // (what the kernel would make of the partition)
            let part = partition_node(&disk.0);
            let _part = Image(part.clone());
            fs::File::create(&part).unwrap().set_len(16 << 20).unwrap();
            let b = Block {
                dev: disk.0.clone(),
                sysfs: std::env::temp_dir(),
                major: 0,
                minor: 0,
                size,
                partition: false,
                fstype: String::new(),
                label: String::new(),
                uuid: String::new(),
                seq: None,
            };
            assert_eq!(format(&tools, &b, "ext4", "Dati"), Ok(()));
            let out = Command::new(&tools.sfdisk)
                .args(["--json"])
                .arg(&disk.0)
                .output()
                .unwrap();
            let t: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let t = &t["partitiontable"];
            assert_eq!(t["label"], table);
            let sectors = t["partitions"][0]["size"].as_u64().unwrap();
            assert!(
                sectors * 512 > size - (4 << 20),
                "{table}: {sectors} sectors"
            );
            // anyone's to write on, on a computer that opens it without doors
            if installed("debugfs") {
                let out = Command::new("debugfs")
                    .args(["-R", "stat /"])
                    .arg(&part)
                    .output()
                    .unwrap();
                let root = String::from_utf8_lossy(&out.stdout);
                assert!(root.contains("Mode:  0777"), "{root}");
            }
            // FAT32 does not go that far: refused, nothing touched
            if table == "gpt" && installed("mkfs.fat") {
                let e = format(&tools, &b, "vfat", "");
                assert!(e.clone().unwrap_err().contains("2 TB"), "{e:?}");
            }
        }
    }

    const STICK: &str = "3-2:0951:1666";

    fn sda(f: &Drives) -> Block {
        let dir = f.root.join(Drives::disk("3-2", 0, "sda"));
        block_at(&f.host(), &dir).unwrap()
    }

    /// The disk goes away under each of the tools in turn, whatever that one says: the next ones do not
    /// run (its name may be another disk's by then), and it is not said to be ready.
    #[test]
    fn a_disk_that_goes_away_while_it_is_formatted_is_never_ready() {
        for (under, runs) in [("wipefs", 1), ("sfdisk", 2), ("mkfs.exfat", 3)] {
            for says in ["exit 0", "echo no >&2; exit 1"] {
                let f = Drives::new("goes");
                f.stick(STICK, "sda", 0, None, "");
                f.on(
                    under,
                    &format!(": > \"${{d%1}}1\"; rm \"${{d%1}}\"; {says}"),
                );
                let r = format(&f.tools(), &sda(&f), "exfat", "");
                assert_eq!(r, Err(LOST.into()), "{under}, {says}");
                assert_eq!(f.ran().len(), runs, "{under}, {says}");
            }
        }
        // a tool that fails on a disk that is there says why
        let f = Drives::new("fails");
        f.stick(STICK, "sda", 0, None, "");
        f.on("mkfs.exfat", "echo 'no room' >&2; exit 1");
        let r = format(&f.tools(), &sda(&f), "exfat", "");
        assert_eq!(r, Err("mkfs.exfat: no room".into()));
        // the kernel does not look at its card meanwhile: it would let a tool write to the next one
        let polls = format!("{}/events_poll_msecs", Drives::disk("3-2", 0, "sda"));
        f.on(
            "mkfs.exfat",
            &format!("cp {0}/{polls} {0}/seen", f.root.display()),
        );
        format(&f.tools(), &sda(&f), "exfat", "").unwrap();
        assert_eq!((f.read("seen"), f.read(&polls)), ("0".into(), "-1".into()));
        // and what went away before the first one was not erased
        let disk = sda(&f);
        fs::remove_file(&disk.dev).unwrap();
        f.ran();
        let r = format(&f.tools(), &disk, "exfat", "");
        assert_eq!((r, f.ran().len()), (Err(SWAPPED.into()), 0));
    }

    /// The UUID read from an image, and the one that udev (blkid) says; its kind, and where the last session
    /// begins, are what is asked.
    fn uuids(disk: &Path, fstype: &str, session: u64) -> (Option<String>, String) {
        let says = |tag: &str| {
            let out = Command::new("blkid")
                .args(["-p", "-o", "value", "-s", tag, "-H"])
                .arg(format!("session_offset={session}"))
                .arg(disk)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        assert_eq!(says("TYPE"), fstype);
        let whole = Block {
            dev: disk.into(),
            sysfs: "/nonexistent".into(),
            major: 0,
            minor: 0,
            size: 512 << 20,
            partition: false,
            fstype: fstype.into(),
            label: String::new(),
            uuid: String::new(),
            seq: None,
        };
        let on = Medium {
            on: whole.clone(),
            disk: whole,
            inode: 0,
            session,
            silent: None,
        };
        let file = fs::File::open(disk).unwrap();
        let read = on.uuid(|at| read_past(&file, at)).unwrap();
        (read, says("UUID"))
    }

    /// With the real tools, for everything that is mounted.
    #[test]
    fn a_uuid_is_read_where_each_filesystem_has_it() {
        let luks =
            "luksFormat -q --pbkdf pbkdf2 --pbkdf-force-iterations 1000 --key-file /proc/version";
        for (fstype, tool, args) in [
            ("vfat", "mkfs.vfat", "-F 32"),
            ("vfat", "mkfs.vfat", "-F 16"),
            ("exfat", "mkfs.exfat", ""),
            ("ntfs", "mkfs.ntfs", "-F -Q"),
            ("ext4", "mkfs.ext4", "-q -F"),
            ("btrfs", "mkfs.btrfs", "-q"),
            ("xfs", "mkfs.xfs", "-q"),
            ("f2fs", "mkfs.f2fs", "-q"),
            ("crypto_LUKS", "cryptsetup", luks),
            ("iso9660", "xorrisofs", "-quiet /proc/version -o"),
            ("udf", "mkudffs", ""),
        ] {
            if !["blkid", tool].iter().all(|t| installed(t)) {
                continue;
            }
            let disk = Image::new("uuid", 512 << 20);
            let made = Command::new(Tools::system().sbin.join(tool))
                .args(args.split_whitespace())
                .arg(&disk.0)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            // (a container may not have what cryptsetup needs of the kernel)
            if tool == "cryptsetup" && !made.status.success() {
                eprintln!("cryptsetup cannot make one here: not tried");
                continue;
            }
            assert!(made.status.success(), "{fstype}: {made:?}");
            let same = |session: u64| {
                let (read, said) = uuids(&disk.0, fstype, session);
                assert_eq!(read, Some(said), "{fstype} {args}");
            };
            same(0);
            if fstype == "iso9660" {
                // on a disc written twice, the second time; made on another day than it was changed, and
                // then never changed
                let (first, second) = (fs::read(&disk.0).unwrap(), 4 << 20);
                let file = fs::OpenOptions::new().write(true).open(&disk.0).unwrap();
                file.write_all_at(&first[..65536], second).unwrap();
                for (at, date) in [(813, b"2001020304050607\0"), (830, b"0000000000000000\0")] {
                    file.write_all_at(date, second + 32768 + at).unwrap();
                    same(second);
                }
            }
        }
    }

    /// On a disc written more than once the last session is the one that is mounted.
    #[test]
    fn a_disc_is_told_by_its_last_session() {
        let f = Drives::new("sessions");
        let iso = "E:ID_FS_TYPE=iso9660\nE:ID_FS_UUID=2026-01-02-03-04-05-06\n";
        f.stick("3-2:0e8d:1806", "sr0", 0, Some(14), iso);
        f.write(
            "udev/b8:0",
            "E:ID_CDROM_MEDIA_SESSION_LAST_OFFSET=2097152\n",
        );
        let mut disc = vec![0; 4 << 20];
        // (this one's filesystem is on its partition)
        let at = (1 << 20) + 2097152 + 32768;
        disc[at..at + 6].copy_from_slice(b"\x01CD001");
        disc[at + 830..at + 846].copy_from_slice(b"2026010203040506");
        fs::write(f.root.join("dev/sr0"), disc).unwrap();
        let disk = Drives::disk("3-2", 0, "sr0");
        let mut on = Medium::of(&f.host(), &f.root.join(&disk).join("sr01")).unwrap();
        f.write(&format!("{disk}/diskseq"), "15\n");
        assert_eq!(on.now(None, DISC), Became::Same);
    }

    /// A UDF volume is told by the name of its set, which programs write in their own ways: as blkid does.
    #[test]
    fn a_udf_volume_is_told_as_udev_tells_it() {
        if !installed("blkid") {
            return;
        }
        let bytes = |s: &str| [&[8], s.as_bytes()].concat();
        let wide = |s: &str| -> Vec<u8> {
            let units = s.encode_utf16().flat_map(u16::to_be_bytes);
            [16].into_iter().chain(units).collect()
        };
        for (block, session, nth, set) in [
            (512, 0, 256, bytes("5B2A1c3d4e5f6071LinuxUDF")),
            (1024, 0, 256, wide("5B2A1c3d4e5f6071")),
            (2048, 0, 256, bytes("3A7C4F10UNDEFINED")),
            (4096, 0, 256, bytes("Holidays, 2026")),
            // (not closed, and written twice; in blocks)
            (2048, 0, 512, wide("Città di mare")),
            (2048, 1504, 256, bytes("9f8e7d6c5b4a3f2eSecond")),
            (512, 0, 256, b"\x08caf\xe9 del mare".to_vec()),
            // too short to tell it from others
            (2048, 0, 256, bytes("disc")),
        ] {
            let mut volume = vec![0; (session + nth) * block + 4096];
            let mut put =
                |at: usize, what: &[u8]| volume[at..at + what.len()].copy_from_slice(what);
            for (i, id) in ["BEA01", "NSR02", "TEA01"].iter().enumerate() {
                let at = session * block + 32768 + i * block.max(2048);
                put(at + 1, id.as_bytes());
            }
            let mut descriptor = |what: u8, at: usize, has: &[(usize, &[u8])]| {
                put(at * block, &[what]);
                put(at * block + 12, &(at as u32).to_le_bytes());
                has.iter().for_each(|(i, what)| put(at * block + i, what));
            };
            // the first says where the others are: four blocks, from the 128th on
            let (others, four) = (session + 128, (4 * block as u32).to_le_bytes());
            let start = (others as u32).to_le_bytes();
            descriptor(2, session + nth, &[(16, &four), (20, &start)]);
            let letters = b"\0OSTA Compressed Unicode".as_slice();
            let complies = b"*OSTA UDF Compliant".as_slice();
            descriptor(6, others, &[(20, letters), (217, complies), (240, &[1, 2])]);
            let long = [set.len() as u8];
            descriptor(1, others + 1, &[(72, &set), (199, &long), (200, letters)]);
            let image = Image::new("udf", 0);
            fs::write(&image.0, &volume).unwrap();
            let (read, said) = uuids(&image.0, "udf", (session * block) as u64);
            assert_eq!(read.unwrap_or_default(), said, "{set:?}");
            assert_eq!(said.is_empty(), set.len() < 8, "{set:?}");
        }
    }
}
