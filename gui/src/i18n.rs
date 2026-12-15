//! Translations: the app's words in the user's language, from gettext catalogs (`gui/po/<lang>.po`)
//! built into the binary. The language is the one chosen in the app's settings (`choose`), else the
//! first of `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG` that has a catalog; English is the source.
//!
//! In the code: `tr("Stop seat…")`, `trf!("{seat} stopped", seat = name)` (named placeholders,
//! which a translation may reorder) and `trn("{n} screen", "{n} screens", n)`.
//! `scripts/po-update.sh` collects them into `gui/po/hyprseat.pot` and merges it into the catalogs.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The catalogs: language, .po text.
const CATALOGS: &[(&str, &str)] = &[("it", include_str!("../po/it.po"))];

struct Catalog {
    /// msgid (or msgid + "\0" + msgid_plural) → the translations (one per plural form).
    entries: HashMap<String, Vec<String>>,
}

static CATALOG: OnceLock<Option<Catalog>> = OnceLock::new();

/// The languages there are, each in its own words: English first (the source).
pub const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("it", "Italiano")];

static CHOSEN: OnceLock<Option<String>> = OnceLock::new();

/// The language chosen in the settings (None: the system's), before the first word is translated.
pub fn choose(lang: Option<&str>) {
    let _ = CHOSEN.set(lang.map(String::from));
}

/// The system's language, as far as there is a catalog for it (`en` otherwise).
pub fn system() -> &'static str {
    pick(&wanted_by_system())
}

fn pick(wanted: &[String]) -> &'static str {
    wanted
        .iter()
        .take_while(|l| l.as_str() != "en")
        .find_map(|l| CATALOGS.iter().find(|(c, _)| c == l))
        .map(|(c, _)| *c)
        .unwrap_or("en")
}

fn wanted() -> Vec<String> {
    match CHOSEN.get().cloned().flatten() {
        Some(l) => vec![l],
        None => wanted_by_system(),
    }
}

fn wanted_by_system() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(l) = std::env::var("LANGUAGE") {
        out.extend(l.split(':').map(String::from));
    }
    for v in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(l) = std::env::var(v) {
            if !l.is_empty() {
                out.push(l);
                break;
            }
        }
    }
    out.into_iter()
        .filter(|l| !l.is_empty() && l != "C" && l != "POSIX")
        .map(|l| l.split(['_', '.', '@']).next().unwrap_or("").to_string())
        .collect()
}

fn catalog() -> Option<&'static Catalog> {
    // the tests check the English, whatever the language of who runs them
    if cfg!(test) {
        return None;
    }
    CATALOG
        .get_or_init(|| {
            let lang = wanted();
            // English (the source) stops the search: a user who asked for it gets it
            let pick = lang
                .iter()
                .take_while(|l| l.as_str() != "en")
                .find_map(|l| CATALOGS.iter().find(|(c, _)| c == l))?;
            Some(Catalog {
                entries: parse(pick.1),
            })
        })
        .as_ref()
}

/// Unquotes one `"…"` of a .po line.
fn unquote(s: &str) -> String {
    let s = s.trim();
    let s = s
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(s);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

/// The entries of a .po file: fuzzy and untranslated ones are left out (the English stays).
fn parse(text: &str) -> HashMap<String, Vec<String>> {
    #[derive(Default)]
    struct Entry {
        id: String,
        plural: Option<String>,
        strs: Vec<(usize, String)>,
        fuzzy: bool,
    }
    let mut out = HashMap::new();
    let mut e = Entry::default();
    // where the continuation lines go: 0 id, 1 plural, 2+n msgstr[n]
    let mut field = 0usize;
    let mut flush = |e: &mut Entry| {
        let done = std::mem::take(e);
        if done.id.is_empty() || done.fuzzy {
            return;
        }
        let mut strs = done.strs;
        strs.sort_by_key(|(n, _)| *n);
        let strs: Vec<String> = strs.into_iter().map(|(_, s)| s).collect();
        if strs.is_empty() || strs.iter().any(String::is_empty) {
            return;
        }
        let key = match done.plural {
            Some(p) => format!("{}\0{p}", done.id),
            None => done.id,
        };
        out.insert(key, strs);
    };
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with("#,") && l.contains("fuzzy") {
            flush(&mut e);
            e.fuzzy = true;
        } else if l.starts_with('#') || l.is_empty() {
            continue;
        } else if let Some(rest) = l.strip_prefix("msgid_plural ") {
            e.plural = Some(unquote(rest));
            field = 1;
        } else if let Some(rest) = l.strip_prefix("msgid ") {
            if !e.id.is_empty() || !e.strs.is_empty() {
                let fuzzy = e.fuzzy && e.id.is_empty();
                flush(&mut e);
                e.fuzzy = fuzzy;
            }
            e.id = unquote(rest);
            field = 0;
        } else if let Some(rest) = l.strip_prefix("msgstr[") {
            let (n, s) = rest.split_once(']').unwrap_or(("0", rest));
            let n: usize = n.parse().unwrap_or(0);
            e.strs.push((n, unquote(s)));
            field = 2 + n;
        } else if let Some(rest) = l.strip_prefix("msgstr ") {
            e.strs.push((0, unquote(rest)));
            field = 2;
        } else if l.starts_with('"') {
            let more = unquote(l);
            match field {
                0 => e.id.push_str(&more),
                1 => {
                    if let Some(p) = e.plural.as_mut() {
                        p.push_str(&more)
                    }
                }
                n => {
                    if let Some((_, s)) = e.strs.iter_mut().find(|(k, _)| *k == n - 2) {
                        s.push_str(&more);
                    }
                }
            }
        }
    }
    flush(&mut e);
    out
}

/// Marks `s` for translation where it must stay a `&'static str`: `tr` it where it is shown.
pub const fn n_(s: &'static str) -> &'static str {
    s
}

/// `s` in the user's language.
pub fn tr(s: &str) -> String {
    catalog()
        .and_then(|c| c.entries.get(s))
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_else(|| s.to_string())
}

/// `s` in the user's language, its `{name}` placeholders filled in: `trf!("{seat} stopped", seat = x)`.
#[macro_export]
macro_rules! trf {
    ($s:literal $(, $k:ident = $v:expr)* $(,)?) => {
        $crate::i18n::filled($s, &[$((stringify!($k), &$v as &dyn std::fmt::Display)),*])
    };
}

/// What `trf!` expands to.
pub fn filled(s: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    fill(&tr(s), args)
}

/// The singular or the plural, by `n` (both languages here have two forms: one, and the rest),
/// with `{n}` filled in.
pub fn trn(one: &str, many: &str, n: usize) -> String {
    let key = format!("{one}\0{many}");
    let i = usize::from(n != 1);
    let s = catalog()
        .and_then(|c| c.entries.get(&key))
        .and_then(|v| v.get(i).or(v.last()))
        .cloned()
        .unwrap_or_else(|| if n == 1 { one } else { many }.to_string());
    fill(&s, &[("n", &n)])
}

fn fill(s: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = s.to_string();
    for (k, v) in args {
        out = out.replace(&format!("{{{k}}}"), &v.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn po_entries() {
        let po = r#"
msgid ""
msgstr ""
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

#: gui/src/pages/seat.rs:1
msgid "Stop seat…"
msgstr "Ferma il seat…"

msgid "{seat} stopped"
msgstr "{seat} "
"fermato"

#, fuzzy
msgid "Restart…"
msgstr "Riavvia…"

msgid "Untranslated"
msgstr ""

msgid "{n} screen"
msgid_plural "{n} screens"
msgstr[0] "{n} schermo"
msgstr[1] "{n} schermi"

msgid "Say \"hi\""
msgstr "Di' \"ciao\""
"#;
        let c = parse(po);
        assert_eq!(c["Stop seat…"], vec!["Ferma il seat…"]);
        assert_eq!(c["{seat} stopped"], vec!["{seat} fermato"]);
        assert!(!c.contains_key("Restart…"), "fuzzy entries are left out");
        assert!(!c.contains_key("Untranslated"));
        assert!(!c.contains_key(""), "the header is not an entry");
        assert_eq!(
            c["{n} screen\0{n} screens"],
            vec!["{n} schermo", "{n} schermi"]
        );
        assert_eq!(c["Say \"hi\""], vec!["Di' \"ciao\""]);
        assert_eq!(fill("{a} and {b}", &[("a", &"x"), ("b", &2)]), "x and 2");
    }

    #[test]
    fn the_italian_catalog_parses_and_keeps_placeholders() {
        let c = parse(CATALOGS[0].1);
        assert!(!c.is_empty());
        for (id, strs) in &c {
            let holes = |s: &str| {
                let mut v: Vec<String> = s
                    .split('{')
                    .skip(1)
                    .filter_map(|p| p.split_once('}').map(|(h, _)| h.to_string()))
                    .collect();
                v.sort();
                v.dedup();
                v
            };
            let want = holes(id.split('\0').next().unwrap_or(id));
            for s in strs {
                let got = holes(s);
                // a plural's singular may say "one" instead of {n}
                let want: Vec<String> = want
                    .iter()
                    .filter(|h| got.contains(h) || *h != "n")
                    .cloned()
                    .collect();
                assert_eq!(
                    got.iter().filter(|h| want.contains(h)).count(),
                    want.len(),
                    "{id:?} → {s:?}"
                );
            }
        }
    }
}
