# Security

Hyprseat runs a service as root (`hyprseatd`) that gives other users screens, input devices,
storage and sound, and opens their sessions through PAM. A flaw there can let one user reach
another's keyboard, files or session, or root.

## Reporting

Please report a vulnerability privately, through GitHub: **Security → Report a vulnerability** on
[hyprseat/hyprseat](https://github.com/hyprseat/hyprseat/security/advisories/new). Do not open a
public issue. Say what an attacker needs (a seat user's account, a local user, physical access to
a USB port) and what they get.

You will get an answer within a week. Hyprseat is in beta: only the latest version is supported, and
fixes go into the next one.

## What Hyprseat promises

- Seat users are never root and get no extra groups; they never open a device node themselves
  (their compositor gets descriptors from the service; other nodes are opened to them by ACL, and
  closed again when the device moves).
- A seat's input is isolated from every other session (udev rules and a software replug, so that
  nothing opened before keeps working); what is typed at it stays out of the computer's text console
  too (`EVIOCGRAB`; `docs/design/security.md` says within which limits); a device moved to another
  seat is revoked (`EVIOCREVOKE`) before the new seat gets it.
- A seat's desktop reaches the pictures of its own screens, not those of the others: a program in
  the kernel (BPF) refuses the reading, and ends a desktop that shows another's, where the kernel has
  BPF's security module (`hyprseat doctor` says).
- Built-in keyboards and touchpads, power buttons and devices on ports the firmware calls fixed are
  never taken.
- Seat users cannot suspend, power off or reboot the computer (polkit and logind).
- The service accepts a closed set of operations on its socket, checks who asks
  (`SO_PEERCRED`) against a root-owned policy, and keeps no secrets: passwords go from the login
  screen to PAM and nowhere else.

Anything that breaks one of these is a vulnerability.
