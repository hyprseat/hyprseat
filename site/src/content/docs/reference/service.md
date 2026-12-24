---
title: The service
description: hyprseatd, its options and its files.
---

`hyprseatd` runs as root, from `hyprseatd.service`. It is the only privileged part of Hyprseat:

- it isolates the USB devices a seat takes (udev rules and a software replug of their port), and
  its Bluetooth keyboards and mice (by address, their driver bound again: the connection stays);
- it runs each seat's compositor under supervision, with the screens lent to it as DRM leases and
  its input as file descriptors;
- it starts the login screen, and the logind session of whoever signs in (PAM service
  `hyprseat-login`);
- it mounts the seats' storage;
- it gives each seat its own sound through a system PipeWire (account `hyprseat-audio`).

Clients (`hyprseat`, `hyprseat-app`) talk to it on `/run/hyprseat/api.sock`. It knows who they are
from the socket (`SO_PEERCRED`) and applies the policy. Root and admins see everything; anyone else
sees their own seats in full, and of the others only the name, number, colour and state (in
`status`, such a seat is `"hidden": true`, with no user, screens or devices). They get the screens
and devices of their seats and those no seat holds (except the paired Bluetooth devices that are
off), and no setups. When it starts, it gives back whatever no seat holds, from the real state of the
system; the setups that start by themselves bring their seats back.

`man hyprseatd` says the same.

## Options

The defaults are those of an install; the options are for tests and other layouts.

| Option | Default |
|---|---|
| `--socket <path>` | `/run/hyprseat/api.sock` |
| `--policy <path>` | `/etc/hyprseat/policy.conf` (root's, writable by root only, or refused) |
| `--run-dir <dir>` | `/run/hyprseat`; seats' and shares' filesystems are mounted in `<dir>/media`, root's only |
| `--user-media <dir>` | `/run/media`, where their users find them |
| `--hyprland <path>` | `/opt/hyprseat/bin/Hyprland`, the seats' compositor |
| `--session-helper <path>`, `--pam-confdir <dir>`, `--greeter <path>` | what opens a user's PAM session, the PAM configuration, the login screen (`sddm-greeter-qt6`) |
| `--polkit-rules <path>\|none` | `/etc/polkit-1/rules.d/50-hyprseat.rules`, written from the policy |
| `--bus-policy <path>\|none` | `/etc/dbus-1/system.d/hyprseat.conf`, written from the policy |
| `--audio <user>\|none` | the sound broker's account: `hyprseat-audio`, when it exists |
| `--audio-config <dir>`, `--audio-run-dir <dir>`, `--audio-user-runtime <dir>` | `/opt/hyprseat/share/hyprseat/audio`, the broker's configuration; `/run/hyprseat-audio`, its runtime directory; `/run/user`, where the users' are |
| `--audio-output <output>=<node>`, `--audio-device <port>=<node>[,<node>]`, `--audio-no-cards` | for tests: the broker's node that plays an output's sound, or those of a shared device, instead of the ones it finds; the screens' sound cards left alone |
| `--setups <path>\|none` | `/var/lib/hyprseat/setups.json` |
| `--memory <path>\|none` | `/var/lib/hyprseat/memory.json`: devices seen, the two halves of USB 3 hubs, seats' numbers and colours, the computer's settings, what an admin must hear within a day |
| `--bluetooth-dir <dir>\|none` | `/var/lib/bluetooth`, BlueZ's: the paired keyboards and mice that are off are listed to admins |
| `--bluetooth-adapter <address>` | a Bluetooth adapter the computer has, once for each, in place of those the kernel says (for tests) |
| `--guard none` | without the program that keeps each seat from the [other screens' pictures](/hyprseat/help/security/) |
| `--overlay <path>`, `--panel <path>\|none` | a seat's name on its screens; the panel at a seat |
| `--login-screen <path>\|none`, `--login-screen-user <name>`, `--login-screen-compositor <path>` | the SDDM drop-in (`/etc/sddm.conf.d/hyprseat.conf`), SDDM's account (`sddm`), `hyprseat-login-compositor` |
| `--login-screen-manager <path>` | `/etc/systemd/system/display-manager.service`: the drop-in is only for a link to SDDM's unit |
| `--version`, `--help` | |

## Files

| Path | |
|---|---|
| `/etc/hyprseat/policy.conf` | the policy: `admin`, `user`, `greeter`, `lender`, and `allow-port` for ports the firmware says nothing about; read when the service starts: after a line written by hand, `sudo systemctl restart hyprseatd` (the seats keep running) |
| `/run/udev/rules.d/72-seat-hyprseat-*.rules` | the isolation of each seat's devices, while it runs; root's, for they name what it holds |
| `/var/lib/hyprseat/setups.json`, `/var/lib/hyprseat/memory.json` | saved setups; what the service remembers between runs |
| `/var/lib/bluetooth/*/*/info` | BlueZ's, read and never written: the name of each paired device and what it is, never the keys of the pairing |
| `/etc/pam.d/hyprseat`, `/etc/pam.d/hyprseat-login` | PAM services of the seats' sessions and logins |
| `/usr/lib/sysusers.d/hyprseat.conf` | the accounts `hyprseat-audio` and `hyprseat-greeter` (an install from the sources puts it in `/etc/sysusers.d`) |
| `/etc/polkit-1/rules.d/50-hyprseat.rules` | seat users may not suspend, power off or reboot; what changes the computer for everyone needs an admin |
| `/etc/dbus-1/system.d/hyprseat.conf` | seat users may not reach BlueZ (pairing is the admins') |

## Logs

```sh
journalctl -u hyprseatd                                   # the service: seats starting and ending, with their times
journalctl -t seat-hyprseat-<seat>                        # the compositor of the seat's desktop
sudo less /run/hyprseat/seat-hyprseat-<seat>.greeter.log  # the compositor of its login screen
sudo less /run/hyprseat/seat-hyprseat-<seat>.log          # the program that opens its users' sessions
```

A seat's desktop logs where its user's Hyprland does: `/run/user/<uid>/hypr/*/hyprland.log`. What
Hyprland itself prints is in the journal, as that user's: `journalctl -t seat-hyprseat-<seat>`. What
the programs opened there print is kept nowhere: to read it, start the program from a terminal.
What the seats' sound says is in the journal too: `journalctl -t hyprseat-audio-bridge-seat-hyprseat-<seat>`
for one seat's, `journalctl -t hyprseat-audio-pipewire` for what plays it.

## API

Clients talk to the service in JSON on `/run/hyprseat/api.sock`, a `SOCK_SEQPACKET` socket: one
object per message, at most 64 KiB, file descriptors alongside. A request is
`{"v": 1, "op": "<op>", <its fields>}`; the answer is `{"ok": true, …}`, or
`{"ok": false, "error": {"kind": "refused"|"failed"|"protocol", "message": …}}`. An account may have 64
connections (an admin's more): with one more it finds that answer, `refused`, already there.
`hyprseat` and the interface are its clients; [`docs/design/hyprseatd.md`](https://github.com/hyprseat/hyprseat/blob/main/docs/design/hyprseatd.md)
lists the ops and who may call each.

Version 1 only grows:

- ops and fields are added, never removed, renamed or given another meaning;
- a client ignores the fields of an answer or an event that it does not know: a newer service sent
  them;
- the service refuses a field of a request that it does not know, as a protocol error: a newer
  client learns that the service is older, instead of having part of its request dropped;
- `{"v": 1, "op": "hello"}` says the API's version and the service's. A change that breaks these
  rules would be version 2.

## Protocol

The seats' compositor takes its graphics card and input from the service over a small protocol,
documented in [`docs/protocol/aq-supervisor-v1.md`](https://github.com/hyprseat/hyprseat/blob/main/docs/protocol/aq-supervisor-v1.md).
