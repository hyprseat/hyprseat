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
