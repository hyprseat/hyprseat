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

/// Each of the sources, and what is in it.
fn files() -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../quickshell/hyprseat");
    sources(&root, &mut files);
    assert!(files.len() > 30, "{}", files.len());
    files
        .into_iter()
        .map(|f| {
            let text = fs::read_to_string(&f).unwrap();
            (f, text)
        })
        .collect()
}

/// Where a line of the sources, comments left out, is what `wrong` looks for.
fn lines(wrong: impl Fn(&str) -> bool) -> Vec<String> {
    files()
        .iter()
        .flat_map(|(f, text)| {
            text.lines()
                .enumerate()
                .filter(|(_, l)| !l.trim_start().starts_with("//") && wrong(l))
                .map(|(n, _)| format!("{}:{}", f.display(), n + 1))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Numbers and dates are written in the language chosen for the app (`Qt.locale(T.lang)`), not in
/// the computer's: 1.25 in English, 1,25 in Italian.
#[test]
fn numbers_and_dates_follow_the_chosen_language() {
    let bare = lines(|l| l.contains("Qt.locale()"));
    assert!(bare.is_empty(), "Qt.locale() with no language: {bare:?}");
}

/// Hyprseat's user units are enabled for everyone (`systemctl --global enable`): a user's own
/// `disable` does not undo that, and the switch it is behind would go back on by itself.
#[test]
fn a_unit_enabled_for_everyone_is_masked_not_disabled() {
    let bare = lines(|l| l.contains("systemctl") && l.contains("disable"));
    assert!(bare.is_empty(), "systemctl --user disable: {bare:?}");
}

/// What a device or a stick calls itself is text, never markup. Without a `textFormat` Qt guesses,
/// and a name such as `Keys <img src="http://...">` makes the desktop fetch what it says. `Txt` is
/// plain; a bare `Text` says which it is.
#[test]
fn every_bare_text_says_whether_it_is_plain() {
    let (mut texts, mut bare) = (0, Vec::new());
    for (f, source) in files() {
        let lines: Vec<&str> = source.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            let Some(indent) = line
                .strip_suffix("Text {")
                .filter(|i| i.is_empty() || i.ends_with(' '))
            else {
                continue;
            };
            texts += 1;
            // its own properties: a level in, up to the brace that closes it
            let depth = " ".repeat(indent.len() - indent.trim_start().len());
            let (own, end) = (format!("{depth}    textFormat:"), format!("{depth}}}"));
            let said = (lines[n + 1..].iter())
                .take_while(|l| !l.starts_with(&end))
                .any(|l| l.starts_with(&own));
            if !said {
                bare.push(format!("{}:{}", f.display(), n + 1));
            }
        }
    }
    assert!(texts > 5, "{texts}");
    assert!(bare.is_empty(), "Text without a textFormat: {bare:?}");
}
