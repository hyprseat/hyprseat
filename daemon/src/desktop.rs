//! The screens of your own desktop: lending one to the seats and taking it back, through your
//! compositor (`hyprctl`, as you; nothing here is privileged).
//!
//! Lending makes the output *leasable* (`hl.monitor({ output = …, leasable = true })`): it leaves
//! your desktop and seats can lease it. Where it was (mode, position, scale, transform) is kept in
//! `$XDG_STATE_HOME/hyprseat/lent.json`, so that taking it back puts it where it was. Your
//! configuration file is not touched: reloading it applies what it says again.
//!
//! And for whoever sits at a seat: locking their screen, signing out (their compositor exits, and
//! the seat shows the login screen again).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// A monitor as `hyprctl -j monitors all` describes it (the fields we use).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    pub name: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub refresh_rate: f64,
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub transform: u8,
    /// Not on the desktop: disabled, or leasable.
    #[serde(default)]
    pub disabled: bool,
}

fn one() -> f64 {
    1.0
}

/// Where a lent screen was on the desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub mode: String,
    pub position: String,
    pub scale: String,
    pub transform: u8,
}

impl Placement {
    pub fn of(m: &Monitor) -> Placement {
        Placement {
            mode: format!("{}x{}@{:.2}", m.width, m.height, m.refresh_rate),
            position: format!("{}x{}", m.x, m.y),
            scale: format!("{}", m.scale),
            transform: m.transform,
        }
    }
}

fn hyprctl() -> Command {
    Command::new(std::env::var_os("HYPRSEAT_HYPRCTL").unwrap_or_else(|| "hyprctl".into()))
}

/// Your compositor's monitors, desktop or not.
pub fn monitors() -> Result<Vec<Monitor>, String> {
    let out = hyprctl()
        .args(["-j", "monitors", "all"])
        .output()
        .map_err(|e| format!("hyprctl: {e}"))?;
    if !out.status.success() {
        return Err("your compositor did not answer (is this a Hyprland session?)".into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("hyprctl monitors: {e}"))
}

fn eval(lua: &str) -> Result<(), String> {
    let out = hyprctl()
        .args(["eval", lua])
        .output()
        .map_err(|e| format!("hyprctl: {e}"))?;
    let said = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || said.to_ascii_lowercase().contains("error") {
        return Err(format!("your compositor refused: {}", said.trim()));
    }
    Ok(())
}

/// The rule that lends `output`.
pub fn lend_rule(output: &str) -> String {
    format!("hl.monitor({{ output = \"{output}\", leasable = true }})")
}

/// The rule that puts `output` back on the desktop, where it was (or where the compositor likes).
/// A rule given at runtime is merged into the one the output has: `leasable` and `disabled` are
/// said, or those of the configuration stay.
pub fn back_rule(output: &str, at: Option<&Placement>) -> String {
    match at {
        Some(p) => format!(
            "hl.monitor({{ output = \"{output}\", leasable = false, disabled = false, mode = \"{}\", position = \"{}\", scale = \"{}\", transform = {} }})",
            p.mode, p.position, p.scale, p.transform
        ),
        None => format!(
            "hl.monitor({{ output = \"{output}\", leasable = false, disabled = false, mode = \"preferred\", position = \"auto\", scale = \"auto\" }})"
        ),
    }
}

fn state_file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("hyprseat/lent.json"))
}

fn placements() -> BTreeMap<String, Placement> {
    state_file()
        .and_then(|f| fs::read(f).ok())
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn keep(all: &BTreeMap<String, Placement>) -> Result<(), String> {
    let f = state_file().ok_or("no home directory")?;
    if let Some(dir) = f.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = f.with_extension("json.new");
    fs::write(&tmp, serde_json::to_vec_pretty(all).unwrap_or_default())
        .and_then(|_| fs::rename(&tmp, &f))
        .map_err(|e| format!("{}: {e}", f.display()))
}

fn valid(output: &str) -> Result<(), String> {
    crate::seat::check_outputs(&[output.to_string()])
}

/// Takes `output` off your desktop, for the seats. Refused for the last screen of your desktop:
/// you would be left without one.
pub fn lend(output: &str) -> Result<(), String> {
    valid(output)?;
    let mons = monitors()?;
    let m = mons
        .iter()
        .find(|m| m.name == output)
        .ok_or_else(|| format!("your desktop has no {output}"))?;
    if !m.disabled {
        if !mons.iter().any(|o| o.name != output && !o.disabled) {
            return Err(format!(
                "{output} is the only screen of your desktop: it stays"
            ));
        }
        let mut all = placements();
        all.insert(output.to_string(), Placement::of(m));
        keep(&all)?;
    }
    eval(&lend_rule(output))
}

/// Makes `output` leasable because a seat holds it and asks for it (the daemon's request to this
/// session's provider): as `lend`, except that an output already off the desktop, or not this
/// compositor's, is no error (the lease agent tells), and where it was is remembered only when it
/// can be (the login screen's account may have nowhere to keep it).
pub fn lend_for_seat(output: &str) -> Result<(), String> {
    valid(output)?;
    let mons = monitors()?;
    let Some(m) = mons.iter().find(|m| m.name == output) else {
        return Ok(());
    };
    if !m.disabled {
        if !mons.iter().any(|o| o.name != output && !o.disabled) {
            return Err(format!(
                "{output} is the only screen of this session: it stays"
            ));
        }
        let mut all = placements();
        all.insert(output.to_string(), Placement::of(m));
        let _ = keep(&all);
    }
    eval(&lend_rule(output))
}

/// Puts `output` back on your desktop, where it was before it was lent. A seat on it loses it
/// (the caller checks that none is).
pub fn reclaim(output: &str) -> Result<(), String> {
    valid(output)?;
    let mut all = placements();
    let at = all.get(output).cloned();
    eval(&back_rule(output, at.as_ref()))?;
    if all.remove(output).is_some() {
        keep(&all)?;
    }
    Ok(())
}

/// Ends your desktop: your compositor exits (a seat then shows its login screen again).
pub fn sign_out() -> Result<(), String> {
    // a Lua configuration dispatches Lua; an older one, the dispatcher's name
    let out = hyprctl()
        .args(["dispatch", "hl.dsp.exit()"])
        .output()
        .map_err(|e| format!("hyprctl: {e}"))?;
    if out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .trim_start()
            .starts_with("ok")
    {
        return Ok(());
    }
    let out = hyprctl()
        .args(["dispatch", "exit"])
        .output()
        .map_err(|e| format!("hyprctl: {e}"))?;
    if out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .trim_start()
            .starts_with("ok")
    {
        return Ok(());
    }
    Err("your compositor did not exit".into())
}

/// Whether your graphical session is the computer's own desktop (seat0), rather than a seat's:
/// what you run with your desktop (the provider, the panel) is not for a seat, whose panel the
/// daemon starts. When logind can't tell, yes.
pub fn on_main_seat() -> bool {
    let loginctl = |args: &[&str]| {
        Command::new("loginctl")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let seat_of = |session: &str| {
        let props = loginctl(&[
            "show-session",
            session,
            "--property=Seat",
            "--property=Class",
        ])?;
        let get = |k: &str| {
            props
                .lines()
                .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
                .unwrap_or("")
                .to_string()
        };
        // systemd's own session for the user's manager is no desktop
        (!get("Class").starts_with("manager")).then(|| get("Seat"))
    };
    if let Some(seat) = std::env::var("XDG_SESSION_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .and_then(|s| seat_of(&s))
    {
        return seat == "seat0";
    }
    // from a user service: the seats of your sessions. A seat's session has none in logind (its
    // seat is Hyprseat's); an admin, who never sits at a seat, has seat0
    // SAFETY: getuid cannot fail
    let uid = unsafe { libc::getuid() }.to_string();
    let seats: Vec<String> = loginctl(&["show-user", &uid, "--property=Sessions", "--value"])
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(seat_of)
        .collect();
    seats.is_empty() || seats.iter().any(|s| s == "seat0")
}

/// Locks your screen: with hyprlock when there is one, or through logind (whatever locker your
/// session listens with).
pub fn lock() -> Result<(), String> {
    let hyprlock = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join("hyprlock").is_file()))
        .unwrap_or(false);
    if hyprlock {
        Command::new("hyprlock")
            .stdin(std::process::Stdio::null())
            .spawn()
            .map(drop)
            .map_err(|e| format!("hyprlock: {e}"))
    } else {
        let ok = Command::new("loginctl")
            .arg("lock-session")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            Ok(())
        } else {
            Err("nothing here locks the screen (hyprlock is not installed)".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(json: &str) -> Monitor {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn placement_from_hyprctl() {
        let m = mon(
            r#"{"name":"HDMI-A-1","width":3840,"height":2160,"refreshRate":60.0,"x":2560,"y":0,"scale":1.5,"transform":0,"disabled":false,"id":1}"#,
        );
        let p = Placement::of(&m);
        assert_eq!(p.mode, "3840x2160@60.00");
        assert_eq!(p.position, "2560x0");
        assert_eq!(p.scale, "1.5");
        assert_eq!(
            back_rule("HDMI-A-1", Some(&p)),
            r#"hl.monitor({ output = "HDMI-A-1", leasable = false, disabled = false, mode = "3840x2160@60.00", position = "2560x0", scale = "1.5", transform = 0 })"#
        );
        assert_eq!(
            lend_rule("HDMI-A-1"),
            r#"hl.monitor({ output = "HDMI-A-1", leasable = true })"#
        );
        assert!(back_rule("DP-1", None).contains("position = \"auto\""));
        // a monitor hyprctl knows nothing more about
        let bare = mon(r#"{"name":"DP-2","disabled":true}"#);
        assert!(bare.disabled);
        assert_eq!(bare.scale, 1.0);
    }

    #[test]
    fn names_are_checked() {
        assert!(lend("HDMI-A-1\", leasable = false }) os.exit(1) --").is_err());
        assert!(reclaim("").is_err());
    }
}
