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

| Page | What it shows |
|---|---|
| **Seats** | every seat: its screens, its user, its devices; start, stop, open. Cards up to six seats, a list after (or as you choose in Settings). |
| **Screens** | every monitor, on which card, and who holds it; lend, reclaim, show the seat's name on it. |
| **Devices** | the USB devices, hubs and ports; give one to a seat, share it, take it back. |
| **Drives** | USB sticks and disks mounted for seats and shares; eject. |
| **Setups** | saved setups: apply, edit, delete; when each starts. |
| **People** | admins and seat users. |
| **System** | what `hyprseat doctor` checks, and the versions running. |
| **Settings** | [your own and this computer's](/hyprseat/reference/settings/). |

The first time it opens, it walks through what is needed: the patched session, the service, the
pieces it adds to Hyprland, the icon at sign-in.

Seat users may open the window too: they see it read-only. Of the other seats they see whether
each is free or in use, not who is in; the **Setups** page is the admins'.

## The panel

A small floating panel by your bar, for what you reach for often: the seats, sticks and shares,
the sound. Next to Caelestia's bar it comes out of the bar, in its colours, as Caelestia's own
panels do. It also opens by itself when a USB stick arrives (Settings can turn that off).

## At a seat

Whoever signs in at a seat gets the same panel, started by the service in their desktop: their
sticks (with Eject), their sound and volume, the devices that are theirs now, **Lock** and
**Sign out**.

## Notices

What the service has to tell you shows as your desktop's notifications: a stick you can unplug,
an admin who wants to eject one of yours, a seat about to stop, a device that came or went, a
drive shared with you. `hyprseat notices` lists the last ten minutes of them.
