---
title: Install
description: What Hyprseat needs, and how to build and install it.
---

## Arch Linux: from the AUR

```sh
yay -S hyprseat          # the releases; or hyprseat-git, Hyprseat's main branch
```

Each brings its patched compositor (`hyprseat-compositor`, or `hyprseat-compositor-git`): Hyprland
and Aquamarine with Hyprseat's patches, in `/opt/hyprseat`, next to your own Hyprland, which stays
as it is. Building it takes a few minutes. Then:

```sh
sudo systemctl enable --now hyprseatd
sudo hyprseat policy add admin $USER            # you manage the seats
sudo systemctl --global enable hyprseat-provide hyprseat-panel
```

Sign out and pick **Hyprland (Hyprseat)** in SDDM. It is your Hyprland, with your configuration,
on the patched compositor; the stock session stays there as a way back.

The package installs the same files as [an install from source](#what-the-install-does), in the
system's own directories (`/usr`, `/etc`), with the policy (`/etc/hyprseat/policy.conf`) and the
PAM services kept across upgrades. It enables nothing by itself: the three commands above do.
Removing it turns [the login screen](/hyprseat/guides/login-screen/) off first.

## From source

### What it needs

- **A patched compositor**: Hyprland 0.57 and Aquamarine 0.16 with the patch series in
  [`patches/`](https://github.com/hyprseat/hyprseat/tree/main/patches) (also published as the
  `hyprseat/*` branches of the `hyprseat/Hyprland` and `hyprseat/aquamarine` forks). It is built
  for `/opt/hyprseat`, next to your own Hyprland, which stays as it is.
- SDDM and its greeter (`sddm-greeter-qt6`), polkit, systemd-logind, PipeWire.
- A Rust toolchain, and what a Hyprland build needs (on Arch: the build dependencies of the
  `hyprland` package: cmake, ninja, hyprutils, hyprlang, hyprcursor, hyprgraphics,
  hyprwayland-scanner, hyprwire).
- For the interface: Quickshell 0.2 or newer and the Material Symbols font
  (`ttf-material-symbols-variable` on Arch). For a seat's screen while it starts and ends: pango
  and cairo.
- The screens of one seat come from one graphics card. On a laptop with two (Intel and NVIDIA),
  `hyprseat outputs` shows which port is on which.

### Build and install

```sh
git clone https://github.com/hyprseat/hyprseat && cd hyprseat
scripts/build-compositor.sh ~/hyprseat-stage          # Aquamarine and Hyprland, patched (as you, a few minutes)
sudo scripts/dev-install.sh install ~/hyprseat-stage  # into /opt/hyprseat, and the "Hyprland (Hyprseat)" session
sudo scripts/install.sh                               # builds Hyprseat and installs it, with its services
```

Then log out and pick **Hyprland (Hyprseat)** in SDDM. It is your Hyprland, with your
configuration, on the patched compositor. The stock session stays there as a way back.

### What the install does

`install.sh`:

- puts the service, the command line and their helpers in `/opt/hyprseat/bin`, with `hyprseat`
  and `hyprseat-app` linked into `/usr/local/bin`;
- puts the interface in `/etc/xdg/quickshell/hyprseat`;
- enables `hyprseatd.service`, and two user services for everyone, which start with a Hyprland
  session under uwsm: `hyprseat-provide` (lends your screens to the seats) and `hyprseat-panel`
  (the tray icon and the panel). Without uwsm, put `hyprseat-app --background` in your autostart;
- makes two system accounts: `hyprseat-audio` (the sound broker) and `hyprseat-greeter` (the
  seats' login screens);
- makes you the admin of a new policy (`/etc/hyprseat/policy.conf`);
- adds the PAM services `hyprseat` and `hyprseat-login`, the man pages (`man hyprseat`,
  `man hyprseatd`) and shell completions (bash, zsh, fish).

It changes no configuration of yours: not your Hyprland files, not SDDM's own configuration.

## Who can sit at a seat

Whoever sits at a seat signs in with an ordinary account of this computer, added as a seat user:
in the interface, **People**, or

```sh
hyprseat policy add user alice
```

A seat user is never root and never an admin. See [Concepts](/hyprseat/start/concepts/#the-policy).

## Check

```sh
hyprseat doctor
```

says what a seat needs and what is missing, and changes nothing.

## Language

The interface speaks English and Italian: your locale's (`LANG`, `LANGUAGE`), or the one chosen
in its Settings.
