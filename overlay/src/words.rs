//! The splash's few words in its person's language, from the app's catalogs (`gui/po/<lang>.po`,
//! where `scripts/po-update.sh` collects them with the app's own).

use std::sync::OnceLock;

const CATALOGS: &[(&str, &str)] = &[("it", include_str!("../../gui/po/it.po"))];

/// The language: the one the person chose in Hyprseat (`language` in their app.json, where the
/// interface keeps it: the splash runs as them), else LANGUAGE (the first it names), LC_ALL,
/// LC_MESSAGES or LANG, else the system's (`/etc/locale.conf`); "it" of "it_IT.UTF-8".
fn language() -> String {
    if let Some(l) = settings()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|j| chosen(&j))
    {
        return l;
    }
    let env = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    let v = env.or_else(|| {
        let conf = std::fs::read_to_string("/etc/locale.conf").ok()?;
        conf.lines()
            .find_map(|l| l.strip_prefix("LANG="))
            .map(|v| v.trim_matches('"').to_string())
    });
    v.unwrap_or_default()
        .split(['_', '.', '@', ':'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// `"language": "it"` of an app.json; None when it says none (the system's).
fn chosen(json: &str) -> Option<String> {
    let at = json.find("\"language\"")?;
    let rest = json[at + 10..].trim_start().strip_prefix(':')?.trim_start();
    let v = rest.strip_prefix('"')?;
    let v = &v[..v.find('"')?];
    (!v.is_empty() && v.chars().all(|c| c.is_ascii_alphabetic())).then(|| v.to_string())
}

/// Whose the splash is: $HOME, else the account's home.
/// The person's app.json: HYPRSEAT_SETTINGS, else `$XDG_CONFIG_HOME/hyprseat/app.json`, else
/// `~/.config/hyprseat/app.json`, as the interface has it.
fn settings() -> Option<std::path::PathBuf> {
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    if let Some(p) = set("HYPRSEAT_SETTINGS") {
        return Some(p.into());
    }
    let config = match set("XDG_CONFIG_HOME") {
        Some(c) => std::path::PathBuf::from(c),
        None => home()?.join(".config"),
    };
    Some(config.join("hyprseat/app.json"))
}

fn home() -> Option<std::path::PathBuf> {
    if let Some(h) = std::env::var_os("HOME") {
        return Some(h.into());
    }
    // SAFETY: getpwuid_r with buffers that live for the call; the result is copied out.
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut buf = vec![0 as libc::c_char; 4096];
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        if libc::getpwuid_r(
            libc::getuid(),
            &mut pw,
            buf.as_mut_ptr(),
            buf.len(),
            &mut out,
        ) != 0
            || out.is_null()
            || pw.pw_dir.is_null()
        {
            return None;
        }
        let dir = std::ffi::CStr::from_ptr(pw.pw_dir);
        Some(std::path::PathBuf::from(
            std::ffi::OsStr::from_encoded_bytes_unchecked(dir.to_bytes()),
        ))
    }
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
    fn the_language_chosen() {
        assert_eq!(
            chosen(r#"{"size": 100, "language": "it"}"#).as_deref(),
            Some("it")
        );
        assert_eq!(chosen(r#"{"language" : "en"}"#).as_deref(), Some("en"));
        assert_eq!(chosen(r#"{"language": ""}"#), None);
        assert_eq!(chosen(r#"{"language": null}"#), None);
        assert_eq!(chosen("{}"), None);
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
