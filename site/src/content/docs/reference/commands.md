---
title: Commands
description: Every command of hyprseat, the command line.
---

```
hyprseat [--socket <path>] <command> [<args>]
hyprseat help [<command>]
hyprseat --version
```

`hyprseat` runs as any user; the service decides what each may do (see
[the policy](/hyprseat/start/concepts/#the-policy)). A seat is stopped, and its devices, shares and
sound changed, by the admin who started it or by root: for another admin's, `sudo hyprseat`. The
command exits 0 on success, and 1 with the service's reason on standard error. `man hyprseat` says
the same.

A **claim** is `<port>:<vendor>:<product>` for one device (a hub: with everything plugged into it;
a USB 3 hub: both of its halves), or `<port>` for whatever is plugged in there (`3-7`, `3-10.2`).

## Looking

| Command | Does |
|---|---|
| `status` | the seats: name, state, screens, user, devices |
| `devices` | USB devices, hubs and ports, and the Bluetooth keyboards and mice connected now (`bt:<address>`): what each is (keyboard, pointer, touchpad, controller, audio, webcam, storage, hub) and who holds it. A seat's unplugged device is listed with the name it had. So is, to admins, a paired Bluetooth keyboard or mouse that is `off`: it can go to a seat before you turn it on. A seat's that is not paired any more is `unpaired`. The last field is what the kernel tells of it: battery and charging, speed and power, what else it offers. Serial numbers are not shown. |
| `outputs` | the graphics cards' connectors: whether a monitor is plugged in, which, and the seat it belongs to |
| `identify [--seconds <n>] [--exclude <claim>]... [--held]` | waits for a key, a button or a movement on a device a seat could take and nobody holds, and names it; a Bluetooth one that is off can be turned on meanwhile. What you press is not read. `--held` also listens to the devices of seats and shares, and says whose it is. |
| `notices` | what you were told in the last ten minutes; an admin also, for a day, of a program at one of their seats that showed [another screen's picture](/hyprseat/help/security/) |
| `show <output> [--seconds <n>]` | the name of the seat holding that screen, on it, for a few seconds (5 by default); a free screen is lit for that long with its own name (admins) |
| `watch` | a line each time something the other commands report changes, until interrupted |

## Screens

| Command | Does |
|---|---|
| `lend <output>` | takes a screen off your desktop, for the seats (through your compositor, as you). The last screen of your desktop stays. |
| `reclaim <output>` | puts it back on your desktop, where it was. A screen a seat uses is not reclaimed: stop the seat first. |
| `provide` | lends this session's screens to the seats for the session's whole life. The user service `hyprseat-provide` runs it. |

## Seats

| Command | Does |
|---|---|
| `start <seat> --output <output>... --device <claim>... [--user <user>]` | starts a seat on those screens and devices. Without `--user` it shows the login screen. Its screens may be on different graphics cards. |
| `stop [--grace <n>] <seat>` | ends a seat: its devices come back to you, its screens stay free. With `--grace`, whoever is signed in has `n` seconds (1 to 600) to save. The admin who started it, and root. |
| `lock` | at a seat: locks your screen (hyprlock, or logind) |
| `sign-out` | at a seat: ends your desktop; the seat shows its login screen again |
| `colour <seat> <n>` | gives a seat one of the 16 seat colours. Admins. |
| `layout <seat> [<output> [--mode WxH[@HZ]] [--at XxY] [--scale S] [--rotate 0\|90\|180\|270] \| <output> --forget]` | where the seat's screens go on its desktop, kept and applied whenever someone signs in there; a screen its user's own configuration places stays theirs. Admins, and the user signed in at the seat. |

## Devices

| Command | Does |
|---|---|
| `assign <claim> <seat>` | moves a device to a running seat now, even while someone uses it |
| `unassign <claim>` | gives it back to you |
| `share <claim> <seat>[:ro]...` | shares a device with the seats named, together, and nobody else (`seat0`: your session; `:ro`: read-only storage). Never its input. |
| `unshare <claim>` | ends the share: the device comes back to you |

## Storage

| Command | Does |
|---|---|
| `media` | the filesystems mounted for seats and shares, and those that do not open, [with why](/hyprseat/guides/devices/#a-stick-that-does-not-open) (yours only, unless you are an admin) |
| `eject [--force] [--user <user> [--wait]] <claim>\|<path>` | closes your side of a stick, and says when it can be unplugged. Refuses while a program of yours has something open there; `--force` closes it anyway. Admins: `--user` for someone else's side, `--wait` to eject it once they close their files (within ten minutes). |
| `mount <claim>` | opens again what you ejected, while the device is still yours to use |
| `unlock <claim> [<volume>]` | [unlocks an encrypted stick](/hyprseat/guides/devices/#encrypted-sticks): asks its passphrase at a terminal, else reads a line from standard input. If what is in it does not open, it says why and exits with 1 |
| `format <claim>\|<path> [--fs exfat\|vfat\|ext4] [--label <name>] [--yes]` | [erases a stick](/hyprseat/guides/devices/#formatting) and makes one new filesystem on it (exFAT by default). Asks to type yes; `--yes` when not at a terminal. |

## Sound

| Command | Does |
|---|---|
| `audio` | where each screen's sound goes. Two monitors that report the same name [have none](/hyprseat/guides/devices/#sound). |
| `audio <output> <seat>\|seat0\|follow` | sends it to that seat until the seat ends; `follow`: back to following its monitor |

## Setups

| Command | Does |
|---|---|
| `setups` | the saved setups; `*` marks the one running now |
| `setup save <name> [--seat <seat>]... [--share <claim>]... [--audio <output>]... [--starts manual\|login\|outputs]` | saves what runs now (all of it, or only what is named) |
| `setup apply [--grace <seconds>] <name>` | [makes what runs what the setup says](/hyprseat/guides/setups/). Who is signed in at a seat that stops has that long to save (1 to 600; 60 if not said). |
| `setup edit <name> [--rename <name>] [--starts ...] [--seat <seat>]... [--share <claim>]...\|--no-shares [--audio <output>]...\|--no-audio` | changes a saved setup without running it |
| `setup delete <name>` | |

## This computer

| Command | Does |
|---|---|
| `policy` | shows the policy |
| `policy add\|remove admin\|user\|greeter\|lender <name>` | edits it (admins and root); the service writes `/etc/hyprseat/policy.conf` |
| `login-screen [on\|off]` | [the login screen lends screens](/hyprseat/guides/login-screen/). Admins and root. |
| `keyboard <seat> [<layout> [<variant>] \| --forget]` | [the seat's keyboard layout](/hyprseat/guides/seats/#keyboard) at its login screen and in Hyprseat's desktop. Admins, and the user signed in there. |
| `settings [transition on\|off] [notices on\|off] [countdown on\|off] [terminal <program>\|auto]` | [what holds for the whole computer](/hyprseat/reference/settings/#for-the-whole-computer). Anyone reads; admins change. |
| `recover` | gives back input no seat holds (left by a service that died) and enables ports a replug left disabled. Admins and root. |
| `doctor [--json]` | what a seat needs and what is missing; changes nothing. `--json` for programs, with the versions running. |
| `report [<file>]` | writes what to attach to a bug report (`hyprseat-report.txt` by default): versions, `doctor`, graphics cards and connectors, the USB tree and the connected Bluetooth devices (no serial numbers), how many admins, seat users, seats and setups, the service's last log lines. Account names, home folders, the computer's name and hardware addresses are replaced. Read it before you attach it. |
| `pieces [--conf]` | prints [what the interface adds to Hyprland](/hyprseat/reference/runtime-pieces/), in Lua or (`--conf`) hyprland.conf |

## Environment

| Variable | |
|---|---|
| `HYPRSEAT_AGENT` | the lease agent `provide` starts (`/opt/hyprseat/bin/hyprseat-lease-agent`) |
| `HYPRSEAT_OVERLAY` | what `show` runs for a screen of your own |
