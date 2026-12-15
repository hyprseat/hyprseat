<p align="center"><img src="docs/assets/logo.svg" width="160" alt="Hyprseat logo"></p>

# Hyprseat: dynamic multiseat for Hyprland (alpha)

Hyprseat lends a monitor and USB input devices of your running Hyprland session to other seats, on
the same GPU, without a logout: each seat shows a login screen (SDDM's greeter) and runs an
independent Hyprland desktop for another Linux user. Seats come and go while you keep working, any
number of them at once.

**Alpha.** Tested on one machine (Arch Linux, NVIDIA dGPU, Hyprland 0.57 with the patches below).
Expect rough edges; keep a way back (the built-in keyboard and touchpad are never taken).

## How it works
- **Outputs** are DRM leases from your session (the admin's): a patched Hyprland offers a monitor as
  leasable, `hyprseat provide` (in your session) hands the lease to the daemon.
- **Input** is isolated per seat with udev rules (by USB port and device kind) and handed to the
  seat's compositor as file descriptors; the seat's user never opens a device node.
- **`hyprseatd`** (root) runs each seat's compositor under supervision: a patched Aquamarine takes
  its DRM device and input from the daemon (`AQ_SUPERVISOR_FD`), logins go through PAM, each user
  gets a normal logind session (`/run/user/<uid>`, user bus).
- A seat survives your compositor restarting (it waits headless and gets its output back) and a
  suspend of the computer. Seat users can never suspend, power off or reboot the computer (polkit).

## Requirements
- Hyprland and Aquamarine with the patch series in `patches/` (also as `hyprseat/*` branches of the
  `hyprseat/Hyprland` and `hyprseat/aquamarine` forks), installed under `/opt/hyprseat`.
- SDDM's greeter (`sddm-greeter-qt6`) for login screens, polkit, systemd-logind, a Rust toolchain.

## Install (development)
```sh
cargo build --release -p hyprseatd && make -C agent
sudo scripts/dev-install.sh install     # /opt/hyprseat, PAM services, /etc/hyprseat/policy.conf
```
Add `exec-once = hyprseat provide` to your Hyprland session, and a greeter account (a system user
with no password) to the policy.

## Use
```sh
hyprseat doctor                                    # what is missing, changes nothing
hyprseat devices                                   # USB devices you may lend
hyprctl eval 'hl.monitor({ output = "HDMI-A-1", leasable = true })'
hyprseat start tv --output HDMI-A-1 --device 3-7:1532:0098 --device 3-10:3938:1150
hyprseat assign 3-4:046d:c52b tv                  # one more device, while the seat runs
hyprseat unassign 3-4:046d:c52b                   # and back to you
hyprseat status
hyprseat stop tv
hyprseat policy add user alice                    # who may log in on a seat (admins)
```
On logout a seat goes back to its login screen and keeps its devices. A device of a seat unplugged
and plugged back on the same port stays the seat's; anything else is yours until you assign it.

## Layout
| Path | Content |
|---|---|
| `daemon/` | `hyprseatd`, the `hyprseat` CLI, `hyprseat-session` (PAM), the API |
| `agent/` | the lease agent that runs in your session |
| `patches/` | Hyprland and Aquamarine patch series |
| `docs/` | design (`docs/design/`) and the compositor supervisor protocol |
| `tests/e2e/` | end-to-end tests on VKMS and USB gadgets (`sudo scripts/e2e.sh`; they need throwaway test accounts) |

## License
BSD-3-Clause (`LICENSE`), like Hyprland and Aquamarine; the patches in `patches/` are under their
projects' license.
