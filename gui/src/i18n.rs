//! Translations: the app's words in the user's language, from gettext catalogs (`gui/po/<lang>.po`)
//! built into the binary. The language is the one chosen in the app's settings (`choose`), else the
//! first of `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG` that has a catalog; English is the source.
//!
//! In the code: `tr("Stop seat…")`, `trf!("{seat} stopped", seat = name)` (named placeholders,
//! which a translation may reorder) and `trn("{n} screen", "{n} screens", n)`.
//! `scripts/po-update.sh` collects them into `gui/po/hyprseat.pot` and merges it into the catalogs.
//!
//! The service (hyprseatd) speaks English; what it says when it refuses or fails is translated
//! here too (`service`): the catalogs have its messages as `msgctxt "service"`, with their `{…}`
//! holes as in its code, and a message is translated by the first of them it matches.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

/// The catalogs: language, .po text.
const CATALOGS: &[(&str, &str)] = &[("it", include_str!("../po/it.po"))];

struct Catalog {
    /// Its language.
    lang: &'static str,
    /// msgid (or msgid + "\0" + msgid_plural) → the translations (one per plural form).
    entries: HashMap<String, Vec<String>>,
    /// The service's messages and their translations, the most specific first.
    service: Vec<(Vec<Piece>, Vec<Piece>)>,
}

/// The context of the service's messages in the catalogs.
const SERVICE: &str = "service";

/// A piece of a message: words, or a `{…}` hole (its name, without a format: empty if positional).
#[derive(Debug, PartialEq)]
enum Piece {
    Words(String),
    Hole(String),
}

/// The pieces of a message written as a Rust format string (`{{` is a brace).
fn pieces(s: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut words = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '{' if it.peek() == Some(&'{') => {
                it.next();
                words.push('{');
            }
            '}' if it.peek() == Some(&'}') => {
                it.next();
                words.push('}');
            }
            '{' => {
                let hole: String = it.by_ref().take_while(|&c| c != '}').collect();
                if !words.is_empty() {
                    out.push(Piece::Words(std::mem::take(&mut words)));
                }
                out.push(Piece::Hole(
                    hole.split(':').next().unwrap_or("").trim().to_string(),
                ));
            }
            c => words.push(c),
        }
    }
    if !words.is_empty() {
        out.push(Piece::Words(words));
    }
    out
}

/// What the holes of `p` hold in `s`, if `s` is a message of that form.
fn matches<'a>(p: &[Piece], s: &'a str, out: &mut Vec<&'a str>) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some((Piece::Words(w), rest)) => s
            .strip_prefix(w.as_str())
            .is_some_and(|t| matches(rest, t, out)),
        Some((Piece::Hole(_), rest)) => {
            // the shortest that fits, at least one character
            let ends = s.char_indices().skip(1).map(|(i, _)| i).chain([s.len()]);
            for i in ends.filter(|&i| i > 0) {
                out.push(&s[..i]);
                if matches(rest, &s[i..], out) {
                    return true;
                }
                out.pop();
            }
            false
        }
    }
}

/// `to` with its holes filled from those of `from` (by name; the positional ones in order).
fn refill(from: &[Piece], held: &[String], to: &[Piece]) -> String {
    let holes: Vec<&str> = from
        .iter()
        .filter_map(|p| match p {
            Piece::Hole(h) => Some(h.as_str()),
            Piece::Words(_) => None,
        })
        .collect();
    let mut positional = holes
        .iter()
        .enumerate()
        .filter(|(_, h)| h.is_empty())
        .map(|(i, _)| i);
    let mut out = String::new();
    for p in to {
        match p {
            Piece::Words(w) => out.push_str(w),
            Piece::Hole(h) => {
                let i = if h.is_empty() {
                    positional.next()
                } else {
                    holes.iter().position(|x| x == h)
                };
                out.push_str(i.and_then(|i| held.get(i)).map_or("", String::as_str));
            }
        }
    }
    out
}

/// A message of the service in the user's language: as it came, if the catalog does not have it.
pub fn service(msg: &str) -> String {
    match catalog() {
        Some(c) => service_in(c, msg, 0),
        None => msg.to_string(),
    }
}

fn service_in(c: &Catalog, msg: &str, depth: u8) -> String {
    for (from, to) in &c.service {
        let mut held = Vec::new();
        if matches(from, msg, &mut held) {
            // what a hole held may be a message itself ("stopping tv: <why>")
            let held: Vec<String> = held
                .into_iter()
                .map(|h| {
                    if depth < 3 {
                        service_in(c, h, depth + 1)
                    } else {
                        h.to_string()
                    }
                })
                .collect();
            return refill(from, &held, to);
        }
    }
    msg.to_string()
}

/// The service's entries of a catalog, the most specific (the most words) first.
fn service_entries(entries: &HashMap<String, Vec<String>>) -> Vec<(Vec<Piece>, Vec<Piece>)> {
    let prefix = format!("{SERVICE}\u{4}");
    let mut out: Vec<(Vec<Piece>, Vec<Piece>)> = entries
        .iter()
        .filter_map(|(k, v)| Some((pieces(k.strip_prefix(&prefix)?), pieces(v.first()?))))
        .collect();
    let words = |p: &[Piece]| -> usize {
        p.iter()
            .map(|p| match p {
                Piece::Words(w) => w.len(),
                Piece::Hole(_) => 0,
            })
            .sum()
    };
    out.sort_by_key(|(from, _)| std::cmp::Reverse(words(from)));
    out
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
            let entries = parse(pick.1);
            Some(Catalog {
                lang: pick.0,
                service: service_entries(&entries),
                entries,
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
        ctxt: Option<String>,
        id: String,
        plural: Option<String>,
        strs: Vec<(usize, String)>,
        fuzzy: bool,
    }
    let mut out = HashMap::new();
    let mut e = Entry::default();
    // where the continuation lines go: 0 id, 1 plural, 2+n msgstr[n], usize::MAX the context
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
        let id = match done.ctxt {
            // gettext's own way: the context, EOT, the id
            Some(c) => format!("{c}\u{4}{}", done.id),
            None => done.id,
        };
        let key = match done.plural {
            Some(p) => format!("{id}\0{p}"),
            None => id,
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
        } else if let Some(rest) = l.strip_prefix("msgctxt ") {
            if !e.id.is_empty() || !e.strs.is_empty() {
                let fuzzy = e.fuzzy && e.id.is_empty();
                flush(&mut e);
                e.fuzzy = fuzzy;
            }
            e.ctxt = Some(unquote(rest));
            field = usize::MAX;
        } else if let Some(rest) = l.strip_prefix("msgid_plural ") {
            e.plural = Some(unquote(rest));
            field = 1;
        } else if let Some(rest) = l.strip_prefix("msgid ") {
            if !e.id.is_empty() || !e.strs.is_empty() {
                // the entry before ends (its context with it)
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
                usize::MAX => {
                    if let Some(c) = e.ctxt.as_mut() {
                        c.push_str(&more)
                    }
                }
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

/// The language the words are in (`en` without a catalog), and the catalog's words for the
/// Quickshell interface: msgid → its translations (a plural's key is `one\0many`, its forms in
/// order). The service's messages are left out: the bridge translates those itself.
pub fn words() -> (&'static str, BTreeMap<String, Vec<String>>) {
    let Some(c) = catalog() else {
        return ("en", BTreeMap::new());
    };
    let words = c
        .entries
        .iter()
        .filter(|(k, v)| !k.contains('\u{4}') && v.iter().any(|t| !t.is_empty()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    (c.lang, words)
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
    fn service_messages() {
        let po = r#"
msgctxt "service"
msgid "{output} is the only screen of your desktop: it stays"
msgstr "{output} è l’unico schermo del tuo desktop: resta"

msgctxt "service"
msgid "stopping {s}: {}"
msgstr "fermando {s}: {}"

msgctxt "service"
msgid "seat {} is still starting"
msgstr "la postazione {} sta ancora partendo"

msgctxt "service"
msgid "{id} overlaps {c} of seat {}: unassign it first"
msgstr "{id} si sovrappone a {c} della postazione {}: prima restituiscilo"

msgctxt "service"
msgid "bad seat name {name:?}"
msgstr "nome non valido: {name:?}"

msgid "stopping {s}: {}"
msgstr "not the service's"
"#;
        let entries = parse(po);
        assert_eq!(entries["stopping {s}: {}"], vec!["not the service's"]);
        let c = Catalog {
            lang: "it",
            service: service_entries(&entries),
            entries,
        };
        let t = |m: &str| service_in(&c, m, 0);
        assert_eq!(
            t("HDMI-A-1 is the only screen of your desktop: it stays"),
            "HDMI-A-1 è l’unico schermo del tuo desktop: resta"
        );
        assert_eq!(
            t("stopping tv: seat tv is still starting"),
            "fermando tv: la postazione tv sta ancora partendo"
        );
        assert_eq!(
            t("3-7 overlaps 3-7:1532:0098 of seat desk: unassign it first"),
            "3-7 si sovrappone a 3-7:1532:0098 della postazione desk: prima restituiscilo"
        );
        assert_eq!(t("bad seat name \"a b\""), "nome non valido: \"a b\"");
        assert_eq!(t("something else"), "something else");
        assert_eq!(
            pieces("a {{b}} {c:?}{}"),
            vec![
                Piece::Words("a {b} ".into()),
                Piece::Hole("c".into()),
                Piece::Hole("".into())
            ]
        );
    }

    #[test]
    fn the_italian_catalog_translates_the_service() {
        let entries = parse(CATALOGS[0].1);
        let c = Catalog {
            lang: "it",
            service: service_entries(&entries),
            entries,
        };
        assert!(c.service.len() > 100);
        assert_eq!(service_in(&c, "no seat tv", 0), "nessuna postazione tv");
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
