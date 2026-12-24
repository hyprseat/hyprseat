# Changes

## Unreleased

**The interface**
- The scales of a screen follow the language chosen for the app: in English 1.25, whatever the
  computer's language.
- The main seat's row names all its kinds of devices, without cutting the last.
- A screen reader reads all there is on a page: titles, states, what the rows say. Before, it was
  told the buttons and little else.
- The panel and the icon cost next to nothing while nobody looks at them. Before, they started a
  dozen programs every two seconds to ask who was signed in; now the system tells them.

**For contributors**
- `tests/e2e/vm/run.sh` runs the end-to-end tests and the interface's in a clean Arch Linux virtual
  machine: no test accounts or kernel modules on your computer. GitHub runs them so at each change.

## 1.0.0-beta.1 — 2026-12-23

**A restart keeps the seats**
- Restarting the service (`sudo systemctl restart hyprseatd`, as an upgrade asks) no longer ends
  the seats: whoever works at one keeps their desktop, screens, keyboard and mouse, or their login
  screen, and the new service takes the seat over. A crash keeps them too: systemd starts the
  service again. `systemctl stop`, an uninstall and turning the computer off still end every seat
  first. Sound has a short gap, sticks are mounted again, shares end. The upgrade to this version
  still ends them, once: the old service cannot hand them over.
- memory.json and setups.json say which layout they are in. One written by a newer Hyprseat is left
  as it is after a downgrade, not written over.

**Privacy between seats**
- Who is not an admin sees, of the seats that are not theirs, only the name, the number and colour,
  and whether someone is in: not who, nor their screens and devices. The service leaves it out of
  what it answers (`status`, `outputs`, `devices`), not only the interface: `hyprseat status` says
  "free" or "in use", the Seats page "Free" or "In use", and such a seat does not open.
- The setups say who sits where: they are the admins'. The Setups page is theirs, and
  `hyprseat setups` tells anyone else so.
- The People page and the search no longer tell a seat user where the others are, and
  `hyprseat show` on another seat's screen no longer names that seat.
- Linux itself still tells any local account who is signed in where (`loginctl`, `who`): Hyprseat
  hides what it tells.

**What a seat user may do to the computer**
- Seat users can no longer change the computer for everyone: its network, disks, software and
  firmware, power profile, clock and smart cards ask for an admin's password; switching the
  computer's consoles, taking its power key and choosing the next boot are refused, like suspending
  it. An admin gives one back with a rule of their own before Hyprseat's (`49-local.rules`).
- Seat users can no longer reach Bluetooth, where anyone could pair, connect or forget the
  computer's devices: Hyprseat writes a bus policy for them beside its polkit rule, and removing
  Hyprseat removes it. Pairing stays the admins'.
- Garbled or oversized requests to the service are refused as such, with tests that feed it
  thousands. CI checks the dependencies with cargo-deny: known vulnerabilities, licences, sources.

**Bluetooth keyboards and mice**
- Bluetooth keyboards and mice, paired from your desktop, can go to a seat: `bt:<address>` wherever
  a device goes (`start --device`, `assign`, `unassign`, `identify`, the app). `hyprseat devices`
  lists them while they are connected, with their battery; they stay the seat's when they connect
  again. Moving one keeps the connection: its driver takes it again, so what had it open stops
  receiving from it. Your desktop's last keyboard or mouse stays here, Bluetooth too.
- `hyprseat report` writes what to attach to a bug report: versions, `doctor`, graphics cards, the
  USB tree and Bluetooth devices, counts of seats and setups, the service's last log lines. Account
  names, home folders, the computer's name and hardware addresses are replaced; serial numbers are
  never read.

**The interface**
- The Seats page opens on the room: the computer's screens drawn where the desktop has them, each
  seat's in its colour with its number, name and who sits there. A free screen is dashed, a seat
  waiting for its screen dashed in amber; picking a screen lights it.
- Under the room, one calm row per seat: who sits there, the devices in words, the state in grey.
  Only a seat waiting for its screen, stopping or not responding gets a coloured label. Past eight
  seats the list comes first, under a strip of the room.
- Someone at a seat sees their own seat in full and, of the others, the number, colour, name and
  whether it is free; their sidebar has their seat and their drives, and so does the search.
- The quick panel: sentence-case headings, the setup as a segmented choice, a ⋯ menu per seat, Lend
  and Take back alike, the login screen named once, by its switch, and New seat… as a quiet button.
- The sidebar counts only System's problems. DESIGN.md says how the interface is drawn: the button
  looks, corners, type, spacing, seat colours, and colour only for exceptions.
- On the Devices page, tick several devices and move them, give them back to the main seat or share
  them from one bar, with one Undo. The Share dialog takes several devices: a seat where they differ
  keeps what each has.
- Buttons come in four looks: main, tonal, quiet and destructive. A disabled one keeps its text
  readable on a dashed outline, instead of fading to a third of its contrast.
- The new seat's steps show each step's whole name, and the keyboard step's pulse stays in its card.
- Notices and the "service not responding" banner no longer hide a page's last row: the page
  scrolls past them.
- Drives are called drives everywhere. The seat page wraps long lines instead of cutting them, and
  its keyboard button says "Keyboard layout…".

**API v1**
- The service's API only grows from here: ops and fields are added, never removed or changed. What
  the service sends is read leniently (a client ignores a field it does not know), what it is asked
  strictly; the service's reference page says so.

**Releases and upgrades**
- A pacman hook warns when an upgrade, such as a forced one, leaves Hyprseat's Hyprland unable to
  start, and names the missing library, before the next boot finds the seats and the login screen
  without it.
- The -git package's version follows beta and release-candidate tags (`1.0.0beta.1.r0.g…`).
- `scripts/release.sh <version>`: a release in one command, from the version bump to the AUR
  packages; `--dry-run` shows every step and what it would change, and does none.

## 0.3.3-alpha — 2026-12-23

- The two packages of 0.3.2-alpha could not be installed together: the desktop session's new
  starter had the name of the seats' session helper (`hyprseat-session`). It is now
  `hyprseat-start-hyprland`, and a test fails when the two packages install the same program.

## 0.3.2-alpha — 2026-12-23

Its packages conflict with each other: use 0.3.3-alpha.

**Ready for a desktop PC**
- Your desktop keeps its last keyboard and mouse, as it keeps its last screen: no seat can take
  them, so a PC with no built-in keyboard never locks you out. The Devices page marks them "Stays
  here", the new seat's keyboard step says why.
- The troubleshooting page said `allow-port` lets a port the firmware calls fixed: it lets one the
  firmware says nothing about, common on desktop PCs; a fixed one takes a hub.

**Surviving a system upgrade**
- `hyprseat-compositor` (and `-git`) depends on the libraries it links by soname
  (`libdisplay-info.so=4-64`), so pacman refuses an upgrade that would take one away instead of leaving Hyprseat's Hyprland
  unable to start. That happened with libdisplay-info 0.4: the login screen did not come up.
- The login screen falls back to the system's Hyprland, else SDDM's weston, when Hyprseat's cannot
  start: a login screen that lends no screens rather than none.
- `hyprseat doctor` names the library Hyprseat's Hyprland misses.
- The **Hyprland (Hyprseat)** session starts the system's Hyprland, with your configuration, when
  Hyprseat's cannot start: your desktop, lending nothing, instead of a session that ends at once.
- Removing the packages also removes the polkit rule hyprseatd wrote from its policy.

**A desktop for someone without their own**
- Whoever signs in at a seat without a Hyprland configuration gets Hyprseat's desktop, barebone:
  Super+Space the apps (a launcher of the interface's, open at sign-in), Super+Enter a terminal
  (Settings → Terminal, `hyprseat settings terminal`; else the first installed), Super+B their
  browser, the usual window and workspace keys, Super+Shift+E to sign out. Hyprland's example
  configuration (kitty, dolphin, hyprlauncher) is no longer written in their home.
- The login screen and that desktop type with the computer's keyboard layout (localectl), not
  always US: a password is typed as on the console.
- Super+L locks it (with hyprlock).

**Small things that were missing**
- Encrypted sticks (LUKS): locked in Drives, **Unlock…** (or `hyprseat unlock`) asks the
  passphrase and it opens as any stick; it locks again when ejected, when the seat stops, when it
  moves or goes. The passphrase reaches cryptsetup on its standard input only.
- **Format…** (or `hyprseat format`): a seat's user erases their stick and makes exFAT, FAT32 or
  ext4 on it, named; refused while something is open there.
- **Show** on a free screen: the service lights it a moment with its name (drawn straight on it,
  through a lease from the desktop, as nobody), so that you know which one is the projector
  before giving it to a seat. A seat that takes it meanwhile ends the show.
- A seat's keyboard layout: `hyprseat keyboard <seat> <layout> [<variant>]`, or **Keyboard…** under
  its devices, for a guest with another keyboard. It holds at its login screen and in Hyprseat's
  desktop, at once; a user's own Hyprland configuration keeps its own.
- `hyprseat doctor` says what an upgrade left running an older version (the service, the
  interface, your desktop's Hyprland) and how to restart it; a rebuild that changed nothing in a
  program is not counted.
- The shell completions (bash, zsh, fish) know `notices`, `settings`, `colour` and `layout`; a test
  now fails when a command is missing from them or from the man page.

**A seat's layout at its login screen**
- A seat's kept layout (scale, rotation, place, mode) is put at its login screen too, not only once
  someone signs in: a rotated or scaled screen shows the login screen the way it will show the
  desktop.

**A monitor's sound on the integrated graphics' ports**
- A seat's screen on a laptop's integrated graphics (an Intel USB-C port) now brings its sound to
  the seat, as one on the NVIDIA card's ports did. That sound card is also the laptop's speakers
  and microphone, so it stays the desktop's: the audio broker plays on that screen's output alone,
  and only while the seat's user hears it.

## 0.3.1-alpha — 2026-12-17

**Where a seat's screens go**
- `hyprseat layout`, and **Layout…** on a seat's page: drag a seat's screens where they are on the
  desk, and pick each one's scale, rotation, resolution and refresh rate. Kept by seat; applied in
  the desktop of whoever signs in there, again when a screen is plugged in and when their Hyprland
  configuration is reloaded. Admins and the seat's own user may change it.
- A screen the user's own Hyprland configuration places stays theirs, shown locked. Hyprland
  patch 0009 adds `hyprctl monitorrules`: the monitor rules, whether the configuration said each,
  and the monitors each matches.

**A screen taken back goes where it was**
- When a screen is lent, the desktop's other screens that Hyprland places itself move up into its
  place. Taken back, they go back where they were, and it comes back where it was; only if
  something else is there now does Hyprland place it. Before, it came back on top of another
  screen (Hyprland's overlap warning), or in another order.
- Taking back a screen no longer pushes the screens Hyprland places itself after it (a laptop panel
  ended right of every other screen), and the screens Hyprseat moves keep everything their own
  rule says: bit depth, colours, VRR, not only mode, position, scale and turn. Hyprland patch 0010
  adds `inherit = true` to `hl.monitor`: a rule given at runtime starts as the one the screen has.
  Seats' layouts use it too.
- Lending or taking back a screen no longer slides the desktop's other screens (and their windows)
  to new places and back: they stay where they are.
- A screen lent after another took that one's workspaces with it: taken back, it pulled them off
  the first one, which came back on a new empty workspace. Each screen now takes back only its own.

**Seats on two graphics cards**
- A seat's screens can be on different graphics cards: on a hybrid laptop, one on Intel's ports and
  one on NVIDIA's. The desktop lends each card's screens in a lease of that card; the seat's
  compositor drives them all, one card drawing and the others showing its picture through a copy.
  A card's screens can go back to the desktop and come again while the others stay.
- Aquamarine patch 0012: a supervised session drives several cards (`DRM_DEVICE` names a card's
  slot; `HELLO` says the compositor can). The lease agent holds a lease per card, and its messages
  name the card. `start` no longer refuses screens on different cards, nor the app.

## 0.3.0-alpha — 2026-12-17

**A new interface** (Quickshell, in the colours of your desktop), in place of the GTK app
- A window: seats, screens, devices, drives, setups, people, the system, settings; a quick panel by
  your bar (attached to Caelestia's), opened from the tray icon or Super+Alt+P; the service's
  notices as the desktop's notifications; a first start that walks through what is needed.
- A seat's screens show its number, name and colour while it starts, at its login screen and as it
  ends, instead of black; a seat whose compositor hangs says "Not responding".
- Its shortcuts and window rules are added to Hyprland while it runs, never written into a
  configuration; `hyprseat pieces` prints them for those who want them in theirs.
- `hyprseat doctor` also checks Hyprland's integration and the panel's start.
- `hyprseat-app` now opens the interface (`--page`, `--seat`, `--panel`, `--background`) and is its
  bridge to the service; it needs Quickshell, no more GTK or libadwaita.

**Sturdier** (M8)
- A seat starts in about 1.4 s and stops in 1.5 s: the ports it takes are replugged together.
- Back from a suspend, every seat restores its screens by itself, once your desktop has the
  graphics card again; screens the console moved to other outputs during the suspend are sorted
  out first.
- A screen the kernel keeps refusing (a console switch, a suspend) no longer makes a compositor
  retry at full speed: the retries are spaced out up to a second, and nothing is drawn meanwhile.
- `start` refuses screens on two graphics cards with a clear message; the app does not offer them.
- The service creates `/run/udev/rules.d` itself (it failed on a fresh boot without it).

**Documentation and packages**
- A guide, in English and Italian: https://hyprseat.github.io/hyprseat/. The app's Guide opens
  it, in its language.
- Packages for Arch Linux (AUR): `hyprseat` from the releases and `hyprseat-git` from main, each
  with its patched compositor (`hyprseat-compositor`, in `/opt/hyprseat`).
- A daily check of Hyprland's and Aquamarine's releases: whether the patches still apply and
  build, in an issue labelled `upstream`.

**Fixed**
- After a resume from suspend the laptop panel could stay black (input and the lock screen still
  working) until logging out: when the driver refuses to restore a screen, the compositor now turns
  it off and lights it again. Logging out of that state no longer crashes the compositor.

## 0.2.0-alpha — 2026-12-16

**Devices of every kind, given or shared**
- A seat takes a device, a whole hub, or a port (whatever is plugged in there, now and later);
  `assign` moves one to a running seat, even in use.
- `share` gives a device to several seats at once, the admin's own desktop too (`seat0`): sound
  cards and microphones in each one's audio, webcams, security keys, USB sticks (read-only for
  some, with `:ro`).
- USB sticks are mounted for their seat's users in `/run/media/<user>`; `eject`, `mount`, `media`.
- A system sound broker (PipeWire as `hyprseat-audio`): each seat hears only what is its own; a
  monitor's HDMI sound follows its seat, or goes where `audio` sends it.
- A seat may have several monitors: it runs on those plugged in and takes the others as they come.

**The app**
- `hyprseat-app`: seats, devices (picked by using them), drives, sound, people, the system, saved
  setups; English and Italian.
- The seat user's panel: their sticks, Eject, Lock, Sign out; it shows itself when a stick comes
  in. A tray icon (StatusNotifierItem) opens it, the app and its settings.
- Settings: language, size (90% to 200%), colours, the tray icon; for admins, the login screen.
- Setups: what runs, saved to come back to, by hand, with your session, or when their screens are
  on.
- `identify` (a device named by using it), `show` (a seat's name on its screens), `watch`.

**The screens' owner**
- The login screen lends screens: SDDM's login screen can run on Hyprseat's compositor, so that
  seats keep their screens while nobody is signed in (`hyprseat login-screen on`, or Settings).

**Installing**
- `scripts/build-compositor.sh` builds the patched Aquamarine and Hyprland; `scripts/install.sh`
  installs Hyprseat with its services, accounts (`hyprseat-audio`, `hyprseat-greeter`), launcher
  entries, a man page and shell completions.

**Other**
- The service's refusals reach the app in its language.
- `hyprseat help`, `--version`.
- A thread of the service that panics restarts the whole service, which recovers from the real
  state.

## 0.1.0-alpha — 2026-12-15

First public alpha.
- A monitor of your running Hyprland desktop lent to a seat (a DRM lease, through a small
  Hyprland patch), on the same GPU, without logout; given back where it was.
- Seats run their own compositor under supervision (an Aquamarine patch): they survive losing the
  lease and get the screen back.
- Login screens on seats (SDDM's greeter), login and logout through PAM, each user in a logind
  session of their own.
- Input isolated per seat by USB port and device, restored without unplugging.
- Seat users cannot suspend or power off the computer; suspend and resume with seats running.
- The `hyprseat` command line: `start`, `stop`, `status`, `devices`, `lend`, `reclaim`, `recover`,
  `doctor`, `policy`.
