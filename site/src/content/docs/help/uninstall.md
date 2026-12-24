---
title: Uninstall
description: Taking Hyprseat away, and what stays.
---

Stop the seats first (`hyprseat status`, `hyprseat stop <seat>`), and put your screens back
(`hyprseat reclaim <output>`).

From the AUR packages:

```sh
sudo pacman -Rns hyprseat hyprseat-compositor   # or hyprseat-git hyprseat-compositor-git
```

Removing turns the login screen off, disables the services and removes the polkit rule and the
bus policy first. The policy goes too (without the `n` of `-Rns`, pacman sets it aside).
What stays is [below](#what-stays).

From source:

```sh
sudo scripts/install.sh uninstall       # Hyprseat: service, commands, interface, user services
sudo scripts/dev-install.sh uninstall   # the patched compositor and the system files
```

## `install.sh uninstall`

- turns [the login screen](/hyprseat/guides/login-screen/) off first, so that SDDM is never left
  pointing at a compositor that is gone;
- disables and removes `hyprseatd.service` and the user services `hyprseat-provide` and
  `hyprseat-panel`;
- removes the commands and helpers from `/opt/hyprseat/bin` and their links in `/usr/local/bin`,
  the interface (`/etc/xdg/quickshell/hyprseat`), the launcher entries, the icon, the man pages and
  the completions.

## `dev-install.sh uninstall`

- removes `/opt/hyprseat` (the patched Hyprland and Aquamarine) and the
  **Hyprland (Hyprseat)** session;
- removes the PAM services (only if they are the files it installed), the polkit rule, the bus policy
  and `/etc/sysusers.d/hyprseat.conf`;
- keeps the policy (`/etc/hyprseat`).

## What stays

- From source, the policy (`/etc/hyprseat`): your admins, seat users and allowed ports, as the next
  install finds them. `sudo rm -r /etc/hyprseat` removes it.
- The system accounts `hyprseat-audio` and `hyprseat-greeter`: their uids may own files.
  `sudo userdel hyprseat-audio && sudo userdel hyprseat-greeter` removes them.
- `/var/lib/hyprseat` (saved setups and what the service remembered); remove it by hand.
- In each person's home, `~/.config/hyprseat` (their settings) and `~/.local/state/hyprseat` (where the
  screens they lent were, the seats stopped lately). For whoever turned **Icon and panel at sign-in**
  off, also the link `~/.config/systemd/user/hyprseat-panel.service`.
- If yay installed 1.0.0-beta.1 or an older version, its debug package:
  `sudo pacman -Rns hyprseat-debug` (or `hyprseat-git-debug`).
- Your stock Hyprland and your configuration, which Hyprseat never changed.

Sign out of **Hyprland (Hyprseat)** before removing the compositor, and sign in to the stock
**Hyprland** session. If the login screen lent the screens, restart the computer afterwards: SDDM goes
back to its own once it starts again.
