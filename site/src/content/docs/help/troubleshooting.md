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
  real external port, root allows it, with the line `allow-port = 5-1` (the port `hyprseat devices`
  shows) in `/etc/hyprseat/policy.conf` and then `sudo systemctl restart hyprseatd`: the service
  reads that file when it starts. The seats [keep running](#what-a-restart-of-the-service-keeps). A
  USB 3 connector has two ports: either one is enough for both.
- **It is your desktop's last keyboard or mouse**: it stays, the way back in. Plug in another one
  for the seat.

## Someone cannot sign in at a seat

When there is more to it than a wrong password, the login screen says why, if its theme shows such
messages: of SDDM's own, maldives and the one it has without a theme do, maya for a second, elarun
never; Plasma's Breeze never either. The service's log always says it, in the lines
`login of "…" refused`: `journalctl -u hyprseatd`.

- **"The account is locked due to 3 failed logins"**: after three wrong passwords Arch locks an
  account for ten minutes. An admin can free it at once: `sudo faillock --user <user> --reset`.
- **"may not use a secondary seat"**: an admin lets them in with `hyprseat policy add user <user>`,
  or on the **People** page. An admin's own account cannot sit at a seat: an admin who wants to needs
  an ordinary account too.
- **"is already using seat …"**: they are signed in at that seat; one person uses one seat at a time.
- **"has to be changed first"**: their password has expired. An admin gives them a new one with
  `sudo passwd <user>`.
- **"This account has no password"**: anybody at that screen could use it. An admin gives it one, as
  above. (The computer's own login screen lets such an account in.)
- **"The login took too long"**: they have two minutes for all the computer asks of them, the password
  and what else is set up (a finger on a reader, a code).

## A seat ends as it starts, or shows no login screen

Its compositor says why: the desktop's in the journal, the login screen's in a log of root's.

```sh
journalctl -t seat-hyprseat-<seat>                         # the desktop of whoever signs in
sudo less /run/hyprseat/seat-hyprseat-<seat>.greeter.log   # its login screen
```

Each start writes the login screen's anew: read it before you start the seat again.
`journalctl -u hyprseatd` says when the seat started and ended.

## A seat says "Not responding"

Its desktop has not answered for some seconds. It may only be busy: wait a minute. It goes on by
itself, with everything that is open in it.

If it does not, stop the seat (`hyprseat stop <seat>`), which closes its programs, and start it
again. The two logs above say what happened, and while its user is signed in also their Hyprland's
own, `/run/user/<uid>/hypr/*/hyprland.log`.

## A seat says "the lockscreen app died"

Its lock screen ended, and its Hyprland keeps the desktop locked. What is written there needs a text
console, which a seat does not have. An admin does it from their own desktop; what was open at the
seat still is:

```sh
sudo -u <user> XDG_RUNTIME_DIR=/run/user/$(id -u <user>) \
  /opt/hyprseat/bin/hyprctl --instance 0 eval 'hl.clear_crashed_lockscreen()'
```

## After a suspend

Every seat restores its screens by itself, a moment after the computer comes back (it waits for
your desktop to take the graphics card back first). `journalctl -u hyprseatd` shows
"back from a suspend". If a screen stays black, stop and start the seat; if your own desktop
misbehaves, sign out and back in.

## After an upgrade

What runs keeps the version it started with. `hyprseat doctor` says what still runs an older one,
and how to restart it:

- the service: `sudo systemctl restart hyprseatd`, at any time: the seats keep running, and
  whoever works at them keeps their session (see below). Only the upgrade from a version before
  1.0.0-beta.1 ends them, once: the old service cannot hand them over. Upgrading from 1.0.0-beta.1,
  first have the seats unlocked that were locked from their panel: their lock screen ends with the
  old service, and then [an admin has to unlock them](#a-seat-says-the-lockscreen-app-died);
- the interface: `systemctl --user restart hyprseat-panel`, or, with **Icon and panel at sign-in**
  turned off, `qs kill -c hyprseat` and open it again;
- your desktop's Hyprland: sign out and in again.

A rebuild that changed nothing in a program is not counted.

### What a restart of the service keeps

The new service takes over every seat that runs: its user's desktop (locked, if it was), its
screens, its keyboard and mouse, its login screen. `journalctl -u hyprseatd` says "taken over from
the daemon before" for each. The same holds if the service crashes: systemd starts it again, and it
takes the seats over. What starts again instead:

- the seat panels, a moment later; a program opened from a panel may close with it;
- the screens' sound, after a short gap; what was sent to another seat still goes there;
- the sticks of the seats: unmounted and mounted again (a file open on one stays readable);
- the devices shared between seats: shared no more, they go back to whoever shared them, sound and all.

A seat its owner had asked to stop, with a countdown running, stops. `sudo systemctl stop
hyprseatd` (and an uninstall, and turning the computer off) still ends every seat first.

Going back to an older Hyprseat: stop the service first (`sudo systemctl stop hyprseatd`). An
older one may not know how to take the seats over, and would leave them running without it.

## pacman refuses the system upgrade

```text
error: failed to prepare transaction (could not satisfy dependencies)
:: installing hyprutils (0.15.0-1) breaks dependency 'libhyprutils.so=13-64' required by hyprseat-compositor
```

Hyprseat's Hyprland is built against the system's libraries, and would not start with another version
of one: the packages depend on the versions they were built with, so that pacman stops first. Hyprseat
can only be rebuilt once the new library is there. So upgrade with that one check left out, in the
words pacman printed (one `--assume-installed` for each line), then rebuild both packages:

```sh
sudo pacman -Syu --assume-installed 'libhyprutils.so=13-64'
yay -S --rebuild hyprseat hyprseat-compositor   # or hyprseat-git hyprseat-compositor-git
```

Do not sign out or restart the computer in between. What runs keeps running, but nobody can sign in
at a seat, and your desktop would start on the stock Hyprland, if it is installed, lending nothing.
`hyprseat doctor` says when Hyprseat's compositor starts again.

If the rebuild fails, this Hyprseat may not know the new library yet:
[report it](#reporting-a-problem), and sign in to the stock **Hyprland** session meanwhile.

While yay upgrades Hyprseat itself, the same error can show up half way, about
`hyprseat-compositor=…`: there is nothing to do, yay goes on and installs the two packages together.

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

[Open an issue](https://github.com/hyprseat/hyprseat/issues/new/choose) and attach the report:

```sh
hyprseat report    # writes hyprseat-report.txt
```

It has the versions, what `doctor` says, the graphics cards and their connectors, the USB tree and
the Bluetooth devices connected, how many seats and setups there are, and the service's last log
lines. Account names, home folders, the computer's name and hardware addresses are replaced, and
serial numbers are never read. It still names your devices and your screens: read it first.
