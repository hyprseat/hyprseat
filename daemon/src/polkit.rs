//! The polkit rule that keeps seat users from suspending, powering off or rebooting the computer,
//! or from blocking an admin who does: `/etc/polkit-1/rules.d/50-hyprseat.rules`, rewritten by the
//! daemon from the policy when it starts and when the policy is edited (polkit reloads it by
//! itself). A seat user's session has no logind seat, which logind counts as active and local:
//! without the rule it may suspend everyone.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const PATH: &str = "/etc/polkit-1/rules.d/50-hyprseat.rules";

/// logind's actions that stop the whole computer, with their `-multiple-sessions` and
/// `-ignore-inhibit` variants, and the inhibitors that would block an admin's suspend.
const ACTIONS: &str = r"^org\.freedesktop\.login1\.((power-off|reboot|halt|suspend|hibernate|hybrid-sleep|suspend-then-hibernate)(-multiple-sessions|-ignore-inhibit)?|inhibit-block-(sleep|shutdown))$";

/// The rule for `users` (the policy's seat users and the greeter account).
pub fn rules(users: &[String]) -> String {
    let list = serde_json::to_string(users).expect("strings serialize");
    format!(
        "// Written by hyprseatd from /etc/hyprseat/policy.conf: do not edit.\n\
         // Seat users never suspend, power off or reboot the computer, nor block it; admins do.\n\
         polkit.addRule(function(action, subject) {{\n    \
             var users = {list};\n    \
             if (users.indexOf(subject.user) >= 0 && /{ACTIONS}/.test(action.id))\n        \
                 return polkit.Result.NO;\n\
         }});\n"
    )
}

/// Writes the rule if it changed (polkit reloads on every write): a new file beside it, renamed.
pub fn write(path: &Path, users: &[String]) -> io::Result<bool> {
    let text = rules(users);
    if fs::read_to_string(path).is_ok_and(|t| t == text) {
        return Ok(false);
    }
    let tmp = path.with_extension("rules.new");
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
