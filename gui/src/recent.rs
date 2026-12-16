//! The seats stopped lately, to start them again as they were: kept by the app, for whoever runs
//! it, in `$XDG_STATE_HOME/hyprseat/stopped.json` (the eight last; a seat started again leaves it),
//! each with when it stopped (`at`, seconds since the epoch; 0 in what older versions kept) and
//! whether whoever keeps the list stopped it (`by_me`: the service does not say who stops a seat).

use std::fs;
use std::path::PathBuf;

use hyprseatd::api::SeatStatus;
use serde::{Deserialize, Serialize};

const KEEP: usize = 8;

/// A seat as it was when it stopped, and when.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stopped {
    #[serde(flatten)]
    pub seat: SeatStatus,
    #[serde(default)]
    pub at: u64,
    #[serde(default)]
    pub by_me: bool,
}

/// The app's own state, `$XDG_STATE_HOME/hyprseat`.
pub fn state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("hyprseat"))
}

fn file() -> Option<PathBuf> {
    state_dir().map(|d| d.join("stopped.json"))
}

/// The seats stopped lately, the last first.
pub fn all() -> Vec<SeatStatus> {
    stopped().into_iter().map(|s| s.seat).collect()
}

/// The same, with when each stopped.
pub fn stopped() -> Vec<Stopped> {
    file()
        .and_then(|f| fs::read(f).ok())
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn keep(list: &[Stopped]) {
    let Some(f) = file() else { return };
    if let Some(dir) = f.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let tmp = f.with_extension("json.new");
    let ok = serde_json::to_vec_pretty(list)
        .ok()
        .and_then(|d| fs::write(&tmp, d).ok())
        .and_then(|_| fs::rename(&tmp, &f).ok());
    if ok.is_none() {
        eprintln!("hyprseat-app: could not keep {}", f.display());
    }
}

/// A seat that just stopped; `by_me` if this user stopped it.
pub fn remember(st: &SeatStatus, by_me: bool) {
    let mut list = stopped();
    list.retain(|x| x.seat.seat != st.seat);
    let mut st = st.clone();
    st.state = "stopped".into();
    st.pid = None;
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    list.insert(
        0,
        Stopped {
            seat: st,
            at,
            by_me,
        },
    );
    list.truncate(KEEP);
    keep(&list);
}

/// A seat that runs again, or that nobody wants back.
pub fn forget(seat: &str) {
    let mut list = stopped();
    let n = list.len();
    list.retain(|x| x.seat.seat != seat);
    if list.len() != n {
        keep(&list);
    }
}
