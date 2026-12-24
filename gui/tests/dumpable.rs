//! The bridge relays a stick's passphrase from the interface to the service. From the first one on it
//! is not dumpable: no core dump keeps it, and no other program of the user's reads it from the
//! process's memory (docs/design/security.md).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{chown, MetadataExt};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

#[test]
fn from_its_first_passphrase_on_the_bridge_is_not_dumpable() {
    let dir = std::env::temp_dir().join(format!("hyprseat-bridge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // nothing of this computer: no service, no session, no screens, no phones
    for f in ["sessions", "dpms"] {
        std::fs::write(dir.join(f).with_extension("json"), "null").unwrap();
    }
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_hyprseat-app"));
    bridge
        .arg("--bridge")
        .env("HYPRSEAT_SOCKET", dir.join("none.sock"))
        .env("HYPRSEAT_USBMUXD", dir.join("none.sock"))
        .env("HYPRSEAT_FIXTURES", &dir)
        .env("XDG_STATE_HOME", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // root's own entries in /proc are root's in any case: run as root, it is another uid's bridge
    // SAFETY: plain query.
    let mut user = unsafe { libc::getuid() };
    if user == 0 {
        user = 4242;
        chown(&dir, Some(user), Some(user)).unwrap();
        bridge.uid(user).gid(user);
    }
    let mut bridge = bridge
        .spawn()
        .expect("the bridge, where its user can run it");
    let mut to = bridge.stdin.take().unwrap();
    let mut from = BufReader::new(bridge.stdout.take().unwrap()).lines();
    let mut ask = |id: u32, rest: &str| {
        writeln!(to, "{{\"id\": {id}, {rest}}}").unwrap();
        // its own events come in between
        let answer = format!("\"id\":{id},");
        from.by_ref()
            .map(Result::unwrap)
            .find(|l| l.contains(&answer))
            .expect("an answer")
    };
    // A process that is not dumpable has its /proc entries made root's, its /proc/<pid> directory
    // excepted; where /proc hides what is not one's own (hidepid=), they are not to be seen.
    let environ = format!("/proc/{}/environ", bridge.id());
    let owner = || std::fs::metadata(&environ).map_or(0, |m| m.uid());

    ask(1, r#""op": "recent""#);
    let before = owner();
    let answer = ask(
        2,
        r#""op": "unlock", "device": "1-1", "passphrase": "synthetic""#,
    );
    let after = owner();
    drop(to);
    let ended = bridge.wait().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(answer.contains("\"ok\":false"), "no service: {answer}");
    assert_eq!(before, user, "until then it is the user's");
    assert_eq!(after, 0, "its /proc entries stayed its user's");
    assert!(ended.success());
}
