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

Removing turns the login screen off and disables the services first. What stays is as below.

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
- removes the PAM services (only if they are the files it installed), the policy
  (`/etc/hyprseat`), the polkit rule, and `/etc/sysusers.d/hyprseat.conf`.

## What stays

- The system accounts `hyprseat-audio` and `hyprseat-greeter`: their uids may own files.
  `sudo userdel hyprseat-audio `sudo userdel hyprseat-audio hyprseat-greeter` removes them.`sudo userdel hyprseat-audio hyprseat-greeter` removes them. sudo userdel hyprseat-greeter` removes them.
- `/var/lib/hyprseat` (saved setups and what the service remembered); remove it by hand.
- Each person's `~/.config/hyprseat/app.json`.
- Your stock Hyprland and your configuration, which Hyprseat never changed.

Sign out of **Hyprland (Hyprseat)** before removing the compositor, and sign in to the stock
**Hyprland** session.
