//! The screens of your own desktop: lending one to the seats and taking it back, through your
//! compositor (`hyprctl`, as you; nothing here is privileged).
//!
//! Lending makes the output *leasable* (`hl.monitor({ output = …, leasable = true })`): it leaves
//! your desktop and seats can lease it. Where it was (mode, position, scale, transform) is kept in
//! `$XDG_STATE_HOME/hyprseat/lent.json` with the workspaces it had, so that taking it back puts it
//! where it was and moves them back to it (Hyprland itself leaves them where they went, and gives
//! the screen a new empty one). Your configuration file is not touched, and reading it again (a
//! reload) leaves lent what is lent (Hyprland 0011).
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
    /// The workspace it shows. A disabled monitor's has no id (`{"address":"","name":""}`):
    /// none.
    #[serde(default, deserialize_with = "shown_workspace")]
    pub active_workspace: Option<WorkspaceRef>,
    /// The one with the keyboard's focus.
    #[serde(default)]
    pub focused: bool,
}

fn shown_workspace<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<WorkspaceRef>, D::Error> {
    #[derive(Deserialize)]
    struct Any {
        id: Option<i64>,
        #[serde(default)]
        name: String,
    }
    Ok(Option::<Any>::deserialize(d)?.and_then(|w| {
        Some(WorkspaceRef {
            id: w.id?,
            name: w.name,
        })
    }))
}

/// A workspace as `hyprctl -j` names it.
#[derive(Clone, Debug, Deserialize)]
pub struct WorkspaceRef {
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

/// A workspace as `hyprctl -j workspaces` describes it (the fields we use).
#[derive(Clone, Debug, Deserialize)]
struct Workspace {
    /// None of a special one's, in Hyprland 0.57 (0 here: it stays where it is anyway).
    #[serde(default)]
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    monitor: String,
}

/// How a dispatcher names a workspace: its number, or `name:` and its name; None for a special
/// one (it is not on a screen of its own).
fn selector(id: i64, name: &str) -> Option<String> {
    if name.starts_with("special") {
        None
    } else if id > 0 {
        Some(id.to_string())
    } else if !name.is_empty() {
        Some(format!("name:{name}"))
    } else {
        None
    }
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
    /// The workspaces it had (as a dispatcher names them), the one it showed last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<String>,
    /// Where the desktop's other screens were (`XxY`): those the compositor places itself move
    /// up when one goes, and go back so that it comes back where it was.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub others: BTreeMap<String, String>,
}

impl Placement {
    pub fn of(m: &Monitor) -> Placement {
        Placement {
            mode: format!("{}x{}@{:.2}", m.width, m.height, m.refresh_rate),
            position: format!("{}x{}", m.x, m.y),
            scale: format!("{}", m.scale),
            transform: m.transform,
            workspaces: Vec::new(),
            others: BTreeMap::new(),
        }
    }

    /// The same, with the workspaces `m` has now (`all`, as `hyprctl -j workspaces` lists them),
    /// and where the desktop's other screens (`mons`) are.
    fn with_workspaces(m: &Monitor, all: &[Workspace], mons: &[Monitor]) -> Placement {
        let shown = m.active_workspace.as_ref().map(|w| w.id);
        let mut on: Vec<&Workspace> = all.iter().filter(|w| w.monitor == m.name).collect();
        // by number, the one shown last: moved back last, it is the one shown again
        on.sort_by_key(|w| (Some(w.id) == shown, w.id));
        Placement {
            workspaces: on.iter().filter_map(|w| selector(w.id, &w.name)).collect(),
            others: mons
                .iter()
                .filter(|o| o.name != m.name && !o.disabled)
                .map(|o| (o.name.clone(), format!("{}x{}", o.x, o.y)))
                .collect(),
            ..Placement::of(m)
        }
    }

    /// How `output` comes back among the screens as they are now (`mons`): where it was, and the
    /// screens that moved up meanwhile back where they were then, if that makes it fit; where
    /// it was if nothing is there; else where the compositor likes. Returns the place, and the
    /// other screens to move: each as it is now (mode, scale, turn), where it was. All of it: a
    /// rule that names a screen replaces the one for every screen (`output = ""`), and what it
    /// leaves out is the compositor's default, not what that one said.
    fn back_among(&self, output: &str, mons: &[Monitor]) -> (Placement, Vec<(String, Placement)>) {
        let mut at = self.clone();
        if !self.overlaps(output, mons) {
            return (at, Vec::new());
        }
        let mut then: Vec<Monitor> = mons.to_vec();
        let mut moves = Vec::new();
        for m in then.iter_mut().filter(|m| m.name != output && !m.disabled) {
            let Some((x, y)) = self
                .others
                .get(&m.name)
                .and_then(|p| p.split_once('x'))
                .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
            else {
                continue;
            };
            if (x, y) != (m.x, m.y) {
                (m.x, m.y) = (x, y);
                moves.push((m.name.clone(), Placement::of(m)));
            }
        }
        if moves.is_empty() || self.overlaps(output, &then) || crowded(&then, output) {
            at.position = "auto".into();
            return (at, Vec::new());
        }
        (at, moves)
    }
}

/// The area a screen takes on the desktop (x, y, width, height), in the layout's units: its mode
/// scaled down, turned a quarter by an odd transform.
fn area(x: f64, y: f64, w: f64, h: f64, scale: f64, transform: u8) -> (f64, f64, f64, f64) {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (w, h) = if transform % 2 == 1 { (h, w) } else { (w, h) };
    (x, y, w / scale, h / scale)
}

impl Placement {
    /// Where it would be, if its mode and position say it (not `auto`, `preferred`).
    fn area(&self) -> Option<(f64, f64, f64, f64)> {
        let (x, y) = self.position.split_once('x')?;
        let (w, rest) = self.mode.split_once('x')?;
        let h = rest.split('@').next()?;
        Some(area(
            x.parse().ok()?,
            y.parse().ok()?,
            w.parse().ok()?,
            h.parse().ok()?,
            self.scale.parse().unwrap_or(1.0),
            self.transform,
        ))
    }

    /// Whether, put back where it was, `output` would cover another screen of the desktop as it is
    /// now (one that came, or moved, while it was lent).
    fn overlaps(&self, output: &str, mons: &[Monitor]) -> bool {
        let Some((x, y, w, h)) = self.area() else {
            return false;
        };
        mons.iter()
            .filter(|m| m.name != output && !m.disabled)
            .any(|m| {
                let (mx, my, mw, mh) = area(
                    m.x as f64,
                    m.y as f64,
                    m.width as f64,
                    m.height as f64,
                    m.scale,
                    m.transform,
                );
                x < mx + mw && mx < x + w && y < my + mh && my < y + h
            })
    }
}

/// Whether two of the desktop's screens (not `output`, nor one off the desktop) cover each other.
fn crowded(mons: &[Monitor], output: &str) -> bool {
    let on: Vec<(f64, f64, f64, f64)> = mons
        .iter()
        .filter(|m| m.name != output && !m.disabled)
        .map(|m| {
            area(
                m.x as f64,
                m.y as f64,
                m.width as f64,
                m.height as f64,
                m.scale,
                m.transform,
            )
        })
        .collect();
    on.iter().enumerate().any(|(i, a)| {
        on[i + 1..]
            .iter()
            .any(|b| a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3)
    })
}

fn workspaces() -> Vec<Workspace> {
    hyprctl()
        .args(["-j", "workspaces"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_default()
}

/// A dispatcher, in Lua: true if the compositor did it.
fn dispatch(lua: &str) -> bool {
    hyprctl().args(["dispatch", lua]).output().is_ok_and(|o| {
        String::from_utf8_lossy(&o.stdout)
            .trim_start()
            .starts_with("ok")
    })
}

/// A Lua string, quoted.
fn lua_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The dispatcher that moves a workspace to `output`.
pub fn move_rule(workspace: &str, output: &str) -> String {
    format!(
        "hl.dsp.workspace.move({{ workspace = {}, monitor = {} }})",
        lua_str(workspace),
        lua_str(output)
    )
}

/// Your compositor's `hyprctl`: $HYPRSEAT_HYPRCTL, else the one in PATH, else the one beside this
/// program. Hyprseat's compositor brings its own, and without the stock Hyprland there is no other.
pub fn hyprctl() -> Command {
    let find = || {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let me = std::env::current_exe().unwrap_or_default();
        std::env::split_paths(&path)
            .chain(me.parent().map(PathBuf::from))
            // never the current directory's
            .filter(|d| d.is_absolute())
            .map(|d| d.join("hyprctl"))
            .find(|p| p.is_file())
    };
    let asked = std::env::var_os("HYPRSEAT_HYPRCTL").map(PathBuf::from);
    Command::new(asked.or_else(find).unwrap_or_else(|| "hyprctl".into()))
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

/// `rule` (an `hl.monitor`) starting as the rule the screen has now (Hyprland 0010): what it does
/// not say stays as it was, its bit depth and colours too, not the compositor's defaults.
pub fn inheriting(rule: &str) -> String {
    rule.replacen("hl.monitor({ ", "hl.monitor({ inherit = true, ", 1)
}

/// Whether the compositor refused a rule for not knowing `inherit` (one without 0010).
pub fn no_inherit(said: &str) -> bool {
    said.contains("inherit")
}

/// `rule`, inheriting (see `inheriting`) where the compositor can: else as it is, which says all
/// that matters (mode, position, scale, turn).
fn put(rule: &str) -> Result<(), String> {
    match eval(&inheriting(rule)) {
        Err(e) if no_inherit(&e) => eval(rule),
        r => r,
    }
}

/// Whether the compositor knows `inherit` (0010), asked with a rule that changes nothing: `output`
/// stays as leasable as it is. One without it gets a rule of its own for `output`, as before.
fn inherits(output: &str, leasable: bool) -> Result<bool, String> {
    let ask = format!(
        "hl.monitor({{ output = {}, leasable = {leasable} }})",
        lua_str(output)
    );
    match eval(&inheriting(&ask)) {
        Ok(()) => Ok(true),
        Err(e) if no_inherit(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The rules that keep the desktop's screens but `output` (and `moved`) where they are: when one
/// goes or comes, the compositor places those it places itself (`auto`) again, and they would
/// slide, their windows with them. Only inheriting: else they would lose what their rule says.
fn pins(mons: &[Monitor], output: &str, moved: &[(String, Placement)]) -> Vec<String> {
    mons.iter()
        .filter(|m| m.name != output && !m.disabled)
        .filter(|m| !moved.iter().any(|(o, _)| o == &m.name))
        .map(|m| inheriting(&pin_rule(&m.name, m)))
        .collect()
}

/// Lends `output`, the other screens staying where they are (one change: they do not move twice).
fn lend_among(output: &str, mons: &[Monitor]) -> Result<(), String> {
    if !inherits(output, false)? {
        return eval(&lend_rule(output));
    }
    let mut all = pins(mons, output, &[]);
    all.push(inheriting(&lend_rule(output)));
    eval(&all.join("\n"))
}

/// The rule that lends `output`.
pub fn lend_rule(output: &str) -> String {
    format!("hl.monitor({{ output = \"{output}\", leasable = true }})")
}

/// The rule that ends the lending of `output`, which is off. It comes on, one day, as the configuration
/// says.
pub fn unlend_rule(output: &str) -> String {
    format!("hl.monitor({{ output = \"{output}\", leasable = false }})")
}

/// The rule that puts a screen of the desktop at `p`, as `p` says all of it.
pub fn place_rule(output: &str, p: &Placement) -> String {
    format!(
        "hl.monitor({{ output = {}, mode = \"{}\", position = \"{}\", scale = \"{}\", transform = {} }})",
        lua_str(output),
        p.mode,
        p.position,
        p.scale,
        p.transform
    )
}

/// The rule that keeps a screen of the desktop where it is now (inheriting: the rest as it is).
pub fn pin_rule(output: &str, m: &Monitor) -> String {
    format!(
        "hl.monitor({{ output = {}, position = \"{}x{}\" }})",
        lua_str(output),
        m.x,
        m.y
    )
}

/// The rule that puts `output` back on the desktop, where it was (or where the compositor likes: see
/// `reclaim`). A rule given at runtime is merged into the one the output has: `leasable` and `disabled`
/// are said, or those of the configuration stay.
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

/// Remembers where `output` (`m`) is, among the screens (`mons`), in the places of the screens lent
/// (`all`): its workspaces but those of a screen still lent, which the compositor put on it when
/// that one went, and which go back there.
fn remember(all: &mut BTreeMap<String, Placement>, output: &str, m: &Monitor, mons: &[Monitor]) {
    let mut place = Placement::with_workspaces(m, &workspaces(), mons);
    place.workspaces.retain(|w| {
        !all.iter()
            .any(|(o, p)| o != output && p.workspaces.contains(w))
    });
    all.insert(output.to_string(), place);
}

/// A screen the desktop is shown on, for the rule that it keeps one: on, and not a headless
/// output (one a streaming server or a test adds, which nobody sits in front of).
fn shows(m: &Monitor) -> bool {
    !m.disabled && !m.name.starts_with("HEADLESS-")
}

/// Whether lending `outputs` would leave the desktop with no screen it is shown on.
fn last(mons: &[Monitor], outputs: &[String]) -> bool {
    !mons.iter().any(|o| !outputs.contains(&o.name) && shows(o))
}

/// Those of `outputs` the desktop is shown on now: lending them takes them off it.
fn taken<'a>(mons: &'a [Monitor], outputs: &[String]) -> Vec<&'a Monitor> {
    mons.iter()
        .filter(|m| !m.disabled && outputs.contains(&m.name))
        .collect()
}

fn valid(output: &str) -> Result<(), String> {
    crate::seat::check_outputs(&[output.to_string()])
}

/// Whether your compositor can lend its screens: Hyprseat's can, the stock Hyprland cannot, and the
/// error says what to do. Asked with a question that changes nothing and only Hyprseat's knows
/// (Hyprland 0009); one that does not answer has not said no.
pub fn can_lend() -> Result<(), String> {
    match hyprctl().arg("monitorrules").output() {
        Ok(o) if String::from_utf8_lossy(&o.stdout).trim() == "unknown request" => Err(
            "this session's Hyprland cannot lend its screens: sign out, and pick Hyprland (Hyprseat) at the login screen"
                .into(),
        ),
        _ => Ok(()),
    }
}

/// Takes `output` off your desktop, for the seats. Refused for the last screen of your desktop:
/// you would be left without one.
pub fn lend(output: &str) -> Result<(), String> {
    valid(output)?;
    can_lend()?;
    let mons = monitors()?;
    let m = mons
        .iter()
        .find(|m| m.name == output)
        .ok_or_else(|| format!("your desktop has no {output}"))?;
    if !m.disabled {
        if last(&mons, &[output.to_string()]) {
            return Err(format!(
                "{output} is the only screen of your desktop: it stays"
            ));
        }
        let mut all = placements();
        remember(&mut all, output, m, &mons);
        keep(&all)?;
    }
    lend_among(output, &mons)
}

/// Makes `outputs` leasable because a seat holds them and asks for them (the daemon's request to
/// this session's provider): as `lend`, except that an output already off the desktop is no error, nor
/// one that is switched off, or not this compositor's (it is the seat's once it comes on), and where
/// it was is remembered only when it can be (the login screen's account may have nowhere to keep it).
/// All of them or none: one that must stay, or cannot be lent, leaves the others where they are.
pub fn lend_for_seat(outputs: &[String]) -> Result<(), String> {
    crate::seat::check_outputs(outputs)?;
    can_lend()?;
    let mons = monitors()?;
    let off = taken(&mons, outputs);
    if !off.is_empty() && last(&mons, outputs) {
        let names: Vec<&str> = off.iter().map(|m| m.name.as_str()).collect();
        return Err(if let [output] = names[..] {
            format!("{output} is the only screen of this session: it stays")
        } else {
            let outputs = names.join(", ");
            format!("{outputs} are all the screens of this session: one stays")
        });
    }
    // those to take back if one cannot be lent: not what was lent before, or is kept off the desktop
    let mut lent: Vec<&str> = Vec::new();
    for output in outputs {
        // as they are now: those lent already are off, and others may have moved up
        let mons = monitors()?;
        let r = match mons.iter().find(|m| m.name == *output) {
            // the desktop would take it as it comes on
            None => {
                lent.push(output);
                put(&lend_rule(output))
            }
            Some(m) if m.disabled => put(&lend_rule(output)),
            Some(m) => {
                let mut all = placements();
                remember(&mut all, output, m, &mons);
                let _ = keep(&all);
                lent.push(output);
                lend_among(output, &mons)
            }
        };
        if let Err(e) = r {
            for o in lent.iter().rev() {
                let _ = reclaim(o);
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Puts `output` back on your desktop, where it was before it was lent, with the workspaces it
/// had that are still there. A seat on it loses it (the caller checks that none is).
pub fn reclaim(output: &str) -> Result<(), String> {
    valid(output)?;
    let mut all = placements();
    // where it was: the screens that moved up into its place go back first; if it still would
    // cover one, where the compositor likes
    let mons = monitors().unwrap_or_default();
    // it is off, and was as it was lent
    if !all.contains_key(output) && !mons.iter().any(|m| m.name == output) {
        return put(&unlend_rule(output));
    }
    let (at, moves) = match all.get(output) {
        Some(p) => {
            let (at, moves) = p.back_among(output, &mons);
            (Some(at), moves)
        }
        None => (None, Vec::new()),
    };
    // a compositor that inherits: the screen is lent, so saying so again changes nothing
    if inherits(output, true)? {
        // the other screens stay where they are, those that moved up go back, all in one change
        let mut rules = pins(&mons, output, &moves);
        rules.extend(moves.iter().map(|(o, p)| inheriting(&place_rule(o, p))));
        rules.push(inheriting(&match &at {
            Some(_) => back_rule(output, at.as_ref()),
            // it was never on the desktop: where the configuration has it
            None => format!(
                "hl.monitor({{ output = \"{output}\", leasable = false, disabled = false }})"
            ),
        }));
        eval(&rules.join("\n"))?;
    } else {
        for (other, place) in &moves {
            eval(&place_rule(other, place))?;
        }
        eval(&back_rule(output, at.as_ref()))?;
    }
    if all.remove(output).is_some() {
        keep(&all)?;
    }
    let spaces = at.map(|p| p.workspaces).unwrap_or_default();
    if spaces.is_empty() {
        return Ok(());
    }
    // the screen comes back on its own time: its workspaces once it is there
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !monitors().is_ok_and(|m| m.iter().any(|m| m.name == output && !m.disabled)) {
        if std::time::Instant::now() > until {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let now: Vec<String> = workspaces()
        .iter()
        .filter_map(|w| selector(w.id, &w.name))
        .collect();
    let back: Vec<&String> = spaces.iter().filter(|w| now.contains(w)).collect();
    for w in &back {
        dispatch(&move_rule(w, output));
    }
    // moved there, a workspace is not shown: the one it showed is, and the focus stays where it was
    if let Some(shown) = back.last() {
        let focused = monitors()
            .ok()
            .and_then(|m| m.into_iter().find(|m| m.focused).map(|m| m.name));
        dispatch(&format!(
            "hl.dsp.focus({{ workspace = {} }})",
            lua_str(shown)
        ));
        if let Some(f) = focused.filter(|f| f != output) {
            dispatch(&format!("hl.dsp.focus({{ monitor = {} }})", lua_str(&f)));
        }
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

/// Whether your graphical session is the computer's own desktop (seat0), rather than a seat's or its
/// login screen: what you run with your desktop (the provider, the panel) is not for a seat, whose
/// panel the daemon starts, nor for a login screen. When logind can't tell, yes.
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
        let class = get("Class");
        // systemd's own session for the user's manager is no desktop
        (!class.starts_with("manager")).then(|| match class.as_str() {
            // the login screen is on seat0 too, but nobody's desktop
            "greeter" => String::new(),
            _ => get("Seat"),
        })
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
    let hyprlock = std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .filter(|d| d.is_absolute())
            .map(|d| d.join("hyprlock"))
            .find(|p| p.is_file())
    });
    if let Some(hyprlock) = hyprlock {
        // the desktop starts it, as at a key: one of ours would end with the panel it was asked from,
        // and at a seat that ends with the service. Nothing unlocks a desktop whose lock has ended
        let it = format!("'{}'", hyprlock.to_string_lossy().replace('\'', r"'\''"));
        if dispatch(&format!("hl.dsp.exec_cmd({})", lua_str(&it)))
            // an older Hyprland
            || dispatch(&["exec", &it].join(" "))
        {
            return Ok(());
        }
        // another compositor
        Command::new(hyprlock)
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
    fn the_desktop_keeps_a_screen() {
        let laptop = mon(r#"{"name":"eDP-1","disabled":false}"#);
        let tv = mon(r#"{"name":"HDMI-A-1","disabled":false}"#);
        let headless = mon(r#"{"name":"HEADLESS-2","disabled":false}"#);
        let off = mon(r#"{"name":"DP-1","disabled":true}"#);
        let last = |mons: &[Monitor], o: &[&str]| {
            last(mons, &o.iter().map(|o| o.to_string()).collect::<Vec<_>>())
        };
        assert!(last(std::slice::from_ref(&laptop), &["eDP-1"]));
        assert!(last(
            &[laptop.clone(), headless.clone(), off.clone()],
            &["eDP-1"]
        ));
        assert!(!last(&[laptop.clone(), tv.clone()], &["eDP-1"]));
        // several asked for at once: one of them has to stay, whichever comes first
        let all = [laptop, tv, headless, off];
        assert!(last(&all, &["HDMI-A-1", "eDP-1"]));
        assert!(!last(&all, &["HDMI-A-1", "DP-1"]));
        let names = |o: &[&str]| -> Vec<String> {
            let o: Vec<String> = o.iter().map(|o| o.to_string()).collect();
            taken(&all, &o).iter().map(|m| m.name.clone()).collect()
        };
        assert_eq!(names(&["DP-1", "HDMI-A-1", "DP-9"]), ["HDMI-A-1"]);
        assert!(names(&["DP-1"]).is_empty(), "it is lent already");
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
        // a disabled monitor, as Hyprland 0.57 tells it: a workspace with no id
        let off = mon(
            r#"{"id":1,"name":"HDMI-A-1","disabled":true,"activeWorkspace":{"address":"","type":"","name":""}}"#,
        );
        assert!(off.disabled && off.active_workspace.is_none());
    }

    #[test]
    fn a_screen_comes_back_where_it_was_unless_another_is_there_now() {
        let mon = |name: &str, x: i32, width: u32, scale: f64| Monitor {
            name: name.into(),
            width,
            height: 1440,
            refresh_rate: 60.0,
            x,
            y: 0,
            scale,
            transform: 0,
            disabled: false,
            active_workspace: None,
            focused: false,
        };
        let at = |position: &str| Placement {
            mode: "3440x1440@50.00".into(),
            position: position.into(),
            scale: "1".into(),
            transform: 0,
            workspaces: Vec::new(),
            others: BTreeMap::new(),
        };
        // the TV at 0, 3840 wide: back at 2560 the monitor would cover a third of it
        let now = [mon("HDMI-A-1", 0, 3840, 1.0), mon("eDP-1", 7280, 2560, 1.0)];
        assert!(at("2560x0").overlaps("DP-2", &now));
        assert!(!at("3840x0").overlaps("DP-2", &now));
        // the TV at scale 1.5 takes 2560: no overlap
        assert!(!at("2560x0").overlaps("DP-2", &[mon("HDMI-A-1", 0, 3840, 1.5)]));
        // itself, a disabled (lent) screen, and a place the compositor picks do not count
        let mut lent = mon("HDMI-A-1", 0, 3840, 1.0);
        lent.disabled = true;
        assert!(!at("0x0").overlaps("DP-2", &[mon("DP-2", 0, 3440, 1.0), lent]));
        assert!(!at("auto").overlaps("DP-2", &now));
        // turned a quarter, a 3440x1440 screen is 1440 wide
        let mut turned = at("0x0");
        turned.transform = 1;
        assert!(!turned.overlaps("DP-2", &[mon("HDMI-A-1", 1440, 3840, 1.0)]));
        assert!(turned.overlaps("DP-2", &[mon("HDMI-A-1", 1439, 3840, 1.0)]));
    }

    #[test]
    fn a_rule_inherits_what_it_does_not_say_where_the_compositor_can() {
        assert_eq!(
            inheriting(&lend_rule("DP-2")),
            "hl.monitor({ inherit = true, output = \"DP-2\", leasable = true })"
        );
        let m: Monitor = serde_json::from_str(
            r#"{"name":"eDP-1","x":3840,"y":0,"width":2560,"height":1600,"refreshRate":240.0,"scale":1.0,"transform":0,"disabled":false}"#,
        )
        .unwrap();
        assert_eq!(
            inheriting(&pin_rule("eDP-1", &m)),
            "hl.monitor({ inherit = true, output = \"eDP-1\", position = \"3840x0\" })"
        );
        assert!(no_inherit(
            "your compositor refused: hl.monitor: unknown field 'inherit'"
        ));
        assert!(!no_inherit("your compositor refused: bad mode"));
    }

    #[test]
    fn the_screens_that_moved_up_go_back_where_they_were() {
        let mon = |name: &str, x: i32, width: u32| Monitor {
            name: name.into(),
            width,
            height: 1440,
            refresh_rate: 60.0,
            x,
            y: 0,
            scale: 1.0,
            transform: 0,
            disabled: false,
            active_workspace: None,
            focused: false,
        };
        // lent: the TV at 0, the laptop at 3840 and the Samsung at 6400, which the compositor
        // places itself; the laptop moved up to 0 while the TV was lent
        let tv = mon("HDMI-A-1", 0, 3840);
        let then = [
            tv.clone(),
            mon("eDP-1", 3840, 2560),
            mon("DP-2", 6400, 3440),
        ];
        let p = Placement::with_workspaces(&tv, &[], &then);
        assert_eq!(p.others.get("eDP-1").map(String::as_str), Some("3840x0"));
        assert!(!p.others.contains_key("HDMI-A-1"));
        let mut lent = mon("HDMI-A-1", 0, 3840);
        lent.disabled = true;
        let now = [lent.clone(), mon("eDP-1", 0, 2560), mon("DP-2", 6400, 3440)];
        let (at, moves) = p.back_among("HDMI-A-1", &now);
        assert_eq!(at.position, "0x0");
        assert_eq!(moves.len(), 1);
        assert_eq!(moves[0].0, "eDP-1");
        // all of it, as it is now: a rule naming the laptop's screen with only a position would
        // give it the compositor's own scale (1.6 there), not the one every screen's rule said
        assert_eq!(
            place_rule(&moves[0].0, &moves[0].1),
            r#"hl.monitor({ output = "eDP-1", mode = "2560x1440@60.00", position = "3840x0", scale = "1", transform = 0 })"#
        );
        // nothing in its place: nothing moves
        let free = [
            lent.clone(),
            mon("eDP-1", 3840, 2560),
            mon("DP-2", 6400, 3440),
        ];
        assert_eq!(p.back_among("HDMI-A-1", &free), (p.clone(), Vec::new()));
        // a screen that came meanwhile is in its place: where the compositor likes, nothing moves
        let came = [lent.clone(), mon("DP-3", 0, 1920), mon("eDP-1", 3840, 2560)];
        let (at, moves) = p.back_among("HDMI-A-1", &came);
        assert_eq!((at.position.as_str(), moves.len()), ("auto", 0));
        // both moved up: both go back
        let both = [lent.clone(), mon("eDP-1", 0, 2560), mon("DP-2", 2560, 3440)];
        let (at, moves) = p.back_among("HDMI-A-1", &both);
        assert_eq!((at.position.as_str(), moves.len()), ("0x0", 2));
        // the laptop back at 3840 would cover a screen that came meanwhile: where the compositor
        // likes, nothing moves
        let tight = [lent, mon("eDP-1", 0, 2560), mon("DP-3", 4000, 1920)];
        let (at, moves) = p.back_among("HDMI-A-1", &tight);
        assert_eq!((at.position.as_str(), moves.len()), ("auto", 0));
    }

    #[test]
    fn a_lent_screen_keeps_its_workspaces() {
        let m = mon(
            r#"{"name":"HDMI-A-1","width":1920,"height":1080,"refreshRate":60.0,"activeWorkspace":{"id":3,"name":"3"}}"#,
        );
        let all: Vec<Workspace> = serde_json::from_str(
            r#"[{"id":1,"name":"1","monitor":"eDP-1"},{"id":4,"name":"4","monitor":"HDMI-A-1"},
                {"id":3,"name":"3","monitor":"HDMI-A-1"},{"id":-98,"name":"special:magic","monitor":"HDMI-A-1"},
                {"id":-1337,"name":"music","monitor":"HDMI-A-1"},{"id":2,"name":"2","monitor":"HDMI-A-1"},
                {"name":"special:sysmon","monitor":"HDMI-A-1"}]"#,
        )
        .unwrap();
        let p = Placement::with_workspaces(&m, &all, &[]);
        // the one shown last; the special one stays where it is
        assert_eq!(p.workspaces, ["name:music", "2", "4", "3"]);
        // kept in lent.json, and read back by an older file without them
        let again: Placement = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(again, p);
        let old: Placement = serde_json::from_str(
            r#"{"mode":"1920x1080@60.00","position":"0x0","scale":"1","transform":0}"#,
        )
        .unwrap();
        assert!(old.workspaces.is_empty());
        assert_eq!(
            move_rule("name:my \"desk\"", "HDMI-A-1"),
            r#"hl.dsp.workspace.move({ workspace = "name:my \"desk\"", monitor = "HDMI-A-1" })"#
        );
    }

    #[test]
    fn names_are_checked() {
        assert!(lend("HDMI-A-1\", leasable = false }) os.exit(1) --").is_err());
        assert!(reclaim("").is_err());
    }
}
