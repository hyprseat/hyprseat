//! The seats stopped lately, to start them again as they were: kept by the app, for whoever runs
//! it, in `$XDG_STATE_HOME/hyprseat/stopped.json` (the eight last; a seat started again leaves it).

use std::fs;
use std::path::PathBuf;

use hyprseatd::api::SeatStatus;

const KEEP: usize = 8;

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
    file()
        .and_then(|f| fs::read(f).ok())
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or_default()
}

fn keep(list: &[SeatStatus]) {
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

/// A seat that just stopped.
pub fn remember(st: &SeatStatus) {
    let mut list = all();
    list.retain(|x| x.seat != st.seat);
    let mut st = st.clone();
    st.state = "stopped".into();
    st.pid = None;
    list.insert(0, st);
    list.truncate(KEEP);
    keep(&list);
}

/// A seat that runs again, or that nobody wants back.
pub fn forget(seat: &str) {
    let mut list = all();
    let n = list.len();
    list.retain(|x| x.seat != seat);
    if list.len() != n {
        keep(&list);
    }
}
