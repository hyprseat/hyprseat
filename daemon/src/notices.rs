//! Notices for people at the seats: a drive they can unplug, an admin who wants to eject one of
//! theirs, their seat about to stop, a device that arrives or leaves, a drive shared with them; and
//! for an admin, a program at one of their seats that went for another screen's picture (`PEEKED`).
//! Kept a little while, per user, the last kind also across restarts (`memory`); each user reads only
//! theirs (`notices`), and the interface shows them as desktop notifications.

use crate::api::Notice;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// How long a notice is kept, in seconds.
pub const KEEP: u64 = 600;
/// At most this many kept per user (the oldest go first).
pub const PER_USER: usize = 32;

/// The kind of what an admin must hear, also one who was away: kept for a day, and no other notice
/// takes its place, nor it another's. Of the same person at the same seat, the last one.
pub const PEEKED: &str = "peeked";
const KEEP_PEEKED: u64 = 24 * 3600;

fn is_kept(n: &Notice, now: u64) -> bool {
    let keep = if n.kind == PEEKED { KEEP_PEEKED } else { KEEP };
    n.at >= now.saturating_sub(keep)
}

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
    /// With what the daemon before this one kept (`to_keep`): the next go on from its numbers.
    pub fn with(kept: Vec<(u32, Notice)>) -> Self {
        let next = kept.iter().map(|(_, n)| n.id).max().unwrap_or(0);
        let list = kept.into();
        Notices {
            inner: Mutex::new(Inner { next, list }),
        }
    }

    /// What the next daemon must know (`memory`): what an admin must hear, for as long as it is kept.
    pub fn to_keep(&self) -> Vec<(u32, Notice)> {
        let now = now();
        let inner = self.inner.lock().unwrap();
        let kept = inner.list.iter();
        kept.filter(|(_, n)| n.kind == PEEKED && is_kept(n, now))
            .cloned()
            .collect()
    }

    /// Adds `n` for `uid`, with its id and time set; returns the id.
    pub fn add(&self, uid: u32, mut n: Notice) -> u64 {
        let mut inner = self.inner.lock().unwrap();
        inner.next += 1;
        n.id = inner.next;
        n.at = now();
        inner.list.retain(|(u, x)| {
            let again = *u == uid && n.kind == PEEKED && x.kind == PEEKED;
            is_kept(x, n.at) && !(again && x.seat == n.seat && x.by == n.by)
        });
        let mine: Vec<u64> = inner
            .list
            .iter()
            .filter(|(u, x)| *u == uid && x.kind != PEEKED)
            .map(|(_, x)| x.id)
            .collect();
        if n.kind != PEEKED && mine.len() >= PER_USER {
            let drop = mine[..=mine.len() - PER_USER].to_vec();
            inner.list.retain(|(_, x)| !drop.contains(&x.id));
        }
        let id = n.id;
        inner.list.push_back((uid, n));
        id
    }

    /// `uid`'s notices that are kept still, oldest first.
    pub fn of(&self, uid: u32) -> Vec<Notice> {
        let now = now();
        self.inner
            .lock()
            .unwrap()
            .list
            .iter()
            .filter(|(u, n)| *u == uid && is_kept(n, now))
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

    #[test]
    fn what_an_admin_must_hear_buries_nothing_and_is_not_buried() {
        let ns = Notices::default();
        let peeked = |seat: &str| Notice {
            seat: Some(seat.into()),
            by: Some("anna".into()),
            ..n(PEEKED)
        };
        ns.add(1000, n("unplug"));
        // someone signs in at a seat and tries again, all day
        for _ in 0..PER_USER + 5 {
            ns.add(1000, peeked("tv"));
        }
        let last = ns.add(1000, peeked("desk"));
        let kinds = |of: Vec<Notice>| of.into_iter().map(|n| n.kind).collect::<Vec<_>>();
        assert_eq!(kinds(ns.of(1000)), ["unplug", PEEKED, PEEKED]);
        for _ in 0..PER_USER + 5 {
            ns.add(1000, n("device-added"));
        }
        let mine = ns.of(1000);
        assert_eq!(mine.len(), PER_USER + 2);
        assert_eq!((mine[0].id, mine[1].id), (last - 1, last));
    }

    #[test]
    fn what_an_admin_must_hear_outlives_the_daemon() {
        let ns = Notices::default();
        ns.add(1001, n("unplug"));
        let id = ns.add(1000, n(PEEKED));
        ns.add(1000, n("device-added"));
        let kept = ns.to_keep();
        assert_eq!(kept, [(1000, ns.of(1000)[0].clone())]);
        // as it was, for whom it was, and no other gets its number
        let next = Notices::with(kept.clone());
        assert_eq!(next.of(1000), [kept[0].1.clone()]);
        assert!(next.of(1001).is_empty());
        assert_eq!(next.last(), id);
        assert_eq!(next.add(1000, n("unplug")), id + 1);
        assert_eq!(next.to_keep(), kept);
        // past its day it is not kept on disk either
        let mut old = kept;
        old[0].1.at -= KEEP_PEEKED + 1;
        assert!(Notices::with(old).to_keep().is_empty());
        assert_eq!(Notices::with(Vec::new()).last(), 0);
    }

    #[test]
    fn an_admin_who_was_away_hears_it_for_a_day() {
        let at = |kind: &str, at: u64| Notice { at, ..n(kind) };
        let now = 1_000_000;
        assert!(is_kept(&at("unplug", now - KEEP), now));
        assert!(!is_kept(&at("unplug", now - KEEP - 1), now));
        assert!(is_kept(&at(PEEKED, now - KEEP_PEEKED), now));
        assert!(!is_kept(&at(PEEKED, now - KEEP_PEEKED - 1), now));
    }
}
