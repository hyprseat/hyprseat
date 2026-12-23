//! Setups: what runs (seats, shares, where audio goes), saved under a name to come back to, by
//! hand or by itself. Kept in one root-owned JSON file. See docs/design/m5.md.

use crate::api::{Setup, SetupSeat};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub const PATH: &str = "/var/lib/hyprseat/setups.json";
/// The layout it is written in (`files`): `{"version": 1, "setups": [...]}`; 0 was the bare list.
pub const VERSION: u32 = 1;
/// At most this many setups.
pub const MAX: usize = 32;
pub const STARTS: [&str; 3] = ["manual", "login", "outputs"];

/// A name a person gave: 1 to 40 characters, none of them control characters, not blank.
pub fn check_name(name: &str) -> Result<(), String> {
    let n = name.chars().count();
    if n == 0 || n > 40 || name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err(format!("bad setup name {name:?}"));
    }
    Ok(())
}

/// The setups in `path`; none if it does not exist. Refused if anyone but root may write it, and if
/// a newer Hyprseat wrote it.
pub fn load(path: &Path) -> io::Result<Vec<Setup>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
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

/// The setups `text` (read from `path`) holds, in the layout of now.
fn parse(path: &Path, text: &[u8]) -> io::Result<Vec<Setup>> {
    let bad = |e: serde_json::Error| io::Error::other(format!("{}: {e}", path.display()));
    let mut doc: serde_json::Value = serde_json::from_slice(text).map_err(bad)?;
    let version = crate::files::take_version(&mut doc);
    crate::files::check(path, version, VERSION)?;
    let list = match doc {
        // layout 0: the list itself
        list @ serde_json::Value::Array(_) if version == 0 => list,
        mut doc => doc
            .as_object_mut()
            .and_then(|o| o.remove("setups"))
            .unwrap_or_default(),
    };
    let list: Vec<Setup> = serde_json::from_value(list).map_err(bad)?;
    for s in &list {
        check_name(&s.name).map_err(io::Error::other)?;
    }
    Ok(list)
}

/// Writes them in one go: a new file beside it, synced, renamed over it.
pub fn save(path: &Path, list: &[Setup]) -> io::Result<()> {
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
    let doc = serde_json::json!({ "version": VERSION, "setups": list });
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

/// A seat as a setup compares it: outputs and devices in any order.
fn key(s: &SetupSeat) -> (String, Vec<String>, Vec<String>, Option<String>) {
    let mut o = s.outputs.clone();
    o.sort();
    let mut d = s.devices.clone();
    d.sort();
    (s.seat.clone(), o, d, s.user.clone())
}

/// Whether two seats are the same seat: name, outputs, devices and user.
pub fn same_seat(a: &SetupSeat, b: &SetupSeat) -> bool {
    key(a) == key(b)
}

/// The setup whose seats are exactly those running (`running`), if any; shares and audio are
/// not compared (they change by hand more often than seats do).
pub fn current<'a>(list: &'a [Setup], running: &[SetupSeat]) -> Option<&'a Setup> {
    let mut now: Vec<_> = running.iter().map(key).collect();
    now.sort();
    list.iter().find(|s| {
        let mut want: Vec<_> = s.seats.iter().map(key).collect();
        want.sort();
        want == now
    })
}

/// What applying `setup` does to `running`: the seats to stop (by name), and those to start.
pub fn plan(setup: &Setup, running: &[SetupSeat]) -> (Vec<String>, Vec<SetupSeat>) {
    let stop = running
        .iter()
        .filter(|r| !setup.seats.iter().any(|s| same_seat(s, r)))
        .map(|r| r.seat.clone())
        .collect();
    let start = setup
        .seats
        .iter()
        .filter(|s| !running.iter().any(|r| same_seat(s, r)))
        .cloned()
        .collect();
    (stop, start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat(name: &str, outputs: &[&str], user: Option<&str>) -> SetupSeat {
        SetupSeat {
            seat: name.into(),
            outputs: outputs.iter().map(|s| s.to_string()).collect(),
            devices: vec!["3-5".into()],
            user: user.map(String::from),
        }
    }

    fn setup(name: &str, seats: Vec<SetupSeat>) -> Setup {
        Setup {
            name: name.into(),
            owner: "alice".into(),
            seats,
            shares: Vec::new(),
            audio: Vec::new(),
            starts: "manual".into(),
        }
    }

    #[test]
    fn names() {
        assert!(check_name("Evening").is_ok());
        assert!(check_name("Compiti · sera").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("   ").is_err());
        assert!(check_name("a\nb").is_err());
        assert!(check_name(&"x".repeat(41)).is_err());
    }

    #[test]
    fn current_and_plan() {
        let tv = seat("tv", &["HDMI-A-1"], None);
        let study = seat("study", &["DP-2", "DP-6"], Some("bob"));
        let list = vec![
            setup("Full", vec![tv.clone(), study.clone()]),
            setup("Evening", vec![tv.clone()]),
        ];
        // outputs in another order are the same seat
        let study2 = seat("study", &["DP-6", "DP-2"], Some("bob"));
        assert_eq!(
            current(&list, &[study2.clone(), tv.clone()]).map(|s| s.name.as_str()),
            Some("Full")
        );
        assert_eq!(current(&list, std::slice::from_ref(&study)), None);

        // Evening from Full: study stops, tv stays
        let (stop, start) = plan(&list[1], &[tv.clone(), study.clone()]);
        assert_eq!(stop, ["study"]);
        assert!(start.is_empty());
        // Full from Evening, with tv on another output: tv starts again, study starts
        let tv_elsewhere = seat("tv", &["HDMI-A-2"], None);
        let (stop, start) = plan(&list[0], &[tv_elsewhere]);
        assert_eq!(stop, ["tv"]);
        assert_eq!(start, [tv, study]);
    }

    #[test]
    fn saved_and_loaded() {
        let dir = std::env::temp_dir().join(format!("hyprseat-setups-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("setups.json");
        assert!(load(&path).unwrap().is_empty());
        let list = vec![setup("Evening", vec![seat("tv", &["HDMI-A-1"], None)])];
        save(&path, &list).unwrap();
        // ours, but not root's when the tests do not run as root
        // SAFETY: plain query.
        if unsafe { libc::geteuid() } == 0 {
            assert_eq!(load(&path).unwrap(), list);
        } else {
            assert!(load(&path).is_err());
        }
        assert_eq!(parse(&path, &fs::read(&path).unwrap()).unwrap(), list);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_layouts_are_read_and_newer_ones_refused() {
        let p = Path::new("setups.json");
        let list = vec![setup("Evening", vec![seat("tv", &["HDMI-A-1"], None)])];
        // layout 0: the bare list
        let old = serde_json::to_vec(&list).unwrap();
        assert_eq!(parse(p, &old).unwrap(), list);
        let now = serde_json::to_vec(&serde_json::json!({"version": 1, "setups": list})).unwrap();
        assert_eq!(parse(p, &now).unwrap(), list);
        let newer = serde_json::to_vec(&serde_json::json!({"version": 2, "setups": list})).unwrap();
        assert_eq!(
            parse(p, &newer).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
}
