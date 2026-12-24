//! API v1 of hyprseatd: one JSON object per SOCK_SEQPACKET datagram, descriptors by SCM_RIGHTS.
//! See docs/design/hyprseatd.md.

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const SOCKET: &str = "/run/hyprseat/api.sock";
/// Largest datagram either side sends.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// How many seconds whoever is signed in at a seat has to save when a setup stops it
/// (`Op::SetupApply`): what the app gives with Stop.
pub const GRACE: u32 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    Hello,
    /// The USB devices, hubs and ports, the Bluetooth keyboards and mice, and who holds what. Root
    /// and admins get all of them, the paired Bluetooth ones that are off included; anyone else the
    /// devices of their own seats, those shared with them and those no seat holds (of these, none
    /// that is off), and of what is shared only that it is shared with them (or with the main
    /// seat), except for their own seats' devices: who else sees those is theirs to know.
    Devices,
    /// The seats that run. Root and admins see each in full; anyone else their own seats (those
    /// they are signed in to) and of the others only what `SeatStatus::hidden` says.
    Status,
    /// The connectors of the graphics cards, the monitor on each and the seat holding it. Root
    /// and admins get all of them; anyone else the screens of their own seats and those no seat
    /// holds.
    Outputs,
    /// The connection becomes an event stream: from then on the daemon sends it an `Event` each
    /// time something the other ops report changes, and reads nothing more from it.
    Watch,
    /// The connection becomes the caller's display provider: from then on the daemon sends it
    /// `ProviderRequest`s and it answers each with a `Response` carrying the daemon's end of a new
    /// lease agent's channel.
    Provide,
    /// Leases the outputs through the caller's display provider: those of them connected now, and
    /// each of the others when it is connected.
    /// Without `user` the seat shows a login screen.
    Start {
        seat: String,
        user: Option<String>,
        outputs: Vec<String>,
        devices: Vec<String>,
    },
    /// Stops a seat. With `grace` (1 to 600 seconds), whoever is signed in there first gets a
    /// notice and that long to save; the seat stops when they sign out or the time is up. A stop
    /// without `grace` while one is pending stops it now.
    Stop {
        seat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grace: Option<u32>,
    },
    /// Moves a device (`port:vendor:product`) to `seat`, or back to its owner's own seat (seat0)
    /// when `seat` is absent, at once, whoever uses it; for the seats' owners and root.
    Assign {
        device: String,
        seat: Option<String>,
    },
    /// Shares a device (`port:vendor:product` or a port) with `with`: seat names, `seat0` for the
    /// caller's own session, each optionally `:ro` (read-only). It leaves the seat that held it;
    /// nobody else has it. An empty `with` ends the share: the device goes back to its owner.
    /// For admins and root.
    Share {
        device: String,
        with: Vec<String>,
    },
    /// Closes the caller's doors to the filesystems of a device; when nobody else has one the
    /// filesystem is unmounted and the device can be unplugged. For anyone with a door.
    Eject {
        device: String,
        /// Closes the doors even if something is open there: what is not saved yet is lost.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
        /// Someone else's doors instead of the caller's: for admins and root.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user: Option<String>,
        /// If something is open there: tells whoever has it open (a notice with the files) and
        /// ejects it by itself once they close them (within ten minutes), instead of refusing.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        wait: bool,
    },
    /// Unlocks an encrypted volume (LUKS) on a device, with its passphrase; what is in it is then
    /// mounted as any drive. For admins and whoever has a door to the device.
    Unlock {
        device: String,
        /// The volume (`/dev/sdb1`), when the device has more than one locked.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volume: Option<String>,
        passphrase: Passphrase,
    },
    /// Erases a device's disk and makes one new filesystem on it: `exfat` (by default), `vfat`
    /// or `ext4`, with a name if given. Refused while something is open on it. For admins, and for
    /// a seat's user on the seat's own stick (nobody else has a door to it).
    Format {
        device: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fs: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// The disk that was seen there (one of `Device::disks`): refused if it is another one now.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        disk: Option<u64>,
    },
    /// Opens again the caller's doors to the filesystems of a device they ejected, while the
    /// device is still theirs to use.
    Mount {
        device: String,
    },
    /// The filesystems mounted for seats and shares: all of them for admins and root, the
    /// caller's own doors for anyone else.
    Media,
    /// Where each output's audio goes. With `output`, first detaches its audio from its monitor
    /// to `to` (a seat, `seat0` for the admins' own sessions), or (`to` absent) lets it follow its
    /// monitor again; until the seat ends. For admins and root.
    Audio {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    /// The policy as the daemon applies it.
    Policy,
    /// Puts this computer's own login screen on Hyprseat's compositor (`on`), which lends the
    /// seats their screens while nobody is signed in, or gives it back to SDDM; once SDDM or the
    /// computer restarts, or from the second sign-out. For admins and root.
    #[serde(rename = "login-screen")]
    LoginScreen {
        on: bool,
    },
    /// Adds `name` to `role` (admin, user, greeter, lender) or removes it; for admins and root. The daemon
    /// checks the result as it would the file, writes the file and applies it to what starts next.
    #[serde(rename = "policy-edit")]
    PolicyEdit {
        add: bool,
        role: String,
        name: String,
    },
    /// Waits up to `seconds` (default 20, at most 60) for a key, a button or a movement on a
    /// device a seat could take and nobody holds (not those in `exclude`), and says which device
    /// it was and what kind: how one picks "this keyboard" by using it. What was pressed is not
    /// read. For admins and root.
    Identify {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        exclude: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
        /// Also the devices seats hold or are shared (they keep them: this only says which one
        /// was used, and whose it is).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        held: bool,
    },
    /// Shows the name of the seat holding `output` on that seat's screens, for `seconds` (5 by
    /// default, 1 to 30): which screen is which. For admins, root and the seat's user. A screen no
    /// seat holds is the caller's own: the app shows it there itself (`hyprseat-overlay`).
    Show {
        output: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
    },
    /// The saved setups, and the one that is running now if any (`current`). For root and admins:
    /// anyone else gets none, since setups say who sits where.
    Setups,
    /// Saves, as `name`, what runs now: the seats named (running), the shares of the devices
    /// named and the audio of the outputs named (detached now). `starts`: "manual", "login" (when
    /// the caller's session provides its outputs; one setup of theirs at most) or "outputs" (when
    /// all of its seats' outputs are connected). Replaces a setup of the same name. For admins.
    #[serde(rename = "setup-save")]
    SetupSave {
        name: String,
        seats: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        shares: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        audio: Vec<String>,
        starts: String,
    },
    /// Makes what runs what the setup says: seats not in it stop, its seats start (a seat of the
    /// same name with other outputs or another user starts again; one that differs by its devices
    /// gets and gives them while it runs), shares and audio as saved and none other. Whoever is
    /// signed in at a seat that stops has `grace` seconds first, as with `stop` (1 to 600; `GRACE`
    /// if absent), and the answer comes when all is done. With `plan` nothing is done: the answer
    /// says which seats would stop. Through the caller's display provider. For admins.
    #[serde(rename = "setup-apply")]
    SetupApply {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        grace: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        plan: bool,
    },
    #[serde(rename = "setup-delete")]
    SetupDelete {
        name: String,
    },
    /// Changes a saved setup without running it: its name (`rename`), when it starts, and which of
    /// its seats, shares and audio it keeps (those not named are dropped; absent: all kept). A seat
    /// named that is not in it and runs now joins it, as it runs. For admins.
    #[serde(rename = "setup-edit")]
    SetupEdit {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rename: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        starts: Option<String>,
        /// Seat names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seats: Option<Vec<String>>,
        /// Devices.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shares: Option<Vec<String>>,
        /// Outputs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio: Option<Vec<String>>,
    },
    /// The settings for the whole computer; with fields, first changes those (admins and root).
    Settings {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transition: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notices: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        countdown: Option<bool>,
        /// The hue the seats' colours turn from (0 to 359): what an admin's interface shows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hue: Option<u16>,
        /// The terminal of Hyprseat's desktop: an installed program's name; "": the first one
        /// installed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        terminal: Option<String>,
    },
    /// Gives a seat (running or not yet) one of the 16 seat colours; its number stays. For
    /// admins and root. `status` says each seat's.
    #[serde(rename = "seat-colour")]
    SeatColour {
        seat: String,
        colour: u32,
    },
    /// Where a seat's screens go on its desktop, kept under its name and put in the desktop of
    /// whoever is signed in there (see `Layout`). With `output` and `place`, first keeps that
    /// screen's place; with `output` and `forget`, forgets it (its compositor places it again).
    /// For admins, root and the user signed in at the seat.
    Layout {
        seat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Place>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        forget: bool,
    },
    /// A seat's keyboard layout, kept and as it holds now (see `KeyboardState`). With `layout`,
    /// first keeps that one (an XKB layout, and `variant` of it); with `forget`, goes back to the
    /// computer's. It holds where Hyprseat wrote the configuration: the seat's login screen and
    /// Hyprseat's desktop; a user's own configuration says its own. For admins, root and the user
    /// signed in at the seat.
    Keyboard {
        seat: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layout: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        forget: bool,
    },
    /// Releases input that no seat holds (left by a daemon that died) and enables ports a replug
    /// left disabled; what the daemon also does when it starts.
    Recover,
    /// The caller's notices (see `Notice`): of the last ten minutes, and what an admin must hear
    /// ("peeked") of the last day.
    Notices,
}

impl Op {
    /// The seconds its answer may take beyond the service's own work: a setup waits for whoever
    /// has something to save.
    pub fn grace(&self) -> u64 {
        match self {
            Op::SetupApply { grace, .. } => grace.unwrap_or(GRACE).into(),
            _ => 0,
        }
    }
}

/// Where a screen goes on a seat's desktop. A field absent stays as the desktop has the screen
/// (as its configuration says, or its compositor picked).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// `WIDTHxHEIGHT` or `WIDTHxHEIGHT@HZ`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// `XxY`, in the desktop's layout (pixels divided by the scale).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<String>,
    /// 0.25 to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<String>,
    /// Hyprland's: 0 as it is, 1 turned 90 degrees, 2 180, 3 270; 4 to 7 the same, mirrored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<u8>,
}

/// A screen as a seat's desktop has it now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// `WIDTHxHEIGHT@HZ`.
    pub mode: String,
    pub position: String,
    pub scale: String,
    pub transform: u8,
    /// The modes the monitor offers, `WIDTHxHEIGHT@HZ`.
    #[serde(default)]
    pub modes: Vec<String>,
    #[serde(default)]
    pub disabled: bool,
}

/// `layout`: a seat's layout, kept and as its desktop has it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub seat: String,
    /// What Hyprseat keeps, by output.
    #[serde(default)]
    pub saved: std::collections::BTreeMap<String, Place>,
    /// The seat's screens as its desktop has them now; none while nobody is signed in there.
    #[serde(default)]
    pub screens: Vec<Screen>,
    /// Whether someone is signed in at the seat, whose desktop takes the layout.
    #[serde(default)]
    pub live: bool,
    /// The outputs the signed-in user's own configuration places: theirs, left alone.
    #[serde(default)]
    pub configured: Vec<String>,
    /// Whether their desktop says which those are (false: it cannot, and gets the whole layout).
    #[serde(default)]
    pub known: bool,
}

/// An XKB layout and a variant of it ("" for the layout's own).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatKeyboard {
    pub layout: String,
    #[serde(default)]
    pub variant: String,
}

/// `keyboard`: a seat's keyboard layout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyboardState {
    pub seat: String,
    /// What Hyprseat keeps for the seat; None: the computer's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<SeatKeyboard>,
    /// The computer's (localectl).
    pub computer: SeatKeyboard,
    /// What runs at the seat now: "login-screen", "hyprseats-desktop" (both take it), "theirs"
    /// (a user's own configuration: it says its own), or "" (not running).
    pub now: String,
}

/// Something a person at a seat should know, from `notices`. Which fields are there depends on
/// `kind`:
/// - "unplug": the drive `name` (`device`) can be unplugged;
/// - "eject-request": `by` (an admin) wants to eject `name`, which has `files` open: once they are
///   closed it is ejected by itself;
/// - "stopping": `by` stops `seat` at `until` (seconds since the epoch): save, or sign out now;
/// - "device-added", "device-removed": `name` (`device`) arrived at or left `seat`; `present` is
///   false for one that is not there yet: it arrives when it is turned on or plugged in;
/// - "shared": the drive or device `name` is shared with `seat`, `readonly` or not;
/// - "peeked": a program of `by`'s at `seat` went for another screen's picture (`guard`): it was
///   ended, and the desktop it was part of;
/// - "not-started": `seat`, of the setup `name` that starts by itself, did not (`reason`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub id: u64,
    pub kind: String,
    /// When, in seconds since the epoch.
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub present: Option<bool>,
}

/// What a `watch` connection gets: `{"event": "seats"}`. The client asks the matching op again
/// (`status`, `devices`, `outputs`, `media`, `audio`, `policy`, `setups`, `notices`, `settings`;
/// `layouts`: a seat's `layout` kept).
/// Events of one kind that come close together may arrive as one. What the daemon sends, a client
/// reads leniently: a field it does not know came from a newer daemon (API v1 only grows).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub event: String,
}

/// The kinds of `Event`.
pub const EVENTS: [&str; 10] = [
    "seats", "devices", "outputs", "media", "audio", "policy", "setups", "notices", "settings",
    "layouts",
];

/// `{"v": 1, "op": ..., <the op's fields>}`. Any other field is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Request {
    pub v: u32,
    #[serde(flatten)]
    pub op: Op,
}

// By hand: `flatten` would accept unknown fields, whatever `Op` says.
impl<'de> Deserialize<'de> for Request {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut fields = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
        let v = fields
            .remove("v")
            .ok_or_else(|| D::Error::missing_field("v"))?;
        let v = u32::deserialize(v).map_err(D::Error::custom)?;
        let op =
            Op::deserialize(serde_json::Value::Object(fields.clone())).map_err(D::Error::custom)?;
        // unit variants of a tagged enum ignore extra fields: compare with what the op is made of
        let known = serde_json::to_value(&op).map_err(D::Error::custom)?;
        let known = known
            .as_object()
            .map(|m| m.keys().collect::<Vec<_>>())
            .unwrap_or_default();
        if let Some(extra) = fields.keys().find(|k| !known.contains(k)) {
            return Err(D::Error::unknown_field(extra, &[]));
        }
        Ok(Request { v, op })
    }
}

/// A request as the daemon reads it off its socket (`truncated`: it did not fit in
/// [`MAX_MESSAGE`]). Whatever else a caller sends, garbled, oversized or of another version, is a
/// protocol error, to answer with.
pub fn request(data: &[u8], truncated: bool) -> Result<Request, ApiError> {
    let protocol = |message: String| ApiError {
        kind: ErrorKind::Protocol,
        message,
    };
    if truncated {
        return Err(protocol("message too large".into()));
    }
    match serde_json::from_slice::<Request>(data) {
        Err(e) => Err(protocol(format!("bad request: {e}"))),
        Ok(r) if r.v != VERSION => Err(protocol(format!("unsupported version {}", r.v))),
        Ok(r) => Ok(r),
    }
}

/// From the daemon to a display provider: start a lease agent for the outputs `lease`, for `seat`
/// (its name as `start` took it). Read leniently, as `Event`: the provider may be older than the
/// daemon for a moment, after an upgrade.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderRequest {
    pub lease: Vec<String>,
    pub seat: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// `<port>:<vendor>:<product>`, as `start` and `assign` take it (`<port>` alone claims the
    /// port); a Bluetooth device's is `bt:<address>`.
    pub id: String,
    pub name: String,
    /// "removable", "fixed" or "unknown".
    pub removable: String,
    /// Whether a seat may take it: the policy lets it, and it is not the main seat's last
    /// keyboard or pointer (`last`).
    pub selectable: bool,
    /// The main seat's last keyboard or pointer ("keyboard", "pointer"), or a hub with it: it
    /// stays, the way back in, as the main seat's last screen does. With none connected, it is the
    /// last of the paired Bluetooth ones that are off and nobody's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// A hub: assigning it gives a seat everything plugged into it.
    #[serde(default)]
    pub hub: bool,
    /// The seat holding it, if any.
    pub seat: Option<String>,
    /// Shared with these (seat names, `seat0`, `:ro` for read-only); empty: not shared.
    #[serde(default)]
    pub shared: Vec<String>,
    /// What it is, the first kind being the one to show it as: "hub", "keyboard", "pointer" (a
    /// mouse), "touchpad", "controller", "audio", "webcam", "storage", "other"; "port" for a
    /// claimed port with nothing on it.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Plugged in now (a Bluetooth device: connected). A seat's claim on a device that is not (or
    /// on an empty port) is listed too, unplugged, with the name it had when it was last seen (a
    /// port: "port" first, then the name and kinds of what was on it last). So is, to root and
    /// admins, a Bluetooth keyboard or mouse that is paired with this computer and off, whether or
    /// not a seat has it: an admin may give it to one before it is turned on.
    #[serde(default = "plugged")]
    pub present: bool,
    /// A seat's Bluetooth device that is not paired with this computer any more, or only through an
    /// adapter it no longer has (nor connected): it does not come back by being turned on, but once
    /// it is paired again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unpaired: bool,
    /// More about it, from what the kernel shows (plugged devices only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
    /// A USB 3 hub's other half (its USB 2 hub, or the other way round): one box, listed twice
    /// by the kernel. Moving either moves both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// What its seat has, or what is shared, when that is more than this device: the hub it is on, or
    /// its port. `assign` and `share` go by that, for all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<String>,
    /// A drive's disks: a stick has one, a card reader one for each slot. None yet in the first
    /// moments after it is plugged in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disks: Vec<Disk>,
}

/// A disk of a drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disk {
    /// Which one it is: a number the kernel gives to no other until the computer restarts, not even
    /// to a stick of the same model on the same port, or to the next card in a reader. `format`
    /// takes it.
    pub seq: u64,
    /// Bytes; 0 while there is no card in the reader.
    pub size: u64,
}

/// More about a device than its name (see `about`): only what it reports.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    /// Its battery, percent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<u8>,
    /// "charging", "slow" (charging slowly), "fast" (fast charging), "full", "no".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charging: Option<String>,
    /// How fast it is connected, Mbit/s: 1.5 (as 1), 12, 480, 5000...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<u32>,
    /// The power it asks for, mA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<u32>,
    /// What it offers besides its kinds: "photos", "files", "network", "apple".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub can: Vec<String>,
    /// An iPhone's chip: "A17 Pro".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip: Option<String>,
}

fn plugged() -> bool {
    true
}

/// A connector of a graphics card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    /// `HDMI-A-1`, as `start` takes it.
    pub name: String,
    pub card: String,
    /// A monitor is plugged in.
    pub connected: bool,
    /// Something drives it: a desktop or a seat.
    pub enabled: bool,
    /// The monitor's maker (its PNP id, `SAM`) and model, from its EDID; empty if unknown.
    #[serde(default)]
    pub maker: String,
    #[serde(default)]
    pub model: String,
    /// Its preferred mode, `1920x1080`.
    pub mode: Option<String>,
    /// The seat it belongs to, if any.
    pub seat: Option<String>,
    /// The picture's width and height in millimetres, from its EDID, when it says.
    #[serde(default)]
    pub size_mm: Option<[u32; 2]>,
}

/// The device `identify` saw used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identified {
    /// `port:vendor:product`, as `start` takes it.
    pub device: String,
    pub name: String,
    /// "keyboard", "pointer" (a mouse, a touchpad), "controller" or "other".
    pub kind: String,
    /// With `held`: the seat that holds it (absent: nobody, it is the computer's own); and the
    /// seats it is shared with, if it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
}

/// What runs, saved under a name to come back to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setup {
    pub name: String,
    /// The admin who saved it: whose display provider starts it by itself.
    pub owner: String,
    pub seats: Vec<SetupSeat>,
    #[serde(default)]
    pub shares: Vec<SetupShare>,
    #[serde(default)]
    pub audio: Vec<SetupAudio>,
    /// "manual", "login" or "outputs" (see `Op::SetupSave`).
    pub starts: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupSeat {
    pub seat: String,
    pub outputs: Vec<String>,
    pub devices: Vec<String>,
    /// None: a login screen.
    pub user: Option<String>,
}

/// A seat that applying a setup stops.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStop {
    pub seat: String,
    /// Who is signed in there now, if anybody.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// It starts again, as the setup has it.
    pub again: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupShare {
    pub device: String,
    pub with: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupAudio {
    pub output: String,
    /// A seat, or `seat0`.
    pub to: String,
}

/// An output with audio, and where its audio goes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audio {
    pub output: String,
    /// The broker's node playing on it.
    pub node: String,
    /// A seat, `seat0` (the admins' sessions) or `nobody` (its seat shows the login screen).
    pub to: String,
    /// Whether it was detached from its monitor.
    pub detached: bool,
}

/// A filesystem the daemon has mounted, and its doors.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    /// The drive it is on, as `devices` lists it.
    pub device: String,
    /// `/dev/sda1`.
    pub dev: String,
    pub fstype: String,
    pub label: String,
    pub doors: Vec<MediaDoor>,
    /// Its size and what is used of it, in bytes; absent while it is not mounted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<u64>,
    /// Who ejected it and has not mounted it again, while it is still plugged in (only the
    /// caller, for anyone but admins). Everyone in it: it can be unplugged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ejected: Vec<String>,
    /// An encrypted volume nobody unlocked: `unlock` opens it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// What keeps it from opening as it should: "unclean" (it was not ejected where it was used
    /// last, or needs a repair: it is open, but nobody writes on it), "failed" (it does not open: a
    /// repair may help), "unknown" (it is of a kind Hyprseat does not open), "held" (something still
    /// has it open from before), "missing" (it is on several disks, and not all are plugged in),
    /// "protected" (it opens only once its write protection is off), "restart" (this computer cannot
    /// open it until it is restarted: its system was upgraded), "unrecognised" (`dev` is a disk
    /// where nothing is recognised: new, encrypted or damaged). With `locked`: why what is in it did
    /// not open when it was unlocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// With `locked` and a `problem`: the kind of what is in it (`apfs`; empty: not recognised).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inside: Option<String>,
}

/// A `problem` of `Media`, in a line.
pub fn problem_line(problem: &str) -> &'static str {
    match problem {
        "unclean" => "read-only: not ejected where it was used last, or in need of a repair",
        "failed" => "does not open: it may need a repair",
        "held" => "does not open: a program still has it open from before",
        "missing" => "does not open: another disk of it is missing",
        "protected" => "does not open while it is write-protected",
        "restart" => "does not open until this computer is restarted: its system was upgraded",
        "unrecognised" => "nothing on it is recognised: it may be new, encrypted or damaged",
        _ => "does not open: Hyprseat does not know this kind",
    }
}

/// A passphrase on its way to cryptsetup: never printed, wiped when dropped.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Passphrase(pub String);

impl std::fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Passphrase(..)")
    }
}

impl Drop for Passphrase {
    fn drop(&mut self) {
        // SAFETY: zeroes are valid UTF-8.
        for b in unsafe { self.0.as_bytes_mut() } {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

/// A file a program has open on a drive (see `Response::open`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFile {
    pub program: String,
    pub pid: u32,
    /// Under the door: `Documenti/relazione.odt`; empty for the drive itself (a program is in it).
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaDoor {
    pub user: String,
    pub path: String,
    pub readonly: bool,
    /// What that user's programs have open through it now (paths under the door).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<OpenFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatStatus {
    pub seat: String,
    pub user: String,
    pub outputs: Vec<String>,
    pub devices: Vec<String>,
    /// "starting", "running", "greeter" (running, its login screen up: nobody has signed in
    /// yet), "waiting" (running without any of its outputs: they are unplugged, or the primary
    /// session is gone and the seat waits for it to come back), or "error" (running, but its
    /// compositor has not answered for about ten seconds: it hangs; restart or stop it).
    pub state: String,
    pub pid: Option<u32>,
    /// The seat's number (2 to 16; 1 is the computer's own desktop) and colour (1 to 16, one of
    /// the palette's seat colours): the same for everyone who looks. 0: none left.
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub colour: u32,
    /// A stop with grace is pending: the seat stops at this time (seconds since the epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopping: Option<u64>,
    /// The caller is neither root nor an admin, and the seat is not theirs: they see only its
    /// name, number, colour and state. `user` is then empty, whether someone is in or not
    /// ("greeter" says nobody is); `outputs` and `devices` are empty; `pid` and `stopping` none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorKind {
    /// Not allowed, or not acceptable as asked; nothing was changed.
    Refused,
    /// Tried and failed; whatever was done has been undone.
    Failed,
    /// The request itself was malformed.
    Protocol,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub kind: ErrorKind,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daemon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub devices: Option<Vec<Device>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seats: Option<Vec<SeatStatus>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outputs: Option<Vec<Output>>,
    /// `hello`: whether the caller has a display provider connected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<bool>,
    /// `hello`, `login-screen`: whether this computer's login screen is Hyprseat's (absent: this
    /// daemon leaves it alone).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login_screen: Option<bool>,
    /// `hello`: why that lends nothing (the display manager is not SDDM); absent when it does, or is
    /// off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub login_screen_problem: Option<String>,
    /// `policy`, `policy-edit`: the policy now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::policy::Policy>,
    /// `recover`: what was released or enabled again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovered: Option<Vec<String>>,
    /// `media`: the filesystems mounted; `eject`: those closed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<Vec<Media>>,
    /// `audio`: the outputs with audio.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<Vec<Audio>>,
    /// `eject`: the devices (`/dev/sda1`) nobody uses any more, which can be unplugged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unplug: Option<Vec<String>>,
    /// `setups`, `setup-save`, `setup-delete`: the setups saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setups: Option<Vec<Setup>>,
    /// `setups`: the setup that is what runs now, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// `setup-apply`: what could not be done (the rest was).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problems: Option<Vec<String>>,
    /// `setup-apply` with `plan`: the seats that would stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stops: Option<Vec<SetupStop>>,
    /// `identify`: the device used; absent if none was in time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identified: Option<Identified>,
    /// `eject` refused because something is open there: the caller's programs that have files
    /// open on it (`name (pid)`); `force` closes it anyway.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy: Option<Vec<String>>,
    /// `eject` refused because something is open there: what, and in which program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<Vec<OpenFile>>,
    /// `eject` with `wait`: something is open there; the user was told, and it is ejected by
    /// itself once they close it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<bool>,
    /// `stop` with `grace`: when the seat will stop, in seconds since the epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// `notices`: the caller's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notices: Option<Vec<Notice>>,
    /// `settings`: the settings for the whole computer now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<crate::memory::Settings>,
    /// `keyboard`: the seat's keyboard layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<KeyboardState>,
    /// `hello`: the daemon's own program was replaced since it started (an upgrade): it runs the
    /// old one until restarted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<bool>,
    /// `hello`: whether the seats are kept from the other screens' pictures (`guard`): "on", or why
    /// they are not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<String>,
    /// `hello`: the files that keep seat users off the whole computer (polkit's rule, the system
    /// bus's policy) and are not there as this daemon writes them, or that the bus has not read;
    /// empty when all is in place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unprotected: Option<Vec<String>>,
    /// `settings`: the known terminals installed here, in the order tried (`apps::TERMINALS`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminals: Option<Vec<String>>,
    /// `layout`: the seat's layout now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Layout>,
}

impl Response {
    pub fn ok() -> Self {
        Response {
            ok: true,
            ..Default::default()
        }
    }

    pub fn err(kind: ErrorKind, message: impl Into<String>) -> Self {
        Response {
            ok: false,
            error: Some(ApiError {
                kind,
                message: message.into(),
            }),
            ..Default::default()
        }
    }
}
