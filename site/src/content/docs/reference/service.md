---
title: The service
description: hyprseatd, its options and its files.
---

`hyprseatd` runs as root, from `hyprseatd.service`. It is the only privileged part of Hyprseat:

- it isolates the USB devices a seat takes (udev rules and a software replug of their port);
- it runs each seat's compositor under supervision, with the screens lent to it as DRM leases and
  its input as file descriptors;
- it starts the login screen, and the logind session of whoever signs in (PAM service
  `hyprseat-login`);
- it mounts the seats' storage;
- it gives each seat its own sound through a system PipeWire (account `hyprseat-audio`).

Clients (`hyprseat`, `hyprseat-app`) talk to it on `/run/hyprseat/api.sock`. It knows who they
are from the socket (`SO_PEERCRED`) and applies the policy. When it starts, it gives back whatever
no seat holds, from the real state of the system; the setups that start by themselves bring their
seats back.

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
| `--audio <user>\|none` | `hyprseat-audio`, when it exists |
| `--setups <path>\|none` | `/var/lib/hyprseat/setups.json` |
| `--memory <path>\|none` | `/var/lib/hyprseat/memory.json`: devices seen, seats' numbers and colours, the computer's settings |
| `--overlay <path>`, `--panel <path>\|none` | a seat's name on its screens; the panel at a seat |
| `--login-screen <path>\|none`, `--login-screen-user <name>`, `--login-screen-compositor <path>` | the SDDM drop-in (`/etc/sddm.conf.d/hyprseat.conf`), SDDM's account (`sddm`), `hyprseat-login-compositor` |

## Files

| Path | |
|---|---|
| `/etc/hyprseat/policy.conf` | the policy: `admin`, `user`, `greeter`, `lender`, and `allow-port` for ports the firmware does not report removable |
| `/run/udev/rules.d/72-seat-hyprseat-*.rules` | the isolation of each seat's devices, while it runs |
| `/var/lib/hyprseat/setups.json`, `/var/lib/hyprseat/memory.json` | saved setups; what the service remembers between runs |
| `/etc/pam.d/hyprseat`, `/etc/pam.d/hyprseat-login` | PAM services of the seats' sessions and logins |
| `/etc/sysusers.d/hyprseat.conf` | the accounts `hyprseat-audio` and `hyprseat-greeter` |
| `/etc/polkit-1/rules.d/50-hyprseat.rules` | seat users may not suspend, power off or reboot |

## Logs

```sh
journalctl -u hyprseatd          # the service: seats starting and ending, with their times
```

A seat's desktop logs where its user's Hyprland does: `/run/user/<uid>/hypr/*/hyprland.log`.

## Protocol

The seats' compositor takes its graphics card and input from the service over a small protocol,
documented in [`docs/protocol/aq-supervisor-v1.md`](https://github.com/hyprseat/hyprseat/blob/main/docs/protocol/aq-supervisor-v1.md).
