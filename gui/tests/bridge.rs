//! The bridge (`hyprseat-app --bridge`) as the interface runs it: requests in, answers out.

use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

/// What a bridge in `lang` answers to `request`, when the doctor reports `doctor`.
fn answer(lang: &str, doctor: &Value, request: &Value) -> Value {
    let dir = std::env::temp_dir().join(format!("hyprseat-bridge-{}-{lang}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("doctor.json"), doctor.to_string()).unwrap();
    let mut bridge = Command::new(env!("CARGO_BIN_EXE_hyprseat-app"))
        .args(["--bridge", "--lang", lang])
        .env("HYPRSEAT_FIXTURES", &dir)
        .env("HYPRSEAT_SOCKET", dir.join("nobody"))
        .env("XDG_STATE_HOME", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // it answers what was asked, then ends with its input
    writeln!(bridge.stdin.take().unwrap(), "{request}").unwrap();
    let answer = BufReader::new(bridge.stdout.take().unwrap())
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .find(|v| v["id"] == request["id"]);
    bridge.wait().unwrap();
    fs::remove_dir_all(&dir).unwrap();
    answer.expect("an answer")
}

#[test]
fn why_there_is_no_guard_is_said_in_the_users_language() {
    let why = "bpf is not among the kernel's security modules (lsm= on its command line)";
    let perche = "bpf non è tra i moduli di sicurezza del kernel (lsm= sulla sua riga di comando)";
    let report = |guard: &str| {
        json!({"checks": [
            {"id": "admin", "status": "ok", "detail": "elena"},
            {"id": "guard", "status": "warn", "detail": guard},
        ]})
    };
    let asked = json!({"id": 1, "op": "doctor"});
    assert_eq!(answer("it", &report(why), &asked)["doctor"], report(perche));
    assert_eq!(answer("en", &report(why), &asked)["doctor"], report(why));
    // what the catalog does not have stays as it was said
    let kernels = "Permission denied (os error 13)";
    let said = answer("it", &report(kernels), &asked);
    assert_eq!(said["doctor"], report(kernels));
}
