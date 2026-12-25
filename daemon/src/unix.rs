//! SOCK_SEQPACKET sockets: datagrams carrying file descriptors, and the identity of the peer.

use std::io::{self, Write};
use std::mem;
use std::net::Shutdown;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Most descriptors one datagram may carry; more is a protocol error.
pub const MAX_FDS: usize = 4;
/// Most a datagram can carry at all (the kernel's SCM_MAX_FD).
const EVERY_FD: usize = 253;

/// Who is at the other end of a socket, as the kernel saw it when the connection was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

pub fn peer(fd: &impl AsRawFd) -> io::Result<Peer> {
    // SAFETY: ucred is plain data.
    let mut cred: libc::ucred = unsafe { mem::zeroed() };
    let mut len = mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: cred is a writable ucred of `len` bytes.
    let r = unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Peer {
        pid: cred.pid,
        uid: cred.uid,
        gid: cred.gid,
    })
}

fn check(r: libc::c_int) -> io::Result<libc::c_int> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r)
    }
}

/// A connected SOCK_SEQPACKET pair, both ends close-on-exec.
pub fn seqpacket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: fds has room for the two descriptors.
    check(unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    })?;
    // SAFETY: both were just created and are owned by nobody else.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn seqpacket() -> io::Result<OwnedFd> {
    // SAFETY: plain socket creation; the result is owned by nobody else.
    Ok(unsafe {
        OwnedFd::from_raw_fd(check(libc::socket(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
        ))?)
    })
}

fn address(path: &Path) -> io::Result<libc::sockaddr_un> {
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: sockaddr_un is plain data.
    let mut addr: libc::sockaddr_un = unsafe { mem::zeroed() };
    if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "bad socket path",
        ));
    }
    addr.sun_family = libc::AF_UNIX as _;
    for (d, s) in addr.sun_path.iter_mut().zip(bytes) {
        *d = *s as _;
    }
    Ok(addr)
}

/// A listening socket at `path` with permissions `mode`. Replaces a stale socket file.
pub fn listen(path: &Path, mode: u32) -> io::Result<OwnedFd> {
    listen_on(seqpacket()?, path, mode)
}

/// A stream socket, as SDDM's greeter speaks.
pub fn listen_stream(path: &Path, mode: u32) -> io::Result<OwnedFd> {
    // SAFETY: plain syscall; the result is checked.
    let fd =
        check(unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) })?;
    // SAFETY: a new descriptor, ours.
    listen_on(unsafe { OwnedFd::from_raw_fd(fd) }, path, mode)
}

fn listen_on(fd: OwnedFd, path: &Path, mode: u32) -> io::Result<OwnedFd> {
    let addr = address(path)?;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    // SAFETY: addr is a valid sockaddr_un.
    check(unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&raw const addr).cast(),
            mem::size_of::<libc::sockaddr_un>() as _,
        )
    })?;
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    // SAFETY: fd is a bound socket.
    check(unsafe { libc::listen(fd.as_raw_fd(), 16) })?;
    Ok(fd)
}

pub fn accept(listener: &impl AsRawFd) -> io::Result<OwnedFd> {
    // SAFETY: we do not ask for the peer address; the result is owned by nobody else.
    let fd = check(unsafe {
        libc::accept4(
            listener.as_raw_fd(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            libc::SOCK_CLOEXEC,
        )
    })?;
    // SAFETY: freshly accepted.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// A program's stream socket, connected within `timeout`; every read and write waits as long. What
/// listens there may be anybody's, and never accept: a plain connect waits for ever then.
pub fn connect_within(path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    connect_as(path, timeout, |_| Ok(()))
}

/// As `connect_within`, to see whether anybody listens there. They can send nothing back: we would
/// have to close it, and what a program sends may take as long to close as its user likes
/// (`recv_plain`).
pub fn knock(path: &Path, timeout: Duration) -> io::Result<UnixStream> {
    connect_as(path, timeout, |s| s.shutdown(Shutdown::Read))
}

/// As `connect_within`, to a program of `uid`'s. In a directory of theirs the path leads where they
/// like, so nothing is said there before the kernel has told who listens.
pub fn connect_to(path: &Path, uid: u32, timeout: Duration) -> io::Result<UnixStream> {
    let s = connect_within(path, timeout)?;
    let who = peer(&s)?.uid;
    if who != uid {
        let socket = path.display();
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{socket} answers as uid {who}, not {uid}"),
        ));
    }
    Ok(s)
}

fn connect_as(
    path: &Path,
    timeout: Duration,
    first: impl FnOnce(&UnixStream) -> io::Result<()>,
) -> io::Result<UnixStream> {
    let addr = address(path)?;
    // SAFETY: a plain call.
    let fd =
        check(unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) })?;
    // SAFETY: freshly opened, nobody else's.
    let s = UnixStream::from(unsafe { OwnedFd::from_raw_fd(fd) });
    s.set_read_timeout(Some(timeout))?;
    // connect waits as long as a write
    s.set_write_timeout(Some(timeout))?;
    first(&s)?;
    // SAFETY: addr is a valid sockaddr_un.
    check(unsafe {
        libc::connect(
            s.as_raw_fd(),
            (&raw const addr).cast(),
            mem::size_of::<libc::sockaddr_un>() as _,
        )
    })?;
    Ok(s)
}

/// What is written here is in the system's journal, as `name`'s and of whoever asks for it, at the
/// syslog `level` given: what libsystemd's sd_journal_stream_fd does.
pub fn journal(name: &str, level: u8) -> io::Result<OwnedFd> {
    let mut s = connect_within(
        Path::new("/run/systemd/journal/stdout"),
        Duration::from_secs(1),
    )?;
    s.shutdown(Shutdown::Read)?;
    // no unit; no level at the start of each line; not to syslog, kmsg, the console
    s.write_all(format!("{name}\n\n{level}\n0\n0\n0\n0\n").as_bytes())?;
    Ok(s.into())
}

/// Makes `c` start with no signal blocked. The daemon blocks those it reads from a descriptor
/// (SIGTERM), and what it starts begins as it is: a program that does not see to it itself would
/// not hear that it must end, and a service that ends waits for it.
pub fn hears_signals(c: &mut Command) {
    // SAFETY: only async-signal-safe calls, on the child's own mask.
    unsafe {
        c.pre_exec(|| {
            let mut set: libc::sigset_t = mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
}

/// How many descriptors this process, and what it starts, may have open: `most`, or what it is
/// allowed if that is less.
pub fn limit_files(most: u64) -> io::Result<()> {
    // SAFETY: rlimit is plain data, and a valid one for both calls.
    unsafe {
        let mut l: libc::rlimit = mem::zeroed();
        check(libc::getrlimit(libc::RLIMIT_NOFILE, &mut l))?;
        l.rlim_cur = most.min(l.rlim_max);
        check(libc::setrlimit(libc::RLIMIT_NOFILE, &l))?;
    }
    Ok(())
}

pub fn connect(path: &Path) -> io::Result<OwnedFd> {
    let addr = address(path)?;
    let fd = seqpacket()?;
    // SAFETY: addr is a valid sockaddr_un.
    check(unsafe {
        libc::connect(
            fd.as_raw_fd(),
            (&raw const addr).cast(),
            mem::size_of::<libc::sockaddr_un>() as _,
        )
    })?;
    Ok(fd)
}

/// A stream connection, as to a Wayland compositor.
pub fn connect_stream(path: &Path) -> io::Result<OwnedFd> {
    let addr = address(path)?;
    // SAFETY: plain syscall; the result is checked.
    let fd =
        check(unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) })?;
    // SAFETY: a new descriptor, ours.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: addr is a valid sockaddr_un.
    check(unsafe {
        libc::connect(
            fd.as_raw_fd(),
            (&raw const addr).cast(),
            mem::size_of::<libc::sockaddr_un>() as _,
        )
    })?;
    Ok(fd)
}

const fn cmsg_space(n: usize) -> usize {
    // CMSG_SPACE(n * sizeof(int)) on Linux: header and data, each aligned to size_t
    let align = mem::size_of::<usize>();
    let hdr = (mem::size_of::<libc::cmsghdr>() + align - 1) & !(align - 1);
    let data = (n * mem::size_of::<RawFd>() + align - 1) & !(align - 1);
    hdr + data
}

/// Sends one datagram with `fds` attached.
pub fn send(sock: &impl AsRawFd, data: &[u8], fds: &[RawFd]) -> io::Result<()> {
    send_with(sock, data, fds, 0)
}

/// As `send`, without waiting for whoever reads nothing: `WouldBlock` once there is no more room for
/// what they have not read.
pub fn send_now(sock: &impl AsRawFd, data: &[u8], fds: &[RawFd]) -> io::Result<()> {
    send_with(sock, data, fds, libc::MSG_DONTWAIT)
}

fn send_with(
    sock: &impl AsRawFd,
    data: &[u8],
    fds: &[RawFd],
    flags: libc::c_int,
) -> io::Result<()> {
    if fds.len() > MAX_FDS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "too many descriptors",
        ));
    }
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut _,
        iov_len: data.len(),
    };
    let mut control = [0u8; cmsg_space(MAX_FDS)];
    // SAFETY: msghdr is plain data; every pointer set below outlives the sendmsg call.
    let mut msg: libc::msghdr = unsafe { mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    if !fds.is_empty() {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = cmsg_space(fds.len()) as _;
        // SAFETY: the control buffer holds one header with room for fds.len() descriptors.
        unsafe {
            let c = libc::CMSG_FIRSTHDR(&msg);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(mem::size_of_val(fds) as u32) as _;
            std::ptr::copy_nonoverlapping(
                fds.as_ptr(),
                libc::CMSG_DATA(c).cast::<RawFd>(),
                fds.len(),
            );
        }
    }
    loop {
        // SAFETY: msg is fully initialized above.
        let n = unsafe { libc::sendmsg(sock.as_raw_fd(), &msg, libc::MSG_NOSIGNAL | flags) };
        if n >= 0 {
            return if n as usize == data.len() {
                Ok(())
            } else {
                Err(io::Error::new(io::ErrorKind::WriteZero, "short send"))
            };
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// Sends a request to the service and waits for the answer. Who has too many connections is answered
/// before they ask, and what they ask is not read: that much is no failure.
pub fn ask(
    sock: &impl AsRawFd,
    request: &[u8],
    max: usize,
    timeout: Option<Duration>,
) -> io::Result<Datagram> {
    use io::ErrorKind::{BrokenPipe, ConnectionReset};
    match send(sock, request, &[]) {
        Err(e) if !matches!(e.kind(), BrokenPipe | ConnectionReset) => return Err(e),
        _ => {}
    }
    match recv(sock, max, timeout) {
        // said once, before what is there to read
        Err(e) if e.kind() == ConnectionReset => recv(sock, max, timeout),
        r => r,
    }
}

/// One received datagram. Empty data and no descriptors: the peer hung up.
#[derive(Debug)]
pub struct Datagram {
    pub data: Vec<u8>,
    pub fds: Vec<OwnedFd>,
    /// The datagram or its control data did not fit: a protocol error (descriptors are closed).
    pub truncated: bool,
}

impl Datagram {
    pub fn hangup(&self) -> bool {
        self.data.is_empty() && self.fds.is_empty() && !self.truncated
    }
}

/// Waits until `sock` is readable; false on timeout.
pub fn readable(sock: &impl AsRawFd, timeout: Option<Duration>) -> io::Result<bool> {
    let ms = timeout.map_or(-1, |t| t.as_millis().min(i32::MAX as u128) as i32);
    let mut p = libc::pollfd {
        fd: sock.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: one valid pollfd.
        let r = unsafe { libc::poll(&mut p, 1, ms) };
        if r >= 0 {
            return Ok(r > 0);
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

/// Receives one datagram of at most `max` bytes, waiting up to `timeout` (None: forever).
pub fn recv(sock: &impl AsRawFd, max: usize, timeout: Option<Duration>) -> io::Result<Datagram> {
    let mut d = receive::<{ cmsg_space(MAX_FDS) }>(sock, max, timeout)?;
    if d.truncated {
        d.fds.clear();
    }
    Ok(d)
}

/// As `recv`, from somebody who has no descriptors to send: true if there were, and they are gone
/// (`Apart`). All are taken, since the kernel closes here too those there is no room for.
pub fn recv_plain(
    sock: &impl AsRawFd,
    max: usize,
    timeout: Option<Duration>,
) -> io::Result<(Datagram, bool)> {
    let mut d = receive::<{ cmsg_space(EVERY_FD) }>(sock, max, timeout)?;
    let fds = mem::take(&mut d.fds);
    let any = !fds.is_empty();
    if any {
        drop(Apart::new(fds));
    }
    Ok((d, any))
}

/// What somebody else made, or a socket they can put it in, which closes it with what was not read:
/// closed on a thread of its own. Closing can wait for whoever made it, for as long as they like (a TCP
/// socket that lingers, a file of their own FUSE filesystem).
pub struct Apart<T: Send + 'static>(Option<T>);

impl<T: Send + 'static> Apart<T> {
    pub fn new(what: T) -> Self {
        Apart(Some(what))
    }
}

impl<T: Send + 'static> std::ops::Deref for Apart<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // (there until it is dropped)
        self.0.as_ref().expect("kept")
    }
}

impl<T: AsRawFd + Send + 'static> AsRawFd for Apart<T> {
    fn as_raw_fd(&self) -> RawFd {
        (**self).as_raw_fd()
    }
}

impl<T: Send + 'static> Drop for Apart<T> {
    fn drop(&mut self) {
        let what = self.0.take();
        let _ = std::thread::Builder::new()
            .name("closing".into())
            .stack_size(64 << 10)
            .spawn(move || drop(what));
    }
}

/// A stream on which somebody who has only bytes to say answers (a compositor's IPC socket). What
/// they attach is taken and closed as in `recv_plain`: a plain read would close it here.
pub struct Answers(Apart<UnixStream>);

impl Answers {
    pub fn of(stream: UnixStream) -> Self {
        Answers(Apart::new(stream))
    }
}

impl io::Read for Answers {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let (n, fds, _) = take::<{ cmsg_space(EVERY_FD) }>(&*self.0, buf)?;
        if !fds.is_empty() {
            drop(Apart::new(fds));
        }
        Ok(n)
    }
}

fn receive<const CONTROL: usize>(
    sock: &impl AsRawFd,
    max: usize,
    timeout: Option<Duration>,
) -> io::Result<Datagram> {
    if !readable(sock, timeout)? {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "no reply"));
    }
    let mut data = vec![0u8; max];
    let (n, fds, truncated) = take::<CONTROL>(sock, &mut data)?;
    data.truncate(n);
    Ok(Datagram {
        data,
        fds,
        truncated,
    })
}

/// Reads into `data`: how much, the descriptors that came with it, and whether any of it did not fit.
fn take<const CONTROL: usize>(
    sock: &impl AsRawFd,
    data: &mut [u8],
) -> io::Result<(usize, Vec<OwnedFd>, bool)> {
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    let mut control = [0u8; CONTROL];
    // SAFETY: as in send.
    let mut msg: libc::msghdr = unsafe { mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = control.len() as _;
    let n = loop {
        // SAFETY: msg points at live buffers of the declared sizes.
        let n = unsafe { libc::recvmsg(sock.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC) };
        if n >= 0 {
            break n as usize;
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    };
    let mut fds = Vec::new();
    // SAFETY: the kernel filled msg_control; we only walk the headers it wrote.
    unsafe {
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let bytes = (*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                let p = libc::CMSG_DATA(c).cast::<RawFd>();
                for i in 0..bytes / mem::size_of::<RawFd>() {
                    fds.push(OwnedFd::from_raw_fd(p.add(i).read_unaligned()));
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
    }
    let truncated = msg.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0;
    Ok((n, fds, truncated))
}

/// udev's event stream (netlink, the group libudev's monitors read): one message per device event,
/// after udev has applied its rules. Only root may send to it; we read it as a hint to look again.
pub fn udev_monitor() -> io::Result<OwnedFd> {
    uevents(2)
}

/// The same events as the kernel sends them, before udev has seen them.
pub fn kernel_monitor() -> io::Result<OwnedFd> {
    uevents(1)
}

fn uevents(group: u32) -> io::Result<OwnedFd> {
    // SAFETY: plain socket creation; the result is checked.
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
            libc::NETLINK_KOBJECT_UEVENT,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just created, ours.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    // SAFETY: sockaddr_nl is plain data.
    let mut addr: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    addr.nl_family = libc::AF_NETLINK as _;
    addr.nl_groups = group;
    // SAFETY: a valid address of the right size.
    let r = unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&addr as *const libc::sockaddr_nl).cast(),
            std::mem::size_of::<libc::sockaddr_nl>() as _,
        )
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(fd)
}

/// Reads every pending message of a udev monitor; true if one is about an input device.
pub fn udev_input_events(fd: &OwnedFd) -> bool {
    pending(fd, |m| has(m, b"SUBSYSTEM=input"))
}

/// The same; true if one is about an input device, or a USB one: a half of a hub may come with nothing
/// on it.
pub fn udev_events(fd: &OwnedFd) -> bool {
    pending(fd, of_a_device)
}

/// Sleeps for `time`, or until a monitor tells that the card in a reader was taken out or changed.
pub fn sleep_or_card(monitor: Option<&OwnedFd>, time: std::time::Duration) {
    let Some(fd) = monitor else {
        std::thread::sleep(time);
        return;
    };
    let end = std::time::Instant::now() + time;
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return;
        }
        let mut p = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        unsafe { libc::poll(&mut p, 1, left.as_millis() as i32 + 1) };
        if p.revents != 0 && pending(fd, |m| has(m, b"DISK_MEDIA_CHANGE=1")) {
            return;
        }
    }
}

/// Reads every pending message of a udev monitor; true if one is `wanted`.
fn pending(fd: &OwnedFd, wanted: impl Fn(&[u8]) -> bool) -> bool {
    let mut any = false;
    let mut buf = vec![0u8; 8192];
    loop {
        // SAFETY: reading into our own buffer.
        let n = unsafe { libc::recv(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
        if n < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ENOBUFS) {
            any = true; // more came than we could keep: one of those may have been
            continue;
        }
        if n <= 0 {
            return any;
        }
        any |= wanted(&buf[..n as usize]);
    }
}

/// Whether a message of udev's has this property (`KEY=value`).
fn has(message: &[u8], property: &[u8]) -> bool {
    message.split(|b| *b == 0).any(|kv| kv == property)
}

/// Whether a message of udev's is about an input device or a USB one (not each of its interfaces).
fn of_a_device(m: &[u8]) -> bool {
    has(m, b"SUBSYSTEM=input") || has(m, b"SUBSYSTEM=usb") && has(m, b"DEVTYPE=usb_device")
}

/// Whether process `pid`'s program was replaced on disk by a different one since it started (an
/// upgrade: the kernel says ` (deleted)` after the path it ran, and what is at that path now is
/// not what it runs; a rebuild of the same program does not count). None when it cannot be read
/// (not ours, or gone).
pub fn program_replaced(proc_: &std::path::Path, pid: u32) -> Option<bool> {
    let exe = proc_.join(pid.to_string()).join("exe");
    let link = std::fs::read_link(&exe).ok()?;
    let link = link.to_string_lossy();
    let Some(path) = link.strip_suffix(" (deleted)") else {
        return Some(false);
    };
    Some(!same_bytes(&exe, std::path::Path::new(path)))
}

/// Whether two files hold the same bytes (false when either cannot be read).
fn same_bytes(a: &std::path::Path, b: &std::path::Path) -> bool {
    use std::io::Read;
    let (Ok(mut a), Ok(mut b)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    match (a.metadata(), b.metadata()) {
        (Ok(x), Ok(y)) if x.len() == y.len() => {}
        _ => return false,
    }
    let (mut x, mut y) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let n = match a.read(&mut x) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            return true;
        }
        if b.read_exact(&mut y[..n]).is_err() || x[..n] != y[..n] {
            return false;
        }
    }
}

/// A program that listens at `path` and accepts nobody, its queue full: until what is returned goes.
#[cfg(test)]
pub(crate) fn listens_to_nobody(path: &Path) -> Vec<OwnedFd> {
    let mut held = vec![listen_stream(path, 0o600).unwrap()];
    while let Ok(s) = connect_within(path, Duration::from_millis(100)) {
        held.push(s.into());
    }
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_half_of_a_hub_with_nothing_on_it_is_heard_too() {
        let of = |kvs: &[&str]| of_a_device(format!("libudev\0{}\0", kvs.join("\0")).as_bytes());
        assert!(of(&[
            "ACTION=add",
            "SUBSYSTEM=input",
            "DEVNAME=/dev/input/event3"
        ]));
        assert!(of(&["ACTION=add", "SUBSYSTEM=usb", "DEVTYPE=usb_device"]));
        assert!(!of(&[
            "ACTION=add",
            "SUBSYSTEM=usb",
            "DEVTYPE=usb_interface"
        ]));
        assert!(!of(&["ACTION=add", "SUBSYSTEM=block", "DEVTYPE=disk"]));
    }
}
