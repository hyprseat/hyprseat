//! What the audio broker owns, and where it plays: the HDMI (and DisplayPort) audio of discrete GPUs.
//!
//! Such a sound card is another function of the GPU's PCI device (`0000:02:00.1` beside the display
//! controller `0000:02:00.0`), one card for all the GPU's connectors, with a PCM per connector. Which
//! PCM plays on which connector is not fixed (the driver assigns them as monitors come and go): the
//! ALSA `ELD` control of each PCM names the monitor plugged there, and the EDID of each DRM connector
//! names it too. An integrated GPU's HDMI audio shares a card with the speakers: the desktop keeps that card, and
//! the broker plays on one of its PCMs only while a seat's user hears it (`SharedOutput`).

use crate::input::Host;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

/// A sound card the broker owns: the HDMI audio of a discrete GPU.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HdmiCard {
    pub card: u32,
    /// Its PCI address (`0000:02:00.1`).
    pub pci: String,
    /// The DRM connectors of the GPU it belongs to (`/sys/class/drm/card1-HDMI-A-1`, ...).
    pub connectors: Vec<PathBuf>,
}

/// A PCM of an HDMI card that plays on a connector, as far as the monitors tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HdmiOutput {
    pub card: u32,
    pub pci: String,
    pub pcm: u32,
    /// The connector, as compositors name it (`HDMI-A-1`).
    pub connector: String,
}

impl HdmiOutput {
    /// The broker's node for it (WirePlumber's name for the PCM under the pro-audio profile).
    pub fn node(&self) -> String {
        format!(
            "alsa_output.pci-{}.pro-output-{}",
            self.pci.replace(':', "_"),
            self.pcm
        )
    }
}

fn pci_class(dir: &Path) -> Option<u32> {
    let s = fs::read_to_string(dir.join("class")).ok()?;
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

fn number_after(name: &str, prefix: &str) -> Option<u32> {
    name.strip_prefix(prefix)?.parse().ok()
}

/// The sound cards that are the HDMI audio of a discrete GPU.
/// The sound cards (their numbers) below a USB device's sysfs directory.
pub fn usb_cards(dev: &Path) -> Vec<u32> {
    let mut out = Vec::new();
    let mut stack = vec![dev.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            match number_after(&name, "card") {
                Some(n) if dir.file_name().is_some_and(|d| d == "sound") => out.push(n),
                _ => stack.push(e.path()),
            }
        }
    }
    out.sort_unstable();
    out
}

/// What is in `/sys/class/sound`: nothing on a computer without any card, where the kernel has not
/// made it.
fn sound(host: &Host) -> io::Result<Vec<fs::DirEntry>> {
    match fs::read_dir(host.sys.join("class/sound")) {
        Ok(d) => d.collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub fn hdmi_cards(host: &Host) -> io::Result<Vec<HdmiCard>> {
    let mut out = Vec::new();
    for e in sound(host)? {
        let Some(card) = number_after(&e.file_name().to_string_lossy(), "card") else {
            continue;
        };
        let Ok(dev) = fs::canonicalize(e.path().join("device")) else {
            continue;
        };
        // an audio device (class 04 03) of a PCI slot
        if pci_class(&dev).is_none_or(|c| c >> 8 != 0x0403) {
            continue;
        }
        let pci = dev.file_name().unwrap().to_string_lossy().into_owned();
        let Some((slot, _)) = pci.rsplit_once('.') else {
            continue;
        };
        let mut connectors = Vec::new();
        let mut gpu = false;
        for f in fs::read_dir(dev.parent().unwrap())? {
            let f = f?;
            let name = f.file_name().to_string_lossy().into_owned();
            if name == pci || name.rsplit_once('.').map(|(s, _)| s) != Some(slot) {
                continue;
            }
            // a display controller (class 03) in the same slot
            if pci_class(&f.path()).is_some_and(|c| c >> 16 == 0x03) {
                gpu = true;
                connectors.extend(drm_connectors(&f.path()));
            }
        }
        if gpu {
            connectors.sort();
            out.push(HdmiCard {
                card,
                pci,
                connectors,
            });
        }
    }
    out.sort_by_key(|c| c.card);
    Ok(out)
}

fn drm_connectors(gpu: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for card in fs::read_dir(gpu.join("drm"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = card.file_name().to_string_lossy().into_owned();
        if number_after(&name, "card").is_none() {
            continue;
        }
        for c in fs::read_dir(card.path()).into_iter().flatten().flatten() {
            if c.file_name()
                .to_string_lossy()
                .starts_with(&format!("{name}-"))
            {
                out.push(c.path());
            }
        }
    }
    out
}

/// The PCMs of a card that play (`pcmC<card>D<n>p`).
fn playback_pcms(host: &Host, card: u32) -> Vec<u32> {
    let prefix = format!("pcmC{card}D");
    let mut out: Vec<u32> = fs::read_dir(host.sys.join("class/sound"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_prefix(&prefix)?.strip_suffix('p')?.parse().ok()
        })
        .collect();
    out.sort();
    out
}

/// The monitor name in an EDID (its 0xFC descriptor).
pub fn edid_name(edid: &[u8]) -> Option<String> {
    (0..4).find_map(|i| {
        let d = edid.get(54 + 18 * i..72 + 18 * i)?;
        if d[..3] != [0, 0, 0] || d[3] != 0xfc {
            return None;
        }
        let text = &d[5..];
        let end = text.iter().position(|&b| b == b'\n').unwrap_or(text.len());
        let name = String::from_utf8_lossy(&text[..end]).trim().to_string();
        (!name.is_empty()).then_some(name)
    })
}

/// The monitor name in an ELD (its baseline block: the length in byte 4, the name from byte 20).
pub fn eld_name(eld: &[u8]) -> Option<String> {
    let len = (*eld.get(4)? & 0x1f) as usize;
    let name = String::from_utf8_lossy(eld.get(20..20 + len)?)
        .trim()
        .to_string();
    (!name.is_empty()).then_some(name)
}

/// The HDMI PCMs that play on a connector: the PCM whose ELD and the connector whose EDID name the
/// same monitor, on the same GPU. A name shared by two connectors (twin monitors) matches neither.
pub fn hdmi_outputs(
    host: &Host,
    read_eld: impl Fn(u32, u32) -> Option<Vec<u8>>,
) -> io::Result<Vec<HdmiOutput>> {
    let mut out = Vec::new();
    for card in hdmi_cards(host)? {
        let monitors = monitors_on(&card.connectors);
        for pcm in playback_pcms(host, card.card) {
            let Some(monitor) = read_eld(card.card, pcm).as_deref().and_then(eld_name) else {
                continue;
            };
            let mut on = monitors.iter().filter(|(m, _)| *m == monitor);
            if let (Some((_, connector)), None) = (on.next(), on.next()) {
                out.push(HdmiOutput {
                    card: card.card,
                    pci: card.pci.clone(),
                    pcm,
                    connector: connector.clone(),
                });
            }
        }
    }
    Ok(out)
}

/// An HDMI (or DisplayPort) PCM of a sound card the desktop keeps: an integrated GPU's, in the card
/// of the laptop's speakers and microphone. The broker plays on that PCM alone, and only while a
/// seat's user hears its output; the rest of the card, and the PCM otherwise, stay the desktop's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedOutput {
    pub card: u32,
    /// The card's ALSA id (`sofhdadsp`): its node's name does not change with the card's number.
    pub id: String,
    pub pcm: u32,
    /// The connector, as compositors name it (`DP-2`).
    pub connector: String,
}

impl SharedOutput {
    /// The broker's node for it, made for it (`hyprseat.sofhdadsp-pcm3`).
    pub fn node(&self) -> String {
        format!("hyprseat.{}-pcm{}", self.id, self.pcm)
    }

    /// Its device node (`pcmC2D3p`), and its card's control (`controlC2`), under `/dev/snd`.
    pub fn nodes(&self) -> [String; 2] {
        [
            format!("pcmC{}D{}p", self.card, self.pcm),
            format!("controlC{}", self.card),
        ]
    }
}

/// The monitors on the connectors that have one: (its EDID name, the connector as compositors name
/// it).
fn monitors_on(connectors: &[PathBuf]) -> Vec<(String, String)> {
    connectors
        .iter()
        .filter(|c| fs::read_to_string(c.join("status")).is_ok_and(|s| s.trim() == "connected"))
        .filter_map(|c| {
            let name = c.file_name()?.to_string_lossy().into_owned();
            let connector = name.split_once('-')?.1.to_string();
            Some((edid_name(&fs::read(c.join("edid")).ok()?)?, connector))
        })
        .collect()
}

/// The HDMI PCMs of the sound cards that are no discrete GPU's (an integrated GPU's, in the card of
/// the speakers): those whose ELD names the monitor of one connector, of any graphics card. A name
/// shared by two connectors (twin monitors) matches neither.
pub fn shared_outputs(
    host: &Host,
    read_eld: impl Fn(u32, u32) -> Option<Vec<u8>>,
) -> io::Result<Vec<SharedOutput>> {
    let discrete: Vec<u32> = hdmi_cards(host)?.iter().map(|c| c.card).collect();
    let connectors: Vec<PathBuf> = fs::read_dir(host.sys.join("class/drm"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("card") && n.contains('-')
        })
        .map(|e| e.path())
        .collect();
    let monitors = monitors_on(&connectors);
    let mut cards: Vec<u32> = sound(host)?
        .iter()
        .filter_map(|e| number_after(&e.file_name().to_string_lossy(), "card"))
        .filter(|c| !discrete.contains(c))
        .collect();
    cards.sort_unstable();
    let mut out = Vec::new();
    for card in cards {
        let Ok(id) = fs::read_to_string(host.sys.join(format!("class/sound/card{card}/id"))) else {
            continue;
        };
        let id = id.trim().to_string();
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            continue;
        }
        for pcm in playback_pcms(host, card) {
            let Some(monitor) = read_eld(card, pcm).as_deref().and_then(eld_name) else {
                continue;
            };
            let mut on = monitors.iter().filter(|(m, _)| *m == monitor);
            if let (Some((_, connector)), None) = (on.next(), on.next()) {
                out.push(SharedOutput {
                    card,
                    id: id.clone(),
                    pcm,
                    connector: connector.clone(),
                });
            }
        }
    }
    Ok(out)
}

// <sound/asound.h> on 64-bit Linux
const SNDRV_CTL_ELEM_IFACE_PCM: i32 = 3;
const SNDRV_CTL_IOCTL_ELEM_READ: libc::c_ulong = 0xc4c8_5512;

#[repr(C)]
struct ElemId {
    numid: u32,
    iface: i32,
    device: u32,
    subdevice: u32,
    name: [u8; 44],
    index: u32,
}

#[repr(C)]
struct ElemValue {
    id: ElemId,
    indirect: u32,
    _pad: u32,
    data: [u8; 1024],
    reserved: [u8; 128],
}

const _: () = assert!(std::mem::size_of::<ElemValue>() == 1224);

/// The `ELD` control of a PCM of a card (root reads any card).
pub fn read_eld(host: &Host, card: u32, pcm: u32) -> io::Result<Vec<u8>> {
    let ctl = fs::File::open(host.dev.join(format!("snd/controlC{card}")))?;
    let mut name = [0u8; 44];
    name[..3].copy_from_slice(b"ELD");
    let mut v = ElemValue {
        id: ElemId {
            numid: 0,
            iface: SNDRV_CTL_ELEM_IFACE_PCM,
            device: pcm,
            subdevice: 0,
            name,
            index: 0,
        },
        indirect: 0,
        _pad: 0,
        data: [0; 1024],
        reserved: [0; 128],
    };
    // SAFETY: v is an snd_ctl_elem_value for the kernel to fill in; ctl stays open for the call.
    let r = unsafe { libc::ioctl(ctl.as_raw_fd(), SNDRV_CTL_IOCTL_ELEM_READ, &mut v) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    // the baseline block's length is in the header (byte 2, in 4-byte units), after its 4 bytes
    let len = (4 + v.data[2] as usize * 4).min(512);
    Ok(v.data[..len].to_vec())
}
