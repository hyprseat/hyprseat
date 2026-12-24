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
    -- the login screen goes without shrinking away when someone signs in
    animations = {{ enabled = false }},
    -- the login screen's account has no home to keep the cursor theme in
    cursor = {{ sync_gsettings_theme = false }},
    misc = {{ disable_hyprland_logo = true, disable_splash_rendering = true, force_default_wallpaper = 0,
              disable_watchdog_warning = true }},
    ecosystem = {{ no_update_news = true, no_donation_nag = true }},
    xwayland = {{ enabled = false }},
}})
{keyboard}hl.on("hyprland.start", function()
    hl.exec_cmd([==[{line}]==])
end)
"#,
        // the computer's keyboard: a password typed as on the console
        keyboard = crate::apps::Keyboard::system().lua()
    ))
}

/// This computer's own login screen on Hyprseat's compositor (`hyprseat login-screen on`): an SDDM
/// drop-in, plus the greeter's account as a policy `lender`, so that the login screen lends the
/// seats their screens while nobody is signed in. SDDM reads its configuration as it starts and at
/// each new login screen, but chooses X11 or Wayland before that (Seat.cpp, 0.21): a drop-in that
/// comes or goes counts when SDDM restarts, or from the second sign-out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginScreen {
    /// The drop-in: `/etc/sddm.conf.d/hyprseat.conf`.
    pub dropin: PathBuf,
    /// SDDM's greeter account (`sddm`), the policy's lender.
    pub user: String,
    /// What SDDM runs as its compositor: hyprseat-login-compositor.
    pub compositor: PathBuf,
    /// The display manager's unit, as `systemctl enable` links it.
    pub manager: PathBuf,
}

impl LoginScreen {
    pub const DROPIN: &str = "/etc/sddm.conf.d/hyprseat.conf";
    pub const MANAGER: &str = "/etc/systemd/system/display-manager.service";

    /// The drop-in as Hyprseat writes it.
    pub fn text(&self) -> String {
        format!(
            "# Hyprseat: this computer's login screen runs on Hyprseat's compositor, which lends the seats\n\
             # their screens while nobody is signed in. Written by `hyprseat login-screen on` (or the app's\n\
             # Settings); `hyprseat login-screen off` removes it. By hand, from a text console: remove this\n\
             # file. SDDM goes by it, or by its absence, once it or the computer restarts; with a sign-out\n\
             # alone, from the second one.\n\
             [General]\n\
             DisplayServer=wayland\n\
             \n\
             [Wayland]\n\
             CompositorCommand={}\n",
            self.compositor.display()
        )
    }

    /// Whether the drop-in is there, as Hyprseat writes it: the settings, since the comments may be
    /// another version's.
    pub fn is_on(&self) -> bool {
        let settings = |t: &str| -> Vec<String> {
            t.lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(String::from)
                .collect()
        };
        fs::read_to_string(&self.dropin).is_ok_and(|t| settings(&t) == settings(&self.text()))
    }

    /// Why the drop-in would lend nothing on this computer: no display manager but SDDM reads it.
    pub fn problem(&self) -> Option<String> {
        let unit = fs::read_link(&self.manager).unwrap_or_default();
        let sddms = unit
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("sddm"));
        (!sddms).then(|| {
            "this computer's display manager is not SDDM, and only SDDM can do this: to use it from \
             the computer's next start, sudo systemctl enable --force sddm"
                .into()
        })
    }

    /// Writes the drop-in (the policy is the caller's).
    pub fn write(&self) -> Result<(), String> {
        if !self.compositor.exists() {
            return Err(format!(
                "{} is missing: install Hyprseat again",
                self.compositor.display()
            ));
        }
        if let Some(why) = self.problem() {
            return Err(why);
        }
        if self.dropin.exists() && !self.is_on() {
            return Err(format!(
                "{} is not the one Hyprseat writes: left alone",
                self.dropin.display()
            ));
        }
        let dir = self.dropin.parent().unwrap_or(Path::new("/"));
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = self.dropin.with_extension("conf.new");
        fs::write(&tmp, self.text())
            .and_then(|()| {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))
            })
            .and_then(|()| fs::rename(&tmp, &self.dropin))
            .map_err(|e| {
                let _ = fs::remove_file(&tmp);
                format!("{}: {e}", self.dropin.display())
            })
    }

    /// Removes the drop-in, if it is Hyprseat's.
    pub fn remove(&self) -> Result<(), String> {
        if !self.dropin.exists() {
            return Ok(());
        }
        if !self.is_on() {
            return Err(format!(
                "{} is not the one Hyprseat writes: left alone",
                self.dropin.display()
            ));
        }
        fs::remove_file(&self.dropin).map_err(|e| format!("{}: {e}", self.dropin.display()))
    }
}
