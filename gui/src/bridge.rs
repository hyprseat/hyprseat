//! `hyprseat-app --bridge`: what the Quickshell interface (`quickshell/hyprseat`) talks to, as JSON lines on stdin
//! and stdout. Nothing here is privileged: it is the caller's way to hyprseatd and to what of their
//! own session QML does not read by itself.
//!
//! In, one request per line: an op of the API without `v` (`{"id": 3, "op": "start", "seat": "tv",
//! ...}`), or one of the bridge's own (`strings`, `doctor`, `accounts`, `recent`, `forget`, `phones`
//! (see `apple`), `lend`, `reclaim`, `lock`, `sign-out`, `tray` with `on`: the icon in the bar's
//! tray, or not, and `look` with `on`: the interface is on show, or not). Each is answered, in the
//! order they finish,
//! by a line with its `id`: the API's answer (`{"id": 3, "ok": true, ...}`), its refusal's message in the user's
//! language (`error.message`; as the service said it in `error.raw`).
//!
//! Out, besides the answers, `{"event": <kind>, "data": <answer>}` whenever it changes: each kind of
//! the API's `watch` with the answer of its op (`seats` with `status`'s, ...; `layouts` with none:
//! the interface asks `layout` of the seat it shows), `sessions` (logind:
//! who is signed in where, since when, locked or not), `dpms` (each connector: on or off; while the
//! interface is on show), and
//! `service` (`{"up": bool}`: the service went away or came back; on coming back every kind is
//! sent again), `tray` (`{"do": "panel", "x", "y"}`, `"window"` or `"settings"`: what the icon
//! was asked), and `phones` (`{"phones": [...]}`, as the op: when usbmuxd says one came, went or
//! was trusted). Seats that stop are remembered for `recent` (`$XDG_STATE_HOME/hyprseat`).

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use hyprseatd::api::{self, Op, Request, Response};
use hyprseatd::{desktop, i18n, secret, unix};
use serde_json::{json, Value};

use crate::{apple, recent, sessions, tray};

/// The lines out, for what speaks of itself (the icon).
static OUT: std::sync::OnceLock<Out> = std::sync::OnceLock::new();

fn socket() -> PathBuf {
    std::env::var_os("HYPRSEAT_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| api::SOCKET.into())
}

/// The lines out: one writer at a time, each line whole.
#[derive(Clone)]
struct Out(Arc<Mutex<std::io::Stdout>>);

impl Out {
    fn line(&self, v: &Value) {
        let mut o = self.0.lock().unwrap();
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    }
}

/// One request to the service on a connection of its own; the answer even when it is a refusal.
pub(crate) fn ask(op: Op, wait: Duration) -> Result<Response, String> {
    let sock =
        unix::connect(&socket()).map_err(|_| "Hyprseat's service is not running".to_string())?;
    ask_on(&sock, op, wait)
}

fn ask_on(sock: &OwnedFd, op: Op, wait: Duration) -> Result<Response, String> {
    let req = serde_json::to_vec(&Request {
        v: api::VERSION,
        op,
    })
    .map_err(|e| e.to_string())?;
    let d = unix::ask(sock, &req, api::MAX_MESSAGE, Some(wait)).map_err(|e| e.to_string())?;
    if d.hangup() {
        return Err("Hyprseat's service hung up".into());
    }
    serde_json::from_slice(&d.data).map_err(|e| e.to_string())
}

/// An answer as the interface gets it: the refusal's message translated, the original kept; what
/// could not be done translated too.
fn answer(id: &Value, r: Result<Value, String>) -> Value {
    let mut v = match r {
        Ok(v) => v,
        Err(m) => json!({"ok": false, "error": {"kind": "failed", "message": m}}),
    };
    if let Some(e) = v.get_mut("error").and_then(Value::as_object_mut) {
        if let Some(m) = e.get("message").and_then(Value::as_str).map(String::from) {
            e.insert("raw".into(), json!(m));
            e.insert("message".into(), json!(i18n::service(&m)));
        }
    }
    // what of a setup could not be done
    if let Some(list) = v.get_mut("problems").and_then(Value::as_array_mut) {
        for p in list {
            *p = json!(i18n::service(p.as_str().unwrap_or_default()));
        }
    }
    if let Some(o) = v.as_object_mut() {
        o.insert("id".into(), id.clone());
    }
    v
}

fn ok(extra: Value) -> Value {
    let mut v = json!({"ok": true});
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    v
}

/// The op that answers each kind of event.
fn op_of(kind: &str) -> Option<Op> {
    Some(match kind {
        "seats" => Op::Status,
        "devices" => Op::Devices,
        "outputs" => Op::Outputs,
        "media" => Op::Media,
        "audio" => Op::Audio {
            output: None,
            to: None,
        },
        "policy" => Op::Policy,
        "setups" => Op::Setups,
        "notices" => Op::Notices,
        "settings" => Op::Settings {
            transition: None,
            notices: None,
            countdown: None,
            hue: None,
            terminal: None,
        },
        _ => return None,
    })
}

/// Sends `kind`'s answer as an event; a refusal (audio, for someone not an admin) as null. Kinds
/// whose op asks of one thing (`layouts`: of a seat) are sent with no data: what shows one asks.
fn send_event(out: &Out, kind: &str, last_seats: &Mutex<Option<Vec<api::SeatStatus>>>) {
    if kind == "layouts" {
        out.line(&json!({"event": kind, "data": null}));
        return;
    }
    let Some(op) = op_of(kind) else { return };
    let Ok(r) = ask(op, Duration::from_secs(10)) else {
        return;
    };
    if kind == "seats" {
        if let Some(now) = &r.seats {
            seats_changed(&mut last_seats.lock().unwrap(), now);
        }
    }
    let data = if r.ok {
        let mut r = r;
        for n in r.notices.iter_mut().flatten() {
            n.reason = n.reason.take().map(|m| i18n::service(&m));
        }
        let mut v = serde_json::to_value(&r).unwrap_or(Value::Null);
        if let Some(o) = v.as_object_mut() {
            o.remove("ok");
        }
        if let Some(seats) = v.get_mut("seats").and_then(Value::as_array_mut) {
            let fixed = fixture("started");
            for s in seats {
                let at = match &fixed {
                    Some(f) => s
                        .get("seat")
                        .and_then(|n| f.get(n.as_str()?))
                        .and_then(Value::as_u64),
                    None => s.get("pid").and_then(Value::as_u64).and_then(started),
                };
                if let (Some(o), Some(at)) = (s.as_object_mut(), at) {
                    o.insert("started".into(), json!(at));
                }
            }
        }
        v
    } else {
        Value::Null
    };
    out.line(&json!({"event": kind, "data": data}));
}

/// The seats this bridge asked the service to stop: when they go, the list says who stopped them.
static STOPPED_HERE: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Seats gone since the last look are remembered (`recent`); seats running are not, nor those
/// the service showed hidden (someone else's: nothing of them to start again).
fn seats_changed(last: &mut Option<Vec<api::SeatStatus>>, now: &[api::SeatStatus]) {
    if let Some(before) = last.as_ref() {
        for s in before
            .iter()
            .filter(|s| !s.hidden && !now.iter().any(|n| n.seat == s.seat))
        {
            let mut here = STOPPED_HERE.lock().unwrap();
            let by_me = here.contains(&s.seat);
            here.retain(|x| *x != s.seat);
            recent::remember(s, by_me);
        }
    }
    for s in now {
        if last
            .as_ref()
            .is_none_or(|b| !b.iter().any(|x| x.seat == s.seat))
        {
            recent::forget(&s.seat);
        }
    }
    *last = Some(now.to_vec());
}

/// A connection the service sends its events on. Err: why it does not, if that is what it says; None
/// when it does not answer.
fn watching() -> Result<OwnedFd, Option<String>> {
    let sock = unix::connect(&socket()).map_err(|_| None)?;
    let r = ask_on(&sock, Op::Watch, Duration::from_secs(10)).map_err(|_| None)?;
    if r.ok {
        Ok(sock)
    } else {
        Err(r.error.map(|e| e.message))
    }
}

/// The watch connection: every kind once when the service is there, then each that changes;
/// `service` when it goes and comes back, or refuses for another reason.
fn watch(out: Out) {
    let last_seats = Arc::new(Mutex::new(None));
    // why it is down, as last said
    let mut down: Option<Option<String>> = None;
    loop {
        let sock = match watching() {
            Ok(sock) => sock,
            Err(why) => {
                if down.as_ref() != Some(&why) {
                    let said = why.as_deref().map(i18n::service);
                    out.line(&json!({"event": "service", "data": {"up": false, "why": said}}));
                    down = Some(why);
                }
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let hello = ask(Op::Hello, Duration::from_secs(10)).ok();
        out.line(&json!({"event": "service", "data": {
            "up": true,
            "daemon": hello.as_ref().and_then(|h| h.daemon.clone()),
            "version": hello.as_ref().and_then(|h| h.version),
            "provider": hello.as_ref().and_then(|h| h.provider),
            "login_screen": hello.as_ref().and_then(|h| h.login_screen),
            "login_screen_problem": hello.as_ref().and_then(|h| h.login_screen_problem.clone()),
        }}));
        down = None;
        for kind in api::EVENTS {
            send_event(&out, kind, &last_seats);
        }
        loop {
            let Ok(d) = unix::recv(&sock, api::MAX_MESSAGE, None) else {
                break;
            };
            if d.hangup() {
                break;
            }
            if let Ok(e) = serde_json::from_slice::<api::Event>(&d.data) {
                send_event(&out, &e.event, &last_seats);
            }
        }
    }
}

/// For looking at the interface without this computer's sessions, screens or accounts
/// (tests/ui/shot.sh): `$HYPRSEAT_FIXTURES/<name>.json` stands for what `name` would read.
fn fixture(name: &str) -> Option<Value> {
    let dir = std::env::var_os("HYPRSEAT_FIXTURES")?;
    let text = std::fs::read_to_string(PathBuf::from(dir).join(format!("{name}.json"))).ok()?;
    serde_json::from_str(&text).ok()
}

/// When a process started (seconds since the epoch): its start in clock ticks after boot
/// (`/proc/<pid>/stat`, field 22; USER_HZ is 100 on Linux) after the boot time (`/proc/stat`).
fn started(pid: u64) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // the command, in parentheses, may hold spaces: fields count from after its last ')'
    let ticks: u64 = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()?;
    let boot: u64 = std::fs::read_to_string("/proc/stat")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    Some(boot + ticks / 100)
}

/// Each connector's power: `{"HDMI-A-1": "On"}`.
fn dpms() -> Value {
    if let Some(f) = fixture("dpms") {
        return f;
    }
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((_, connector)) = name.split_once('-') else {
            continue;
        };
        if let Ok(v) = std::fs::read_to_string(e.path().join("dpms")) {
            out.insert(connector.to_string(), json!(v.trim()));
        }
    }
    json!(out)
}

/// What is not told when it changes is looked at this often.
const LOOK: Duration = Duration::from_secs(2);

/// Whether the interface is on show (`look`).
static ON_SHOW: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Sends `now` as an event, if it is not what was sent last.
fn news(out: &Out, kind: &str, last: &mut Value, now: Value) {
    if now != *last {
        out.line(&json!({"event": kind, "data": now}));
        *last = now;
    }
}

/// The sessions, as logind tells of them.
fn sessions(out: Out) {
    let mut last = Value::Null;
    while let Some(f) = fixture("sessions") {
        news(&out, "sessions", &mut last, f);
        std::thread::sleep(LOOK);
    }
    let last = std::cell::RefCell::new(last);
    sessions::follow(move |now| news(&out, "sessions", &mut last.borrow_mut(), now))
}

/// The screens' power: the kernel does not tell when it changes, so it is looked at, while
/// something shows it.
fn power(out: Out) {
    let (on, changed) = &ON_SHOW;
    let mut last = Value::Null;
    loop {
        drop(changed.wait_while(on.lock().unwrap(), |on| !*on).unwrap());
        news(&out, "dpms", &mut last, dpms());
        drop(changed.wait_timeout_while(on.lock().unwrap(), LOOK, |on| *on));
    }
}

/// The people who could sit at a seat: local accounts (uid 1000 and up, a login shell), with
/// their full name and when they last signed in (lastlog2), seconds since the epoch.
fn accounts() -> Value {
    if let Some(f) = fixture("accounts") {
        return f;
    }
    let shells: Vec<String> = std::fs::read_to_string("/etc/shells")
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with('/'))
        .map(String::from)
        .collect();
    let passwd = Command::new("getent")
        .arg("passwd")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let last = last_logins();
    let mut out = Vec::new();
    for l in passwd.lines() {
        let f: Vec<&str> = l.split(':').collect();
        let [name, _, uid, _, gecos, home, shell] = f[..] else {
            continue;
        };
        let Ok(uid) = uid.parse::<u32>() else {
            continue;
        };
        if !(1000..60000).contains(&uid) || !shells.iter().any(|s| s == shell) {
            continue;
        }
        out.push(json!({
            "name": name,
            "uid": uid,
            "full_name": gecos.split(',').next().unwrap_or(""),
            "home": home,
            "last_login": last.get(name),
        }));
    }
    Value::Array(out)
}

/// `lastlog2`'s last sign-in of each user, seconds since the epoch.
fn last_logins() -> BTreeMap<String, u64> {
    let Ok(o) = Command::new("lastlog2").output() else {
        return BTreeMap::new();
    };
    let text = String::from_utf8_lossy(&o.stdout);
    parse_lastlog(&text, |dates| {
        // one `date` for all of them: a date a line
        let out = Command::new("date")
            .args(["+%s", "-f", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                if let Some(mut i) = c.stdin.take() {
                    let _ = i.write_all(dates.join("\n").as_bytes());
                }
                c.wait_with_output()
            })
            .ok()?;
        Some(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|t| t.trim().parse().ok())
                .collect(),
        )
    })
}

/// `lastlog2`'s table: the date is in the "Latest" column; `to_unix` turns the dates into times.
fn parse_lastlog(
    text: &str,
    to_unix: impl FnOnce(&[String]) -> Option<Vec<Option<u64>>>,
) -> BTreeMap<String, u64> {
    let mut lines = text.lines();
    let Some(col) = lines.next().and_then(|h| h.find("Latest")) else {
        return BTreeMap::new();
    };
    let (mut names, mut dates) = (Vec::new(), Vec::new());
    for l in lines {
        let Some(name) = l.split_whitespace().next() else {
            continue;
        };
        let date = l.get(col..).unwrap_or("").trim();
        if date.is_empty() || date.starts_with("**") {
            continue;
        }
        names.push(name.to_string());
        dates.push(date.to_string());
    }
    if dates.is_empty() {
        return BTreeMap::new();
    }
    let times = to_unix(&dates).unwrap_or_default();
    names
        .into_iter()
        .zip(times)
        .filter_map(|(n, t)| Some((n, t?)))
        .collect()
}

/// `hyprseat doctor --json`, next to us or on the PATH.
fn doctor() -> Result<Value, String> {
    if let Some(f) = fixture("doctor") {
        return Ok(f);
    }
    let next = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hyprseat")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("hyprseat"));
    let o = Command::new(next)
        .args(["doctor", "--json"])
        .output()
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&o.stdout).map_err(|e| format!("doctor: {e}"))
}

/// The doctor's report with what the service says in it, why there is no guard, in the user's
/// language. The rest are names and numbers, which the interface puts into words itself.
fn in_words(mut report: Value) -> Value {
    let checks = report.get_mut("checks").and_then(Value::as_array_mut);
    for c in checks.into_iter().flatten().filter(|c| c["id"] == "guard") {
        if let Some(why) = c["detail"].as_str().map(i18n::service) {
            c["detail"] = json!(why);
        }
    }
    report
}

/// One request: the bridge's own, or the service's.
fn handle(req: Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(op) = req.get("op").and_then(Value::as_str).map(String::from) else {
        return answer(&id, Err("a request needs an op".into()));
    };
    let arg = |k: &str| -> Result<String, String> {
        req.get(k)
            .and_then(Value::as_str)
            .map(String::from)
            .ok_or_else(|| format!("{op} needs {k}"))
    };
    let done = |r: Result<(), String>| r.map(|()| ok(json!({})));
    let r = match op.as_str() {
        "strings" => {
            let (lang, words) = i18n::words();
            let languages: Vec<_> = i18n::LANGUAGES.iter().map(|(c, n)| json!([c, n])).collect();
            Ok(ok(
                json!({ "lang": lang, "system": i18n::system(), "languages": languages, "words": words }),
            ))
        }
        "doctor" => doctor().map(|d| ok(json!({ "doctor": in_words(d) }))),
        "accounts" => Ok(ok(json!({ "accounts": accounts() }))),
        "recent" => Ok(ok(json!({ "recent": recent::stopped() }))),
        "forget" => arg("seat").map(|s| {
            recent::forget(&s);
            ok(json!({}))
        }),
        "phones" => Ok(ok(json!({ "phones": apple::phones() }))),
        "lend" => arg("output").and_then(|o| done(desktop::lend(&o))),
        "reclaim" => arg("output").and_then(|o| done(desktop::reclaim(&o))),
        "tray" => {
            let on = req.get("on").and_then(Value::as_bool).unwrap_or(true);
            let out = OUT.get().cloned();
            done(tray::set(on, move |a| {
                let data = match a {
                    tray::Action::Panel(x, y) => json!({"do": "panel", "x": x, "y": y}),
                    tray::Action::Window => json!({"do": "window"}),
                    tray::Action::Settings => json!({"do": "settings"}),
                };
                if let Some(out) = &out {
                    out.line(&json!({"event": "tray", "data": data}));
                }
            }))
        }
        "look" => {
            let (on, changed) = &ON_SHOW;
            *on.lock().unwrap() = req.get("on").and_then(Value::as_bool).unwrap_or(true);
            changed.notify_all();
            Ok(ok(json!({})))
        }
        "lock" => done(desktop::lock()),
        "sign-out" => done(desktop::sign_out()),
        _ => {
            // the service's: checked as the service would, then asked
            let mut fields = req.clone();
            if let Some(o) = fields.as_object_mut() {
                o.remove("id");
                o.insert("v".into(), json!(api::VERSION));
            }
            match serde_json::from_value::<Request>(fields) {
                Err(e) => Err(format!("{op}: {e}")),
                // starting a seat waits for its compositor: up to two minutes
                Ok(r) => {
                    if let Op::Stop { seat, .. } = &r.op {
                        let mut here = STOPPED_HERE.lock().unwrap();
                        if !here.contains(seat) {
                            here.push(seat.clone());
                        }
                    }
                    let wait = Duration::from_secs(150 + r.op.grace());
                    ask(r.op, wait).and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
                }
            }
        }
    };
    answer(&id, r)
}

/// Runs the bridge until stdin closes.
pub fn run() -> std::process::ExitCode {
    let out = Out(Arc::new(Mutex::new(std::io::stdout())));
    let _ = OUT.set(out.clone());
    {
        let out = out.clone();
        std::thread::spawn(move || watch(out));
    }
    {
        let out = out.clone();
        std::thread::spawn(move || sessions(out));
    }
    {
        let out = out.clone();
        std::thread::spawn(move || power(out));
    }
    {
        // Apple devices: what they tell, again when usbmuxd says one came, went or was trusted
        // (a phone just trusted, or just plugged in, answers after a moment: asked twice)
        let out = out.clone();
        let last = Mutex::new(Value::Null);
        std::thread::spawn(move || {
            apple::listen(|| {
                for wait in [800, 3000] {
                    std::thread::sleep(Duration::from_millis(wait));
                    let now = json!(apple::phones());
                    let mut last = last.lock().unwrap();
                    if *last != now {
                        out.line(&json!({"event": "phones", "data": {"phones": now}}));
                        *last = now;
                    }
                }
            })
        });
    }
    let mut pending = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        // a stick's passphrase (`unlock`): from the first one on, no core dump of this process and
        // no other program of the user's may show it. Not from the start: `hyprseat doctor` tells an
        // interface that an upgrade left behind by reading what this process runs
        if line.contains("\"passphrase\"") {
            if let Err(e) = secret::undumpable() {
                eprintln!("hyprseat-app: PR_SET_DUMPABLE: {e}");
            }
        }
        let out = out.clone();
        match serde_json::from_str::<Value>(&line) {
            // each on its own: a seat starting does not hold up the rest
            Ok(req) => pending.push(std::thread::spawn(move || out.line(&handle(req)))),
            Err(e) => out.line(&answer(&Value::Null, Err(format!("not JSON: {e}")))),
        }
        pending.retain(|t| !t.is_finished());
    }
    // what was asked is still answered
    for t in pending {
        let _ = t.join();
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_keep_what_the_service_said() {
        let a = answer(
            &json!(7),
            Ok(json!({"ok": false, "error": {"kind": "refused", "message": "no seat tv"}})),
        );
        assert_eq!(a["id"], 7);
        assert_eq!(a["error"]["raw"], "no seat tv");
        assert!(a["error"]["message"].is_string());
        let b = answer(&json!("x"), Err("Hyprseat's service is not running".into()));
        assert_eq!(b["ok"], false);
        assert_eq!(b["id"], "x");
    }

    #[test]
    fn bad_requests_are_answered_not_sent() {
        let r = handle(json!({"id": 1, "op": "start"}));
        assert_eq!(r["ok"], false);
        assert!(r["error"]["raw"].as_str().unwrap().starts_with("start:"));
        let r = handle(json!({"id": 2, "op": "status", "all": true}));
        assert_eq!(r["ok"], false);
        let r = handle(json!({"id": 3}));
        assert_eq!(r["error"]["raw"], "a request needs an op");
    }

    #[test]
    fn last_logins_from_the_table() {
        let text = "Username         Port     From                                       Latest \n\
                    giulia                                                               Wed Dec 16 17:39:18 +0100 2026\n\
                    marco                                                                **Never logged in**\n";
        let got = parse_lastlog(text, |dates| {
            assert_eq!(dates, ["Wed Dec 16 17:39:18 +0100 2026"]);
            Some(vec![Some(1797439158)])
        });
        assert_eq!(got.get("giulia"), Some(&1797439158));
        assert!(!got.contains_key("marco"));
    }

    #[test]
    fn stopped_seats_are_remembered_and_forgotten_when_back() {
        let dir = std::env::temp_dir().join(format!("hyprseat-bridge-{}", std::process::id()));
        std::env::set_var("XDG_STATE_HOME", &dir);
        let seat = |n: &str| api::SeatStatus {
            seat: n.into(),
            user: "-".into(),
            outputs: vec![],
            devices: vec![],
            state: "running".into(),
            pid: None,
            number: 2,
            colour: 2,
            stopping: None,
            hidden: false,
        };
        let me = u64::from(std::process::id());
        let at = started(me).expect("our own start");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(at <= now && now - at < 600, "{at} vs {now}");
        let mut last = None;
        seats_changed(&mut last, &[seat("tv"), seat("studio")]);
        assert!(recent::stopped().is_empty());
        seats_changed(&mut last, &[seat("studio")]);
        assert_eq!(recent::stopped()[0].seat.seat, "tv");
        seats_changed(&mut last, &[seat("studio"), seat("tv")]);
        assert!(recent::stopped().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
