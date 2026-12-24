//! What holds a passphrase or a password is not dumpable: no core dump keeps it, and no other
//! program of the account reads it from the process's memory (docs/design/security.md). The
//! programs that run as root (hyprseatd, hyprseat-session) call the same `secret::undumpable` as
//! the command does here; its own test checks the flag itself.

use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn the_command_waiting_for_a_passphrase_is_not_dumpable() {
    // `unlock` reads the passphrase before it asks the service: none is needed for this
    let mut cli = Command::new(env!("CARGO_BIN_EXE_hyprseat"));
    cli.args(["--socket", "/nonexistent/hyprseat.sock", "unlock", "1-1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // root's own entries in /proc are root's in any case: run as root, it is another uid's command
    // SAFETY: plain query.
    if unsafe { libc::getuid() } == 0 {
        cli.uid(4242).gid(4242);
    }
    let mut cli = cli.spawn().expect("the command, where its user can run it");
    // A process that is not dumpable has its /proc entries made root's, its /proc/<pid> directory
    // excepted; where /proc hides what is not one's own (hidepid=), they are not to be seen.
    let environ = format!("/proc/{}/environ", cli.id());
    let deadline = Instant::now() + Duration::from_secs(5);
    let owner = loop {
        let uid = std::fs::metadata(&environ).map_or(0, |m| m.uid());
        if uid == 0 || Instant::now() > deadline {
            break uid;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // still waiting for the passphrase: an ended process's entries are root's too
    let early = cli.try_wait().unwrap();
    let mut stdin = cli.stdin.take().unwrap();
    let _ = stdin.write_all(b"synthetic, not a real passphrase\n");
    drop(stdin);
    let out = cli.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(early.is_none(), "it ended before reading: {stderr}");
    assert_eq!(owner, 0, "its /proc entries stayed its user's");
    // no service at that socket
    assert!(!out.status.success(), "{stderr}");
}
