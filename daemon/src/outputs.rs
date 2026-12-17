//! The computer's screens: the connectors of its graphics cards, as sysfs shows them, with the
//! monitor on each (its EDID). Read-only; root is not needed.

use crate::input::Host;
use std::fs;
use std::path::Path;

/// A connector, and the monitor plugged into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connector {
    /// `HDMI-A-1`, as the compositor and `start` name it.
    pub name: String,
    /// `card1`.
    pub card: String,
    /// A monitor is plugged in (and on, for those that say so).
    pub connected: bool,
    /// Something drives it now: a desktop, or a seat's lease.
    pub enabled: bool,
    pub monitor: Option<Monitor>,
    /// The monitor's preferred mode, `2560x1440`.
    pub mode: Option<String>,
}

/// What the EDID says about a monitor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Monitor {
    /// The three-letter PNP id of its maker, `SAM`.
    pub maker: String,
    /// Its model name, when it gives one.
    pub model: String,
    pub serial: String,
    /// Its picture's width and height in millimetres, when it says (a projector does not).
    pub size_mm: Option<(u32, u32)>,
}

/// A seat's screens come from one graphics card: its lease is one card's (two cards would need a
/// lease of each, and a compositor drawing on one and copying to the other). The error names two
/// that are not on the same; outputs it does not know are left to the lease to refuse.
pub fn one_card(list: &[Connector], outputs: &[String]) -> Result<(), String> {
    let mut first: Option<(&str, &str)> = None;
    for o in outputs {
        let Some(c) = list.iter().find(|c| c.name == *o) else {
            continue;
        };
        match first {
            None => first = Some((o, &c.card)),
            Some((a, card)) if card != c.card => {
                return Err(format!(
                    "{a} and {o} are on different graphics cards ({card}, {}): a seat's screens all come from one",
                    c.card
                ))
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Every connector of every card, sorted by card and name.
pub fn list(host: &Host) -> Vec<Connector> {
    let dir = host.sys.join("class/drm");
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<Connector> = rd
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let (card, name) = file.split_once('-')?;
            if !card.starts_with("card") || !card[4..].bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(read(&e.path(), card, name))
        })
        .collect();
    out.sort_by(|a, b| (&a.card, &a.name).cmp(&(&b.card, &b.name)));
    out
}

fn read(dir: &Path, card: &str, name: &str) -> Connector {
    let text = |f: &str| {
        fs::read_to_string(dir.join(f))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let connected = text("status") == "connected";
    Connector {
        name: name.to_string(),
        card: card.to_string(),
        connected,
        enabled: text("enabled") == "enabled",
        monitor: fs::read(dir.join("edid"))
            .ok()
            .filter(|_| connected)
            .and_then(|e| parse_edid(&e)),
        mode: text("modes")
            .lines()
            .next()
            .filter(|m| connected && !m.is_empty())
            .map(str::to_string),
    }
}

/// Maker, model and serial from an EDID's base block; None if it is not one.
pub fn parse_edid(e: &[u8]) -> Option<Monitor> {
    const HEADER: [u8; 8] = [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0];
    if e.len() < 128 || e[..8] != HEADER {
        return None;
    }
    let id = u16::from_be_bytes([e[8], e[9]]);
    let letter = |shift: u16| {
        let c = ((id >> shift) & 0x1f) as u8 + b'@';
        c.is_ascii_uppercase().then_some(c as char)
    };
    let maker = [letter(10), letter(5), letter(0)]
        .into_iter()
        .collect::<Option<String>>()
        .unwrap_or_default();
    // the first detailed timing has the size in mm; the base block only in cm
    let t = &e[54..72];
    let dtd = (t[0] != 0 || t[1] != 0).then(|| {
        (
            (u32::from(t[14] >> 4) << 8) | u32::from(t[12]),
            (u32::from(t[14] & 0x0f) << 8) | u32::from(t[13]),
        )
    });
    let size_mm = dtd.filter(|(w, h)| *w > 0 && *h > 0).or_else(|| {
        (e[21] > 0 && e[22] > 0).then(|| (u32::from(e[21]) * 10, u32::from(e[22]) * 10))
    });
    let mut m = Monitor {
        maker,
        size_mm,
        ..Default::default()
    };
    // four 18-byte descriptors; display descriptors start with three zero bytes
    for d in e[54..126].chunks(18) {
        if d[..3] != [0, 0, 0] {
            continue;
        }
        let s = descriptor_text(&d[5..18]);
        match d[3] {
            0xfc => m.model = s,
            0xff => m.serial = s,
            _ => {}
        }
    }
    Some(m)
}

/// A descriptor's string: ends at a newline, padded with spaces; anything not printable dropped.
fn descriptor_text(b: &[u8]) -> String {
    b.iter()
        .take_while(|c| **c != b'\n')
        .filter(|c| c.is_ascii_graphic() || **c == b' ')
        .map(|c| *c as char)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_seats_screens_are_on_one_card() {
        let c = |name: &str, card: &str| Connector {
            name: name.into(),
            card: card.into(),
            connected: true,
            enabled: true,
            monitor: None,
            mode: None,
        };
        let all = [
            c("HDMI-A-1", "card1"),
            c("DP-1", "card1"),
            c("DP-2", "card0"),
        ];
        let o = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(one_card(&all, &o(&["HDMI-A-1", "DP-1"])).is_ok());
        assert!(one_card(&all, &o(&["DP-2"])).is_ok());
        let e = one_card(&all, &o(&["HDMI-A-1", "DP-2"])).unwrap_err();
        assert!(e.starts_with("HDMI-A-1 and DP-2 are on different graphics cards (card1, card0)"));
        // one it does not know: the lease says
        assert!(one_card(&all, &o(&["HDMI-A-1", "DP-9"])).is_ok());
    }

    use super::*;

    fn edid(maker: &str, model: &str, serial: &str) -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        let b = maker.as_bytes();
        let id = ((b[0] - b'@') as u16) << 10 | ((b[1] - b'@') as u16) << 5 | (b[2] - b'@') as u16;
        e[8..10].copy_from_slice(&id.to_be_bytes());
        // the first descriptor is a timing (non-zero), then model and serial
        e[54] = 1;
        for (i, (tag, s)) in [(0xfcu8, model), (0xff, serial)].iter().enumerate() {
            let d = 54 + 18 * (i + 1);
            e[d + 3] = *tag;
            let mut text = s.as_bytes().to_vec();
            text.push(b'\n');
            text.resize(13, b' ');
            e[d + 5..d + 18].copy_from_slice(&text[..13]);
        }
        e
    }

    #[test]
    fn edid_names() {
        let m = parse_edid(&edid("SAM", "SAMSUNG", "H1AK500000")).unwrap();
        assert_eq!(m.maker, "SAM");
        assert_eq!(m.model, "SAMSUNG");
        assert_eq!(m.serial, "H1AK500000");
        assert_eq!(m.size_mm, None);
    }

    #[test]
    fn edid_size() {
        let mut e = edid("BOE", "NE160QDM", "");
        e[21] = 34;
        e[22] = 22;
        // not a timing: the size in cm
        assert_eq!(parse_edid(&e).unwrap().size_mm, Some((340, 220)));
        // a timing (pixel clock set) of 1209 x 680 mm
        e[54..56].copy_from_slice(&[0x10, 0x27]);
        e[54 + 12] = (1209 & 0xff) as u8;
        e[54 + 13] = (680 & 0xff) as u8;
        e[54 + 14] = ((1209 >> 8) << 4 | (680 >> 8)) as u8;
        assert_eq!(parse_edid(&e).unwrap().size_mm, Some((1209, 680)));
    }

    #[test]
    fn not_an_edid() {
        assert_eq!(parse_edid(&[0; 128]), None);
        assert_eq!(parse_edid(&[]), None);
    }
}
