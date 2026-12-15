//! Which device is that? The admin uses it (presses a key, moves it) and the daemon sees where the
//! events came from. Only the kind of event counts: which key was pressed is never kept, logged or
//! told.

use crate::input::{self, Host, NodeKind, UsbDevice};
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;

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

/// Waits until one of `devices` is used, at most `timeout`: that device, and the kind of its
/// event. Devices whose nodes cannot be opened are left out.
pub fn first_used(
    host: &Host,
    devices: &[UsbDevice],
    timeout: Duration,
) -> io::Result<Option<(UsbDevice, &'static str)>> {
    let mut open = Vec::new();
    for d in devices {
        for n in input::nodes(host, d)?
            .into_iter()
            .filter(|n| n.kind == NodeKind::Evdev)
        {
            if let Ok(f) = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(&n.path)
            {
                open.push((f, d));
            }
        }
    }
    let end = Instant::now() + timeout;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || open.is_empty() {
            return Ok(None);
        }
        let mut fds: Vec<libc::pollfd> = open
            .iter()
            .map(|(f, _)| libc::pollfd {
                fd: f.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: a valid array of pollfds of that length.
        let n = unsafe {
            libc::poll(
                fds.as_mut_ptr(),
                fds.len() as libc::nfds_t,
                left.as_millis().min(i32::MAX as u128) as i32,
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
        for (i, p) in fds.iter().enumerate() {
            if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                gone.push(i); // unplugged meanwhile
                continue;
            }
            if p.revents & libc::POLLIN == 0 {
                continue;
            }
            let mut buf = [0u8; EVENT * 64];
            let got = match (&open[i].0).read(&mut buf) {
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
                    return Ok(Some((open[i].1.clone(), kind)));
                }
            }
        }
        for i in gone.into_iter().rev() {
            open.remove(i);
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
}
