//! The protocol SDDM's greeter speaks to its daemon (SDDM 0.21, `src/common/Messages.h`), so that the
//! stock `sddm-greeter-qt6` and its themes can log users in on a secondary seat. A local stream
//! socket; messages back to back in `QDataStream` encoding: big-endian `quint32`, and `QString` as a
//! byte length (`0xffffffff` for a null string) followed by UTF-16BE. See docs/design/m3.md.

use crate::secret::Secret;

/// From the greeter.
#[derive(Debug, PartialEq, Eq)]
pub enum GreeterMessage {
    Connect,
    Login {
        user: String,
        password: Secret,
        /// The session the user chose (type, desktop file); a secondary seat ignores it.
        session: (u32, String),
    },
    /// PowerOff, Reboot, Suspend, Hibernate, HybridSleep: a secondary seat refuses them all.
    Power(u32),
}

/// From us.
#[derive(Debug, PartialEq, Eq)]
pub enum DaemonMessage {
    HostName(String),
    Capabilities(u32),
    LoginSucceeded,
    LoginFailed,
    InformationMessage(String),
}

/// Longest string we take from a greeter (bytes of UTF-16): user names and passwords are short.
const MAX_STRING: u32 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Not a message of the protocol: the connection must be dropped.
    Invalid(String),
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    /// None: the message is not complete yet.
    fn u32(&mut self) -> Option<u32> {
        let b = self.buf.get(self.at..self.at + 4)?;
        self.at += 4;
        Some(u32::from_be_bytes(b.try_into().unwrap()))
    }

    fn bytes(&mut self) -> Result<Option<Vec<u8>>, ParseError> {
        let Some(len) = self.u32() else {
            return Ok(None);
        };
        if len == u32::MAX {
            return Ok(Some(Vec::new())); // a null QString
        }
        if len > MAX_STRING || len % 2 != 0 {
            return Err(ParseError::Invalid(format!("string of {len} bytes")));
        }
        let Some(b) = self.buf.get(self.at..self.at + len as usize) else {
            return Ok(None);
        };
        self.at += len as usize;
        Ok(Some(b.to_vec()))
    }

    fn string(&mut self) -> Result<Option<String>, ParseError> {
        let Some(b) = self.bytes()? else {
            return Ok(None);
        };
        let units: Vec<u16> = b
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16(&units)
            .map(Some)
            .map_err(|_| ParseError::Invalid("bad UTF-16".into()))
    }

    /// A string that must not linger in memory: decoded into a `Secret`, the raw bytes wiped.
    fn secret(&mut self) -> Result<Option<Secret>, ParseError> {
        let Some(b) = self.bytes()? else {
            return Ok(None);
        };
        let raw = Secret::new(b);
        let mut out = Secret::new(Vec::with_capacity(raw.len()));
        for unit in char::decode_utf16(
            raw.as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c)),
        ) {
            let c = unit.map_err(|_| ParseError::Invalid("bad UTF-16".into()))?;
            let mut tmp = [0u8; 4];
            out.extend(c.encode_utf8(&mut tmp).as_bytes());
            tmp.fill(0);
        }
        Ok(Some(out))
    }
}

/// Reads the first message of `buf`: `Ok(None)` if it is not complete yet, otherwise the message and
/// how many bytes it took.
pub fn parse(buf: &[u8]) -> Result<Option<(GreeterMessage, usize)>, ParseError> {
    let mut r = Reader { buf, at: 0 };
    let Some(kind) = r.u32() else {
        return Ok(None);
    };
    let msg = match kind {
        0 => GreeterMessage::Connect,
        1 => {
            let Some(user) = r.string()? else {
                return Ok(None);
            };
            let Some(password) = r.secret()? else {
                return Ok(None);
            };
            let Some(kind) = r.u32() else {
                return Ok(None);
            };
            let Some(file) = r.string()? else {
                return Ok(None);
            };
            GreeterMessage::Login {
                user,
                password,
                session: (kind, file),
            }
        }
        2..=6 => GreeterMessage::Power(kind),
        _ => return Err(ParseError::Invalid(format!("unknown message {kind}"))),
    };
    Ok(Some((msg, r.at)))
}

fn put_string(out: &mut Vec<u8>, s: &str) {
    let units: Vec<u16> = s.encode_utf16().collect();
    out.extend((units.len() as u32 * 2).to_be_bytes());
    for u in units {
        out.extend(u.to_be_bytes());
    }
}

impl DaemonMessage {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            DaemonMessage::HostName(s) => {
                out.extend(0u32.to_be_bytes());
                put_string(&mut out, s);
            }
            DaemonMessage::Capabilities(c) => {
                out.extend(1u32.to_be_bytes());
                out.extend(c.to_be_bytes());
            }
            DaemonMessage::LoginSucceeded => out.extend(2u32.to_be_bytes()),
            DaemonMessage::LoginFailed => out.extend(3u32.to_be_bytes()),
            DaemonMessage::InformationMessage(s) => {
                out.extend(4u32.to_be_bytes());
                put_string(&mut out, s);
            }
        }
        out
    }
}

/// What a greeter would send, for tests.
pub fn encode_login(user: &str, password: &str, session: (u32, &str)) -> Vec<u8> {
    let mut out = 1u32.to_be_bytes().to_vec();
    put_string(&mut out, user);
    put_string(&mut out, password);
    out.extend(session.0.to_be_bytes());
    put_string(&mut out, session.1);
    out
}
