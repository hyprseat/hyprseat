//! What an Apple device plugged in says of itself through `usbmuxd`, when it runs (it is what
//! every iPhone tool on Linux goes through; nothing is linked, its socket is spoken to directly):
//! its name ("iPhone di …"), its model (`iPhone16,1`), its system's version and kind. Asked of the
//! device's `lockdownd` without pairing, so the phone shows no "Trust this computer?"; what an
//! unpaired computer may not read is simply not there. Without `usbmuxd`, or with the phone
//! locked or turned away, nothing: the interface keeps what the service tells.
//!
//! usbmuxd: 16-byte header (length, version 1, message 8 = plist, tag; little endian), then an
//! XML plist. `ListDevices` lists them; `Connect` to port 62078 turns the connection into a pipe
//! to the device's `lockdownd`: 4-byte big-endian length, then an XML plist each way.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

/// A plist value, as far as these answers go.
#[derive(Clone, Debug, PartialEq)]
pub enum Plist {
    Str(String),
    Int(i64),
    Bool(bool),
    Array(Vec<Plist>),
    Dict(BTreeMap<String, Plist>),
    /// data, date, real: not needed, kept as their text
    Other(String),
}

impl Plist {
    fn get(&self, k: &str) -> Option<&Plist> {
        match self {
            Plist::Dict(d) => d.get(k),
            _ => None,
        }
    }
    fn str(&self) -> Option<&str> {
        match self {
            Plist::Str(s) => Some(s),
            _ => None,
        }
    }
    fn int(&self) -> Option<i64> {
        match self {
            Plist::Int(i) => Some(*i),
            _ => None,
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// A dict of strings and integers, as an XML plist.
pub fn write(fields: &[(&str, Plist)]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n",
    );
    for (k, v) in fields {
        s += &format!("<key>{}</key>", escape(k));
        match v {
            Plist::Str(x) => s += &format!("<string>{}</string>\n", escape(x)),
            Plist::Int(i) => s += &format!("<integer>{i}</integer>\n"),
            Plist::Bool(b) => s += if *b { "<true/>\n" } else { "<false/>\n" },
            _ => s += "<string></string>\n",
        }
    }
    s + "</dict>\n</plist>\n"
}

/// An XML plist's value (its first one).
pub fn parse(text: &str) -> Option<Plist> {
    let at = text.find("<plist")?;
    let mut p = Parser {
        s: &text[at..],
        i: 0,
    };
    p.tag()?; // <plist ...>
    p.value()
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
}

impl Parser<'_> {
    /// The next tag's text, between < and >; comments and the like skipped.
    fn tag(&mut self) -> Option<&str> {
        loop {
            let start = self.i + self.s[self.i..].find('<')?;
            let end = start + self.s[start..].find('>')?;
            self.i = end + 1;
            let t = &self.s[start + 1..end];
            if !t.starts_with('!') && !t.starts_with('?') {
                return Some(t.trim());
            }
        }
    }
    /// The text up to the closing `</name>`.
    fn text(&mut self, name: &str) -> Option<String> {
        let close = format!("</{name}>");
        let end = self.i + self.s[self.i..].find(&close)?;
        let t = unescape(&self.s[self.i..end]);
        self.i = end + close.len();
        Some(t)
    }
    fn value(&mut self) -> Option<Plist> {
        let t = self.tag()?.to_string();
        self.value_of(&t)
    }
    fn value_of(&mut self, t: &str) -> Option<Plist> {
        let empty = t.ends_with('/');
        let name = t.trim_end_matches('/').split_whitespace().next()?;
        Some(match name {
            "string" if empty => Plist::Str(String::new()),
            "string" => Plist::Str(self.text("string")?),
            "integer" => Plist::Int(self.text("integer")?.trim().parse().ok()?),
            "true" => Plist::Bool(true),
            "false" => Plist::Bool(false),
            "dict" if empty => Plist::Dict(BTreeMap::new()),
            "dict" => {
                let mut d = BTreeMap::new();
                loop {
                    let t = self.tag()?.to_string();
                    if t == "/dict" {
                        break;
                    }
                    if t != "key" {
                        return None;
                    }
                    let k = self.text("key")?;
                    d.insert(k, self.value()?);
                }
                Plist::Dict(d)
            }
            "array" if empty => Plist::Array(Vec::new()),
            "array" => {
                let mut a = Vec::new();
                loop {
                    let t = self.tag()?.to_string();
                    if t == "/array" {
                        break;
                    }
                    a.push(self.value_of(&t)?);
                }
                Plist::Array(a)
            }
            _ if empty => Plist::Other(String::new()),
            other => Plist::Other(self.text(other)?),
        })
    }
}

const WAIT: Duration = Duration::from_millis(1500);
const LOCKDOWN: u16 = 62078;

fn socket() -> PathBuf {
    std::env::var_os("HYPRSEAT_USBMUXD")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            ["/run/usbmuxd", "/var/run/usbmuxd"]
                .iter()
                .map(PathBuf::from)
                .find(|p| p.exists())
                .unwrap_or_else(|| "/run/usbmuxd".into())
        })
}

fn mux(sock: &mut UnixStream, tag: u32, fields: &[(&str, Plist)]) -> Result<Plist, String> {
    send(sock, tag, fields)?;
    recv(sock)
}

fn send(sock: &mut UnixStream, tag: u32, fields: &[(&str, Plist)]) -> Result<(), String> {
    let body = write(fields);
    let mut msg = Vec::with_capacity(16 + body.len());
    msg.extend_from_slice(&(16 + body.len() as u32).to_le_bytes());
    msg.extend_from_slice(&1u32.to_le_bytes());
    msg.extend_from_slice(&8u32.to_le_bytes());
    msg.extend_from_slice(&tag.to_le_bytes());
    msg.extend_from_slice(body.as_bytes());
    sock.write_all(&msg).map_err(|e| e.to_string())
}

fn recv(sock: &mut UnixStream) -> Result<Plist, String> {
    let mut head = [0u8; 16];
    sock.read_exact(&mut head).map_err(|e| e.to_string())?;
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    if !(16..=1 << 20).contains(&len) {
        return Err("usbmuxd: a message of no sense".into());
    }
    let mut body = vec![0u8; len - 16];
    sock.read_exact(&mut body).map_err(|e| e.to_string())?;
    parse(&String::from_utf8_lossy(&body)).ok_or_else(|| "usbmuxd: not a plist".into())
}

fn hello() -> Vec<(&'static str, Plist)> {
    vec![
        ("ClientVersionString", Plist::Str("hyprseat".into())),
        ("ProgName", Plist::Str("hyprseat".into())),
    ]
}

fn open(path: &Path) -> Result<UnixStream, String> {
    let s = UnixStream::connect(path).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(WAIT)).map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(WAIT)).map_err(|e| e.to_string())?;
    Ok(s)
}

/// One lockdownd request on a connected pipe.
fn lockdown(sock: &mut UnixStream, fields: &[(&str, Plist)]) -> Result<Plist, String> {
    let body = write(fields);
    sock.write_all(&(body.len() as u32).to_be_bytes())
        .and_then(|_| sock.write_all(body.as_bytes()))
        .map_err(|e| e.to_string())?;
    let mut len = [0u8; 4];
    sock.read_exact(&mut len).map_err(|e| e.to_string())?;
    let len = u32::from_be_bytes(len) as usize;
    if len > 1 << 20 {
        return Err("lockdownd: a message of no sense".into());
    }
    let mut body = vec![0u8; len];
    sock.read_exact(&mut body).map_err(|e| e.to_string())?;
    parse(&String::from_utf8_lossy(&body)).ok_or_else(|| "lockdownd: not a plist".into())
}

/// What a device's lockdownd tells an unpaired computer, of what is asked here.
fn ask_device(path: &Path, id: i64) -> Result<BTreeMap<String, String>, String> {
    let mut sock = open(path)?;
    let mut f = hello();
    f.push(("MessageType", Plist::Str("Connect".into())));
    f.push(("DeviceID", Plist::Int(id)));
    // the port, in network order read as a little-endian number
    f.push(("PortNumber", Plist::Int(LOCKDOWN.swap_bytes() as i64)));
    let r = mux(&mut sock, 2, &f)?;
    if r.get("Number").and_then(Plist::int) != Some(0) {
        return Err("usbmuxd: the device did not take the connection".into());
    }
    let label = ("Label", Plist::Str("hyprseat".into()));
    let t = lockdown(
        &mut sock,
        &[label.clone(), ("Request", Plist::Str("QueryType".into()))],
    )?;
    if t.get("Type").and_then(Plist::str) != Some("com.apple.mobile.lockdown") {
        return Err("not a lockdownd".into());
    }
    let mut out = BTreeMap::new();
    for key in ["DeviceName", "ProductType", "ProductVersion", "DeviceClass"] {
        let r = lockdown(
            &mut sock,
            &[
                label.clone(),
                ("Request", Plist::Str("GetValue".into())),
                ("Key", Plist::Str(key.into())),
            ],
        )?;
        if let Some(v) = r.get("Value").and_then(Plist::str) {
            out.insert(key.to_string(), v.to_string());
        }
    }
    Ok(out)
}

/// The USB device at usbmuxd's `LocationID` (bus << 16 | address), as the service names it:
/// `<port>:<vendor>:<product>`.
fn device_at(sys: &Path, location: i64) -> Option<String> {
    let (bus, addr) = (
        (location >> 16).to_string(),
        (location & 0xffff).to_string(),
    );
    let read = |p: PathBuf| {
        std::fs::read_to_string(p)
            .ok()
            .map(|s| s.trim().to_string())
    };
    for e in std::fs::read_dir(sys.join("bus/usb/devices"))
        .ok()?
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.contains(':') || name.starts_with("usb") {
            continue;
        }
        let d = e.path();
        if read(d.join("busnum")).as_deref() == Some(&bus)
            && read(d.join("devnum")).as_deref() == Some(&addr)
        {
            return Some(format!(
                "{name}:{}:{}",
                read(d.join("idVendor"))?,
                read(d.join("idProduct"))?
            ));
        }
    }
    None
}

/// Waits on usbmuxd's news (`Listen`): `changed` when a device comes, goes or is paired (the
/// person tapped Trust on it: it tells more then), and when usbmuxd comes up. usbmuxd runs only
/// while a device is plugged in: away, it is looked for again every few seconds.
pub fn listen(changed: impl Fn()) -> ! {
    loop {
        if let Ok(mut sock) = UnixStream::connect(socket()) {
            let _ = sock.set_write_timeout(Some(WAIT));
            let mut f = hello();
            f.push(("MessageType", Plist::Str("Listen".into())));
            if send(&mut sock, 3, &f).is_ok() {
                changed();
                while let Ok(m) = recv(&mut sock) {
                    if matches!(
                        m.get("MessageType").and_then(Plist::str),
                        Some("Attached" | "Detached" | "Paired")
                    ) {
                        changed();
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Each Apple device usbmuxd sees on USB: `{device, name, model, version, class}`, what it told.
pub fn phones() -> Vec<Value> {
    // (another sysfs only for looking at the interface with a fake usbmuxd)
    let sys = std::env::var_os("HYPRSEAT_SYSFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/sys".into());
    phones_from(&socket(), &sys)
}

fn phones_from(path: &Path, sys: &Path) -> Vec<Value> {
    let Ok(mut sock) = open(path) else {
        return Vec::new();
    };
    let mut f = hello();
    f.push(("MessageType", Plist::Str("ListDevices".into())));
    let Ok(list) = mux(&mut sock, 1, &f) else {
        return Vec::new();
    };
    let Some(Plist::Array(devs)) = list.get("DeviceList") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in devs {
        let Some(p) = d.get("Properties") else {
            continue;
        };
        if p.get("ConnectionType").and_then(Plist::str) != Some("USB") {
            continue;
        }
        let (Some(id), Some(loc)) = (
            d.get("DeviceID").and_then(Plist::int),
            p.get("LocationID").and_then(Plist::int),
        ) else {
            continue;
        };
        let Some(device) = device_at(sys, loc) else {
            continue;
        };
        let Ok(v) = ask_device(path, id) else {
            continue;
        };
        let g = |k: &str| v.get(k).cloned().unwrap_or_default();
        out.push(json!({
            "device": device,
            "name": g("DeviceName"),
            "model": g("ProductType"),
            "version": g("ProductVersion"),
            "class": g("DeviceClass"),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn plist_both_ways() {
        let x = write(&[("A", Plist::Str("x<y".into())), ("N", Plist::Int(3))]);
        let p = parse(&x).unwrap();
        assert_eq!(p.get("A").and_then(Plist::str), Some("x<y"));
        assert_eq!(p.get("N").and_then(Plist::int), Some(3));
        let l = parse("<?xml?><plist version=\"1.0\"><dict><key>DeviceList</key><array><dict><key>DeviceID</key><integer>1</integer><key>Properties</key><dict><key>LocationID</key><integer>196618</integer><key>Data</key><data>AAA=</data><key>On</key><true/></dict></dict></array></dict></plist>").unwrap();
        let Some(Plist::Array(a)) = l.get("DeviceList") else {
            panic!()
        };
        let p = a[0].get("Properties").unwrap();
        assert_eq!(p.get("LocationID").and_then(Plist::int), Some(0x3000a));
        assert_eq!(p.get("On"), Some(&Plist::Bool(true)));
    }

    // usbmuxd, and a phone's lockdownd behind it, as far as this asks
    fn fake(path: &Path) {
        let l = UnixListener::bind(path).unwrap();
        std::thread::spawn(move || {
            for s in l.incoming().take(2) {
                let mut s = s.unwrap();
                let mut head = [0u8; 16];
                s.read_exact(&mut head).unwrap();
                let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
                let mut body = vec![0u8; len - 16];
                s.read_exact(&mut body).unwrap();
                let req = parse(&String::from_utf8_lossy(&body)).unwrap();
                let reply = |s: &mut UnixStream, text: String| {
                    let mut m = Vec::new();
                    m.extend_from_slice(&(16 + text.len() as u32).to_le_bytes());
                    m.extend_from_slice(&1u32.to_le_bytes());
                    m.extend_from_slice(&8u32.to_le_bytes());
                    m.extend_from_slice(&0u32.to_le_bytes());
                    m.extend_from_slice(text.as_bytes());
                    s.write_all(&m).unwrap();
                };
                match req.get("MessageType").and_then(Plist::str) {
                    Some("ListDevices") => reply(&mut s, "<plist version=\"1.0\"><dict><key>DeviceList</key><array><dict><key>DeviceID</key><integer>7</integer><key>MessageType</key><string>Attached</string><key>Properties</key><dict><key>ConnectionType</key><string>USB</string><key>LocationID</key><integer>196618</integer></dict></dict></array></dict></plist>".into()),
                    Some("Connect") => {
                        assert_eq!(req.get("PortNumber").and_then(Plist::int), Some(32498));
                        reply(&mut s, write(&[("MessageType", Plist::Str("Result".into())), ("Number", Plist::Int(0))]));
                        // lockdownd: QueryType, then the four keys
                        for _ in 0..5 {
                            let mut len = [0u8; 4];
                            s.read_exact(&mut len).unwrap();
                            let mut b = vec![0u8; u32::from_be_bytes(len) as usize];
                            s.read_exact(&mut b).unwrap();
                            let r = parse(&String::from_utf8_lossy(&b)).unwrap();
                            let out = match r.get("Key").and_then(Plist::str) {
                                None => write(&[("Type", Plist::Str("com.apple.mobile.lockdown".into()))]),
                                Some("DeviceName") => write(&[("Value", Plist::Str("Phone & co".into()))]),
                                Some("ProductType") => write(&[("Value", Plist::Str("iPhone16,1".into()))]),
                                Some("ProductVersion") => write(&[("Value", Plist::Str("18.2".into()))]),
                                // not for an unpaired computer
                                Some(_) => write(&[("Error", Plist::Str("MissingValue".into()))]),
                            };
                            s.write_all(&(out.len() as u32).to_be_bytes()).unwrap();
                            s.write_all(out.as_bytes()).unwrap();
                        }
                    }
                    _ => panic!("unexpected"),
                }
            }
        });
    }

    #[test]
    fn asks_usbmuxd() {
        let root = std::env::temp_dir().join(format!("hs-apple-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = root.join("sys/bus/usb/devices/3-1");
        std::fs::create_dir_all(&d).unwrap();
        for (k, v) in [
            ("busnum", "3"),
            ("devnum", "10"),
            ("idVendor", "05ac"),
            ("idProduct", "12a8"),
        ] {
            std::fs::write(d.join(k), format!("{v}\n")).unwrap();
        }
        let sock = root.join("usbmuxd");
        fake(&sock);
        let p = phones_from(&sock, &root.join("sys"));
        assert_eq!(
            p,
            vec![
                json!({"device": "3-1:05ac:12a8", "name": "Phone & co", "model": "iPhone16,1", "version": "18.2", "class": ""})
            ]
        );
        assert!(phones_from(&root.join("none"), &root.join("sys")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
