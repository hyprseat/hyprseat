# Who owns the screens: the neutral arbiter

Today the admin's desktop (seat0's Hyprland) is DRM master of the GPU and lends screens to the
seats through DRM leases. The kernel ties a lease to its lessor: when that desktop ends (sign
out, crash), every seat's screen goes dark. The seat itself lives on headless and takes a new
lease when a lender comes back (M3), but nobody can see it in between.

The goal is that no one person's session holds the others' screens.

## What the code already has

- Seats run supervised (`AQ_SUPERVISOR_FD`, aquamarine patch 0003). Through that channel,
  hyprseatd hands them their DRM device and their input. A replacement DRM device, or a revoked
  one, is a normal event (patches 0002, 0004).
- The daemon only relays leases today: a lease agent in the lender's session creates the lease
  fd, and the daemon passes it on (`seat.rs`, `give_lease`).

So a lease made by the daemon itself, with `DRM_IOCTL_MODE_CREATE_LEASE` on its own master fd,
reaches a seat with no change to the seat side.

## Option A: a neutral arbiter, every seat equal

A small root process, `hyprseat-drm`, separate from hyprseatd so that it changes rarely and
restarts on its own:

- It is DRM master of each GPU and leases every seat its screens, seat0 included.
- seat0's desktop runs supervised too. Its session entry wraps Hyprland in `hyprseat-session`, or
  the daemon starts it like any seat.
- Lending a screen means revoking one lease and granting two: the desktop's, smaller, and the
  seat's.

Costs, all on the admin's own desktop:

1. **Input through the daemon.** A supervised session takes its input from the supervisor, not
   from libseat. If the arbiter dies, the desktop ends with it: the built-in keyboard then works
   only through the login screen that comes back.
2. **No VT switching.** logind cannot take DRM master from the arbiter, so Ctrl+Alt+F2 shows
   nothing. The arbiter would have to watch the active VT and drop master for a text console.
   That breaks the seats while the console is shown, because fbcon takes every CRTC.
3. **seat0's login screen.** SDDM's greeter needs DRM master: it cannot run while the arbiter
   holds it. Either:
   - SDDM's Wayland greeter runs on the patched Hyprland as a supervised client (`[Wayland]
     CompositorCommand`); or
   - Hyprseat's own login screen replaces SDDM on seat0.
4. **NVIDIA.** A desktop on a lease has only been tested for seats, at 60 Hz. The desktop's own
   modes (VRR, high refresh rates, the internal panel) need a physical test.
5. **Switch-over.** Changing the display manager is a logout and a reboot. Rollback: from a TTY,
   `systemctl disable hyprseat-drm && systemctl enable sddm`, then reboot.

## Option B: the login screen lends too (recommended first)

seat0's login screen becomes a lender like the desktop. SDDM's Wayland greeter runs on the
patched Hyprland, with a config that:

- marks the running seats' screens leasable;
- runs `hyprseat provide` as the greeter account.

The daemon accepts that provider by asking logind, not the policy: the peer's session must be the
greeter of seat0.

The result: after a sign out, the seats get their screens back within seconds, from the login
screen, and keep them until somebody logs in.

- The desktop keeps libseat and VT switching.
- SDDM stays the display manager.
- The change is one SDDM drop-in, `/etc/sddm.conf.d/hyprseat.conf`, removable from a TTY.

Seats still go dark for a moment at each handover, and when the desktop crashes.

## Option B as built (15/12/2026)

- **Policy `lender`.** These accounts may only lend screens: `lender = sddm`. It is editable like
  the other roles, by an admin or root.
- **The daemon.** A lender's `provide` connection goes to a separate list.
  - It gets no audio, no shares and no setups of its own.
  - A seat asks its owner's session first, then a lender (`Daemon::lease`).
  - When a lender connects, every waiting seat is woken. Setups that start when their screens are
    on start then too.
- **`provide`.** It makes the outputs a request names leasable itself
  (`desktop::lend_for_seat`): the login screen cannot know them beforehand. The admin's desktop
  does the same now, so a seat's screen leaves the desktop that comes after it on its own. The
  only screen of a session is never taken.
- **`hyprseat-login-compositor`.** This is SDDM's `CompositorCommand`.
  - It writes a Lua config: the system's XKB layout, every screen at scale 1 (as SDDM's X11
    login screen had), the greeter fullscreen on each screen.
  - It runs `hyprseat provide` in a loop while the compositor lives.
  - Tried on VKMS with the real `sddm-greeter-qt6 --test-mode` and the `silent` theme: one window
    per screen, each fullscreen.
- **Switching.** The app's Settings (This computer: The login screen lends screens), or `sudo
  hyprseat login-screen on|off` (`scripts/install.sh login-screen` calls it). The daemon writes or
  removes the drop-in `/etc/sddm.conf.d/hyprseat.conf` (`DisplayServer=wayland`, the compositor
  command) and adds or removes `lender = sddm`, together. It never touches a drop-in that is not
  its own, and refuses `on` where the display manager's link
  (`/etc/systemd/system/display-manager.service`) is not to SDDM: nothing else reads the drop-in.
  Where another one came while it was on, `hello` says so (`login_screen_problem`), and with it
  `hyprseat login-screen`, `doctor` and the app.
  SDDM reads its configuration as it starts and at each new login screen, but chooses X11 or
  Wayland before it does (`Seat.cpp`, 0.21). A drop-in that comes or goes counts once SDDM or the
  computer restarts; with a sign-out alone, from the second one.
- **E2E.** `test_the_login_screen_lends_while_nobody_is_signed_in`: the login screen lends, the
  admin signs in and the seat passes to the desktop, they sign out and it passes back to the
  login screen. The seat's compositor is the same process throughout.

## Plan

1. **Option B**, on VKMS first: a greeter-class session as lender in the E2E. Then the drop-in,
   installed but enabled only during a physical test on the real machine (it takes effect at the next
   logout).
2. **Option A** after some days of daily use, if the handover blinks are a problem in practice.
   It needs its own physical batch: input, VT switching, NVIDIA modes on the internal panel.
