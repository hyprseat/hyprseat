//! Which device is that? The admin uses it (presses a key, moves it) and the daemon sees where the
//! events came from. Only the kind of event counts: which key was pressed is never logged or told,
//! nor kept past the next look.
//!
//! What a seat's device sends goes to the seat's compositor alone (`hold`), and it does not
//! let go of it for this: the kernel's console would hear every seat meanwhile. So such a device is
//! looked at, not listened to: which keys and buttons are down (the kernel tells anyone who may open
//! the node), and whether something comes that the compositor has yet to read.

use crate::input::{self, Host, Node, NodeIdentity, NodeKind, UsbDevice};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;

const EVIOCGKEY: libc::c_ulong = 0x8060_4518; // _IOC(_IOC_READ, 'E', 0x18, size of Keys)
const EVIOCGBIT: libc::c_ulong = 0x8004_4520; // _IOC(_IOC_READ, 'E', 0x20, 4): the event types

/// A bit for each key and button (`KEY_CNT` of them), set while it is down.
pub(crate) type Keys = [u8; 96];

/// How often the keys of a seat's device are looked at: a press by hand lasts several times this.
const LOOK: Duration = Duration::from_millis(10);

/// What kind of device an event says it came from; None for events a person did not make
/// (synchronization, sensors, LEDs, key releases and repeats).
pub fn kind_of(ty: u16, code: u16, value: i32) -> Option<&'static str> {
    match ty {
        EV_KEY if value == 1 => Some(match code {
            // KEY_ESC ..= the last of the keyboard and media keys
            1..=0xff => "keyboard",
            // BTN_LEFT ..= BTN_TASK, BTN_TOOL_FINGER, BTN_TOUCH, BTN_TOOL_DOUBLETAP..
            0x110..=0x117 | 0x145 | 0x14a | 0x14d..=0x14f => "pointer",
            // BTN_JOYSTICK .., BTN_GAMEPAD .. BTN_THUMBR, d-pad
            0x120..=0x13e | 0x220..=0x223 => "controller",
            _ => "other",
        }),
        EV_REL => Some("pointer"),
        _ => None,
    }
}

/// Size of `struct input_event` on this machine: a `timeval`, then type, code and value.
const EVENT: usize = std::mem::size_of::<libc::timeval>() + 8;

/// How often it looks again at which devices to listen to.
const RELIST: Duration = Duration::from_secs(1);

/// The keys and buttons of a device that are down now.
pub(crate) fn keys_down(node: &impl AsRawFd) -> io::Result<Keys> {
    let mut keys = [0; 96];
    // SAFETY: the kernel fills at most the size the request names, which is the buffer's.
    if unsafe { libc::ioctl(node.as_raw_fd(), EVIOCGKEY, keys.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(keys)
}

/// A key or button that is down now and was not before.
fn pressed(before: &Keys, now: &Keys) -> Option<u16> {
    (0..now.len()).find_map(|i| {
        let new = now[i] & !before[i];
        (new != 0).then(|| (i as u32 * 8 + new.trailing_zeros()) as u16)
    })
}

/// Whether a device moves (`EV_REL`: a mouse, a wheel).
fn moves(node: &File) -> bool {
    let mut types = 0u32;
    // SAFETY: the kernel fills at most the size the request names, which is that of `types`.
    let said = unsafe { libc::ioctl(node.as_raw_fd(), EVIOCGBIT, &mut types) } >= 0;
    said && types & (1 << EV_REL) != 0
}

/// Whether something is there to be read from `fd` now (or it can only fail: revoked, unplugged).
fn waits(fd: &OwnedFd) -> bool {
    let mut p = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd.
    unsafe { libc::poll(&mut p, 1, 0) != 0 }
}

/// A device's evdev node, opened by us.
struct Watched {
    device: UsbDevice,
    node: Node,
    file: File,
    id: Option<NodeIdentity>,
    moves: bool,
    /// What was down at the last look.
    down: Keys,
}

/// The input nodes seats' compositors have now, with the descriptors they read (`Live::inputs`).
pub type Given<'a> = &'a dyn Fn() -> Vec<(NodeIdentity, Arc<OwnedFd>)>;

/// Waits until one of the devices of `which` is used, at most `timeout`: that device, and the kind
/// of its event. `which` is asked again every second: a keyboard may be turned on while it waits,
/// and with none there now one may come. Devices whose nodes cannot be opened are left out. `given`,
/// when seats' devices are among them: asked at each look, for a sign-in changes a seat's compositor.
pub fn first_used(
    host: &Host,
    which: impl Fn() -> io::Result<Vec<UsbDevice>>,
    given: Option<Given>,
    timeout: Duration,
) -> io::Result<Option<(UsbDevice, &'static str)>> {
    let mut open: Vec<Watched> = Vec::new();
    let mut relist = Instant::now();
    let end = relist + timeout;
    loop {
        let now = Instant::now();
        if now >= end {
            return Ok(None);
        }
        if now >= relist {
            listen(host, &which()?, &mut open);
            relist = now + RELIST;
        }
        let given = given.map(|now| now());
        let left = relist.min(end).saturating_duration_since(Instant::now());
        let wait = if given.is_some() {
            left.min(LOOK)
        } else {
            left
        };
        // two for each node: ours, and that of the compositor which has it, if the device moves:
        // something comes to it then. Never read from here, that would take it from the
        // compositor; and what waits there already (it hangs?) did not come for us.
        let mut fds: Vec<libc::pollfd> = open
            .iter()
            .flat_map(|w| {
                let theirs = given
                    .iter()
                    .flatten()
                    .find(|(id, fd)| w.moves && w.id == Some(*id) && !waits(fd));
                // poll skips a negative one
                let theirs = theirs.map_or(-1, |(_, fd)| fd.as_raw_fd());
                [w.file.as_raw_fd(), theirs]
            })
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: a valid array of pollfds of that length.
        let n = unsafe {
            libc::poll(
                fds.as_mut_ptr(),
                fds.len() as libc::nfds_t,
                wait.as_millis() as i32 + 1,
            )
        };
        if n < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        let mut gone = Vec::new();
        for (i, (w, p)) in open.iter_mut().zip(fds.as_chunks::<2>().0).enumerate() {
            let [ours, theirs] = p.map(|p| p.revents);
            if ours & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                gone.push(i); // unplugged meanwhile
                continue;
            }
            if ours & libc::POLLIN != 0 {
                let mut buf = [0u8; EVENT * 64];
                let got = match w.file.read(&mut buf) {
                    Ok(got) => got,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
                    Err(_) => {
                        gone.push(i);
                        continue;
                    }
                };
                for ev in buf[..got].as_chunks::<EVENT>().0 {
                    let t = &ev[EVENT - 8..];
                    let ty = u16::from_ne_bytes([t[0], t[1]]);
                    let code = u16::from_ne_bytes([t[2], t[3]]);
                    let value = i32::from_ne_bytes([t[4], t[5], t[6], t[7]]);
                    if let Some(kind) = kind_of(ty, code, value) {
                        return Ok(Some((w.device.clone(), kind)));
                    }
                }
            }
            if given.is_none() {
                continue;
            }
            // what we hear ourselves was read before this: the kernel drops the keys of our own
            // queue when it tells which are down
            let now = keys_down(&w.file).unwrap_or(w.down);
            let before = std::mem::replace(&mut w.down, now);
            let kind = match pressed(&before, &now) {
                Some(key) => kind_of(EV_KEY, key, 1),
                // nor is it a key let go
                None if theirs & libc::POLLIN != 0 && now == before => Some("pointer"),
                None => None,
            };
            if let Some(kind) = kind {
                return Ok(Some((w.device.clone(), kind)));
            }
        }
        for i in gone.into_iter().rev() {
            open.remove(i);
        }
    }
}

/// Opens the nodes of `devices` that are not open yet, and closes those of any other.
fn listen(host: &Host, devices: &[UsbDevice], open: &mut Vec<Watched>) {
    let nodes: Vec<(Node, &UsbDevice)> = devices
        .iter()
        // one that goes just now has none
        .flat_map(|d| {
            input::nodes(host, d)
                .into_iter()
                .flatten()
                .map(move |n| (n, d))
        })
        .filter(|(n, _)| n.kind == NodeKind::Evdev)
        .collect();
    open.retain(|w| nodes.iter().any(|(n, _)| *n == w.node));
    for (node, device) in nodes {
        // just come, udev has yet to say what it is: the next time
        let known = !input::udev_record(host, &node).props.is_empty();
        if !known || open.iter().any(|w| w.node == node) {
            continue;
        }
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&node.path)
        {
            open.push(Watched {
                device: device.clone(),
                id: NodeIdentity::of(&node.path).ok(),
                moves: moves(&file),
                // what is down already was not pressed for us
                down: keys_down(&file).unwrap_or([0; 96]),
                node,
                file,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(kind_of(EV_KEY, 30, 1), Some("keyboard")); // KEY_A pressed
        assert_eq!(kind_of(EV_KEY, 30, 0), None); // released
        assert_eq!(kind_of(EV_KEY, 30, 2), None); // repeated
        assert_eq!(kind_of(EV_KEY, 0x110, 1), Some("pointer")); // BTN_LEFT
        assert_eq!(kind_of(EV_KEY, 0x14a, 1), Some("pointer")); // BTN_TOUCH
        assert_eq!(kind_of(EV_KEY, 0x130, 1), Some("controller")); // BTN_SOUTH
        assert_eq!(kind_of(EV_KEY, 0x220, 1), Some("controller")); // BTN_DPAD_UP
        assert_eq!(kind_of(EV_KEY, 0x140, 1), Some("other")); // BTN_TOOL_PEN
        assert_eq!(kind_of(EV_REL, 0, 5), Some("pointer"));
        assert_eq!(kind_of(0, 0, 0), None); // EV_SYN
        assert_eq!(kind_of(3, 0, 100), None); // EV_ABS: sticks drift, sensors never stop
        assert_eq!(kind_of(17, 0, 1), None); // EV_LED
    }

    #[test]
    fn a_press_is_a_key_that_was_not_down() {
        let down = |codes: &[u16]| {
            let mut k: Keys = [0; 96];
            for c in codes {
                k[usize::from(c / 8)] |= 1 << (c % 8);
            }
            k
        };
        let (a, shift, left, top) = (30, 42, 0x110, 0x2ff);
        assert_eq!(pressed(&down(&[]), &down(&[])), None);
        assert_eq!(pressed(&down(&[]), &down(&[a])), Some(a));
        assert_eq!(pressed(&down(&[shift]), &down(&[shift])), None);
        assert_eq!(pressed(&down(&[shift]), &down(&[shift, a])), Some(a));
        assert_eq!(pressed(&down(&[shift, a]), &down(&[shift])), None);
        // one let go, another pressed since the last look
        assert_eq!(pressed(&down(&[a]), &down(&[left])), Some(left));
        assert_eq!(pressed(&down(&[]), &down(&[top])), Some(top));
        assert_eq!(kind_of(EV_KEY, left, 1), Some("pointer"));
    }
}
