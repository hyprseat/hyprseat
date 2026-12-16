//! Notices for people at the seats: a drive they can unplug, an admin who wants to eject one of
//! theirs, their seat about to stop, a device that arrives or leaves, a drive shared with them.
//! Kept a little while, per user; each user reads only theirs (`notices`), and the seat panel
//! shows them as desktop notifications.

use crate::api::Notice;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// How long a notice is kept, in seconds.
pub const KEEP: u64 = 600;
/// At most this many kept per user (the oldest go first).
pub const PER_USER: usize = 32;

#[derive(Default)]
pub struct Notices {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    next: u64,
    /// (uid, notice), oldest first.
    list: VecDeque<(u32, Notice)>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Notices {
    /// Adds `n` for `uid`, with its id and time set; returns the id.
    pub fn add(&self, uid: u32, mut n: Notice) -> u64 {
        let mut inner = self.inner.lock().unwrap();
        inner.next += 1;
        n.id = inner.next;
        n.at = now();
        let cutoff = n.at.saturating_sub(KEEP);
        inner.list.retain(|(_, x)| x.at >= cutoff);
        let mine: Vec<u64> = inner
            .list
            .iter()
            .filter(|(u, _)| *u == uid)
            .map(|(_, x)| x.id)
            .collect();
        if mine.len() >= PER_USER {
            let drop = mine[..=mine.len() - PER_USER].to_vec();
            inner.list.retain(|(_, x)| !drop.contains(&x.id));
        }
        let id = n.id;
        inner.list.push_back((uid, n));
        id
    }

    /// `uid`'s notices from the last ten minutes, oldest first.
    pub fn of(&self, uid: u32) -> Vec<Notice> {
        let cutoff = now().saturating_sub(KEEP);
        self.inner
            .lock()
            .unwrap()
            .list
            .iter()
            .filter(|(u, n)| *u == uid && n.at >= cutoff)
            .map(|(_, n)| n.clone())
            .collect()
    }

    /// The id of the last notice given to anyone: what `watch` compares.
    pub fn last(&self) -> u64 {
        self.inner.lock().unwrap().next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(kind: &str) -> Notice {
        Notice {
            kind: kind.into(),
            ..Notice::default()
        }
    }

    #[test]
    fn each_user_reads_theirs() {
        let ns = Notices::default();
        let a = ns.add(1000, n("unplug"));
        let b = ns.add(1001, n("stopping"));
        assert!(b > a);
        assert_eq!(ns.of(1000).len(), 1);
        assert_eq!(ns.of(1000)[0].kind, "unplug");
        assert_eq!(ns.of(1001)[0].kind, "stopping");
        assert!(ns.of(1002).is_empty());
        assert_eq!(ns.last(), b);
    }

    #[test]
    fn only_the_last_ones_are_kept() {
        let ns = Notices::default();
        for _ in 0..PER_USER + 5 {
            ns.add(1000, n("device-added"));
        }
        ns.add(1001, n("shared"));
        let mine = ns.of(1000);
        assert_eq!(mine.len(), PER_USER);
        assert_eq!(mine[0].id, 6);
        assert_eq!(ns.of(1001).len(), 1);
    }
}
