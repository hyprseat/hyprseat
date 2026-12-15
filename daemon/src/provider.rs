//! Display providers: one connection per primary user (`hyprseat provide`, running for the whole of
//! their session), through which the daemon asks for lease agents. See docs/design/m3.md.

use crate::api::{self, ProviderRequest, Response};
use crate::unix;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Provider {
    sock: OwnedFd,
}

impl Provider {
    fn lease(&self, output: &str, seat: &str) -> io::Result<OwnedFd> {
        let req = ProviderRequest {
            lease: output.into(),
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
    map: Mutex<BTreeMap<u32, Arc<Mutex<Provider>>>>,
}

impl Providers {
    pub fn add(&self, uid: u32, sock: OwnedFd) {
        let p = Arc::new(Mutex::new(Provider { sock }));
        self.map.lock().unwrap().insert(uid, p);
    }

    /// Whether `uid` has a provider connected (as far as the daemon knows: a provider whose session
    /// just ended is noticed at the next request).
    pub fn has(&self, uid: u32) -> bool {
        self.map.lock().unwrap().contains_key(&uid)
    }

    /// The daemon's end of a new lease agent for `output`, from `uid`'s provider. A provider that
    /// fails is forgotten: its session is gone, or it is broken.
    pub fn lease(&self, uid: u32, output: &str, seat: &str) -> io::Result<OwnedFd> {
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
            .lease(output, seat)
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
