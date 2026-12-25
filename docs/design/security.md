# Security: what a seat user can do beyond their seat

A review of December 2026, on the Arch Linux desktop Hyprseat is made on (polkit, systemd-logind,
dbus-broker, BlueZ, NetworkManager, udisks2, tuned, colord, pcsc-lite). What a seat user can do to
the computer and to the other seats, what Hyprseat does about it, and what it leaves to the system.

A **seat user** is a policy `user` signed in at a seat: a logind session on `seat-hyprseat-<seat>`,
opened by hyprseat-session for hyprseatd. The greeter account of the seats' login screens counts
as one. Admins are the policy's `admin`s; polkit's own admins (`wheel`, root) are whoever polkit's
`addAdminRule` names.

## Findings, most severe first

| # | What a seat user could do | Why | Now |
|---|---|---|---|
| 9 | See, copy and draw over what every other screen of the graphics card shows, the main desktop's and the other seats'; go on after signing out, for as long as a program of theirs runs; with NVIDIA's driver, turn every screen off | Their compositor drives its screens through a DRM lease, and they can load code into it (a plugin). To the kernel who holds a lease is a master of the card: a lease keeps them to their own connectors, CRTCs and planes, but framebuffers are nobody's (`GETFB2`, `SETCRTC` by number), and NVIDIA's own requests ask only for a master | Refused, and a desktop that shows another's picture is ended (the guard) |
| 1 | Turn the computer's network or Wi-Fi off, change or open connections (a VPN for everyone), share Wi-Fi as a hotspot; switch the computer's power profile or charge limit; start a system update (sysupdate); reach any smart card reader (pcscd serves them all, whatever seat they are on); change colour profiles; leave services running after their seat stops (linger) | Signed in at the computer's own screen, they are at `seat0`: their session is active and local, as the admin's, and polkit's `allow_active = yes` grants it all (111 actions here). From a seat only the last one: see below | Need an admin (polkit rule) |
| 2 | Switch the consoles of the computer's own seat (`chvt`: the admin's screen goes to a text console), take the power key, suspend key or lid from the admin (`inhibit-handle-*`), choose what the next boot starts (`set-reboot-*`: firmware setup, another boot entry) | As 1 | Never (polkit rule) |
| 3 | Pair, connect, disconnect and forget the computer's Bluetooth devices (the admin's keyboard, headphones), power the adapter off or make it discoverable, register agents and profiles, and watch every device's name and connections | bluetoothd asks polkit nothing; BlueZ's bus policy lets every account call it (`<policy context="default"><allow send_destination="org.bluez"/>`) | Denied (bus policy) |
| 4 | Type into the computer's own text console, switch its consoles with Alt+F*n*, or reboot it with Ctrl+Alt+Del, from a seat's keyboard, while that console is in text mode (no compositor on it: the admin at a tty, a crashed desktop, before the login screen) | The kernel's console keyboard handler takes every keyboard's keys, whatever seat udev gives it; only an `EVIOCGRAB` keeps them | What is typed at a seat is kept from the console (`EVIOCGRAB`). A user who means to can still type there, with code of their own in their compositor or with a controller of theirs that has ordinary keys: see "Left" |
| 5 | Mount, unlock or power off disks that are not their seat's | udisks2 asks for `-other-seat` and `-system` variants (`auth_admin`) for drives not on the caller's seat; a seat's own sticks are hidden from it (`UDISKS_IGNORE`) and mounted by Hyprseat. Rescans and SMART refreshes had no seat check | Need an admin, all of udisks2 (polkit rule) |
| 6 | Suspend, power off or reboot the computer, or block an admin who does | As 1 | Never (polkit rule) |
| 7 | Read who uses which seat, devices and the policy through Hyprseat's socket | The socket is `0666`: read operations answer anyone; changes check `SO_PEERCRED` against the policy | The privacy work (seat users see free/taken only) |
| 8 | Crash or wedge the daemon with what they send it | | Garbled, oversized or other-version requests are protocol errors (tested) |

Not found: the system bus's other services that any account may call (`hostname1`, `locale1`,
`timedate1`, `network1`, `machine1`, `home1`, PowerProfiles, tuned, colord, udisks2, NetworkManager)
all ask polkit for what changes something; iwd allows only `wheel` and `network`.

**What a seat's session is to polkit.** Active, but on no seat logind knows (`Seat=` is empty), so
not *local*: polkit answers it as it answers a session from elsewhere (`allow_any`). Measured from a
seat, without Hyprseat's rule (`pkcheck` for each action `pkaction` lists, December 2026): of 313
actions, 253 ask for an admin's password and 32 are refused, rtkit's among them; 28 are allowed:
reading states, blocking idle and delaying sleep, namespaces and mounts of their own, and staying on
after signing out (`set-self-linger`). So the rule below takes one thing away from a seat, and gives
it one. What it takes away besides, it takes from the same people signed in at the computer's own
screen; and it holds if a seat's session is ever local.

## What Hyprseat does

**The guard** (finding 9). A small BPF program (daemon/src/guard.bpf.c) that the daemon loads into
the kernel when it starts (daemon/src/guard.rs), on two kinds of hook:

- the security hook every ioctl passes (BPF LSM, `file_ioctl`): for a seat's lease `GETFB`,
  `GETFB2`, `GEM_OPEN` and NVIDIA's `GRANT_PERMISSIONS` and `REVOKE_PERMISSIONS` answer
  "permission denied", and nobody hears of it. Nothing a seat runs asks for them;
- the end of `drm_framebuffer_lookup`, where the kernel has found the framebuffer that a request
  puts on a screen (`SETCRTC`, a page flip, a plane, an atomic commit). One that was not made
  through that lease kills the program: there is no place to refuse it at, and reading the request
  beforehand would leave a moment to change it. The daemon hears of it, once for each desktop: it
  ends the desktop at that seat, also one that is only starting or waits for a screen, says so in its
  log and to the admin whose seat it is, with the notices to the seats off too. If it happens while no
  daemon runs, the next one hears of it. An admin who is away does when their interface starts, within
  a day: the notice is kept in `memory.json`, whatever restarts meanwhile.

It acts on the leases the daemon names, and on no other: a headset on the main desktop has one too,
and needs with NVIDIA's driver what a seat is refused. The daemon names a lease before the seat's
compositor gets it (an ioctl of a number no driver has, which the guard takes); with a guard that
does not take the name, the seat does not get the lease. A name lasts as long as the lease in the
kernel, whoever holds a copy of its descriptor and since when: a program left behind by who signed
out is refused as before. For that the guard outlives the daemon in systemd's store (`guard.*`,
restart.md): across a restart, and at a stop while a program left behind still has a lease. The next
one goes on with its names, and gives one to the leases of the running seats that have none, those
of a Hyprseat before it: a moment after the service has started, for they are looked for among all
that the seat's programs have open, which can be millions of descriptors. If it cannot start (another
kernel's limits, a bug), the one before stays in the store and goes on with the leases it knows.

It needs a kernel with BPF's security module on (`bpf` in `/sys/kernel/security/lsm`; Arch's kernels
have it, on another add it to `lsm=` on the command line) and its type information (BTF). Without
them the seats work and are not kept from the other screens: the daemon's log, `hyprseat doctor` and
the System page say so. What it does not do:

- another screen's picture can show on the seat's own for a moment, until the desktop there has
  ended and the main desktop has turned the screen off (patches/aquamarine, 0013 on: the kernel
  leaves a picture on when the framebuffer outlives the lease). A second more when a program left
  behind still has the lease, and longer while the last picture it asked for is still being drawn:
  waiting for that would stop the main desktop. The program that put it there cannot read it;
- AMD's driver waits, before it turns a screen on or off, for the next picture of every other one of
  the card, up to ten seconds each (from reading it, Linux 6.18): a seat whose picture takes that long
  to be drawn holds up the main desktop at such a change. For what a lease leaves on its screens the
  main desktop asks first whether one is pending there, and does not wait;
- a program left behind by a desktop that had ended before the service last started is ended like any
  other, and the log says it; no admin gets a notice, for nobody knows any more whose seat it was;
- a Hyprseat whose names mean something else than those of the one before (`KEPT` in guard.rs), and
  the first one with a guard, start without any: the running seats' leases get theirs, and a program
  left behind by a desktop that had ended is kept from nothing. If it is restarted before it has
  looked through all that a seat's programs have open, a lease it had not come to may stay without a
  name until that seat starts again;
- a desktop with Hyprland's `render:async_commit` on (it is off unless its user turns it on) can be
  ended for a picture of its own: the compositor may name a framebuffer that it has just given back,
  which is nobody's by then;
- the numbers of the other screens' properties can still be read: which monitors they are (EDID),
  their modes and colour tables, not their pictures;
- a kernel whose compiler put `drm_framebuffer_lookup` into its callers (link-time optimisation)
  would not pass by the second hook: reading would be refused, showing would not be seen;
- NVIDIA's part is from reading its driver (620.85), not tried on a card.

The kernel is the place for this: a lease should reach its own framebuffers alone.

tests/e2e tries it with real seats, and fails rather than skips where the kernel could run the guard.
In test_daemon.py, from `test_a_desktop_that_goes_for_another_screens_picture_ends` to
`test_the_guard_goes_when_the_service_stops`: asking for a framebuffer by each request there is, and
by those of a 32-bit program; showing one by `SETCRTC`, a page flip, a plane and an atomic commit; a
lease that is no seat's; daemons that come and go, one without a guard, with one that does not start,
or with a map that is not its own. In test_lease.py what a lease leaves on its screens. No test there
is for NVIDIA's driver (its two requests are tried with a guard that takes the test card's driver for
it), `render:async_commit` and a kernel built with link-time optimisation.

**Polkit's rule.** `/etc/polkit-1/rules.d/50-hyprseat.rules` (daemon/src/polkit.rs), written from
the policy when the daemon starts and whenever the policy changes; polkit reads it by itself. For
the policy's users and the greeter account, by prefix of the action id:

- *never* (`polkit.Result.NO`): `login1`'s power-off, reboot, halt, suspend, hibernate and
  hybrid-sleep, with their `-multiple-sessions` and `-ignore-inhibit` variants;
  `inhibit-block-sleep` and `inhibit-block-shutdown`; `inhibit-handle-*`; `set-reboot-*`; `chvt`.
- *an admin's password* (`polkit.Result.AUTH_ADMIN`): NetworkManager, systemd-networkd and
  -resolved, ModemManager; udisks2; PackageKit, Flatpak, fwupd, sysupdate; UPower and
  PowerProfiles, tuned's `switch_profile` and `auto_profile`; timedated, hostnamed, localed; bolt
  (Thunderbolt); colord; pcsc-lite; `login1.set-self-linger`. An admin standing at the seat can
  still allow one with their password, where something asks for it (`pkexec`, a polkit agent).
- *yes* (`polkit.Result.YES`): RealtimeKit1. Polkit keeps it for local sessions, and without it
  PipeWire at a seat runs as any other program: its sound breaks up when the computer is busy. rtkit
  has limits of its own, for each user;
- everything else is polkit's, as before: what a seat needs of it it allows to any session (a
  locker's delay before sleep, a player's idle inhibitor, namespaces of one's own).

Polkit runs rules in the order of their file names: a rule named before `50-hyprseat.rules` that
says yes wins. To give a seat user back one action, an admin writes such a rule (for example
`49-local.rules`), rather than editing Hyprseat's, which the daemon rewrites.

**The bus policy.** `/etc/dbus-1/system.d/hyprseat.conf` (daemon/src/dbus.rs), written with the
rule, then the bus is asked to read it (`ReloadConfig`: dbus-broker watches the directories it has
read, not one made since). For each of the same accounts, `<deny send_destination>` and `<deny receive_sender>`
for `org.bluez` and `org.bluez.mesh`. A user's policy overrides the default context's whatever the
file, so BlueZ's own allow no longer reaches them; admins and everyone else keep it. Their apps
cannot see Bluetooth at all: pairing is the admins', and the devices they pair reach a seat as
Hyprseat assigns them. Names the system does not know are skipped by both dbus-daemon and
dbus-broker (checked), so a policy naming an account not yet created does not break the bus.

Someone the policy loses while they are at a seat stays in both files until they have left it: they
go on using it, and taking a permission away is not to give more.

Both files say on their first line that hyprseatd wrote them; the package removes them when it is
removed, and the bus is told to read its policy again. A write that fails stops no seat: the log says
so, and `hyprseat doctor` fails for as long as one of the two is missing, or is not as the daemon
writes it (`unprotected` in `hello`'s answer). The same for a bus that did not read its policy:
dbus-broker keeps the configuration it had when any file of the new one is not well formed, another
package's too. The daemon asks it again at each start, and when an admin's `hello` comes meanwhile.

**Paired Bluetooth devices.** An admin can give a seat a Bluetooth keyboard or mouse that is off, so
the daemon lists the ones paired with the computer, from BlueZ's files (`/var/lib/bluetooth`). Those
files hold the keys of each pairing too: the daemon takes a device's name and what it is, and never
parses, keeps, logs or sends a key; what it read is wiped from memory (daemon/src/paired.rs). Only
root and admins are told of them. A seat user hears of one when their seat is given it, and
otherwise gets the answers any other address gets. The udev rules of a seat name what it holds, off
or not: they are root's only.

**A seat's input.** The kernel gives what an input device sends to all who asked for it, whatever
seat udev gives the device: its text console, SysRq, its radio switch (a wireless key turns Wi-Fi
and Bluetooth off for the whole computer), `/dev/input/mice` (gpm), any program that opened the
node. So hyprseatd holds a seat's input nodes (`EVIOCGRAB`, daemon/src/hold.rs), on the descriptors
it hands to the seat's compositor: what they send goes to who reads those, and to nobody else. No
compositor patch is needed.

- It holds a node as soon as udev has made it the seat's, whatever the seat is waiting for (its
  other devices, a compositor, PAM), and hands it over held. What no compositor has, as someone signs
  in or out, the daemon holds by itself: what is typed then goes nowhere.
- Two short moments are left, in which a key is heard as before: between two compositors, while the
  kernel lets a node go (under 30 ms, measured), and when a keyboard is plugged in, until udev has
  finished with it (under a second behind a hub, measured in a virtual machine). If no daemon runs
  then (a restart), until the next one does. A seat's start plugs all its devices in again, and a
  sign-out those with something that was the user's on them (a sound card, a controller).
- A key that is down as the hold comes goes up for the console first: the Ctrl that woke a Bluetooth
  keyboard does not stay down there. Not on a node its compositor is reading already (its hold failed
  at first, or a daemon that held nothing gave it), which would hear the key go up too: that node is
  held once no key of it is down.
- The hold is the open descriptor's, copies included: it stays while the daemon restarts or after
  it crashes, with the copy in systemd's store (`restart.md`), and ends when the daemon revokes the
  descriptor or its last copy closes.
- The compositor still sets the keyboard's lights (Caps Lock); the console cannot.
- Not held: a controller which systemd grants to the seat's user, for their games read it by
  themselves (a keyboard is always held); a shared device's nodes (a headset's volume keys), for no
  seat has its input.
- What the compositor declines, for whatever reason, is revoked, and held by the daemon. Code of a
  seat user's in their compositor (a plugin) could say no and keep its copy of the descriptor: it
  would read what the next person at the seat types, and hold the node against their compositor.
- A hold that fails (a key remapper has the node) never costs a seat its input: the log says why, the
  compositor gets the node all the same, and the daemon tries again every second.
- `identify --held` does not let go to see which device is used: it looks (`m5.md`).

Tested on virtual keyboards (`tests/e2e/test_daemon.py`), typing all the while: another reader of the
node and the console (its shift state) hear a key before the seat has the keyboard and after the seat
stops, and nothing in between: at the login screen, once that is gone as someone signs in, at the
desktop, across a restart and a crash of the daemon. The console (no other reader may have the node
then) stops hearing the keyboard once udev has made it the seat's, while the seat waits for its mouse
and for a slow compositor, also when the keyboard goes and comes back by itself meanwhile; so do both
once a sign-out has plugged it in again (within 50 ms, measured; the tests allow 250). The tests have
no USB hub: a keyboard behind a claimed one was checked by hand in a virtual machine, with QEMU's, at
starts and sign-outs, with the same result. A keyboard unplugged and back while no daemon ran, and one
a daemon had not held, are the compositor's alone again after the takeover. A mouse which another
program held first reached its seat all the same, and was held when that let go. A compositor that
declined a mouse and a keyboard read nothing from the copies it kept. SysRq and wireless keys are not
pressed there: by its source, the kernel keeps them out as it does the console. Not tested yet: real
keyboards, with seat0 on a real text console. That is for after 1.0.

**Secrets in memory.** What passes on a password or a passphrase is not dumpable
(`PR_SET_DUMPABLE` 0, daemon/src/secret.rs): if it crashes, there is no core dump that could hold
one.

- hyprseatd, from its start (sign-ins, encrypted sticks);
- hyprseat-session, from its start, and again after each of PAM's steps: a PAM module that becomes
  the user for a moment undoes it, as every change of credentials does;
- `hyprseat unlock`, before it asks for the passphrase;
- the interface's bridge (`hyprseat-app --bridge`), from the first passphrase it passes on: until
  then `hyprseat doctor` must see what it runs, to tell an interface that an upgrade left behind.

The last two run as whoever uses them, and no other program of that account may read their memory or
trace them any more; root's may. The first two are root's: for them it is the core dump alone.

The programs they start are dumpable again (`execve` resets it): a user's desktop is as any other.

**Hostile requests.** `api::request` is how the daemon reads a datagram: anything that is not a
whole request of this version is a protocol error. A datagram is at most 64 KiB (`MAX_MESSAGE`);
what is cut is refused before it is read. serde_json stops nesting at 128 levels. The tests feed it
noise, requests with bytes flipped, dropped and added, requests cut short, JSON's own pieces in any
order, deep nesting, odd numbers and encodings, and datagrams one byte too large (daemon/tests/api.rs).

**What an account may use up.** Every account may ask the service things, and each connection is a
thread and a descriptor of it. At most 64 for one account, and 1024 for those who are not admins
together; an admin has 512 that nobody else can take. Who gets none is told so in place of an answer,
and the log says once whose they are, or that there are none left. An uid without an account (a user
has thousands in their containers) is not answered. The service may open 16384 files, and a seat's
session starts from 1024 as any other. With none left it would have been worse than deaf: it would
have taken the seats' sticks for gone, and closed them.

A seat's user can put any program of theirs where their compositor listens. The service connects to
it with a time limit (a program that never accepts would have held it for ever), and reads of an
event line 4 KiB, of an answer 1 MiB. Of what such a program says when it refuses, or as it ends, one
short line goes to the log, without control characters. Of a seat's screens at most 32 places are
kept. What a user's desktop writes goes to the journal, which limits it, and not to a file of root's
on /run.

**What a home may do.** A seat's user may mount a file system of their own over their home (FUSE, no
privilege needed) that answers nothing: whoever goes in there waits for ever, and so may whoever reads
the memory of a program that has a file of it mapped. So the service goes into no home. What must be
looked at there the session's helper looks at, as the user: if nothing answers at the login they get no
desktop, which the seat gives up after 15 seconds, and nobody else waits. The seat's panel starts
outside it; and the environment of a user's program, which the kernel reads from its memory, is read
on a thread of its own, waited for a second, four of them for a user at most. The panel is started once
for each desktop, by its helper's pid: what the compositor says of itself in the user's runtime
directory is theirs to change. So is its pid there: only a process of their own counts, not one of an
account they have become in a terminal (su, sudo), whose environment is not theirs to read.

**What runs as a seat's user.** They have a say in how long it takes: they can stop it, also in the
moment between its becoming theirs and its first instruction, for which whoever starts a program waits;
and lead it where nothing answers, where it stays even when it is killed. The service waits for no such
program without an end. What shows on the seat's screens becomes theirs only once it runs (`setpriv`),
is killed when its time is over, and has two seconds to go. Until it has gone nothing else comes in its
place: a user may ask for their seat's name as often as they like (`show`), and it costs the service
one process for each screen. That name also stays out of their home; the splash, which has words, is
told where the settings are, for the language they chose in the app.

**Who is where.** A login screen says that someone is already using another seat, and which, only
once their password is right: with a name alone anybody standing there would know who is in. Whom
the policy does not let use a seat is told so at once, without asking PAM: nobody can have an
admin's account locked from a seat, with wrong passwords.

**Names a user gives.** What is in `/run/user/<uid>`, in a home, under `/run/hyprseat-audio`, is
made by an account that is not root, and a name there may lead anywhere, and elsewhere a moment
later. The daemon opens the thing itself without following links, looks at what it has opened, and
works on that descriptor: the user's PipeWire the sound broker is let into (m4.md), the lock file
that says which compositor is theirs. Before, a seat's user could have the daemon's `setfacl` open
any file of root's to the sound broker's account, and stop the service from starting (a policy others
may write is refused). To their compositor's sockets it connects by name, links and all, then asks the
kernel who listens there (`unix::connect_to`): it says nothing to anybody but that user, and takes
nobody else's answer for their compositor's.

**When someone leaves.** Whatever ends their desktop, the daemon kills all that is left of their session
through its cgroup, also when the helper that does it was killed first, and also of a session that an
earlier daemon started. Their folder of a stick is unmounted with all that is mounted at it: anyone may
mount a filesystem of their own (FUSE) where they may write, and one over that folder, taken off alone,
would leave the stick open under it. It is seen there only, not at the others' folders of the same stick.

**Dependencies.** `deny.toml`: RustSec's advisories (vulnerable, unmaintained or yanked crates
fail), the licences a BSD-3-Clause program may ship, crates.io only. CI runs `cargo deny check`.

## Why the service has no sandbox

`systemd-analyze security hyprseatd.service` scores it 9.4, UNSAFE, and is right about the daemon
alone. But every seat's desktop is the daemon's child (hyprseat-session runs the compositor), and
what a service is given passes to its children:

- namespaces (`ProtectSystem=`, `ProtectHome=`, `PrivateTmp=`, `PrivateDevices=`, the `Protect*=`
  that remount): the sticks the daemon mounts would no longer reach the computer's own desktop, and
  every seat would see another `/tmp`;
- `NoNewPrivileges=`, `RestrictSUIDSGID=`, `CapabilityBoundingSet=`: sudo, su, passwd and
  fusermount3 would fail at a seat, for admins too;
- seccomp filters (`SystemCallArchitectures=`, `MemoryDenyWriteExecute=`, `RestrictNamespaces=`,
  `SystemCallFilter=`, `RestrictAddressFamilies=`, `LockPersonality=`): 32-bit games, browsers'
  JavaScript and sandboxes, Bluetooth and raw sockets;
- `IPAddressDeny=`: sign-ins at a seat that go through LDAP or Kerberos (PAM runs in the daemon's
  cgroup until logind moves the session);
- `UMask=0077`: polkit could not read the rule.

The unit says so, so that nobody adds them. A sandbox needs the sessions started outside the
daemon's tree (by systemd, one unit per seat, as `getty@` is), which is a change of design.

## Left to the system

- **Who is signed in where.** logind (`loginctl`), `who` and `w` show every local account who is
  signed in, at which seat and since when; Hyprseat's privacy covers its own socket and interface.
- **Everyone's processes.** `/proc` shows every process and its command line to everyone, unless
  it is mounted with `hidepid=` (which some desktops' tools do not expect).
- **The console, for a seat user who means to type there** (finding 4). The hold keeps out what is
  typed at a seat, not somebody who writes keys to a device's node, which the console takes as typed:
  - from inside their compositor, which runs as them and has the input descriptors: code of theirs (a
    Hyprland plugin) can let go of the hold, then write keys (the descriptors are writable, for the
    keyboard's lights). Checked on a virtual keyboard, from another account with a copy of the
    descriptor;
  - on a controller of theirs, with no such code, if it has any key the console knows (volume, media):
    systemd grants them its node, it is not held, and `EVIOCSKEYCODE_V2` makes any key of the one it
    has.

  With users you do not trust, leave no text console signed in, and `kernel.sysrq` at systemd's
  default, 16 (sync only). Read-only descriptors would stop the first alone, and the compositor would
  then have to ask the daemon for the lights (supervisor protocol).
- **A keyboard's own table of keys.** Code of a seat user's in their compositor can also change which
  key each of the keyboard's is (`EVIOCSKEYCODE`). That belongs to the device, not to the descriptor:
  it outlives a sign-out, and the next person's password comes out wrong. Plugging the keyboard in
  again, or stopping the seat, puts its own table back.
- **The kernel's Bluetooth sockets.** L2CAP and RFCOMM sockets are open to every account, with no
  bus in between: the bus policy keeps seat users from bluetoothd, not from the radio.
- **The local network.** Services the admin runs on `localhost` are reachable from every seat;
  Avahi lets every account publish and browse services.
- **Phones plugged in here.** `usbmuxd`, where it is installed, answers every account on
  `/run/usbmuxd`: a phone unlocked and trusted on this computer once can be read from any seat while
  it is plugged in, whoever it belongs to. Whoever shares the computer with people they do not trust
  charges it elsewhere, or does without usbmuxd.
- **Rules before Hyprseat's.** A polkit rule that sorts before `50-hyprseat.rules` and says yes to
  active users wins over Hyprseat's: look at `/etc/polkit-1/rules.d` and `/usr/share/polkit-1/rules.d`.
- **Memory of what is not Hyprseat's.** A password is typed into SDDM's greeter, a passphrase into
  Quickshell (the interface) or a terminal, and cryptsetup reads the passphrase to open the stick: a
  core dump of theirs could hold one. Swap and a hibernation image can hold any memory. (The daemon,
  through which BlueZ's files of the paired devices pass too, leaves no core dump.)
