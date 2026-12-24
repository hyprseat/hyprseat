//! A seat's input is its compositor's alone (docs/design/security.md). The kernel gives what an
//! input node sends to all who asked for it, whatever seat udev gives the device: it would type it
//! into the main seat's text console, switch that console, take SysRq's keys. Whoever holds the node
//! (`EVIOCGRAB`) gets it alone. So the daemon holds each input node of a seat from the moment udev
//! has made it the seat's (`Keeper`), hands the descriptor to the compositor held as it is, and
//! holds the node again when the compositor loses it.

use crate::identify;
use crate::input::{self, Host, NodeIdentity, SeatNode};
use crate::unix;
use std::ffi::CString;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const EVIOCREVOKE: libc::c_ulong = 0x4004_4591; // _IOW('E', 0x91, int)
const EVIOCGRAB: libc::c_ulong = 0x4004_4590; // _IOW('E', 0x90, int)

/// How often a hold that failed is tried again: whoever has the node does not say when it lets go.
pub(crate) const AGAIN: Duration = Duration::from_secs(1);

/// What the node sends goes to whoever reads this descriptor, and to nobody else. The hold is the
/// open description's, so it goes with the descriptor to the compositor and to systemd's store, and
/// ends when it is revoked or its last copy closes, or when a holder of a copy lets go (a seat's
/// user could, inside their compositor: security.md). EBUSY: it is held already.
fn hold(fd: &OwnedFd) -> io::Result<()> {
    loop {
        // SAFETY: an ioctl on our own descriptor, whose argument is a plain number.
        if unsafe { libc::ioctl(fd.as_raw_fd(), EVIOCGRAB, 1 as libc::c_ulong) } == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// As `hold`, for a node others could hear until now. The keys that are down go up first, as the
/// kernel has them do when a device goes away: nobody else would hear them go up later, and a Ctrl
/// pressed just as a keyboard came back would stay down for the computer's text console.
fn hold_anew(fd: &OwnedFd) -> io::Result<()> {
    let down = || identify::keys_down(fd).unwrap_or([0; 96]);
    let up = |type_, code| libc::input_event {
        time: libc::timeval {
            tv_sec: 0,
            tv_usec: 0,
        },
        type_,
        code,
        value: 0,
    };
    for _ in 0..5 {
        let down_now = down();
        let mut events: Vec<_> = (0..down_now.len() * 8)
            .filter(|key| down_now[key / 8] & 1 << (key % 8) != 0)
            .map(|key| up(identify::EV_KEY, key as u16))
            .collect();
        if !events.is_empty() {
            events.push(up(0, 0)); // EV_SYN, SYN_REPORT: that was all
            let size = std::mem::size_of_val(&events[..]);
            // SAFETY: the kernel reads `size` bytes of plain numbers, which is what `events` holds.
            unsafe { libc::write(fd.as_raw_fd(), events.as_ptr().cast(), size) };
        }
        hold(fd)?;
        // one that went down in between was heard going down too: once more, then
        if down() == [0; 96] {
            return Ok(());
        }
        // SAFETY: as in `hold`.
        unsafe { libc::ioctl(fd.as_raw_fd(), EVIOCGRAB, 0 as libc::c_ulong) };
    }
    hold(fd)
}

/// As `hold`, for a node its compositor is using without a hold. Not while a key is down: the
/// console would never hear it go up, and it cannot go up first, as in `hold_anew`, for it would do
/// so in the compositor too.
pub(crate) fn hold_in_use(n: &SeatNode, theirs: &OwnedFd) -> io::Result<()> {
    // looked at on a descriptor of our own: on theirs, it would lose the keys it has yet to read
    let ours = open_node(n)?.ok_or(io::ErrorKind::NotFound)?;
    // the 256 keys a console knows, a mouse's buttons not among them
    if identify::keys_down(&ours)?[..32].iter().any(|k| *k != 0) {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "a key of it is down",
        ));
    }
    hold(theirs)
}

/// Whether the node is still held on this descriptor, as the daemon before this one left it: EBUSY
/// says so. One its compositor let go of is held again.
pub(crate) fn still_held(theirs: &OwnedFd) -> bool {
    match hold(theirs) {
        Ok(()) => true,
        Err(e) => e.raw_os_error() == Some(libc::EBUSY),
    }
}

/// What a hold that failed means, for the log: the compositor has the node all the same, and the
/// hold is tried again every `AGAIN`.
pub(crate) fn unheld(e: &io::Error) -> String {
    let what = if e.raw_os_error() == Some(libc::EBUSY) {
        "another program holds it (a key remapper?): the seat gets nothing from it until that lets go"
    } else {
        "not held for the seat alone yet: the computer's text console hears it too"
    };
    format!("{what} ({e})")
}

/// Whoever has a copy of a node's descriptor reads nothing more from it, and holds it no more.
fn cut(fd: &OwnedFd) {
    // SAFETY: an ioctl on our own descriptor; failure only means the device is gone.
    unsafe { libc::ioctl(fd.as_raw_fd(), EVIOCREVOKE, 0) };
}

/// Opens an input node of a seat; None if it is no longer the one udev isolated, but one that came
/// after it.
fn open_node(n: &SeatNode) -> io::Result<Option<OwnedFd>> {
    let path = CString::new(n.node.path.as_os_str().as_encoded_bytes())?;
    let flags = libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY;
    // SAFETY: a valid path; the result is checked.
    let fd = unsafe { libc::open(path.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just opened, ours.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    Ok((NodeIdentity::of(&n.node.path).ok() == Some(n.id)).then_some(fd))
}

/// Holds a seat's input nodes while no compositor has them: what is typed then goes nowhere. In a
/// thread of its own, which looks whenever udev has finished with an input device: the seat's waits
/// seconds for its compositor, the primary session, PAM or a replug, and a keyboard may come back
/// meanwhile (out of a hub, or by itself). Until it ends, or is dropped.
pub(crate) struct Keeper {
    kept: Arc<Kept>,
    /// A byte: look again. Its end: the seat is over.
    wake: UnixStream,
    thread: Option<JoinHandle<()>>,
}

struct Kept {
    host: Host,
    seat: String,
    nodes: Mutex<Nodes>,
}

struct Nodes {
    /// Held by us.
    ours: Vec<(NodeIdentity, OwnedFd)>,
    /// Given to the seat's compositor.
    theirs: Vec<NodeIdentity>,
}

impl Keeper {
    /// `theirs`: what a compositor of the seat has already.
    pub fn start(host: &Host, seat: &str, theirs: Vec<NodeIdentity>) -> io::Result<Keeper> {
        // before the first look, which then misses nothing; without it, a look every `AGAIN`
        let udev = unix::udev_monitor()
            .inspect_err(|e| eprintln!("hyprseatd: udev monitor: {e}"))
            .ok();
        let (wake, woken) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;
        let kept = Arc::new(Kept {
            host: host.clone(),
            seat: seat.to_string(),
            nodes: Mutex::new(Nodes {
                ours: Vec::new(),
                theirs,
            }),
        });
        let keep = Arc::clone(&kept);
        let thread = thread::Builder::new().spawn(move || keep.run(&woken, udev.as_ref()))?;
        Ok(Keeper {
            kept,
            wake,
            thread: Some(thread),
        })
    }

    /// A node for the seat's compositor, which has it from now on: the very descriptor we held it on
    /// (libinput throws away what waits in one when it takes it), and whether it is held. A hold that
    /// fails costs the seat nothing. None: the node is no longer the one udev isolated.
    pub fn give(&self, n: &SeatNode) -> io::Result<Option<(OwnedFd, io::Result<()>)>> {
        let mut nodes = self.kept.nodes.lock().unwrap();
        let ours = nodes.ours.iter().position(|(id, _)| *id == n.id);
        let ours = ours.map(|at| nodes.ours.swap_remove(at).1);
        let given = match ours.filter(|_| n.alone) {
            Some(fd) => (fd, Ok(())),
            // one that became its user's since is opened anew, for their games too
            None => {
                let Some(fd) = open_node(n)? else {
                    return Ok(None);
                };
                let held = if n.alone { hold_anew(&fd) } else { Ok(()) };
                (fd, held)
            }
        };
        nodes.theirs.push(n.id);
        Ok(Some(given))
    }

    /// The compositor loses the nodes it has on these descriptors, each right before we hold it, so
    /// that the kernel hears that one for under 30 ms (measured).
    pub fn take_back<'a>(&self, given: impl IntoIterator<Item = (NodeIdentity, &'a OwnedFd)>) {
        let mut nodes = self.kept.nodes.lock().unwrap();
        let now = input::seat_nodes(&self.kept.host, &self.kept.seat);
        for (id, theirs) in given {
            nodes.theirs.retain(|t| *t != id);
            let n = now.iter().find(|n| n.alone && n.id == id);
            let ours = n.and_then(|n| open_node(n).ok().flatten());
            cut(theirs);
            if let Some(fd) = ours.filter(|fd| hold_anew(fd).is_ok()) {
                nodes.ours.push((id, fd));
            }
        }
        drop(nodes);
        // for one that could not be held, or came back since
        let _ = (&self.wake).write(b"x");
    }

    /// Lets go of everything: the seat is over.
    pub fn end(&mut self) {
        let _ = self.wake.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.kept.nodes.lock().unwrap().ours.clear();
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.end();
    }
}

impl Kept {
    fn run(&self, mut woken: &UnixStream, udev: Option<&OwnedFd>) {
        let pollfd = |fd: RawFd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut look = true;
        let mut all = true;
        loop {
            if look {
                all = self.look();
            }
            let wait = if all && udev.is_some() {
                -1
            } else {
                AGAIN.as_millis() as i32
            };
            // poll takes no notice of a descriptor that is -1
            let udev_fd = udev.map_or(-1, |u| u.as_raw_fd());
            let mut fds = [pollfd(woken.as_raw_fd()), pollfd(udev_fd)];
            // SAFETY: a valid array of pollfds.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, wait) };
            if fds[0].revents & libc::POLLHUP != 0 {
                return;
            }
            let asked = fds[0].revents != 0 && woken.read(&mut [0; 64]).is_ok();
            let changed = fds[1].revents != 0 && udev.is_some_and(unix::udev_input_events);
            look = ready <= 0 || asked || changed;
        }
    }

    /// Holds every node of the seat that neither we nor its compositor have, and lets go of what is
    /// gone or became its user's. False: one could not be held.
    fn look(&self) -> bool {
        let mut nodes = self.nodes.lock().unwrap();
        // once nobody else changes them: a node that came since would be let go as one that is gone
        let now = input::seat_nodes(&self.host, &self.seat);
        let Nodes { ours, theirs } = &mut *nodes;
        ours.retain(|(id, _)| now.iter().any(|n| n.alone && n.id == *id));
        theirs.retain(|id| now.iter().any(|n| n.id == *id));
        let mut all = true;
        for n in now.iter().filter(|n| n.alone && !theirs.contains(&n.id)) {
            if ours.iter().any(|(id, _)| *id == n.id) {
                continue;
            }
            match open_node(n).and_then(|fd| fd.map(|fd| hold_anew(&fd).map(|()| fd)).transpose()) {
                Ok(Some(fd)) => ours.push((n.id, fd)),
                Ok(None) => {} // gone already: udev will say what came after it
                // said when a compositor gets it (`give`)
                Err(_) => all = false,
            }
        }
        all
    }
}
