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
and devices of their seats and those no seat holds, and no setups. When it starts, it gives back
whatever no seat holds, from the real state of the system; the setups that start by themselves bring
their seats back.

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
| `--audio <user>\|none` | `hyprseat-audio`, when it exists |
| `--setups <path>\|none` | `/var/lib/hyprseat/setups.json` |
| `--memory <path>\|none` | `/var/lib/hyprseat/memory.json`: devices seen, seats' numbers and colours, the computer's settings |
| `--overlay <path>`, `--panel <path>\|none` | a seat's name on its screens; the panel at a seat |
| `--login-screen <path>\|none`, `--login-screen-user <name>`, `--login-screen-compositor <path>` | the SDDM drop-in (`/etc/sddm.conf.d/hyprseat.conf`), SDDM's account (`sddm`), `hyprseat-login-compositor` |

## Files

| Path | |
|---|---|
| `/etc/hyprseat/policy.conf` | the policy: `admin`, `user`, `greeter`, `lender`, and `allow-port` for ports the firmware says nothing about |
| `/run/udev/rules.d/72-seat-hyprseat-*.rules` | the isolation of each seat's devices, while it runs |
| `/var/lib/hyprseat/setups.json`, `/var/lib/hyprseat/memory.json` | saved setups; what the service remembers between runs |
| `/etc/pam.d/hyprseat`, `/etc/pam.d/hyprseat-login` | PAM services of the seats' sessions and logins |
| `/etc/sysusers.d/hyprseat.conf` | the accounts `hyprseat-audio` and `hyprseat-greeter` |
| `/etc/polkit-1/rules.d/50-hyprseat.rules` | seat users may not suspend, power off or reboot; what changes the computer for everyone needs an admin |
| `/etc/dbus-1/system.d/hyprseat.conf` | seat users may not reach BlueZ (pairing is the admins') |

## Logs

```sh
journalctl -u hyprseatd          # the service: seats starting and ending, with their times
```

A seat's desktop logs where its user's Hyprland does: `/run/user/<uid>/hypr/*/hyprland.log`.

## API

Clients talk to the service in JSON on `/run/hyprseat/api.sock`, a `SOCK_SEQPACKET` socket: one
object per message, at most 64 KiB, file descriptors alongside. A request is
`{"v": 1, "op": "<op>", <its fields>}`; the answer is `{"ok": true, …}`, or
`{"ok": false, "error": {"kind": "refused"|"failed"|"protocol", "message": …}}`. `hyprseat` and the
interface are its clients; [`docs/design/hyprseatd.md`](https://github.com/hyprseat/hyprseat/blob/main/docs/design/hyprseatd.md)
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
