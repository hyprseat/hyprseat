//! What `hyprseat doctor` finds has words in the app, in the person's language: without them the
//! System page would show the command's own names ("service-updated").

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn read(f: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(f)).unwrap()
}

/// The first words of the calls `call` in a source: `r.ok("service", ...`, on one line or more.
fn first<'a>(source: &'a str, call: &str) -> Vec<&'a str> {
    source
        .split(call)
        .skip(1)
        .filter_map(|rest| rest.trim_start().strip_prefix('"')?.split('"').next())
        .collect()
}

#[test]
fn every_check_of_doctor_has_words_in_the_app() {
    let cli = read("daemon/src/bin/hyprseat.rs");
    let app = read("quickshell/hyprseat/services/Doctor.qml");
    let checks: BTreeSet<&str> = ["r.ok(", "r.warn(", "r.fail(", "r.check("]
        .iter()
        .flat_map(|call| first(&cli, call))
        .collect();
    assert!(checks.contains("panel") && checks.len() > 12, "{checks:?}");
    let label = app.split_once("function label(").unwrap().1;
    let label = label.split_once("\n    }\n").unwrap().0;
    let bare: Vec<_> = checks
        .iter()
        .filter(|c| !label.contains(&format!("case \"{c}\":")))
        .collect();
    assert!(bare.is_empty(), "no words for {bare:?}");

    // the programs of this session that an upgrade replaced are named in the detail
    let stale = cli.split_once("fn stale_here(").unwrap().1;
    let stale = stale.split_once("\n}\n").unwrap().0;
    let names: Vec<&str> = first(stale, "(")
        .into_iter()
        .filter(|w| w.contains(' ') && !w.starts_with('/'))
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    for n in names {
        assert!(app.contains(&format!("\"{n}\":")), "no words for {n}");
    }
}
