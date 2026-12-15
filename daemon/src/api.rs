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
    /// The connection becomes the caller's display provider: from then on the daemon sends it
    /// `ProviderRequest`s and it answers each with a `Response` carrying the daemon's end of a new
    /// lease agent's channel.
    Provide,
    /// Leases the output through the caller's display provider.
    /// Without `user` the seat shows a login screen.
    Start {
        seat: String,
        user: Option<String>,
        output: String,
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
    /// The policy as the daemon applies it.
    Policy,
    /// Adds `name` to `role` (admin, user, greeter) or removes it; for admins and root. The daemon
    /// checks the result as it would the file, writes the file and applies it to what starts next.
    #[serde(rename = "policy-edit")]
    PolicyEdit {
        add: bool,
        role: String,
        name: String,
    },
    /// Releases input that no seat holds (left by a daemon that died) and enables ports a replug
    /// left disabled; what the daemon also does when it starts.
    Recover,
}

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

/// From the daemon to a display provider: start a lease agent for output `lease`, for `seat` (its
/// name as `start` took it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderRequest {
    pub lease: String,
    pub seat: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// `<port>:<vendor>:<product>`, as `start` takes it.
    pub id: String,
    pub name: String,
    /// "removable", "fixed" or "unknown".
    pub removable: String,
    /// Whether the policy lets a seat take it.
    pub selectable: bool,
    /// The seat holding it, if any.
    pub seat: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatStatus {
    pub seat: String,
    pub user: String,
    pub output: String,
    pub devices: Vec<String>,
    /// "starting", "running", or "waiting" (running without its output: the primary session is
    /// gone and the seat waits for it to come back).
    pub state: String,
    pub pid: Option<u32>,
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
    /// `hello`: whether the caller has a display provider connected.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<bool>,
    /// `policy`, `policy-edit`: the policy now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::policy::Policy>,
    /// `recover`: what was released or enabled again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovered: Option<Vec<String>>,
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
