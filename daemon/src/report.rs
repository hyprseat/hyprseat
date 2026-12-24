//! `hyprseat report`: what to attach to a bug report, with nothing in it that tells who uses the
//! computer. Kept out: people's account names and home directories, the host name, serial numbers
//! (never read), Bluetooth and other hardware addresses, the paired Bluetooth devices that are off,
//! the screens' EDID (never read).

use std::fs;
use std::path::Path;

use crate::input::{self, Host};

/// What a report must not show, and what it shows instead.
pub struct Scrub {
    /// People's account names (`<user>`).
    pub names: Vec<String>,
    /// Their home directories (`<home>`).
    pub homes: Vec<String>,
    /// This computer's name (`<host>`).
    pub host: Option<String>,
}

impl Scrub {
    /// This system's: every account of a person (uid 1000 and up, not nobody) from `passwd`, and
    /// the host name.
    pub fn system() -> Scrub {
        let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
        let host = fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .map(|h| h.trim().to_string());
        Scrub::from_passwd(&passwd, host)
    }

    pub fn from_passwd(passwd: &str, host: Option<String>) -> Scrub {
        let mut s = Scrub {
            names: Vec::new(),
            homes: Vec::new(),
            host: host.filter(|h| !h.is_empty() && h != "localhost"),
        };
        for line in passwd.lines() {
            let f: Vec<&str> = line.split(':').collect();
            let Some(uid) = f.get(2).and_then(|u| u.parse::<u32>().ok()) else {
                continue;
            };
            if !(1000..60000).contains(&uid) {
                continue;
            }
            s.names.push(f[0].to_string());
            if let Some(home) = f.get(5).filter(|h| h.len() > 1) {
                s.homes.push(home.trim_end_matches('/').to_string());
            }
        }
        // the longest first: /home/ab before /home/a
        s.homes.sort_by_key(|h| std::cmp::Reverse(h.len()));
        s.names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        s
    }

    /// `text` with all of it replaced.
    pub fn apply(&self, text: &str) -> String {
        let mut out = text.to_string();
        for h in &self.homes {
            out = replace_word(&out, h, "<home>");
        }
        // whatever else is under /home, /var/home: someone's
        for root in ["/var/home/", "/home/"] {
            out = home_paths(&out, root);
        }
        if let Some(h) = &self.host {
            out = replace_word(&out, h, "<host>");
        }
        for n in &self.names {
            out = replace_word(&out, n, "<user>");
        }
        addresses(&out)
    }
}

/// Whether `b` may be part of a name or a word.
fn wordy(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.'
}

/// `text` with every `word` that stands alone (not part of a longer name, or of a longer path for
/// a path) replaced.
fn replace_word(text: &str, word: &str, with: &str) -> String {
    if word.is_empty() {
        return text.to_string();
    }
    let b = text.as_bytes();
    let path = word.starts_with('/');
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while let Some(at) = text[i..].find(word).map(|p| p + i) {
        let end = at + word.len();
        let alone = (at == 0 || !(wordy(b[at - 1]) || path && b[at - 1] == b'/'))
            && (end == b.len() || !wordy(b[end]));
        out.push_str(&text[i..at]);
        out.push_str(if alone { with } else { word });
        i = end;
    }
    out.push_str(&text[i..]);
    out
}

/// `text` with the name after `root` (`/home/<name>/...`) replaced.
fn home_paths(text: &str, root: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let b = text.as_bytes();
    while let Some(at) = text[i..].find(root).map(|p| p + i) {
        let start = at + root.len();
        let end = text[start..]
            .find(|c: char| !(c.is_alphanumeric() || "_-.".contains(c)))
            .map_or(text.len(), |p| p + start);
        // a path of its own, not the end of a longer one (/data/home/...)
        let alone = at == 0 || !wordy(b[at - 1]);
        out.push_str(&text[i..at]);
        out.push_str(if alone && end > start {
            "<home>"
        } else {
            &text[at..end.max(start)]
        });
        i = end.max(start);
    }
    out.push_str(&text[i..]);
    out
}

/// `text` with hardware addresses (`aa:bb:cc:dd:ee:ff`, a Bluetooth device's, a network card's)
/// replaced.
fn addresses(text: &str) -> String {
    let b = text.as_bytes();
    let hex = |i: usize| i < b.len() && b[i].is_ascii_hexdigit();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut last = 0;
    while i + 17 <= b.len() {
        // not a piece of a longer run of hex pairs (an IPv6 address, a hash)
        let before = i == 0 || !(hex(i - 1) || b[i - 1] == b':' && i >= 2 && hex(i - 2));
        let after = !(hex(i + 17) || b.get(i + 17) == Some(&b':') && hex(i + 18));
        let is = (0..6).all(|k| hex(i + 3 * k) && hex(i + 3 * k + 1))
            && (0..5).all(|k| b[i + 3 * k + 2] == b':')
            && before
            && after;
        if is {
            out.push_str(&text[last..i]);
            out.push_str("<address>");
            i += 17;
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&text[last..]);
    out
}

fn read(p: &Path) -> Option<String> {
    fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The graphics cards and their connectors: driver, PCI ids, which one booted, and each
/// connector's state.
pub fn gpus(sys: &Path) -> String {
    let Ok(rd) = fs::read_dir(sys.join("class/drm")) else {
        return "no /sys/class/drm\n".into();
    };
    let mut names: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("card"))
        .collect();
    names.sort();
    let mut out = String::new();
    for n in names.iter().filter(|n| !n.contains('-')) {
        let d = sys.join("class/drm").join(n).join("device");
        let driver = fs::read_link(d.join("driver"))
            .ok()
            .and_then(|l| l.file_name().map(|f| f.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "?".into());
        let id = |a: &str| read(&d.join(a)).map(|v| v.trim_start_matches("0x").to_string());
        out += &format!(
            "{n}: {driver} {}:{}{}\n",
            id("vendor").unwrap_or_else(|| "?".into()),
            id("device").unwrap_or_else(|| "?".into()),
            if read(&d.join("boot_vga")).as_deref() == Some("1") {
                " (boot)"
            } else {
                ""
            }
        );
        for c in names.iter().filter(|c| c.starts_with(&format!("{n}-"))) {
            let dir = sys.join("class/drm").join(c);
            out += &format!(
                "  {}: {}, {}\n",
                &c[n.len() + 1..],
                read(&dir.join("status")).unwrap_or_else(|| "?".into()),
                read(&dir.join("enabled")).unwrap_or_else(|| "?".into())
            );
        }
    }
    out
}

/// The USB tree and the Bluetooth input devices connected now, as hyprseatd sees them: port (or
/// address, which `Scrub` hides), ids, kinds, whether removable; never a serial number. The paired
/// ones that are off are not asked of the service: they say what its owner has.
pub fn devices(host: &Host) -> String {
    let Ok(list) = input::list(host) else {
        return "no USB devices readable\n".into();
    };
    let mut out = String::new();
    for d in &list {
        let depth = d.id.port.matches('.').count();
        out += &format!(
            "{}{} {}:{} {} {:?} {}\n",
            "  ".repeat(depth),
            d.id.port,
            d.id.vendor,
            d.id.product,
            input::kinds(host, d).join(","),
            d.removable,
            d.name
        );
    }
    out
}
