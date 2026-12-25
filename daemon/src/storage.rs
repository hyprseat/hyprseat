//! Storage of the seats: filesystems on claimed devices, mounted once by the daemon where only
//! root sees them, and shown to each user who may use them through a door of their own: a mount
//! of the same filesystem in `/run/media/<user>/<label>`, idmapped so that the files are theirs,
//! read-only if they may only read. See docs/design/m4.md.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::input::{self, Claim, Host, UsbDevice};
use crate::seat::User;
use crate::secret::Secret;
use crate::volumes::{self, Became, Block, Held, Medium, UnlockError, CARD, DISC};

/// A filesystem on a claimed device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fs {
    /// `/dev/sda1`.
    pub dev: PathBuf,
    pub major: u32,
    pub minor: u32,
    pub sysfs: PathBuf,
    /// As udev (blkid) names it: `vfat`, `ext4`...
    pub fstype: String,
    pub label: String,
    pub uuid: String,
    /// What it was found on: a card may be taken out from under it.
    pub on: Medium,
}

impl Fs {
    /// What tells it apart from any other, also after a replug that reuses its device number.
    fn key(&self) -> String {
        format!("{}:{}:{}", self.major, self.minor, self.uuid)
    }

    /// Its directory name, in the neutral place and in each door's.
    fn name(&self) -> String {
        [&self.label, &self.uuid]
            .into_iter()
            .map(|s| clean_name(s))
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| format!("disk-{}-{}", self.major, self.minor))
    }
}

/// A name usable as one directory: no `/`, no control characters, not `.` or `..`.
fn clean_name(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| if c == '/' || c.is_control() { '_' } else { c })
        .take(64)
        .collect();
    let s = s.trim().to_string();
    if s == "." || s == ".." {
        String::new()
    } else {
        s
    }
}

/// The filesystem types the daemon mounts, and the kernel's name for each.
fn mount_type(fstype: &str) -> Option<&'static str> {
    Some(match fstype {
        "vfat" => "vfat",
        "exfat" => "exfat",
        "ntfs" | "ntfs3" => "ntfs3",
        "ext2" => "ext2",
        "ext3" => "ext3",
        "ext4" => "ext4",
        "btrfs" => "btrfs",
        "xfs" => "xfs",
        "f2fs" => "f2fs",
        "iso9660" => "iso9660",
        "udf" => "udf",
        _ => return None,
    })
}

/// Filesystems without owners of their own: every file is root's, readable by all; doors make
/// them their user's. An ext filesystem says itself what an error in it does, which may be to stop
/// the kernel: not on a stick anybody plugs in.
fn options(mount_type: &str) -> &'static str {
    match mount_type {
        "vfat" => "uid=0,gid=0,fmask=0022,dmask=0022,shortname=mixed,utf8,flush",
        "exfat" | "ntfs3" => "uid=0,gid=0,fmask=0022,dmask=0022",
        "ext2" | "ext3" | "ext4" => "errors=remount-ro",
        _ => "",
    }
}

/// Those to read a write-protected filesystem whose journal has something to be written first: without
/// it.
fn unreplayed(mount_type: &str) -> Option<&'static str> {
    match mount_type {
        "ext3" | "ext4" => Some("errors=remount-ro,noload"),
        "xfs" | "f2fs" => Some("norecovery"),
        "btrfs" => Some("rescue=nologreplay"),
        _ => None,
    }
}

/// What keeps a filesystem from opening as it should.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// It was not ejected where it was used last, or needs a repair: it opens, only to be read.
    Unclean,
    /// It does not open: a repair may help.
    Failed,
    /// It is of a kind Hyprseat does not open, or this computer cannot.
    Unknown,
    /// Something still has it open from before.
    Held,
    /// It is on several disks (btrfs), and not all of them are plugged in.
    Missing,
    /// It is write-protected, and something has to be written on it before it opens.
    Protected,
    /// This computer cannot open it until it is restarted: its kernel was upgraded.
    Restart,
    /// Nothing on it is recognised: it is new, or encrypted, or damaged.
    Unrecognised,
}

impl Problem {
    /// As the API says it.
    pub fn as_str(self) -> &'static str {
        match self {
            Problem::Unclean => "unclean",
            Problem::Failed => "failed",
            Problem::Unknown => "unknown",
            Problem::Held => "held",
            Problem::Missing => "missing",
            Problem::Protected => "protected",
            Problem::Restart => "restart",
            Problem::Unrecognised => "unrecognised",
        }
    }
}

/// How many times a filesystem that does not open is tried, at every reconcile, until it is
/// unplugged, or another comes or goes.
const TRIES: u8 = 3;

/// The filesystems below `dev` (a USB device's sysfs directory), as udev has probed them.
pub fn filesystems(host: &Host, dev: &Path) -> Vec<Fs> {
    let mut out = Vec::new();
    let mut stack = vec![dev.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            // real directories only: sysfs links lead out of the subtree
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(e.path());
            }
        }
        let is_block = fs::read_link(dir.join("subsystem"))
            .ok()
            .is_some_and(|l| l.file_name().is_some_and(|n| n == "block"));
        if !is_block {
            continue;
        }
        // an encrypted volume Hyprseat opened: what is in it is the stick's too
        for h in volumes::holders(&dir) {
            if volumes::dm_name(&h).is_some_and(|n| n.starts_with(volumes::PREFIX)) {
                stack.push(h);
            }
        }
        let Some((major, minor)) = fs::read_to_string(dir.join("dev")).ok().and_then(|s| {
            let (a, b) = s.trim().split_once(':')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        }) else {
            continue;
        };
        let props = udev_props(host, &format!("b{major}:{minor}"));
        if props.get("ID_FS_USAGE").map(String::as_str) != Some("filesystem")
            || gives_way(host, &dir)
        {
            continue;
        }
        // a card no longer in its reader has nothing, though the kernel may still list it
        let Some(on) = Medium::of(host, &dir).filter(Medium::untouched) else {
            continue;
        };
        let Some(name) = fs::read_to_string(dir.join("uevent")).ok().and_then(|u| {
            u.lines()
                .find_map(|l| l.strip_prefix("DEVNAME=").map(str::to_string))
        }) else {
            continue;
        };
        out.push(Fs {
            dev: host.dev.join(name),
            major,
            minor,
            sysfs: dir.clone(),
            fstype: props.get("ID_FS_TYPE").cloned().unwrap_or_default(),
            label: props.get("ID_FS_LABEL").cloned().unwrap_or_default(),
            uuid: props.get("ID_FS_UUID").cloned().unwrap_or_default(),
            on,
        });
    }
    out.sort_by(|a, b| a.dev.cmp(&b.dev));
    out
}

fn udev_props(host: &Host, id: &str) -> BTreeMap<String, String> {
    fs::read_to_string(host.udev_data.join(id))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("E:")?.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Whether what is at `dir` (its sysfs directory) is left alone for what else is on its disk: the
/// kernel opens the whole of a disk or parts of it, not both. An image written on a stick is on the
/// whole and, often, on a part too; or parts were made there afterwards, and the image's mark stayed.
/// The parts go first: the files are there. Not if all they have is what a computer starts from.
pub fn gives_way(host: &Host, dir: &Path) -> bool {
    let part = dir.join("partition").exists();
    let disk = if part { dir.parent() } else { Some(dir) };
    let marked = |d: &Path| volumes::block_at(host, d).filter(|b| !b.fstype.is_empty());
    let Some(whole) = disk.and_then(marked) else {
        return false;
    };
    let boots = |b: &Block| {
        let props = udev_props(host, &format!("b{}:{}", b.major, b.minor));
        let kind = props.get("ID_PART_ENTRY_TYPE").map(String::as_str);
        matches!(kind, Some("0xef" | "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"))
    };
    let parts_first = (fs::read_dir(&whole.sysfs).into_iter().flatten().flatten())
        .filter_map(|e| marked(&e.path()))
        .any(|b| b.partition && (!boots(&b) || mount_type(&whole.fstype).is_none()));
    part != parts_first
}

/// What does not open on the drives of a claim, but for what is locked: filesystems of a kind
/// Hyprseat does not know, the parts of something bigger (RAID, LVM), and disks where nothing is
/// recognised. None of them is an empty stick: there may be somebody's files on it.
pub fn claim_unknown(host: &Host, c: &Claim) -> Vec<MediaInfo> {
    let mut all = claim_blocks(host, c);
    // an encrypted volume that is open is as one disk more
    let inside: Vec<Block> = (all.iter())
        .flat_map(|b| volumes::inside(host, &b.sysfs))
        .collect();
    all.extend(inside);
    let nothing = |b: &&Block| matches!(b.fstype.as_str(), "" | "swap");
    let mut out = Vec::new();
    for disk in all.iter().filter(|b| !b.partition) {
        let on: Vec<&Block> = (all.iter())
            .filter(|b| b.sysfs.starts_with(&disk.sysfs))
            .collect();
        if on.iter().all(nothing) {
            // (a reader with no card in it, a disc, or one udev has not looked at yet: no word)
            if disk.size > 0
                && disk.major != SCSI_CDROM
                && on.iter().all(|b| volumes::probed(host, b))
            {
                out.push(unopened(disk, Problem::Unrecognised));
            }
            continue;
        }
        out.extend(
            on.into_iter()
                .filter(|b| !nothing(b) && b.fstype != "crypto_LUKS")
                .filter(|b| mount_type(&b.fstype).is_none() && !gives_way(host, &b.sysfs))
                .map(|b| unopened(b, Problem::Unknown)),
        );
    }
    out
}

/// The device number of disc drives (linux/major.h).
const SCSI_CDROM: u32 = 11;

fn unopened(b: &Block, problem: Problem) -> MediaInfo {
    MediaInfo {
        dev: b.dev.clone(),
        sysfs: b.sysfs.clone(),
        fstype: b.fstype.clone(),
        label: b.label.clone(),
        doors: Vec::new(),
        size: Some(b.size),
        used: None,
        ejected: Vec::new(),
        problem: Some(problem),
        waiting: Vec::new(),
    }
}

/// The block devices on a claim, as it is now (its peer port included): disks, partitions.
pub fn claim_blocks(host: &Host, c: &Claim) -> Vec<Block> {
    input::with_peer(host, c)
        .iter()
        .filter_map(|c| input::present(host, c))
        .flat_map(|d| volumes::blocks(host, &d.sysfs))
        .collect()
}

/// The filesystems on a claim, as it is now (its peer port included).
pub fn claim_filesystems(host: &Host, c: &Claim) -> Vec<Fs> {
    input::with_peer(host, c)
        .iter()
        .filter_map(|c| input::present(host, c))
        .flat_map(|d| filesystems(host, &d.sysfs))
        .collect()
}

/// The drive a block device is on (`sysfs`: its directory), also from inside an encrypted volume; none
/// once it is gone, whatever is on that port since.
pub fn drive_of(host: &Host, sysfs: &Path) -> Option<UsbDevice> {
    let at = volumes::under(sysfs);
    input::device_above(host, &at).filter(|_| at.exists())
}

/// A drive's disks: a stick has one, a card reader one for each slot (its size is 0 while there is no
/// card in it).
pub fn disks_of(host: &Host, drive: &UsbDevice) -> Vec<Block> {
    volumes::blocks(host, &drive.sysfs)
        .into_iter()
        .filter(|b| !b.partition)
        .collect()
}

/// Who may use a claim's filesystems, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Door {
    pub user: User,
    pub readonly: bool,
}

/// What the daemon wants: for each claim, its doors.
pub type Wanted = Vec<(Claim, Vec<Door>)>;

#[derive(Clone, Debug)]
pub struct Config {
    /// Where filesystems are mounted once, root's only (`/run/hyprseat/media`).
    pub media_dir: PathBuf,
    /// Where users find their doors, as with udisks (`/run/media`).
    pub user_media: PathBuf,
    pub setfacl: PathBuf,
    /// cryptsetup and what formats.
    pub tools: volumes::Tools,
    pub mount: Mount,
    /// Where the modules of the kernels installed are, a directory each.
    pub modules: PathBuf,
}

/// mount(2): what, where, its type, its flags and options.
pub type Mount = fn(&Path, &Path, &str, libc::c_ulong, &str) -> io::Result<()>;

impl Config {
    pub fn system(run_dir: &Path) -> Config {
        Config {
            media_dir: run_dir.join("media"),
            user_media: PathBuf::from("/run/media"),
            setfacl: PathBuf::from("/usr/bin/setfacl"),
            tools: volumes::Tools::system(),
            mount: sys_mount,
            modules: PathBuf::from("/lib/modules"),
        }
    }
}

struct Mounted {
    fs: Fs,
    /// The disk of its card, if that is what it is on.
    held: Option<Arc<Held>>,
    neutral: PathBuf,
    /// Nobody writes on it: it is write-protected, or was not ejected where it was used last.
    readonly: bool,
    problem: Option<Problem>,
    /// Who owns the files as they are on the disk (root on filesystems without owners): doors
    /// show them as their user's.
    owner: (u32, u32),
    /// By uid: where, and whether read-only.
    doors: BTreeMap<u32, (PathBuf, bool)>,
}

/// A filesystem in use, as `media` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInfo {
    pub dev: PathBuf,
    pub sysfs: PathBuf,
    pub fstype: String,
    pub label: String,
    /// (uid, path, read-only)
    pub doors: Vec<(u32, PathBuf, bool)>,
    /// Its size and what is used of it, in bytes; None while it is not mounted.
    pub size: Option<u64>,
    pub used: Option<u64>,
    /// Who closed their door and has not opened it again, while it is still plugged in.
    pub ejected: Vec<u32>,
    pub problem: Option<Problem>,
    /// Who would have a door to it, if it opened.
    pub waiting: Vec<u32>,
}

/// A filesystem that did not open.
struct Failed {
    fs: Fs,
    /// Who would have a door to it.
    waiting: Vec<u32>,
    problem: Problem,
    tries: u8,
    /// Why, the last time: said once.
    why: String,
}

/// A file a program has open under a door.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFile {
    /// The program's name, as the kernel knows it (`soffice.bin`).
    pub program: String,
    pub pid: u32,
    /// Under the door: `Documenti/relazione.odt`; empty for the door itself.
    pub path: String,
}

/// What was unmounted while a program had a file open there: the kernel keeps its filesystem until that
/// is closed, and writes to its card then.
struct Leaving {
    on: Medium,
    held: Arc<Held>,
    end: End,
}

#[derive(Default)]
struct State {
    mounted: BTreeMap<String, Mounted>,
    leaving: Vec<Leaving>,
    /// (filesystem, uid): doors their users closed, kept closed until the filesystem goes away.
    ejected: BTreeMap<(String, u32), Fs>,
    /// Those that did not open, until they go away.
    failed: BTreeMap<String, Failed>,
    /// The filesystems there were the last time: another may be the disk that one was missing.
    present: BTreeSet<String>,
    /// By volume (`Block::mapping`): why what is in it did not open when it was unlocked, and its
    /// kind. Until it is unplugged or moved.
    inside: BTreeMap<String, (Problem, String)>,
    /// Claims being moved: their filesystems stay unmounted meanwhile.
    held: Vec<Claim>,
    /// Volumes just unlocked: kept open a moment though nothing is mounted from them yet.
    unlocked: BTreeMap<String, Instant>,
    /// Drives being formatted, and until when who would cut that off waits (from the first who does).
    formatting: Vec<(UsbDevice, Option<Instant>)>,
    /// The daemon stops: nothing is formatted any more.
    stopping: bool,
}

/// How long a format is waited for by what cannot be refused, as the end of its seat. The service's unit
/// gives the daemon more to stop (`TimeoutStopSec`).
pub const FORMAT_WAIT: Duration = Duration::from_secs(60);

/// Until when who would cut off a format waits for it.
fn wait_until((drive, until): &mut (UsbDevice, Option<Instant>)) -> Instant {
    *until.get_or_insert_with(|| {
        log(format!("waiting for {} to be formatted", drive.id));
        Instant::now() + FORMAT_WAIT
    })
}

pub struct Storage {
    cfg: Config,
    host: Host,
    state: Mutex<State>,
    /// Signalled when a drive is done being formatted.
    formatted: Condvar,
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Storage")
            .field("media_dir", &self.cfg.media_dir)
            .finish_non_exhaustive()
    }
}

/// While alive, the claims' filesystems are unmounted and stay so; see `Storage::hold`.
pub struct Hold {
    storage: Arc<Storage>,
    claims: Vec<Claim>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut st = self.storage.state.lock().unwrap();
        for c in &self.claims {
            if let Some(i) = st.held.iter().position(|h| h == c) {
                st.held.remove(i);
            }
        }
    }
}

/// While alive, a drive is being formatted: what would replug it is refused (`being_formatted`) or
/// waits (`hold`).
pub struct Formatting {
    storage: Arc<Storage>,
    drive: UsbDevice,
}

impl Drop for Formatting {
    fn drop(&mut self) {
        let mut st = self.storage.state.lock().unwrap();
        st.formatting.retain(|(d, _)| d.id != self.drive.id);
        self.storage.formatted.notify_all();
    }
}

fn log(msg: impl AsRef<str>) {
    eprintln!("hyprseatd: storage: {}", msg.as_ref());
}

impl Storage {
    /// Takes over: whatever a previous run left mounted is unmounted.
    pub fn new(cfg: Config, host: Host) -> io::Result<Arc<Storage>> {
        fs::create_dir_all(&cfg.media_dir)?;
        fs::set_permissions(&cfg.media_dir, fs::Permissions::from_mode(0o700))?;
        let s = Arc::new(Storage {
            cfg,
            host,
            state: Mutex::new(State::default()),
            formatted: Condvar::new(),
        });
        s.clear_leftovers(&mut s.state.lock().unwrap());
        Ok(s)
    }

    /// Unmounts the doors and filesystems of a previous run (found in mountinfo), and has the kernel look
    /// by itself again at the readers it held.
    fn clear_leftovers(&self, st: &mut State) {
        let mounts = mountinfo(&self.host).unwrap_or_else(|e| {
            log(format!("what is mounted is not known: {e}"));
            Vec::new()
        });
        let neutral: Vec<&MountLine> = mounts
            .iter()
            .filter(|m| m.point.starts_with(&self.cfg.media_dir))
            .collect();
        for m in &mounts {
            if m.point.starts_with(&self.cfg.user_media) && neutral.iter().any(|n| n.dev == m.dev) {
                log(format!("{}: left by a previous run", m.point.display()));
                detach(&m.point);
                let _ = fs::remove_dir(&m.point);
            }
        }
        for n in neutral {
            let dev = format!("dev/block/{}:{}", n.dev.0, n.dev.1);
            let on = fs::canonicalize(self.host.sys.join(dev)).ok();
            let on = on.and_then(|d| Medium::of(&self.host, &d));
            // (held, so that the kernel looks at its card by itself again once it is gone)
            let card = on.and_then(|on| Some((Arc::new(Held::new(on.disk())?), on)));
            leave(st, card, &n.point);
        }
        let held: Vec<&Path> = (st.leaving.iter())
            .map(|l| l.on.disk().sysfs.as_path())
            .collect();
        volumes::look_by_itself(&self.host, &held);
    }

    /// Lets go of what is mounted from a card that is no longer in its reader. What was not written to
    /// it yet is lost, as when a stick is pulled out; it must not be written to the next card, so the
    /// kernel gives up the reader's disk first, and then finds it again as it is. Returns the disks (by
    /// their sysfs directories) whose drive does not say what is in it, for now: they are left as they are.
    fn let_go(&self, st: &mut State) -> BTreeSet<PathBuf> {
        let mut unsure = BTreeSet::new();
        let mut became = |on: &mut Medium, held: Option<&Held>| {
            // (a disc is not held: nothing is written there)
            let patience = if held.is_some() { CARD } else { DISC };
            let became = on.now(held, patience);
            if became == Became::Unsure {
                unsure.insert(on.disk().sysfs.clone());
            }
            became
        };
        let out: Vec<String> = st
            .mounted
            .iter_mut()
            .filter_map(|(k, m)| {
                (became(&mut m.fs.on, m.held.as_deref()) == Became::TakenOut).then(|| k.clone())
            })
            .collect();
        let mut readers = BTreeSet::new();
        let mut forget = |on: &Medium| match on.forget() {
            Ok(reader) => {
                readers.insert(reader);
            }
            // with its other partition, just now
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => log(format!("{}: {e}", on.dev().display())),
        };
        st.leaving.retain_mut(|l| {
            if l.end.came() {
                return false;
            }
            let became = became(&mut l.on, Some(&l.held));
            if became == Became::TakenOut {
                log(format!(
                    "{}: taken out of its reader with a file still open",
                    l.on.dev().display()
                ));
                forget(&l.on);
            }
            matches!(became, Became::Same | Became::Unsure)
        });
        for m in out
            .iter()
            .filter_map(|k| st.mounted.remove(k))
            .collect::<Vec<_>>()
        {
            log(format!(
                "{}: taken out of its reader without ejecting it",
                m.fs.dev.display()
            ));
            forget(&m.fs.on);
            self.unmount(st, m);
        }
        for r in readers {
            if let Err(e) = volumes::look_again(&r) {
                log(format!("{}: {e}", r.display()));
            }
        }
        // (nothing is written there: these can wait. And while something else is mounted from such a disk
        // nobody may open it, as this does)
        let stays = |f: &mut Fs| {
            unsure.contains(&f.on.disk().sysfs)
                || matches!(f.on.now(None, CARD), Became::Same | Became::Unsure)
        };
        st.ejected.retain(|_, f| stays(f));
        st.failed.retain(|_, f| stays(&mut f.fs));
        unsure
    }

    /// Looks whether the cards in use are still in their readers, and lets go of those that are not
    /// (`Daemon::watch_cards`). Returns how long to wait before the next look.
    pub fn look_at_cards(&self) -> Duration {
        let st = self.state.lock().unwrap();
        let cards: Vec<Arc<Held>> = (st.mounted.values())
            .filter_map(|m| m.held.clone())
            .chain(st.leaving.iter().map(|l| Arc::clone(&l.held)))
            .collect();
        drop(st);
        // (while everything else goes on: a slow stick may take its time)
        for held in cards {
            held.look();
        }
        let unsure = self.let_go(&mut self.state.lock().unwrap());
        Duration::from_millis(if unsure.is_empty() { 2000 } else { 200 })
    }

    /// Whether a claim has this filesystem's drive.
    fn has(&self, c: &Claim, f: &Fs) -> bool {
        drive_of(&self.host, &f.sysfs).is_some_and(|d| input::holds_now(&self.host, c, &d))
    }

    /// Whether what holds something unmounted (`hold`) is this filesystem's drive: the other sticks of
    /// a hub stay open while one is moved or formatted.
    fn is_held(&self, st: &State, f: &Fs) -> bool {
        st.held.iter().any(|h| self.has(h, f))
    }

    /// Marks `drive` as being formatted, until what this returns is dropped. Refused while somebody holds
    /// it, who is about to replug it, and once the daemon stops.
    pub fn formatting(self: &Arc<Self>, drive: &UsbDevice) -> Result<Formatting, String> {
        let mut st = self.state.lock().unwrap();
        if st.stopping {
            return Err("hyprseatd is stopping".into());
        }
        if (st.held.iter()).any(|h| input::holds_now(&self.host, h, drive)) {
            let drive = Claim::device(&drive.id);
            return Err(format!("{drive} is being moved: try again in a moment"));
        }
        st.formatting.push((drive.clone(), None));
        Ok(Formatting {
            storage: Arc::clone(self),
            drive: drive.clone(),
        })
    }

    /// The daemon stops: from now on no drive is formatted, and for those that are the time runs
    /// (`FORMAT_WAIT`), whoever waits for them.
    pub fn last_formats(&self) {
        let mut st = self.state.lock().unwrap();
        st.stopping = true;
        for f in &mut st.formatting {
            wait_until(f);
        }
    }

    /// The drive of `c` that is being formatted, if one is.
    pub fn being_formatted(&self, c: &Claim) -> Option<UsbDevice> {
        let st = self.state.lock().unwrap();
        st.formatting
            .iter()
            .map(|(d, _)| d)
            .find(|d| input::holds_now(&self.host, c, d))
            .cloned()
    }

    /// Returns once no drive of `claims` (None: no drive at all) is being formatted, or after
    /// `FORMAT_WAIT`: what follows replugs them, which leaves a drive erased and not ready.
    pub fn wait_formatted(&self, claims: Option<&[Claim]>) {
        let mut st = self.state.lock().unwrap();
        loop {
            let now = Instant::now();
            let until = st
                .formatting
                .iter_mut()
                .filter(|(d, _)| {
                    claims.is_none_or(|cs| cs.iter().any(|c| input::holds_now(&self.host, c, d)))
                })
                .map(wait_until)
                .filter(|until| *until > now)
                .max();
            let Some(until) = until else { return };
            st = self.formatted.wait_timeout(st, until - now).unwrap().0;
        }
    }

    /// Unmounts the filesystems of `claims` (doors gone at once, whoever uses them) and keeps them
    /// unmounted until the hold is dropped: for moving a device, which replugs it. Nor is any drive of
    /// theirs formatted from now on; one that already is, is waited for (`wait_formatted`).
    pub fn hold(self: &Arc<Self>, claims: &[Claim]) -> Hold {
        let hold = self.unmounted(claims);
        self.wait_formatted(Some(&hold.claims));
        hold
    }

    /// `hold`, without waiting for anything.
    fn unmounted(self: &Arc<Self>, claims: &[Claim]) -> Hold {
        let claims: Vec<Claim> = claims
            .iter()
            .flat_map(|c| input::with_peer(&self.host, c))
            .collect();
        let mut st = self.state.lock().unwrap();
        self.let_go(&mut st);
        st.held.extend(claims.iter().cloned());
        let under: Vec<String> = (st.mounted.iter())
            .filter(|(_, m)| claims.iter().any(|c| self.has(c, &m.fs)))
            .map(|(k, _)| k.clone())
            .collect();
        for k in under {
            if let Some(m) = st.mounted.remove(&k) {
                self.unmount(&mut st, m);
            }
        }
        // locked again: whoever gets the stick next unlocks it themselves
        for c in &claims {
            self.lock_volumes(&mut st, c);
        }
        Hold {
            storage: Arc::clone(self),
            claims,
        }
    }

    /// Makes the mounts what `wanted` says: filesystems on its claims mounted while someone has a
    /// door, each wanted door there (unless its user closed it), everything else unmounted.
    pub fn reconcile(&self, wanted: &Wanted) {
        let mut st = self.state.lock().unwrap();
        let unsure = self.let_go(&mut st);
        let unsure = |f: &Fs| unsure.contains(&f.on.disk().sysfs);
        let mut present = BTreeSet::new();
        let mut want: BTreeMap<String, (Fs, Vec<Door>)> = BTreeMap::new();
        for (c, doors) in wanted {
            let mut its = claim_filesystems(&self.host, c);
            // where the drive does not say what is in it, what is mounted stays, and nothing else is
            its.retain(|f| !unsure(f));
            let mounted = st.mounted.values().map(|m| &m.fs);
            its.extend(mounted.filter(|f| unsure(f) && self.has(c, f)).cloned());
            for f in its {
                if self.is_held(&st, &f) {
                    continue;
                }
                present.insert(f.key());
                if mount_type(&f.fstype).is_none() {
                    continue;
                }
                let doors: Vec<Door> = doors
                    .iter()
                    .filter(|d| !st.ejected.contains_key(&(f.key(), d.user.uid)))
                    .cloned()
                    .collect();
                if !doors.is_empty() {
                    want.insert(f.key(), (f, doors));
                }
            }
        }
        // a closed door opens again once its filesystem is gone and back
        (st.ejected).retain(|(k, _), f| present.contains(k) || unsure(f));
        (st.failed).retain(|k, f| present.contains(k) || unsure(&f.fs));
        if st.present != present {
            st.failed.values_mut().for_each(|f| f.tries = 0);
            st.present = present;
        }
        if !st.inside.is_empty() {
            let there: BTreeSet<String> = (wanted.iter())
                .flat_map(|(c, _)| claim_blocks(&self.host, c))
                .map(|b| b.mapping())
                .collect();
            st.inside.retain(|name, _| there.contains(name));
        }

        let gone: Vec<String> = st
            .mounted
            .keys()
            .filter(|k| !want.contains_key(*k))
            .cloned()
            .collect();
        for k in gone {
            if let Some(m) = st.mounted.remove(&k) {
                self.unmount(&mut st, m);
            }
        }
        for (k, (f, doors)) in &want {
            if !st.mounted.contains_key(k) {
                let waiting: Vec<u32> = doors.iter().map(|d| d.user.uid).collect();
                if let Some(failed) = st.failed.get_mut(k) {
                    failed.waiting = waiting.clone();
                    let in_vain = match failed.problem {
                        // it passes by itself, and then it opens at once
                        Problem::Held => taken(&f.dev),
                        Problem::Restart => self.upgraded(),
                        _ => failed.tries >= TRIES,
                    };
                    if in_vain {
                        continue;
                    }
                }
                // the other disks of a btrfs that is on several, if the same people may use them
                let others: Vec<&Path> = (want.values())
                    .filter(|(o, d)| o.fstype == "btrfs" && o.uuid == f.uuid && d == doors)
                    .map(|(o, _)| o.dev.as_path())
                    .filter(|dev| *dev != f.dev)
                    .collect();
                match self.mount(f, &others) {
                    Ok(m) => {
                        st.failed.remove(k);
                        st.mounted.insert(k.clone(), m);
                    }
                    Err(e) => {
                        let why = e.to_string();
                        let problem = self.problem_of(f, &e);
                        let failed = st.failed.entry(k.clone()).or_insert_with(|| Failed {
                            fs: f.clone(),
                            waiting,
                            problem,
                            tries: 0,
                            why: String::new(),
                        });
                        failed.problem = problem;
                        failed.tries = failed.tries.saturating_add(1);
                        if failed.why != why {
                            log(format!("{} ({}): {why}", f.dev.display(), f.fstype));
                            failed.why = why;
                        }
                        continue;
                    }
                }
            }
            let m = st.mounted.get_mut(k).expect("just mounted");
            let stale: Vec<u32> = m
                .doors
                .iter()
                .filter(|(uid, (_, ro))| {
                    !doors
                        .iter()
                        .any(|d| d.user.uid == **uid && d.readonly == *ro)
                })
                .map(|(uid, _)| *uid)
                .collect();
            for uid in stale {
                if let Some((p, _)) = m.doors.remove(&uid) {
                    detach(&p);
                    let _ = fs::remove_dir(&p);
                }
            }
            for d in doors {
                if m.doors.contains_key(&d.user.uid) {
                    continue;
                }
                match self.open_door(m, d) {
                    Ok(p) => {
                        log(format!(
                            "{} for {} at {}{}",
                            m.fs.dev.display(),
                            d.user.name,
                            p.display(),
                            if d.readonly { " (read-only)" } else { "" }
                        ));
                        m.doors.insert(d.user.uid, (p, d.readonly));
                    }
                    Err(e) => log(format!("{} for {}: {e}", m.fs.dev.display(), d.user.name)),
                }
            }
        }
        self.close_unused(&mut st);
    }

    /// Closes the volumes Hyprseat opened that nothing is mounted from (but those just unlocked):
    /// ejected, their stick gone or given to someone else.
    fn close_unused(&self, st: &mut State) {
        let now = Instant::now();
        st.unlocked
            .retain(|_, at| now.duration_since(*at) < Duration::from_secs(15));
        for (name, dir, on) in volumes::mappings(&self.host) {
            let in_use = volumes::block_at(&self.host, &dir).is_some_and(|b| {
                let key = format!("{}:{}:{}", b.major, b.minor, b.uuid);
                st.mounted.contains_key(&key)
            });
            if in_use {
                // mounted: from now on it closes as soon as nothing is
                st.unlocked.remove(&name);
                continue;
            }
            if on && st.unlocked.contains_key(&name) {
                continue;
            }
            self.lock_volume(st, &name, &dir);
        }
    }

    /// Closes the volumes Hyprseat opened on a claim's devices.
    fn lock_volumes(&self, st: &mut State, c: &Claim) {
        for b in claim_blocks(&self.host, c) {
            for h in volumes::holders(&b.sysfs) {
                if let Some(name) = volumes::dm_name(&h).filter(|n| n.starts_with(volumes::PREFIX))
                {
                    self.lock_volume(st, &name, &h);
                }
            }
            // what somebody found in it is not for whoever gets it next
            st.inside.remove(&b.mapping());
        }
    }

    /// Closes a volume Hyprseat opened (`dir`: its sysfs directory). Its filesystem goes with it,
    /// as with an unplug: whoever ejected it finds it open once it is unlocked again.
    fn lock_volume(&self, st: &mut State, name: &str, dir: &Path) {
        let b = volumes::block_at(&self.host, dir);
        match volumes::lock(&self.cfg.tools, name) {
            Ok(()) => {
                log(format!("{name} locked"));
                if let Some(b) = b {
                    let k = format!("{}:{}:{}", b.major, b.minor, b.uuid);
                    st.ejected.retain(|(e, _), _| *e != k);
                    // why it did not open is all that is left to say of it, beside `unlock`
                    let problem = match st.failed.remove(&k) {
                        Some(f) => Some(f.problem),
                        None if mount_type(&b.fstype).is_some() => None,
                        None if !b.fstype.is_empty() => Some(Problem::Unknown),
                        None => volumes::probed(&self.host, &b).then_some(Problem::Unrecognised),
                    };
                    match problem {
                        Some(p) => st.inside.insert(name.to_string(), (p, b.fstype)),
                        None => st.inside.remove(name),
                    };
                }
            }
            Err(e) => log(format!("{name}: {e}")),
        }
    }

    /// Unlocks an encrypted volume of a claim; the next `reconcile` mounts what is in it.
    pub fn unlock(&self, b: &Block, passphrase: &Secret) -> Result<(), UnlockError> {
        if !b.locked() {
            return Err(UnlockError::Other(format!(
                "{} is not a locked volume",
                b.dev.display()
            )));
        }
        let name = b.mapping();
        let mut st = self.state.lock().unwrap();
        st.unlocked.insert(name.clone(), Instant::now());
        drop(st);
        let r = volumes::unlock(&self.cfg.tools, b, passphrase);
        match &r {
            Ok(()) => log(format!("{} unlocked as {name}", b.dev.display())),
            Err(UnlockError::Wrong) => log(format!("{}: a wrong passphrase", b.dev.display())),
            Err(UnlockError::Other(e)) => log(format!("{}: {e}", b.dev.display())),
        }
        r
    }

    /// Why what is in a locked volume did not open when it was unlocked, and its kind (udev's).
    pub fn inside(&self, b: &Block) -> Option<(Problem, String)> {
        let st = self.state.lock().unwrap();
        st.inside.get(&b.mapping()).cloned()
    }

    /// Erases the disk of the drive that `what` is about, unmounted meanwhile, and makes a new filesystem
    /// on it.
    pub fn format(
        self: &Arc<Self>,
        what: &Formatting,
        disk: &Block,
        fstype: &str,
        label: &str,
    ) -> Result<(), String> {
        log(format!("{}: formatting ({fstype})", disk.dev.display()));
        // (`hold` would wait for this very format)
        let _hold = self.unmounted(&[Claim::device(&what.drive.id)]);
        volumes::format(&self.cfg.tools, disk, fstype, label)
    }

    /// Closes `uid`'s doors to the filesystems of `claims`, if nothing is open through them or
    /// `force`; a filesystem nobody has a door to any more is unmounted. Returns each filesystem
    /// closed, and whether it can now be unplugged (unmounted). Forced, what programs still have
    /// open there stays theirs until they close it, but nobody reaches it by its path any more and
    /// what they had not written yet is lost when the device goes.
    pub fn eject(
        &self,
        claims: &[Claim],
        uid: u32,
        force: bool,
    ) -> Result<Vec<(PathBuf, bool)>, EjectError> {
        let mut st = self.state.lock().unwrap();
        self.let_go(&mut st);
        let keys: Vec<String> = claims
            .iter()
            .flat_map(|c| claim_filesystems(&self.host, c))
            .map(|f| f.key())
            .filter(|k| {
                st.mounted
                    .get(k)
                    .is_some_and(|m| m.fs.on.untouched() && m.doors.contains_key(&uid))
            })
            .collect();
        if keys.is_empty() {
            return Err(EjectError::Other("nothing of it is mounted for you".into()));
        }
        // all or nothing: refused before any door is closed
        if !force {
            let doors: Vec<PathBuf> = keys
                .iter()
                .map(|k| st.mounted[k].doors[&uid].0.clone())
                .collect();
            let users = users_of(&self.host, &doors, uid);
            if !users.is_empty() {
                return Err(EjectError::Busy(users));
            }
        }
        let mut out = Vec::new();
        for k in keys {
            let m = st.mounted.get_mut(&k).expect("listed");
            let (p, _) = m.doors[&uid].clone();
            sync(&m.neutral);
            let flags = if force { libc::MNT_DETACH } else { 0 };
            if let Err(e) = unmount_all(&p, flags) {
                if e.raw_os_error() == Some(libc::EBUSY) {
                    // opened between the look and the unmount, or by someone we cannot see
                    return Err(EjectError::Busy(users_of(&self.host, &[p], uid)));
                }
                return Err(EjectError::Other(format!("{}: {e}", p.display())));
            }
            let _ = fs::remove_dir(&p);
            m.doors.remove(&uid);
            let dev = m.fs.dev.clone();
            let last = m.doors.is_empty();
            let f = m.fs.clone();
            st.ejected.insert((k.clone(), uid), f);
            if last {
                let m = st.mounted.remove(&k).expect("listed");
                self.unmount(&mut st, m);
            }
            out.push((dev, last));
        }
        // an encrypted volume nobody has open any more: locked again
        self.close_unused(&mut st);
        Ok(out)
    }

    /// Opens again `uid`'s doors to the filesystems of `claims` that they ejected (at the next
    /// `reconcile`, if they may still have them). Returns how many were closed.
    pub fn reopen(&self, claims: &[Claim], uid: u32) -> usize {
        let mut st = self.state.lock().unwrap();
        let keys: BTreeSet<String> = claims
            .iter()
            .flat_map(|c| claim_filesystems(&self.host, c))
            .map(|f| f.key())
            .collect();
        let before = st.ejected.len();
        st.ejected
            .retain(|(k, u), _| !(*u == uid && keys.contains(k)));
        before - st.ejected.len()
    }

    /// What is mounted, and for whom; and what is still plugged in that someone ejected. Not what is
    /// no longer in its drive, nor under its name what is there instead: that is unmounted at the
    /// next look.
    pub fn media(&self) -> Vec<MediaInfo> {
        let st = self.state.lock().unwrap();
        let ejected = |key: &str| -> Vec<u32> {
            st.ejected
                .keys()
                .filter(|(k, _)| k == key)
                .map(|(_, u)| *u)
                .collect()
        };
        let mounts = mountinfo(&self.host).unwrap_or_default();
        let stopped = |p: &Path| mounts.iter().any(|m| m.stopped && m.point == p);
        let mut out: Vec<MediaInfo> = st
            .mounted
            .iter()
            .filter(|(_, m)| m.fs.on.untouched())
            .map(|(k, m)| {
                let space = space_of(&m.neutral);
                let readonly = m.readonly || space.is_some_and(|s| s.2) || stopped(&m.neutral);
                MediaInfo {
                    dev: m.fs.dev.clone(),
                    sysfs: m.fs.sysfs.clone(),
                    fstype: m.fs.fstype.clone(),
                    label: m.fs.label.clone(),
                    doors: m
                        .doors
                        .iter()
                        .map(|(uid, (p, ro))| (*uid, p.clone(), *ro || readonly))
                        .collect(),
                    size: space.map(|s| s.0),
                    used: space.map(|s| s.1),
                    ejected: ejected(k),
                    // (errors found since it was mounted)
                    problem: m
                        .problem
                        .or((readonly && !m.readonly).then_some(Problem::Unclean)),
                    waiting: Vec::new(),
                }
            })
            .collect();
        let mut seen: BTreeSet<&String> = st.mounted.keys().collect();
        let closed = (st.failed.iter())
            .map(|(k, f)| (k, &f.fs, Some(f)))
            .chain(st.ejected.iter().map(|((k, _), f)| (k, f, None)));
        for (k, f, failed) in closed {
            if f.on.untouched() && seen.insert(k) {
                out.push(MediaInfo {
                    dev: f.dev.clone(),
                    sysfs: f.sysfs.clone(),
                    fstype: f.fstype.clone(),
                    label: f.label.clone(),
                    doors: Vec::new(),
                    size: None,
                    used: None,
                    ejected: ejected(k),
                    problem: failed.map(|f| f.problem),
                    waiting: failed.map(|f| f.waiting.clone()).unwrap_or_default(),
                });
            }
        }
        out
    }

    /// What `uid`'s programs have open under their doors to the filesystems of `claims`.
    pub fn open_files(&self, claims: &[Claim], uid: u32) -> Vec<OpenFile> {
        let st = self.state.lock().unwrap();
        let doors: Vec<PathBuf> = claims
            .iter()
            .flat_map(|c| claim_filesystems(&self.host, c))
            .filter_map(|f| st.mounted.get(&f.key()))
            .filter_map(|m| m.doors.get(&uid).map(|(p, _)| p.clone()))
            .collect();
        open_under(&self.host, &doors, uid)
    }

    /// Unmounts everything (the daemon stops), and leaves every reader to the kernel.
    pub fn stop(&self) {
        let mut st = self.state.lock().unwrap();
        self.let_go(&mut st);
        for (_, m) in std::mem::take(&mut st.mounted) {
            self.unmount(&mut st, m);
        }
        st.leaving.clear();
    }

    /// `others`: the disks it is on beside its own (btrfs).
    fn mount(&self, f: &Fs, others: &[&Path]) -> io::Result<Mounted> {
        let ty = mount_type(&f.fstype).ok_or_else(|| io::Error::other("not mountable"))?;
        let neutral = unique_dir(&self.cfg.media_dir, &f.name())?;
        let held = Held::new(f.on.disk()).map(Arc::new);
        let flags = libc::MS_NOSUID | libc::MS_NODEV;
        let mount = |more, options: &str| {
            let ask = |options: &str| (self.cfg.mount)(&f.dev, &neutral, ty, flags | more, options);
            ask(options).or_else(|e| match e.raw_os_error() {
                // the kernel forgets a disk that did not open alone: it is told of it again
                Some(libc::ENOENT) if !others.is_empty() => {
                    let all = others.iter().map(|d| format!("device={}", d.display()));
                    let own = (!options.is_empty()).then(|| options.to_string());
                    ask(&all.chain(own).collect::<Vec<_>>().join(","))
                }
                _ => Err(e),
            })
        };
        let (mut readonly, mut problem) = (false, None);
        let r = mount(0, options(ty))
            .or_else(|e| {
                match e.raw_os_error() {
                    // write-protected media, discs
                    Some(libc::EROFS | libc::EACCES) => {}
                    // not ejected where it was used last (ntfs3), or in need of a repair: its files
                    // may well be there
                    Some(libc::EINVAL | libc::EUCLEAN) => problem = Some(Problem::Unclean),
                    // a program has something open on it from when it was mounted only to be read,
                    // for one of these reasons: it goes on so
                    Some(libc::EBUSY) => {
                        problem = (!write_protected(f)).then_some(Problem::Unclean);
                    }
                    _ => return Err(e),
                }
                readonly = true;
                mount(libc::MS_RDONLY, options(ty))
            })
            .or_else(|e| match unreplayed(ty) {
                // write-protected, with something in its journal that was not written in its place
                Some(without) if readonly && write_protected(f) => {
                    problem = Some(Problem::Unclean);
                    mount(libc::MS_RDONLY, without)
                }
                _ => Err(e),
            })
            .and_then(|()| {
                // the kernel goes on writing on one it found errors in the last time
                if readonly || !self.has_errors(f) {
                    return Ok(());
                }
                (readonly, problem) = (true, Some(Problem::Unclean));
                mount(libc::MS_REMOUNT | libc::MS_RDONLY, options(ty))
                    .inspect_err(|_| detach(&neutral))
            });
        if let Err(e) = r {
            let _ = fs::remove_dir(&neutral);
            return Err(e);
        }
        let meta = fs::metadata(&neutral)?;
        log(format!(
            "{} ({}) mounted at {}",
            f.dev.display(),
            f.fstype,
            neutral.display()
        ));
        if problem.is_some() {
            log(format!(
                "{}: to be read only: not ejected where it was used last, or in need of a repair",
                f.dev.display()
            ));
        } else if readonly {
            log(format!(
                "{}: to be read only: write-protected",
                f.dev.display()
            ));
        }
        Ok(Mounted {
            fs: f.clone(),
            held,
            neutral,
            readonly,
            problem,
            owner: (meta.uid(), meta.gid()),
            doors: BTreeMap::new(),
        })
    }

    /// Why a filesystem does not open, by what mounting it answered.
    fn problem_of(&self, f: &Fs, e: &io::Error) -> Problem {
        match e.raw_os_error() {
            Some(libc::EBUSY) => Problem::Held,
            Some(libc::EROFS) => Problem::Protected,
            Some(libc::ENOENT) if f.fstype == "btrfs" => Problem::Missing,
            Some(libc::ENODEV) if self.upgraded() => Problem::Restart,
            // this computer's kernel does not have it
            Some(libc::ENODEV) => Problem::Unknown,
            _ => Problem::Failed,
        }
    }

    /// Whether the modules of the kernel that runs are gone: it was upgraded, and whatever is not
    /// loaded yet is not until the computer restarts.
    fn upgraded(&self) -> bool {
        let release = self.host.proc_.join("sys/kernel/osrelease");
        let release = fs::read_to_string(release).unwrap_or_default();
        !self
            .cfg
            .modules
            .join(release.trim())
            .join("kernel")
            .exists()
    }

    /// Whether the kernel found errors in an ext filesystem that nobody repaired since.
    fn has_errors(&self, f: &Fs) -> bool {
        let name = f.dev.file_name().unwrap_or_default();
        let count = self
            .host
            .sys
            .join("fs/ext4")
            .join(name)
            .join("errors_count");
        fs::read_to_string(count).is_ok_and(|n| n.trim() != "0")
    }

    /// Unmounts its doors and then it, at once whatever is open there.
    fn unmount(&self, st: &mut State, m: Mounted) {
        for (p, _) in m.doors.values() {
            detach(p);
            let _ = fs::remove_dir(p);
        }
        sync(&m.neutral);
        leave(st, m.held.map(|h| (h, m.fs.on)), &m.neutral);
        log(format!("{} unmounted", m.fs.dev.display()));
    }

    /// The user's directory of doors: root's, entered only by them (as udisks makes it).
    fn user_dir(&self, user: &User) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.cfg.user_media)?;
        let dir = self.cfg.user_media.join(&user.name);
        match fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        std::os::unix::fs::chown(&dir, Some(0), Some(0))?;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o750))?;
        let out = Command::new(&self.cfg.setfacl)
            .arg("-m")
            .arg(format!("u:{}:rx", user.uid))
            .arg(&dir)
            .output()?;
        if !out.status.success() {
            return Err(io::Error::other(format!(
                "setfacl: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(dir)
    }

    fn open_door(&self, m: &Mounted, d: &Door) -> io::Result<PathBuf> {
        let dir = unique_dir(&self.user_dir(&d.user)?, &m.fs.name())?;
        let r = door(
            &m.neutral,
            &dir,
            m.owner,
            (d.user.uid, d.user.gid),
            d.readonly,
        );
        match r {
            Ok(()) => Ok(dir),
            // no idmapped mounts on this filesystem: its files stay root's, readable only
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => {
                log(format!(
                    "{} ({}): no idmapped mounts, read-only for {}",
                    m.fs.dev.display(),
                    m.fs.fstype,
                    d.user.name
                ));
                door_plain(&m.neutral, &dir).inspect_err(|_| {
                    let _ = fs::remove_dir(&dir);
                })?;
                Ok(dir)
            }
            Err(e) => {
                let _ = fs::remove_dir(&dir);
                Err(e)
            }
        }
    }
}

/// Why `eject` closed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EjectError {
    /// Something is open there: the caller's programs that hold it (`name (pid)`), if any of
    /// theirs does.
    Busy(Vec<String>),
    Other(String),
}

impl std::fmt::Display for EjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EjectError::Busy(who) if who.is_empty() => write!(f, "something is open there"),
            EjectError::Busy(who) => write!(f, "open in {}", who.join(", ")),
            EjectError::Other(m) => f.write_str(m),
        }
    }
}

/// Whether nobody can write on a filesystem's disk, whatever is on it: its lock switch is on, or it is
/// the image of a disc.
fn write_protected(f: &Fs) -> bool {
    let ro = fs::read_to_string(f.sysfs.join("ro"));
    f.fstype == "iso9660" || ro.is_ok_and(|ro| ro.trim() == "1")
}

/// Size and used, in bytes, of the filesystem mounted at `p`, and whether it is only to be read by
/// now: one with errors in it the kernel stops writing on (it says so of ext4 elsewhere, see
/// `MountLine::stopped`).
fn space_of(p: &Path) -> Option<(u64, u64, bool)> {
    let c = cstr(p).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a zeroed statvfs the call fills in.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let block = s.f_frsize as u64;
    let size = s.f_blocks as u64 * block;
    let used = size.saturating_sub(s.f_bfree as u64 * block);
    Some((size, used, s.f_flag & libc::ST_RDONLY != 0))
}

/// What the processes of `uid` have open under one of `dirs` (files, directories they are in,
/// mappings), by process, each file once; paths under their door. Other users' are not looked
/// at: only theirs can be open through that user's door anyway.
pub fn open_under(host: &Host, dirs: &[PathBuf], uid: u32) -> Vec<OpenFile> {
    let Ok(procs) = fs::read_dir(&host.proc_) else {
        return Vec::new();
    };
    let rel = |p: &Path| -> Option<String> {
        dirs.iter()
            .find_map(|d| p.strip_prefix(d).ok())
            .map(|r| r.display().to_string())
    };
    let mut out = Vec::new();
    for e in procs.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let dir = e.path();
        if fs::metadata(&dir).map(|m| m.uid()).ok() != Some(uid) {
            continue;
        }
        let mut files: BTreeSet<String> = BTreeSet::new();
        for l in ["cwd", "root", "exe"] {
            files.extend(fs::read_link(dir.join(l)).ok().and_then(|t| rel(&t)));
        }
        if let Ok(fds) = fs::read_dir(dir.join("fd")) {
            files.extend(
                fds.flatten()
                    .filter_map(|f| rel(&fs::read_link(f.path()).ok()?)),
            );
        }
        if let Ok(maps) = fs::read_to_string(dir.join("maps")) {
            files.extend(
                maps.lines()
                    .filter_map(|l| l.split_whitespace().nth(5))
                    .filter_map(|f| rel(Path::new(f))),
            );
        }
        let comm = fs::read_to_string(dir.join("comm")).unwrap_or_default();
        out.extend(files.into_iter().map(|path| OpenFile {
            program: comm.trim().to_string(),
            pid,
            path,
        }));
    }
    out.sort_by(|a, b| (&a.program, a.pid, &a.path).cmp(&(&b.program, b.pid, &b.path)));
    out
}

/// The processes of `uid` with a file, a directory or a mapping under one of `dirs`: `name (pid)`.
/// Other users' are not named: only theirs can be open through the caller's door anyway.
pub fn users_of(host: &Host, dirs: &[PathBuf], uid: u32) -> Vec<String> {
    let mut out: Vec<String> = open_under(host, dirs, uid)
        .into_iter()
        .map(|o| format!("{} ({})", o.program, o.pid))
        .collect();
    out.dedup();
    out
}

/// A new empty directory `base/name`, or `base/name (2)`... if taken.
fn unique_dir(base: &Path, name: &str) -> io::Result<PathBuf> {
    for i in 1..100 {
        let p = if i == 1 {
            base.join(name)
        } else {
            base.join(format!("{name} ({i})"))
        };
        match fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                // left empty by someone: reused unless something is mounted there
                if fs::read_dir(&p).is_ok_and(|mut d| d.next().is_none()) && !is_mountpoint(&p) {
                    return Ok(p);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(format!("no free name for {name}")))
}

fn is_mountpoint(p: &Path) -> bool {
    match (fs::metadata(p), p.parent().map(fs::metadata)) {
        (Ok(a), Some(Ok(b))) => a.dev() != b.dev(),
        _ => false,
    }
}

fn cstr(p: &Path) -> io::Result<CString> {
    CString::new(p.as_os_str().as_encoded_bytes()).map_err(|e| io::Error::other(e.to_string()))
}

fn sys_mount(src: &Path, dst: &Path, ty: &str, flags: libc::c_ulong, data: &str) -> io::Result<()> {
    let (s, d) = (cstr(src)?, cstr(dst)?);
    let t = CString::new(ty).map_err(|e| io::Error::other(e.to_string()))?;
    let o = CString::new(data).map_err(|e| io::Error::other(e.to_string()))?;
    let r = unsafe { libc::mount(s.as_ptr(), d.as_ptr(), t.as_ptr(), flags, o.as_ptr().cast()) };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Unmounts all that is mounted at `p`: a door, and what its user mounted over it (anyone may, a
/// filesystem of their own, where they may write).
fn unmount_all(p: &Path, flags: libc::c_int) -> io::Result<()> {
    let c = cstr(p)?;
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        // SAFETY: a C string that outlives the call.
        if unsafe { libc::umount2(c.as_ptr(), flags) } != 0 {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                // nothing is mounted there any more
                Some(libc::EINVAL | libc::ENOENT) => Ok(()),
                _ => Err(e),
            };
        }
        // whoever mounts there again and again does not hold us
        if Instant::now() > until {
            return Err(io::Error::from_raw_os_error(libc::EBUSY));
        }
    }
}

/// The same at once, whoever uses it.
fn detach(p: &Path) {
    if let Err(e) = unmount_all(p, libc::MNT_DETACH) {
        log(format!("{}: still mounted: {e}", p.display()));
    }
}

/// Detaches a filesystem, with the disk of its card: held for as long as a program has a file open there.
fn leave(st: &mut State, card: Option<(Arc<Held>, Medium)>, p: &Path) {
    let card = card.and_then(|c| Some((c, End::of(p).ok()?)));
    detach(p);
    let _ = fs::remove_dir(p);
    if let Some(((held, on), end)) = card {
        if !end.came() {
            st.leaving.push(Leaving { on, held, end });
        }
    }
}

/// Tells when a filesystem is gone from the kernel: mounted nowhere, and no file of it open.
struct End(fs::File);

impl End {
    fn of(p: &Path) -> io::Result<End> {
        let c = cstr(p)?;
        // SAFETY: it makes a descriptor, or fails.
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: just made, and nobody else's.
        let end = End(unsafe { fs::File::from_raw_fd(fd) });
        // (whatever one asks for, that the filesystem goes is told)
        // SAFETY: a C string that outlives the call.
        if unsafe { libc::inotify_add_watch(fd, c.as_ptr(), libc::IN_DELETE_SELF) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(end)
    }

    /// Whether it is gone, said once.
    fn came(&self) -> bool {
        (&self.0).read(&mut [0; 512]).is_ok_and(|n| n > 0)
    }
}

/// Whether a block device is in use: mounted, though from no path any more, or part of a volume.
fn taken(dev: &Path) -> bool {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_EXCL | libc::O_NONBLOCK)
        .open(dev)
        .is_err_and(|e| e.raw_os_error() == Some(libc::EBUSY))
}

fn sync(p: &Path) {
    if let Ok(f) = fs::File::open(p) {
        unsafe { libc::syncfs(f.as_raw_fd()) };
    }
}

const OPEN_TREE_CLONE: libc::c_uint = 1;
const MOVE_MOUNT_F_EMPTY_PATH: libc::c_uint = 4;
const MOUNT_ATTR_RDONLY: u64 = 0x1;
const MOUNT_ATTR_IDMAP: u64 = 0x10_0000;

#[repr(C)]
struct MountAttr {
    attr_set: u64,
    attr_clr: u64,
    propagation: u64,
    userns_fd: u64,
}

/// A detached copy of the mount at `src`.
fn clone_tree(src: &Path) -> io::Result<OwnedFd> {
    let s = cstr(src)?;
    let fd = unsafe {
        libc::syscall(
            libc::SYS_open_tree,
            libc::AT_FDCWD,
            s.as_ptr(),
            OPEN_TREE_CLONE | libc::O_CLOEXEC as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn set_attr(tree: &OwnedFd, attr: &MountAttr) -> io::Result<()> {
    let r = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            tree.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            attr as *const MountAttr,
            std::mem::size_of::<MountAttr>(),
        )
    };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn attach(tree: &OwnedFd, dst: &Path) -> io::Result<()> {
    let d = cstr(dst)?;
    let r = unsafe {
        libc::syscall(
            libc::SYS_move_mount,
            tree.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_FDCWD,
            d.as_ptr(),
            MOVE_MOUNT_F_EMPTY_PATH,
        )
    };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Mounts `src` again at `dst`: there its files owned by `owner` are `user`'s, and what `user`
/// creates is written as `owner`'s.
fn door(
    src: &Path,
    dst: &Path,
    owner: (u32, u32),
    user: (u32, u32),
    readonly: bool,
) -> io::Result<()> {
    let tree = clone_tree(src)?;
    let ns = userns(owner, user)?;
    set_attr(
        &tree,
        &MountAttr {
            attr_set: MOUNT_ATTR_IDMAP | if readonly { MOUNT_ATTR_RDONLY } else { 0 },
            attr_clr: 0,
            // what they mount over it is seen there only, not at the others' doors
            propagation: libc::MS_PRIVATE,
            userns_fd: ns.as_raw_fd() as u64,
        },
    )?;
    attach(&tree, dst)
}

/// Mounts `src` again at `dst`, read-only, as it is.
fn door_plain(src: &Path, dst: &Path) -> io::Result<()> {
    let tree = clone_tree(src)?;
    set_attr(
        &tree,
        &MountAttr {
            attr_set: MOUNT_ATTR_RDONLY,
            attr_clr: 0,
            propagation: libc::MS_PRIVATE,
            userns_fd: 0,
        },
    )?;
    attach(&tree, dst)
}

/// A user namespace mapping `inside` (uid, gid) to `outside`: the idmap of a door.
fn userns(inside: (u32, u32), outside: (u32, u32)) -> io::Result<OwnedFd> {
    let pipe = || -> io::Result<(OwnedFd, OwnedFd)> {
        let mut p = [0; 2];
        if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) })
    };
    let (ready_r, ready_w) = pipe()?;
    let (go_r, go_w) = pipe()?;
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }
    if pid == 0 {
        // the child of a threaded process: system calls only. Its copies of our ends go first, or
        // it would wait on itself.
        unsafe {
            libc::close(ready_r.as_raw_fd());
            libc::close(go_w.as_raw_fd());
            let ok: u8 = u8::from(libc::unshare(libc::CLONE_NEWUSER) == 0);
            libc::write(ready_w.as_raw_fd(), (&ok as *const u8).cast(), 1);
            let mut b = 0u8;
            libc::read(go_r.as_raw_fd(), (&mut b as *mut u8).cast(), 1);
            libc::_exit(0);
        }
    }
    drop(ready_w);
    drop(go_r);
    let result = (|| {
        let mut ok = [0u8; 1];
        let n = unsafe { libc::read(ready_r.as_raw_fd(), ok.as_mut_ptr().cast(), 1) };
        if n != 1 || ok[0] != 1 {
            return Err(io::Error::other("cannot make a user namespace"));
        }
        let proc_ = PathBuf::from(format!("/proc/{pid}"));
        fs::write(
            proc_.join("uid_map"),
            format!("{} {} 1", inside.0, outside.0),
        )?;
        fs::write(
            proc_.join("gid_map"),
            format!("{} {} 1", inside.1, outside.1),
        )?;
        Ok(OwnedFd::from(fs::File::open(proc_.join("ns/user"))?))
    })();
    drop(go_w);
    unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
    result
}

struct MountLine {
    dev: (u32, u32),
    point: PathBuf,
    /// The kernel writes on it no more: it found errors in it.
    stopped: bool,
}

/// What is mounted. In bytes: a mount point may be in any encoding, and hides none of the others.
fn mountinfo(host: &Host) -> io::Result<Vec<MountLine>> {
    let text = fs::read(host.proc_.join("self/mountinfo"))?;
    let number = |b: &[u8]| std::str::from_utf8(b).ok()?.parse().ok();
    Ok(text
        .split(|b| *b == b'\n')
        .filter_map(|l| {
            let mut f = l.split(|b| *b == b' ');
            let dev = f.nth(2)?;
            let point = f.nth(1)?;
            // (the filesystem's own options are the last field)
            let options = f.next_back().unwrap_or_default();
            let mut options = options.split(|b| *b == b',');
            let colon = dev.iter().position(|b| *b == b':')?;
            Some(MountLine {
                dev: (number(&dev[..colon])?, number(&dev[colon + 1..])?),
                point: unescape(point),
                stopped: options.any(|o| matches!(o, b"emergency_ro" | b"shutdown")),
            })
        })
        .collect())
}

/// mountinfo's octal escapes (`\040` for a space).
fn unescape(b: &[u8]) -> PathBuf {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let octal = (b[i] == b'\\')
            .then(|| std::str::from_utf8(b.get(i + 1..i + 4)?).ok())
            .flatten()
            .and_then(|n| u8::from_str_radix(n, 8).ok());
        out.push(octal.unwrap_or(b[i]));
        i += if octal.is_some() { 4 } else { 1 };
    }
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

/// For tests, which cannot mount anything.
#[cfg(test)]
impl Storage {
    /// As if what is on `c` were mounted, and `uid` had it at `door`.
    pub(crate) fn as_if_mounted(&self, c: &Claim, uid: u32, door: &Path) {
        for fs in claim_filesystems(&self.host, c) {
            let m = Mounted {
                held: Held::new(fs.on.disk()).map(Arc::new),
                neutral: self.cfg.media_dir.join(fs.name()),
                readonly: false,
                problem: None,
                owner: (0, 0),
                doors: BTreeMap::from([(uid, (door.to_path_buf(), false))]),
                fs,
            };
            let key = m.fs.key();
            self.state.lock().unwrap().mounted.insert(key, m);
        }
    }

    /// As if `uid` had ejected what is on `c`.
    pub(crate) fn as_if_ejected(&self, c: &Claim, uid: u32) {
        for fs in claim_filesystems(&self.host, c) {
            let mut st = self.state.lock().unwrap();
            st.ejected.insert((fs.key(), uid), fs);
        }
    }

    /// Looks until the kernel looks at a disk by itself again (`polls`: its events_poll_msecs). It tells that
    /// a filesystem is gone once nobody has it open, not even a program that another test is starting.
    fn look_until_let_go(&self, polls: &Path) {
        crate::test_drives::soon(|| {
            self.look_at_cards();
            (fs::read_to_string(polls).unwrap() == "-1").then_some(())
        })
        .expect("still held");
    }

    /// As if the drives that do not say what is in them had been silent for `time` more.
    fn as_if_silent_for(&self, time: Duration) {
        let st = &mut *self.state.lock().unwrap();
        for m in st.mounted.values_mut() {
            m.fs.on.silent_for(time);
        }
        for l in &mut st.leaving {
            l.on.silent_for(time);
        }
        for f in st.ejected.values_mut() {
            f.on.silent_for(time);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_drives::{soon, Drives, FOTO};

    fn claim(c: &str) -> Claim {
        Claim::parse(c).unwrap()
    }

    fn me() -> User {
        // SAFETY: plain query.
        User::by_name(&User::name_of(unsafe { libc::getuid() }).unwrap()).unwrap()
    }

    fn wanted(claims: &[&str]) -> Wanted {
        let door = Door {
            user: me(),
            readonly: false,
        };
        (claims.iter().map(|c| (claim(c), vec![door.clone()]))).collect()
    }

    /// What `media` lists, by its node's name.
    fn listed(st: &Storage) -> Vec<String> {
        let mut names: Vec<String> = (st.media().iter())
            .map(|m| m.dev.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A card is taken out of its reader, or changed, without ejecting it: what the kernel still has
    /// to write to it must not land on the next one. The kernel's disk goes first, then the mount.
    #[test]
    fn a_card_no_longer_in_its_reader_is_let_go_of() {
        let reader = "3-2:05e3:0749";
        let (was, other) = (Some(0x12345678), Some(0x87654321));
        // how big the kernel says the disk is, its number (another one once somebody opened it), and the
        // card in the reader
        for (what, sectors, seq, card, stays) in [
            ("nothing happened", 131072, 14, was, true),
            // at a resume, say: another number, the same card
            ("the reader was reset", 131072, 15, was, true),
            ("taken out", 0, 15, None, false),
            ("taken out, not opened since", 131072, 14, None, false),
            ("another card", 131072, 15, other, false),
            ("a bigger card, copied from it", 262144, 15, was, false),
            ("a card with nothing on it", 131072, 15, Some(0), false),
        ] {
            // on its first partition, or without partitions
            for (at, on) in [(1 << 20, "sda1"), (0, "sda")] {
                let what = format!("{what}, {on}");
                let f = Drives::new("card");
                f.stick(reader, "sda", 0, Some(14), "");
                f.write(&format!("udev/b8:{}", on.len() - 3), FOTO);
                f.slot("3-2", 1, ("sdb", 16), Some(13), "");
                f.card("sda", at, 0x12345678);
                let st = f.storage();
                st.as_if_mounted(&claim(reader), me().uid, Path::new("/nonexistent"));
                st.as_if_ejected(&claim(reader), me().uid + 1);
                assert_eq!(listed(&st), [on]);
                let disk = Drives::disk("3-2", 0, "sda");
                let polls = || f.read(&format!("{disk}/events_poll_msecs"));
                assert_eq!(polls(), "0", "the kernel would let it be written to again");

                f.write(&format!("{disk}/size"), &format!("{sectors}\n"));
                f.write(&format!("{disk}/diskseq"), &format!("{seq}\n"));
                match card {
                    Some(serial) => f.card("sda", at, serial),
                    // it cannot be read
                    None => f.write("dev/sda", ""),
                }
                // from here on nobody is told that it is there, as its number is not the one it had
                assert_eq!(listed(&st).is_empty(), seq != 14, "{what}");
                // and an empty reader has nothing to open, though its partition is still there
                let has = claim_filesystems(&st.host, &claim(reader));
                assert_eq!(has.is_empty(), sectors == 0, "{what}");
                if card.is_none() {
                    // (the reader has a moment to find it: the next test)
                    st.look_at_cards();
                    st.as_if_silent_for(CARD);
                }
                for _ in 0..2 {
                    st.look_at_cards();
                    if !stays {
                        // (as the kernel does with a disk it gives up)
                        f.write(&format!("{disk}/size"), "0\n");
                    }
                    assert_eq!(listed(&st).is_empty(), !stays, "{what}");
                    let slot = |n: u32| {
                        f.read(&format!(
                            "{}/../../delete",
                            Drives::disk("3-2", n, ["sda", "sdb"][n as usize])
                        ))
                    };
                    let scan = f.read(&format!("{}/scsi_host/host6/scan", Drives::host_of("3-2")));
                    let gone = if stays { ("", "") } else { ("1", "- - -") };
                    assert_eq!((slot(0).as_str(), scan.as_str()), gone, "{what}");
                    assert_eq!(slot(1), "", "{what}: the other slot is left alone");
                    // nothing mounted: the kernel looks by itself for the next card
                    assert_eq!(polls(), if stays { "0" } else { "-1" }, "{what}");
                }
                // put in again, it opens
                st.as_if_silent_for(CARD);
                st.look_at_cards();
                assert_eq!(
                    st.state.lock().unwrap().ejected.is_empty(),
                    !stays,
                    "{what}"
                );
            }
        }
    }

    /// A reader that was reset has to find its card again. Its files stay open meanwhile, whatever else is
    /// asked, until it says that it has another one, or has said nothing for too long.
    #[test]
    fn a_reader_that_was_reset_has_a_moment_to_find_its_card() {
        let reader = "3-2:05e3:0749";
        // (the kernel's idea of it: as it was, or that there is no card, as somebody else opened the disk)
        for (size, seq) in [("131072\n", "14\n"), ("0\n", "15\n")] {
            for (card, stays) in [
                (Some(0x12345678), true),
                (Some(0x87654321), false),
                (None, false),
            ] {
                let what = format!("{size}{card:?}");
                let f = Drives::new("moment");
                f.stick(reader, "sda", 0, Some(14), FOTO);
                f.partition("3-2", 0, ("sda", 0), 2, FOTO);
                f.partition("3-2", 0, ("sda", 0), 3, FOTO);
                let st = f.storage();
                st.as_if_mounted(&claim(reader), me().uid, Path::new("/nonexistent"));
                // (of its partitions one is mounted, one was ejected, and one is still to be mounted)
                st.as_if_ejected(&claim(reader), me().uid);
                let state = || st.state.lock().unwrap();
                state().mounted.retain(|_, m| m.fs.sysfs.ends_with("sda1"));
                state().ejected.retain(|_, fs| fs.sysfs.ends_with("sda2"));
                assert_eq!(listed(&st), ["sda1", "sda2"]);
                let disk = Drives::disk("3-2", 0, "sda");
                let deleted = || f.read(&format!("{disk}/../../delete"));
                f.write("dev/sda", "");
                f.write(&format!("{disk}/size"), size);
                f.write(&format!("{disk}/diskseq"), seq);
                let opened = f.opened("dev/sda");
                assert_eq!(st.look_at_cards(), Duration::from_millis(200), "{what}");
                for _ in 0..2 {
                    st.reconcile(&wanted(&[reader]));
                    let open = state()
                        .mounted
                        .values()
                        .map(|m| m.doors.len())
                        .sum::<usize>();
                    assert_eq!((state().mounted.len(), open), (1, 1), "{what}");
                    assert_eq!(state().ejected.len(), 1, "{what}");
                    assert!(!listed(&st).contains(&"sda1".into()), "{what}");
                    let e = st.eject(&[claim(reader)], me().uid, true).unwrap_err();
                    assert!(e.to_string().contains("nothing of it is mounted"), "{e}");
                }
                assert_eq!(deleted(), "", "{what}");
                // (or the kernel would write there again, before it is known what is in there)
                assert!(!opened(), "{what}");
                assert_eq!(f.read(&format!("{disk}/events_poll_msecs")), "0", "{what}");
                f.write(&format!("{disk}/size"), "131072\n");
                match card {
                    Some(serial) => f.card("sda", 1 << 20, serial),
                    None => st.as_if_silent_for(CARD),
                }
                assert_eq!(st.look_at_cards(), Duration::from_secs(2), "{what}");
                assert_eq!(state().mounted.len(), usize::from(stays), "{what}");
                assert_eq!(deleted(), if stays { "" } else { "1" }, "{what}");
                assert_eq!(listed(&st).contains(&"sda1".into()), stays, "{what}");
                if stays {
                    // (found, it is not read again until it does not answer another time)
                    f.write("dev/sda", "");
                    st.reconcile(&wanted(&[reader]));
                    assert!(listed(&st).contains(&"sda1".into()), "{what}");
                }
            }
        }
        // nobody wants it any more: it does not wait
        let f = Drives::new("moment-over");
        f.stick(reader, "sda", 0, Some(14), FOTO);
        let st = f.storage();
        for held in [false, true] {
            st.as_if_mounted(&claim(reader), me().uid, Path::new("/nonexistent"));
            f.write("dev/sda", "");
            st.look_at_cards();
            assert_eq!(st.state.lock().unwrap().mounted.len(), 1);
            match held {
                true => drop(st.hold(&[claim("3-2")])),
                false => st.reconcile(&Wanted::new()),
            }
            assert_eq!(st.state.lock().unwrap().mounted.len(), 0, "held: {held}");
            f.card("sda", 1 << 20, 0x12345678);
        }
        // a disc has longer, as its drive has to spin it
        let (f, drive) = (Drives::new("moment-disc"), "3-2:0e8d:1806");
        f.stick(drive, "sr0", 0, Some(14), FOTO);
        let st = f.storage();
        st.as_if_mounted(&claim(drive), me().uid, Path::new("/nonexistent"));
        f.write(
            &format!("{}/diskseq", Drives::disk("3-2", 0, "sr0")),
            "15\n",
        );
        f.write("dev/sr0", "");
        for (waited, there) in [(Duration::ZERO, 1), (CARD, 1), (DISC, 0)] {
            st.as_if_silent_for(waited);
            st.look_at_cards();
            assert_eq!(st.state.lock().unwrap().mounted.len(), there, "{waited:?}");
        }
    }

    /// Who ejected a disc opens the tray to take it out: to look what is in the drive must not close it, as
    /// opening the disk to wait for its disc does (here: a pipe nobody has at the other end).
    #[test]
    fn a_look_leaves_an_open_tray_alone() {
        let drive = "3-2:0e8d:1806";
        let f = Drives::new("tray");
        f.stick(drive, "sr0", 0, Some(14), FOTO);
        let st = f.storage();
        st.as_if_ejected(&claim(drive), me().uid);
        f.write(
            &format!("{}/diskseq", Drives::disk("3-2", 0, "sr0")),
            "15\n",
        );
        f.pipe("dev/sr0");
        std::thread::scope(|s| {
            let look = s.spawn(|| st.look_at_cards());
            std::thread::sleep(Duration::from_millis(300));
            let ended = look.is_finished();
            // (or it waits for ever)
            let _other = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(f.root.join("dev/sr0"));
            assert!(ended, "it waits for a disc");
        });
        st.as_if_silent_for(CARD);
        st.look_at_cards();
        assert!(st.state.lock().unwrap().ejected.is_empty());
    }

    /// What the kernel has still to write to a card must not land on the next one: it gives up the reader's
    /// disk first, then what is mounted from it goes, and only then it finds the disk again.
    #[test]
    fn the_disk_of_a_card_goes_before_what_is_mounted_from_it() {
        let f = Drives::new("order");
        let reader = "3-2:05e3:0749";
        f.stick(reader, "sda", 0, Some(14), FOTO);
        let st = f.storage();
        st.as_if_mounted(&claim(reader), me().uid, Path::new("/nonexistent"));
        // (here a filesystem is gone when its directory is)
        let on_it = st.cfg.media_dir.join("FOTO");
        fs::create_dir(&on_it).unwrap();
        f.write(
            &format!("{}/diskseq", Drives::disk("3-2", 0, "sda")),
            "15\n",
        );
        f.card("sda", 1 << 20, 0x87654321);
        let delete = format!("{}/../../delete", Drives::disk("3-2", 0, "sda"));
        let scan = format!("{}/scsi_host/host6/scan", Drives::host_of("3-2"));
        [&delete, &scan].iter().for_each(|p| f.pipe(p));
        std::thread::spawn(move || st.look_at_cards());
        // (it waits there for who reads it)
        std::thread::sleep(Duration::from_millis(300));
        assert!(on_it.exists(), "unmounted while its disk was there");
        assert_eq!(f.given(&delete), "1");
        assert_eq!(f.given(&scan), "- - -");
        assert!(!on_it.exists(), "the disk is back, and it is still mounted");
    }

    /// Whatever another drive takes to answer, the kernel does not look at a card while it is formatted: the
    /// one somebody puts in meanwhile would be written on.
    #[test]
    fn a_slow_look_at_another_drive_leaves_a_format_alone() {
        let (mine, slow) = ("3-2:05e3:0749", "3-4:05e3:0749");
        let f = Drives::new("slow-look");
        f.stick(mine, "sda", 0, None, FOTO);
        f.stick(slow, "sdb", 16, Some(15), FOTO);
        let st = f.storage();
        for c in [mine, slow] {
            st.as_if_mounted(&claim(c), me().uid, Path::new("/nonexistent"));
        }
        let polls = format!("{}/events_poll_msecs", Drives::disk("3-2", 0, "sda"));
        // (looked at first, and then the one that is being formatted by then)
        assert!(st
            .state
            .lock()
            .unwrap()
            .mounted
            .keys()
            .next()
            .unwrap()
            .starts_with("8:17:"));
        let count = format!("{}/device/iorequest_cnt", Drives::disk("3-4", 0, "sdb"));
        f.pipe(&count);
        // (not for ever: if this fails, nobody tells it to go on)
        let (step, wait) = (
            "cp POLLS ROOT/",
            "for i in $(seq 300); do [ -e ROOT/go ] && break; sleep 0.05; done; ",
        );
        let mkfs = format!("{step}first; : > ROOT/began; {wait}{step}last");
        f.on(
            "mkfs.exfat",
            &(mkfs.replace("POLLS", &format!("ROOT/{polls}")))
                .replace("ROOT", &f.root.display().to_string()),
        );
        let look = {
            let st = Arc::clone(&st);
            std::thread::spawn(move || st.look_at_cards())
        };
        let answer = f.asked(&count);
        let format = {
            let st = Arc::clone(&st);
            std::thread::spawn(move || {
                let drive = input::present(&st.host, &claim(mine)).unwrap();
                let disk = disks_of(&st.host, &drive).remove(0);
                st.format(&st.formatting(&drive).unwrap(), &disk, "exfat", "")
            })
        };
        let began = f.root.join("began");
        soon(|| began.exists().then_some(())).expect("it does not begin");
        // (what was mounted from it is not, and nobody mounts it again meanwhile)
        {
            let st = st.state.lock().unwrap();
            assert_eq!((st.mounted.len(), st.held.len()), (1, 1));
        }
        // now it answers
        fs::remove_file(f.root.join(&count)).unwrap();
        drop(answer);
        look.join().unwrap();
        f.write("go", "");
        assert_eq!(format.join().unwrap(), Ok(()));
        assert_eq!((f.read("first"), f.read("last")), ("0".into(), "0".into()));
        assert_eq!(f.read(&polls), "-1");
    }

    /// "Eject anyway", or a seat that ends, with a file of a card still open in a program: the kernel
    /// writes there once it is closed, and the card may be another one by then.
    #[test]
    fn a_card_is_held_until_no_file_of_it_is_open() {
        let reader = "3-2:05e3:0749";
        for (closed, stops) in [(false, false), (true, false), (false, true)] {
            let f = Drives::new("open-file");
            f.stick(reader, "sda", 0, Some(14), FOTO);
            let st = f.storage();
            st.as_if_mounted(&claim(reader), me().uid, Path::new("/nonexistent"));
            // here a filesystem is gone when its directory is, and what is in that keeps it
            let on_it = st.cfg.media_dir.join("FOTO");
            fs::create_dir(&on_it).unwrap();
            fs::write(on_it.join("open"), "").unwrap();
            st.reconcile(&Vec::new());
            assert_eq!(listed(&st), [""; 0]);
            let disk = Drives::disk("3-2", 0, "sda");
            let polls = || f.read(&format!("{disk}/events_poll_msecs"));
            st.look_at_cards();
            assert_eq!(polls(), "0");
            if stops {
                // whatever is still open: nobody holds it once the daemon has ended
                st.stop();
                assert_eq!(polls(), "-1");
                continue;
            }
            if closed {
                fs::remove_dir_all(&on_it).unwrap();
                st.look_until_let_go(&f.root.join(&disk).join("events_poll_msecs"));
            }
            f.write("dev/sda", "");
            st.look_at_cards();
            st.as_if_silent_for(CARD);
            st.look_at_cards();
            let deleted = f.read(&format!("{disk}/../../delete"));
            assert_eq!(deleted, if closed { "" } else { "1" });
            assert_eq!(polls(), "-1");
        }
    }

    /// The daemon was killed with cards in use, one of them being formatted: the kernel looks at their
    /// readers by itself again, or nobody would notice the next card.
    #[test]
    fn what_a_previous_run_left_is_let_go_of() {
        let f = Drives::new("leftovers");
        f.stick("3-2:05e3:0749", "sda", 0, Some(14), FOTO);
        // nothing is mounted from this one, and this one has no card to lose
        f.slot("3-2", 1, ("sdb", 16), Some(15), FOTO);
        f.slot("3-2", 2, ("sdc", 32), Some(16), FOTO);
        f.write(
            &format!("{}/removable", Drives::disk("3-2", 2, "sdc")),
            "0\n",
        );
        // and of this one a program has a file open
        f.slot("3-2", 3, ("sdd", 48), Some(17), FOTO);
        let polls =
            |n: u32, disk: &str| format!("{}/events_poll_msecs", Drives::disk("3-2", n, disk));
        let all = [
            polls(0, "sda"),
            polls(1, "sdb"),
            polls(2, "sdc"),
            polls(3, "sdd"),
        ];
        all.iter().for_each(|p| f.write(p, "0"));
        let (at, open) = (f.root.join("run/media/FOTO"), f.root.join("run/media/OPEN"));
        fs::create_dir_all(&at).unwrap();
        fs::create_dir_all(open.join("file")).unwrap();
        let line = |n: u32, at: &Path| format!("36 35 8:{n} / {} rw - exfat x rw\n", at.display());
        // (anybody may mount something of theirs under a name that is no text: it hides no other)
        let odd = b"36 35 0:70 / /tmp/odd-\xff rw - fuse.x \xe8 rw\n";
        let mounts = [line(1, &at).as_bytes(), odd, line(49, &open).as_bytes()].concat();
        f.write("proc/self/mountinfo", "");
        fs::write(f.root.join("proc/self/mountinfo"), mounts).unwrap();
        let st = f.storage();
        assert!(!at.exists());
        assert_eq!(all.each_ref().map(|p| f.read(p)), ["-1", "-1", "0", "0"]);
        fs::remove_dir_all(&open).unwrap();
        st.look_until_let_go(&f.root.join(&all[3]));
    }

    /// Another partition of a card, unmounted, does not leave the kernel looking by itself; nor whoever else
    /// tells it to.
    #[test]
    fn a_card_is_held_until_nothing_of_it_is_mounted() {
        let reader = "3-2:05e3:0749";
        let f = Drives::new("held-card");
        f.stick(reader, "sda", 0, Some(14), FOTO);
        f.partition("3-2", 0, ("sda", 0), 2, FOTO);
        let st = f.storage();
        st.as_if_mounted(&claim(reader), me().uid, Path::new("/nonexistent"));
        let polls = format!("{}/events_poll_msecs", Drives::disk("3-2", 0, "sda"));
        assert_eq!(listed(&st), ["sda1", "sda2"]);
        st.state.lock().unwrap().mounted.pop_first();
        assert_eq!(f.read(&polls), "0");
        f.write(&polls, "-1\n");
        st.look_at_cards();
        assert_eq!(f.read(&polls), "0");
        st.reconcile(&Vec::new());
        assert_eq!(listed(&st), [""; 0]);
        assert_eq!(f.read(&polls), "-1");
        // what has no card to lose is left as it is
        f.write(&polls, "");
        f.write(
            &format!("{}/removable", Drives::disk("3-2", 0, "sda")),
            "0\n",
        );
        st.as_if_mounted(&claim(reader), me().uid, Path::new("/nonexistent"));
        assert_eq!(f.read(&polls), "");
    }

    #[test]
    fn a_stick_pulled_out_is_not_listed_nor_what_is_there_since() {
        for ejected in [false, true] {
            let f = Drives::new("pulled");
            let stick = "3-2:0951:1666";
            f.stick(stick, "sda", 0, Some(14), FOTO);
            let st = f.storage();
            if ejected {
                st.as_if_ejected(&claim(stick), me().uid);
            } else {
                st.as_if_mounted(&claim(stick), me().uid, Path::new("/nonexistent"));
            }
            let sysfs = st.media()[0].sysfs.clone();
            assert_eq!(drive_of(&st.host, &sysfs).unwrap().id.port, "3-2");
            // another of the same model, on the same port, before the next look
            f.unplug("3-2");
            f.stick(stick, "sdb", 16, Some(15), "");
            assert_eq!(listed(&st), [""; 0]);
            assert!(drive_of(&st.host, &sysfs).is_none());
            st.reconcile(&wanted(&[stick]));
            assert!(st.state.lock().unwrap().mounted.is_empty());
            let slot = f.read(&format!("{}/../../delete", Drives::disk("3-2", 0, "sdb")));
            assert_eq!(slot, "", "the stick there now is left alone");
        }
    }

    /// Whoever plugs in again what they ejected finds it open, however soon they do.
    #[test]
    fn an_ejected_stick_that_is_put_back_at_once_opens() {
        let f = Drives::new("put-back");
        let stick = "3-2:0951:1666";
        f.stick(stick, "sda", 0, Some(14), FOTO);
        let st = f.storage();
        st.as_if_ejected(&claim(stick), me().uid);
        let now = || {
            st.reconcile(&wanted(&[stick]));
            let st = st.state.lock().unwrap();
            // (what is opened here fails, as nothing can be mounted)
            let tries: Vec<u8> = st.failed.values().map(|f| f.tries).collect();
            (st.ejected.len(), tries)
        };
        assert_eq!(now(), (1, vec![]));
        for round in 0..2 {
            // the kernel gives it the name and the numbers it had: nothing of it was in use
            f.unplug("3-2");
            f.stick(stick, "sda", 0, Some(15 + round), FOTO);
            // nor does one that did not open where it was before
            assert_eq!(now(), (0, vec![1]), "round {round}");
            assert_eq!(now(), (0, vec![2]), "round {round}");
        }
    }

    /// While something is moved or formatted, what else its hub has stays open.
    #[test]
    fn what_is_held_is_the_drive_not_what_else_is_on_its_hub() {
        for (held, open) in [
            ("3-2.1:0951:1666", vec!["sdb1", "sdc1"]),
            ("3-2.1", vec!["sdb1", "sdc1"]),
            // a USB 3 hub is one box, whichever half is named, and so is its connector
            ("3-2:05e3:0610", vec![]),
            ("4-2:05e3:0620", vec![]),
            ("3-2", vec![]),
            // what a seat had there before the hub: it is not plugged in
            ("3-2:1532:0098", vec!["sda1", "sdb1", "sdc1"]),
        ] {
            let f = Drives::new("held");
            f.usb("3-2:05e3:0610", "09");
            f.usb("4-2:05e3:0620", "09");
            f.connector(("3-2", "4-2"));
            f.stick("3-2.1:0951:1666", "sda", 0, Some(1), FOTO);
            f.stick("3-2.2:0951:1666", "sdb", 16, Some(2), FOTO);
            f.stick("4-2.3:0781:5581", "sdc", 32, Some(3), FOTO);
            let st = f.storage();
            let hub = "3-2:05e3:0610";
            // (what is not seen is forgotten: so it shows what the look sees)
            st.as_if_ejected(&claim(hub), me().uid);
            assert_eq!(listed(&st).len(), 3);
            let hold = st.hold(&[claim(held)]);
            st.reconcile(&wanted(&[hub]));
            assert_eq!(listed(&st), open, "{held}");
            drop(hold);
        }
    }

    #[test]
    fn who_would_cut_off_a_format_is_told_or_waits() {
        let f = Drives::new("formatting");
        f.usb("3-2:05e3:0610", "09");
        f.stick("3-2.1:0951:1666", "sda", 0, Some(1), "");
        f.stick("3-2.2:0951:1666", "sdb", 16, Some(2), "");
        let st = f.storage();
        let present = |c: &str| input::present(&st.host, &claim(c)).unwrap();
        let (drive, other) = (present("3-2.1"), present("3-2.2"));
        let formatting = st.formatting(&drive).unwrap();
        for (c, is) in [
            ("3-2.1:0951:1666", true),
            ("3-2:05e3:0610", true),
            ("3-2", true),
            ("3-2.2:0951:1666", false),
            // not there: nothing of it is
            ("3-2:1532:0098", false),
        ] {
            assert_eq!(st.being_formatted(&claim(c)).is_some(), is, "{c}");
        }
        // not for another's
        let start = Instant::now();
        st.wait_formatted(Some(&[claim("3-2.2")]));
        assert!(start.elapsed() < Duration::from_millis(200));
        std::thread::scope(|s| {
            let waiting = [
                s.spawn(|| Some(st.hold(&[claim("3-2.1")]))),
                s.spawn(|| {
                    st.wait_formatted(None);
                    None
                }),
            ];
            std::thread::sleep(Duration::from_millis(300));
            assert!(waiting.iter().all(|w| !w.is_finished()));
            drop(formatting);
            let _hold = waiting.map(|w| w.join().unwrap());
            assert!(st.being_formatted(&claim("3-2")).is_none());
            // what is held is about to be replugged: nothing is begun there
            let e = st.formatting(&drive).err().unwrap();
            assert_eq!(e, "3-2.1:0951:1666 is being moved: try again in a moment");
            assert!(st.formatting(&other).is_ok());
        });
        // nor for ever
        let _formatting = st.formatting(&drive).unwrap();
        st.state.lock().unwrap().formatting[0].1 = Some(Instant::now());
        drop(st.hold(&[claim("3-2")]));
        // when the daemon stops, the same for every one from then on, and nothing else is begun
        let _another = st.formatting(&other).unwrap();
        st.last_formats();
        let e = st.formatting(&drive).err().unwrap();
        assert_eq!(e, "hyprseatd is stopping");
        let until = st.state.lock().unwrap().formatting[1].1;
        assert!(until.is_some_and(|u| u <= Instant::now() + FORMAT_WAIT));
    }

    #[test]
    fn open_files_under_a_door() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("hyprseat-open-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let door = root.join("media/u/STICK");
        let proc_ = root.join("proc");
        let me = unsafe { libc::getuid() };
        // an editor with a file open on the stick, a shell in a folder of it, one elsewhere
        let p = |pid: u32, comm: &str| {
            let d = proc_.join(pid.to_string());
            fs::create_dir_all(d.join("fd")).unwrap();
            fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
            d
        };
        let ed = p(10, "soffice.bin");
        symlink(door.join("Documenti/relazione.odt"), ed.join("fd/3")).unwrap();
        symlink(door.join("Documenti/relazione.odt"), ed.join("fd/4")).unwrap();
        symlink("/home/u/x", ed.join("fd/5")).unwrap();
        let sh = p(11, "fish");
        symlink(door.join("Foto"), sh.join("cwd")).unwrap();
        let other = p(12, "foot");
        symlink("/home/u", other.join("cwd")).unwrap();
        let host = Host {
            sys: root.join("sys"),
            dev: root.join("dev"),
            proc_: proc_.clone(),
            udev_data: root.join("udev"),
            rules_dir: root.join("rules"),
            udevadm: None,
            allow_ports: Vec::new(),
            broker: None,
            halves: Default::default(),
        };
        let open = open_under(&host, std::slice::from_ref(&door), me);
        let got: Vec<(&str, u32, &str)> = open
            .iter()
            .map(|o| (o.program.as_str(), o.pid, o.path.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("fish", 11, "Foto"),
                ("soffice.bin", 10, "Documenti/relazione.odt")
            ]
        );
        assert_eq!(
            users_of(&host, &[door], me),
            ["fish (11)", "soffice.bin (10)"]
        );
        // someone else's processes are not looked at
        assert!(open_under(&host, &[root.join("media")], me + 1).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn names_are_one_directory() {
        assert_eq!(clean_name("MY STICK"), "MY STICK");
        assert_eq!(clean_name("a/b"), "a_b");
        assert_eq!(clean_name(".."), "");
        assert_eq!(clean_name(" "), "");
    }

    #[test]
    fn mountinfo_escapes() {
        assert_eq!(
            unescape(br"/run/media/u/MY\040STICK"),
            Path::new("/run/media/u/MY STICK")
        );
        assert_eq!(unescape(b"/plain"), Path::new("/plain"));
        assert_eq!(unescape(br"/odd\04"), Path::new(r"/odd\04"));
    }

    #[test]
    fn only_known_filesystems() {
        assert_eq!(mount_type("ntfs"), Some("ntfs3"));
        assert_eq!(mount_type("crypto_LUKS"), None);
        assert_eq!(mount_type("swap"), None);
    }

    #[test]
    fn a_stick_does_not_say_what_an_error_in_it_does() {
        for ext in ["ext2", "ext3", "ext4"] {
            assert_eq!(options(mount_type(ext).unwrap()), "errors=remount-ro");
        }
    }
}
