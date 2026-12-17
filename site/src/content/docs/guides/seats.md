---
title: Seats
description: Starting and stopping seats, several screens, what a seat's screens show.
---

## Start

```sh
hyprseat start <seat> --output <output>... --device <claim>... [--user <user>]
```

Without `--user` the seat shows its login screen; with it, it signs that user in directly (a seat
user, never root or an admin). The screens must be free: lent by your desktop
(`hyprseat lend`, or **Screens → Lend** in the app) and held by no other seat.

A seat with **several screens** runs on those connected and takes the others as they are
connected. Its screens can be on different graphics cards: on a laptop with two (Intel and
NVIDIA) the ports are split between them, and a seat can have one of each. One card draws, the
one with most of the seat's screens, and the others show its picture through a copy (`hyprseat
outputs` shows which port is on which card).

## While it starts and ends

Instead of black, a seat's screens show its number, name and colour while its desktop starts and
ends, and at its login screen. Admins can turn this off: **Settings → A screen with the name during
the passages**, or `hyprseat settings transition off`.

`hyprseat show <output>` puts the name of the seat holding a screen on it for a few seconds: which
screen is which.

## Stop

```sh
hyprseat stop tv              # now
hyprseat stop --grace 120 tv  # whoever is signed in gets 120 s to save
```

With `--grace`, the seat's screens count down the time left, with **Sign out now**; the seat stops
when they sign out or the time is up. A plain `stop` meanwhile stops it at once. The countdown can
be turned off: `hyprseat settings countdown off`.

When a seat stops, its devices come back to you and its screens stay free for the next seat.

## At a seat

```sh
hyprseat lock       # lock the screen (hyprlock, or logind)
hyprseat sign-out   # end the desktop; the seat shows its login screen again
```

The seat's panel has both as buttons.

## Where its screens go

A seat with several screens has them side by side as its desktop's Hyprland puts them. To place
them yourself, open **Layout…** in the Screens card of the seat's page: drag them where they are on
the desk, and pick each one's scale, rotation (where its bottom edge is: a screen on its side, one
upside down), resolution and refresh rate, then **Apply**. Hyprseat keeps it for that seat and
applies it at its login screen, whenever someone signs in there, when a screen is plugged in
again, and when their Hyprland configuration is reloaded. The same from a terminal:

```sh
hyprseat layout studio                                        # what is kept, and the screens now
hyprseat layout studio DP-2 --at 0x0 --mode 2560x1440@144
hyprseat layout studio DP-3 --at 2560x-240 --rotate 90 --scale 1.25
hyprseat layout studio DP-3 --forget                          # Hyprland places it again
```

Admins and whoever is signed in at the seat may change it. A screen the user's own Hyprland
configuration places (an `hl.monitor` rule that names it) is theirs: Hyprseat leaves it alone, and
the page shows it locked. A rule for every screen (`output = ""`) does not count. This needs the
Hyprland Hyprseat installs; another one gets the whole layout.

## Number and colour

Each seat has a number and one of 16 colours, kept between runs. An admin changes the colour with
`hyprseat colour <seat> <1-16>`, or from the seat's page.

## Suspend, lock, switching console

- Suspending the computer is the admin's. Every seat comes back working after the resume.
- Locking your own screen does not touch the seats.
- Switching to a text console freezes the seats' pictures until you come back (the kernel lets
  them draw only while your desktop holds the graphics card); then they go on.
