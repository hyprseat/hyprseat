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

It takes effect once SDDM or the computer restarts: `sudo systemctl restart sddm` does it at once,
and ends the sessions open on it. With a sign-out alone it takes effect from the second one: SDDM
chooses how to start its login screen before it reads its configuration again. The same holds for
`off`.

SDDM must be this computer's display manager. With another one (GDM, greetd, ly) `on` is refused, and
says how to use SDDM from the computer's next start. If another one takes SDDM's place while it is on,
the login screen lends nothing: `hyprseat login-screen`, `hyprseat doctor` and Settings say so.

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

Hyprseat's Hyprland is built against the system's libraries, and the packages depend on the exact
versions they were built with. When an upgrade brings a new one (of `hyprutils`, for example), pacman
refuses the whole upgrade:
[two commands get it through](/hyprseat/help/troubleshooting/#pacman-refuses-the-system-upgrade).

Nothing stops the upgrade under an install from source: `hyprseat doctor` names the library that is
gone, and the compositor needs [a new build](/hyprseat/start/install/#updating-from-source). Until
Hyprseat is rebuilt the login screen still comes up, on the system's Hyprland or on weston if one of
them is installed, without lending the seats their screens. The **Hyprland (Hyprseat)** session does
the same: your desktop starts on the system's Hyprland, if it is installed, with your configuration,
and lends nothing.
