//! The polkit rule that keeps seat users off the whole computer:
//! `/etc/polkit-1/rules.d/50-hyprseat.rules`, rewritten by the daemon from the policy when it
//! starts and when the policy is edited (polkit reloads it by itself). A seat's session is active,
//! but on no seat logind knows, so polkit does not call it local: it gives it what it gives to
//! sessions from elsewhere, which is little, and the rule adds what a seat needs (`SEAT`). The same
//! user signed in at the computer's own screen is local: there, without the rule, they could do
//! what whoever sits at the computer can, such as suspending it, turning its network off or
//! switching its consoles.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const PATH: &str = "/etc/polkit-1/rules.d/50-hyprseat.rules";

/// What seat users never do, as prefixes of polkit's action ids: stop the computer (with the
/// `-multiple-sessions` and `-ignore-inhibit` variants, and `suspend-then-hibernate`), block an
/// admin who does, or take the power key and the lid from them; choose what the next boot starts;
/// switch the consoles of the computer's own seat.
pub const NEVER: &[&str] = &[
    "org.freedesktop.login1.power-off",
    "org.freedesktop.login1.reboot",
    "org.freedesktop.login1.halt",
    "org.freedesktop.login1.suspend",
    "org.freedesktop.login1.hibernate",
    "org.freedesktop.login1.hybrid-sleep",
    "org.freedesktop.login1.inhibit-block-sleep",
    "org.freedesktop.login1.inhibit-block-shutdown",
    "org.freedesktop.login1.inhibit-handle-",
    "org.freedesktop.login1.set-reboot-",
    "org.freedesktop.login1.chvt",
];

/// What changes the computer for everyone, which an admin may still allow with their password:
/// its network, disks (a seat's own go through Hyprseat), software and firmware, power, clock and
/// names; Thunderbolt and colour profiles; smart cards, which pcscd serves to whoever asks,
/// whatever seat their reader is on; and processes that stay on after their seat stops.
pub const ADMIN: &[&str] = &[
    "org.freedesktop.NetworkManager.",
    "org.freedesktop.network1.",
    "org.freedesktop.resolve1.",
    "org.freedesktop.ModemManager1.",
    "org.freedesktop.udisks2.",
    "org.freedesktop.packagekit.",
    "org.freedesktop.Flatpak.",
    "org.freedesktop.fwupd.",
    "org.freedesktop.sysupdate1.",
    "org.freedesktop.UPower.",
    "net.hadess.PowerProfiles.",
    "com.redhat.tuned.switch_profile",
    "com.redhat.tuned.auto_profile",
    "org.freedesktop.timedate1.",
    "org.freedesktop.hostname1.",
    "org.freedesktop.locale1.",
    "org.freedesktop.bolt.",
    "org.freedesktop.color-manager.",
    "org.debian.pcsc-lite.",
    "org.freedesktop.login1.set-self-linger",
];

/// What a seat needs as the computer's own desktop does, and polkit keeps for local sessions: sound
/// that does not break up while the computer is busy (rtkit has its own limits, for each user).
pub const SEAT: &[&str] = &["org.freedesktop.RealtimeKit1."];

/// The rule for `users` (the policy's seat users and the greeter account). Polkit's own JavaScript
/// (ES5): prefixes, compared as `str::starts_with` would.
pub fn rules(users: &[String]) -> String {
    let json = |l: &[&str]| serde_json::to_string(l).expect("strings serialize");
    let list = serde_json::to_string(users).expect("strings serialize");
    let (never, admin, seat) = (json(NEVER), json(ADMIN), json(SEAT));
    format!(
        "// Written by hyprseatd from /etc/hyprseat/policy.conf: do not edit.\n\
         // Seat users never suspend, power off or reboot the computer, nor block it; admins do.\n\
         // What changes the computer for everyone (its network, disks, software, power) needs an admin.\n\
         polkit.addRule(function(action, subject) {{\n    \
             var users = {list};\n    \
             var never = {never};\n    \
             var admin = {admin};\n    \
             var seat = {seat};\n    \
             function any(prefixes) {{\n        \
                 for (var i = 0; i < prefixes.length; i++)\n            \
                     if (action.id.indexOf(prefixes[i]) == 0)\n                \
                         return true;\n        \
                 return false;\n    \
             }}\n    \
             if (users.indexOf(subject.user) < 0)\n        \
                 return polkit.Result.NOT_HANDLED;\n    \
             if (any(never))\n        \
                 return polkit.Result.NO;\n    \
             if (any(admin))\n        \
                 return polkit.Result.AUTH_ADMIN;\n    \
             if (any(seat))\n        \
                 return polkit.Result.YES;\n    \
             return polkit.Result.NOT_HANDLED;\n\
         }});\n"
    )
}

/// Whether the rule for `users` is there, as written here.
pub fn in_place(path: &Path, users: &[String]) -> bool {
    fs::read_to_string(path).is_ok_and(|t| t == rules(users))
}

/// Writes the rule if it changed (polkit reloads on every write): a new file beside it, renamed.
pub fn write(path: &Path, users: &[String]) -> io::Result<bool> {
    if in_place(path, users) {
        return Ok(false);
    }
    let tmp = path.with_extension("rules.new");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&tmp)?;
    f.write_all(rules(users).as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(true)
}
