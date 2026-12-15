//! hyprseat: the command line client of hyprseatd (any user).
//!
//!   hyprseat [--socket PATH] status
//!   hyprseat [--socket PATH] devices
//!   hyprseat [--socket PATH] start <seat> --output <output>... --device <claim>... [--user <user>]
//!   hyprseat [--socket PATH] stop <seat>
//!   hyprseat [--socket PATH] assign <claim> <seat>
//!   hyprseat [--socket PATH] unassign <claim>
//!   hyprseat [--socket PATH] share <claim> <seat>[:ro]...
//!   hyprseat [--socket PATH] unshare <claim>
//!   hyprseat [--socket PATH] media
//!   hyprseat [--socket PATH] eject <claim>
//!   hyprseat [--socket PATH] audio [<output> <seat>|seat0|follow]
//!   hyprseat [--socket PATH] provide
//!   hyprseat [--socket PATH] recover
//!   hyprseat [--socket PATH] doctor
//!   hyprseat [--socket PATH] policy [add|remove <admin|user|greeter> <name>]
//!
//! `provide` runs for the whole of the primary session (`exec-once = hyprseat provide`) and ends
//! with it: the daemon asks it for the outputs its seats need, and it starts a lease agent for each
//! (detached; an agent holds its lease for as long as the seat runs or the session lives) and
//! hands the agent's channel to the daemon. `start` needs one running. The agent is
//! $HYPRSEAT_AGENT, or /opt/hyprseat/bin/hyprseat-lease-agent.
//!
//! A seat may have several outputs (`--output` once for each): it runs on those of them connected
//! and takes each of the others as it is connected; it waits, without a picture, only while none
//! is. An output belongs to one seat at a time.
//!
//! A claim is what a seat holds of the USB tree: `<port>:<vendor>:<product>` is that device (a hub:
//! with everything plugged into it), `<port>` whatever is plugged into that port. `devices` lists
//! ports with what is on them.
//!
//! `assign` moves a claim to a running seat at once, from the admin's own seat or from another
//! seat, even while someone uses it; `unassign` gives it back to the admin's own seat. A device
//! of a seat that is replugged on the same port (or comes back after a resume) stays the seat's.
//!
//! `share` gives a claim to the seats named, together (`seat0`: your own session; `:ro`: they may
//! only read its storage), and to nobody else: its storage mounted for each, its sound card's
//! headphones and microphone in each one's own audio, its webcam (or anything else a seat's user
//! would get) open to each; never its input. `unshare` gives it back to you. A seat's storage,
//! and a share's, is mounted by the daemon and shows up for each of its users in
//! /run/media/<user>/<label>, their own files there. `media` lists what is mounted (yours only,
//! unless you are an admin); `eject` closes your side of a claim's storage, and says when nobody
//! uses it any more and it can be unplugged.
//!
//! `audio` lists where each output's audio goes (a seat, `seat0`: the admins' own sessions,
//! `nobody`: its seat shows the login screen). By default it follows its monitor: the seat that
//! holds it, else the admins. `audio <output> <seat>` detaches it to that seat (`seat0`: to the
//! admins) until the seat ends, `audio <output> follow` lets it follow its monitor again. Audio
//! detached to a seat nobody is logged in to goes to the admins meanwhile.
//!
//! `recover` releases input no seat holds (a daemon died) and enables ports a replug left disabled.
//! `doctor` reports what a seat needs and what is missing, and changes nothing.
//! `policy` shows the policy the daemon applies; `add`/`remove` edit it (admins and root), and
//! the daemon writes /etc/hyprseat/policy.conf.

use hyprseatd::api::{self, Op, ProviderRequest, Request, Response};
use hyprseatd::greeter::SddmConfig;
use hyprseatd::policy::{self, Policy};
use hyprseatd::seat::{self, User};
use hyprseatd::unix;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

fn call(socket: &std::path::Path, op: Op) -> Result<Response, String> {
    let sock = unix::connect(socket)
        .map_err(|e| format!("cannot reach hyprseatd at {}: {e}", socket.display()))?;
    call_on(&sock, op)
}

fn call_on(sock: &OwnedFd, op: Op) -> Result<Response, String> {
    let req = serde_json::to_vec(&Request {
        v: api::VERSION,
        op,
    })
    .map_err(|e| e.to_string())?;
    unix::send(sock, &req, &[]).map_err(|e| e.to_string())?;
    // starting a seat waits for its compositor and its lease
    let d = unix::recv(sock, api::MAX_MESSAGE, Some(Duration::from_secs(120)))
        .map_err(|e| e.to_string())?;
    if d.hangup() {
        return Err("hyprseatd hung up".into());
    }
    let resp: Response = serde_json::from_slice(&d.data).map_err(|e| format!("bad reply: {e}"))?;
    match resp.error {
        Some(e) if !resp.ok => Err(e.message),
        _ => Ok(resp),
    }
}

/// Starts the lease agent for `outputs`, detached from us, with one end of a fresh channel; returns
/// the other end, for the daemon.
fn spawn_agent(outputs: &[String], seat: &str) -> Result<OwnedFd, String> {
    let agent = std::env::var_os("HYPRSEAT_AGENT")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/opt/hyprseat/bin/hyprseat-lease-agent".into());
    let (ours, theirs) = unix::seqpacket_pair().map_err(|e| e.to_string())?;
    let child_fd = theirs.as_raw_fd();
    let log = std::env::var_os("XDG_RUNTIME_DIR")
        .map(|d| PathBuf::from(d).join(format!("hyprseat-agent-{seat}.log")))
        .and_then(|p| std::fs::File::create(p).ok());
    let (out, err) = match log {
        Some(f) => (
            Stdio::from(f.try_clone().map_err(|e| e.to_string())?),
            Stdio::from(f),
        ),
        None => (Stdio::null(), Stdio::null()),
    };
    let mut cmd = Command::new(&agent);
    cmd.args(outputs)
        .env("HYPRSEAT_AGENT_FD", child_fd.to_string())
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 || libc::fcntl(child_fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("{}: {e}", agent.display()))?;
    Ok(ours)
}

/// The primary session's compositor: its Wayland socket, which hangs up when it goes away.
fn connect_session() -> Result<OwnedFd, String> {
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("WAYLAND_DISPLAY is not set")?;
    let path = match std::path::Path::new(&display) {
        p if p.is_absolute() => p.to_path_buf(),
        p => {
            PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?)
                .join(p)
        }
    };
    unix::connect_stream(&path).map_err(|e| format!("{}: {e}", path.display()))
}

fn answer(sock: &OwnedFd, resp: &Response, fd: Option<&OwnedFd>) -> Result<(), String> {
    let bytes = serde_json::to_vec(resp).map_err(|e| e.to_string())?;
    let fds: Vec<_> = fd.iter().map(|f| f.as_raw_fd()).collect();
    unix::send(sock, &bytes, &fds).map_err(|e| e.to_string())
}

/// Serves the daemon's lease requests until the session or the daemon goes away.
fn provide(socket: &std::path::Path) -> Result<(), String> {
    let session = connect_session()?;
    let sock = unix::connect(socket)
        .map_err(|e| format!("cannot reach hyprseatd at {}: {e}", socket.display()))?;
    call_on(&sock, Op::Provide)?;
    eprintln!("hyprseat: providing this session's outputs");
    loop {
        let mut fds = [
            libc::pollfd {
                fd: sock.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: session.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: a valid array of pollfds.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            continue; // EINTR
        }
        if fds[1].revents != 0 {
            // the compositor never writes to a client that said nothing: this is it going away
            eprintln!("hyprseat: the session's compositor is gone");
            return Ok(());
        }
        let d = unix::recv(&sock, api::MAX_MESSAGE, None).map_err(|e| e.to_string())?;
        if d.hangup() {
            return Err("hyprseatd hung up".into());
        }
        let resp = match serde_json::from_slice::<ProviderRequest>(&d.data) {
            Err(e) => Err(format!("bad request: {e}")),
            Ok(r) if seat::check_outputs(&r.lease).is_err() || seat::seat_id(&r.seat).is_none() => {
                Err("bad outputs or seat name".into())
            }
            Ok(r) => {
                eprintln!("hyprseat: leasing {} for {}", r.lease.join(","), r.seat);
                spawn_agent(&r.lease, &r.seat)
            }
        };
        match resp {
            Ok(agent) => answer(&sock, &Response::ok(), Some(&agent))?,
            Err(m) => {
                eprintln!("hyprseat: {m}");
                answer(&sock, &Response::err(api::ErrorKind::Failed, m), None)?
            }
        }
    }
}

/// What `doctor` found: lines, and whether anything is missing.
struct Report {
    failed: bool,
}

impl Report {
    fn ok(&mut self, what: impl AsRef<str>) {
        println!("ok    {}", what.as_ref());
    }
    fn warn(&mut self, what: impl AsRef<str>) {
        println!("warn  {}", what.as_ref());
    }
    fn fail(&mut self, what: impl AsRef<str>) {
        println!("FAIL  {}", what.as_ref());
        self.failed = true;
    }
    fn check(&mut self, good: bool, ok: impl AsRef<str>, fail: impl AsRef<str>) -> bool {
        if good {
            self.ok(ok);
        } else {
            self.fail(fail);
        }
        good
    }
}

/// Connected outputs, as the kernel names them (`HDMI-A-1`, ...).
fn connected_outputs() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| {
            std::fs::read_to_string(e.path().join("status")).is_ok_and(|s| s.trim() == "connected")
        })
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.split_once('-').map(|(_, o)| o.to_string())
        })
        .collect();
    out.sort();
    out
}

fn doctor(socket: &std::path::Path) -> Result<bool, String> {
    let mut r = Report { failed: false };
    // SAFETY: plain query.
    let me = User::name_of(unsafe { libc::getuid() }).unwrap_or_default();
    match call(socket, Op::Hello) {
        Ok(h) => {
            r.ok(format!(
                "hyprseatd {} (API {}) at {}",
                h.daemon.unwrap_or_default(),
                h.version.unwrap_or_default(),
                socket.display()
            ));
            r.check(
                h.provider == Some(true),
                "this session provides its outputs (hyprseat provide)",
                "no display provider for you: add `exec-once = hyprseat provide` to your session",
            );
        }
        Err(e) => {
            r.fail(e);
        }
    }
    let policy = match Policy::load(std::path::Path::new(policy::PATH)) {
        Ok(p) => {
            r.ok(format!("policy {}", policy::PATH));
            Some(p)
        }
        Err(e) => {
            r.fail(format!("policy {}: {e}", policy::PATH));
            None
        }
    };
    if let Some(p) = &policy {
        r.check(
            p.admins.contains(&me),
            format!("{me} is an admin"),
            format!("{me} is not an admin of the policy"),
        );
        if p.users.is_empty() {
            r.fail("the policy names no seat user");
        }
        for u in &p.users {
            r.check(
                User::by_name(u).is_some(),
                format!("seat user {u}"),
                format!("seat user {u} does not exist"),
            );
        }
        match &p.greeter {
            None => r.warn("no greeter account: seats start only with --user"),
            Some(g) => {
                r.check(
                    User::by_name(g).is_some(),
                    format!("greeter account {g}"),
                    format!("greeter account {g} does not exist"),
                );
                let sddm = SddmConfig::system();
                let greeter = std::path::Path::new("/usr/bin/sddm-greeter-qt6");
                r.check(
                    greeter.exists(),
                    format!("login screen: {}", greeter.display()),
                    "no /usr/bin/sddm-greeter-qt6 (package sddm)",
                );
                match &sddm.theme {
                    Some(t) => {
                        r.check(
                            t.is_dir(),
                            format!("login screen theme {}", t.display()),
                            format!("theme {} (/etc/sddm.conf) is missing", t.display()),
                        );
                    }
                    None => r.ok("login screen theme: SDDM's built-in one"),
                }
            }
        }
    }
    for s in ["hyprseat", "hyprseat-login"] {
        let path = std::path::Path::new("/etc/pam.d").join(s);
        r.check(
            path.exists(),
            format!("PAM service {}", path.display()),
            format!("no {} (scripts/dev-install.sh)", path.display()),
        );
    }
    let hyprland = std::path::Path::new("/opt/hyprseat/bin/Hyprland");
    r.check(
        hyprland.exists(),
        format!("secondary compositor {}", hyprland.display()),
        format!("no {}", hyprland.display()),
    );
    let outputs = connected_outputs();
    if outputs.len() > 1 {
        r.ok(format!("connected outputs: {}", outputs.join(", ")));
    } else {
        r.warn(format!(
            "connected outputs: {} (a seat needs one more than the session keeps)",
            if outputs.is_empty() {
                "none".into()
            } else {
                outputs.join(", ")
            }
        ));
    }
    if let Ok(d) = call(socket, Op::Devices) {
        let devices = d.devices.unwrap_or_default();
        let free: Vec<_> = devices
            .iter()
            .filter(|d| d.selectable && d.seat.is_none())
            .map(|d| format!("{} ({})", d.id, d.name))
            .collect();
        if free.is_empty() {
            r.warn("no USB input device a seat could take now");
        } else {
            r.ok(format!("devices a seat could take: {}", free.join(", ")));
        }
    }
    Ok(!r.failed)
}

fn run(args: Vec<String>) -> Result<(), String> {
    let mut args = args.into_iter().peekable();
    let mut socket = PathBuf::from(api::SOCKET);
    if args.peek().map(String::as_str) == Some("--socket") {
        args.next();
        socket = args.next().ok_or("--socket needs a path")?.into();
    }
    let cmd = args
        .next()
        .ok_or(
            "usage: hyprseat status | devices | start <seat> ... | stop <seat> | assign <device> <seat> | unassign <device> | share <device> <seat>[:ro]... | unshare <device> | media | eject <device> | audio [<output> <seat>|seat0|follow] | provide | recover | doctor | policy [add|remove <role> <name>]",
        )?;
    match cmd.as_str() {
        "status" => {
            let seats = call(&socket, Op::Status)?.seats.unwrap_or_default();
            if seats.is_empty() {
                println!("no secondary seats");
            }
            for s in seats {
                println!(
                    "{}\t{}\t{}\tuser {}\t{}",
                    s.seat,
                    s.state,
                    s.outputs.join(","),
                    s.user,
                    s.devices.join(" ")
                );
            }
        }
        "devices" => {
            for d in call(&socket, Op::Devices)?.devices.unwrap_or_default() {
                let seat = match (d.seat, d.shared.is_empty()) {
                    (Some(s), _) => format!("seat {s}"),
                    (None, false) => format!("shared {}", d.shared.join(",")),
                    (None, true) => String::new(),
                };
                let sel = if d.selectable { "selectable" } else { "-" };
                let hub = if d.hub { "hub" } else { "-" };
                println!(
                    "{}\t{}\t{}\t{hub}\t{}\t{}",
                    d.id, d.removable, sel, seat, d.name
                );
            }
        }
        "start" => {
            let seat = args.next().ok_or("start needs a seat name")?;
            let (mut user, mut outputs, mut devices) = (None, Vec::new(), Vec::new());
            while let Some(a) = args.next() {
                let v = args.next().ok_or(format!("{a} needs a value"))?;
                match a.as_str() {
                    "--user" => user = Some(v),
                    "--output" => outputs.push(v),
                    "--device" => devices.push(v),
                    _ => return Err(format!("unknown argument {a}")),
                }
            }
            if outputs.is_empty() {
                return Err("--output is required".into());
            }
            call(
                &socket,
                Op::Start {
                    seat: seat.clone(),
                    user,
                    outputs,
                    devices,
                },
            )?;
            println!("seat {seat} started");
        }
        "stop" => {
            let seat = args.next().ok_or("stop needs a seat name")?;
            call(&socket, Op::Stop { seat: seat.clone() })?;
            println!("seat {seat} stopped");
        }
        "assign" | "unassign" => {
            let device = args.next().ok_or(format!("{cmd} needs a device"))?;
            let seat = match cmd.as_str() {
                "assign" => Some(args.next().ok_or("assign needs a seat")?),
                _ => None,
            };
            call(
                &socket,
                Op::Assign {
                    device: device.clone(),
                    seat: seat.clone(),
                },
            )?;
            match seat {
                Some(s) => println!("{device} assigned to seat {s}"),
                None => println!("{device} is yours again"),
            }
        }
        "share" | "unshare" => {
            let device = args.next().ok_or(format!("{cmd} needs a device"))?;
            let with: Vec<String> = args.by_ref().collect();
            if cmd == "share" && with.is_empty() {
                return Err("share needs at least one seat (seat0: your own session)".into());
            }
            if cmd == "unshare" && !with.is_empty() {
                return Err("unshare takes a device only".into());
            }
            call(
                &socket,
                Op::Share {
                    device: device.clone(),
                    with: with.clone(),
                },
            )?;
            if with.is_empty() {
                println!("{device} is yours again");
            } else {
                println!("{device} shared with {}", with.join(", "));
            }
        }
        "media" => {
            for m in call(&socket, Op::Media)?.media.unwrap_or_default() {
                println!("{}	{}	{}	{}", m.device, m.dev, m.fstype, m.label);
                for d in m.doors {
                    let ro = if d.readonly { "\tread-only" } else { "" };
                    println!("\t{}\t{}{ro}", d.user, d.path);
                }
            }
        }
        "eject" => {
            let device = args.next().ok_or("eject needs a device")?;
            let unplug = call(
                &socket,
                Op::Eject {
                    device: device.clone(),
                },
            )?
            .unplug
            .unwrap_or_default();
            if unplug.is_empty() {
                println!("{device} closed for you; others still use it");
            } else {
                println!("{device} closed: nobody uses it, it can be unplugged");
            }
        }
        "audio" => {
            let output = args.next();
            let to = match (&output, args.next()) {
                (None, _) => None,
                (Some(_), None) => {
                    return Err("audio <output> needs <seat>, seat0 or follow".into())
                }
                (Some(_), Some(t)) => (t != "follow").then_some(t),
            };
            let audio = call(&socket, Op::Audio { output, to })?
                .audio
                .unwrap_or_default();
            for a in audio {
                let how = if a.detached { "\tdetached" } else { "" };
                println!("{}\t{}\t{}{how}", a.output, a.to, a.node);
            }
        }
        "provide" => provide(&socket)?,
        "recover" => {
            let done = call(&socket, Op::Recover)?.recovered.unwrap_or_default();
            if done.is_empty() {
                println!("nothing to recover");
            }
            for d in done {
                println!("{d}");
            }
        }
        "doctor" => {
            if !doctor(&socket)? {
                return Err("something is missing (FAIL above)".into());
            }
        }
        "policy" => {
            let op = match args.next().as_deref() {
                None => Op::Policy,
                Some(verb @ ("add" | "remove")) => Op::PolicyEdit {
                    add: verb == "add",
                    role: args.next().ok_or("policy add|remove needs a role")?,
                    name: args.next().ok_or("policy add|remove needs a name")?,
                },
                Some(v) => return Err(format!("unknown policy command {v}")),
            };
            let p = call(&socket, op)?.policy.unwrap_or_default();
            print!(
                "{}",
                p.render()
                    .lines()
                    .filter(|l| !l.starts_with('#'))
                    .map(|l| format!("{l}\n"))
                    .collect::<String>()
            );
        }
        _ => return Err(format!("unknown command {cmd}")),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hyprseat: {e}");
            ExitCode::FAILURE
        }
    }
}
