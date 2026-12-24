---
title: Settings
description: Each person's settings, and the ones for the whole computer.
---

## Your own

The app's **Settings** are each person's own, in `~/.config/hyprseat/app.json` (under
`$XDG_CONFIG_HOME`). Every open window follows a change at once, one written in the file by hand
too: that is the only way for what the table says is only in the file.

| Setting | Key in `app.json` | Values |
|---|---|---|
| Colours | `colours` | `auto` (the first source found) or a source: `caelestia`, `matugen`, `wal`, `gtk`, `hyprland`, `hyprseat`. See [Colours](/hyprseat/reference/colours/). |
| Animations | `motion` | `rich` or `calm` (measured). They stop anyway when the system asks for less motion. |
| Size | `size` | text, icons and controls together, in percent: **Small** is 90, **Normal** 100, **Large** 115; any other, up to 200, only in the file |
| Language | `language` | `en`, `it`, or empty: the system's |
| Tray icon | `tray` | `true` / `false`; only in the file |
| Where the panel opens | `panel_where` | `icon` (by the icon, on the side of your bar) or `corner` (the corner the pointer is nearest to) |
| Attached to Caelestia's bar | `panel_attached` | `true` / `false` |
| Volume and audio output in the panel | `panel_volume` | `true` / `false` (at a seat) |
| The seat's devices in the panel | `panel_devices` | `true` / `false` (at a seat) |
| Seats page | `seats_view` | `auto` (the room up to eight seats, a list after), `room`, `list`: the last two with **Room** and **List** at the top of that page; back to `auto` only in the file |
| Floating, centred window | `piece_window` | `true` / `false`: [runtime pieces](/hyprseat/reference/runtime-pieces/) |
| Blur behind the panel | `piece_blur` | `true` / `false` |
| Shortcuts | `piece_keys`, `key_panel`, `key_window` | on/off, and the combinations (`SUPER ALT, P`, `SUPER ALT, H`) |
| Icon and panel at sign-in | none | the user unit `hyprseat-panel.service`, on for everyone: off, it is masked for you alone |

## For the whole computer

Admins change these, in **Settings → For the whole computer** or with `hyprseat settings`. Anyone
can read them. The service keeps them in `/var/lib/hyprseat/memory.json`.

| Setting | Command | Does |
|---|---|---|
| A screen with the name during the passages | `settings transition on\|off` | a seat's screens show its number, name and colour while its desktop starts and ends, instead of black |
| Notices to the seats | `settings notices on\|off` | the service's notices at the seats (a stick that can be unplugged…); an admin hears of a program that showed [another screen's picture](/hyprseat/help/security/) also when off |
| Countdown when a seat is stopped | `settings countdown on\|off` | with `stop --grace`, the seat's screens show the time left and **Sign out now** |
| Terminal | `settings terminal <program>\|auto` | the terminal of [Hyprseat's desktop](/hyprseat/guides/seats/#someone-without-a-desktop-of-their-own) (<kbd>Super</kbd> <kbd>Enter</kbd>); automatic: the first installed of foot, kitty, alacritty, ghostty, wezterm, konsole, gnome-terminal, kgx, xfce4-terminal, xterm |
| The login screen lends the screens | `login-screen on\|off` | [the login screen](/hyprseat/guides/login-screen/) |
