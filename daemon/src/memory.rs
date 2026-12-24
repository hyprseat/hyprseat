//! What the daemon remembers between runs, beyond the policy and the setups: the devices it has
//! seen (to name a claimed device while it is unplugged), the seats' numbers and colours (the same
//! for everyone who looks), the settings that hold for the whole computer, and what an admin who is
//! away must hear still. One root-owned JSON file, written whole. See docs/design/m7-coverage.md.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub const PATH: &str = "/var/lib/hyprseat/memory.json";
/// The layout it is written in (`files`): 0, before files had one, is the same as 1.
pub const VERSION: u32 = 1;
/// Seat numbers and colours: 1 is the computer's own desktop, the seats take 2 to 16.
pub const COLOURS: u32 = 16;
/// Devices remembered at most (the oldest seen are forgotten first).
pub const MAX_DEVICES: usize = 512;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// By claim (`port:vendor:product`): what it is called and what it is.
    #[serde(default)]
    pub devices: BTreeMap<String, Known>,
    /// The USB 3 hubs seen whole: the models of their two halves (`input::Halves`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub halves: Vec<crate::input::Pair>,
    /// By seat name (as `start` takes it).
    #[serde(default)]
    pub seats: BTreeMap<String, SeatLook>,
    #[serde(default)]
    pub settings: Settings,
    /// By seat name, then output: where each screen goes on the seat's desktop.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<String, BTreeMap<String, crate::api::Place>>,
    /// By seat name: its keyboard layout, where Hyprseat wrote the configuration.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keyboards: BTreeMap<String, crate::api::SeatKeyboard>,
    /// What an admin must hear within a day, by uid (`notices::Notices::to_keep`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<(u32, crate::api::Notice)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub name: String,
    pub kinds: Vec<String>,
    /// When it was last seen, seconds since the epoch: which to forget first.
    #[serde(default)]
    pub seen: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatLook {
    /// 2..=16, unique among the seats remembered.
    pub number: u32,
    /// 1..=16: which of the palette's seat colours.
    pub colour: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The screen with the seat's name while it starts and ends, instead of black.
    #[serde(default = "yes")]
    pub transition: bool,
    /// Notices at the seats (a stick that can be unplugged, a seat about to stop).
    #[serde(default = "yes")]
    pub notices: bool,
    /// A seat asked to stop shows its time running out on its screens, with Sign out now.
    #[serde(default = "yes")]
    pub countdown: bool,
    /// The hue (OKLCh degrees, 0..360) of the palette the main desktop shows, which the seats'
    /// colours turn from: the same colours on every screen. None: Hyprseat's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue: Option<u16>,
    /// The terminal of Hyprseat's desktop (for someone without a Hyprland configuration of their
    /// own): a program's name. None: the first one installed (`apps::TERMINALS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            transition: true,
            notices: true,
            countdown: true,
            hue: None,
            terminal: None,
        }
    }
}

impl Memory {
    /// A seat's number and colour; a seat seen for the first time takes the lowest free number
    /// (and that colour). When all 15 are taken, one of a seat `busy` does not keep is given up
    /// (the highest); None if every one is.
    pub fn look_of(&mut self, seat: &str, busy: impl Fn(&str) -> bool) -> Option<SeatLook> {
        if let Some(l) = self.seats.get(seat) {
            return Some(*l);
        }
        let free = (2..=COLOURS).find(|n| !self.seats.values().any(|l| l.number == *n));
        let number = match free {
            Some(n) => n,
            None => {
                let (gone, l) = self
                    .seats
                    .iter()
                    .filter(|(s, _)| !busy(s))
                    .max_by_key(|(_, l)| l.number)
                    .map(|(s, l)| (s.clone(), *l))?;
                self.seats.remove(&gone);
                l.number
            }
        };
        let look = SeatLook {
            number,
            colour: number,
        };
        self.seats.insert(seat.to_string(), look);
        Some(look)
    }

    /// Remembers a device as seen now; true if that changed what is remembered.
    pub fn saw(&mut self, claim: &str, name: &str, kinds: &[&str], now: u64) -> bool {
        let mut name = name.to_string();
        let mut kinds: Vec<String> = kinds.iter().map(|k| k.to_string()).collect();
        // seen while it goes (its interfaces gone first, then its name): not a reason to forget
        // what it is
        if let Some(k) = self.devices.get(claim) {
            if kinds == ["other"] && !k.kinds.is_empty() {
                kinds = k.kinds.clone();
            }
            if name.is_empty() {
                name = k.name.clone();
            }
        }
        let same = self
            .devices
            .get(claim)
            .is_some_and(|k| k.name == name && k.kinds == kinds);
        let entry = self.devices.entry(claim.to_string()).or_default();
        // the time alone is not worth a write more than once an hour
        let stale = now.saturating_sub(entry.seen) > 3600;
        entry.name = name;
        entry.kinds = kinds;
        if !same || stale {
            entry.seen = now;
        }
        while self.devices.len() > MAX_DEVICES {
            let oldest = self
                .devices
                .iter()
                .min_by_key(|(_, k)| k.seen)
                .map(|(c, _)| c.clone())
                .unwrap();
            self.devices.remove(&oldest);
        }
        !same || stale
    }

    /// Remembers a Bluetooth device as it was paired, if it was never seen connected; true if that
    /// changed what is remembered.
    pub fn paired(&mut self, p: &crate::paired::Paired, now: u64) -> bool {
        let id = p.claim.to_string();
        if self.devices.contains_key(&id) {
            return false;
        }
        let kinds: Vec<&str> = match p.kinds.is_empty() {
            true => vec!["other"],
            false => p.kinds.iter().map(String::as_str).collect(),
        };
        self.saw(&id, &p.name, &kinds, now)
    }
}

/// What `path` holds; nothing remembered if it does not exist. Refused if anyone but root may
/// write it, and if a newer Hyprseat wrote it (`ErrorKind::Unsupported`: not to be written over).
pub fn load(path: &Path) -> io::Result<Memory> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Memory::default()),
        Err(e) => return Err(e),
    };
    use std::os::unix::fs::MetadataExt;
    if !meta.file_type().is_file() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other(format!(
            "{}: not a regular file of root's that only root may write",
            path.display()
        )));
    }
    parse(path, &fs::read(path)?)
}

/// What `text` (read from `path`) holds, in the layout of now.
fn parse(path: &Path, text: &[u8]) -> io::Result<Memory> {
    let bad = |e: serde_json::Error| io::Error::other(format!("{}: {e}", path.display()));
    let mut doc: serde_json::Value = serde_json::from_slice(text).map_err(bad)?;
    let version = crate::files::take_version(&mut doc);
    crate::files::check(path, version, VERSION)?;
    // layout 0 is layout 1 without its version: nothing to migrate yet
    let m: Memory = serde_json::from_value(doc).map_err(bad)?;
    Ok(checked(m))
}

/// What a person edited by hand that does not hold is dropped, not trusted: numbers and colours
/// out of range, a number taken twice.
fn checked(mut m: Memory) -> Memory {
    let mut taken = Vec::new();
    m.seats.retain(|_, l| {
        let ok = (2..=COLOURS).contains(&l.number)
            && (1..=COLOURS).contains(&l.colour)
            && !taken.contains(&l.number);
        if ok {
            taken.push(l.number);
        }
        ok
    });
    m
}

/// Writes it in one go: a new file beside it, synced, renamed over it.
pub fn save(path: &Path, m: &Memory) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp: PathBuf = path.with_extension("json.new");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let doc = crate::files::with_version(serde_json::to_value(m)?, VERSION);
    let mut text = serde_json::to_vec_pretty(&doc).map_err(io::Error::other)?;
    text.push(b'\n');
    f.write_all(&text)?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent() {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seats_take_the_lowest_free_number() {
        let mut m = Memory::default();
        let none = |_: &str| false;
        assert_eq!(m.look_of("tv", none).unwrap().number, 2);
        assert_eq!(m.look_of("studio", none).unwrap().number, 3);
        assert_eq!(m.look_of("tv", none).unwrap().number, 2);
        m.seats.remove("tv");
        assert_eq!(m.look_of("bimbi", none).unwrap().number, 2);
        for i in 0..13 {
            assert!(m.look_of(&format!("s{i}"), none).is_some());
        }
        // all taken: one not running gives its number up
        let all = |_: &str| true;
        assert_eq!(m.look_of("one-too-many", all), None);
        let new = m.look_of("one-too-many", |s| s != "s12").unwrap();
        assert_eq!(new.number, m.seats.len() as u32 + 1);
        assert!(!m.seats.contains_key("s12"));
    }

    #[test]
    fn devices_are_remembered_and_the_oldest_forgotten() {
        let mut m = Memory::default();
        assert!(m.saw("1-2:045e:0b12", "Controller Xbox", &["controller"], 100));
        assert!(!m.saw("1-2:045e:0b12", "Controller Xbox", &["controller"], 200));
        assert!(m.saw("1-2:045e:0b12", "Controller Xbox", &["controller"], 5000));
        assert!(m.saw("1-2:045e:0b12", "Xbox", &["controller"], 5001));
        // half gone: still a controller
        assert!(!m.saw("1-2:045e:0b12", "Xbox", &["other"], 5002));
        assert_eq!(m.devices["1-2:045e:0b12"].kinds, ["controller"]);
        // and its name gone too: still the Xbox one
        assert!(!m.saw("1-2:045e:0b12", "", &["other"], 5003));
        assert_eq!(m.devices["1-2:045e:0b12"].name, "Xbox");
        for i in 0..MAX_DEVICES {
            m.saw(
                &format!("3-{i}:0001:0001"),
                "x",
                &["other"],
                10_000 + i as u64,
            );
        }
        assert_eq!(m.devices.len(), MAX_DEVICES);
        assert!(!m.devices.contains_key("1-2:045e:0b12"));
    }

    #[test]
    fn saved_and_read_back_and_bad_seats_dropped() {
        let dir = std::env::temp_dir().join(format!("hyprseat-memory-{}", std::process::id()));
        let path = dir.join("memory.json");
        let mut m = Memory::default();
        m.look_of("tv", |_| false);
        m.saw("1-2:045e:0b12", "Controller Xbox", &["controller"], 100);
        m.settings.transition = false;
        // a chip of one hub is in another, too
        for other in ["05e3:0620", "05e3:0626"] {
            m.halves.push(("05e3:0610".into(), other.into()));
        }
        let peeked = crate::api::Notice {
            id: 7,
            kind: "peeked".into(),
            seat: Some("tv".into()),
            ..Default::default()
        };
        m.notices.push((1000, peeked));
        save(&path, &m).unwrap();
        // load checks that root owns it, and the tests may not run as root: read it by hand
        let text = fs::read(&path).unwrap();
        assert!(String::from_utf8_lossy(&text).contains("\"version\": 1"));
        assert_eq!(parse(&path, &text).unwrap(), m);
        let hand: Memory = serde_json::from_str(
            r#"{"seats":{"a":{"number":2,"colour":2},"b":{"number":2,"colour":3},"c":{"number":40,"colour":1}}}"#,
        )
        .unwrap();
        assert!(hand.settings.transition && hand.settings.notices);
        let hand = checked(hand);
        assert_eq!(hand.seats.len(), 1);
        assert!(hand.seats.contains_key("a"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn older_layouts_are_read_and_newer_ones_refused() {
        let p = Path::new("memory.json");
        // before files had a version
        let old = parse(p, br#"{"seats":{"tv":{"number":2,"colour":5}}}"#).unwrap();
        assert_eq!(old.seats["tv"].colour, 5);
        let now = parse(
            p,
            br#"{"version":1,"seats":{"tv":{"number":2,"colour":5}}}"#,
        )
        .unwrap();
        assert_eq!(now, old);
        let e = parse(p, br#"{"version":2,"seats":{},"what":"comes later"}"#).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported, "{e}");
    }
}
