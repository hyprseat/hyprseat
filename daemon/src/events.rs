//! `watch` connections: they get an `Event` each time what an op reports changes.
//!
//! The daemon does not keep track of every place where something changes. It describes what each
//! op would answer now (`update`), after each request and once a second, and an event goes out when
//! that description is not the same as the last one. Events of a kind not sent yet are merged: a
//! slow client gets each kind once, not a backlog.

use crate::api;
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

/// At most this many `watch` connections per user, and for everyone who is not an admin together:
/// nobody can keep an admin's interface from hearing what changes.
pub const PER_USER: usize = 8;
pub const OTHERS: usize = 64;

struct Watcher {
    sock: OwnedFd,
    uid: u32,
    admin: bool,
    pending: BTreeSet<&'static str>,
}

#[derive(Default)]
struct Inner {
    watchers: Vec<Watcher>,
    /// A hash of the last description of each kind.
    last: BTreeMap<&'static str, u64>,
    quit: bool,
}

impl Inner {
    fn room(&self, uid: u32, admin: bool) -> Result<(), String> {
        if !admin && self.watchers.iter().filter(|w| !w.admin).count() >= OTHERS {
            return Err("too many watchers".into());
        }
        if self.watchers.iter().filter(|w| w.uid == uid).count() >= PER_USER {
            return Err(format!("at most {PER_USER} watchers per user"));
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Events {
    inner: Mutex<Inner>,
    wake: Condvar,
}

impl Events {
    /// Starts the thread that sends the events and drops the connections that hung up.
    pub fn start() -> Arc<Events> {
        let e = Arc::new(Events::default());
        let w = Arc::downgrade(&e);
        thread::spawn(move || loop {
            let Some(e) = w.upgrade() else { return };
            if !e.send_pending() {
                return;
            }
        });
        e
    }

    /// Adds a connection; refused past the limits.
    pub fn add(&self, sock: OwnedFd, uid: u32, admin: bool) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap();
        // one at a time: those who come together would all find the same place free
        inner.room(uid, admin)?;
        inner.watchers.push(Watcher {
            sock,
            uid,
            admin,
            pending: BTreeSet::new(),
        });
        Ok(())
    }

    /// Whether `uid` may add a connection now.
    pub fn room(&self, uid: u32, admin: bool) -> Result<(), String> {
        self.inner.lock().unwrap().room(uid, admin)
    }

    /// Whether anyone is watching: if not, there is nothing to describe.
    pub fn any(&self) -> bool {
        !self.inner.lock().unwrap().watchers.is_empty()
    }

    /// Records what `kind` (one of `api::EVENTS`) would report now; if it is not what it was, every
    /// watcher gets the event. The first description of a kind only sets where to start from.
    pub fn update(&self, kind: &'static str, now: &impl serde::Serialize) {
        debug_assert!(api::EVENTS.contains(&kind));
        let mut h = DefaultHasher::new();
        serde_json::to_string(now).unwrap_or_default().hash(&mut h);
        let h = h.finish();
        let mut inner = self.inner.lock().unwrap();
        match inner.last.insert(kind, h) {
            Some(before) if before != h => {
                for w in &mut inner.watchers {
                    w.pending.insert(kind);
                }
                self.wake.notify_all();
            }
            _ => {}
        }
    }

    /// Stops the sending thread and closes every connection.
    pub fn stop(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.quit = true;
        inner.watchers.clear();
        self.wake.notify_all();
    }

    /// One round: waits for something to send (or a second), sends what each watcher can take now
    /// and drops those that hung up. False once stopped.
    fn send_pending(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        let mut inner = self
            .wake
            .wait_timeout(inner, Duration::from_secs(1))
            .unwrap()
            .0;
        if inner.quit {
            return false;
        }
        inner.watchers.retain_mut(|w| {
            if hung_up(&w.sock) {
                return false;
            }
            while let Some(kind) = w.pending.first().copied() {
                let msg = serde_json::to_vec(&api::Event {
                    event: kind.to_string(),
                })
                .unwrap_or_default();
                // SAFETY: a valid buffer, its length.
                let n = unsafe {
                    libc::send(
                        w.sock.as_raw_fd(),
                        msg.as_ptr().cast(),
                        msg.len(),
                        libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                    )
                };
                if n >= 0 {
                    w.pending.remove(kind);
                    continue;
                }
                let e = std::io::Error::last_os_error();
                return matches!(e.raw_os_error(), Some(libc::EAGAIN) | Some(libc::EINTR));
            }
            true
        });
        true
    }
}

/// The other end closed the connection (or sent something: a watcher only listens).
fn hung_up(sock: &OwnedFd) -> bool {
    let mut p = libc::pollfd {
        fd: sock.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    let n = unsafe { libc::poll(&mut p, 1, 0) };
    n > 0 && p.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unix;

    fn recv(sock: &OwnedFd) -> Option<String> {
        let d = unix::recv(sock, 4096, Some(Duration::from_secs(3))).ok()?;
        let e: api::Event = serde_json::from_slice(&d.data).ok()?;
        Some(e.event)
    }

    #[test]
    fn changes_are_sent_once_and_merged() {
        let ev = Events::start();
        let (ours, theirs) = unix::seqpacket_pair().unwrap();
        ev.add(ours, 1000, false).unwrap();
        ev.update("seats", &vec!["a"]);
        ev.update("seats", &vec!["a"]); // the same: nothing
        ev.update("seats", &vec!["a", "b"]);
        ev.update("seats", &vec!["a", "b", "c"]); // merged with the one before if not sent yet
        assert_eq!(recv(&theirs).as_deref(), Some("seats"));
        ev.update("devices", &1);
        ev.update("devices", &2);
        let next = recv(&theirs);
        assert!(matches!(next.as_deref(), Some("devices") | Some("seats")));
        ev.stop();
    }

    #[test]
    fn those_who_come_together_do_not_pass_the_limit() {
        for _ in 0..50 {
            let ev = Events::default();
            let together = std::sync::Barrier::new(4 * PER_USER);
            let (_theirs, ours): (Vec<_>, Vec<_>) = (0..4 * PER_USER)
                .map(|_| unix::seqpacket_pair().unwrap())
                .unzip();
            let served = thread::scope(|s| {
                let all: Vec<_> = ours
                    .into_iter()
                    .map(|sock| {
                        s.spawn(|| {
                            together.wait();
                            ev.add(sock, 7, false).is_ok()
                        })
                    })
                    .collect();
                all.into_iter()
                    .filter_map(|t| t.join().unwrap().then_some(()))
                    .count()
            });
            assert_eq!(served, PER_USER);
        }
    }

    #[test]
    fn limits_and_hangups() {
        let ev = Events::start();
        let mut keep = Vec::new();
        for _ in 0..PER_USER {
            let (a, b) = unix::seqpacket_pair().unwrap();
            ev.add(a, 7, false).unwrap();
            keep.push(b);
        }
        let (a, _b) = unix::seqpacket_pair().unwrap();
        assert!(ev.add(a, 7, false).is_err());
        // whatever all the others do, an admin's interface is told
        for uid in 100.. {
            let (a, b) = unix::seqpacket_pair().unwrap();
            if ev.add(a, uid, false).is_err() {
                break;
            }
            keep.push(b);
        }
        assert_eq!(keep.len(), OTHERS);
        let (a, b) = unix::seqpacket_pair().unwrap();
        ev.add(a, 1000, true).unwrap();
        keep.push(b);
        keep.clear(); // they hang up
        ev.update("policy", &1);
        ev.update("policy", &2);
        for _ in 0..30 {
            if !ev.any() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(!ev.any());
        ev.stop();
    }
}
