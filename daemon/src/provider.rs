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
}

impl Provider {
    fn lease(&self, outputs: &[String], seat: &str) -> io::Result<OwnedFd> {
        let req = ProviderRequest {
            lease: outputs.to_vec(),
            seat: seat.into(),
        };
        let bytes = serde_json::to_vec(&req).map_err(io::Error::other)?;
        unix::send(&self.sock, &bytes, &[])?;
        // the provider only starts a process: a few seconds is plenty
        let d = unix::recv(&self.sock, api::MAX_MESSAGE, Some(Duration::from_secs(10)))?;
        if d.hangup() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "gone"));
        }
        let resp: Response = serde_json::from_slice(&d.data)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if !resp.ok {
            let msg = resp.error.map(|e| e.message).unwrap_or_default();
            return Err(io::Error::other(msg));
        }
        let mut fds = d.fds.into_iter();
        match (fds.next(), fds.next()) {
            (Some(fd), None) => Ok(fd),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "no agent channel",
            )),
        }
    }
}

/// The providers connected now, by uid. A new connection of the same user replaces the old one.
#[derive(Default)]
pub struct Providers {
    map: Arc<Mutex<BTreeMap<u32, Arc<Mutex<Provider>>>>>,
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
    /// Adds the provider of `uid`; `gone` runs once it hangs up (unless a newer one replaced it).
    pub fn add(&self, uid: u32, sock: OwnedFd, gone: impl FnOnce() + Send + 'static) {
        let watch = sock.try_clone();
        let p = Arc::new(Mutex::new(Provider { sock }));
        self.map.lock().unwrap().insert(uid, Arc::clone(&p));
        let Ok(watch) = watch else {
            return;
        };
        let map = Arc::clone(&self.map);
        std::thread::spawn(move || {
            wait_hangup(&watch);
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

    /// The daemon's end of a new lease agent for `outputs`, from `uid`'s provider. A provider that
    /// fails is forgotten: its session is gone, or it is broken.
    pub fn lease(&self, uid: u32, outputs: &[String], seat: &str) -> io::Result<OwnedFd> {
        let p = self.map.lock().unwrap().get(&uid).cloned().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "no display provider in the session (hyprseat provide)",
            )
        })?;
        // one request at a time on a connection; other users' providers are not held up
        let result = p
            .lock()
            .unwrap()
            .lease(outputs, seat)
            .map_err(|e| io::Error::new(e.kind(), format!("the display provider: {e}")));
        if result.is_err() {
            let mut map = self.map.lock().unwrap();
            if map.get(&uid).is_some_and(|q| Arc::ptr_eq(q, &p)) {
                map.remove(&uid);
            }
        }
        result
    }
}
