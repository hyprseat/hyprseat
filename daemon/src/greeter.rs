//! The login screen of a secondary seat: a Hyprland run as the greeter account whose only client is
//! a greeter speaking SDDM's protocol (`sddm.rs`), by default the system's own `sddm-greeter-qt6`
//! with the theme and environment of `/etc/sddm.conf`. See docs/design/m3.md.

use std::fs;
use std::path::{Path, PathBuf};

/// The parts of SDDM's configuration its greeter needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SddmConfig {
    /// `[Theme] Current`, as a directory (`ThemeDir`/`Current`); None: the greeter's built-in one.
    pub theme: Option<PathBuf>,
    /// `[General] GreeterEnvironment`: `NAME=value` pairs.
    pub env: Vec<(String, String)>,
}

impl SddmConfig {
    /// Reads `/etc/sddm.conf` and `/etc/sddm.conf.d/*.conf` the way SDDM does: later files win.
    pub fn system() -> Self {
        let mut files = vec![PathBuf::from("/etc/sddm.conf")];
        if let Ok(dir) = fs::read_dir("/etc/sddm.conf.d") {
            let mut more: Vec<PathBuf> = dir
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "conf"))
                .collect();
            more.sort();
            // SDDM reads the directory first and the main file last
            more.push(files.remove(0));
            files = more;
        }
        let texts: Vec<String> = files
            .iter()
            .filter_map(|f| fs::read_to_string(f).ok())
            .collect();
        Self::parse(texts.iter().map(String::as_str))
    }

    pub fn parse<'a>(texts: impl Iterator<Item = &'a str>) -> Self {
        let (mut current, mut dir, mut env) = (None, None, None);
        for text in texts {
            let mut section = "";
            for line in text.lines().map(str::trim) {
                if line.starts_with('[') && line.ends_with(']') {
                    section = &line[1..line.len() - 1];
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else {
                    continue;
                };
                let (k, v) = (k.trim(), v.trim());
                match (section, k) {
                    ("Theme", "Current") => current = Some(v.to_string()),
                    ("Theme", "ThemeDir") => dir = Some(v.to_string()),
                    ("General", "GreeterEnvironment") => env = Some(v.to_string()),
                    _ => {}
                }
            }
        }
        let dir = dir.unwrap_or_else(|| "/usr/share/sddm/themes".into());
        let theme = current
            .filter(|c| !c.is_empty() && !c.contains('/'))
            .map(|c| Path::new(&dir).join(c));
        let env = env
            .unwrap_or_default()
            .split(',')
            .filter_map(|kv| {
                // seen in the wild: "GreeterEnvironment=GreeterEnvironment=A=b,C=d"
                let kv = kv.trim().trim_start_matches("GreeterEnvironment=");
                let (k, v) = kv.split_once('=')?;
                (!k.is_empty()).then(|| (k.to_string(), v.to_string()))
            })
            .collect();
        SddmConfig { theme, env }
    }

    /// The command line of the stock greeter on `socket`.
    pub fn command(&self, greeter: &Path, socket: &Path) -> Vec<String> {
        let mut cmd = vec!["env".to_string(), "QT_QPA_PLATFORM=wayland".to_string()];
        cmd.extend(self.env.iter().map(|(k, v)| format!("{k}={v}")));
        cmd.push(greeter.display().to_string());
        cmd.push("--socket".into());
        cmd.push(socket.display().to_string());
        if let Some(t) = &self.theme {
            cmd.push("--theme".into());
            cmd.push(t.display().to_string());
        }
        cmd
    }
}

/// One shell word: `'...'`, refusing what cannot be quoted plainly.
fn shell_word(s: &str) -> Option<String> {
    (!s.contains(['\'', '\n', '\0'])).then(|| format!("'{s}'"))
}

/// The login screen's compositor configuration: no key bindings, nothing but `command` (a list of
/// words, run through `sh -c` by Hyprland), which gets the whole screen. None if `command` holds
/// something that cannot be quoted plainly.
pub fn compositor_config(command: &[String]) -> Option<String> {
    let line = command
        .iter()
        .map(|w| shell_word(w))
        .collect::<Option<Vec<_>>>()?
        .join(" ");
    if line.contains("]==]") {
        return None;
    }
    Some(format!(
        r#"-- written by hyprseatd: a secondary seat's login screen
hl.config({{
    general = {{ gaps_in = 0, gaps_out = 0, border_size = 0 }},
    decoration = {{ rounding = 0 }},
    misc = {{ disable_hyprland_logo = true, disable_splash_rendering = true, force_default_wallpaper = 0,
              disable_watchdog_warning = true }},
    ecosystem = {{ no_update_news = true, no_donation_nag = true }},
    xwayland = {{ enabled = false }},
}})
hl.on("hyprland.start", function()
    hl.exec_cmd([==[{line}]==])
end)
"#
    ))
}
