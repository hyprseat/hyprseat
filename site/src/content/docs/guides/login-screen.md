---
title: The login screen
description: Letting the computer's login screen lend the seats their screens.
---

Normally the seats' screens are lent by your desktop: before you sign in, or after you sign out,
nobody lends them, and the seats wait without a picture.

With **the login screen lends screens** on, this computer's login screen (SDDM's) runs on
Hyprseat's compositor and lends the screens itself, so the seats keep their screens while nobody is
signed in on the main seat.

```sh
sudo hyprseat login-screen on    # or the app: Settings → The login screen lends the screens
sudo hyprseat login-screen off
```

It takes effect the next time the login screen starts: after a sign-out, or
`sudo systemctl restart sddm` (which ends the sessions open on it).

## What it changes

- It writes `/etc/sddm.conf.d/hyprseat.conf`, a drop-in that sets SDDM's Wayland compositor to
  `/opt/hyprseat/bin/hyprseat-login-compositor`. SDDM's own configuration is not touched.
- It adds SDDM's account (`sddm`) to the policy as `lender`.

`off` removes both.

## If the login screen does not come up

From a text console (Ctrl+Alt+F3), sign in and:

```sh
sudo rm /etc/sddm.conf.d/hyprseat.conf && sudo systemctl restart sddm
```

SDDM's own login screen is back. Remove the file, or move it out of `/etc/sddm.conf.d`: SDDM
reads every file there, whatever its name, so a `hyprseat.conf.bak` left beside it is still read.

## After a system upgrade

Hyprseat's Hyprland is built against the system's libraries. When an upgrade brings a new major
version of one (such as `libdisplay-info`), the packages since 0.3.3 depend on the exact version
they were built with, so pacman says so instead of upgrading: rebuild `hyprseat-compositor-git`
with the upgrade. If it was upgraded anyway, `hyprseat doctor` names the missing library, and
until Hyprseat is rebuilt the login screen still comes up, on the system's Hyprland (or SDDM's
weston), without lending the seats their screens. The **Hyprland (Hyprseat)** session does the same:
your desktop starts on the system's Hyprland, with your configuration, and lends nothing.
