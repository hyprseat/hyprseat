//! More about a USB device than its name, from what the kernel already shows of it in sysfs (no
//! tool, no library): its battery when it reports one, how fast it is connected and how much power
//! it asks for, what it offers besides being what it is (photos, files, a network, an Apple
//! device's sync), and, for an iPhone, which chip it has (its serial number begins with it).
//! Nothing here identifies the device or the person: the serial number itself is not given.

use std::fs;
use std::path::{Path, PathBuf};

use crate::api::About;
use crate::input::UsbDevice;

fn read(p: &Path) -> Option<String> {
    fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// What is known of `dev`; None when there is nothing to say.
pub fn about(dev: &UsbDevice) -> Option<About> {
    let s = &dev.sysfs;
    let mut a = About {
        speed: read(&s.join("speed")).and_then(|v| v.split('.').next()?.parse().ok()),
        power: read(&s.join("bMaxPower"))
            .and_then(|v| v.trim_end_matches("mA").trim().parse().ok())
            .filter(|&ma: &u32| ma > 0),
        ..About::default()
    };
    battery(dev, &mut a);
    a.can = offers(dev);
    if dev.id.vendor == "05ac" && dev.name.starts_with("iPhone") {
        a.chip = read(&s.join("serial")).and_then(|sn| apple_chip(&sn).map(String::from));
    }
    (a != About::default()).then_some(a)
}

/// The device's own interfaces (`<port>:<config>.<n>`), not those of what hangs from it.
fn interfaces(dev: &UsbDevice) -> Vec<PathBuf> {
    let prefix = format!("{}:", dev.id.port);
    let mut out: Vec<PathBuf> = fs::read_dir(&dev.sysfs)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// What it offers besides its kinds: "photos" (a camera's or a phone's pictures), "files" (a
/// phone's storage, MTP), "network" (internet through the cable), "apple" (an Apple device's
/// sync and backups).
fn offers(dev: &UsbDevice) -> Vec<String> {
    const NETWORK: [&str; 6] = [
        "ipheth",
        "rndis_host",
        "cdc_ether",
        "cdc_ncm",
        "cdc_mbim",
        "qmi_wwan",
    ];
    let mut out: Vec<&str> = Vec::new();
    for i in interfaces(dev) {
        let class = read(&i.join("bInterfaceClass")).unwrap_or_default();
        let sub = read(&i.join("bInterfaceSubClass")).unwrap_or_default();
        let proto = read(&i.join("bInterfaceProtocol")).unwrap_or_default();
        let name = read(&i.join("interface")).unwrap_or_default();
        let driver = fs::read_link(i.join("driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        if name.contains("MTP") {
            out.push("files");
        } else if class == "06" && sub == "01" {
            out.push("photos");
        }
        if class == "ff" && sub == "fe" && proto == "02" && dev.id.vendor == "05ac" {
            out.push("apple");
        }
        // a network by its driver, or by its class: CDC Ethernet/NCM, RNDIS
        if NETWORK.contains(&driver.as_str())
            || (class == "02" && (sub == "06" || sub == "0d"))
            || (class == "e0" && sub == "01" && proto == "03")
            || (class == "ef" && sub == "04" && proto == "01")
        {
            out.push("network");
        }
    }
    out.sort();
    out.dedup();
    out.into_iter().map(String::from).collect()
}

/// Its battery, if it reports one (`power_supply` under it: a wireless mouse's through its
/// receiver, a controller's, a phone's charging).
fn battery(dev: &UsbDevice, a: &mut About) {
    let mut found = Vec::new();
    for i in interfaces(dev) {
        supplies(&i, 3, &mut found);
    }
    supplies(&dev.sysfs, 0, &mut found);
    for p in found {
        // the device's own (not a charger it is): scope Device, or a battery
        let scope = read(&p.join("scope"));
        let kind = read(&p.join("type"));
        if scope.as_deref() != Some("Device") && kind.as_deref() != Some("Battery") {
            continue;
        }
        if a.battery.is_none() {
            a.battery = read(&p.join("capacity"))
                .and_then(|v| v.parse().ok())
                .filter(|&c: &u8| c <= 100);
        }
        if a.charging.is_none() {
            a.charging = match read(&p.join("status")).as_deref() {
                Some("Charging") => Some("charging".into()),
                Some("Full") => Some("full".into()),
                Some("Discharging") | Some("Not charging") => Some("no".into()),
                // an iPhone says only how it is charged: slowly (trickle), or fast
                _ => match read(&p.join("charge_type")).as_deref() {
                    Some("Trickle") => Some("slow".into()),
                    Some("Fast") => Some("fast".into()),
                    Some("Standard") => Some("charging".into()),
                    _ => None,
                },
            };
        }
    }
}

/// Every `power_supply/<name>` under `dir`, `depth` levels down at most.
fn supplies(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        if name == "power_supply" {
            if let Ok(ps) = fs::read_dir(&path) {
                out.extend(ps.flatten().map(|p| p.path()));
            }
        } else if depth > 0
            && e.file_type().is_ok_and(|t| t.is_dir())
            && !name.starts_with("power")
            && name != "subsystem"
            && name != "driver"
        {
            supplies(&path, depth - 1, out);
        }
    }
}

/// An iPhone's chip from its serial number (the UDID of iPhones since the XS: `0000<chip>-…`,
/// the dash left out over USB). Older ones have a hash instead: nothing.
pub fn apple_chip(serial: &str) -> Option<&'static str> {
    let s = serial.strip_prefix("0000")?;
    Some(match s.get(..4)? {
        "8020" => "A12",
        "8030" => "A13",
        "8101" => "A14",
        "8110" => "A15",
        "8120" => "A16",
        "8130" => "A17 Pro",
        "8140" => "A18",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Removable, UsbId};

    fn dev(root: &Path, port: &str, vendor: &str, name: &str) -> UsbDevice {
        UsbDevice {
            id: UsbId {
                port: port.into(),
                vendor: vendor.into(),
                product: "12a8".into(),
            },
            name: name.into(),
            removable: Removable::Removable,
            sysfs: root.join(port),
            hub: false,
        }
    }

    fn put(p: &Path, v: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{v}\n")).unwrap();
    }

    fn iface(d: &Path, n: &str, class: &str, sub: &str, proto: &str) -> PathBuf {
        let i = d.join(n);
        put(&i.join("bInterfaceClass"), class);
        put(&i.join("bInterfaceSubClass"), sub);
        put(&i.join("bInterfaceProtocol"), proto);
        i
    }

    #[test]
    fn an_iphone() {
        let root = std::env::temp_dir().join(format!("hs-about-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let d = root.join("3-1");
        put(&d.join("speed"), "480");
        put(&d.join("bMaxPower"), "500mA");
        put(&d.join("serial"), "00008130001C000000000000");
        iface(&d, "3-1:4.0", "06", "01", "01");
        iface(&d, "3-1:4.1", "ff", "fe", "02");
        let net = iface(&d, "3-1:4.2", "ff", "fd", "01");
        fs::create_dir_all(root.join("drivers/ipheth")).unwrap();
        std::os::unix::fs::symlink(root.join("drivers/ipheth"), net.join("driver")).unwrap();
        let ps = d.join("power_supply/apple_mfi_fastcharge_3-10");
        put(&ps.join("type"), "Battery");
        put(&ps.join("scope"), "Device");
        put(&ps.join("charge_type"), "Trickle");
        let a = about(&dev(&root, "3-1", "05ac", "iPhone")).unwrap();
        assert_eq!(a.speed, Some(480));
        assert_eq!(a.power, Some(500));
        assert_eq!(a.chip.as_deref(), Some("A17 Pro"));
        assert_eq!(a.can, ["apple", "network", "photos"]);
        assert_eq!(a.charging.as_deref(), Some("slow"));
        assert_eq!(a.battery, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_wireless_mouse_battery() {
        let root = std::env::temp_dir().join(format!("hs-about-m-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let d = root.join("1-2");
        put(&d.join("speed"), "12");
        let i = iface(&d, "1-2:1.2", "03", "00", "00");
        let ps = i.join("0003:046D:C548.0003/power_supply/hidpp_battery_0");
        put(&ps.join("type"), "Battery");
        put(&ps.join("scope"), "Device");
        put(&ps.join("capacity"), "55");
        put(&ps.join("status"), "Discharging");
        let a = about(&dev(&root, "1-2", "046d", "USB Receiver")).unwrap();
        assert_eq!((a.battery, a.charging.as_deref()), (Some(55), Some("no")));
        assert_eq!(a.chip, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn chips() {
        assert_eq!(apple_chip("00008110000A"), Some("A15"));
        assert_eq!(apple_chip("a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2"), None);
        assert_eq!(apple_chip("00009999000A"), None);
    }
}
