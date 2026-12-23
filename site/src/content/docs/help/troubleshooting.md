---
title: Troubleshooting
description: Black screens, seats that wait, devices that do not answer, and how to get back.
---

Start with:

```sh
hyprseat doctor     # what a seat needs and what is missing; changes nothing
hyprseat status     # the seats and their state
hyprseat outputs    # the screens and who holds them
```

## A seat shows nothing ("waiting")

A seat waits without a picture when nobody lends it a screen.

- **Your desktop is not lending.** You must be signed in to **Hyprland (Hyprseat)**, with the user
  service running: `systemctl --user status hyprseat-provide`. `hyprseat doctor` says
  "this session provides its outputs" when it is.
- **Nobody is signed in on the main seat.** Before you sign in and after you sign out, only
  [the login screen](/hyprseat/guides/login-screen/) can lend the screens, if it is on.
- **The screen is off or unplugged.** The seat takes it as soon as it is connected.

## A screen stays black after a seat stops

That is by design: a stopped seat's screen stays free for the next seat, it is not put back on
your desktop. Put it back with:

```sh
hyprseat reclaim HDMI-A-1
```

## A screen cannot be lent

- It is the last screen of your desktop: that one always stays yours.
- A seat holds it already: `hyprseat outputs`.

## A device works nowhere

After a service crash, a device can stay isolated with no seat holding it, or a port can stay
disabled after a replug:

```sh
hyprseat recover
```

gives back whatever no seat holds.

## A device cannot be given

- **It is built in**: the firmware calls its port fixed or hardwired. Built-in keyboards and
  touchpads are the way back in, so they always stay. If it is really an external port the
  firmware describes wrong, plug the device in through a hub: a hub's ports are removable.
- **"the firmware does not say whether its port is removable"**: common on desktop PCs. If it is a
  real external port, root allows it in `/etc/hyprseat/policy.conf`: `allow-port = 5-1`.
- **It is your desktop's last keyboard or mouse**: it stays, the way back in. Plug in another one
  for the seat.

## A seat says "Not responding"

Its compositor hangs. Stop the seat (`hyprseat stop <seat>`) and start it again; its user's
desktop log is in `/run/user/<uid>/hypr/*/hyprland.log`.

## After a suspend

Every seat restores its screens by itself, a moment after the computer comes back (it waits for
your desktop to take the graphics card back first). `journalctl -u hyprseatd` shows
"back from a suspend". If a screen stays black, stop and start the seat; if your own desktop
misbehaves, sign out and back in.

## After an upgrade

What runs keeps the version it started with. `hyprseat doctor` says what still runs an older one,
and how to restart it:

- the service: `sudo systemctl restart hyprseatd`, when no seat runs (the seats end with it);
- the interface: `systemctl --user restart hyprseat-panel`;
- your desktop's Hyprland: sign out and in again.

A rebuild that changed nothing in a program is not counted.

## The login screen does not come up

From a text console (Ctrl+Alt+F3), sign in and give SDDM its own login screen back:

```sh
sudo rm /etc/sddm.conf.d/hyprseat.conf && sudo systemctl restart sddm
```

## Your own desktop misbehaves

The stock **Hyprland** session is still in SDDM, untouched: pick it to sign in without Hyprseat's
compositor. Nothing of Hyprseat runs in it except the service, which keeps the seats' devices until
you stop them.

## Reporting a problem

[Open an issue](https://github.com/hyprseat/hyprseat/issues/new/choose) with:

```sh
hyprseat doctor --json                 # versions and checks
journalctl -u hyprseatd -b --no-pager  # the service, since boot
```

Read them first: they name your devices and your screens.
