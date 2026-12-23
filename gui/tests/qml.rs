//! What the interface's sources (quickshell/hyprseat) must keep to, and no compiler checks.

use std::fs;
use std::path::{Path, PathBuf};

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "qml") {
            out.push(p);
        }
    }
}

/// Numbers and dates are written in the language chosen for the app (`Qt.locale(T.lang)`), not in
/// the computer's: 1.25 in English, 1,25 in Italian.
#[test]
fn numbers_and_dates_follow_the_chosen_language() {
    let mut files = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../quickshell/hyprseat");
    sources(&root, &mut files);
    assert!(files.len() > 30, "{}", files.len());
    let bare: Vec<String> = files
        .iter()
        .flat_map(|f| {
            let text = fs::read_to_string(f).unwrap();
            text.lines()
                .enumerate()
                .filter(|(_, l)| l.contains("Qt.locale()"))
                .map(|(n, _)| format!("{}:{}", f.display(), n + 1))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(bare.is_empty(), "Qt.locale() with no language: {bare:?}");
}
