//! The computer's Bluetooth adapters, by address, as the kernel has them now: what was paired
//! through one that is gone cannot connect. sysfs names them (`/sys/class/bluetooth/hci0`) without
//! their addresses; the kernel says those on a raw HCI socket, without BlueZ, of an adapter that is
//! switched off too. Asking sends nothing to the adapter.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::DirEntryExt;
use std::path::PathBuf;
use std::sync::Mutex;

/// What the kernel gives as the address of an adapter with none of its own (some Low Energy ones).
pub const NO_ADDRESS: &str = "00:00:00:00:00:00";

/// The adapters there are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Now {
    /// Their addresses, lower case as in a claim.
    pub addresses: BTreeSet<String>,
    /// There is one more, whose address is not known yet: just plugged in, or back from a suspend,
    /// it is being set up.
    pub coming: bool,
}

/// An adapter in sysfs: its number, and its entry's inode (another when it is plugged in again).
type Entry = (u16, u64);

pub enum Adapters {
    /// Those of this directory (`/sys/class/bluetooth`), with what the kernel said of them last: it
    /// is asked again only when they change, or while one has no address, for `devices` is wanted
    /// every second while someone watches.
    Kernel(PathBuf, Mutex<(Vec<Entry>, Now)>),
    /// These (tests, which ask nothing of the computer's own).
    Fixed(Now),
}

impl Adapters {
    pub fn kernel(sys: PathBuf) -> Self {
        Adapters::Kernel(sys.join("class/bluetooth"), Mutex::default())
    }

    /// Those of these addresses.
    pub fn fixed(addresses: impl IntoIterator<Item = String>) -> Self {
        Adapters::Fixed(Now {
            addresses: addresses.into_iter().collect(),
            coming: false,
        })
    }

    /// None: the kernel did not say.
    pub fn now(&self) -> Option<Now> {
        let (class, last) = match self {
            Adapters::Fixed(now) => return Some(now.clone()),
            Adapters::Kernel(class, last) => (class, last),
        };
        // `hci0`; its connections (`hci0:256`) are in there too
        let mut there: Vec<Entry> = fs::read_dir(class)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_str()?.strip_prefix("hci")?.parse().ok()?;
                Some((n, e.ino()))
            })
            .collect();
        // no socket for nothing: opening one loads the kernel's Bluetooth
        if there.is_empty() {
            return Some(Now::default());
        }
        there.sort();
        let mut last = last.lock().unwrap();
        if last.0 != there || last.1.coming || last.1.addresses.contains(NO_ADDRESS) {
            let now = ask(&there).ok()?;
            *last = (there, now);
        }
        Some(last.1.clone())
    }
}

/// From the kernel's <net/bluetooth/hci_sock.h> (<bluetooth/hci.h> for programs).
const BTPROTO_HCI: libc::c_int = 1;
const HCIGETDEVINFO: libc::Ioctl = libc::_IOR::<libc::c_int>(b'H' as u32, 211);

/// `struct hci_dev_info`.
#[repr(C)]
#[derive(Default)]
struct DevInfo {
    dev_id: u16,
    name: [u8; 8],
    /// Last byte first.
    bdaddr: [u8; 6],
    flags: u32,
    bus: u8,
    features: [u8; 8],
    pkt_type: u32,
    link_policy: u32,
    link_mode: u32,
    acl_mtu: u16,
    acl_pkts: u16,
    sco_mtu: u16,
    sco_pkts: u16,
    stat: [u32; 10],
}

impl DevInfo {
    /// None while the adapter is being set up: the kernel knows neither its address nor how much it
    /// takes at a time, which every adapter says.
    fn address(&self) -> Option<String> {
        let pairs: Vec<String> = (self.bdaddr.iter().rev())
            .map(|b| format!("{b:02x}"))
            .collect();
        Some(pairs.join(":")).filter(|a| a != NO_ADDRESS || self.acl_mtu != 0)
    }
}

/// What the kernel says of these adapters.
fn ask(there: &[Entry]) -> io::Result<Now> {
    // SAFETY: a plain socket call.
    let fd = unsafe {
        libc::socket(
            libc::AF_BLUETOOTH,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            BTPROTO_HCI,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new descriptor, ours.
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut now = Now::default();
    for (n, _) in there {
        let mut info = DevInfo {
            dev_id: *n,
            ..Default::default()
        };
        // SAFETY: the kernel reads and fills a structure laid out as its own.
        let address = if unsafe { libc::ioctl(socket.as_raw_fd(), HCIGETDEVINFO, &mut info) } == 0 {
            info.address()
        } else {
            let e = io::Error::last_os_error();
            // in sysfs only: it has just come, or is about to go from there too
            if e.raw_os_error() != Some(libc::ENODEV) {
                return Err(e);
            }
            None
        };
        now.coming |= address.is_none();
        now.addresses.extend(address);
    }
    Ok(now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// As the kernel's headers have them. Asking it is for a machine with adapters made up for
    /// that, not for one with someone's own.
    #[test]
    fn the_question_is_the_kernels() {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        assert_eq!(HCIGETDEVINFO as u32, 0x8004_48d3);
        assert_eq!(size_of::<DevInfo>(), 92);
        assert_eq!(offset_of!(DevInfo, bdaddr), 10);
        assert_eq!(offset_of!(DevInfo, flags), 16);
        assert_eq!(offset_of!(DevInfo, pkt_type), 32);
        assert_eq!(offset_of!(DevInfo, acl_mtu), 44);
        assert_eq!(offset_of!(DevInfo, stat), 52);
    }

    #[test]
    fn one_being_set_up_is_not_one_without_an_address() {
        let says = |bdaddr, acl_mtu| {
            let info = DevInfo {
                bdaddr,
                acl_mtu,
                ..Default::default()
            };
            info.address()
        };
        let own = [0x55, 0x44, 0x33, 0x22, 0x11, 0xa0];
        assert_eq!(says(own, 192).as_deref(), Some("a0:11:22:33:44:55"));
        assert_eq!(says([0; 6], 192).as_deref(), Some(NO_ADDRESS));
        assert_eq!(says([0; 6], 0), None);
    }

    #[test]
    fn without_an_adapter_nothing_is_asked() {
        let sys = std::env::temp_dir().join(format!("hyprseat-adapters-{}", std::process::id()));
        let _ = fs::remove_dir_all(&sys);
        let kernel = Adapters::kernel(sys.clone());
        assert_eq!(kernel.now(), Some(Now::default()), "no Bluetooth at all");
        // what is there with an adapter, but is none
        fs::create_dir_all(sys.join("class/bluetooth/hci0:256")).unwrap();
        fs::create_dir_all(sys.join("class/bluetooth/rfcomm0")).unwrap();
        assert_eq!(kernel.now(), Some(Now::default()));
        fs::remove_dir_all(&sys).unwrap();
    }
}
