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
- **The computer stays the admin's.** Seat users cannot suspend, power off or reboot it (polkit
  and logind).
- **A narrow service.** It accepts a closed set of operations on its socket, checks who asks
  (`SO_PEERCRED`) against a root-owned policy, and keeps no secrets: passwords go from the login
  screen to PAM and nowhere else.
- **Your configuration is yours.** Hyprseat writes into no one's configuration; what it adds to
  Hyprland is added [while it runs](/hyprseat/reference/runtime-pieces/).
- **Sound and storage per user.** Each session reaches only its own sound through the broker; a
  seat's sticks are mounted for its user only.

Anything that breaks one of these is a vulnerability.

## Reporting a vulnerability

Report it privately, through GitHub:
[Security → Report a vulnerability](https://github.com/hyprseat/hyprseat/security/advisories/new).
Do not open a public issue. Say what an attacker needs (a seat user's account, a local user,
physical access to a USB port) and what they get.

You will get an answer within a week. Hyprseat is alpha and has no supported releases yet: fixes
go into the next one.
