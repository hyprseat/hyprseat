//! Root's policy: who manages seats, who may use one, the account login screens run as, which ports
//! the firmware does not describe may still be isolated. `/etc/hyprseat/policy.conf`:
//!
//! ```text
//! # comment
//! admin = alice
//! user = bob
//! greeter = hyprseat-greeter
//! lender = sddm
//! allow-port = 5-1
//! ```
//!
//! - `admin`: starts and stops seats, lends them outputs and devices, edits the policy (through the
//!   daemon: `hyprseat policy`), may suspend or power off the computer.
//! - `user`: may log in on a seat (or have one started for them with `--user`).
//! - `greeter`: a system account (no password, no groups, no other role); without it a seat starts
//!   only with `--user`.
//! - `lender`: the account of the computer's own login screen (SDDM's): while nobody is signed in to
//!   the desktop, its compositor lends the seats the screens they hold. Nothing else (`sudo
//!   scripts/install.sh login-screen on` adds it).
//!
//! `primary` and `secondary`, the names before M3, are still read as `admin` and `user`.
//!
//! The file must be a regular file owned by root and writable by nobody else, in a directory with
//! the same properties; anything else is refused rather than trusted.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

pub const PATH: &str = "/etc/hyprseat/policy.conf";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub admins: Vec<String>,
    pub users: Vec<String>,
    /// The account login screens run as: no other role, no password, no groups.
    pub greeter: Option<String>,
    /// The accounts of the computer's own login screen: they lend screens, nothing else.
    #[serde(default)]
    pub lenders: Vec<String>,
    pub allow_ports: Vec<String>,
}

/// A role the daemon edits on an admin's behalf (`allow-port` is root's, by hand).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Admin,
    User,
    Greeter,
    Lender,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "admin" => Some(Role::Admin),
            "user" => Some(Role::User),
            "greeter" => Some(Role::Greeter),
            "lender" => Some(Role::Lender),
            _ => None,
        }
    }
}

fn invalid(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

pub fn valid_user(name: &str) -> bool {
    // the portable POSIX user name set, as shadow-utils accepts by default
    !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.len() <= 32
        && port
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
}

impl Policy {
    pub fn parse(text: &str) -> io::Result<Self> {
        let mut p = Policy::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| invalid(format!("line {}: expected key = value", n + 1)))?;
            let (key, value) = (key.trim(), value.trim());
            let at = |m: &str| invalid(format!("line {}: {m}", n + 1));
            match key {
                "admin" | "primary" | "user" | "secondary" | "greeter" | "lender"
                    if !valid_user(value) =>
                {
                    return Err(at(&format!("bad user name {value:?}")))
                }
                "admin" | "primary" => p.admins.push(value.into()),
                "user" | "secondary" => p.users.push(value.into()),
                "greeter" if p.greeter.is_some() => return Err(at("a second greeter")),
                "greeter" => p.greeter = Some(value.into()),
                "lender" => p.lenders.push(value.into()),
                "allow-port" if !valid_port(value) => {
                    return Err(at(&format!("bad port {value:?}")))
                }
                "allow-port" => p.allow_ports.push(value.into()),
                _ => return Err(at(&format!("unknown key {key:?}"))),
            }
        }
        p.check()?;
        Ok(p)
    }

    /// The rules between roles, whichever way the policy was made.
    fn check(&self) -> io::Result<()> {
        if let Some(u) = self.admins.iter().find(|u| self.users.contains(u)) {
            return Err(invalid(format!("{u} cannot be both admin and user")));
        }
        if self.users.iter().any(|u| u == "root") {
            return Err(invalid("a seat never runs as root".into()));
        }
        if let Some(g) = &self.greeter {
            if g == "root" || self.admins.contains(g) || self.users.contains(g) {
                return Err(invalid(format!(
                    "the greeter account {g} must have no other role"
                )));
            }
        }
        if let Some(l) = self.lenders.iter().find(|l| {
            *l == "root"
                || self.admins.contains(l)
                || self.users.contains(l)
                || self.greeter.as_ref() == Some(l)
        }) {
            return Err(invalid(format!(
                "the lender account {l} must have no other role"
            )));
        }
        Ok(())
    }

    /// The policy as a file, in today's names.
    pub fn render(&self) -> String {
        let mut out = String::from(
            "# Hyprseat policy (see hyprseat policy). Root's; the daemon rewrites it when an admin\n\
             # edits it, comments included.\n",
        );
        for a in &self.admins {
            out += &format!("admin = {a}\n");
        }
        for u in &self.users {
            out += &format!("user = {u}\n");
        }
        if let Some(g) = &self.greeter {
            out += &format!("greeter = {g}\n");
        }
        for l in &self.lenders {
            out += &format!("lender = {l}\n");
        }
        for p in &self.allow_ports {
            out += &format!("allow-port = {p}\n");
        }
        out
    }

    /// The policy with `name` added to (or removed from) `role`, checked as a file would be. An
    /// edit that would leave nobody to manage seats is refused.
    pub fn edited(&self, role: Role, name: &str, add: bool) -> io::Result<Policy> {
        if !valid_user(name) {
            return Err(invalid(format!("bad user name {name:?}")));
        }
        let mut p = self.clone();
        let list = match role {
            Role::Admin => Some(&mut p.admins),
            Role::User => Some(&mut p.users),
            Role::Lender => Some(&mut p.lenders),
            Role::Greeter => None,
        };
        match (list, add) {
            (Some(l), true) if !l.iter().any(|u| u == name) => l.push(name.into()),
            (Some(l), false) => l.retain(|u| u != name),
            (Some(_), true) => {}
            (None, true) => p.greeter = Some(name.into()),
            (None, false) if p.greeter.as_deref() == Some(name) => p.greeter = None,
            (None, false) => {}
        }
        if p.admins.is_empty() {
            return Err(invalid(
                "that would leave the policy without an admin".into(),
            ));
        }
        p.check()?;
        Ok(p)
    }

    /// Reads the policy, refusing a file or directory anyone but root could have written.
    pub fn load(path: &Path) -> io::Result<Self> {
        let root = if cfg!(test) {
            // the service's own unit tests write theirs as whoever runs them (daemon/tests/policy.rs
            // tries the rule itself)
            // SAFETY: plain query.
            unsafe { libc::geteuid() }
        } else {
            0
        };
        for p in [path.parent().unwrap_or(Path::new("/")), path] {
            let m = fs::symlink_metadata(p)?;
            if m.file_type().is_symlink() || m.uid() != root || m.mode() & 0o022 != 0 {
                return Err(invalid(format!(
                    "{}: must be root's, not a symlink, writable by root only",
                    p.display()
                )));
            }
        }
        if !fs::symlink_metadata(path)?.file_type().is_file() {
            return Err(invalid(format!("{}: not a regular file", path.display())));
        }
        Policy::parse(&fs::read_to_string(path)?)
    }

    /// Writes the policy in one go: a new file beside it, synced, renamed over it.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let tmp = path.with_extension("conf.new");
        let _ = fs::remove_file(&tmp);
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)?;
        f.write_all(self.render().as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        if let Some(dir) = path.parent() {
            fs::File::open(dir)?.sync_all()?;
        }
        Ok(())
    }
}
