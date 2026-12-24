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

/// Whoever it is connects only to see that somebody listens: what they send would have to be closed.
#[test]
fn who_is_only_knocked_at_can_send_nothing_back() {
    let dir = std::env::temp_dir().join(format!("hyprseat-unix-knock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s");
    let kind = |r: std::io::Result<_>| r.map(drop).unwrap_err().kind();
    let second = Duration::from_secs(1);
    assert_eq!(kind(knock(&path, second)), std::io::ErrorKind::NotFound);
    let l = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let ours = knock(&path, second).unwrap();
    let (mut theirs, _) = l.accept().unwrap();
    let sent = theirs.write(b"hello").unwrap_err();
    assert_eq!(sent.kind(), std::io::ErrorKind::BrokenPipe);
    drop(ours);
    // it ended, and its socket is still there (a program another test is starting has a copy of `l`
    // until it runs)
    drop(l);
    let since = std::time::Instant::now();
    while knock(&path, second).is_ok() && since.elapsed() < second {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        kind(knock(&path, second)),
        std::io::ErrorKind::ConnectionRefused
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_is_started_hears_that_it_must_end() {
    // as the daemon's threads are
    // SAFETY: this test's own thread, which ends with it.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
    let blocked = |hears: bool| {
        let mut c = std::process::Command::new("grep");
        c.args(["SigBlk", "/proc/self/status"]);
        if hears {
            hears_signals(&mut c);
        }
        let out = c.output().unwrap().stdout;
        let mask = String::from_utf8(out).unwrap();
        u64::from_str_radix(mask.trim_start_matches("SigBlk:").trim(), 16).unwrap()
    };
    assert_eq!(blocked(true), 0);
    assert_ne!(
        blocked(false),
        0,
        "nothing to see to: not what this test thinks"
    );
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
