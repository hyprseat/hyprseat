//! The two binary channels hyprseatd speaks:
//! - to a supervised Aquamarine compositor (B): docs/protocol/aq-supervisor-v1.md;
//! - to the lease agent in the primary session: agent/lease-agent.c (HSAG).

use crate::unix;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::Duration;

fn proto(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Our end of `AQ_SUPERVISOR_FD`.
pub struct Supervisor {
    sock: OwnedFd,
    seq: u32,
}

impl Supervisor {
    pub const MAGIC: u32 = 0x5653_5141; // "AQSV"
    pub const VERSION: u16 = 1;
    pub const DRM_DEVICE: u16 = 0x01;
    pub const DRM_REVOKED: u16 = 0x02;
    pub const INPUT_ADD: u16 = 0x03;
    pub const INPUT_REMOVE: u16 = 0x04;
    /// Back from a suspend: restore the outputs, as after a VT switch (patch 0010).
    pub const RESUMED: u16 = 0x05;
    /// HELLO's feature bit: DRM_DEVICE and DRM_REVOKED name a card's slot (patch 0012), so the
    /// compositor drives several cards.
    pub const FEATURE_DRM_SLOTS: u32 = 1 << 0;
    pub const HELLO: u16 = 0x80;
    pub const ACK: u16 = 0x81;
    const SIZE: usize = 20;

    pub fn new(sock: OwnedFd) -> Self {
        Supervisor { sock, seq: 0 }
    }

    pub fn socket(&self) -> &OwnedFd {
        &self.sock
    }

    fn encode(kind: u16, seq: u32, device: u32, status: i32) -> [u8; 20] {
        let mut m = [0u8; Self::SIZE];
        m[0..4].copy_from_slice(&Self::MAGIC.to_le_bytes());
        m[4..6].copy_from_slice(&Self::VERSION.to_le_bytes());
        m[6..8].copy_from_slice(&kind.to_le_bytes());
        m[8..12].copy_from_slice(&seq.to_le_bytes());
        m[12..16].copy_from_slice(&device.to_le_bytes());
        m[16..20].copy_from_slice(&status.to_le_bytes());
        m
    }

    /// (type, seq, device, status) of one message from the compositor, which must carry no
    /// descriptor.
    fn receive(&self, timeout: Duration) -> io::Result<(u16, u32, u32, i32)> {
        let d = unix::recv(&self.sock, 64, Some(timeout))?;
        if d.hangup() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the compositor closed its supervisor socket",
            ));
        }
        if d.truncated || d.data.len() != Self::SIZE || !d.fds.is_empty() {
            return Err(proto(format!(
                "malformed message from the compositor ({} bytes)",
                d.data.len()
            )));
        }
        let u32_at = |i: usize| u32::from_le_bytes(d.data[i..i + 4].try_into().unwrap());
        let magic = u32_at(0);
        let version = u16::from_le_bytes([d.data[4], d.data[5]]);
        if magic != Self::MAGIC || version != Self::VERSION {
            return Err(proto(format!("bad magic or version {magic:#x}/{version}")));
        }
        Ok((
            u16::from_le_bytes([d.data[6], d.data[7]]),
            u32_at(8),
            u32_at(12),
            u32_at(16) as i32,
        ))
    }

    /// Waits for the compositor's HELLO; its feature bits (`FEATURE_*`: 0 from a compositor
    /// older than them).
    pub fn hello(&self, timeout: Duration) -> io::Result<u32> {
        match self.receive(timeout)? {
            (Self::HELLO, _, features, _) => Ok(features),
            (kind, ..) => Err(proto(format!("expected HELLO, got {kind:#x}"))),
        }
    }

    /// Sends a request and waits for its ACK: Ok(()) or the compositor's errno.
    pub fn request(&mut self, kind: u16, fd: Option<&OwnedFd>, device: u32) -> io::Result<()> {
        self.seq = self.seq.wrapping_add(1).max(1);
        let fds: Vec<_> = fd.iter().map(|f| f.as_raw_fd()).collect();
        unix::send(&self.sock, &Self::encode(kind, self.seq, device, 0), &fds)?;
        match self.receive(Duration::from_secs(10))? {
            (Self::ACK, seq, _, status) if seq == self.seq => {
                if status == 0 {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(-status))
                }
            }
            (kind, seq, ..) => Err(proto(format!(
                "expected ACK {}, got {kind:#x}/{seq}",
                self.seq
            ))),
        }
    }
}

/// What the agent tells us.
#[derive(Debug)]
pub enum AgentEvent {
    /// A lease of the requested outputs on a card: its DRM fd.
    Granted(Card, OwnedFd),
    /// The card's lease ended (revoked by A, or the outputs went away).
    Finished(Card),
    /// A refused a lease (permission denied, output not offered).
    Denied(Card),
}

/// A graphics card, as the agent names it: the device number of its primary node.
pub type Card = u64;

/// Our end of the agent's `HYPRSEAT_AGENT_FD`.
pub struct Agent {
    sock: OwnedFd,
}

impl Agent {
    pub const MAGIC: u32 = 0x4741_5348; // "HSAG"
    pub const REQUEST: u32 = 0x01;
    pub const RELEASE: u32 = 0x02;
    pub const GRANTED: u32 = 0x81;
    pub const FINISHED: u32 = 0x82;
    pub const DENIED: u32 = 0x83;

    pub fn new(sock: OwnedFd) -> Self {
        Agent { sock }
    }

    pub fn socket(&self) -> &OwnedFd {
        &self.sock
    }

    const SIZE: usize = 16;

    /// The supervisor's requests are for every card (0).
    fn send(&self, kind: u32) -> io::Result<()> {
        let mut m = [0u8; Self::SIZE];
        m[0..4].copy_from_slice(&Self::MAGIC.to_ne_bytes());
        m[4..8].copy_from_slice(&kind.to_ne_bytes());
        unix::send(&self.sock, &m, &[])
    }

    pub fn request(&self) -> io::Result<()> {
        self.send(Self::REQUEST)
    }

    pub fn release(&self) -> io::Result<()> {
        self.send(Self::RELEASE)
    }

    /// The next event; Ok(None) on timeout.
    pub fn next(&self, timeout: Option<Duration>) -> io::Result<Option<AgentEvent>> {
        let d = match unix::recv(&self.sock, 64, timeout) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(None),
            Err(e) => return Err(e),
        };
        if d.hangup() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the agent is gone",
            ));
        }
        if d.truncated || d.data.len() != Self::SIZE {
            return Err(proto("malformed message from the agent".into()));
        }
        let magic = u32::from_ne_bytes(d.data[0..4].try_into().unwrap());
        let kind = u32::from_ne_bytes(d.data[4..8].try_into().unwrap());
        let card = u64::from_ne_bytes(d.data[8..16].try_into().unwrap());
        if magic != Self::MAGIC {
            return Err(proto(format!("bad agent magic {magic:#x}")));
        }
        let mut fds = d.fds.into_iter();
        let ev = match (kind, fds.next(), fds.next()) {
            (Self::GRANTED, Some(fd), None) => AgentEvent::Granted(card, fd),
            (Self::FINISHED, None, None) => AgentEvent::Finished(card),
            (Self::DENIED, None, None) => AgentEvent::Denied(card),
            _ => return Err(proto(format!("unexpected agent message {kind:#x}"))),
        };
        Ok(Some(ev))
    }
}
