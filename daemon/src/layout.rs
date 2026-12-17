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
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_REPLY: u64 = 1 << 20;
const TIMEOUT: Duration = Duration::from_secs(3);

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
        let s = UnixStream::connect(self.dir.join(socket))?;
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
        s.set_read_timeout(Some(TIMEOUT))?;
        s.set_write_timeout(Some(TIMEOUT))?;
        s.write_all(req.as_bytes())?;
        let mut out = String::new();
        s.take(MAX_REPLY).read_to_string(&mut out)?;
        Ok(out)
    }

    /// The compositor's events, a line each, until it ends.
    pub fn events(&self) -> io::Result<io::Lines<BufReader<UnixStream>>> {
        Ok(BufReader::new(self.connect(".socket2.sock")?).lines())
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
            return Err(io::Error::other(said.trim().to_string()));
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
