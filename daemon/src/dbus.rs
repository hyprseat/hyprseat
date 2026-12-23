//! The system bus's policy that keeps seat users off BlueZ: `/etc/dbus-1/system.d/hyprseat.conf`,
//! rewritten with the polkit rule. bluetoothd asks polkit nothing, and its own policy lets every
//! account call it: a seat user could pair, connect or forget the computer's devices, power its
//! adapter off, or watch which devices come and go. Pairing is the admins'; what they pair reaches
//! a seat as Hyprseat assigns it, like any other device.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

pub const PATH: &str = "/etc/dbus-1/system.d/hyprseat.conf";

/// BlueZ's names on the system bus (bluetoothd's and the mesh daemon's): seat users neither call
/// them nor hear from them.
pub const DENIED: &[&str] = &["org.bluez", "org.bluez.mesh"];

/// The policy for `users` (the policy's seat users and the greeter account). A user's own policy
/// comes after the default context's, whatever the file, so it overrides BlueZ's allow; names
/// the system does not know are skipped by both dbus-daemon and dbus-broker.
pub fn policy(users: &[String]) -> String {
    let mut s = String::from(
        "<!-- Written by hyprseatd from /etc/hyprseat/policy.conf: do not edit. -->\n\
         <!-- Seat users neither call BlueZ nor hear from it: pairing is the admins'. -->\n\
         <!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN\"\n \
         \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
         <busconfig>\n",
    );
    for u in users {
        s += &format!("  <policy user=\"{}\">\n", escape(u));
        for name in DENIED {
            s += &format!("    <deny send_destination=\"{name}\"/>\n");
            s += &format!("    <deny receive_sender=\"{name}\"/>\n");
        }
        s += "  </policy>\n";
    }
    s + "</busconfig>\n"
}

/// An attribute value: the policy's names are plain already, but the file is read at boot, by the
/// bus everyone depends on.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Writes the policy if it changed: a new file beside it, renamed. The bus reads it on `reload`.
pub fn write(path: &Path, users: &[String]) -> io::Result<bool> {
    let text = policy(users);
    if fs::read_to_string(path).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    let tmp = path.with_extension("conf.new");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(true)
}

/// Asks the system bus to read its policy again (dbus-broker does not watch its directories), as
/// its own service's reload does.
pub fn reload() -> io::Result<()> {
    let out = Command::new("busctl")
        .args([
            "--timeout=10",
            "call",
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ReloadConfig",
        ])
        .stdin(Stdio::null())
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(io::Error::other(
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    ))
}
