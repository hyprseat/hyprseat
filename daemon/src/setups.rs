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

/// The seats a setup has after an edit that names `want`: of its own (`have`) those named, as it has
/// them; then those it has not, as they run now.
pub fn edited(have: &[SetupSeat], want: &[String], running: &[SetupSeat]) -> Vec<SetupSeat> {
    let mut out: Vec<SetupSeat> = have
        .iter()
        .filter(|s| want.contains(&s.seat))
        .cloned()
        .collect();
    for r in running {
        if want.contains(&r.seat) && !have.iter().any(|s| s.seat == r.seat) {
            out.push(r.clone());
        }
    }
    out
}

/// What applying a setup does to what runs, in this order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// The seats to stop, and whether each starts again: those not in the setup, and those that
    /// have other screens there, or another person.
    pub stop: Vec<(String, bool)>,
    /// The devices that change seat while it runs, and the seat each goes to (None: its owner's
    /// own). A device is no reason to end somebody's work.
    pub moves: Vec<(String, Option<String>)>,
    pub start: Vec<SetupSeat>,
}

/// What applying `setup` does to `running`.
pub fn plan(setup: &Setup, running: &[SetupSeat]) -> Plan {
    let mut plan = Plan::default();
    // the seats that stay: as they run, and as the setup has them
    let mut stay = Vec::new();
    for r in running {
        let same_but_for_devices = |s: &SetupSeat| {
            let devices = r.devices.clone();
            key(&SetupSeat {
                devices,
                ..s.clone()
            }) == key(r)
        };
        match setup.seats.iter().find(|s| s.seat == r.seat) {
            Some(s) if same_but_for_devices(s) => stay.push((r, s)),
            s => plan.stop.push((r.seat.clone(), s.is_some())),
        }
    }
    for s in &setup.seats {
        if !stay.iter().any(|(r, _)| r.seat == s.seat) {
            plan.start.push(s.clone());
        }
        for (r, _) in stay.iter().filter(|(r, _)| r.seat == s.seat) {
            let gets = s.devices.iter().filter(|d| !r.devices.contains(d));
            plan.moves
                .extend(gets.map(|d| (d.clone(), Some(s.seat.clone()))));
        }
    }
    // first what no other seat gets: it may be in the way (a port, and the device on it)
    let mut given = Vec::new();
    for (r, s) in &stay {
        for d in r.devices.iter().filter(|d| !s.devices.contains(d)) {
            if !plan.moves.iter().any(|(m, _)| m == d) {
                given.push((d.clone(), None));
            }
        }
    }
    plan.moves.splice(0..0, given);
    plan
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
        let p = plan(&list[1], &[tv.clone(), study.clone()]);
        assert_eq!(p.stop, [("study".to_string(), false)]);
        assert!(p.start.is_empty() && p.moves.is_empty(), "{p:?}");
        // Full from Evening, with tv on another output: tv starts again, study starts
        let tv_elsewhere = seat("tv", &["HDMI-A-2"], None);
        let p = plan(&list[0], &[tv_elsewhere]);
        assert_eq!(p.stop, [("tv".to_string(), true)]);
        assert_eq!(p.start, [tv.clone(), study.clone()]);
        assert!(p.moves.is_empty(), "{p:?}");
        // or with someone else there
        let theirs = seat("tv", &["HDMI-A-1"], Some("anna"));
        let p = plan(&list[1], &[theirs]);
        assert_eq!(p.stop, [("tv".to_string(), true)]);
        assert_eq!(p.start, [tv]);
    }

    #[test]
    fn devices_change_seat_while_it_runs() {
        let with = |name: &str, outputs: &[&str], devices: &[&str]| SetupSeat {
            devices: devices.iter().map(|d| d.to_string()).collect(),
            ..seat(name, outputs, None)
        };
        let (keyboard, mouse, pad) = ("3-5:046d:c31c", "3-7:1532:0098", "3-9:045e:028e");
        let full = setup(
            "Full",
            vec![
                with("tv", &["HDMI-A-1"], &[mouse, keyboard]),
                with("study", &["DP-2"], &["3-10"]),
            ],
        );
        // the same devices, in any order
        let tv = with("tv", &["HDMI-A-1"], &[keyboard, mouse]);
        let study = with("study", &["DP-2"], &["3-10"]);
        assert_eq!(plan(&full, &[study.clone(), tv]), Plan::default());
        // tv was given a pad and lent its mouse to the study, which gave its port away: the pad
        // goes back to the main seat, the mouse straight to tv, the port's to the study
        let tv = with("tv", &["HDMI-A-1"], &[keyboard, pad]);
        let other = with("study", &["DP-2"], &[mouse]);
        let to = |d: &str, seat: Option<&str>| (d.to_string(), seat.map(String::from));
        assert_eq!(
            plan(&full, &[other, tv]),
            Plan {
                moves: vec![
                    to(pad, None),
                    to(mouse, Some("tv")),
                    to("3-10", Some("study"))
                ],
                ..Plan::default()
            }
        );
        // what a seat that stops holds is free by then: the mouse comes from the main seat
        let tv = with("tv", &["HDMI-A-1"], &[keyboard]);
        let elsewhere = with("study", &["DP-6"], &[mouse]);
        assert_eq!(
            plan(&full, &[tv, elsewhere]),
            Plan {
                stop: vec![("study".to_string(), true)],
                moves: vec![to(mouse, Some("tv"))],
                start: vec![study],
            }
        );
    }

    #[test]
    fn an_edit_drops_seats_and_takes_those_that_run() {
        let tv = seat("tv", &["HDMI-A-1"], None);
        let study = seat("study", &["DP-2"], Some("bob"));
        let lab = seat("lab", &["DP-4"], None);
        // tv runs elsewhere now: the setup keeps it as it has it
        let running = [seat("tv", &["HDMI-A-2"], None), lab.clone()];
        let have = [tv.clone(), study];
        let named =
            |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };
        assert_eq!(
            edited(&have, &named(&["tv"]), &running),
            std::slice::from_ref(&tv)
        );
        assert_eq!(edited(&have, &named(&["lab", "tv"]), &running), [tv, lab]);
        assert!(edited(&have, &named(&["kids"]), &running).is_empty());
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
