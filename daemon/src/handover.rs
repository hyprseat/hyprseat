//! Seats that outlive the daemon, across a restart or a crash under systemd
//! (docs/design/restart.md). What a seat's thread holds that cannot be opened again (the
//! compositor's pidfd and supervisor channel, the lease agent's channel, our copies of the input
//! given to the compositor, the login screen's sockets) is kept in systemd's file descriptor store,
//! one name per descriptor; what the thread knows, in a state file in the run directory. Both are
//! kept as they change; the next daemon takes both back.

use crate::guard::Whose;
use crate::unix;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

/// In the run directory, root's only: written as the seats change, read once by the next daemon.
pub const FILE: &str = "seats.json";
/// The layout it is written in (`files`).
pub const VERSION: u32 = 1;
/// Descriptors a seat may hand over at most, seats at most, and descriptors of the guard's, of which
/// there are two for a moment when one daemon follows another: the unit's `FileDescriptorStoreMax=`
/// has room for all.
pub const MAX_FDS_PER_SEAT: usize = 32;
pub const SEATS: usize = 16;
pub const GUARD_FDS: usize = 16;

/// An input node: (major, minor) of the device, then the (dev, ino) of its file.
pub type Node = (u32, u32, u64, u64);

/// What the daemon hands over: every seat that runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handover {
    pub seats: Vec<SeatRecord>,
    /// Where the outputs' audio was sent (`Broker::routes`). 1.0.0-beta.1 did not say.
    #[serde(default)]
    pub routes: BTreeMap<String, String>,
}

/// One running seat, as its thread knows it. Its descriptors are in the store under
/// `fd_name(id, what)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatRecord {
    /// The seat's id (`seat-hyprseat-<name>`) and its name as `start` took it.
    pub id: String,
    pub name: String,
    /// Who it was started for; None: a login screen.
    pub user: Option<String>,
    pub outputs: Vec<String>,
    /// Claims, as `start` takes them.
    pub devices: Vec<String>,
    pub owner: u32,
    /// The user signed in now (a login screen's), if any.
    pub signed_in: Option<String>,
    /// A seat with a login screen: its account. Its listening socket is in the store (`greeter`).
    pub greeter: Option<String>,
    /// The login screen shows now (nobody signed in).
    pub showing: bool,
    pub leased: bool,
    pub ours: bool,
    /// The compositor's session helper.
    pub pid: u32,
    pub features: u32,
    pub next_input: u32,
    /// The nodes it declined.
    pub declined: Vec<Node>,
    /// Given to it: protocol id, claim, node. Our copy of each is `input.<pid>.<id>`.
    pub inputs: Vec<(u32, String, Node)>,
    /// The ids of those held as they should be (`hold.rs`). 1.0.0-beta.1 held none, and says nothing.
    #[serde(default)]
    pub held: Vec<u32>,
    /// Cards by slot, and whether it holds that lease.
    pub cards: Vec<(u64, bool)>,
    /// The lease agent's channel is in the store (`agent`): the seat has its output.
    pub agent: bool,
    /// The login screen's connection is in the store (`conn`).
    pub conn: bool,
}

impl SeatRecord {
    /// Whose the desktop there is: who signed in, or who it was started for, or the login screen's
    /// account.
    pub fn whose(&self) -> Whose {
        let user = self.signed_in.as_ref().or(self.user.as_ref());
        Whose {
            seat: self.id.clone(),
            owner: self.owner,
            user: user.or(self.greeter.as_ref()).cloned(),
        }
    }
}

/// The name of a seat's descriptor in the store: systemd takes up to 255 characters, no colon.
pub fn fd_name(id: &str, what: &str) -> String {
    format!("{id}.{what}")
}

/// Whether descriptors can be handed over: we run under systemd, with a store big enough for
/// every seat. The guard goes into the same one: an older unit, without the room for it, had that
/// for the seats, which never fill it.
pub fn available() -> bool {
    std::env::var_os("NOTIFY_SOCKET").is_some() && room() >= SEATS * MAX_FDS_PER_SEAT
}

/// How many descriptors systemd's store takes, as it says itself; 0 without one.
fn room() -> usize {
    let n = std::env::var("FDSTORE").ok();
    n.and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Under systemd without the store our unit asks for: what that means, and what to do.
pub fn unavailable() -> Option<String> {
    (std::env::var_os("NOTIFY_SOCKET").is_some() && !available()).then(|| {
        format!(
            "a restart or a crash of the service will end the seats: systemd keeps {} descriptors for it, and hyprseatd.service asks for {}. An older unit runs: systemctl daemon-reload, or look for a copy of it in /etc/systemd/system",
            room(),
            SEATS * MAX_FDS_PER_SEAT + GUARD_FDS
        )
    })
}

/// Whether systemd is restarting us: a restart job is queued for our unit (`systemctl restart`,
/// `try-restart`). Only then do the seats stay at a SIGTERM; a stop (`systemctl stop`, a shutdown,
/// an uninstall) or a SIGTERM nobody queued a job for ends them, as it always did.
pub fn restarting() -> bool {
    let Some(unit) = std::fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|cg| own_unit(&cg))
    else {
        return false;
    };
    std::process::Command::new("systemctl")
        .args(["list-jobs", "--no-legend", "--plain", "--full"])
        .env_clear()
        .env("PATH", "/usr/bin")
        .output()
        .is_ok_and(|out| restart_job(&String::from_utf8_lossy(&out.stdout), &unit))
}

/// The service our cgroup (`/proc/self/cgroup`) is of.
fn own_unit(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let unit = path.trim().rsplit('/').next()?;
    unit.ends_with(".service").then(|| unit.to_string())
}

/// Whether `jobs` (`systemctl list-jobs --plain`: id, unit, type, state) has a restart of `unit`.
fn restart_job(jobs: &str, unit: &str) -> bool {
    jobs.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() >= 3 && f[1] == unit && matches!(f[2], "restart" | "try-restart")
    })
}

/// Tells systemd `state` (`READY=1`, `FDSTORE=1`…) with `fds` attached; false when not under
/// systemd.
pub fn notify(state: &str, fds: &[RawFd]) -> io::Result<bool> {
    let Some(path) = std::env::var_os("NOTIFY_SOCKET") else {
        return Ok(false);
    };
    let path = path.as_encoded_bytes();
    // SAFETY: sockaddr_un is plain data.
    let mut addr: libc::sockaddr_un = unsafe { mem::zeroed() };
    addr.sun_family = libc::AF_UNIX as _;
    if path.is_empty() || path.len() >= addr.sun_path.len() {
        return Err(io::Error::other("bad NOTIFY_SOCKET"));
    }
    for (d, s) in addr.sun_path.iter_mut().zip(path) {
        *d = *s as libc::c_char;
    }
    // "@name": in the abstract namespace
    if path[0] == b'@' {
        addr.sun_path[0] = 0;
    }
    let len = mem::size_of::<libc::sa_family_t>() + path.len();
    // SAFETY: plain syscall; the result is checked.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new descriptor, ours.
    let sock = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: addr is a valid sockaddr_un of `len` bytes.
    if unsafe { libc::connect(sock.as_raw_fd(), (&raw const addr).cast(), len as _) } != 0 {
        return Err(io::Error::last_os_error());
    }
    unix::send(&sock, state.as_bytes(), fds)?;
    Ok(true)
}

/// Puts `fd` in the store under `name`, until its other end goes: systemd watches it, and drops it
/// once it hangs up or fails.
pub fn store(name: &str, fd: RawFd) -> io::Result<bool> {
    notify(&format!("FDSTORE=1\nFDNAME={name}"), &[fd])
}

/// The same for one that is not to be watched: a BPF map says all the time that it failed, and
/// systemd would drop it at once.
pub fn store_unwatched(name: &str, fd: RawFd) -> io::Result<bool> {
    notify(&format!("FDSTORE=1\nFDPOLL=0\nFDNAME={name}"), &[fd])
}

/// Takes what is under `name` out of the store, which closes it there.
pub fn unstore(name: &str) -> io::Result<bool> {
    notify(&format!("FDSTOREREMOVE=1\nFDNAME={name}"), &[])
}

/// The descriptors systemd passed us (`LISTEN_FDS`, from the store), by name; closed on exec from
/// now on. Call it before any other thread or child exists.
pub fn take_passed() -> BTreeMap<String, OwnedFd> {
    let pid = std::env::var("LISTEN_PID")
        .ok()
        .and_then(|p| p.parse::<u32>().ok());
    if pid != Some(std::process::id()) {
        return BTreeMap::new();
    }
    let n: RawFd = std::env::var("LISTEN_FDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let names = std::env::var("LISTEN_FDNAMES").unwrap_or_default();
    passed(n, &names)
}

fn passed(n: RawFd, names: &str) -> BTreeMap<String, OwnedFd> {
    let mut names = names.split(':');
    let mut out = BTreeMap::new();
    for fd in 3..3 + n.max(0) {
        // SAFETY: systemd passed it to us: ours from now on.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: plain fcntl on our descriptor.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        if let Some(name) = names.next().filter(|n| !n.is_empty()) {
            out.insert(name.to_string(), owned);
        }
    }
    out
}

/// Writes it in one go, root's only.
pub fn save(path: &Path, h: &Handover) -> io::Result<()> {
    let tmp = path.with_extension("json.new");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let doc = crate::files::with_version(serde_json::to_value(h)?, VERSION);
    f.write_all(&serde_json::to_vec_pretty(&doc)?)?;
    f.sync_all()?;
    fs::rename(&tmp, path)
}

/// What the daemon before handed over, taken out of `path` (read once); nothing if there is no
/// file. Refused if anyone but root may write it, or if a newer Hyprseat wrote it.
pub fn take(path: &Path) -> io::Result<Handover> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Handover::default()),
        Err(e) => return Err(e),
    };
    let text = fs::read(path);
    let _ = fs::remove_file(path);
    if !meta.file_type().is_file() || meta.uid() != 0 || meta.mode() & 0o077 != 0 {
        return Err(io::Error::other(format!(
            "{}: not a file of root's that only root may read",
            path.display()
        )));
    }
    parse(path, &text?)
}

fn parse(path: &Path, text: &[u8]) -> io::Result<Handover> {
    let bad = |e: serde_json::Error| io::Error::other(format!("{}: {e}", path.display()));
    let mut doc: serde_json::Value = serde_json::from_slice(text).map_err(bad)?;
    let version = crate::files::take_version(&mut doc);
    crate::files::check(path, version, VERSION)?;
    if version == 0 {
        return Err(io::Error::other(format!(
            "{}: no layout version",
            path.display()
        )));
    }
    serde_json::from_value(doc).map_err(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> SeatRecord {
        SeatRecord {
            id: "seat-hyprseat-tv".into(),
            name: "tv".into(),
            user: None,
            outputs: vec!["HDMI-A-1".into()],
            devices: vec!["1-2:046d:c077".into()],
            owner: 1000,
            signed_in: Some("anna".into()),
            greeter: Some("sddm".into()),
            showing: false,
            leased: true,
            ours: false,
            pid: 4242,
            features: 3,
            next_input: 2,
            declined: vec![(13, 70, 5, 900)],
            inputs: vec![(1, "1-2:046d:c077".into(), (13, 68, 5, 898))],
            held: vec![1],
            cards: vec![(57856, true)],
            agent: true,
            conn: false,
        }
    }

    #[test]
    fn handed_over_and_read_back_once() {
        let h = Handover {
            seats: vec![record()],
            routes: BTreeMap::from([("DP-1".into(), "seat-hyprseat-tv".into())]),
        };
        let p = Path::new("seats.json");
        let doc = crate::files::with_version(serde_json::to_value(&h).unwrap(), VERSION);
        let text = serde_json::to_vec(&doc).unwrap();
        assert_eq!(parse(p, &text).unwrap(), h);
        // a newer daemon's: refused, not guessed at
        let newer = crate::files::with_version(serde_json::to_value(&h).unwrap(), VERSION + 1);
        let e = parse(p, &serde_json::to_vec(&newer).unwrap()).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert!(parse(p, br#"{"seats":[]}"#).is_err());
        // 1.0.0-beta.1's says nothing of what is held: nothing was
        let mut older = doc;
        older["seats"][0].as_object_mut().unwrap().remove("held");
        let mut beta = record();
        beta.held.clear();
        let seats = parse(p, &serde_json::to_vec(&older).unwrap())
            .unwrap()
            .seats;
        assert_eq!(seats, [beta]);
        // 1.0.0-beta.1's
        let older = parse(p, br#"{"version":1,"seats":[]}"#).unwrap();
        assert_eq!(older, Handover::default());

        let dir = std::env::temp_dir().join(format!("hyprseat-handover-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        save(&path, &h).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        // root's when the tests run as root; either way the file is gone once read
        let r = take(&path);
        // SAFETY: plain query.
        if unsafe { libc::geteuid() } == 0 {
            assert_eq!(r.unwrap(), h);
        } else {
            assert!(r.is_err());
        }
        assert!(!path.exists());
        assert_eq!(take(&path).unwrap(), Handover::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_restart_is_told_from_a_stop() {
        assert_eq!(
            own_unit("0::/system.slice/hyprseatd.service\n").as_deref(),
            Some("hyprseatd.service")
        );
        assert_eq!(
            own_unit("0::/user.slice/user-1000.slice/session-2.scope"),
            None
        );
        let jobs = "1520 hyprseatd.service restart running\n1521 sddm.service stop waiting\n";
        assert!(restart_job(jobs, "hyprseatd.service"));
        assert!(!restart_job(jobs, "sddm.service"));
        assert!(!restart_job(
            "1600 hyprseatd.service stop running\n",
            "hyprseatd.service"
        ));
        assert!(!restart_job("", "hyprseatd.service"));
    }

    #[test]
    fn passed_descriptors_by_name() {
        assert!(passed(0, "").is_empty());
        assert_eq!(
            fd_name("seat-hyprseat-tv", "input.4242.3"),
            "seat-hyprseat-tv.input.4242.3"
        );
    }

    #[test]
    fn not_under_systemd_nothing_is_sent() {
        if std::env::var_os("NOTIFY_SOCKET").is_none() {
            assert!(!notify("READY=1", &[]).unwrap());
            assert!(!available());
        }
    }
}
