//! hyprseatd: Hyprseat's privileged daemon. This crate holds its building blocks; the daemon binary
//! and the development tools sit on top of them.

pub mod about;
pub mod adapters;
pub mod api;
pub mod apps;
pub mod audio;
pub mod broker;
pub mod channels;
pub mod dbus;
pub mod desktop;
pub mod events;
pub mod files;
pub mod greeter;
pub mod guard;
pub mod handover;
mod hold;
pub mod i18n;
pub mod identify;
pub mod input;
pub mod layout;
pub mod memory;
pub mod notices;
pub mod outputs;
pub mod paired;
pub mod pam;
pub mod policy;
pub mod polkit;
pub mod provider;
pub mod report;
pub mod sddm;
pub mod seat;
pub mod secret;
pub mod server;
pub mod setups;
pub mod show;
pub mod storage;
#[cfg(test)]
mod test_drives;
pub mod unix;
pub mod user_pipewire;
pub mod volumes;

/// What somebody else's program says, on one line and at most `most` characters of it: in the log a
/// line of theirs would read as one of ours, and a login screen has room for little.
pub fn one_line(said: &str, most: usize) -> String {
    let said = said.replace(char::is_control, " ");
    said.trim().chars().take(most).collect()
}
