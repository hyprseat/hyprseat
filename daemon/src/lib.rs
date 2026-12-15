//! hyprseatd: Hyprseat's privileged daemon. This crate holds its building blocks; the daemon binary
//! and the development tools sit on top of them.

pub mod api;
pub mod audio;
pub mod broker;
pub mod channels;
pub mod greeter;
pub mod input;
pub mod pam;
pub mod policy;
pub mod polkit;
pub mod provider;
pub mod sddm;
pub mod seat;
pub mod secret;
pub mod server;
pub mod storage;
pub mod unix;
