//! Hyprseat's desktop for someone without a Hyprland configuration of their own: a seat's
//! compositor started with it instead of Hyprland's example (which starts kitty, dolphin and
//! hyprlauncher, whether installed or not). Barebone: a launcher (Hyprseat's interface), a
//! terminal (`settings terminal`, else the first installed) and the browser the user chose (else
//! the first installed). The keyboard is the computer's (localectl), as at the login screen.

use std::fs;
use std::path::{Path, PathBuf};

/// The terminals tried, in order, when none is chosen.
pub const TERMINALS: &[&str] = &[
    "foot",
    "kitty",
    "alacritty",
    "ghostty",
    "wezterm",
    "konsole",
    "gnome-terminal",
    "kgx",
    "xfce4-terminal",
    "xterm",
];

/// The browsers tried, in order, when the user chose none.
pub const BROWSERS: &[&str] = &[
    "firefox",
    "librewolf",
    "chromium",
    "google-chrome-stable",
    "brave",
    "vivaldi-stable",
    "zen-browser",
    "epiphany",
    "falkon",
    "qutebrowser",
];

/// Where programs are looked for: the system's, not a user's (the daemon's own PATH is not theirs).
const BIN: &[&str] = &["/usr/local/bin", "/usr/bin"];

/// A program's path, if one is installed by that name (a plain name: no `/`).
pub fn installed(name: &str) -> Option<PathBuf> {
    if !is_name(name) {
        return None;
    }
    BIN.iter()
        .map(|d| Path::new(d).join(name))
        .find(|p| p.metadata().is_ok_and(|m| m.is_file()))
}

/// A program's name as a setting may give it: letters, digits, `.`, `_`, `+`, `-`.
pub fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// The known terminals installed here, in order.
pub fn terminals() -> Vec<String> {
    TERMINALS
        .iter()
        .filter(|t| installed(t).is_some())
        .map(|t| t.to_string())
        .collect()
}

/// The terminal to start: the chosen one if installed, else the first known one installed.
pub fn terminal(chosen: Option<&str>) -> Option<String> {
    chosen
        .filter(|t| installed(t).is_some())
        .map(String::from)
        .or_else(|| terminals().into_iter().next())
}

/// The first known browser installed.
pub fn browser() -> Option<String> {
    BROWSERS
        .iter()
        .find(|b| installed(b).is_some())
        .map(|b| b.to_string())
}

/// The computer's keyboard, as localectl keeps it (`/etc/vconsole.conf`, else Xorg's
/// `00-keyboard.conf`): layout, model, variant, options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keyboard {
    pub layout: String,
    pub model: String,
    pub variant: String,
    pub options: String,
}

impl Keyboard {
    pub fn system() -> Self {
        let k = fs::read_to_string("/etc/vconsole.conf")
            .map(|t| Self::from_vconsole(&t))
            .unwrap_or_default();
        if !k.layout.is_empty() {
            return k;
        }
        fs::read_to_string("/etc/X11/xorg.conf.d/00-keyboard.conf")
            .map(|t| Self::from_xorg(&t))
            .unwrap_or_default()
    }

    pub fn from_vconsole(text: &str) -> Self {
        let mut k = Keyboard::default();
        for line in text.lines().map(str::trim) {
            let Some((key, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim().trim_matches('"').to_string();
            match key.trim() {
                "XKBLAYOUT" => k.layout = v,
                "XKBMODEL" => k.model = v,
                "XKBVARIANT" => k.variant = v,
                "XKBOPTIONS" => k.options = v,
                _ => {}
            }
        }
        k
    }

    pub fn from_xorg(text: &str) -> Self {
        let mut k = Keyboard::default();
        for line in text.lines().map(str::trim) {
            let mut w = line.splitn(3, '"');
            if w.next().map(str::trim) != Some("Option") {
                continue;
            }
            let (Some(key), Some(rest)) = (w.next(), w.next()) else {
                continue;
            };
            let v = rest.trim().trim_matches('"').to_string();
            match key {
                "XkbLayout" => k.layout = v,
                "XkbModel" => k.model = v,
                "XkbVariant" => k.variant = v,
                "XkbOptions" => k.options = v,
                _ => {}
            }
        }
        k
    }

    /// Hyprland's `input` settings for it (Lua), or nothing when the computer says none.
    pub fn lua(&self) -> String {
        if self.layout.is_empty() {
            return String::new();
        }
        let q = |s: &str| lua_string(s);
        format!(
            "hl.config({{ input = {{ kb_layout = {}, kb_model = {}, kb_variant = {}, kb_options = {} }} }})\n",
            q(&self.layout),
            q(&self.model),
            q(&self.variant),
            q(&self.options)
        )
    }
}

/// A Lua string literal of `s` (quotes, backslashes and control characters escaped).
pub fn lua_string(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\x7f' => o.push_str(&format!("\\{:03}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Whether `home` has a Hyprland configuration of its own (`~/.config/hypr/hyprland.lua`, or an
/// older `hyprland.conf`): then the user's desktop is theirs.
pub fn has_own_config(home: &Path) -> bool {
    let d = home.join(".config/hypr");
    ["hyprland.lua", "hyprland.conf"]
        .iter()
        .any(|f| d.join(f).symlink_metadata().is_ok())
}

/// Hyprseat's desktop (Lua): `app` is hyprseat-app's path.
pub fn desktop_config(app: &Path, keyboard: &Keyboard) -> String {
    // the command line next to it
    let cli = lua_string(&app.with_file_name("hyprseat").to_string_lossy());
    let app = lua_string(&app.to_string_lossy());
    format!(
        r#"-- written by hyprseatd: Hyprseat's desktop for someone without a Hyprland configuration of
-- their own. To have your own, write ~/.config/hypr/hyprland.lua: the next time you sign in, it is
-- used instead of this one.
local app = {app}
local cli = {cli}

hl.monitor({{ output = "", mode = "preferred", position = "auto", scale = "auto" }})
{keyboard}hl.config({{
    general = {{ gaps_in = 4, gaps_out = 8, border_size = 2, layout = "dwindle" }},
    decoration = {{ rounding = 10 }},
    input = {{ follow_mouse = 1 }},
    misc = {{ force_default_wallpaper = 0, disable_hyprland_logo = true, disable_splash_rendering = true }},
    ecosystem = {{ no_update_news = true, no_donation_nag = true }},
}})

local mod = "SUPER"
hl.bind(mod .. " + SPACE", hl.dsp.exec_cmd(app .. " --launcher"), {{ description = "Apps" }})
hl.bind(mod .. " + RETURN", hl.dsp.exec_cmd(app .. " --terminal"), {{ description = "Terminal" }})
hl.bind(mod .. " + B", hl.dsp.exec_cmd(app .. " --browser"), {{ description = "Browser" }})
hl.bind(mod .. " + Q", hl.dsp.window.close(), {{ description = "Close the window" }})
hl.bind(mod .. " + F", hl.dsp.window.fullscreen(), {{ description = "Full screen" }})
hl.bind(mod .. " + V", hl.dsp.window.float({{ action = "toggle" }}), {{ description = "Floating" }})
hl.bind(mod .. " + L", hl.dsp.exec_cmd(cli .. " lock"), {{ description = "Lock" }})
hl.bind(mod .. " + SHIFT + E", hl.dsp.exec_cmd(cli .. " sign-out"), {{ description = "Sign out" }})
hl.bind(mod .. " + left", hl.dsp.focus({{ direction = "left" }}))
hl.bind(mod .. " + right", hl.dsp.focus({{ direction = "right" }}))
hl.bind(mod .. " + up", hl.dsp.focus({{ direction = "up" }}))
hl.bind(mod .. " + down", hl.dsp.focus({{ direction = "down" }}))
for i = 1, 10 do
    local key = i % 10
    hl.bind(mod .. " + " .. key, hl.dsp.focus({{ workspace = i }}))
    hl.bind(mod .. " + SHIFT + " .. key, hl.dsp.window.move({{ workspace = i }}))
end
hl.bind(mod .. " + mouse:272", hl.dsp.window.drag(), {{ mouse = true }})
hl.bind(mod .. " + mouse:273", hl.dsp.window.resize(), {{ mouse = true }})
hl.bind("XF86AudioRaiseVolume", hl.dsp.exec_cmd("wpctl set-volume -l 1 @DEFAULT_AUDIO_SINK@ 5%+"), {{ locked = true, repeating = true }})
hl.bind("XF86AudioLowerVolume", hl.dsp.exec_cmd("wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-"), {{ locked = true, repeating = true }})
hl.bind("XF86AudioMute", hl.dsp.exec_cmd("wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle"), {{ locked = true }})

-- the apps at the start: what is here, and the keys
hl.on("hyprland.start", function()
    hl.exec_cmd(app .. " --launcher")
end)
"#,
        keyboard = keyboard.lua()
    )
}

/// XKB's list of layouts and variants (xkeyboard-config).
pub const XKB_LIST: &str = "/usr/share/X11/xkb/rules/base.lst";

/// Whether XKB's list (`base.lst`'s text) knows `layout` and, unless empty, its `variant`.
pub fn xkb_knows(list: &str, layout: &str, variant: &str) -> bool {
    let mut section = "";
    let (mut l, mut v) = (false, variant.is_empty());
    for line in list.lines() {
        if let Some(s) = line.strip_prefix("! ") {
            section = s.trim();
            continue;
        }
        let mut w = line.split_whitespace();
        let (Some(code), Some(rest)) = (w.next(), w.next()) else {
            continue;
        };
        match section {
            "layout" if code == layout => l = true,
            // `  intl  us: English (US, intl., with dead keys)`
            "variant" if code == variant && rest.strip_suffix(':') == Some(layout) => v = true,
            _ => {}
        }
    }
    l && v
}

impl Keyboard {
    /// The computer's keyboard with another layout (and variant): its model and options stay.
    pub fn with(&self, layout: &str, variant: &str) -> Keyboard {
        Keyboard {
            layout: layout.into(),
            variant: variant.into(),
            ..self.clone()
        }
    }
}
