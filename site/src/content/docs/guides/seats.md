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

In the app, **New seat** does the same [in five steps](/hyprseat/start/quick-start/#from-the-app), and a
seat has a page of its own:

![The page of the seat tv: who is there, its screen and sound, its devices, its stick](../../../assets/shots/en/seat.webp)

## While it starts and ends

Instead of black, a seat's screens show its number, name and colour while its desktop starts and
ends, and at its login screen. Admins can turn this off: **Settings → A screen with the name during
the passages**, or `hyprseat settings transition off`.

![A seat's screen while it starts: the number 2 in its colour, tv, Starting, giulia](../../../assets/shots/en/starting.webp)

`hyprseat show <output>` puts the name of the seat holding a screen on it for a few seconds: which
screen is which. On a free screen, one nobody uses yet, it lights it for a moment with its name
(admins): which one is the projector before you give it to a seat. **Show** in Screens, and
**Show on all**, do the same.

## Stop

```sh
hyprseat stop tv              # now
hyprseat stop --grace 120 tv  # whoever is signed in gets 120 s to save
```

With `--grace`, the seat's screens count down the time left, with **Sign out now**; the seat stops
when they sign out or the time is up. A plain `stop` meanwhile stops it at once. The countdown can
be turned off: `hyprseat settings countdown off`.

When a seat stops, its devices come back to you and its screens stay free for the next seat.

Only the admin who started a seat, or root, may stop it: another admin's needs `sudo hyprseat stop
tv` ([who may do what](/hyprseat/start/concepts/#the-policy)).

## At a seat

```sh
hyprseat lock       # lock the screen (hyprlock, or logind)
hyprseat sign-out   # end the desktop; the seat shows its login screen again
```

The seat's panel has both as buttons.

A session here has what one from the computer's own login screen has: what the person's shell sets at
login (`/etc/profile`, `~/.profile` and the like: `PATH`, `umask`, `ulimit`), and their language.
Whoever wants another language than the computer's writes it in `~/.config/locale.conf`
(`LANG=fr_FR.UTF-8`, one of those `locale -a` lists).

### Someone without a desktop of their own

Whoever has no Hyprland configuration (`~/.config/hypr/hyprland.lua`) gets Hyprseat's desktop,
barebone on purpose, with the computer's keyboard layout:

| Keys | What |
|---|---|
| <kbd>Super</kbd> <kbd>Space</kbd> | the apps: type to find one, <kbd>Enter</kbd> starts it (it also opens at sign-in) |
| <kbd>Super</kbd> <kbd>Enter</kbd> | a terminal: the one chosen in **Settings → Terminal** (`hyprseat settings terminal foot`), else the first installed |
| <kbd>Super</kbd> <kbd>B</kbd> | their browser (the default for web links), else the first installed |
| <kbd>Super</kbd> <kbd>Q</kbd> / <kbd>F</kbd> / <kbd>V</kbd> | close the window / full screen / floating |
| <kbd>Super</kbd> <kbd>1</kbd>…<kbd>0</kbd>, with <kbd>Shift</kbd> | go to a workspace / move the window there |
| <kbd>Super</kbd> <kbd>L</kbd> | lock the screen (`hyprseat lock`: with hyprlock installed) |
| <kbd>Super</kbd> <kbd>Shift</kbd> <kbd>E</kbd> | sign out |

![The apps of Hyprseat's desktop, with its shortcuts below](../../../assets/shots/en/launcher.webp)

To have a desktop of their own, they write `~/.config/hypr/hyprland.lua`: from the next sign-in it
is used instead, and Hyprseat's is not touched again. Hyprland's own example configuration is never
written in their home.

Whoever keeps their passwords in KDE's wallet needs a line of Hyprseat's desktop in theirs too: with
it the wallet opens with the login (`kwallet-pam` must be installed, and the wallet have the same
password).

```lua
hl.on("hyprland.start", function() hl.exec_cmd("/usr/lib/pam_kwallet_init") end)
```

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

![The layout of the seat studio: a screen in the middle, one on its side to its right, one unplugged](../../../assets/shots/en/layout.webp)

Admins and whoever is signed in at the seat may change it. A screen the user's own Hyprland
configuration places (an `hl.monitor` rule that names it) is theirs: Hyprseat leaves it alone, and
the page shows it locked. A rule for every screen (`output = ""`) does not count. This needs the
Hyprland Hyprseat installs; another one gets the whole layout.

## Keyboard

At its login screen and in [Hyprseat's desktop](#someone-without-a-desktop-of-their-own) a seat
types with the computer's keyboard layout (`localectl`). For a guest with another keyboard, give
the seat its own: **Keyboard layout…** under its devices, or

```sh
hyprseat keyboard tv us intl     # an XKB layout and, if you like, a variant of it
hyprseat keyboard tv --forget    # back to the computer's
```

It holds at once, and whenever the seat starts again. Someone with their own Hyprland configuration
keeps the keyboard it says. Admins and whoever is signed in at the seat may change it.

## Number and colour

Each seat has a number and one of 16 colours, kept between runs. An admin changes the colour with
`hyprseat colour <seat> <1-16>`.

## Suspend, lock, switching console

- Suspending the computer is the admin's. Every seat comes back working after the resume.
- Locking your own screen does not touch the seats.
- Switching to a text console freezes the seats' pictures until you come back (the kernel lets
  them draw only while your desktop holds the graphics card); then they go on.
