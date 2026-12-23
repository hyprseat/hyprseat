//! hyprseat: the command line client of hyprseatd (any user).
//!
//!   hyprseat [--socket PATH] status
//!   hyprseat [--socket PATH] devices
//!   hyprseat [--socket PATH] outputs
//!   hyprseat [--socket PATH] show <output> [--seconds N]
//!   hyprseat [--socket PATH] lend <output>
//!   hyprseat [--socket PATH] reclaim <output>
//!   hyprseat lock | sign-out
//!   hyprseat [--socket PATH] watch
//!   hyprseat [--socket PATH] start <seat> --output <output>... --device <claim>... [--user <user>]
//!   hyprseat [--socket PATH] stop [--grace N] <seat>
//!   hyprseat [--socket PATH] assign <claim> <seat>
//!   hyprseat [--socket PATH] unassign <claim>
//!   hyprseat [--socket PATH] share <claim> <seat>[:ro]...
//!   hyprseat [--socket PATH] unshare <claim>
//!   hyprseat [--socket PATH] media
//!   hyprseat [--socket PATH] eject [--force] [--user <user> [--wait]] <claim>|<path>
//!   hyprseat [--socket PATH] mount <claim>
//!   hyprseat [--socket PATH] audio [<output> <seat>|seat0|follow]
//!   hyprseat [--socket PATH] provide
//!   hyprseat [--socket PATH] identify [--seconds N] [--exclude <claim>]... [--held]
//!   hyprseat [--socket PATH] notices
//!   hyprseat [--socket PATH] setups
//!   hyprseat [--socket PATH] setup save <name> [--seat <seat>]... [--share <claim>]...
//!                                   [--audio <output>]... [--starts manual|login|outputs]
//!   hyprseat [--socket PATH] setup edit <name> [--rename <name>] [--starts manual|login|outputs]
//!                                   [--seat <seat>]... [--share <claim>]...|--no-shares
//!                                   [--audio <output>]...|--no-audio
//!   hyprseat [--socket PATH] setup apply|delete <name>
//!   hyprseat [--socket PATH] settings [transition on|off] [notices on|off] [countdown on|off]
//!                                     [terminal <program>|auto]
//!   hyprseat [--socket PATH] colour <seat> <1-16>
//!   hyprseat [--socket PATH] layout <seat> [<output> [--mode WxH[@HZ]] [--at XxY] [--scale S]
//!                                   [--rotate 0|90|180|270] | <output> --forget]
//!   hyprseat [--socket PATH] keyboard <seat> [<layout> [<variant>] | --forget]
//!   hyprseat [--socket PATH] recover
//!   hyprseat [--socket PATH] doctor [--json]
//!   hyprseat [--socket PATH] policy [add|remove <admin|user|greeter|lender> <name>]
//!   hyprseat [--socket PATH] login-screen [on|off]
//!   hyprseat help [<command>] | --version
//!
//! `lend` takes a screen off your desktop for the seats, and `reclaim` puts it back where it was
//! (through your compositor, as you: see daemon/src/desktop.rs); a screen a seat uses is not
//! reclaimed. `lock` and `sign-out` are for whoever sits at a seat: their screen locked, their
//! desktop ended (the seat shows its login screen again).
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
//! uses it any more and it can be unplugged. It refuses while a program of yours has something
//! open there, and names it; `--force` closes it anyway, and what was not saved yet is lost.
//! `mount` opens again what you ejected, while the device is still yours to use. `eject` takes the
//! path of a stick (or of anything in it) as well: what a file manager's custom action passes
//! (Thunar: `hyprseat eject %f`), since their own Unmount cannot close the daemon's mounts.
//!
//! `outputs` lists the graphics cards' connectors: whether a monitor is plugged in, which one, and
//! the seat it belongs to. `show` puts the name of its seat on an output for a few seconds (5 by
//! default), to tell which screen is which: through the daemon, in the seat's session, for a
//! seat's output (yours, or any as an admin); by itself, in your session, for one of your own
//! ($HYPRSEAT_OVERLAY, or hyprseat-overlay next to this program). `watch` prints a line each time what `status`, `devices`, `outputs`,
//! `media`, `audio` or `policy` report changes (`seats`, `devices`...), until interrupted.
//!
//! `audio` lists where each output's audio goes (a seat, `seat0`: the admins' own sessions,
//! `nobody`: its seat shows the login screen). By default it follows its monitor: the seat that
//! holds it, else the admins. `audio <output> <seat>` detaches it to that seat (`seat0`: to the
//! admins) until the seat ends, `audio <output> follow` lets it follow its monitor again. Audio
//! detached to a seat nobody is logged in to goes to the admins meanwhile.
//!
//! `identify` waits for a key, a button or a movement on a device a seat could take and nobody
//! holds, and prints which device it was and its kind (keyboard, pointer, controller): use the
//! keyboard you mean, and it is named. What you press is not read.
//!
//! A setup is what runs, saved under a name to come back to: seats, shares, where audio goes.
//! `setups` lists them (`*`: the one running now). `setup save` saves what runs now: every seat,
//! share and detached audio, or only those named. It starts by hand (`manual`), with your session
//! (`login`, one setup at most) or when all its outputs are connected (`outputs`); starting by
//! itself never stops anything. `setup apply` makes what runs what the setup says: other seats
//! stop, and other shares and detached audio end.
//!
//! `recover` releases input no seat holds (a daemon died) and enables ports a replug left disabled.
//! `doctor` reports what a seat needs and what is missing, and changes nothing.
//! `policy` shows the policy the daemon applies; `add`/`remove` edit it (admins and root), and
//! the daemon writes /etc/hyprseat/policy.conf. `login-screen on` puts this computer's login screen
//! on Hyprseat's compositor, lending the seats their screens while nobody is signed in (`off`: SDDM's
//! own again); from the next time it starts.

use hyprseatd::api::{self, Op, ProviderRequest, Request, Response};
use hyprseatd::desktop;
use hyprseatd::greeter::SddmConfig;
use hyprseatd::policy::{self, Policy};
use hyprseatd::seat::{self, User};
use hyprseatd::unix;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Bytes as people read them: `1.2 GB` (powers of 1000, as drives are sold).
fn gb(n: u64) -> String {
    let units = ["B", "kB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i + 1 < units.len() {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 || v >= 100.0 {
        format!("{v:.0} {}", units[i])
    } else {
        format!("{v:.1} {}", units[i])
    }
}

/// Whether whoever runs this sees all of every seat (root, an admin); the service tells anyone
/// else their own seats only.
fn sees_all(socket: &std::path::Path) -> bool {
    let uid = unsafe { libc::getuid() };
    if uid == 0 {
        return true;
    }
    let me = User::name_of(uid).unwrap_or_default();
    call(socket, Op::Policy)
        .ok()
        .and_then(|r| r.policy)
        .is_some_and(|p| p.admins.contains(&me))
}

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
    match call_on(&sock, Op::Provide) {
        // not one who lends screens: nothing to do in this session (and nothing to retry)
        Err(e) if e.contains("not an admin") => {
            eprintln!("hyprseat: {e}: this session lends no screens");
            return Ok(());
        }
        r => r?,
    };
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
                // the seat holds them: off this desktop, offered for the lease
                r.lease
                    .iter()
                    .try_for_each(|o| desktop::lend_for_seat(o))
                    .and_then(|()| spawn_agent(&r.lease, &r.seat))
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
/// `doctor`'s checks: printed as they come, or kept for `--json`.
struct Report {
    failed: bool,
    json: bool,
    checks: Vec<serde_json::Value>,
}

impl Report {
    /// One check: `id` says which (the app names it in the user's language), `detail` what it
    /// found (names, paths), `text` the line for people reading the terminal.
    fn add(&mut self, id: &str, status: &str, detail: impl Into<String>, text: impl AsRef<str>) {
        if status == "fail" {
            self.failed = true;
        }
        if self.json {
            self.checks.push(serde_json::json!({
                "id": id,
                "status": status,
                "detail": detail.into(),
            }));
        } else {
            let tag = match status {
                "ok" => "ok   ",
                "warn" => "warn ",
                _ => "FAIL ",
            };
            println!("{tag} {}", text.as_ref());
        }
    }
    fn ok(&mut self, id: &str, detail: impl Into<String>, text: impl AsRef<str>) {
        self.add(id, "ok", detail, text);
    }
    fn warn(&mut self, id: &str, detail: impl Into<String>, text: impl AsRef<str>) {
        self.add(id, "warn", detail, text);
    }
    fn fail(&mut self, id: &str, detail: impl Into<String>, text: impl AsRef<str>) {
        self.add(id, "fail", detail, text);
    }
    fn check(
        &mut self,
        id: &str,
        good: bool,
        detail: impl Into<String>,
        ok: impl AsRef<str>,
        fail: impl AsRef<str>,
    ) -> bool {
        if good {
            self.ok(id, detail, ok);
        } else {
            self.fail(id, detail, fail);
        }
        good
    }
}

/// What runs, for `doctor`: Hyprseat, the seats' compositor and its library (release, patches),
/// Quickshell.
fn versions() -> serde_json::Value {
    let mut v = serde_json::json!({ "hyprseat": env!("CARGO_PKG_VERSION") });
    // written when the compositor is built: `<name> <release> <patches> <commit>`
    if let Ok(text) = std::fs::read_to_string("/opt/hyprseat/share/hyprseat/versions") {
        for l in text.lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if let [name, release, patches, commit] = f[..] {
                v[name.to_lowercase()] = serde_json::json!({
                    "release": release,
                    "patches": patches.parse::<u32>().unwrap_or(0),
                    "commit": commit,
                });
            }
        }
    }
    if v.get("hyprland").is_none() {
        // built before that file: its tag says how many commits past the release
        if let Ok(out) = std::process::Command::new("/opt/hyprseat/bin/Hyprland")
            .arg("--version")
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(tag) = text
                .lines()
                .find_map(|l| l.strip_prefix("Tag: v"))
                .and_then(|t| t.split(',').next())
            {
                let mut it = tag.splitn(3, '-');
                let release = it.next().unwrap_or_default();
                let patches = it.next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
                v["hyprland"] = serde_json::json!({ "release": release, "patches": patches });
            }
            if let Some(aq) = text
                .lines()
                .find_map(|l| l.strip_prefix("Aquamarine: built against "))
                .and_then(|t| t.split(',').next())
            {
                v["aquamarine"] = serde_json::json!({ "release": aq });
            }
        }
    }
    if let Ok(out) = std::process::Command::new("qs").arg("--version").output() {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(q) = text
            .split_whitespace()
            .nth(1)
            .filter(|_| text.starts_with("Quickshell"))
        {
            v["quickshell"] = serde_json::json!({ "release": q });
        }
    }
    v
}

/// The interface's settings of whoever runs this (`~/.config/hyprseat/app.json`); `{}` if none.
fn app_settings() -> serde_json::Value {
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    dir.and_then(|d| std::fs::read_to_string(d.join("hyprseat/app.json")).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// What the interface adds to Hyprland while it runs (Pieces.qml), as `app.json` has them on:
/// the window rule, the panel's blur, the two shortcuts (`[combo, what, call]`); the rule that
/// keeps Hyprland's animation off the panel is always there.
struct Pieces {
    window: bool,
    blur: bool,
    keys: Vec<(String, &'static str, &'static str)>,
}

fn pieces_on(app: &serde_json::Value) -> Pieces {
    let on = |k: &str| app.get(k).and_then(|v| v.as_bool()).unwrap_or(true);
    let key = |k: &str, d: &str| {
        app.get(k)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(d)
            .to_string()
    };
    Pieces {
        window: on("piece_window"),
        blur: on("piece_blur"),
        keys: if on("piece_keys") {
            vec![
                (
                    key("key_panel", "SUPER ALT, P"),
                    "Hyprseat: open the panel",
                    "panel",
                ),
                (
                    key("key_window", "SUPER ALT, H"),
                    "Hyprseat: open the window",
                    "window seats",
                ),
            ]
        } else {
            Vec::new()
        },
    }
}

/// The pieces as lines of a configuration: Lua (Hyprland 0.57 on) or hyprland.conf.
fn pieces_text(p: &Pieces, lua: bool, ipc: &str) -> Vec<String> {
    // always: the panel and Show move by themselves, out from under the bar (Hyprland's own
    // animation of layers would slide them in across it), and blur what is under every layer, as
    // the bar does (else the panel blurs the bar into its edge)
    let mut out = vec![if lua {
        r#"hl.layer_rule({ match = { namespace = "^hyprseat-(panel|show)$" }, no_anim = true, xray = true })"#
            .to_string()
    } else {
        "layerrule = match:namespace ^(hyprseat-(panel|show))$, no_anim on, xray on".to_string()
    }];
    if p.window {
        out.push(if lua {
            r#"hl.window_rule({ match = { class = "^org.quickshell$", title = "^Hyprseat$" }, float = true, center = true })"#.to_string()
        } else {
            "windowrule = match:class ^(org.quickshell)$, match:title ^(Hyprseat)$, float on, center on".to_string()
        });
    }
    if p.blur {
        out.push(if lua {
            r#"hl.layer_rule({ match = { namespace = "^hyprseat-panel$" }, blur = true, ignore_alpha = 0.3 })"#.to_string()
        } else {
            "layerrule = match:namespace ^(hyprseat-panel)$, blur on, ignore_alpha 0.3".to_string()
        });
    }
    for (combo, what, call) in &p.keys {
        out.push(if lua {
            let (mods, key) = combo.rsplit_once(',').unwrap_or(("", combo));
            let caps: Vec<&str> = mods
                .split([' ', '+'])
                .filter(|m| !m.is_empty())
                .chain([key.trim()])
                .collect();
            format!(
                r#"hl.bind("{}", hl.dsp.exec_cmd("{ipc} {call}"), {{ description = "{what}" }})"#,
                caps.join(" + ")
            )
        } else {
            format!("bindd = {combo}, {what}, exec, {ipc} {call}")
        });
    }
    out
}

/// The interface's own Quickshell runs for us (`qs … hyprseat`).
fn interface_running() -> bool {
    // SAFETY: plain query.
    let me = unsafe { libc::getuid() };
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            use std::os::unix::fs::MetadataExt;
            e.metadata().is_ok_and(|m| m.uid() == me)
        })
        .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
        .any(|c| {
            let args: Vec<&[u8]> = c.split(|b| *b == 0).collect();
            let prog = args
                .first()
                .map(|a| {
                    String::from_utf8_lossy(a)
                        .rsplit('/')
                        .next()
                        .unwrap_or("")
                        .to_string()
                })
                .unwrap_or_default();
            (prog == "qs" || prog == "quickshell")
                && args.iter().skip(1).any(|a| {
                    String::from_utf8_lossy(a)
                        .trim_end_matches('/')
                        .ends_with("hyprseat")
                })
                && !args.iter().any(|a| *a == b"ipc")
        })
}

/// Where the interface is installed: the system's, else one of the user's own.
fn interface_dir() -> Option<PathBuf> {
    let user = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("quickshell/hyprseat"));
    [Some(PathBuf::from("/etc/xdg/quickshell/hyprseat")), user]
        .into_iter()
        .flatten()
        .find(|d| d.join("shell.qml").exists())
}

/// `doctor`: what Hyprseat adds to Hyprland, and the panel and icon at sign-in. Only in a
/// Hyprland session.
/// This user's own programs that an upgrade replaced while they run: (what, how to restart it).
fn stale_here() -> Vec<(&'static str, &'static str)> {
    // SAFETY: plain query.
    let me = unsafe { libc::getuid() };
    let proc_ = std::path::Path::new("/proc");
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir(proc_) else {
        return out;
    };
    for e in dir.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|p| p.parse::<u32>().ok()) else {
            continue;
        };
        if std::fs::metadata(e.path())
            .ok()
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
            != Some(me)
        {
            continue;
        }
        if unix::program_replaced(proc_, pid) != Some(true) {
            continue;
        }
        let exe = std::fs::read_link(e.path().join("exe")).unwrap_or_default();
        let exe = exe.to_string_lossy();
        let found = if exe.starts_with("/opt/hyprseat/bin/Hyprland") {
            ("your desktop's Hyprland", "sign out and in again")
        } else if exe.starts_with("/opt/hyprseat/bin/hyprseat-app") {
            (
                "Hyprseat's interface",
                "systemctl --user restart hyprseat-panel",
            )
        } else if exe.starts_with("/opt/hyprseat/bin/hyprseat ") {
            (
                "this session's screen lending",
                "systemctl --user restart hyprseat-provide",
            )
        } else {
            continue;
        };
        if !out.contains(&found) {
            out.push(found);
        }
    }
    out
}

fn doctor_desktop(r: &mut Report) {
    for (what, how) in stale_here() {
        r.warn(
            "session-updated",
            what,
            format!("{what} was updated and still runs the old version: {how}"),
        );
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let app = app_settings();
    let p = pieces_on(&app);
    let rules = 1 + p.window as usize + p.blur as usize;
    let running = interface_running();
    let binds = Command::new("hyprctl")
        .args(["binds", "-j"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let found = p
        .keys
        .iter()
        .filter(|(_, what, _)| binds.contains(what))
        .count();
    let detail = format!("{found} shortcuts, {rules} rules");
    if !running {
        r.warn(
            "pieces",
            "",
            "Hyprseat's interface is not running: its window rule, the panel's blur and its shortcuts are there only while it runs",
        );
    } else if found < p.keys.len() {
        r.warn(
            "pieces",
            detail,
            "Hyprseat's shortcuts are not in Hyprland: another bind may have them (Settings, or hyprseat pieces)",
        );
    } else {
        r.ok(
            "pieces",
            detail.clone(),
            format!("added to Hyprland: {detail}"),
        );
    }

    let qs = ["/usr/bin/qs", "/usr/bin/quickshell"]
        .iter()
        .any(|q| std::path::Path::new(q).exists());
    let dir = interface_dir();
    // at a seat the daemon starts it: the unit is for the computer's own desktop
    let at_seat = std::env::var("XDG_SEAT").is_ok_and(|s| s.starts_with("seat-hyprseat-"));
    let unit = Command::new("systemctl")
        .args(["--user", "is-enabled", "hyprseat-panel.service"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    if !qs {
        r.fail(
            "panel",
            "quickshell",
            "no Quickshell (qs): the panel and the window need it (package quickshell)",
        );
    } else if dir.is_none() {
        r.fail(
            "panel",
            "/etc/xdg/quickshell/hyprseat",
            "Hyprseat's interface is not installed (/etc/xdg/quickshell/hyprseat)",
        );
    } else if !at_seat && unit != "enabled" {
        r.warn(
            "panel",
            "hyprseat-panel.service",
            "the icon and the panel do not start at sign-in: systemctl --user enable hyprseat-panel.service",
        );
    } else {
        r.ok(
            "panel",
            "hyprseat-panel.service",
            "the icon and the panel start at sign-in (hyprseat-panel.service)",
        );
    }
}

/// `pieces [--conf]`: what Hyprseat's interface adds to Hyprland while it runs, as you have it
/// on, in Lua (or hyprland.conf): to see it, or to put it in your own configuration.
fn pieces(conf: bool) {
    let ipc = interface_dir()
        .map(|d| format!("qs -p {} ipc call hyprseat", d.display()))
        .unwrap_or_else(|| "qs -c hyprseat ipc call hyprseat".into());
    let p = pieces_on(&app_settings());
    let lines = pieces_text(&p, !conf, &ipc);
    if lines.is_empty() {
        eprintln!("all of them are off (Settings → Integration with Hyprland)");
    }
    for l in lines {
        println!("{l}");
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

/// The claim of the caller's stick that `path` is in (`/run/media/<user>/<label>/...`).
fn device_at(socket: &std::path::Path, path: &str) -> Result<String, String> {
    // SAFETY: plain query.
    let me = User::name_of(unsafe { libc::getuid() }).unwrap_or_default();
    let path = std::path::Path::new(path);
    call(socket, Op::Media)?
        .media
        .unwrap_or_default()
        .into_iter()
        .find(|m| {
            m.doors
                .iter()
                .any(|d| d.user == me && path.starts_with(&d.path))
        })
        .map(|m| m.device)
        .ok_or(format!("{} is on no stick of yours", path.display()))
}

/// A secret from the terminal, not echoed; else a line of standard input.
fn read_secret(prompt: &str) -> Result<String, String> {
    use std::io::BufRead;
    // SAFETY: plain query.
    let tty = unsafe { libc::isatty(0) } == 1;
    let mut old: libc::termios = unsafe { std::mem::zeroed() };
    if tty {
        eprint!("{prompt}");
        // SAFETY: a termios the call fills, then the same with echo off.
        unsafe {
            if libc::tcgetattr(0, &mut old) == 0 {
                let mut quiet = old;
                quiet.c_lflag &= !libc::ECHO;
                quiet.c_lflag |= libc::ECHONL;
                libc::tcsetattr(0, libc::TCSANOW, &quiet);
            }
        }
    }
    let mut line = String::new();
    let r = std::io::stdin().lock().read_line(&mut line);
    if tty {
        // SAFETY: the settings read above.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &old) };
    }
    r.map_err(|e| e.to_string())?;
    let s = line.trim_end_matches(['\n', '\r']).to_string();
    if s.is_empty() {
        return Err("no passphrase".into());
    }
    Ok(s)
}

/// Shows `seat0` on one of the caller's own outputs, in their own session.
/// A device's `about`, as one field of `devices`: "battery=55% charging=no 480Mbit/s 500mA
/// can=photos,network chip=A17 Pro".
fn about_text(a: &api::About) -> String {
    let mut out = Vec::new();
    if let Some(b) = a.battery {
        out.push(format!("battery={b}%"));
    }
    if let Some(c) = &a.charging {
        out.push(format!("charging={c}"));
    }
    if let Some(s) = a.speed {
        out.push(format!("{s}Mbit/s"));
    }
    if let Some(p) = a.power {
        out.push(format!("{p}mA"));
    }
    if !a.can.is_empty() {
        out.push(format!("can={}", a.can.join(",")));
    }
    if let Some(c) = &a.chip {
        out.push(format!("chip={c}"));
    }
    out.join(" ")
}

fn show_here(output: &str, seconds: u32) -> Result<(), String> {
    let overlay = std::env::var_os("HYPRSEAT_OVERLAY")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| Some(p.parent()?.join("hyprseat-overlay")))
        })
        .ok_or("hyprseat-overlay was not found")?;
    let st = std::process::Command::new(&overlay)
        .args(["--title", "seat0", "--output", output, "--seconds"])
        .arg(seconds.to_string())
        .status()
        .map_err(|e| format!("{}: {e}", overlay.display()))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("{}: {st}", overlay.display()))
    }
}

fn doctor(socket: &std::path::Path, json: bool) -> Result<bool, String> {
    let mut r = Report {
        failed: false,
        json,
        checks: Vec::new(),
    };
    // SAFETY: plain query.
    let me = User::name_of(unsafe { libc::getuid() }).unwrap_or_default();
    match call(socket, Op::Hello) {
        Ok(h) => {
            let d = format!(
                "hyprseatd {}, API {}",
                h.daemon.unwrap_or_default(),
                h.version.unwrap_or_default()
            );
            r.ok("service", d.clone(), format!("{d} at {}", socket.display()));
            if h.updated == Some(true) {
                r.warn(
                    "service-updated",
                    "restart",
                    "hyprseatd was updated and still runs the old version: restart it when no seat runs (sudo systemctl restart hyprseatd)",
                );
            }
            r.check(
                "provider",
                h.provider == Some(true),
                "hyprseat provide",
                "this session provides its outputs (hyprseat provide)",
                "no display provider for you: add `exec-once = hyprseat provide` to your session",
            );
        }
        Err(e) => {
            r.fail("service", e.clone(), e);
        }
    }
    let policy = match Policy::load(std::path::Path::new(policy::PATH)) {
        Ok(p) => {
            r.ok("policy", policy::PATH, format!("policy {}", policy::PATH));
            Some(p)
        }
        Err(e) => {
            r.fail(
                "policy",
                format!("{}: {e}", policy::PATH),
                format!("policy {}: {e}", policy::PATH),
            );
            None
        }
    };
    if let Some(p) = &policy {
        r.check(
            "admin",
            p.admins.contains(&me),
            me.clone(),
            format!("{me} is an admin"),
            format!("{me} is not an admin of the policy"),
        );
        let missing: Vec<&String> = p
            .users
            .iter()
            .filter(|u| User::by_name(u).is_none())
            .collect();
        if p.users.is_empty() {
            r.warn(
                "seat-users",
                "",
                "the policy names no seat user: nobody may sign in on another seat yet",
            );
        } else if !missing.is_empty() {
            let m = missing
                .iter()
                .map(|u| u.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            r.fail(
                "seat-users",
                m.clone(),
                format!("seat users that do not exist: {m}"),
            );
        } else {
            let all = p.users.join(", ");
            r.ok("seat-users", all.clone(), format!("seat users {all}"));
        }
        match &p.greeter {
            None => r.warn(
                "greeter",
                "",
                "no greeter account: seats start only with --user",
            ),
            Some(g) => {
                r.check(
                    "greeter",
                    User::by_name(g).is_some(),
                    g.clone(),
                    format!("greeter account {g}"),
                    format!("greeter account {g} does not exist"),
                );
                let sddm = SddmConfig::system();
                let greeter = std::path::Path::new("/usr/bin/sddm-greeter-qt6");
                let theme = sddm.theme.as_ref().map(|t| {
                    t.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
                let detail = format!("SDDM, {}", theme.as_deref().unwrap_or("default"));
                if !greeter.exists() {
                    r.fail(
                        "login-screen",
                        detail,
                        "no /usr/bin/sddm-greeter-qt6 (package sddm)",
                    );
                } else {
                    match &sddm.theme {
                        Some(t) if !t.is_dir() => r.fail(
                            "login-screen",
                            detail,
                            format!("theme {} (/etc/sddm.conf) is missing", t.display()),
                        ),
                        Some(t) => r.ok(
                            "login-screen",
                            detail,
                            format!("login screen theme {}", t.display()),
                        ),
                        None => r.ok(
                            "login-screen",
                            detail,
                            "login screen theme: SDDM's built-in one",
                        ),
                    }
                }
            }
        }
    }
    let pam: Vec<&str> = ["hyprseat", "hyprseat-login"]
        .into_iter()
        .filter(|s| !std::path::Path::new("/etc/pam.d").join(s).exists())
        .collect();
    r.check(
        "pam",
        pam.is_empty(),
        if pam.is_empty() {
            "hyprseat, hyprseat-login".to_string()
        } else {
            pam.join(", ")
        },
        "PAM services /etc/pam.d/hyprseat, /etc/pam.d/hyprseat-login",
        format!(
            "no /etc/pam.d/{} (scripts/dev-install.sh)",
            pam.join(", /etc/pam.d/")
        ),
    );
    let hyprland = std::path::Path::new("/opt/hyprseat/bin/Hyprland");
    // it is built against the system's libraries: an upgrade can take one away before the package
    // is rebuilt, and then it does not start at all (the login screen falls back to another)
    let missing = hyprland
        .exists()
        .then(|| {
            std::process::Command::new(hyprland)
                .arg("--version")
                .output()
                .ok()
        })
        .flatten()
        .filter(|o| !o.status.success())
        .and_then(|o| missing_library(&String::from_utf8_lossy(&o.stderr)));
    r.check(
        "compositor",
        hyprland.exists() && missing.is_none(),
        hyprland.display().to_string(),
        format!("secondary compositor {}", hyprland.display()),
        match &missing {
            Some(lib) => format!(
                "{} cannot start, {lib} is gone (a system upgrade): rebuild and reinstall hyprseat-compositor-git; meanwhile no seat starts and the login screen lends nothing",
                hyprland.display()
            ),
            None => format!("no {}", hyprland.display()),
        },
    );
    let outputs = connected_outputs();
    let total = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("status").exists())
        .count();
    let detail = format!("{} / {total}", outputs.len());
    if outputs.len() > 1 {
        r.ok(
            "outputs",
            detail,
            format!("connected outputs: {}", outputs.join(", ")),
        );
    } else {
        r.warn(
            "outputs",
            detail,
            format!(
                "connected outputs: {} (a seat needs one more than the session keeps)",
                if outputs.is_empty() {
                    "none".into()
                } else {
                    outputs.join(", ")
                }
            ),
        );
    }
    if let Ok(d) = call(socket, Op::Devices) {
        let devices = d.devices.unwrap_or_default();
        let free: Vec<_> = devices
            .iter()
            .filter(|d| d.present && d.selectable && d.seat.is_none() && d.shared.is_empty())
            .collect();
        let input = |k: &str| free.iter().any(|d| d.kinds.iter().any(|x| x == k));
        let names = free
            .iter()
            .map(|d| format!("{} ({})", d.id, d.name))
            .collect::<Vec<_>>()
            .join(", ");
        let missing: Vec<&str> = [
            (!input("keyboard")).then_some("keyboard"),
            (!input("pointer") && !input("touchpad")).then_some("mouse"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !missing.is_empty() {
            r.warn(
                "free-input",
                names,
                format!(
                    "no free {}: a new seat needs one (plug it in, or move it from a seat)",
                    missing.join(" or ")
                ),
            );
        } else {
            r.ok(
                "free-input",
                names.clone(),
                format!("devices a seat could take: {names}"),
            );
        }
    }
    doctor_desktop(&mut r);
    if json {
        let out = serde_json::json!({
            "checks": r.checks,
            "versions": versions(),
        });
        println!("{out}");
    }
    Ok(!r.failed)
}

/// Each command: its words, and what it does in a line (`hyprseat help`; man 1 hyprseat says more).
/// `layout`: a line per screen, kept and as the seat's desktop has it now.
fn print_layout(l: &api::Layout) {
    let place = |mode: &str, position: &str, scale: &str, transform: u8| {
        format!(
            "{mode} at {position}, scale {scale}, rotated {}",
            u32::from(transform % 4) * 90
        )
    };
    let mut names: Vec<&String> = l
        .saved
        .keys()
        .chain(l.screens.iter().map(|s| &s.name))
        .collect();
    names.sort();
    names.dedup();
    if !l.live {
        println!(
            "{} is not running: the layout is put when it starts",
            l.seat
        );
    } else if !l.known {
        println!(
            "{}'s desktop cannot say which screens its configuration places",
            l.seat
        );
    }
    for name in names {
        let kept = l.saved.get(name).map_or("-".to_string(), |p| {
            place(
                p.mode.as_deref().unwrap_or("preferred"),
                p.position.as_deref().unwrap_or("auto"),
                p.scale.as_deref().unwrap_or("auto"),
                p.transform.unwrap_or(0),
            )
        });
        let now = l
            .screens
            .iter()
            .find(|s| &s.name == name)
            .map_or("-".to_string(), |s| {
                place(&s.mode, &s.position, &s.scale, s.transform)
            });
        let theirs = if l.configured.contains(name) {
            "\tits user's configuration places it"
        } else {
            ""
        };
        println!("{name}\tkept: {kept}\tnow: {now}{theirs}");
    }
}

const HELP: &[(&str, &str, &str)] = &[
    ("status", "status", "the seats: state, screens, user, devices"),
    ("devices", "devices", "USB devices, hubs and ports, Bluetooth keyboards and mice, and who holds them"),
    ("outputs", "outputs", "the screens, and the seat holding each"),
    ("identify", "identify [--seconds N] [--exclude <claim>]... [--held]", "press a key or move a mouse: it names that device (--held: also those of seats, and whose)"),
    ("notices", "notices", "what you were told in the last ten minutes: drives to unplug, your seat stopping..."),
    ("show", "show <output> [--seconds N]", "the name of its seat on that screen, for a few seconds"),
    ("lend", "lend <output>", "take a screen off your desktop, for the seats"),
    ("reclaim", "reclaim <output>", "put a screen back on your desktop, where it was"),
    ("start", "start <seat> --output <output>... --device <claim>... [--user <user>]", "a seat; without --user it shows the login screen"),
    ("stop", "stop [--grace N] <seat>", "end a seat: its devices come back to you (--grace: whoever is there gets N seconds to save)"),
    ("lock", "lock", "at a seat: lock your screen"),
    ("sign-out", "sign-out", "at a seat: end your desktop, back to the login screen"),
    ("assign", "assign <claim> <seat>", "move a device to a seat now, even in use"),
    ("unassign", "unassign <claim>", "give a device back to you"),
    ("share", "share <claim> <seat>[:ro]...", "share a device with the seats named (seat0: you)"),
    ("unshare", "unshare <claim>", "end a share: the device comes back to you"),
    ("media", "media", "the sticks mounted for seats and shares"),
    ("eject", "eject [--force] [--user <user> [--wait]] <claim>|<path>", "close your side of a stick (--user: theirs, for admins; --wait: tell them and wait for their files)"),
    ("mount", "mount <claim>", "open again a stick you ejected"),
    ("unlock", "unlock <claim> [<volume>]", "unlock an encrypted stick: asks its passphrase (or reads a line from standard input)"),
    ("format", "format <claim>|<path> [--fs exfat|vfat|ext4] [--label <name>] [--yes]", "erase a stick and make a new filesystem on it (exFAT by default)"),
    ("audio", "audio [<output> <seat>|seat0|follow]", "where each screen's sound goes, and send it elsewhere"),
    ("setups", "setups", "the saved setups (*: the one running)"),
    ("setup", "setup save <name> [--seat <seat>]... [--share <claim>]... [--audio <output>]... [--starts manual|login|outputs] | setup edit <name> [--rename <name>] [--starts ...] [--seat <seat>]... [--share <claim>]...|--no-shares [--audio <output>]...|--no-audio | setup apply|delete <name>", "save what runs, to come back to; by hand or by itself; edit keeps only the seats, shares and audio named"),
    ("settings", "settings [transition on|off] [notices on|off] [countdown on|off] [terminal <program>|auto]", "for the whole computer: the screen between a seat's desktops, the notices at the seats, the countdown at a seat asked to stop, the terminal of Hyprseat's desktop"),
    ("colour", "colour <seat> <1-16>", "the seat's colour, everywhere it shows"),
    ("layout", "layout <seat> [<output> [--mode WxH[@HZ]] [--at XxY] [--scale S] [--rotate 0|90|180|270] | <output> --forget]", "where the seat's screens go on its desktop (its user's own configuration wins for a screen it places); for admins and the user signed in there"),
    ("keyboard", "keyboard <seat> [<layout> [<variant>] | --forget]", "the seat's keyboard layout at its login screen and in Hyprseat's desktop (an XKB layout: it, us, de…; --forget: the computer's); for admins and the user signed in there"),
    ("watch", "watch", "a line each time something changes"),
    ("provide", "provide", "lend this session's screens to the seats (for the session's whole life)"),
    ("policy", "policy [add|remove <admin|user|greeter|lender> <name>]", "who may do what"),
    ("login-screen", "login-screen [on|off]", "this computer's login screen lending the seats their screens"),
    ("recover", "recover", "give back what no seat holds"),
    ("doctor", "doctor [--json]", "check the system (changes nothing); --json for programs, with the versions"),
    ("report", "report [<file>]", "write what to attach to a bug report (hyprseat-report.txt): versions, doctor, devices, the service's last log lines; no names, home folders or addresses"),
    ("pieces", "pieces [--conf]", "what Hyprseat's interface adds to Hyprland while it runs, in Lua (--conf: hyprland.conf), to put in your own configuration"),
    ("help", "help [<command>]", "this, or one command's"),
];

/// `hyprseat help [<command>]`.
fn help(command: Option<&str>) -> Result<(), String> {
    match command {
        None => {
            println!("usage: hyprseat [--socket PATH] <command> [<args>]\n");
            for (_, words, what) in HELP {
                println!("  {words}\n      {what}");
            }
            println!(
                "\nA claim is <port>:<vendor>:<product> for one device (a hub with everything on it), or\n\
                 <port> for whatever is plugged in there. More: man hyprseat."
            );
        }
        Some(c) => {
            let (_, words, what) = HELP
                .iter()
                .find(|(name, _, _)| *name == c)
                .ok_or(format!("unknown command {c}"))?;
            println!("hyprseat {words}\n    {what}");
        }
    }
    Ok(())
}

fn run(args: Vec<String>) -> Result<(), String> {
    let mut args = args.into_iter().peekable();
    let mut socket = PathBuf::from(api::SOCKET);
    if args.peek().map(String::as_str) == Some("--socket") {
        args.next();
        socket = args.next().ok_or("--socket needs a path")?.into();
    }
    let Some(cmd) = args.next() else {
        help(None)?;
        return Err("which command?".into());
    };
    match cmd.as_str() {
        "help" | "--help" | "-h" => help(args.next().as_deref())?,
        "version" | "--version" | "-V" => println!("hyprseat {}", env!("CARGO_PKG_VERSION")),
        "status" => {
            let seats = call(&socket, Op::Status)?.seats.unwrap_or_default();
            if seats.is_empty() {
                println!("no secondary seats");
            }
            for s in seats {
                if s.hidden {
                    // someone else's seat: whether someone is in, not who
                    let who = match s.state.as_str() {
                        "greeter" => "free",
                        "running" => "in use",
                        _ => "-",
                    };
                    println!(
                        "{}\t{}\t-\t{who}\t-\t#{} colour {}",
                        s.seat, s.state, s.number, s.colour
                    );
                    continue;
                }
                let stopping = s
                    .stopping
                    .map(|t| format!("\tstops in {} s", t.saturating_sub(now())))
                    .unwrap_or_default();
                println!(
                    "{}\t{}\t{}\tuser {}\t{}\t#{} colour {}{stopping}",
                    s.seat,
                    s.state,
                    s.outputs.join(","),
                    s.user,
                    s.devices.join(" "),
                    s.number,
                    s.colour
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
                let kinds = if d.kinds.is_empty() {
                    "-".to_string()
                } else {
                    d.kinds.join(",")
                };
                let place = if d.present {
                    d.removable.as_str()
                } else {
                    "unplugged"
                };
                let more = d.about.as_ref().map(about_text).unwrap_or_default();
                println!(
                    "{}\t{place}\t{sel}\t{kinds}\t{seat}\t{}\t{more}",
                    d.id, d.name
                );
            }
        }
        "outputs" => {
            for o in call(&socket, Op::Outputs)?.outputs.unwrap_or_default() {
                let state = match (o.connected, o.enabled) {
                    (false, _) => "disconnected",
                    (true, true) => "on",
                    (true, false) => "off",
                };
                let monitor = [o.maker.as_str(), o.model.as_str()]
                    .iter()
                    .filter(|s| !s.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" ");
                println!(
                    "{}\t{}\t{state}\t{}\t{}\t{}",
                    o.name,
                    o.card,
                    o.mode.unwrap_or_else(|| "-".into()),
                    o.seat
                        .map(|s| format!("seat {s}"))
                        .unwrap_or_else(|| "-".into()),
                    if monitor.is_empty() {
                        "-".into()
                    } else {
                        monitor
                    },
                );
            }
        }
        "show" => {
            let output = args.next().ok_or("show needs an output")?;
            let seconds = match (args.next().as_deref(), args.next()) {
                (None, _) => None,
                (Some("--seconds"), Some(v)) => {
                    Some(v.parse().map_err(|_| format!("bad --seconds {v}"))?)
                }
                (Some(a), _) => return Err(format!("unknown argument {a}")),
            };
            let all = call(&socket, Op::Outputs)?.outputs.unwrap_or_default();
            let Some(o) = all.iter().find(|o| o.name == output) else {
                // not listed to everyone (another seat's): the service says why not
                if !sees_all(&socket) {
                    call(&socket, Op::Show { output, seconds })?;
                    return Ok(());
                }
                return Err(format!("no output {output} (see hyprseat outputs)"));
            };
            if o.enabled && o.seat.is_none() {
                show_here(&output, seconds.unwrap_or(5))?;
            } else if o.seat.is_some() || o.connected {
                // a seat's, or a free screen the service lights for a moment
                call(&socket, Op::Show { output, seconds })?;
            } else {
                return Err(format!("nothing is plugged into {output}"));
            }
        }
        "lend" => {
            let output = args.next().ok_or("lend needs an output")?;
            desktop::lend(&output)?;
            println!("{output} left your desktop: a seat can use it now");
        }
        "reclaim" => {
            let output = args.next().ok_or("reclaim needs an output")?;
            // a seat on it would lose its picture; without the service, no seat runs
            if let Ok(r) = call(&socket, Op::Outputs) {
                let all = r.outputs.unwrap_or_default();
                if let Some(seat) = all
                    .iter()
                    .find(|o| o.name == output)
                    .and_then(|o| o.seat.as_ref())
                {
                    return Err(format!("{output} is {seat}'s: stop {seat} first"));
                }
            }
            desktop::reclaim(&output)?;
            println!("{output} is on your desktop again");
        }
        "lock" => desktop::lock()?,
        "sign-out" => desktop::sign_out()?,
        // for the user services: exits 1 (skipped, not failed) at a seat
        "on-main-seat" => {
            if !desktop::on_main_seat() {
                std::process::exit(1);
            }
        }
        "watch" => {
            let sock = unix::connect(&socket)
                .map_err(|e| format!("cannot reach hyprseatd at {}: {e}", socket.display()))?;
            call_on(&sock, Op::Watch)?;
            loop {
                let d = unix::recv(&sock, api::MAX_MESSAGE, None).map_err(|e| e.to_string())?;
                if d.hangup() {
                    return Err("hyprseatd hung up".into());
                }
                let e: api::Event =
                    serde_json::from_slice(&d.data).map_err(|e| format!("bad event: {e}"))?;
                println!("{}", e.event);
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
            let mut grace = None;
            let mut seat = args.next().ok_or("stop needs a seat name")?;
            if seat == "--grace" {
                let v = args.next().ok_or("--grace needs seconds")?;
                grace = Some(v.parse().map_err(|_| format!("bad --grace {v}"))?);
                seat = args.next().ok_or("stop needs a seat name")?;
            }
            let r = call(
                &socket,
                Op::Stop {
                    seat: seat.clone(),
                    grace,
                },
            )?;
            match r.until {
                Some(t) => println!(
                    "seat {seat} stops in {} s, or when its user signs out",
                    t.saturating_sub(now())
                ),
                None => println!("seat {seat} stopped"),
            }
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
                let space = match (m.used, m.size) {
                    (Some(u), Some(s)) => format!("{}/{}", gb(u), gb(s)),
                    _ => "-".into(),
                };
                println!(
                    "{}\t{}\t{}\t{}\t{space}",
                    m.device, m.dev, m.fstype, m.label
                );
                for d in m.doors {
                    let ro = if d.readonly { "\tread-only" } else { "" };
                    println!("\t{}\t{}{ro}", d.user, d.path);
                }
                for u in m.ejected {
                    println!("\t{u}\tejected");
                }
                if m.locked {
                    println!("\t-\tlocked");
                }
            }
        }
        "eject" => {
            let (mut force, mut wait, mut user) = (false, false, None);
            let mut device = args.next().ok_or("eject needs a device")?;
            loop {
                match device.as_str() {
                    "--force" => force = true,
                    "--wait" => wait = true,
                    "--user" => user = Some(args.next().ok_or("--user needs a name")?),
                    _ => break,
                }
                device = args.next().ok_or("eject needs a device")?;
            }
            if wait && user.is_none() {
                return Err("--wait is for --user: your own files you close yourself".into());
            }
            if device.starts_with('/') {
                device = device_at(&socket, &device)?;
            }
            // not one of the programs keeping it busy (a file manager runs us in the folder)
            let _ = std::env::set_current_dir("/");
            let r = call(
                &socket,
                Op::Eject {
                    device: device.clone(),
                    force,
                    user: user.clone(),
                    wait,
                },
            )?;
            if r.waiting == Some(true) {
                for o in r.open.unwrap_or_default() {
                    println!("{}\t{} ({})", o.path, o.program, o.pid);
                }
                println!(
                    "{} was told; {device} is ejected once these are closed",
                    user.unwrap_or_default()
                );
                return Ok(());
            }
            let unplug = r.unplug.unwrap_or_default();
            if unplug.is_empty() {
                println!("{device} closed for you; others still use it");
            } else {
                println!("{device} closed: nobody uses it, it can be unplugged");
            }
        }
        "mount" => {
            let device = args.next().ok_or("mount needs a device")?;
            let media = call(
                &socket,
                Op::Mount {
                    device: device.clone(),
                },
            )?
            .media
            .unwrap_or_default();
            for m in media {
                for d in m.doors {
                    println!("{}\t{}", m.dev, d.path);
                }
            }
        }
        "unlock" => {
            let device = args.next().ok_or("unlock needs a device")?;
            let volume = args.next();
            let passphrase = read_secret(&format!("Passphrase for {device}: "))?;
            let media = call(
                &socket,
                Op::Unlock {
                    device: device.clone(),
                    volume,
                    passphrase: api::Passphrase(passphrase),
                },
            )?
            .media
            .unwrap_or_default();
            for m in media {
                for d in m.doors {
                    println!("{}\t{}", m.dev, d.path);
                }
            }
        }
        "format" => {
            let (mut fs, mut label, mut yes, mut device) = (None, None, false, None);
            while let Some(a) = args.next() {
                match a.as_str() {
                    "--fs" => fs = Some(args.next().ok_or("--fs needs exfat, vfat or ext4")?),
                    "--label" => label = Some(args.next().ok_or("--label needs a name")?),
                    "--yes" => yes = true,
                    _ if device.is_none() => device = Some(a),
                    _ => return Err(format!("unknown argument {a}")),
                }
            }
            let mut device = device.ok_or("format needs a device")?;
            if device.starts_with('/') {
                device = device_at(&socket, &device)?;
            }
            if !yes {
                // SAFETY: plain query.
                if unsafe { libc::isatty(0) } != 1 {
                    return Err(
                        "format erases everything on it: --yes, when not asked at a terminal"
                            .into(),
                    );
                }
                eprint!("Everything on {device} is erased. Type yes to go on: ");
                let mut line = String::new();
                std::io::stdin()
                    .read_line(&mut line)
                    .map_err(|e| e.to_string())?;
                if line.trim() != "yes" {
                    return Err("not formatted".into());
                }
            }
            let _ = std::env::set_current_dir("/");
            call(
                &socket,
                Op::Format {
                    device: device.clone(),
                    fs,
                    label,
                },
            )?;
            println!("{device} formatted");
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
        "setups" => {
            let r = call(&socket, Op::Setups)?;
            let list = r.setups.unwrap_or_default();
            if list.is_empty() && !sees_all(&socket) {
                println!("only admins see the setups: they say who sits where");
            }
            for s in list {
                let mark = if r.current.as_deref() == Some(s.name.as_str()) {
                    "*"
                } else {
                    " "
                };
                let seats: Vec<&str> = s.seats.iter().map(|x| x.seat.as_str()).collect();
                println!(
                    "{mark} {}\t{}\t{}\t{}",
                    s.name,
                    s.starts,
                    s.owner,
                    if seats.is_empty() {
                        "no seats".into()
                    } else {
                        seats.join(",")
                    }
                );
            }
        }
        "setup" => {
            let verb = args
                .next()
                .ok_or("setup needs save, edit, apply or delete")?;
            let name = args.next().ok_or(format!("setup {verb} needs a name"))?;
            let op = match verb.as_str() {
                "apply" => Op::SetupApply { name: name.clone() },
                "delete" => Op::SetupDelete { name: name.clone() },
                "save" => {
                    let (mut seats, mut shares, mut audio) = (None, Vec::new(), Vec::new());
                    let mut starts = "manual".to_string();
                    let mut named = false;
                    while let Some(a) = args.next() {
                        let v = args.next().ok_or(format!("{a} needs a value"))?;
                        named |= a != "--starts";
                        match a.as_str() {
                            "--seat" => seats.get_or_insert_with(Vec::new).push(v),
                            "--share" => shares.push(v),
                            "--audio" => audio.push(v),
                            "--starts" => starts = v,
                            _ => return Err(format!("unknown argument {a}")),
                        }
                    }
                    if !named {
                        // everything that runs
                        let st = call(&socket, Op::Status)?;
                        seats = Some(
                            st.seats
                                .unwrap_or_default()
                                .into_iter()
                                .map(|s| s.seat)
                                .collect(),
                        );
                        shares = call(&socket, Op::Devices)?
                            .devices
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|d| !d.shared.is_empty())
                            .map(|d| d.id)
                            .collect();
                        audio = call(
                            &socket,
                            Op::Audio {
                                output: None,
                                to: None,
                            },
                        )
                        .map(|r| r.audio.unwrap_or_default())
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|a| a.detached)
                        .map(|a| a.output)
                        .collect();
                    }
                    Op::SetupSave {
                        name: name.clone(),
                        seats: seats.unwrap_or_default(),
                        shares,
                        audio,
                        starts,
                    }
                }
                "edit" => {
                    let (mut rename, mut starts) = (None, None);
                    let (mut seats, mut shares, mut audio) = (None, None, None);
                    while let Some(a) = args.next() {
                        if a == "--no-shares" || a == "--no-audio" {
                            *if a == "--no-shares" {
                                &mut shares
                            } else {
                                &mut audio
                            } = Some(Vec::new());
                            continue;
                        }
                        let v = args.next().ok_or(format!("{a} needs a value"))?;
                        match a.as_str() {
                            "--rename" => rename = Some(v),
                            "--starts" => starts = Some(v),
                            "--seat" => seats.get_or_insert_with(Vec::new).push(v),
                            "--share" => shares.get_or_insert_with(Vec::new).push(v),
                            "--audio" => audio.get_or_insert_with(Vec::new).push(v),
                            _ => return Err(format!("unknown argument {a}")),
                        }
                    }
                    Op::SetupEdit {
                        name: name.clone(),
                        rename,
                        starts,
                        seats,
                        shares,
                        audio,
                    }
                }
                v => return Err(format!("unknown setup command {v}")),
            };
            let r = call(&socket, op)?;
            match verb.as_str() {
                "save" => println!("setup {name} saved"),
                "edit" => println!("setup {name} changed"),
                "delete" => println!("setup {name} deleted"),
                _ => {
                    let problems = r.problems.unwrap_or_default();
                    for p in &problems {
                        eprintln!("hyprseat: {p}");
                    }
                    if !problems.is_empty() {
                        return Err(format!("setup {name}: not all of it could be done"));
                    }
                    println!("setup {name} applied");
                }
            }
        }
        "identify" => {
            let (mut exclude, mut seconds, mut held) = (Vec::new(), None, false);
            while let Some(a) = args.next() {
                if a == "--held" {
                    held = true;
                    continue;
                }
                let v = args.next().ok_or(format!("{a} needs a value"))?;
                match a.as_str() {
                    "--exclude" => exclude.push(v),
                    "--seconds" => {
                        seconds = Some(v.parse().map_err(|_| format!("bad --seconds {v}"))?)
                    }
                    _ => return Err(format!("unknown argument {a}")),
                }
            }
            eprintln!("hyprseat: press a key or move the device you mean");
            let op = Op::Identify {
                exclude,
                seconds,
                held,
            };
            match call(&socket, op)?.identified {
                Some(i) => {
                    let whose = match (&i.seat, i.shared.is_empty()) {
                        (Some(s), _) => format!("seat {s}"),
                        (None, false) => format!("shared {}", i.shared.join(",")),
                        (None, true) => "-".into(),
                    };
                    println!("{}\t{}\t{whose}\t{}", i.device, i.kind, i.name)
                }
                None => return Err("nothing was used in time".into()),
            }
        }
        "settings" => {
            let (mut transition, mut notices, mut countdown) = (None, None, None);
            let mut terminal = None;
            while let Some(k) = args.next() {
                if k == "terminal" {
                    let t = args.next().ok_or("terminal needs a program, or auto")?;
                    terminal = Some(if t == "auto" { String::new() } else { t });
                    continue;
                }
                let v = match args.next().as_deref() {
                    Some("on") => true,
                    Some("off") => false,
                    _ => return Err(format!("{k} needs on or off")),
                };
                match k.as_str() {
                    "transition" => transition = Some(v),
                    "notices" => notices = Some(v),
                    "countdown" => countdown = Some(v),
                    _ => {
                        return Err(format!(
                            "unknown setting {k} (transition, notices, countdown, terminal)"
                        ))
                    }
                }
            }
            let r = call(
                &socket,
                Op::Settings {
                    transition,
                    notices,
                    countdown,
                    hue: None,
                    terminal,
                },
            )?;
            let s = r.settings.unwrap_or_default();
            let on = |b: bool| if b { "on" } else { "off" };
            println!("transition\t{}", on(s.transition));
            println!("notices\t{}", on(s.notices));
            println!("countdown\t{}", on(s.countdown));
            let installed = r.terminals.unwrap_or_default();
            match s.terminal {
                Some(t) => println!("terminal\t{t}"),
                None => println!(
                    "terminal\tauto ({})",
                    installed.first().map_or("none installed", String::as_str)
                ),
            }
        }
        "keyboard" => {
            let seat = args.next().ok_or("keyboard needs a seat")?;
            let (mut layout, mut variant, mut forget) = (None, None, false);
            for a in args.by_ref() {
                match a.as_str() {
                    "--forget" => forget = true,
                    _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
                    _ if layout.is_none() => layout = Some(a),
                    _ if variant.is_none() => variant = Some(a),
                    _ => return Err("keyboard <seat> [<layout> [<variant>] | --forget]".into()),
                }
            }
            let k = call(
                &socket,
                Op::Keyboard {
                    seat,
                    layout,
                    variant,
                    forget,
                },
            )?
            .keyboard
            .ok_or("no answer about the keyboard")?;
            let name = |k: &api::SeatKeyboard| match k.variant.as_str() {
                "" => k.layout.clone(),
                v => format!("{} ({v})", k.layout),
            };
            match &k.kept {
                Some(kept) => println!("kept\t{}", name(kept)),
                None => println!("kept\tthe computer's ({})", name(&k.computer)),
            }
            println!(
                "now\t{}",
                match k.now.as_str() {
                    "login-screen" => "its login screen takes it",
                    "hyprseats-desktop" => "Hyprseat's desktop takes it",
                    "theirs" => "its user's own configuration says the keyboard",
                    _ => "not running: put when it starts",
                }
            );
        }
        "layout" => {
            let seat = args.next().ok_or("layout needs a seat")?;
            let layout = |output, place, forget| Op::Layout {
                seat: seat.clone(),
                output,
                place,
                forget,
            };
            let l = match args.next() {
                None => call(&socket, layout(None, None, false))?.layout,
                Some(output) => {
                    let now = call(&socket, layout(None, None, false))?.layout;
                    let mut place = now
                        .and_then(|l| l.saved.get(&output).cloned())
                        .unwrap_or_default();
                    let mut forget = false;
                    while let Some(a) = args.next() {
                        let mut value = || args.next().ok_or(format!("{a} needs a value"));
                        match a.as_str() {
                            "--mode" => place.mode = Some(value()?),
                            "--at" => place.position = Some(value()?),
                            "--scale" => place.scale = Some(value()?),
                            "--rotate" => {
                                let v = value()?;
                                place.transform = Some(match v.as_str() {
                                    "0" => 0,
                                    "90" => 1,
                                    "180" => 2,
                                    "270" => 3,
                                    _ => {
                                        return Err(format!("bad --rotate {v}: 0, 90, 180 or 270"))
                                    }
                                })
                            }
                            "--forget" => forget = true,
                            _ => return Err(format!("unknown argument {a}")),
                        }
                    }
                    let place = (!forget).then_some(place);
                    call(&socket, layout(Some(output), place, forget))?.layout
                }
            }
            .unwrap_or_default();
            print_layout(&l);
        }
        "colour" => {
            let seat = args.next().ok_or("colour needs a seat")?;
            let v = args.next().ok_or("colour needs a number, 1 to 16")?;
            let colour = v.parse().map_err(|_| format!("bad colour {v}"))?;
            call(
                &socket,
                Op::SeatColour {
                    seat: seat.clone(),
                    colour,
                },
            )?;
            println!("seat {seat}: colour {colour}");
        }
        "notices" => {
            for n in call(&socket, Op::Notices)?.notices.unwrap_or_default() {
                let mut what = vec![n.kind.clone()];
                what.extend(n.seat.map(|s| format!("seat {s}")));
                if !n.name.is_empty() {
                    what.push(n.name.clone());
                }
                what.extend(n.by.map(|b| format!("by {b}")));
                what.extend(n.until.map(|t| format!("in {} s", t.saturating_sub(now()))));
                what.extend(n.readonly.filter(|r| *r).map(|_| "read-only".to_string()));
                if !n.files.is_empty() {
                    what.push(n.files.join(", "));
                }
                println!("{}\t{}", n.at, what.join("\t"));
            }
        }
        "recover" => {
            let done = call(&socket, Op::Recover)?.recovered.unwrap_or_default();
            if done.is_empty() {
                println!("nothing to recover");
            }
            for d in done {
                println!("{d}");
            }
        }
        "pieces" => {
            let conf = match args.next().as_deref() {
                None => false,
                Some("--conf") => true,
                Some(a) => return Err(format!("unknown argument {a}")),
            };
            pieces(conf);
        }
        "doctor" => {
            let json = match args.next().as_deref() {
                None => false,
                Some("--json") => true,
                Some(a) => return Err(format!("unknown argument {a}")),
            };
            if !doctor(&socket, json)? && !json {
                return Err("something is missing (FAIL above)".into());
            }
        }
        "report" => {
            let file = args.next().unwrap_or_else(|| "hyprseat-report.txt".into());
            if let Some(a) = args.next() {
                return Err(format!("unknown argument {a}"));
            }
            report(&socket, &file)?;
        }
        "login-screen" => {
            let r = match args.next().as_deref() {
                None => call(&socket, Op::Hello)?,
                Some(v @ ("on" | "off")) => call(&socket, Op::LoginScreen { on: v == "on" })?,
                Some(v) => return Err(format!("unknown login-screen command {v} (on, off)")),
            };
            println!(
                "{}",
                match r.login_screen {
                    Some(true) => "on: the login screen lends the seats their screens (from the next time it starts)",
                    Some(false) => "off: SDDM's own login screen",
                    None => "this service leaves the login screen alone",
                }
            );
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
        _ => return Err(format!("unknown command {cmd} (hyprseat help)")),
    }
    Ok(())
}

fn main() -> ExitCode {
    // `hyprseat devices | head` ends quietly, as a command line program does (Rust ignores
    // SIGPIPE, and printing to a closed pipe panics); the sockets send with MSG_NOSIGNAL
    // SAFETY: restoring a signal's default disposition, before any other thread exists.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hyprseat: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `hyprseat report [<file>]`: what to attach to a bug report. Who uses the computer stays out of
/// it (`report::Scrub`): what it reads is the same for any user, and nothing needs root.
fn report(socket: &std::path::Path, file: &str) -> Result<(), String> {
    use hyprseatd::report;
    let run = |prog: &str, args: &[&str]| {
        Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout).into_owned()
                    + &String::from_utf8_lossy(&o.stderr)
            })
            .unwrap_or_else(|e| format!("{prog}: {e}\n"))
    };
    let first = |s: String| s.lines().next().unwrap_or_default().to_string();
    let mut t = String::from(
        "# Hyprseat report\n\nAccount names, home folders, this computer's name and hardware \
         addresses are replaced (<user>, <home>, <host>, <address>). Read it before you attach \
         it.\n\n## Versions\n",
    );
    t += &format!("hyprseat {}\n", env!("CARGO_PKG_VERSION"));
    let hello = call(socket, Op::Hello);
    t += &match &hello {
        Ok(h) => format!(
            "hyprseatd {} (API {})\n",
            h.daemon.clone().unwrap_or_default(),
            h.version.unwrap_or_default()
        ),
        Err(e) => format!("hyprseatd: {e}\n"),
    };
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let os = os
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .unwrap_or("?")
        .trim_matches('"');
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    t += &format!("{os}, Linux {}\n", kernel.trim());
    t += &format!(
        "Hyprland (Hyprseat's): {}\n",
        first(run("/opt/hyprseat/bin/Hyprland", &["--version"]))
    );
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let socket_arg = socket.to_string_lossy().into_owned();
    t += "\n## hyprseat doctor\n";
    t += &run(
        &me.to_string_lossy(),
        &["--socket", socket_arg.as_str(), "doctor"],
    );
    t += "\n## Graphics cards and connectors\n";
    t += &report::gpus(std::path::Path::new("/sys"));
    t += "\n## USB and Bluetooth devices\n";
    t += &report::devices(&hyprseatd::input::Host::real());
    t += "\n## Policy, seats, setups (how many)\n";
    match Policy::load(std::path::Path::new(policy::PATH)) {
        Ok(p) => {
            t += &format!(
                "admins {}, seat users {}, lenders {}, greeter {}, allowed ports {}\n",
                p.admins.len(),
                p.users.len(),
                p.lenders.len(),
                if p.greeter.is_some() { "yes" } else { "no" },
                p.allow_ports.len()
            )
        }
        Err(e) => t += &format!("policy: {e}\n"),
    }
    if hello.is_ok() {
        if let Ok(st) = call(socket, Op::Status) {
            let mut states: Vec<String> = st
                .seats
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.state)
                .collect();
            states.sort();
            t += &format!("seats {}: {}\n", states.len(), states.join(", "));
        }
        if let Ok(r) = call(socket, Op::Setups) {
            t += &format!("setups {}\n", r.setups.unwrap_or_default().len());
        }
    }
    t += "\n## hyprseatd's last log lines\n";
    t += &run(
        "journalctl",
        &[
            "-q",
            "-u",
            "hyprseatd",
            "-n",
            "200",
            "--no-pager",
            "-o",
            "short-iso",
        ],
    );
    let t = report::Scrub::system().apply(&t);
    std::fs::write(file, t).map_err(|e| format!("{file}: {e}"))?;
    println!("{file}: read it, then attach it to the bug report");
    Ok(())
}

/// The library the dynamic loader could not find, from a program's standard error.
fn missing_library(stderr: &str) -> Option<String> {
    let rest = stderr
        .split("error while loading shared libraries: ")
        .nth(1)?;
    let lib = rest.split(':').next()?.trim();
    (!lib.is_empty()).then(|| lib.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_missing_library() {
        assert_eq!(
            missing_library("/opt/hyprseat/bin/Hyprland: error while loading shared libraries: libdisplay-info.so.3: cannot open shared object file: No such file or directory\n").as_deref(),
            Some("libdisplay-info.so.3")
        );
        assert_eq!(missing_library("Segmentation fault"), None);
    }

    use super::*;

    #[test]
    fn pieces_as_lines() {
        let all = pieces_on(&serde_json::json!({}));
        let lua = pieces_text(&all, true, "qs -c hyprseat ipc call hyprseat");
        assert_eq!(lua.len(), 5);
        assert!(lua[0].contains("no_anim = true"), "{}", lua[0]);
        assert!(
            lua[3].starts_with(
                r#"hl.bind("SUPER + ALT + P", hl.dsp.exec_cmd("qs -c hyprseat ipc call hyprseat panel")"#
            ),
            "{}",
            lua[3]
        );
        let conf = pieces_text(&all, false, "qs");
        assert_eq!(
            conf[4],
            "bindd = SUPER ALT, H, Hyprseat: open the window, exec, qs window seats"
        );
        let some = pieces_on(
            &serde_json::json!({"piece_blur": false, "piece_keys": false, "key_panel": "CTRL ALT, K"}),
        );
        assert_eq!(pieces_text(&some, true, "qs").len(), 2);
        let keys = pieces_on(&serde_json::json!({"key_panel": "CTRL ALT, K"}));
        assert!(pieces_text(&keys, true, "qs")[3].contains(r#""CTRL + ALT + K""#));
    }
}
