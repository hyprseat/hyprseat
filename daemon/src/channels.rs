//! The two binary channels hyprseatd speaks:
//! - to a supervised Aquamarine compositor (B): docs/protocol/aq-supervisor-v1.md;
//! - to the lease agent in the primary session: agent/lease-agent.c (HSAG).

use crate::handover::MAX_FDS_PER_SEAT;
use crate::unix::{self, Apart};
use std::collections::VecDeque;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn proto(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

/// Our end of `AQ_SUPERVISOR_FD`. At the other is a user's own program, whatever it sends.
pub struct Supervisor {
    sock: Arc<Apart<OwnedFd>>,
    seq: u32,
    /// How long the compositor may take to answer: a computer just back from a suspend, or a card slow
    /// to set a mode, takes seconds. A tenth of it once something was not answered in time: it hangs,
    /// or is still at that, and whoever asks for ten things is not to wait ten times as long.
    pub patience: Duration,
    /// What it had not answered when its time was up. The answers may still come, in order.
    late: Vec<Asked>,
    /// Those that came while something else was asked.
    overheard: VecDeque<(Asked, Answer)>,
    /// How many answers may come to what the daemon before this one asked.
    strays: u8,
}

/// A request to the compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked {
    seq: u32,
    pub kind: u16,
    pub device: u32,
}

/// An answer: Ok, or the compositor's errno.
type Answer = io::Result<()>;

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
        Supervisor {
            sock: Arc::new(Apart::new(sock)),
            seq: 0,
            patience: Duration::from_secs(10),
            late: Vec::new(),
            overheard: VecDeque::new(),
            strays: 0,
        }
    }

    /// The channel to a compositor another daemon started. That one may have asked things not answered
    /// yet, to take back each device of the seat and a few more: the numbers go on from the clock's
    /// seconds, past any it used.
    pub fn taken_over(sock: OwnedFd) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Supervisor {
            seq: now.map_or(0, |t| t.as_secs() as u32),
            strays: 2 * MAX_FDS_PER_SEAT as u8,
            ..Self::new(sock)
        }
    }

    pub fn socket(&self) -> &OwnedFd {
        &self.sock
    }

    /// The socket for whoever may have to cut it (`guard`), as long as this is there: it is closed
    /// with this.
    pub fn channel(&self) -> Weak<Apart<OwnedFd>> {
        Arc::downgrade(&self.sock)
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
        let (d, fds) = unix::recv_plain(&self.sock, 64, Some(timeout))?;
        if d.hangup() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the compositor closed its supervisor socket",
            ));
        }
        if d.truncated || d.data.len() != Self::SIZE || fds {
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

    /// Whether something it was asked is still to be answered.
    pub fn busy(&self) -> bool {
        !self.late.is_empty()
    }

    /// Whether the compositor closed its end: it is gone.
    pub fn hung_up(&self) -> bool {
        let mut p = libc::pollfd {
            fd: self.sock.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        unsafe { libc::poll(&mut p, 1, 0) > 0 && p.revents & libc::POLLHUP != 0 }
    }

    /// Sends a request and waits for its ACK: Ok(()) or the compositor's errno. `TimedOut`: it has
    /// not answered yet; when it does, `heard` says what, or `overheard`.
    pub fn request(&mut self, kind: u16, fd: Option<&OwnedFd>, device: u32) -> io::Result<()> {
        self.seq = self.seq.wrapping_add(1).max(1);
        let asked = Asked {
            seq: self.seq,
            kind,
            device,
        };
        let fds: Vec<_> = fd.iter().map(|f| f.as_raw_fd()).collect();
        let message = Self::encode(kind, asked.seq, device, 0);
        unix::send_now(&self.sock, &message, &fds).map_err(|e| match e.kind() {
            // it has read nothing for hundreds of them, and never will
            io::ErrorKind::WouldBlock => {
                io::Error::new(io::ErrorKind::TimedOut, "no reply: it reads nothing")
            }
            _ => e,
        })?;
        let patience = if self.late.is_empty() {
            self.patience
        } else {
            self.patience / 10
        };
        let until = Instant::now() + patience;
        loop {
            match self.receive(until.saturating_duration_since(Instant::now())) {
                Ok((Self::ACK, seq, _, status)) if seq == asked.seq => {
                    // it answers in order: what it has not said by now, it never will
                    self.late.clear();
                    return Self::answer(status);
                }
                // to something asked before
                Ok((Self::ACK, seq, _, status)) => {
                    let asked = self.known(seq)?;
                    self.overheard
                        .extend(asked.map(|a| (a, Self::answer(status))));
                }
                Ok((kind, seq, ..)) => {
                    return Err(proto(format!(
                        "expected ACK {}, got {kind:#x}/{seq}",
                        asked.seq
                    )))
                }
                Err(e) => {
                    if e.kind() == io::ErrorKind::TimedOut {
                        self.late.push(asked);
                    }
                    return Err(e);
                }
            }
        }
    }

    fn answer(status: i32) -> Answer {
        match status {
            0 => Ok(()),
            e => Err(io::Error::from_raw_os_error(e.saturating_neg())),
        }
    }

    /// A late answer that came while something else was asked.
    pub fn overheard(&mut self) -> Option<(Asked, Answer)> {
        self.overheard.pop_front()
    }

    /// Closes the channel: a compositor ends without it.
    pub fn hang_up(&self) {
        // SAFETY: plain call on our own socket.
        unsafe { libc::shutdown(self.sock.as_raw_fd(), libc::SHUT_RDWR) };
    }

    /// The request `seq` answers, of those whose time was up: it and those before it are settled.
    /// None: one of the daemon before this. Err: of nobody's.
    fn known(&mut self, seq: u32) -> io::Result<Option<Asked>> {
        if let Some(i) = self.late.iter().position(|a| a.seq == seq) {
            return Ok(self.late.drain(..=i).next_back());
        }
        self.strays = self
            .strays
            .checked_sub(1)
            .ok_or_else(|| proto(format!("an answer to {seq}, which nobody asked")))?;
        Ok(None)
    }

    /// Reads what the compositor said while nobody was asking: the answer to a request whose time was
    /// up (None: one of the daemon before this). Err: it closed the channel, or says what it has no
    /// business to say.
    pub fn heard(&mut self) -> io::Result<Option<(Asked, Answer)>> {
        match self.receive(Duration::ZERO)? {
            (Self::ACK, seq, _, status) => Ok(self.known(seq)?.map(|a| (a, Self::answer(status)))),
            (kind, ..) => Err(proto(format!("got {kind:#x} unasked"))),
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
