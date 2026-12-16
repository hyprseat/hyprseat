//! API v1 of hyprseatd: one JSON object per SOCK_SEQPACKET datagram, descriptors by SCM_RIGHTS.
//! See docs/design/hyprseatd.md.

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const SOCKET: &str = "/run/hyprseat/api.sock";
/// Largest datagram either side sends.
pub const MAX_MESSAGE: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Op {
    Hello,
    Devices,
    Status,
    /// The connectors of the graphics cards, the monitor on each and the seat holding it.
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
    Stop {
        seat: String,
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
    /// seats their screens while nobody is signed in, or gives it back to SDDM; from the next time
    /// it starts. For admins and root.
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
    },
    /// Shows the name of the seat holding `output` on that seat's screens, for `seconds` (5 by
    /// default, 1 to 30): which screen is which. For admins, root and the seat's user. A screen no
    /// seat holds is the caller's own: the app shows it there itself (`hyprseat-overlay`).
    Show {
        output: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
    },
    /// The saved setups, and the one that is running now if any (`current`).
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
    /// same name with other outputs, devices or user starts again), shares and audio as saved and
    /// none other. Through the caller's display provider. For admins.
    #[serde(rename = "setup-apply")]
    SetupApply {
        name: String,
    },
    #[serde(rename = "setup-delete")]
    SetupDelete {
        name: String,
    },
    /// Releases input that no seat holds (left by a daemon that died) and enables ports a replug
    /// left disabled; what the daemon also does when it starts.
    Recover,
}

/// What a `watch` connection gets: `{"event": "seats"}`. The client asks the matching op again
/// (`status`, `devices`, `outputs`, `media`, `audio`, `policy`, `setups`). Events of one kind that come
/// close together may arrive as one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub event: String,
}

/// The kinds of `Event`.
pub const EVENTS: [&str; 7] = [
    "seats", "devices", "outputs", "media", "audio", "policy", "setups",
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

/// From the daemon to a display provider: start a lease agent for the outputs `lease`, for `seat`
/// (its name as `start` took it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderRequest {
    pub lease: Vec<String>,
    pub seat: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// `<port>:<vendor>:<product>`, as `start` and `assign` take it (`<port>` alone claims the port).
    pub id: String,
    pub name: String,
    /// "removable", "fixed" or "unknown".
    pub removable: String,
    /// Whether the policy lets a seat take it.
    pub selectable: bool,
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
    /// Plugged in now. A seat's claim on a device that is not (or on an empty port) is listed
    /// too, unplugged, with the name it had when it was last seen.
    #[serde(default = "plugged")]
    pub present: bool,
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
    /// The claim it is on.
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatStatus {
    pub seat: String,
    pub user: String,
    pub outputs: Vec<String>,
    pub devices: Vec<String>,
    /// "starting", "running", "greeter" (running, its login screen up: nobody has signed in
    /// yet), or "waiting" (running without any of its outputs: they are unplugged, or the primary
    /// session is gone and the seat waits for it to come back).
    pub state: String,
    pub pid: Option<u32>,
    /// The seat's number (2 to 16; 1 is the computer's own desktop) and colour (1 to 16, one of
    /// the palette's seat colours): the same for everyone who looks. 0: none left.
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub colour: u32,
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
