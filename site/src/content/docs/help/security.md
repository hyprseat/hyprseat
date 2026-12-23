---
title: Security
description: What Hyprseat promises, and how to report a vulnerability.
---

Hyprseat runs a service as root (`hyprseatd`) that gives other users screens, input devices,
storage and sound, and opens their sessions through PAM. A flaw there can let one user reach
another's keyboard, files or session, or root.

## What Hyprseat promises

- **No privileges for seat users.** They are never root and get no extra groups; they never open a
  device node themselves. Their compositor gets descriptors from the service; other nodes are
  opened to them by ACL, and closed again when the device moves.
- **Isolated input.** A seat's input is isolated from every other session (udev rules and a
  software replug, so that nothing opened before keeps working). A device moved to another seat is
  revoked (`EVIOCREVOKE`) before the new seat gets it.
- **Nothing internal is taken.** Built-in keyboards and touchpads, power buttons and devices on
  ports the firmware calls fixed are never taken: there is always a way back at the computer
  itself.
- **The computer stays the admin's.** Seat users cannot suspend, power off or reboot it, block an
  admin who does, or switch its consoles; what changes it for everyone (its network, disks,
  software and firmware, power, clock, smart cards) needs an admin's password. They cannot reach
  Bluetooth either: pairing is the admins', and what they pair reaches a seat as Hyprseat assigns
  it. Hyprseat writes polkit's rule and the system bus's policy for this from its own policy.
- **A narrow service.** It accepts a closed set of operations on its socket, checks who asks
  (`SO_PEERCRED`) against a root-owned policy, and keeps no secrets: passwords go from the login
  screen to PAM and nowhere else.
- **Your configuration is yours.** Hyprseat writes into no one's configuration; what it adds to
  Hyprland is added [while it runs](/hyprseat/reference/runtime-pieces/).
- **Sound and storage per user.** Each session reaches only its own sound through the broker; a
  seat's sticks are mounted for its user only.
- **Seats keep to themselves.** To anyone who is not an admin, the service tells of another seat
  only its name, number, colour and whether someone is in: not who, nor its screens and devices;
  and no setups, since they say who sits where. This covers what Hyprseat tells: Linux itself
  still tells any local account who is signed in where (`loginctl`, `who`).

Anything that breaks one of these is a vulnerability.

## What is left to the system

Some of what one account can see of another is the system's, not Hyprseat's:

- **Who is signed in where.** `loginctl`, `who` and `w` show every account that is signed in, at
  which seat and since when.
- **Everyone's processes.** Every account sees every process and its command line, unless `/proc`
  is mounted with `hidepid=`.
- **The console.** While the computer's own screen shows a text console (no desktop on it), keys
  typed at a seat can reach that console too: sign out of text consoles when seats are in use.
- **SysRq.** Alt+SysRq works from every keyboard. Keep `kernel.sysrq` at systemd's default (16,
  sync only) or 0.
- **The local network.** Services on `localhost` are reachable from every seat.
- **Other polkit rules.** A rule in `/etc/polkit-1/rules.d` named before `50-hyprseat.rules` that
  allows something wins over Hyprseat's; that is also how an admin gives a seat user back one
  thing.

## Reporting a vulnerability

Report it privately, through GitHub:
[Security → Report a vulnerability](https://github.com/hyprseat/hyprseat/security/advisories/new).
Do not open a public issue. Say what an attacker needs (a seat user's account, a local user,
physical access to a USB port) and what they get.

You will get an answer within a week. Hyprseat is in beta and has no supported releases yet: fixes
go into the next one.
