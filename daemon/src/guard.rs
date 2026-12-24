//! Keeps the seats from the other screens' pictures. A seat's compositor drives its screens through a
//! lease of the main desktop's graphics card, and the kernel lets whoever holds one reach every
//! framebuffer of the card. The guard is a small program (`guard.bpf.c`, which says what it refuses)
//! that the daemon loads into the kernel; here it is loaded, told whose each lease is, and heard.
//! It knows the seats' leases by what the daemon tells it, and leaves every other alone.
//!
//! It runs on the kernel's security hooks (BPF LSM), which must be on: they are in Arch's kernels.
//! Where they are not the seats work all the same, and `hyprseat doctor` says what they are not kept
//! from. Known limits: docs/design/security.md.
//!
//! It is there as long as someone has its descriptors open: the daemon, and across a restart of it,
//! while the seats go on by themselves, systemd (`handover`). It goes when the service stops
//! (`leave`).

use crate::unix::Apart;
use crate::{handover, seat, show};
use std::collections::BTreeMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::ptr;
use std::sync::{Mutex, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

/// Compiled by build.rs. An ELF file, read where it is: aligned as one.
static PROGRAM: &Aligned<[u8]> = &Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/guard.o")));

#[repr(align(8))]
struct Aligned<T: ?Sized>(T);

/// Its maps that the next daemon goes on with: whose the leases are, and what nobody heard yet. One
/// whose values mean something else gets another name.
const KEPT: [&CStr; 2] = [c"leases", c"tell"];

/// How many leases there may be (`leases` in guard.bpf.c).
const LEASES: usize = 8192;

/// What its descriptors are called in systemd's store, before their own name and the number of the
/// daemon that made them.
const STORED: &str = "guard.";

/// The request of a DRM device that names a lease (`NAME` in guard.bpf.c): the guard takes it, and
/// without one the kernel refuses it, for no driver has it.
const NAME: libc::c_ulong = 0x64ff;

/// Why there is none, but for the kernel's reasons (`start`): what `hello` and `hyprseat doctor` say.
/// Here, with the service's other messages, for the interface to have them in the user's language.
pub const TURNED_OFF: &str = "turned off (--guard none)";
pub const OLDER: &str = "the service is an older one";

/// The guard, once it is there: from then on a lease goes to nobody before it has its name.
static GUARD: OnceLock<Loaded> = OnceLock::new();

/// The seats' desktops, by the first process of each one's compositor: those that run, and those that
/// ended and left a program behind that has their lease.
static DESKTOPS: Mutex<BTreeMap<u32, Desktop>> = Mutex::new(BTreeMap::new());

#[repr(C)]
struct Object([u8; 0]);
#[repr(C)]
struct Program([u8; 0]);
#[repr(C)]
struct Link([u8; 0]);
#[repr(C)]
struct Map([u8; 0]);
#[repr(C)]
struct Ring([u8; 0]);

type Sample = extern "C" fn(*mut c_void, *mut c_void, usize) -> c_int;

#[link(name = "bpf")]
extern "C" {
    fn libbpf_set_print(print: *const c_void) -> *const c_void;
    fn bpf_object__open_mem(buf: *const c_void, len: usize, opts: *const c_void) -> *mut Object;
    fn bpf_object__load(object: *mut Object) -> c_int;
    fn bpf_object__close(object: *mut Object);
    fn bpf_object__next_program(object: *const Object, after: *mut Program) -> *mut Program;
    fn bpf_object__find_map_by_name(object: *const Object, name: *const c_char) -> *mut Map;
    fn bpf_program__name(program: *const Program) -> *const c_char;
    fn bpf_program__attach(program: *const Program) -> *mut Link;
    fn bpf_link__fd(link: *const Link) -> c_int;
    fn bpf_link__destroy(link: *mut Link) -> c_int;
    fn bpf_map__fd(map: *const Map) -> c_int;
    fn bpf_map__reuse_fd(map: *mut Map, fd: c_int) -> c_int;
    fn bpf_map_get_next_key(map: c_int, key: *const c_void, next: *mut c_void) -> c_int;
    fn bpf_map_lookup_elem(map: c_int, key: *const c_void, value: *mut c_void) -> c_int;
    fn ring_buffer__new(fd: c_int, f: Sample, to: *mut c_void, opts: *const c_void) -> *mut Ring;
    fn ring_buffer__poll(ring: *mut Ring, timeout_ms: c_int) -> c_int;
}

/// A lease as the program knows it (`struct lease`).
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Lease {
    /// The first process of the compositor it was given to, as `name` told.
    leader: u32,
    /// Not 0: a program with it went for another screen's picture, which `tell` says once.
    told: u32,
}

/// What the program says of who it killed (`struct told`).
#[derive(Clone, Copy)]
#[repr(C)]
struct Told {
    leader: u32,
    uid: u32,
    pid: u32,
}

/// Whose a desktop is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Whose {
    /// Its seat's id, and the admin's whose seat that is.
    pub seat: String,
    pub owner: u32,
    /// Who is at it: a program there may run under a uid of theirs that is no account's
    /// (/etc/subuid).
    pub user: Option<String>,
}

struct Desktop {
    /// None: it was over when the daemon before this one ended.
    whose: Option<Whose>,
    /// The supervisor's channel to its compositor, while it runs.
    channel: Weak<Apart<OwnedFd>>,
    /// A program of its went for another screen's picture.
    peeked: bool,
    /// Since when nothing of it is there (`forget`).
    over: Option<Instant>,
}

/// A program at a seat named a framebuffer that is not of its lease, to put it on its screen: the
/// kernel killed it, and the picture may be there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peek {
    /// Whose the desktop is that it was part of; None: only a daemon before this one knew.
    pub whose: Option<Whose>,
    /// That desktop ends now; else it is over already.
    pub ends: bool,
    pub uid: u32,
    pub pid: u32,
}

/// Loads the guard into the kernel, for as long as the daemon lives. Takes out of `passed` what the
/// daemon before left of its own in systemd's store, and leaves its descriptors there for the next.
/// Err: why there is none.
pub fn start(passed: &mut BTreeMap<String, OwnedFd>) -> io::Result<()> {
    let (before, others): (BTreeMap<_, _>, _) = std::mem::take(passed)
        .into_iter()
        .partition(|(name, _)| name.starts_with(STORED));
    *passed = others;
    // without it the program would load, and never be asked
    let modules = fs::read_to_string("/sys/kernel/security/lsm").unwrap_or_default();
    if !modules.trim().split(',').any(|m| m == "bpf") {
        return Err(io::Error::other(
            "bpf is not among the kernel's security modules (lsm= on its command line)",
        ));
    }
    let loaded = match Loaded::new(&before) {
        // another version's: the running seats' leases get their names again (`name_held`)
        Err(e) if !before.is_empty() => {
            let new = Loaded::new(&BTreeMap::new())?;
            eprintln!("hyprseatd: guard: what the daemon before left does not fit ({e}): a program left behind by a desktop that ended may reach the other screens' pictures");
            new
        }
        r => r?,
    };
    let guard = GUARD.get_or_init(|| loaded);
    if handover::available() {
        // it is there all the same; only after a crash of ours it would not be, until the next daemon
        if let Err(e) = guard.keep(&before) {
            eprintln!("hyprseatd: guard: systemd does not keep it: {e}");
        }
    }
    Ok(())
}

/// The service stops, its seats ended: the guard goes with it, out of systemd's store. Not when a
/// program left behind at one still has its lease, which would have every picture again: then it
/// stays there, for the next daemon or until the computer restarts. Whether it goes.
pub fn leave() -> bool {
    let Some(guard) = GUARD.get().filter(|_| handover::available()) else {
        return true;
    };
    // a lease ends with its last holder, a moment after it
    let deadline = Instant::now() + Duration::from_secs(1);
    while !guard.leases().is_empty() {
        if Instant::now() > deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
    for (name, _) in &guard.fds {
        let _ = handover::unstore(name);
    }
    true
}

/// A desktop begins, before it gets a lease: `leader` is the first process of its compositor,
/// `channel` the supervisor's to that. Or a daemon before this one began it: also when it is over by
/// now, for what the guard did there meanwhile is heard still.
pub fn desktop(leader: u32, whose: Whose, channel: Weak<Apart<OwnedFd>>) {
    let leases = GUARD.get().map(Loaded::leases).unwrap_or_default();
    let mut all = DESKTOPS.lock().unwrap();
    forget(&mut all, &leases, Instant::now());
    all.insert(
        leader,
        Desktop {
            whose: Some(whose),
            channel,
            peeked: false,
            over: None,
        },
    );
}

/// Forgets the desktops of which nothing is there, no compositor and no program with their lease. A
/// minute late: what they did last may not be heard yet.
fn forget(all: &mut BTreeMap<u32, Desktop>, leases: &[Lease], now: Instant) {
    all.retain(|leader, d| {
        d.channel.strong_count() > 0
            || leases.iter().any(|l| l.leader == *leader)
            || now - *d.over.get_or_insert(now) < Duration::from_secs(60)
    });
}

/// Whether a program of the desktop that `leader` leads went for another screen's picture: that may
/// be on its screens. Also when it is not heard yet, or the daemon before heard it.
pub fn peeked(leader: u32) -> bool {
    let leases = GUARD.get().map(Loaded::leases).unwrap_or_default();
    let all = DESKTOPS.lock().unwrap();
    all.get(&leader).is_some_and(|d| d.peeked)
        || leases.iter().any(|l| l.leader == leader && l.told != 0)
}

/// The desktop ends: its channel is cut, which its seat takes for the compositor going away, whatever
/// it waits for (`Seat::watch`). None: that one was told already, however many times it tried.
fn heard(t: Told) -> Option<Peek> {
    let mut all = DESKTOPS.lock().unwrap();
    let d = all.entry(t.leader).or_insert(Desktop {
        whose: None,
        channel: Weak::new(),
        peeked: false,
        over: None,
    });
    if std::mem::replace(&mut d.peeked, true) {
        return None;
    }
    let channel = d.channel.upgrade();
    if let Some(c) = &channel {
        // SAFETY: plain syscall on an open socket.
        unsafe { libc::shutdown(c.as_raw_fd(), libc::SHUT_RDWR) };
    }
    Some(Peek {
        whose: d.whose.clone(),
        ends: channel.is_some(),
        uid: t.uid,
        pid: t.pid,
    })
}

/// Calls `told` for each desktop a program of which the guard killed, from now on: once the seats of
/// the daemon before are back, for what nobody heard yet may be about one of them.
pub fn listen(told: impl Fn(Peek) + Send + 'static) -> io::Result<()> {
    match GUARD.get() {
        Some(guard) => guard.listen(told),
        None => Ok(()),
    }
}

/// Tells the guard whose `lease` is, before a seat gets it: `leader`, the first process of its
/// compositor. It is that desktop's (`desktop`) whoever the lease ends up with. Err: there is a
/// guard and it does not have it.
pub fn name(lease: &OwnedFd, leader: u32) -> io::Result<()> {
    if GUARD.get().is_none() {
        return Ok(());
    }
    // SAFETY: a request with a number for its argument, on our own descriptor.
    unsafe { libc::ioctl(lease.as_raw_fd(), NAME, libc::c_ulong::from(leader)) };
    // the guard's answer is an error, whatever it says: the kernel must not go on with the request
    match io::Error::last_os_error() {
        e if e.raw_os_error() == Some(libc::EALREADY) => Ok(()),
        e => Err(e),
    }
}

/// Sees that the leases of a desktop that a daemon before this one started have their names: one
/// without a guard gave them none, and they are looked for among what the programs there have open. In
/// a thread of its own: how much that is their user decides, and the start of the service, which
/// systemd gives a minute and a half for all the seats, does not wait for them. `leased`: it has one
/// now.
pub fn name_held(seat: &str, leader: u32, leased: bool) {
    let Some(guard) = GUARD.get() else {
        return; // no names either
    };
    // the daemon before gave them, or ended while it was at that (security.md)
    if guard.leases().iter().any(|l| l.leader == leader) {
        return;
    }
    let seat = seat.to_string();
    thread::spawn(move || {
        if held(leader) == 0 && leased && Path::new(&format!("/proc/{leader}")).exists() {
            eprintln!(
                "hyprseatd: {seat}: its screens' lease has no guard until the seat starts again"
            );
        }
    });
}

/// Names the leases that the programs `leader` began have open. How many descriptors of one there
/// were.
fn held(leader: u32) -> usize {
    let proc_ = Path::new("/proc");
    let numbers = |dir: &Path| -> Vec<u32> {
        let names = fs::read_dir(dir).into_iter().flatten().flatten();
        names
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect()
    };
    let mut named = 0;
    for pid in numbers(proc_) {
        if !show::descends(proc_, pid, leader) {
            continue;
        }
        let Ok(process) = seat::pidfd_open(pid) else {
            continue;
        };
        let fds = proc_.join(format!("{pid}/fd"));
        for n in numbers(&fds) {
            let card = |p: &Path| p.to_string_lossy().starts_with("/dev/dri/card");
            if !fs::read_link(fds.join(n.to_string())).is_ok_and(|p| card(&p)) {
                continue;
            }
            // SAFETY: plain syscall: a copy of the process's descriptor, or an error.
            let fd = unsafe { libc::syscall(libc::SYS_pidfd_getfd, process.as_raw_fd(), n, 0) };
            if fd < 0 {
                continue;
            }
            // SAFETY: just made, ours.
            let lease = unsafe { OwnedFd::from_raw_fd(fd as RawFd) };
            named += usize::from(name(&lease, leader).is_ok());
        }
    }
    named
}

/// The guard in the kernel, there for as long as these are open.
struct Loaded {
    /// Every link and kept map, by its name in systemd's store.
    fds: Vec<(String, OwnedFd)>,
}

/// What a `what` of the guard's is called in the store.
fn is_stored(name: &str, what: &str) -> bool {
    let own = name.strip_prefix(STORED).and_then(|n| n.rsplit_once('.'));
    own.is_some_and(|(n, _)| n == what)
}

impl Loaded {
    fn new(before: &BTreeMap<String, OwnedFd>) -> io::Result<Self> {
        // SAFETY: no function: what libbpf has to say comes back as an error.
        unsafe { libbpf_set_print(ptr::null()) };
        // SAFETY: a live buffer of that length, which libbpf copies.
        let object = unsafe {
            bpf_object__open_mem(PROGRAM.0.as_ptr().cast(), PROGRAM.0.len(), ptr::null())
        };
        if object.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: an open object, ours; closed here, when nothing of it is used any more.
        unsafe {
            let loaded = Self::load(object, before);
            bpf_object__close(object);
            loaded
        }
    }

    /// # Safety
    /// `object` is open and not loaded.
    unsafe fn load(object: *mut Object, before: &BTreeMap<String, OwnedFd>) -> io::Result<Self> {
        let done = |r: c_int| match r {
            0.. => Ok(r),
            _ => Err(io::Error::from_raw_os_error(-r)),
        };
        // our own copy: what the object and libbpf's links have open goes with them
        let ours = |fd: c_int| BorrowedFd::borrow_raw(done(fd)?).try_clone_to_owned();
        let stored = |what: &str| format!("{STORED}{what}.{}", std::process::id());
        let mut fds = Vec::new();
        for name in KEPT {
            let what = name.to_string_lossy();
            if let Some((n, fd)) = before.iter().find(|(n, _)| is_stored(n, &what)) {
                let map = bpf_object__find_map_by_name(object, name.as_ptr());
                done(bpf_map__reuse_fd(map, fd.as_raw_fd()))?;
                fds.push((n.clone(), fd.try_clone()?));
            }
        }
        done(bpf_object__load(object))?;
        for name in KEPT {
            let what = name.to_string_lossy();
            if !fds.iter().any(|(n, _)| is_stored(n, &what)) {
                let map = bpf_object__find_map_by_name(object, name.as_ptr());
                fds.push((stored(&what), ours(bpf_map__fd(map))?));
            }
        }
        let mut program = bpf_object__next_program(object, ptr::null_mut());
        while !program.is_null() {
            let link = bpf_program__attach(program);
            if link.is_null() {
                return Err(io::Error::last_os_error());
            }
            let fd = ours(bpf_link__fd(link));
            bpf_link__destroy(link);
            let name = CStr::from_ptr(bpf_program__name(program));
            fds.push((stored(&name.to_string_lossy()), fd?));
            program = bpf_object__next_program(object, program);
        }
        Ok(Loaded { fds })
    }

    fn map(&self, name: &CStr) -> RawFd {
        let what = name.to_string_lossy();
        let map = self.fds.iter().find(|(n, _)| is_stored(n, &what));
        map.expect("a kept map").1.as_raw_fd()
    }

    /// Leaves in systemd's store what is new, then takes out what it replaces of `before`: whenever
    /// this daemon goes, the store has a guard and the leases' names.
    fn keep(&self, before: &BTreeMap<String, OwnedFd>) -> io::Result<()> {
        for (name, fd) in &self.fds {
            if !before.contains_key(name) {
                handover::store_unwatched(name, fd.as_raw_fd())?;
            }
        }
        for name in before.keys() {
            if !self.fds.iter().any(|(n, _)| n == name) {
                handover::unstore(name)?;
            }
        }
        Ok(())
    }

    /// Every lease that has a name.
    fn leases(&self) -> Vec<Lease> {
        let leases = self.map(c"leases");
        let mut all = Vec::new();
        let mut key = 0u64;
        let mut after = ptr::null();
        for _ in 0..LEASES {
            let mut lease = Lease::default();
            let at = ptr::from_mut(&mut key).cast();
            // SAFETY: the map's descriptor, and room for a key and a value of its.
            unsafe {
                if bpf_map_get_next_key(leases, after, at) != 0 {
                    break;
                }
                if bpf_map_lookup_elem(leases, at, ptr::from_mut(&mut lease).cast()) == 0 {
                    all.push(lease);
                }
            }
            after = at;
        }
        all
    }

    fn listen(&self, told: impl Fn(Peek) + Send + 'static) -> io::Result<()> {
        type Hear = Box<dyn Fn(Peek) + Send>;
        extern "C" fn sample(to: *mut c_void, data: *mut c_void, len: usize) -> c_int {
            if len >= std::mem::size_of::<Told>() {
                // SAFETY: `to` is the box below, never freed; `data` a sample as long as a Told.
                let (hear, told) = unsafe { (&*to.cast::<Hear>(), data.cast::<Told>().read()) };
                if let Some(peek) = heard(told) {
                    hear(peek);
                }
            }
            0
        }
        struct Sent(*mut Ring);
        // SAFETY: only the thread below uses it.
        unsafe impl Send for Sent {}

        let hear: Hear = Box::new(told);
        let to = Box::into_raw(Box::new(hear)).cast();
        // SAFETY: a ring buffer's descriptor, open as long as the daemon lives, and what `sample`
        // takes.
        let ring = Sent(unsafe { ring_buffer__new(self.map(c"tell"), sample, to, ptr::null()) });
        if ring.0.is_null() {
            return Err(io::Error::last_os_error());
        }
        thread::spawn(move || {
            let ring = ring;
            // SAFETY: ours, never freed. It sleeps until there is something to hear.
            while unsafe { ring_buffer__poll(ring.0, -1) } >= 0
                || io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
            {}
            eprintln!("hyprseatd: guard: {}", io::Error::last_os_error());
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::Supervisor;
    use crate::unix;

    #[test]
    fn a_desktop_that_tries_ends_once_whatever_its_seat_is_doing() {
        let told = |leader| Told {
            leader,
            uid: 1001,
            pid: 77,
        };
        let theirs = Whose {
            seat: "seat-hyprseat-tv".into(),
            owner: 1000,
            user: Some("anna".into()),
        };
        let begins = |leader, s: &Supervisor| desktop(leader, theirs.clone(), s.channel());
        let (ours, compositor) = unix::seqpacket_pair().unwrap();
        let mut supervisor = Supervisor::new(ours);
        begins(1, &supervisor);
        assert!(!peeked(1));

        // one request that names a framebuffer forty times
        let heard_of: Vec<Peek> = (0..40).filter_map(|_| heard(told(1))).collect();
        let peek = Peek {
            whose: Some(theirs.clone()),
            ends: true,
            uid: 1001,
            pid: 77,
        };
        assert_eq!(heard_of, vec![peek.clone()]);
        assert!(peeked(1));
        // the seat's thread is with the compositor, or about to be: it hears that it is gone, though
        // a program there holds the other end open
        let now = Instant::now();
        assert!(supervisor.request(Supervisor::RESUMED, None, 0).is_err());
        assert!(now.elapsed() < Duration::from_secs(5));
        drop(compositor);

        // the next desktop of that seat is another one, if it had the same number too
        let (ours, _compositor) = unix::seqpacket_pair().unwrap();
        let next = Supervisor::new(ours);
        begins(1, &next);
        assert!(!peeked(1));

        // what it leaves behind when it ends is its still, also what is heard only when the next one
        // has begun there
        drop(next);
        begins(3, &supervisor);
        let left = Peek {
            ends: false,
            ..peek
        };
        assert_eq!(heard(told(1)), Some(left.clone()));
        // of what a daemon before the last one knew: that it was, not whose
        let whose = None;
        assert_eq!(heard(told(2)), Some(Peek { whose, ..left }));
        assert_eq!(heard(told(2)), None);
        // a minute later nothing of either is there, but for one that has a lease
        let mut all = DESKTOPS.lock().unwrap();
        let (now, lease) = (Instant::now(), Lease { leader: 2, told: 1 });
        forget(&mut all, &[lease], now);
        assert_eq!(all.keys().collect::<Vec<_>>(), [&1, &2, &3]);
        forget(&mut all, &[lease], now + Duration::from_secs(60));
        assert_eq!(all.keys().collect::<Vec<_>>(), [&2, &3]);
    }

    #[test]
    fn its_own_in_the_store() {
        assert!(is_stored("guard.leases.4242", "leases"));
        assert!(!is_stored("guard.leases.4242", "tell"));
        assert!(!is_stored("seat-hyprseat-tv.leases.4242", "leases"));
    }
}
