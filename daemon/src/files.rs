//! The layout version of the daemon's state files (memory.json, setups.json, the seats it hands
//! over across a restart). Each file says which layout it was written in (`"version"`): one of an
//! older layout is read and migrated, one of a newer layout (a newer Hyprseat wrote it, and this
//! one runs after a downgrade) is refused and left as it is, so that nothing in it is lost.

use serde_json::Value;
use std::io;
use std::path::Path;

/// The layout `doc` was written in, taken out of it: 0 before files had one.
pub fn take_version(doc: &mut Value) -> u32 {
    doc.as_object_mut()
        .and_then(|o| o.remove("version"))
        .and_then(|v| v.as_u64())
        .map_or(0, |v| v.min(u32::MAX as u64) as u32)
}

/// Refuses a layout newer than `current`, with `ErrorKind::Unsupported`: whoever loads it must not
/// write over it.
pub fn check(path: &Path, version: u32, current: u32) -> io::Result<()> {
    if version > current {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "{}: written by a newer Hyprseat (layout {version}, this one reads up to {current}): \
                 left as it is; upgrade Hyprseat again to use it",
                path.display()
            ),
        ));
    }
    Ok(())
}

/// `doc` with the layout it is written in.
pub fn with_version(mut doc: Value, version: u32) -> Value {
    if let Some(o) = doc.as_object_mut() {
        o.insert("version".into(), version.into());
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_taken_out_and_newer_ones_refused() {
        let mut doc = serde_json::json!({"version": 3, "seats": {}});
        assert_eq!(take_version(&mut doc), 3);
        assert_eq!(doc, serde_json::json!({"seats": {}}));
        // before files had one
        assert_eq!(take_version(&mut serde_json::json!({"seats": {}})), 0);
        assert_eq!(take_version(&mut serde_json::json!([1, 2])), 0);
        let p = Path::new("/var/lib/hyprseat/memory.json");
        assert!(check(p, 1, 1).is_ok() && check(p, 0, 1).is_ok());
        let e = check(p, 2, 1).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert!(e.to_string().contains("newer Hyprseat"), "{e}");
        assert_eq!(
            with_version(serde_json::json!({"a": 1}), 2),
            serde_json::json!({"a": 1, "version": 2})
        );
    }
}
