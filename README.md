<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img src="docs/assets/logo-light.svg" width="120" alt="Hyprseat">
  </picture>
</p>

<h1 align="center">Hyprseat</h1>

<p align="center">
  <b>One computer, more users simultaneously, all running on bare metal.</b><br>
  Dynamic multiseat for Hyprland.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/status-beta-f0b35c?style=flat-square" alt="Status: beta">
  <img src="https://img.shields.io/badge/Hyprland-0.57-8ab4ff?style=flat-square" alt="Hyprland 0.57">
  <img src="https://img.shields.io/badge/written%20in-Rust-c6c9ce?style=flat-square" alt="Written in Rust">
  <img src="https://img.shields.io/badge/license-BSD--3--Clause-7fd1a6?style=flat-square" alt="License: BSD-3-Clause">
</p>

<p align="center">
  <a href="https://hyprseat.github.io/hyprseat/"><b>Documentation</b></a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#status">Status</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#roadmap">Roadmap</a>
</p>

---

Hyprseat turns the monitors and USB devices of a running Hyprland desktop into **seats**: each one
a login screen, then a full Hyprland desktop of another Linux user, on the same GPU, at full speed.
No virtual machines, no streaming, no logout: you keep working while seats come and go, as many as
you have screens for.

> [!WARNING]
> **Beta.** Everything 1.0 will have is in. Tested on one machine (Arch Linux, NVIDIA dGPU,
> Hyprland 0.57 with the patches in `patches/`). Expect rough edges and keep a way back: the
> built-in keyboard and touchpad are never taken.

<p align="center">
  <img src="site/src/assets/shots/en/seats.webp" width="860" alt="Hyprseat's Seats page: five seats in one room, each screen in its seat's colour, two screens free">
</p>

## Features

**Seats**
- A seat is one or more monitors and some USB devices. It shows SDDM's login screen; on logout it
  goes back to it and keeps its devices.
- Several at once, each user in a normal logind session of their own (`/run/user/<uid>`, user bus).
- A seat with several monitors runs on those plugged in and takes the others as they come.
- Seats outlive your compositor: they wait without a picture and get their screens back.
- Seats outlive the service too: restarting it for an upgrade, or a crash, leaves them running.

**Devices**
- Give a seat a device, a whole hub, or a port (whatever gets plugged in there), and move it to
  another seat while it is in use.
- Share a device with the seats you choose: a headset, a webcam, a USB stick, read-only for some.
- A device unplugged and plugged back on the same port stays with its seat.
- Bluetooth keyboards and mice, paired from your desktop, go to a seat by their address, even before
  you turn them on.

**Sound and storage**
- A monitor's HDMI audio follows the seat that holds it, or goes wherever you send it.
- USB sticks are mounted for the seat's user only, in `/run/media/<user>`; a shared stick gets one
  door per user, the files shown as each one's own.

**Safety**
- Seat users are never root and get no extra groups; they never open a device node themselves.
- Seat users can't suspend, power off or reboot the computer, nor change its network, disks,
  software or Bluetooth for everyone (polkit and a bus policy).
- A seat's programs can't read what the other screens show: the kernel refuses it (through its BPF
  security module, which Arch's kernels have).
- Seat users see the other seats only as free or in use: not who is there, nor with what.
- Built-in keyboards and touchpads, power buttons and internal devices are never taken.
- `hyprseat recover` gives back whatever no seat holds.

## How it works

```mermaid
flowchart LR
    A["Your Hyprland session<br/>hyprseat provide"] -- "DRM lease" --> D(["hyprseatd"])
    U["USB ports and devices"] -- "udev rules" --> D
    D --> S1["seat <b>tv</b> · alice<br/>HDMI-A-1, keyboard, controller"]
    D --> S2["seat <b>desk</b> · login screen<br/>DP-2 + DP-3, port 3-9"]
```

- **Screens** are DRM leases from your own session. A patched Hyprland offers a monitor as
  *leasable*, and `hyprseat provide` (running in your session) hands its lease to the daemon.
- **Input** is isolated per seat with udev rules, by USB port and device kind. It reaches the
  seat's compositor as file descriptors.
- **`hyprseatd`** (root) runs each seat's compositor under supervision. A patched Aquamarine takes
  its DRM device and input from the daemon (`AQ_SUPERVISOR_FD`), logins go through PAM, and sound
  goes through a system PipeWire that gives each seat only what is its own.
- Design notes are in [`docs/design/`](docs/design/); the whole guide is at
  **[hyprseat.github.io/hyprseat](https://hyprseat.github.io/hyprseat/)**.

## Status

| | On hardware | Automated tests |
|---|:---:|:---:|
| A monitor lent to a seat on the same NVIDIA GPU, without logout | ✅ | ✅ |
| Login screen, login and logout with a real keyboard | ✅ | ✅ |
| Input isolated per seat, by device or by port | ✅ | ✅ |
| A seat is kept from the other screens' pictures | | ✅ |
| What is typed at a seat stays out of the computer's text console (emulated keyboards) | | ✅ |
| A seat survives losing its lease agent | ✅ | ✅ |
| A seat survives your compositor crashing | | ✅ |
| Suspend and resume with a seat running; seat users can't suspend | ✅ | ✅ |
| Devices given by port, or moved to a running seat (stick, controller, headset) | ✅ | ✅ |
| HDMI audio of a seat's monitor, and of free monitors to you | ✅ | ✅ |
| USB sticks for a seat, and shared read-only with you | ✅ | ✅ |
| Several seats at once | ✅ | ✅ |
| Seats with several monitors | ✅ | ✅ |
| Seats on two graphics cards (a monitor on each) | ✅ | ✅ |
| A seat's screen layout: position, scale, rotation, mode | ✅ | ✅ |
| Sound devices and webcams shared between seats | | ✅ |
| HDMI audio sent to another seat | | ✅ |
| Hubs given to a seat | | unit tests |
| The app, the seat user's panel, saved setups | | ✅ |
| The login screen lending the seats their screens; seats that start at boot | ✅ | ✅ |
| Encrypted sticks unlocked at a seat; formatting a stick | | ✅ |
| A desktop for someone without their own (launcher, terminal, browser) | | ✅ |
| Your desktop keeps its last screen (and, unit-tested, its last keyboard and mouse) | | ✅ |
| Seats outlive a restart or a crash of the service | | ✅ |
| Bluetooth keyboards and mice given to a seat (emulated ones) | | ✅ |
| Seat users see the other seats only as free or in use, and are kept off BlueZ | | ✅ |
| Tray icon, settings (language, size, colours) | ✅ | ✅ |

*Automated tests* run the real kernel DRM on a virtual device (VKMS) and real USB through emulated
gadgets (`dummy_hcd`). They don't exercise the NVIDIA driver.

## Install

On Arch Linux, from the AUR: `hyprseat` (releases) or `hyprseat-git` (main), each with its
patched compositor; then `sudo systemctl enable --now hyprseatd`, `sudo hyprseat policy add admin
$USER`, `sudo systemctl --global enable hyprseat-provide hyprseat-panel`, and sign in to
**Hyprland (Hyprseat)**. The [guide](https://hyprseat.github.io/hyprseat/start/install/) says
more. PKGBUILDs: [`packaging/arch/`](packaging/arch/).

From source, you need:
- Hyprland 0.57 and Aquamarine 0.16 with the patch series in `patches/` (also the `hyprseat/*`
  branches of the `hyprseat/Hyprland` and `hyprseat/aquamarine` forks), built for `/opt/hyprseat`
  next to your own Hyprland, which stays as it is;
- SDDM and its greeter (`sddm-greeter-qt6`), uwsm (the **Hyprland (Hyprseat)** session starts through
  it), polkit, systemd-logind, PipeWire with `pipewire-pulse` (the seats' sound), libbpf 1.4 or
  newer, a Rust toolchain and clang; a kernel with BPF's security module (`bpf` in
  `/sys/kernel/security/lsm`), which keeps each seat from the other screens' pictures;
- for the interface, Quickshell 0.2 or newer, the Material Symbols font
  (`ttf-material-symbols-variable`) and `notify-send` (libnotify); for a seat's screen while it starts
  and ends, pango and cairo.

```sh
scripts/build-compositor.sh ~/hyprseat-stage      # Aquamarine and Hyprland, patched (as you, a few minutes)
sudo scripts/dev-install.sh install ~/hyprseat-stage  # into /opt/hyprseat, and the "Hyprland (Hyprseat)" session
sudo scripts/install.sh                           # builds Hyprseat and installs it there, with its services
```

Then log out and pick **Hyprland (Hyprseat)** in SDDM: it is your Hyprland, with your
configuration, on the patched compositor; the stock session stays there as a way back.

`install.sh` puts the daemon, the CLI and their helpers in `/opt/hyprseat/bin` (with `hyprseat`
and `hyprseat-app` in `/usr/local/bin`), the interface in `/etc/xdg/quickshell/hyprseat`, enables
`hyprseatd.service`, and the user services that lend your screens and start the interface with
your session (Hyprland under uwsm). It makes two system accounts, `hyprseat-audio` (the
sound broker) and `hyprseat-greeter` (the seats' login screens), makes you the admin of a new
policy, and adds a man page (`man hyprseat`) and shell completions. It changes no configuration of
yours. The guide says how to
[update it](https://hyprseat.github.io/hyprseat/start/install/#updating-from-source).
`sudo scripts/install.sh uninstall` takes it away again, and `sudo scripts/dev-install.sh
uninstall` the compositor too; the policy (`/etc/hyprseat`) stays.

Whoever sits at a seat signs in with an ordinary account of this computer, added as a seat user:
People in the interface, or `hyprseat policy add user <name>`.

The interface speaks English and Italian: your locale's (`LANG`, `LANGUAGE`), or the one chosen in
its Settings. Its words are in `gui/po/`: `scripts/po-update.sh` collects new ones for translators.

## Quick start

```sh
hyprseat doctor                     # 1. what is missing (changes nothing)
hyprseat policy add user alice      # 2. an account that may sit at a seat (not an admin's)
hyprseat devices                    # 3. the USB devices and ports you can give away
hyprseat lend HDMI-A-1              # 4. take a monitor off your desktop, for the seats
hyprseat start tv --output HDMI-A-1 --device 3-7:1532:0098 --device 3-10   # 5. a seat
hyprseat status
```

The TV now shows a login screen, driven by the mouse on `3-7` and whatever is plugged into port
`3-10`: `alice` signs in there. `hyprseat stop tv` gives the devices back; the TV stays free for the
next seat.

The interface does the same with a few clicks: `hyprseat-app` opens its window, then New seat (you
pick the keyboard and the mouse by using them). It is a Quickshell configuration (`qs -c
hyprseat`), in the colours of your desktop: a window, a quick panel by your bar, the notices, and
an icon in the bar's tray where it has one (a StatusNotifierItem: Waybar, Caelestia, KDE…), whose
click opens the panel. An admin's has the setups, the seats, the screens to lend, the login screen's
switch and New seat; whoever sits at a seat gets their own, started by the daemon in their desktop:
their sticks to open and eject, the volume, the seat's devices, what is shared with them, Lock and
Sign out. On your desktop, the user services `hyprseat-provide` and `hyprseat-panel` (in
`packaging/systemd/user`) start with the session under uwsm. Its shortcuts (Super+Alt+P the panel,
Super+Alt+H the window) and window rules are added to Hyprland while it runs, never written into
your configuration: `hyprseat pieces` prints them.

Its colours come from the first it finds of Caelestia's scheme, matugen, wallust or pywal, your
GTK accent and Hyprland's border colour. For matugen, add its template to
`~/.config/matugen/config.toml`:

```toml
[templates.hyprseat]
input_path = "/opt/hyprseat/share/hyprseat/matugen/hyprseat.json"
output_path = "~/.local/state/hyprseat/matugen.json"
```

The app's Settings are each person's own (`~/.config/hyprseat/app.json`): colours, language, size
(the text, icons and controls together: 90%, 100% or 115%), what the panel shows and where it opens.
Two things are set only in that file: another size, up to 200%, and no tray icon
([the keys](https://hyprseat.github.io/hyprseat/reference/settings/)).
Admins also find this computer's there: **the login screen lends screens** puts
SDDM's login screen on Hyprseat's compositor, so that the seats keep their screens while nobody is
signed in (`docs/design/arbiter.md`); the same as `sudo hyprseat login-screen on|off`. It takes effect
once SDDM or the computer restarts, or from the second sign-out.

## Commands

| | |
|---|---|
| `start <seat> --output <o>... --device <claim>... [--user <u>]` | a seat; without `--user` it shows the login screen |
| `stop <seat>` · `status` | end a seat · list seats |
| `devices` · `outputs` | USB devices, hubs and ports, Bluetooth keyboards and mice · screens; and who holds them |
| `identify` | press a key or move a mouse: it names that device |
| `show <output>` | the name of its seat on that screen, for a few seconds |
| `lend <output>` · `reclaim <output>` | take a screen off your desktop for the seats · put it back where it was |
| `lock` · `sign-out` | at a seat: lock your screen (hyprlock, or logind) · end your desktop, back to the login screen |
| `assign <claim> <seat>` · `unassign <claim>` | move a device now, even in use · give it back to you |
| `share <claim> <seat>[:ro]...` · `unshare <claim>` | share with the seats named (`seat0`: you) · end the share |
| `media` · `eject [--force] <claim>\|<path>` · `mount <claim>` | mounted sticks · close your side of one · open it again |
| `audio [<output> <seat>\|seat0\|follow]` | where each monitor's sound goes, and send it elsewhere |
| `setups` · `setup save\|apply\|delete <name>` | what runs, saved to come back to, by hand or by itself |
| `watch` | a line each time something changes |
| `policy [add\|remove <role> <name>]` | admins, seat users, the greeter account, the lender |
| `login-screen [on\|off]` | this computer's login screen lending the seats their screens |
| `provide` | lend your session's screens to the seats (the user service runs it) |
| `recover` · `doctor` | give back what no seat holds · check the system |
| `report [<file>]` | what to attach to a bug report, without names, home folders or addresses |
| `help [<command>]` | the commands; `man hyprseat` says more |

A *claim* is `<port>:<vendor>:<product>` for one device (a hub with everything on it), or `<port>`
for whatever is plugged in there.

## Roadmap

- [x] **M1–M3**: leases, supervised compositors, input isolation, login screens, the CLI alpha.
- [x] **M4**: every kind of device, exclusive or shared; a system audio broker; storage. Some
  hardware tests are still to do (a shared headset and webcam, hubs, a seat with two monitors).
- [x] **M5**: the app, the seat user's panel, saved setups, a tray icon and settings; the login
  screen lending the seats their screens while nobody is signed in.
- [x] **M6**: a design of the new interface, approved before it is built.
- [x] **M7**: the interface rebuilt with Quickshell: a "riced" look in the colours of your desktop
  (Caelestia, matugen, wallust/pywal, GTK), a quick panel that opens from the tray, a transition
  screen instead of black on a seat's screen; Hyprseat's keybindings and window rules applied at
  run time, never written into anyone's config.
- [x] **M8**: robustness: resume from suspend, locking and VT switches, a crash of the desktop
  lending the screens; faster handovers.
- [x] **M9**: [a documentation site](https://hyprseat.github.io/hyprseat/), in English and Italian.
- [x] **M10**: packages (AUR); a daily check that the patches still apply and build on
  Hyprland's and Aquamarine's new releases. More hardware (other GPUs, desktops) comes with use.
- [x] **M11**: a seat with screens on two graphics cards (a hybrid laptop's ports are split
  between them): a lease of each, one card drawing for the other.
- [x] **M12**: a seat's screen layout (position, scale, rotation, mode), kept for that seat.
- [x] **Toward 1.0**: the room view; seats private to each other; a restart of the service that
  keeps the seats; Bluetooth keyboards and mice; seat users kept from changing the computer for
  everyone; `hyprseat report`; API v1 frozen; a release in one command.
- [ ] **1.0**: the end-to-end tests in CI, the beta in daily use; then tests on more hardware.

## Repository

| Path | Content |
|---|---|
| `daemon/` | `hyprseatd`, the `hyprseat` CLI, `hyprseat-session` (PAM), the API |
| `agent/` | the lease agent that runs in your session |
| `overlay/` | `hyprseat-overlay`: a seat's card on its screens, and its screen while it starts and ends |
| `quickshell/hyprseat/` | the interface (Quickshell): window, panel, notices, a seat's goodbye |
| `gui/` | `hyprseat-app`: the interface's bridge to the daemon, its tray icon, the way to open it; the translations |
| `patches/` | Hyprland and Aquamarine patch series |
| `packaging/` | services, launcher entries, icon, man pages, completions, the audio broker's configuration, system accounts |
| `scripts/` | building the compositor, installing, the E2E tests, translations |
| `docs/` | design notes and the compositor supervisor protocol |
| `site/` | the documentation site (Astro Starlight, English and Italian): `npm ci && npm run dev` |
| `tests/e2e/` | end-to-end tests on VKMS and USB gadgets, in a throwaway VM (`tests/e2e/vm/run.sh`) or here (`sudo scripts/e2e.sh`; they need throwaway test accounts) |
| `tests/ui/` | the interface against a stand-in service, in a nested Hyprland: used with a mouse and a keyboard, screenshots; the tray icon |

Contributing: [`CONTRIBUTING.md`](CONTRIBUTING.md). Security issues: [`SECURITY.md`](SECURITY.md).
Changes by release: [`CHANGELOG.md`](CHANGELOG.md).

## License

BSD-3-Clause ([`LICENSE`](LICENSE)), like Hyprland and Aquamarine. The patches in `patches/` are
under their projects' licenses.
