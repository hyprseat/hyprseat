---
title: Concepts
description: Your desktop and the seats, leases, claims, the policy and the accounts.
---

## Your desktop and the seats

**Your desktop** is the Hyprland session you sign in to as usual, the admin's. Hyprseat calls it
`seat0`. It owns the graphics card and every device nobody gave away.

A **seat** is one or more monitors and some USB devices, with a name (`tv`, `desk`). It shows a
login screen, then the full Hyprland desktop of whoever signs in there, with their own
configuration, apps and files. When they sign out, the seat shows its login screen again and keeps
its devices. Seats run at the same time, as many as there are screens for, each with a number
(1 to 16) and a colour that show wherever the seat appears.

A seat lives apart from your desktop. If your desktop crashes, the seats keep running without a
picture, and get their screens back when it returns.

## Screens: leases

The screens a seat uses are **lent** by your desktop, through a DRM lease: the kernel lets the
seat's compositor drive that monitor directly, on the same graphics card, with no copy and no
streaming.

- `hyprseat lend <output>` takes a screen off your desktop, ready for the seats, until you take it
  back or sign out: reloading Hyprland's configuration leaves it lent. The last screen of your
  desktop is never lent.
- `hyprseat provide`, which runs in your session as the user service `hyprseat-provide`, hands the
  leases to the service when a seat needs them.
- When a seat ends, its screen is **not** put back on your desktop by itself: it stays free for the
  next seat. `hyprseat reclaim <output>` puts it back.
- A seat's screens all come from one graphics card.

## Devices: claims

A **claim** is what a seat holds of the USB tree:

| Claim | Means |
|---|---|
| `3-7:1532:0098` (`port:vendor:product`) | that device. A hub: with everything plugged into it, now or later. |
| `3-10` (`port`) | whatever is plugged into that port. |
| `bt:a4:c1:38:0e:5f:21` (`bt:address`) | that Bluetooth keyboard or mouse, already paired, through any adapter; it may be off. |

`hyprseat devices` lists the ports and what is on them. A device can be:

- **assigned** to one seat: only that seat sees it. Unplugged and plugged back on the same port, it
  stays the seat's.
- **shared** with seats you choose, your desktop too (`seat0`): a headset in each one's sound, a
  webcam open to each, one at a time, a USB stick mounted for each (read-only for some).

A seat's input never reaches another session: the service sets udev rules and replugs the port in
software, so that nothing opened before keeps working.

Never taken: built-in keyboards and touchpads, power buttons, internal devices, and ports the
firmware calls fixed.

## The policy

`/etc/hyprseat/policy.conf`, root's, says who may do what:

| Role | May |
|---|---|
| `admin` | make seats and change the ones they started, lend screens, give devices, edit the policy, suspend and power off the computer |
| `user` | sit at a seat (never root, never an admin) |
| `greeter` | the system account the seats' login screens run as (`hyprseat-greeter`) |
| `lender` | an account whose session may lend screens without being an admin (`sddm`, when [the login screen lends screens](/hyprseat/guides/login-screen/)) |

Edit it with `hyprseat policy add|remove <role> <name>`, or the app's **People** page. Ports the
firmware says nothing about can be allowed by hand, by root: the line `allow-port = 5-1` (one it
calls fixed or hardwired stays built in: a hub on it works), then `sudo systemctl restart
hyprseatd`, as the service reads the file when it starts. The seats
[keep running](/hyprseat/help/troubleshooting/#what-a-restart-of-the-service-keeps).

Every admin sees all the seats, but only the one who started a seat, or root, may stop it, move its
devices, share with it or send sound to it. A seat a setup started by itself belongs to whoever
saved the setup. Another admin is told "seat tv belongs to someone else": `sudo hyprseat stop tv`
stops it all the same, and then they start it as theirs.

Seat users never suspend, power off or reboot the computer. Suspending is the admin's; when the
computer comes back, every seat comes back working.

Of the seats that are not theirs, seat users see only the name, the number and colour, and whether
someone is in: not who, nor the seat's screens and devices. The setups, which say who sits where,
are the admins'. This is what Hyprseat tells; Linux itself still tells any local account who is
signed in where (`loginctl`, `who`).

## The pieces

| Piece | Runs as | Does |
|---|---|---|
| `hyprseatd` | root | the service: isolates devices, runs each seat's compositor, opens sessions through PAM, mounts storage, routes sound |
| `hyprseat` | anyone | the command line |
| `hyprseat-app` | anyone | the interface (Quickshell) and its tray icon |
| `hyprseat provide` | you | lends your desktop's screens |
| Hyprland and Aquamarine, patched | each seat's user | each seat's compositor, in `/opt/hyprseat` |
| a system PipeWire | `hyprseat-audio` | the sound broker: gives each session only the sound that is its own |
