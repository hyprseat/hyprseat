use hyprseatd::channels::*;
use hyprseatd::unix;
use std::os::fd::{AsRawFd, OwnedFd};
use std::thread;
use std::time::Duration;

fn aqsv(kind: u16, seq: u32, status: i32) -> Vec<u8> {
    aqsv_device(kind, seq, 0, status)
}

fn aqsv_device(kind: u16, seq: u32, device: u32, status: i32) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend(Supervisor::MAGIC.to_le_bytes());
    m.extend(Supervisor::VERSION.to_le_bytes());
    m.extend(kind.to_le_bytes());
    m.extend(seq.to_le_bytes());
    m.extend(device.to_le_bytes());
    m.extend(status.to_le_bytes());
    m
}

#[test]
fn hello_says_what_the_compositor_understands() {
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let s = Supervisor::new(ours);
    // an older compositor: nothing beyond the base protocol
    unix::send(&theirs, &aqsv(Supervisor::HELLO, 0, 0), &[]).unwrap();
    assert_eq!(s.hello(Duration::from_secs(1)).unwrap(), 0);
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let s = Supervisor::new(ours);
    let hello = aqsv_device(Supervisor::HELLO, 0, Supervisor::FEATURE_DRM_SLOTS, 0);
    unix::send(&theirs, &hello, &[]).unwrap();
    assert_eq!(
        s.hello(Duration::from_secs(1)).unwrap(),
        Supervisor::FEATURE_DRM_SLOTS
    );
}

/// A compositor that says HELLO, then answers each request with `reply(type, fd attached)`.
fn fake_compositor(
    sock: OwnedFd,
    reply: fn(u16, bool) -> i32,
) -> thread::JoinHandle<Vec<(u16, u32, bool)>> {
    thread::spawn(move || {
        unix::send(&sock, &aqsv(Supervisor::HELLO, 0, 0), &[]).unwrap();
        let mut seen = Vec::new();
        loop {
            let d = unix::recv(&sock, 64, Some(Duration::from_secs(5))).unwrap();
            if d.hangup() {
                return seen;
            }
            let kind = u16::from_le_bytes([d.data[6], d.data[7]]);
            let seq = u32::from_le_bytes(d.data[8..12].try_into().unwrap());
            let device = u32::from_le_bytes(d.data[12..16].try_into().unwrap());
            seen.push((kind, device, !d.fds.is_empty()));
            unix::send(
                &sock,
                &aqsv(Supervisor::ACK, seq, reply(kind, !d.fds.is_empty())),
                &[],
            )
            .unwrap();
        }
    })
}

#[test]
fn supervisor_handshake_requests_and_errors() {
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let peer = fake_compositor(theirs, |kind, fd| {
        if kind == Supervisor::INPUT_ADD && !fd {
            -libc_eproto()
        } else {
            0
        }
    });
    let mut s = Supervisor::new(ours);
    s.hello(Duration::from_secs(5)).unwrap();
    let (x, _y) = unix::seqpacket_pair().unwrap();
    s.request(Supervisor::DRM_DEVICE, Some(&x), 0).unwrap();
    s.request(Supervisor::INPUT_ADD, Some(&x), 7).unwrap();
    let e = s.request(Supervisor::INPUT_ADD, None, 8).unwrap_err();
    assert_eq!(e.raw_os_error(), Some(libc_eproto()));
    s.request(Supervisor::INPUT_REMOVE, None, 7).unwrap();
    drop(s);
    assert_eq!(
        peer.join().unwrap(),
        [
            (Supervisor::DRM_DEVICE, 0, true),
            (Supervisor::INPUT_ADD, 7, true),
            (Supervisor::INPUT_ADD, 8, false),
            (Supervisor::INPUT_REMOVE, 7, false)
        ]
    );
}

#[test]
fn supervisor_refuses_garbage_and_notices_a_dead_compositor() {
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    unix::send(&theirs, b"not a message", &[]).unwrap();
    let s = Supervisor::new(ours);
    assert!(s.hello(Duration::from_secs(1)).is_err());
    drop(theirs);
    assert_eq!(
        s.hello(Duration::from_secs(1)).unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );

    // a reply with a descriptor attached is not a reply
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    unix::send(
        &theirs,
        &aqsv(Supervisor::HELLO, 0, 0),
        &[theirs.as_raw_fd()],
    )
    .unwrap();
    assert!(Supervisor::new(ours).hello(Duration::from_secs(1)).is_err());
}

/// (type, seq, device) of the next request.
fn asked(peer: &OwnedFd) -> (u16, u32, u32) {
    let d = unix::recv(peer, 64, Some(Duration::from_secs(5))).unwrap();
    let u32_at = |i: usize| u32::from_le_bytes(d.data[i..i + 4].try_into().unwrap());
    (
        u16::from_le_bytes([d.data[6], d.data[7]]),
        u32_at(8),
        u32_at(12),
    )
}

fn say(peer: &OwnedFd, seq: u32, status: i32) {
    unix::send(peer, &aqsv(Supervisor::ACK, seq, status), &[]).unwrap();
}

#[test]
fn a_compositor_that_was_busy_goes_on() {
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let mut s = Supervisor::new(ours);
    s.patience = Duration::from_millis(100);
    let late = |e: std::io::Error| assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{e}");
    late(s.request(Supervisor::INPUT_ADD, None, 7).unwrap_err());
    late(s.request(Supervisor::RESUMED, None, 0).unwrap_err());
    assert!(s.busy() && !s.hung_up());
    let (_, add, _) = asked(&theirs);
    let (_, resumed, _) = asked(&theirs);
    // it answers what it was asked first, while nobody asks
    say(&theirs, add, 0);
    let (what, answer) = s.heard().unwrap().unwrap();
    assert_eq!((what.kind, what.device), (Supervisor::INPUT_ADD, 7));
    answer.unwrap();
    // and the rest once it is asked something else: each its own answer
    say(&theirs, resumed, -libc_eproto());
    let peer = thread::spawn(move || {
        let (kind, seq, device) = asked(&theirs);
        assert_eq!((kind, device), (Supervisor::INPUT_REMOVE, 7));
        say(&theirs, seq, 0);
        theirs
    });
    s.patience = Duration::from_secs(50);
    s.request(Supervisor::INPUT_REMOVE, None, 7).unwrap();
    assert!(!s.busy());
    let theirs = peer.join().unwrap();
    let (what, answer) = s.overheard().unwrap();
    assert_eq!(what.kind, Supervisor::RESUMED);
    assert_eq!(answer.unwrap_err().raw_os_error(), Some(libc_eproto()));
    assert!(s.overheard().is_none());
    // what nobody asked is no answer, and a channel closed is not one either
    say(&theirs, resumed, 0);
    assert!(s.heard().is_err());
    drop(theirs);
    assert!(s.heard().is_err() && s.hung_up());
}

#[test]
fn once_late_a_compositor_is_not_waited_for_as_long() {
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let mut s = Supervisor::new(ours);
    s.patience = Duration::from_millis(500);
    let since = std::time::Instant::now();
    for device in 0..6 {
        s.request(Supervisor::INPUT_REMOVE, None, device)
            .unwrap_err();
    }
    let waited = since.elapsed();
    assert!(waited > Duration::from_millis(700), "{waited:?}");
    assert!(waited < Duration::from_millis(1500), "{waited:?}");
    drop(theirs);
}

#[test]
fn the_daemon_that_takes_over_hears_answers_to_the_one_before() {
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let mut before = Supervisor::new(ours.try_clone().unwrap());
    before.patience = Duration::from_millis(50);
    before.request(Supervisor::RESUMED, None, 0).unwrap_err();
    drop(before);
    let mut s = Supervisor::taken_over(ours);
    let (_, old, _) = asked(&theirs);
    say(&theirs, old, 0);
    assert!(s.heard().unwrap().is_none());
    // its own requests are not taken for that one's
    let peer = thread::spawn(move || {
        say(&theirs, old, -libc_eproto());
        let (_, seq, _) = asked(&theirs);
        assert_ne!(seq, old);
        say(&theirs, seq, 0);
        theirs
    });
    s.request(Supervisor::RESUMED, None, 0).unwrap();
    // but not for ever
    let theirs = peer.join().unwrap();
    let n = (0..100)
        .take_while(|_| {
            say(&theirs, old, 0);
            s.heard().is_ok()
        })
        .count();
    assert!(n < 70, "{n} answers to nothing");
}

/// A descriptor whose close waits: a TCP socket with something its peer (the other one, to be kept)
/// never reads, set to linger for an hour.
fn trap() -> (std::net::TcpStream, std::net::TcpStream) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let trap = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (peer, _) = listener.accept().unwrap();
    trap.set_nonblocking(true).unwrap();
    while std::io::Write::write(&mut &trap, &[0; 1 << 16]).is_ok() {}
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 3600,
    };
    // SAFETY: setsockopt from a live value of its size.
    let r = unsafe {
        libc::setsockopt(
            trap.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&raw const linger).cast(),
            std::mem::size_of_val(&linger) as _,
        )
    };
    assert_eq!(r, 0);
    (trap, peer)
}

/// Sends `message` with a trap, the only descriptor there is of it from then on. Its peer.
fn send_trap(to: &impl AsRawFd, message: &[u8]) -> std::net::TcpStream {
    let (trap, peer) = trap();
    unix::send(to, message, &[trap.as_raw_fd()]).unwrap();
    peer
}

/// What `f` returns, if it does within a few seconds.
fn soon<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, heard) = std::sync::mpsc::channel();
    thread::spawn(move || done.send(f()));
    heard.recv_timeout(Duration::from_secs(5)).ok()
}

#[test]
fn a_descriptor_that_does_not_close_keeps_nobody_waiting() {
    let hello = aqsv(Supervisor::HELLO, 0, 0);
    // it comes with a message as it should be, or with one there is no room for
    for more in [0, 45] {
        let (ours, theirs) = unix::seqpacket_pair().unwrap();
        let _peer = send_trap(&theirs, &[&hello[..], &vec![0; more][..]].concat());
        let refused = soon(move || {
            let s = Supervisor::new(ours);
            s.hello(Duration::from_secs(1)).is_err()
        });
        assert_eq!(refused, Some(true), "still closing what came with it");
    }
    // nobody reads what it comes with: the channel closes it
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let s = Supervisor::new(ours);
    let _peer = send_trap(&theirs, &hello);
    assert_eq!(soon(move || drop(s)), Some(()), "still closing the channel");
    // a compositor's IPC socket: it comes with the answer, or after what was read of it
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let mut answers = unix::Answers::of(ours);
    let _peer = send_trap(&theirs, b"ok");
    let _another = send_trap(&theirs, b"more");
    let read = soon(move || {
        let mut out = [0; 2];
        std::io::Read::read_exact(&mut answers, &mut out).unwrap();
        out
    });
    assert_eq!(
        read.as_ref(),
        Some(b"ok"),
        "still closing what came with it"
    );
}

#[test]
fn a_compositor_that_reads_nothing_keeps_nobody_waiting() {
    let (ours, _theirs) = unix::seqpacket_pair().unwrap();
    // more than there is room for: a user's programs may stop their compositor
    let late = soon(move || {
        let mut s = Supervisor::new(ours);
        s.patience = Duration::from_millis(10);
        assert!(!s.busy());
        (0..1000).all(|n| {
            let e = s.request(Supervisor::INPUT_REMOVE, None, n).unwrap_err();
            e.kind() == std::io::ErrorKind::TimedOut && s.busy()
        })
    });
    assert_eq!(late, Some(true), "a request does not come back");
}

fn hsag(kind: u32) -> Vec<u8> {
    hsag_card(kind, 0)
}

fn hsag_card(kind: u32, card: u64) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend(Agent::MAGIC.to_ne_bytes());
    m.extend(kind.to_ne_bytes());
    m.extend(card.to_ne_bytes());
    m
}

#[test]
fn agent_events() {
    let (ours, theirs) = unix::seqpacket_pair().unwrap();
    let a = Agent::new(ours);
    a.request().unwrap();
    let d = unix::recv(&theirs, 16, Some(Duration::from_secs(1))).unwrap();
    assert_eq!(d.data, hsag(Agent::REQUEST));

    assert!(a.next(Some(Duration::from_millis(20))).unwrap().is_none());
    let (lease, _keep) = unix::seqpacket_pair().unwrap();
    // each names its card
    let card = (226 << 8) | 1;
    let granted = hsag_card(Agent::GRANTED, card);
    unix::send(&theirs, &granted, &[lease.as_raw_fd()]).unwrap();
    assert!(matches!(
        a.next(None).unwrap(),
        Some(AgentEvent::Granted(c, _)) if c == card
    ));
    unix::send(&theirs, &hsag_card(Agent::FINISHED, card), &[]).unwrap();
    assert!(matches!(a.next(None).unwrap(), Some(AgentEvent::Finished(c)) if c == card));
    unix::send(&theirs, &hsag_card(Agent::DENIED, 7), &[]).unwrap();
    assert!(matches!(a.next(None).unwrap(), Some(AgentEvent::Denied(7))));

    // GRANTED without a lease, FINISHED with a descriptor, garbage: protocol errors
    unix::send(&theirs, &hsag(Agent::GRANTED), &[]).unwrap();
    assert!(a.next(None).is_err());
    unix::send(&theirs, &hsag(Agent::FINISHED), &[lease.as_raw_fd()]).unwrap();
    assert!(a.next(None).is_err());
    unix::send(&theirs, b"12345678", &[]).unwrap();
    assert!(a.next(None).is_err());
    // the old 8-byte message
    unix::send(&theirs, &hsag(Agent::FINISHED)[..8], &[]).unwrap();
    assert!(a.next(None).is_err());

    drop(theirs);
    assert_eq!(
        a.next(None).unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
}

fn libc_eproto() -> i32 {
    71
}
