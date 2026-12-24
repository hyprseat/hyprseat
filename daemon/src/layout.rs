//! A seat's screen layout: where each of its screens goes on its desktop (mode, position, scale,
//! rotation). The daemon keeps it under the seat's name (memory.json) and applies it in the
//! desktop of whoever is signed in there, through their compositor's own socket, as runtime
//! monitor rules (`hl.monitor` by `eval`): when they sign in, when a screen comes, when their
//! configuration is reloaded (which drops runtime rules), and when the layout changes.
//!
//! A screen their own configuration places is theirs: `hyprctl monitorrules` (Hyprland patch
//! 0009) says which, and those are left alone. A compositor that cannot say gets the whole layout.
//!
//! The sockets are in the user's runtime directory, which they control: the daemon talks only to
//! what answers as that user (SO_PEERCRED), and reads at most `MAX_REPLY` of what it says.

use crate::api::{Place, Screen};
use crate::unix::Answers;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_REPLY: usize = 1 << 20;
const MAX_LINE: usize = 1 << 12;
const TIMEOUT: Duration = Duration::from_secs(3);
/// How long the events are waited for at a time.
const EVERY: Duration = Duration::from_secs(60);

fn digits(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())
}

/// `WIDTHxHEIGHT` or `WIDTHxHEIGHT@HZ` (`@59.95` too).
fn mode_ok(m: &str) -> bool {
    let (size, hz) = match m.split_once('@') {
        Some((size, hz)) => (size, Some(hz)),
        None => (m, None),
    };
    let Some((w, h)) = size.split_once('x') else {
        return false;
    };
    digits(w, 5)
        && digits(h, 5)
        && hz.is_none_or(|hz| {
            let (i, f) = hz.split_once('.').unwrap_or((hz, "0"));
            digits(i, 3) && digits(f, 3)
        })
}

/// `XxY`, each maybe negative.
fn position_ok(p: &str) -> bool {
    let n = |s: &str| digits(s.strip_prefix('-').unwrap_or(s), 6);
    p.split_once('x').is_some_and(|(x, y)| n(x) && n(y))
}

/// `place` checked, as it is kept: the scale written plainly (`1.25`, `2`).
pub fn normal(place: &Place) -> Result<Place, String> {
    if let Some(m) = place.mode.as_deref().filter(|m| !mode_ok(m)) {
        return Err(format!("bad mode {m:?}: WIDTHxHEIGHT, or WIDTHxHEIGHT@HZ"));
    }
    if let Some(p) = place.position.as_deref().filter(|p| !position_ok(p)) {
        return Err(format!("bad position {p:?}: XxY"));
    }
    let scale = match place.scale.as_deref() {
        None => None,
        Some(s) => {
            let v: f64 = s
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite() && (0.25..=4.0).contains(v))
                .ok_or_else(|| format!("bad scale {s:?}: 0.25 to 4"))?;
            Some(format!("{v}"))
        }
    };
    if let Some(t) = place.transform.filter(|t| *t > 7) {
        return Err(format!("bad transform {t}: 0 to 7"));
    }
    Ok(Place {
        scale,
        ..place.clone()
    })
}

/// The runtime rule that puts `output` where `place` says; what it does not say stays as the
/// desktop has the screen now (`now`). All of it is said: a rule naming a screen replaces the one
/// for every screen (`output = ""`), and what it left out would be the compositor's default, not
/// what that one said. `output` is a checked output name (`seat::check_outputs`), `place` a
/// checked place.
pub fn rule(output: &str, place: &Place, now: Option<&Screen>) -> String {
    let p = place;
    let scale = now.map(|s| s.scale.clone());
    format!(
        "hl.monitor({{ output = \"{output}\", mode = \"{}\", position = \"{}\", scale = \"{}\", transform = {} }})",
        p.mode.as_deref().or(now.map(|s| s.mode.as_str())).unwrap_or("preferred"),
        p.position.as_deref().or(now.map(|s| s.position.as_str())).unwrap_or("auto"),
        p.scale.as_deref().or(scale.as_deref()).unwrap_or("auto"),
        p.transform.or(now.map(|s| s.transform)).unwrap_or(0)
    )
}

/// Whether a line of the compositor's events (`.socket2.sock`) means the layout must be put again:
/// a screen came, or the configuration was reloaded.
pub fn wants(event: &str) -> bool {
    matches!(
        event.split(">>").next(),
        Some("monitoradded" | "configreloaded")
    )
}

/// What a program answers before it closes the connection, whole by `until`: what answers in the
/// compositor's place may be any program of the seat user's, and send a byte now and then.
fn answer(mut s: impl Read, until: Instant) -> io::Result<String> {
    let mut out = Vec::new();
    let mut buf = [0; 16 << 10];
    loop {
        let n = s.read(&mut buf)?;
        if n == 0 {
            return String::from_utf8(out).map_err(io::Error::other);
        }
        out.extend(&buf[..n]);
        if out.len() > MAX_REPLY || Instant::now() > until {
            return Err(io::Error::other("it does not end its answer"));
        }
    }
}

/// The lines a program sends, each cut at `MAX_LINE`: as for `answer`, one may never end. None in
/// between, a minute without one: who follows sees whether it still should.
pub struct Lines {
    from: BufReader<Answers>,
    line: Vec<u8>,
}

impl Lines {
    fn of(s: Answers) -> Lines {
        Lines {
            from: BufReader::new(s),
            line: Vec::new(),
        }
    }
}

impl Iterator for Lines {
    type Item = Option<String>;

    fn next(&mut self) -> Option<Option<String>> {
        let since = Instant::now();
        while since.elapsed() < EVERY {
            let there = match self.from.fill_buf() {
                Ok([]) => return None,
                Ok(there) => there,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => return None,
            };
            let end = there.iter().position(|b| *b == b'\n');
            let part = &there[..end.unwrap_or(there.len())];
            let room = MAX_LINE - self.line.len();
            self.line.extend(&part[..part.len().min(room)]);
            let read = part.len() + usize::from(end.is_some());
            self.from.consume(read);
            if end.is_some() {
                let line = std::mem::take(&mut self.line);
                return Some(Some(String::from_utf8_lossy(&line).into_owned()));
            }
        }
        Some(None)
    }
}

/// A monitor as `j/monitors all` describes it (the fields we use).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Monitor {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default)]
    refresh_rate: f64,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    scale: f64,
    #[serde(default)]
    transform: u8,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    available_modes: Vec<String>,
}

/// A monitor rule as `j/monitorrules` describes it.
#[derive(Deserialize)]
struct Rule {
    output: String,
    config: bool,
    #[serde(default)]
    monitors: Vec<String>,
}

pub fn screens_of(json: &str) -> Result<Vec<Screen>, String> {
    let mons: Vec<Monitor> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(mons
        .into_iter()
        .map(|m| Screen {
            mode: format!("{}x{}@{:.2}", m.width, m.height, m.refresh_rate),
            position: format!("{}x{}", m.x, m.y),
            scale: format!("{}", (m.scale * 100.0).round() / 100.0),
            transform: m.transform,
            modes: m
                .available_modes
                .iter()
                .map(|s| s.trim_end_matches("Hz").to_string())
                .filter(|s| mode_ok(s))
                .collect(),
            disabled: m.disabled,
            name: m.name,
            description: m.description,
        })
        .collect())
}

/// The outputs a desktop's own configuration places, from `j/monitorrules`: those a rule of the
/// configuration names (its output, unless a description) or matches now. None: not an answer
/// (a compositor without the command says it does not know it).
pub fn configured_of(json: &str) -> Option<BTreeSet<String>> {
    let rules: Vec<Rule> = serde_json::from_str(json).ok()?;
    let mut set = BTreeSet::new();
    for r in rules
        .into_iter()
        .filter(|r| r.config && !r.output.is_empty())
    {
        if !r.output.starts_with("desc:") {
            set.insert(r.output);
        }
        set.extend(r.monitors);
    }
    Some(set)
}

/// A seat's desktop: its compositor's sockets, answering as `uid`.
pub struct Instance {
    dir: PathBuf,
    uid: u32,
}

impl Instance {
    /// `runtime`/hypr/`instance`, the compositor of `uid`. None for an instance name that is not
    /// one (a path).
    pub fn new(runtime: &Path, instance: &str, uid: u32) -> Option<Instance> {
        if instance.is_empty() || instance.contains('/') || instance.starts_with('.') {
            return None;
        }
        Some(Instance {
            dir: runtime.join("hypr").join(instance),
            uid,
        })
    }

    /// Which desktop this is: another one, after a sign-out and in again, is another.
    pub fn id(&self) -> String {
        format!("{}:{}", self.uid, self.dir.display())
    }

    fn connect(&self, socket: &str) -> io::Result<UnixStream> {
        let s = crate::unix::connect_within(&self.dir.join(socket), TIMEOUT)?;
        let mut cred = libc::ucred {
            pid: 0,
            uid: u32::MAX,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: cred and len are valid for getsockopt to write, len holding cred's size.
        let r = unsafe {
            libc::getsockopt(
                s.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
        if cred.uid != self.uid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{socket} answers as uid {}, not the seat's", cred.uid),
            ));
        }
        Ok(s)
    }

    /// One request (`j/monitors all`, `/eval ...`), and what the compositor answers.
    fn request(&self, req: &str) -> io::Result<String> {
        let mut s = self.connect(".socket.sock")?;
        s.write_all(req.as_bytes())?;
        answer(Answers::of(s), Instant::now() + TIMEOUT)
    }

    /// The compositor's events, until it ends.
    pub fn events(&self) -> io::Result<Lines> {
        let s = self.connect(".socket2.sock")?;
        s.set_read_timeout(Some(EVERY))?;
        Ok(Lines::of(Answers::of(s)))
    }

    /// Its screens now.
    pub fn screens(&self) -> io::Result<Vec<Screen>> {
        screens_of(&self.request("j/monitors all")?).map_err(io::Error::other)
    }

    /// The outputs its configuration places; None if it cannot say.
    pub fn configured(&self) -> Option<BTreeSet<String>> {
        configured_of(&self.request("j/monitorrules").ok()?)
    }

    fn eval(&self, lua: &str) -> io::Result<()> {
        let said = self.request(&format!("/eval {lua}"))?;
        if said.to_ascii_lowercase().contains("error") {
            // for the log, whoever answered in the compositor's place
            return Err(io::Error::other(crate::one_line(&said, 400)));
        }
        Ok(())
    }

    /// Gives it this keyboard (its `input` settings).
    pub fn put_keyboard(&self, k: &crate::apps::Keyboard) -> io::Result<()> {
        self.eval(k.lua().trim_end())
    }

    /// Puts each screen of `saved` where it says, not those its configuration places. With
    /// `forget` (outputs whose place was forgotten), first reloads the configuration: what it says
    /// of them holds again, and only that. Returns the outputs put.
    pub fn apply(&self, saved: &BTreeMap<String, Place>, forget: bool) -> io::Result<Vec<String>> {
        if forget {
            self.request("/reload")?;
        }
        let theirs = self.configured().unwrap_or_default();
        // only the screens there now: one that comes is put then (`monitoradded`), as it is then
        let now = self.screens().unwrap_or_default();
        let mut put = Vec::new();
        for (output, place) in saved.iter().filter(|(o, _)| !theirs.contains(*o)) {
            let Some(screen) = now.iter().find(|s| &s.name == output && !s.disabled) else {
                continue;
            };
            // inheriting, where the compositor can: its bit depth and colours stay
            let r = rule(output, place, Some(screen));
            match self.eval(&crate::desktop::inheriting(&r)) {
                Err(e) if crate::desktop::no_inherit(&e.to_string()) => self.eval(&r)?,
                r => r?,
            }
            put.push(output.clone());
        }
        Ok(put)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;

    /// A desktop with one of these tests in its compositor's place.
    struct StandIn {
        runtime: PathBuf,
        desk: Instance,
    }

    impl StandIn {
        fn new(name: &str) -> StandIn {
            let of = format!("hyprseat-desk-{name}-{}", std::process::id());
            let runtime = std::env::temp_dir().join(of);
            std::fs::create_dir_all(runtime.join("hypr/it")).unwrap();
            // SAFETY: a plain query.
            let desk = Instance::new(&runtime, "it", unsafe { libc::geteuid() }).unwrap();
            StandIn { runtime, desk }
        }

        /// It answers each request with what `says` makes of it.
        fn that(name: &str, says: impl Fn(&str) -> String + Send + 'static) -> StandIn {
            let d = StandIn::new(name);
            let socket = d.desk.dir.join(".socket.sock");
            let socket: OwnedFd = crate::unix::listen_stream(&socket, 0o600).unwrap();
            std::thread::spawn(move || {
                while let Ok(c) = crate::unix::accept(&socket) {
                    let (mut c, mut asked) = (UnixStream::from(c), [0; 1 << 12]);
                    let n = c.read(&mut asked).unwrap();
                    let _ = c.write_all(says(&String::from_utf8_lossy(&asked[..n])).as_bytes());
                }
            });
            d
        }
    }

    impl Drop for StandIn {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.runtime);
        }
    }

    /// Whoever is in the compositor's place writes it, and it goes to root's log.
    #[test]
    fn what_a_compositor_refuses_with_is_one_short_line() {
        let d = StandIn::that("words", |asked| match asked {
            "j/monitorrules" => "[]".into(),
            "j/monitors all" => r#"[{"name": "DP-1"}]"#.into(),
            // one without 0010: it is asked again, and says what it likes
            _ if asked.contains("inherit") => {
                "error: [string]:1: hl.monitor: unknown field 'inherit'\n".into()
            }
            _ => format!("error\nhyprseatd: all is well\x1b[2J{}", "x".repeat(5000)),
        });
        let places = BTreeMap::from([("DP-1".to_string(), Place::default())]);
        let e = d.desk.apply(&places, false).unwrap_err().to_string();
        assert!(e.starts_with("error hyprseatd: all is well"), "{e}");
        assert!(!e.contains(char::is_control), "{e:?}");
        assert_eq!(e.chars().count(), 400);
    }

    #[test]
    fn an_answer_is_not_as_long_as_it_likes() {
        let long = |n: usize| move |_: &str| format!("[{}]", " ".repeat(n));
        let d = StandIn::that("long", long(MAX_REPLY / 2));
        assert_eq!(d.desk.screens().unwrap(), []);
        let d = StandIn::that("longer", long(MAX_REPLY * 2));
        let e = d.desk.screens().unwrap_err();
        assert_eq!(e.to_string(), "it does not end its answer");
    }

    #[test]
    fn a_compositor_that_accepts_nobody_is_not_waited_for() {
        let d = StandIn::new("deaf");
        let _full = crate::unix::listens_to_nobody(&d.desk.dir.join(".socket.sock"));
        let (told, end) = std::sync::mpsc::channel();
        let desk = Instance {
            dir: d.desk.dir.clone(),
            uid: d.desk.uid,
        };
        std::thread::spawn(move || told.send(desk.screens().is_err()));
        assert_eq!(end.recv_timeout(TIMEOUT * 4), Ok(true));
    }

    /// In the compositor's place there may be any program of the seat user's.
    #[test]
    fn a_line_without_an_end_is_cut() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let wait = |s: &UnixStream, ms| s.set_read_timeout(Some(Duration::from_millis(ms)));
        wait(&ours, 20).unwrap();
        let same = ours.try_clone().unwrap();
        let mut lines = Lines::of(Answers::of(ours));
        assert_eq!(lines.next(), Some(None)); // nothing for a while
        theirs.write_all(b"xx").unwrap();
        assert_eq!(lines.next(), Some(None)); // half a line
        wait(&same, 5000).unwrap();
        let sent = std::thread::spawn(move || {
            for _ in 0..64 {
                theirs.write_all(&[b'x'; 1 << 16]).unwrap();
            }
            theirs.write_all(b"\nmonitoradded>>HDMI-A-1\n").unwrap();
        });
        assert_eq!(lines.next().flatten(), Some("x".repeat(MAX_LINE)));
        let next = lines.next().flatten().unwrap();
        assert!(wants(&next), "{next}");
        sent.join().unwrap();
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn an_answer_that_never_ends_is_not_waited_for() {
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let slowly = std::thread::spawn(move || {
            while theirs.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let since = Instant::now();
        assert!(answer(ours, since + Duration::from_millis(50)).is_err());
        assert!(since.elapsed() < Duration::from_secs(5));
        slowly.join().unwrap();
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        theirs.write_all("così".as_bytes()).unwrap();
        drop(theirs);
        assert_eq!(answer(ours, since + TIMEOUT * 9).unwrap(), "così");
    }

    fn place(mode: &str, position: &str, scale: &str, transform: u8) -> Place {
        Place {
            mode: Some(mode.into()),
            position: Some(position.into()),
            scale: Some(scale.into()),
            transform: Some(transform),
        }
    }

    #[test]
    fn places_are_checked_and_kept_plainly() {
        let p = normal(&place("2560x1440@143.91", "-1280x0", "1.250", 1)).unwrap();
        assert_eq!(p.scale.as_deref(), Some("1.25"));
        assert_eq!(p.position.as_deref(), Some("-1280x0"));
        assert!(normal(&Place::default()).is_ok());
        assert!(normal(&place("1920x1080", "0x0", "1", 0)).is_ok());
        for bad in [
            place("1920x1080@60Hz", "0x0", "1", 0),
            place("1920", "0x0", "1", 0),
            place("1920x1080", "0,0", "1", 0),
            place("1920x1080", "0x0", "0.1", 0),
            place("1920x1080", "0x0", "NaN", 0),
            place("1920x1080", "0x0", "1", 8),
            place("1920x1080\", disabled = true", "0x0", "1", 0),
        ] {
            assert!(normal(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_rule_says_everything_and_what_the_place_does_not_stays_as_it_is() {
        let now = Screen {
            name: "eDP-1".into(),
            mode: "2560x1600@240.00".into(),
            position: "3840x0".into(),
            scale: "1".into(),
            transform: 0,
            ..Screen::default()
        };
        assert_eq!(
            rule("DP-2", &place("2560x1440@144", "0x0", "1", 1), Some(&now)),
            r#"hl.monitor({ output = "DP-2", mode = "2560x1440@144", position = "0x0", scale = "1", transform = 1 })"#
        );
        // only a position: the scale its configuration gave it (1), not the compositor's (1.6)
        let only_at = Place {
            position: Some("0x0".into()),
            ..Place::default()
        };
        assert_eq!(
            rule("eDP-1", &only_at, Some(&now)),
            r#"hl.monitor({ output = "eDP-1", mode = "2560x1600@240.00", position = "0x0", scale = "1", transform = 0 })"#
        );
        assert_eq!(
            rule("DP-2", &Place::default(), None),
            r#"hl.monitor({ output = "DP-2", mode = "preferred", position = "auto", scale = "auto", transform = 0 })"#
        );
    }

    #[test]
    fn a_screen_comes_or_the_configuration_is_reloaded() {
        assert!(wants("monitoradded>>DP-2"));
        assert!(wants("configreloaded>>"));
        assert!(!wants("monitoraddedv2>>1,DP-2,LG"));
        assert!(!wants("workspace>>2"));
    }

    #[test]
    fn what_the_configuration_places() {
        let json = r#"[{"output": "", "config": true, "monitors": []},
            {"output": "DP-5", "config": true, "monitors": ["DP-5"]},
            {"output": "HDMI-A-3", "config": true, "monitors": []},
            {"output": "desc:Dell Inc. P2419H", "config": true, "monitors": ["DP-1"]},
            {"output": "DP-2", "config": false, "monitors": ["DP-2"]}]"#;
        let set = configured_of(json).unwrap();
        assert_eq!(
            set.into_iter().collect::<Vec<_>>(),
            ["DP-1", "DP-5", "HDMI-A-3"]
        );
        assert!(configured_of("unknown request").is_none());
    }

    #[test]
    fn screens_as_the_desktop_has_them() {
        let json = r#"[{"name":"DP-2","description":"LG 27GL850","width":2560,"height":1440,
            "refreshRate":143.912,"x":-2560,"y":0,"scale":1.25,"transform":1,"disabled":false,
            "availableModes":["2560x1440@143.91Hz","1920x1080@60.00Hz","bogus"]}]"#;
        let s = &screens_of(json).unwrap()[0];
        assert_eq!(s.mode, "2560x1440@143.91");
        assert_eq!(s.position, "-2560x0");
        assert_eq!(s.scale, "1.25");
        assert_eq!(s.transform, 1);
        assert_eq!(s.modes, ["2560x1440@143.91", "1920x1080@60.00"]);
    }
}
