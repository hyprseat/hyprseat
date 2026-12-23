//! Storage of the seats: filesystems on claimed devices, mounted once by the daemon where only
//! root sees them, and shown to each user who may use them through a door of their own: a mount
//! of the same filesystem in `/run/media/<user>/<label>`, idmapped so that the files are theirs,
//! read-only if they may only read. See docs/design/m4.md.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use crate::input::{self, Claim, Host};
use crate::seat::User;
use crate::secret::Secret;
use crate::volumes::{self, Block, UnlockError};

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
/// them their user's.
fn options(mount_type: &str) -> &'static str {
    match mount_type {
        "vfat" => "uid=0,gid=0,fmask=0022,dmask=0022,shortname=mixed,utf8,flush",
        "exfat" | "ntfs3" => "uid=0,gid=0,fmask=0022,dmask=0022",
        _ => "",
    }
}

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
        if props.get("ID_FS_USAGE").map(String::as_str) != Some("filesystem") {
            continue;
        }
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
}

impl Config {
    pub fn system(run_dir: &Path) -> Config {
        Config {
            media_dir: run_dir.join("media"),
            user_media: PathBuf::from("/run/media"),
            setfacl: PathBuf::from("/usr/bin/setfacl"),
            tools: volumes::Tools::system(),
        }
    }
}

struct Mounted {
    fs: Fs,
    neutral: PathBuf,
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
    pub fstype: String,
    pub label: String,
    /// (uid, path, read-only)
    pub doors: Vec<(u32, PathBuf, bool)>,
    /// Its size and what is used of it, in bytes; None while it is not mounted.
    pub size: Option<u64>,
    pub used: Option<u64>,
    /// Who closed their door and has not opened it again, while it is still plugged in.
    pub ejected: Vec<u32>,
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

#[derive(Default)]
struct State {
    mounted: BTreeMap<String, Mounted>,
    /// (filesystem, uid): doors their users closed, kept closed until the filesystem goes away.
    ejected: BTreeMap<(String, u32), Fs>,
    /// Claims being moved: their filesystems stay unmounted meanwhile.
    held: Vec<Claim>,
    /// Volumes just unlocked: kept open a moment though nothing is mounted from them yet.
    unlocked: BTreeMap<String, std::time::Instant>,
}

pub struct Storage {
    cfg: Config,
    host: Host,
    state: Mutex<State>,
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
        });
        s.clear_leftovers();
        Ok(s)
    }

    /// Unmounts the doors and filesystems of a previous run (found in mountinfo).
    fn clear_leftovers(&self) {
        let mounts = mountinfo(&self.host);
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
            detach(&n.point);
            let _ = fs::remove_dir(&n.point);
        }
    }

    /// Unmounts the filesystems of `claims` (doors gone at once, whoever uses them) and keeps them
    /// unmounted until the hold is dropped: for moving a device, which replugs it.
    pub fn hold(self: &Arc<Self>, claims: &[Claim]) -> Hold {
        let claims: Vec<Claim> = claims
            .iter()
            .flat_map(|c| input::with_peer(&self.host, c))
            .collect();
        let mut st = self.state.lock().unwrap();
        st.held.extend(claims.iter().cloned());
        let under: Vec<String> = claims
            .iter()
            .flat_map(|c| claim_filesystems(&self.host, c))
            .map(|f| f.key())
            .collect();
        for k in under {
            if let Some(m) = st.mounted.remove(&k) {
                self.unmount(m, true);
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
        let mut present = BTreeSet::new();
        let mut want: BTreeMap<String, (Fs, Vec<Door>)> = BTreeMap::new();
        for (c, doors) in wanted {
            if st.held.iter().any(|h| h.overlaps(c)) {
                continue;
            }
            for f in claim_filesystems(&self.host, c) {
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
        st.ejected.retain(|(k, _), _| present.contains(k));

        let gone: Vec<String> = st
            .mounted
            .keys()
            .filter(|k| !want.contains_key(*k))
            .cloned()
            .collect();
        for k in gone {
            if let Some(m) = st.mounted.remove(&k) {
                self.unmount(m, true);
            }
        }
        for (k, (f, doors)) in want {
            if !st.mounted.contains_key(&k) {
                match self.mount(&f) {
                    Ok(m) => {
                        st.mounted.insert(k.clone(), m);
                    }
                    Err(e) => {
                        log(format!("{}: {e}", f.dev.display()));
                        continue;
                    }
                }
            }
            let m = st.mounted.get_mut(&k).expect("just mounted");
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
                match self.open_door(m, &d) {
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
        let now = std::time::Instant::now();
        st.unlocked
            .retain(|_, at| now.duration_since(*at) < std::time::Duration::from_secs(15));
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
        }
    }

    /// Closes a volume Hyprseat opened (`dir`: its sysfs directory). Its filesystem goes with it,
    /// as with an unplug: whoever ejected it finds it open once it is unlocked again.
    fn lock_volume(&self, st: &mut State, name: &str, dir: &Path) {
        let key = volumes::block_at(&self.host, dir)
            .map(|b| format!("{}:{}:{}", b.major, b.minor, b.uuid));
        match volumes::lock(&self.cfg.tools, name) {
            Ok(()) => {
                log(format!("{name} locked"));
                if let Some(k) = key {
                    st.ejected.retain(|(e, _), _| *e != k);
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
        st.unlocked.insert(name.clone(), std::time::Instant::now());
        drop(st);
        let r = volumes::unlock(&self.cfg.tools, b, passphrase);
        match &r {
            Ok(()) => log(format!("{} unlocked as {name}", b.dev.display())),
            Err(UnlockError::Wrong) => log(format!("{}: a wrong passphrase", b.dev.display())),
            Err(UnlockError::Other(e)) => log(format!("{}: {e}", b.dev.display())),
        }
        r
    }

    /// Erases a claim's disk and makes a new filesystem on it, while `_hold` keeps it unmounted.
    pub fn format(
        &self,
        _hold: &Hold,
        disk: &Block,
        fstype: &str,
        label: &str,
    ) -> Result<(), String> {
        log(format!("{}: formatting ({fstype})", disk.dev.display()));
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
        let keys: Vec<String> = claims
            .iter()
            .flat_map(|c| claim_filesystems(&self.host, c))
            .map(|f| f.key())
            .filter(|k| {
                st.mounted
                    .get(k)
                    .is_some_and(|m| m.doors.contains_key(&uid))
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
            sync(&p);
            let c = cstr(&p).map_err(|e| EjectError::Other(e.to_string()))?;
            let flags = if force { libc::MNT_DETACH } else { 0 };
            if unsafe { libc::umount2(c.as_ptr(), flags) } != 0 {
                let e = io::Error::last_os_error();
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
                self.unmount(m, false);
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

    /// What is mounted, and for whom; and what is still plugged in that someone ejected.
    pub fn media(&self) -> Vec<MediaInfo> {
        let st = self.state.lock().unwrap();
        let ejected = |key: &str| -> Vec<u32> {
            st.ejected
                .keys()
                .filter(|(k, _)| k == key)
                .map(|(_, u)| *u)
                .collect()
        };
        let mut out: Vec<MediaInfo> = st
            .mounted
            .iter()
            .map(|(k, m)| {
                let space = space_of(&m.neutral);
                MediaInfo {
                    dev: m.fs.dev.clone(),
                    fstype: m.fs.fstype.clone(),
                    label: m.fs.label.clone(),
                    doors: m
                        .doors
                        .iter()
                        .map(|(uid, (p, ro))| (*uid, p.clone(), *ro))
                        .collect(),
                    size: space.map(|s| s.0),
                    used: space.map(|s| s.1),
                    ejected: ejected(k),
                }
            })
            .collect();
        let mut seen: BTreeSet<&String> = st.mounted.keys().collect();
        for ((k, _), f) in &st.ejected {
            if seen.insert(k) {
                out.push(MediaInfo {
                    dev: f.dev.clone(),
                    fstype: f.fstype.clone(),
                    label: f.label.clone(),
                    doors: Vec::new(),
                    size: None,
                    used: None,
                    ejected: ejected(k),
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

    /// Unmounts everything (the daemon stops).
    pub fn stop(&self) {
        let mut st = self.state.lock().unwrap();
        for (_, m) in std::mem::take(&mut st.mounted) {
            self.unmount(m, true);
        }
    }

    fn mount(&self, f: &Fs) -> io::Result<Mounted> {
        let ty = mount_type(&f.fstype).ok_or_else(|| io::Error::other("not mountable"))?;
        let neutral = unique_dir(&self.cfg.media_dir, &f.name())?;
        let flags = libc::MS_NOSUID | libc::MS_NODEV;
        let r = sys_mount(&f.dev, &neutral, ty, flags, options(ty)).or_else(|e| {
            // write-protected media, discs
            if matches!(e.raw_os_error(), Some(libc::EROFS) | Some(libc::EACCES)) {
                sys_mount(&f.dev, &neutral, ty, flags | libc::MS_RDONLY, options(ty))
            } else {
                Err(e)
            }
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
        Ok(Mounted {
            fs: f.clone(),
            neutral,
            owner: (meta.uid(), meta.gid()),
            doors: BTreeMap::new(),
        })
    }

    /// Unmounts its doors and then it: at once whatever is open there (`force`), or after a sync.
    fn unmount(&self, m: Mounted, force: bool) {
        for (p, _) in m.doors.values() {
            if !force {
                sync(p);
            }
            detach(p);
            let _ = fs::remove_dir(p);
        }
        sync(&m.neutral);
        detach(&m.neutral);
        let _ = fs::remove_dir(&m.neutral);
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

/// Size and used, in bytes, of the filesystem mounted at `p`.
fn space_of(p: &Path) -> Option<(u64, u64)> {
    let c = cstr(p).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a valid C string and a zeroed statvfs the call fills in.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let block = s.f_frsize as u64;
    let size = s.f_blocks as u64 * block;
    Some((size, size.saturating_sub(s.f_bfree as u64 * block)))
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

fn detach(p: &Path) {
    if let Ok(c) = cstr(p) {
        unsafe { libc::umount2(c.as_ptr(), libc::MNT_DETACH) };
    }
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
            propagation: 0,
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
            propagation: 0,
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
}

fn mountinfo(host: &Host) -> Vec<MountLine> {
    fs::read_to_string(host.proc_.join("self/mountinfo"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let dev = f.nth(2)?;
            let point = f.nth(1)?;
            let (a, b) = dev.split_once(':')?;
            Some(MountLine {
                dev: (a.parse().ok()?, b.parse().ok()?),
                point: PathBuf::from(unescape(point)),
            })
        })
        .collect()
}

/// mountinfo's octal escapes (`\040` for a space).
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 4], 8) {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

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
            unescape(r"/run/media/u/MY\040STICK"),
            "/run/media/u/MY STICK"
        );
        assert_eq!(unescape("/plain"), "/plain");
    }

    #[test]
    fn only_known_filesystems() {
        assert_eq!(mount_type("ntfs"), Some("ntfs3"));
        assert_eq!(mount_type("crypto_LUKS"), None);
        assert_eq!(mount_type("swap"), None);
    }
}
