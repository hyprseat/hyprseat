---
title: The app
description: The window, the quick panel, the tray icon and the notices.
---

Hyprseat's interface is a Quickshell configuration, in the colours of your desktop. It runs next to
your own shell (Caelestia, Waybar, anything) and changes nothing of it.

## Opening it

| How | Opens |
|---|---|
| `hyprseat-app` | the window |
| `hyprseat-app --page devices`, `--seat tv`, `--new-seat` | the window, on that page, that seat, or the New seat steps |
| `hyprseat-app --panel` | the quick panel |
| `hyprseat-app --background` | only the tray icon and the notices (what the user service starts) |
| the tray icon | a click opens the panel |
| **Super+Alt+P** · **Super+Alt+H** | the panel · the window ([changeable](/hyprseat/reference/runtime-pieces/)) |

The tray icon shows in any bar with a system tray (a StatusNotifierItem: Waybar, Caelestia,
KDE…). The user service `hyprseat-panel` starts it with your session.

## The window

![The Seats page: the screens drawn where they stand, each in its seat's colour, and a row for every seat](../../../assets/shots/en/seats.webp)

| Page | What it shows |
|---|---|
| **Seats** | the room: your screens where they stand, in the colour of the seat that has them, the free ones dashed. Under it every seat, with who is there, its devices and its state; the arrow opens its page, to stop it, restart it or change it. Past eight seats it starts as a list: **Room** and **List** switch. |
| **Screens** | every monitor, on which card, and who holds it; lend, reclaim, show the seat's name on it. |
| **Devices** | the USB devices, hubs and ports, and the Bluetooth keyboards and mice, those turned off too; give one to a seat, share it, take it back. |
| **Drives** | USB sticks and disks mounted for seats and shares; eject. |
| **Setups** | saved setups: apply, edit, delete; when each starts. |
| **People** | admins and seat users. |
| **System** | what `hyprseat doctor` checks, and the versions running. |
| **Settings** | [your own and this computer's](/hyprseat/reference/settings/). |

The first time it opens, it walks through what is needed: the patched session, the service, the
pieces it adds to Hyprland, the icon at sign-in.

Seat users may open the window too: they find **Seats**, **Drives**, the **Guide** and their own
**Settings**. There they open, eject and unlock their sticks, format the seat's own (a shared one is
an admin's to format), place the seat's screens (**Layout…**) and choose its keyboard layout
(**Keyboard layout…**). Everything else is the admins'. Of the other seats they see whether each is
free or in use, not who is in.

## The panel

A small floating panel by your bar, for what you reach for often. Next to Caelestia's bar it comes
out of the bar, in its colours, as Caelestia's own panels do. At the main seat an admin finds there:

- **Setups**: a click [applies one](/hyprseat/guides/setups/);
- **Seats**: who is at each, and its menu: show its name on its screens, **Restart**, **Stop…**;
- **Your screens**: **Lend** one to the seats, **Take back** one that is free;
- **Login screen**: whether [it lends the screens](/hyprseat/guides/login-screen/);
- **New seat…**.

It has no sticks and no volume. The sticks given to a seat or shared are in the window, under
**Drives** (the button at the top opens it); your desktop looks after its own, and the volume, as
always.

![The panel at the main seat: the setups, the seats, and the screens to lend or take back](../../../assets/shots/en/panel.webp)

## At a seat

Whoever signs in at a seat gets a panel too, started by the service in their desktop, with what is
theirs:

- **Drives**: their sticks, to open and to **Eject**;
- the volume, and which output plays when there are several;
- **On this seat**: its keyboard, mouse and other devices; **Shared with you**: what others use too;
- **Lock** and **Sign out**.

![The panel at the seat tv: a stick to eject, the devices that are there, what is shared, Lock and Sign out](../../../assets/shots/en/at-a-seat.webp)

## Notices

What the service has to tell you shows as your desktop's notifications: a stick you can unplug,
an admin who wants to eject one of yours, a seat about to stop, a device that came or went, a
drive shared with you. `hyprseat notices` lists the last ten minutes of them. An admin also hears of
a seat that did not start by itself, with why, and of a program at one of their seats that showed
another screen's picture (see [Security](/hyprseat/help/security/)): on their desktop now or, if they
are away, the next time it starts within a day.
