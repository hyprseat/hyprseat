//! The app's settings, each person's own: language, size, colours, the tray icon and when the
//! panel shows itself. Kept in `$XDG_CONFIG_HOME/hyprseat/app.json` (`HYPRSEAT_SETTINGS` instead,
//! for tests); the app and the panel of one session both read it, and the panel follows changes.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The sizes offered, in percent.
pub const SIZES: [u32; 7] = [90, 100, 110, 125, 150, 175, 200];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// A catalog's language (`it`), `en`, or None: the system's.
    pub language: Option<String>,
    /// The text's size, in percent of the system's.
    pub size: u32,
    /// `light`, `dark`, or `system`.
    pub style: String,
    /// The icon in the bar's tray (StatusNotifierItem), where the bar has one.
    pub tray: bool,
    /// The panel shows itself when a stick of yours is plugged in.
    pub panel_on_stick: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            language: None,
            size: 100,
            style: "system".into(),
            tray: true,
            panel_on_stick: true,
        }
    }
}

pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("HYPRSEAT_SETTINGS") {
        return p.into();
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("/nonexistent"));
    config.join("hyprseat").join("app.json")
}

impl Settings {
    /// What is saved; the defaults for what is missing or wrong.
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .map(|t| Self::parse(&t))
            .unwrap_or_default()
    }

    pub fn parse(text: &str) -> Self {
        let mut s: Settings = serde_json::from_str(text).unwrap_or_default();
        s.size = s.size.clamp(SIZES[0], SIZES[SIZES.len() - 1]);
        if !["light", "dark", "system"].contains(&s.style.as_str()) {
            s.style = "system".into();
        }
        s.language = s.language.filter(|l| !l.is_empty());
        s
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path();
        let dir = p.parent().unwrap_or(std::path::Path::new("/"));
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = p.with_extension("json.new");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())? + "\n";
        std::fs::write(&tmp, text)
            .and_then(|()| std::fs::rename(&tmp, &p))
            .map_err(|e| format!("{}: {e}", p.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_wrong_values_are_the_defaults() {
        assert_eq!(Settings::parse(""), Settings::default());
        assert_eq!(Settings::parse("{}"), Settings::default());
        let s =
            Settings::parse(r#"{"size": 900, "style": "purple", "language": "", "tray": false}"#);
        assert_eq!(s.size, 200);
        assert_eq!(s.style, "system");
        assert_eq!(s.language, None);
        assert!(!s.tray);
        assert!(s.panel_on_stick);
        let s = Settings::parse(r#"{"language": "it", "size": 125}"#);
        assert_eq!((s.language.as_deref(), s.size), (Some("it"), 125));
        assert_eq!(Settings::parse(&serde_json::to_string(&s).unwrap()), s);
    }
}
