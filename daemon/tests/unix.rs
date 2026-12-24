use hyprseatd::unix::*;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::Duration;

#[test]
fn datagrams_carry_descriptors_and_identity() {
    let (a, b) = seqpacket_pair().unwrap();
    let mut f = File::from(tempfile());
    f.write_all(b"hello").unwrap();
    send(&a, b"one", &[f.as_raw_fd()]).unwrap();
    let d = recv(&b, 64, Some(Duration::from_secs(1))).unwrap();
    assert_eq!(d.data, b"one");
    assert_eq!(d.fds.len(), 1);
    let mut g = File::from(d.fds.into_iter().next().unwrap());
    g.rewind().unwrap();
    let mut s = String::new();
    g.read_to_string(&mut s).unwrap();
    assert_eq!(s, "hello");

    let me = peer(&b).unwrap();
    assert_eq!(me.pid as u32, std::process::id());
}

#[test]
fn truncation_timeouts_and_hangups_are_reported() {
    let (a, b) = seqpacket_pair().unwrap();
    send(&a, &[7u8; 100], &[]).unwrap();
    let d = recv(&b, 10, None).unwrap();
    assert!(d.truncated);
    assert!(recv(&b, 10, Some(Duration::from_millis(50)))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::TimedOut));
    drop(a);
    assert!(recv(&b, 10, Some(Duration::from_secs(1))).unwrap().hangup());
}

#[test]
fn too_many_descriptors_are_refused() {
    let (a, _b) = seqpacket_pair().unwrap();
    let fds = vec![a.as_raw_fd(); MAX_FDS + 1];
    assert!(send(&a, b"x", &fds).is_err());
}

#[test]
fn listen_connect_accept() {
    let dir = std::env::temp_dir().join(format!("hyprseat-unix-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s");
    let l = listen(&path, 0o600).unwrap();
    let c = connect(&path).unwrap();
    let s = accept(&l).unwrap();
    send(&c, b"hi", &[]).unwrap();
    assert_eq!(
        recv(&s, 8, Some(Duration::from_secs(1))).unwrap().data,
        b"hi"
    );
    assert_eq!(peer(&s).unwrap().uid, peer(&c).unwrap().uid);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// As the service does with who has too many connections: one answer to whatever they ask, which is
/// left unread. When it hangs up, before or after they have asked, they read that answer all the same.
#[test]
fn who_is_answered_before_they_ask_reads_the_answer() {
    let second = Some(Duration::from_secs(1));
    let (us, them) = seqpacket_pair().unwrap();
    send(&us, b"no", &[]).unwrap();
    drop(us);
    assert_eq!(ask(&them, b"status", 64, second).unwrap().data, b"no");

    for round in 0..200 {
        let (us, them) = seqpacket_pair().unwrap();
        let service = std::thread::spawn(move || {
            assert!(readable(&us, second).unwrap());
            send(&us, b"no", &[]).unwrap();
        });
        let said = ask(&them, b"status", 64, second);
        assert_eq!(said.unwrap().data, b"no", "round {round}");
        service.join().unwrap();
    }

    // one that says nothing has hung up, and one that is slow is not waited for
    let (us, them) = seqpacket_pair().unwrap();
    drop(us);
    assert!(ask(&them, b"status", 64, second).unwrap().hangup());
    let (_us, them) = seqpacket_pair().unwrap();
    let e = ask(&them, b"status", 64, Some(Duration::from_millis(50))).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
}

/// Whoever listens there may never accept: the kernel makes who connects wait, for ever.
#[test]
fn a_program_that_never_accepts_is_not_waited_for() {
    let dir = std::env::temp_dir().join(format!("hyprseat-unix-full-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s");
    let _l = listen_stream(&path, 0o600).unwrap();
    let since = std::time::Instant::now();
    let mut waiting = Vec::new();
    let e = loop {
        match connect_within(&path, Duration::from_millis(200)) {
            Ok(s) => waiting.push(s),
            Err(e) => break e,
        }
        assert!(waiting.len() < 5000);
    };
    assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock, "{e}");
    assert!(since.elapsed() < Duration::from_secs(5));
    std::fs::remove_dir_all(&dir).unwrap();
}

fn tempfile() -> OwnedFd {
    let fd = unsafe { libc_memfd(c"t".as_ptr(), 0) };
    assert!(fd >= 0);
    unsafe { OwnedFd::from_raw_fd(fd) }
}

extern "C" {
    #[link_name = "memfd_create"]
    fn libc_memfd(name: *const std::ffi::c_char, flags: u32) -> i32;
}
