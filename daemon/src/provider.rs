//! Display providers: one connection per primary user (`hyprseat provide`, running for the whole of
//! their session), through which the daemon asks for lease agents. See docs/design/m3.md.

use crate::api::{self, ProviderRequest, Response};
use crate::unix;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Provider {
    sock: OwnedFd,
    /// One request at a time on a connection; other users' providers are not held up. Whether the answer
    /// to the last one is still to come.
    asking: Mutex<bool>,
    patience: Duration,
}

/// Why a provider gave no lease agent.
enum NoAgent {
    /// It said no (the last screen of its desktop stays there): it is well, and is asked again
    /// the next time.
    Refused(String),
    /// It has not said anything yet: its desktop is at something else (short of memory, say), and may be
    /// for a while. The seats it lent screens to go on with them.
    Late,
    /// It is gone, or does not answer as it should.
    Broken(io::Error),
}

impl From<io::Error> for NoAgent {
    fn from(e: io::Error) -> Self {
        NoAgent::Broken(e)
    }
}

impl Provider {
    fn lease(&self, outputs: &[String], seat: &str) -> Result<OwnedFd, NoAgent> {
        let mut late = self.asking.lock().unwrap();
        if *late {
            // nobody waits for that one any more: the agent it brings ends as its channel closes. If it is
            // still to come, whoever asks now need not wait as long again to hear so
            drop(self.answer(Duration::ZERO)?);
            *late = false;
        }
        let req = ProviderRequest {
            lease: outputs.to_vec(),
            seat: seat.into(),
        };
        let bytes = serde_json::to_vec(&req).map_err(io::Error::other)?;
        unix::send(&self.sock, &bytes, &[])?;
        let d = self
            .answer(self.patience)
            .inspect_err(|e| *late = matches!(e, NoAgent::Late))?;
        let resp: Response = serde_json::from_slice(&d.data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if !resp.ok {
            let msg = resp.error.map(|e| e.message).unwrap_or_default();
            return Err(NoAgent::Refused(msg));
        }
        let mut fds = d.fds.into_iter();
        match (fds.next(), fds.next()) {
            (Some(fd), None) => Ok(fd),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "no agent channel").into()),
        }
    }

    /// What it says next, if it does within `patience`.
    fn answer(&self, patience: Duration) -> Result<unix::Datagram, NoAgent> {
        match unix::recv(&self.sock, api::MAX_MESSAGE, Some(patience)) {
            Ok(d) if d.hangup() => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "gone").into()),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Err(NoAgent::Late),
            r => Ok(r?),
        }
    }
}

/// The providers connected now, by uid. A new connection of the same user replaces the old one.
pub struct Providers {
    map: Arc<Mutex<BTreeMap<u32, Arc<Provider>>>>,
    /// How long one may take to answer: it asks its compositor, and starts a process.
    patience: Duration,
}

impl Default for Providers {
    fn default() -> Self {
        Providers {
            map: Default::default(),
            patience: Duration::from_secs(10),
        }
    }
}

/// Blocks until the other end of `sock` hangs up (reads nothing).
fn wait_hangup(sock: &OwnedFd) {
    loop {
        let mut pfd = libc::pollfd {
            fd: sock.as_raw_fd(),
            events: libc::POLLRDHUP,
            revents: 0,
        };
        // SAFETY: one pollfd we own.
        let r = unsafe { libc::poll(&mut pfd, 1, -1) };
        if r < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        if r != 0 {
            return;
        }
    }
}

impl Providers {
    /// Adds the provider of `uid`; `gone` runs once it hangs up, or is hung up on (unless a newer
    /// one replaced it).
    pub fn add(&self, uid: u32, sock: OwnedFd, gone: impl FnOnce() + Send + 'static) {
        let p = Arc::new(Provider {
            sock,
            asking: Mutex::new(false),
            patience: self.patience,
        });
        self.map.lock().unwrap().insert(uid, Arc::clone(&p));
        let map = Arc::clone(&self.map);
        std::thread::spawn(move || {
            wait_hangup(&p.sock);
            let mut m = map.lock().unwrap();
            if m.get(&uid).is_some_and(|q| Arc::ptr_eq(q, &p)) {
                m.remove(&uid);
                drop(m);
                gone();
            }
        });
    }

    /// The users with a provider connected.
    pub fn users(&self) -> Vec<u32> {
        self.map.lock().unwrap().keys().copied().collect()
    }

    /// Whether `uid` has a provider connected (as far as the daemon knows: a provider whose session
    /// just ended is noticed at the next request).
    pub fn has(&self, uid: u32) -> bool {
        self.map.lock().unwrap().contains_key(&uid)
    }

    /// The daemon's end of a new lease agent for `outputs`, from `uid`'s provider. One that refuses, or
    /// takes its time, stays, as well as before; one that fails is hung up on: if its session is still
    /// there, systemd starts another, which connects again. (With it go the agents it started, and the
    /// screens of every seat it lends to.)
    pub fn lease(&self, uid: u32, outputs: &[String], seat: &str) -> io::Result<OwnedFd> {
        let p = self.map.lock().unwrap().get(&uid).cloned().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no display provider in the session (hyprseat provide)",
            )
        })?;
        p.lease(outputs, seat).map_err(|e| match e {
            NoAgent::Refused(e) => io::Error::other(format!("the display provider: {e}")),
            NoAgent::Late => io::Error::new(
                io::ErrorKind::TimedOut,
                "the display provider: its desktop does not answer: try again in a moment",
            ),
            NoAgent::Broken(e) => {
                // SAFETY: a socket we own; the thread that watches it forgets the provider.
                unsafe { libc::shutdown(p.sock.as_raw_fd(), libc::SHUT_RDWR) };
                io::Error::new(e.kind(), format!("the display provider: {e}"))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// A provider that answers every request with `answers`, one after the other, then hangs up;
    /// its thread gives back how many requests it was sent.
    fn provider(answers: Vec<Vec<u8>>) -> (OwnedFd, std::thread::JoinHandle<usize>) {
        let (ours, theirs) = unix::seqpacket_pair().unwrap();
        let t = std::thread::spawn(move || {
            let mut asked = 0;
            for a in answers {
                let d = unix::recv(&theirs, api::MAX_MESSAGE, None).unwrap();
                if d.hangup() {
                    return asked;
                }
                asked += 1;
                let (agent, _) = unix::seqpacket_pair().unwrap();
                let ok = serde_json::from_slice::<Response>(&a).is_ok_and(|r| r.ok);
                let fds: Vec<_> = ok.then_some(agent.as_raw_fd()).into_iter().collect();
                unix::send(&theirs, &a, &fds).unwrap();
            }
            // it stays until the service hangs up
            let _ = unix::recv(&theirs, api::MAX_MESSAGE, None);
            asked
        });
        (ours, t)
    }

    fn said(r: Response) -> Vec<u8> {
        serde_json::to_vec(&r).unwrap()
    }

    #[test]
    fn a_provider_that_refuses_is_asked_again() {
        let only = "HDMI-A-1 is the only screen of this session: it stays";
        let (sock, t) = provider(vec![
            said(Response::err(api::ErrorKind::Failed, only)),
            said(Response::ok()),
        ]);
        let p = Providers::default();
        p.add(1000, sock, || {});
        let e = p.lease(1000, &["HDMI-A-1".into()], "tv").unwrap_err();
        assert!(e.to_string().ends_with(only), "{e}");
        assert!(p.has(1000), "it said no: it is not gone");
        p.lease(1000, &["DP-1".into()], "tv").unwrap();
        drop(t); // it hangs up only when the service does, which is never here
    }

    #[test]
    fn a_provider_that_fails_is_hung_up_on_and_its_end_told() {
        let (sock, t) = provider(vec![b"what?".to_vec()]);
        let p = Providers::default();
        let (tell, told) = std::sync::mpsc::channel();
        p.add(1000, sock, move || tell.send(()).unwrap());
        p.lease(1000, &["DP-1".into()], "tv").unwrap_err();
        // it hears of it (and systemd starts another), and so does who asked to know
        assert_eq!(t.join().unwrap(), 1);
        told.recv_timeout(Duration::from_secs(5)).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while p.has(1000) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            p.lease(1000, &["DP-1".into()], "tv").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    /// A desktop short of memory, say: the agents of its provider hold the screens of every seat it lends
    /// to, and they go on.
    #[test]
    fn a_provider_that_takes_its_time_stays() {
        let (sock, theirs) = unix::seqpacket_pair().unwrap();
        let p = Providers {
            patience: Duration::from_millis(200),
            ..Default::default()
        };
        p.add(1000, sock, || {});
        let agent = |name: &'static str| {
            // what it is asked, and later its answer: an agent that says its name
            let d = unix::recv(&theirs, api::MAX_MESSAGE, None).unwrap();
            let r: ProviderRequest = serde_json::from_slice(&d.data).unwrap();
            assert_eq!(r.seat, name);
            let (ours, end) = unix::seqpacket_pair().unwrap();
            unix::send(&theirs, &said(Response::ok()), &[end.as_raw_fd()]).unwrap();
            let _ = unix::send(&ours, name.as_bytes(), &[]);
            ours
        };
        let ask = |seat: &str| p.lease(1000, &["DP-1".into()], seat);
        assert_eq!(ask("tv").unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(p.has(1000), "it is not gone");
        // nobody else waits as long for it
        let from = Instant::now();
        assert_eq!(ask("couch").unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(
            from.elapsed() < Duration::from_millis(100),
            "{:?}",
            from.elapsed()
        );
        // it answers, late: that agent is nobody's, and ends; the next one asked for is whose it is
        let late = agent("tv");
        std::thread::scope(|s| {
            let desk = s.spawn(|| ask("desk").unwrap());
            let _agent = agent("desk");
            let desk = desk.join().unwrap();
            assert_eq!(unix::recv(&desk, 64, None).unwrap().data, b"desk");
        });
        let ended = unix::recv(&late, 64, Some(Duration::from_secs(1)));
        let ended = ended.map_or_else(
            |e| e.kind() == io::ErrorKind::ConnectionReset,
            |d| d.hangup(),
        );
        assert!(ended, "the late one is still there");
        assert!(p.has(1000));
    }
}
