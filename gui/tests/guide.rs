//! What the guide (site/, in both languages) says of the interface: the settings it lists are read,
//! and the buttons it names are there, by that name.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The files with this extension under `dir`, each with its text.
fn texts(dir: &Path, extension: &str, out: &mut Vec<(PathBuf, String)>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            texts(&p, extension, out);
        } else if p.extension().is_some_and(|x| x == extension) {
            let text = fs::read_to_string(&p).unwrap();
            out.push((p, text));
        }
    }
}

/// The keys of app.json in the first table of a settings page: the names in its second column.
fn keys(page: &str) -> BTreeSet<&str> {
    page.lines()
        .skip_while(|l| !l.starts_with("|---"))
        .skip(1)
        .take_while(|l| l.starts_with('|'))
        .filter_map(|l| l.split('|').nth(2))
        .flat_map(|cell| cell.split('`').skip(1).step_by(2))
        .filter(|k| k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .collect()
}

#[test]
fn every_setting_on_the_page_is_read() {
    let mut qml = Vec::new();
    texts(&root().join("quickshell/hyprseat"), "qml", &mut qml);
    let (prefs, rest): (Vec<_>, Vec<_>) =
        qml.into_iter().partition(|(p, _)| p.ends_with("Prefs.qml"));
    // `readonly property bool tray: a.tray !== false`: the key, and its name for the rest
    let read_as = |key: &str| {
        let key = format!("a.{key}");
        prefs[0].1.lines().find_map(|l| {
            let (name, value) = l
                .trim()
                .strip_prefix("readonly property ")?
                .split_once(':')?;
            value
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                .any(|w| w == key)
                .then(|| format!("Prefs.{}", name.split(' ').next_back().unwrap()))
        })
    };
    let docs = root().join("site/src/content/docs");
    let english = fs::read_to_string(docs.join("reference/settings.md")).unwrap();
    let italian = fs::read_to_string(docs.join("it/reference/settings.md")).unwrap();
    assert!(keys(&english).len() > 10, "{:?}", keys(&english));
    assert_eq!(keys(&english), keys(&italian));
    for key in keys(&english) {
        let name = read_as(key).unwrap_or_else(|| panic!("{key}: not in Prefs.qml"));
        assert!(
            rest.iter().any(|(_, text)| text.contains(&name)),
            "{key}: nothing reads {name}"
        );
    }
}

/// A button that asks for more ends in "…", and a place is told as "Settings → Terminal". Such
/// words in bold are the interface's: in the English pages as its sources have them, in the Italian
/// ones as they are translated.
#[test]
fn the_buttons_the_guide_names_are_there() {
    // a text over several lines made one
    let po = fs::read_to_string(root().join("gui/po/it.po"))
        .unwrap()
        .replace("\"\n\"", "");
    let after = |marker: &'static str| {
        po.lines()
            .filter_map(move |l| l.strip_prefix(marker)?.split_once('"')?.1.strip_suffix('"'))
            .collect::<BTreeSet<&str>>()
    };
    let (english, italian) = (after("msgid"), after("msgstr"));
    assert!(english.contains("Format…") && italian.contains("Formatta…"));
    let docs = root().join("site/src/content/docs");
    let mut pages = Vec::new();
    texts(&docs, "md", &mut pages);
    let mut named = 0;
    for (page, text) in &pages {
        let page = page.strip_prefix(&docs).unwrap();
        let known = if page.starts_with("it") {
            &italian
        } else {
            &english
        };
        for bold in text.split("**").skip(1).step_by(2) {
            let bold = bold.split_whitespace().collect::<Vec<_>>().join(" ");
            if !(bold.ends_with('…') || bold.contains(" → ")) {
                continue;
            }
            for name in bold.split(" → ") {
                assert!(known.contains(name), "{}: no \"{name}\"", page.display());
                named += 1;
            }
        }
    }
    assert!(named > 10, "{named}");
}
