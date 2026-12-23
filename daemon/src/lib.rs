//! hyprseatd: Hyprseat's privileged daemon. This crate holds its building blocks; the daemon binary
//! and the development tools sit on top of them.

pub mod about;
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
pub mod handover;
pub mod identify;
pub mod input;
pub mod layout;
pub mod memory;
pub mod notices;
pub mod outputs;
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
pub mod unix;
pub mod volumes;
