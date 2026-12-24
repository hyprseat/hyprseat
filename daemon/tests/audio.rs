//! The broker's view of HDMI audio, on a fake sysfs.

use hyprseatd::audio::{edid_name, eld_name, hdmi_cards, hdmi_outputs, shared_outputs};
use hyprseatd::input::Host;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

fn write(p: &Path, data: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, data).unwrap();
}

fn edid(name: &str) -> Vec<u8> {
    let mut e = vec![0u8; 128];
    // a range descriptor first, then the name
    e[54..59].copy_from_slice(&[0, 0, 0, 0xfd, 0]);
    let d = &mut e[72..90];
    d[..5].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
    let mut text = name.as_bytes().to_vec();
    text.push(b'\n');
    text.resize(13, b' ');
    d[5..].copy_from_slice(&text);
    e
}

fn eld(name: &str) -> Vec<u8> {
    let mut e = vec![0u8; 20];
    e[0] = 0x10;
    e[4] = 0x60 | name.len() as u8;
    e.extend_from_slice(name.as_bytes());
    e
}

struct Fixture {
    root: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("hyprseat-audio-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sys/class/sound")).unwrap();
        Fixture { root }
    }

    fn host(&self) -> Host {
        let mut h = Host::real();
        h.sys = self.root.join("sys");
        h.dev = self.root.join("dev");
        h
    }

    fn pci(&self, addr: &str, class: &str) -> PathBuf {
        let d = self.root.join("sys/devices/pci0000:00").join(addr);
        write(&d.join("class"), format!("{class}\n").as_bytes());
        d
    }

    fn card(&self, pci: &Path, card: u32, pcms: &[u32]) {
        let c = pci.join(format!("sound/card{card}"));
        fs::create_dir_all(&c).unwrap();
        symlink(pci, c.join("device")).unwrap();
        symlink(&c, self.root.join(format!("sys/class/sound/card{card}"))).unwrap();
        for p in pcms {
            let d = c.join(format!("pcmC{card}D{p}p"));
            fs::create_dir_all(&d).unwrap();
            symlink(
                &d,
                self.root.join(format!("sys/class/sound/pcmC{card}D{p}p")),
            )
            .unwrap();
        }
    }

    fn connector(&self, gpu: &Path, card: &str, name: &str, monitor: Option<&str>) {
        let d = gpu.join("drm").join(card).join(format!("{card}-{name}"));
        write(
            &d.join("status"),
            if monitor.is_some() {
                b"connected\n"
            } else {
                b"disconnected\n"
            },
        );
        write(&d.join("edid"), &monitor.map(edid).unwrap_or_default());
        let class = self.root.join("sys/class/drm");
        fs::create_dir_all(&class).unwrap();
        let _ = symlink(&d, class.join(format!("{card}-{name}")));
    }
}

#[test]
fn names_in_edid_and_eld() {
    assert_eq!(
        edid_name(&edid("LG TV SSCR2")).as_deref(),
        Some("LG TV SSCR2")
    );
    assert_eq!(edid_name(&[]), None);
    assert_eq!(edid_name(&[0; 128]), None);
    assert_eq!(
        eld_name(&eld("DELL U2723QE")).as_deref(),
        Some("DELL U2723QE")
    );
    assert_eq!(eld_name(&[0x10, 0, 0x0c, 0]), None); // nothing plugged: a bare header
}

#[test]
fn only_a_discrete_gpus_audio_and_its_pcms_by_monitor() {
    let f = Fixture::new("hdmi");
    // a discrete GPU with its audio function, two monitors on three connectors
    let gpu = f.pci("0000:02:00.0", "0x030000");
    let audio = f.pci("0000:02:00.1", "0x040300");
    f.card(&audio, 0, &[3, 7, 8]);
    f.connector(&gpu, "card1", "HDMI-A-1", Some("LG TV SSCR2"));
    f.connector(&gpu, "card1", "DP-1", Some("DELL U2723QE"));
    f.connector(&gpu, "card1", "DP-2", None);
    // the chipset's audio (speakers, the iGPU's HDMI): no display controller beside it
    let pch = f.pci("0000:00:1f.3", "0x040380");
    f.card(&pch, 1, &[0, 3]);
    f.pci("0000:00:1f.0", "0x060100");

    let h = f.host();
    let cards = hdmi_cards(&h).unwrap();
    assert_eq!(cards.len(), 1);
    assert_eq!(
        (
            cards[0].card,
            cards[0].pci.as_str(),
            cards[0].connectors.len()
        ),
        (0, "0000:02:00.1", 3)
    );

    let outs = hdmi_outputs(&h, |card, pcm| match (card, pcm) {
        (0, 3) => Some(eld("DELL U2723QE")),
        (0, 8) => Some(eld("LG TV SSCR2")),
        (0, 7) => Some(vec![0x10, 0, 0, 0]),
        _ => panic!("asked card {card} pcm {pcm}"),
    })
    .unwrap();
    let got: Vec<_> = outs
        .iter()
        .map(|o| (o.connector.as_str(), o.pcm, o.node()))
        .collect();
    assert_eq!(
        got,
        [
            (
                "DP-1",
                3,
                "alsa_output.pci-0000_02_00.1.pro-output-3".to_string()
            ),
            (
                "HDMI-A-1",
                8,
                "alsa_output.pci-0000_02_00.1.pro-output-8".to_string()
            ),
        ]
    );
}

#[test]
fn twin_monitors_match_nothing() {
    let f = Fixture::new("twins");
    let gpu = f.pci("0000:01:00.0", "0x030000");
    let audio = f.pci("0000:01:00.1", "0x040300");
    f.card(&audio, 2, &[3, 7]);
    f.connector(&gpu, "card0", "DP-1", Some("DELL U2723QE"));
    f.connector(&gpu, "card0", "DP-2", Some("DELL U2723QE"));
    let outs = hdmi_outputs(&f.host(), |_, _| Some(eld("DELL U2723QE"))).unwrap();
    assert!(outs.is_empty(), "{outs:?}");
}

#[test]
fn a_usb_devices_sound_cards() {
    let f = Fixture::new("usbcards");
    let dev = f.root.join("sys/devices/pci0000:00/0000:00:14.0/usb3/3-8");
    std::fs::create_dir_all(dev.join("3-8:1.0/sound/card2/pcmC2D0p")).unwrap();
    std::fs::create_dir_all(dev.join("3-8:1.3/0003:046D:0AAF.0001/hidraw/hidraw12")).unwrap();
    assert_eq!(hyprseatd::audio::usb_cards(&dev), [2]);
    assert!(hyprseatd::audio::usb_cards(&dev.join("3-8:1.3")).is_empty());
}

#[test]
fn a_bridge_brings_sinks_and_sources() {
    use hyprseatd::broker::{bridge_config, Endpoint, ADMINS, SCREENS, SHARED};
    let c = bridge_config(
        Path::new("/run/hyprseat-audio/pulse/native"),
        SHARED,
        &[
            Endpoint::sink("alsa_output.usb-Yeti.pro-output-0", "Yeti X (shared)"),
            Endpoint {
                node: "alsa_input.usb-Yeti.pro-input-0".into(),
                description: "Yeti \"X\" mic".into(),
                source: true,
            },
        ],
    );
    assert_eq!(c.matches("libpipewire-module-pulse-tunnel").count(), 2);
    let sink = c.find("tunnel.mode = sink").unwrap();
    let source = c.find("tunnel.mode = source").unwrap();
    assert!(sink < c.find("pro-output-0").unwrap() && c.find("pro-output-0").unwrap() < source);
    assert!(c[source..].contains("target.object = \"alsa_input.usb-Yeti.pro-input-0\""));
    // a description cannot break out of its string
    assert!(c.contains("node.description = \"Yeti X mic\""));
    // each has a volume of its own: WirePlumber keeps it by this name, and the module's is "pulse"
    for (rest, node) in [(&c[..source], "output"), (&c[source..], "input")] {
        let own = format!("media.name = \"hyprseat.alsa_{node}.usb-Yeti.pro-{node}-0\"");
        assert_eq!(rest.matches(&own).count(), 1, "{own}: {rest}");
    }
    // which one plays is not left to chance: never two of one priority
    assert!(c[..source].contains("priority.session = 600"));
    assert!(c[source..].contains("priority.session = 599"));
    // after a card of the user's own, also what is not its first output (a USB dock's line out: 844
    // less 16 for each PCM before it), a seat's screens, what is shared with it; an admin's desktop has
    // cards of less (its HDMI: 744 less 16 for each)
    const { assert!(844 - 16 * 8 > SCREENS && SCREENS - 99 > SHARED && 536 > ADMINS) };
}

#[test]
fn where_an_outputs_audio_goes() {
    use hyprseatd::broker::{route_of, Target};
    let b = "seat-hyprseat-tv";
    let logged = |s: &str| s == b;
    let seat = |s: &str| Target::Seat(s.to_string());
    // follows its monitor: its seat while logged in, nobody under the login screen, else the admins
    assert_eq!(route_of(None, Some(b), logged), seat(b));
    assert_eq!(
        route_of(None, Some("seat-hyprseat-x"), logged),
        Target::Nobody
    );
    assert_eq!(route_of(None, None, logged), Target::Admins);
    // detached: where it was sent, the admins meanwhile if nobody is logged in there
    assert_eq!(route_of(Some(b), None, logged), seat(b));
    assert_eq!(route_of(Some(b), Some("seat-hyprseat-x"), logged), seat(b));
    assert_eq!(route_of(Some("seat0"), Some(b), logged), Target::Admins);
    assert_eq!(
        route_of(Some("seat-hyprseat-x"), Some(b), logged),
        Target::Admins
    );
}

#[test]
fn device_names_without_the_pro_audio_profile() {
    use hyprseatd::broker::plain_description;
    let yeti = "alsa_output.usb-Blue_Microphones_Yeti_X-00.pro-output-0";
    let hdmi = "alsa_output.pci-0000_02_00.1.pro-output-7";
    assert_eq!(plain_description(yeti, "Yeti X Pro"), "Yeti X");
    assert_eq!(
        plain_description(hdmi, "GB203 High Definition Audio Controller Pro 7"),
        "GB203 High Definition Audio Controller"
    );
    // a device called so keeps its name: once under pro-audio, as it is elsewhere
    let kraken = "alsa_input.usb-Razer_Kraken-00.pro-input-0";
    assert_eq!(
        plain_description(kraken, "Razer Kraken Pro Pro"),
        "Razer Kraken Pro"
    );
    let airpods = "bluez_output.AA_BB.1";
    assert_eq!(plain_description(airpods, "AirPods Pro"), "AirPods Pro");
    assert_eq!(plain_description(yeti, "Pro"), "Pro");
}

#[test]
fn an_integrated_gpus_hdmi_pcms_by_monitor_on_any_card() {
    let f = Fixture::new("shared");
    // a discrete GPU and its audio: the broker's card, not listed here
    let gpu = f.pci("0000:02:00.0", "0x030000");
    let audio = f.pci("0000:02:00.1", "0x040300");
    f.card(&audio, 1, &[3]);
    f.connector(&gpu, "card1", "HDMI-A-1", Some("LG TV SSCR2"));
    // the chipset's audio: speakers (0) and the iGPU's HDMI and DisplayPort (3, 4, 5)
    let pch = f.pci("0000:00:1f.3", "0x040380");
    f.card(&pch, 2, &[0, 3, 4, 5]);
    write(&f.root.join("sys/class/sound/card2/id"), b"sofhdadsp\n");
    let igpu = f.pci("0000:00:02.0", "0x030000");
    f.connector(&igpu, "card0", "DP-2", Some("C34H89x"));
    f.connector(&igpu, "card0", "DP-3", None);
    let asked = std::cell::RefCell::new(Vec::new());
    let outs = shared_outputs(&f.host(), |card, pcm| {
        asked.borrow_mut().push((card, pcm));
        match (card, pcm) {
            (2, 3) => Some(eld("C34H89x")),
            // the speakers have no ELD
            (2, 0) => None,
            _ => Some(vec![0x10, 0, 0, 0]),
        }
    })
    .unwrap();
    let got: Vec<_> = outs
        .iter()
        .map(|o| (o.connector.as_str(), o.card, o.pcm, o.node(), o.nodes()))
        .collect();
    assert_eq!(
        got,
        [(
            "DP-2",
            2,
            3,
            "hyprseat.sofhdadsp-pcm3".to_string(),
            ["pcmC2D3p".to_string(), "controlC2".to_string()]
        )]
    );
    assert!(
        !asked.borrow().iter().any(|(c, _)| *c == 1),
        "the discrete GPU's card is not asked: {:?}",
        asked.borrow()
    );
    // twin monitors: neither
    f.connector(&igpu, "card0", "DP-3", Some("C34H89x"));
    let outs = shared_outputs(&f.host(), |_, _| Some(eld("C34H89x"))).unwrap();
    assert!(outs.is_empty(), "{outs:?}");
}

/// The kernel makes /sys/class/sound with its first card: the service starts without.
#[test]
fn a_computer_without_any_sound_card_has_no_outputs() {
    let f = Fixture::new("none");
    fs::remove_dir(f.root.join("sys/class/sound")).unwrap();
    let h = f.host();
    assert!(hdmi_cards(&h).unwrap().is_empty());
    assert!(hdmi_outputs(&h, |_, _| None).unwrap().is_empty());
    assert!(shared_outputs(&h, |_, _| None).unwrap().is_empty());
}
