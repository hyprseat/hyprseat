//! The splash's few words in the system's language, from the app's catalogs (`gui/po/<lang>.po`,
//! where `scripts/po-update.sh` collects them with the app's own).

use std::sync::OnceLock;

const CATALOGS: &[(&str, &str)] = &[("it", include_str!("../../gui/po/it.po"))];

/// The language: LC_ALL, LC_MESSAGES or LANG, else the system's (`/etc/locale.conf`); "it" of
/// "it_IT.UTF-8".
fn language() -> String {
    let env = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    let v = env.or_else(|| {
        let conf = std::fs::read_to_string("/etc/locale.conf").ok()?;
        conf.lines()
            .find_map(|l| l.strip_prefix("LANG="))
            .map(|v| v.trim_matches('"').to_string())
    });
    v.unwrap_or_default()
        .split(['_', '.', '@'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// A po string: its quoted pieces joined, escapes read.
fn unquote(pieces: &[&str]) -> String {
    let mut out = String::new();
    for p in pieces {
        let p = p.trim();
        let inner = p
            .strip_prefix('"')
            .and_then(|p| p.strip_suffix('"'))
            .unwrap_or("");
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => {}
            }
        }
    }
    out
}

/// The catalog's singular entries outside any context, `msgid` → `msgstr`, translated ones only.
fn entries(po: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in po.split("\n\n") {
        let lines: Vec<&str> = block.lines().filter(|l| !l.starts_with('#')).collect();
        if lines
            .iter()
            .any(|l| l.starts_with("msgctxt") || l.starts_with("msgid_plural"))
        {
            continue;
        }
        let field = |key: &str| -> Option<String> {
            let start = lines.iter().position(|l| l.starts_with(key))?;
            let mut pieces = vec![lines[start][key.len()..].trim()];
            pieces.extend(lines[start + 1..].iter().take_while(|l| l.starts_with('"')));
            Some(unquote(&pieces))
        };
        if let (Some(id), Some(s)) = (field("msgid "), field("msgstr ")) {
            if !id.is_empty() && !s.is_empty() {
                out.push((id, s));
            }
        }
    }
    out
}

/// `s` in the system's language, or as it is.
pub fn tr(s: &str) -> String {
    static TABLE: OnceLock<Vec<(String, String)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let lang = language();
        CATALOGS
            .iter()
            .find(|(l, _)| *l == lang)
            .map(|(_, po)| entries(po))
            .unwrap_or_default()
    });
    table
        .iter()
        .find(|(id, _)| id == s)
        .map(|(_, t)| t.clone())
        .unwrap_or_else(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_catalog() {
        let po = "msgid \"\"\nmsgstr \"Header\"\n\n#: a\nmsgid \"Bye, {user}\"\nmsgstr \"Ciao, {user}\"\n\nmsgctxt \"service\"\nmsgid \"x\"\nmsgstr \"y\"\n\nmsgid \"long\"\nmsgstr \"\"\n\"one \"\n\"two\\\"\"\n\nmsgid \"none\"\nmsgstr \"\"\n";
        assert_eq!(
            entries(po),
            vec![
                ("Bye, {user}".to_string(), "Ciao, {user}".to_string()),
                ("long".to_string(), "one two\"".to_string())
            ]
        );
    }

    #[test]
    fn the_splash_is_translated() {
        let it = entries(CATALOGS[0].1);
        for w in [
            "Starting, {user}",
            "Starting",
            "In a moment you can sign in",
            "Bye, {user}",
            "{seat} is closing",
            "Closing",
        ] {
            assert!(it.iter().any(|(id, _)| id == w), "not in it.po: {w}");
        }
    }
}
