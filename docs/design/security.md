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
| 1 | Turn the computer's network or Wi-Fi off, change or open connections (a VPN for everyone), share Wi-Fi as a hotspot; switch the computer's power profile or charge limit; start a system update (sysupdate); reach any smart card reader (pcscd serves them all, whatever seat they are on); change colour profiles; leave services running after their seat stops (linger) | Their session is active and local, as the admin's: polkit's `allow_active = yes` grants it all (111 actions here) | Need an admin (polkit rule) |
| 2 | Switch the consoles of the computer's own seat (`chvt`: the admin's screen goes to a text console), take the power key, suspend key or lid from the admin (`inhibit-handle-*`), choose what the next boot starts (`set-reboot-*`: firmware setup, another boot entry) | As 1 | Never (polkit rule) |
| 3 | Pair, connect, disconnect and forget the computer's Bluetooth devices (the admin's keyboard, headphones), power the adapter off or make it discoverable, register agents and profiles, and watch every device's name and connections | bluetoothd asks polkit nothing; BlueZ's bus policy lets every account call it (`<policy context="default"><allow send_destination="org.bluez"/>`) | Denied (bus policy) |
| 4 | Type into the computer's own text console, switch its consoles with Alt+F*n*, or reboot it with Ctrl+Alt+Del, from a seat's keyboard, while that console is in text mode (no compositor on it: the admin at a tty, a crashed desktop, before the login screen) | The kernel's console keyboard handler takes every keyboard's keys, whatever seat udev gives it; only an `EVIOCGRAB` keeps them | Open: see "Left" |
| 5 | Mount, unlock or power off disks that are not their seat's | udisks2 asks for `-other-seat` and `-system` variants (`auth_admin`) for drives not on the caller's seat; a seat's own sticks are hidden from it (`UDISKS_IGNORE`) and mounted by Hyprseat. Rescans and SMART refreshes had no seat check | Need an admin, all of udisks2 (polkit rule) |
| 6 | Suspend, power off or reboot the computer, or block an admin who does | As 1 | Never (polkit rule) |
| 7 | Read who uses which seat, devices and the policy through Hyprseat's socket | The socket is `0666`: read operations answer anyone; changes check `SO_PEERCRED` against the policy | The privacy work (seat users see free/taken only) |
| 8 | Crash or wedge the daemon with what they send it | | Garbled, oversized or other-version requests are protocol errors (tested) |

Not found: the system bus's other services that any account may call (`hostname1`, `locale1`,
`timedate1`, `network1`, `machine1`, `home1`, PowerProfiles, tuned, colord, udisks2, NetworkManager)
all ask polkit for what changes something; iwd allows only `wheel` and `network`.

## What Hyprseat does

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
- everything else is polkit's, as before: what a seat needs (realtime audio through rtkit, a locker's
  delay before sleep, a player's idle inhibitor, the user's own account data and namespaces).

Polkit runs rules in the order of their file names: a rule named before `50-hyprseat.rules` that
says yes wins. To give a seat user back one action, an admin writes such a rule (for example
`49-local.rules`), rather than editing Hyprseat's, which the daemon rewrites.

**The bus policy.** `/etc/dbus-1/system.d/hyprseat.conf` (daemon/src/dbus.rs), written with the
rule, then the bus is asked to read it (`ReloadConfig`: dbus-broker does not watch its
directories). For each of the same accounts, `<deny send_destination>` and `<deny receive_sender>`
for `org.bluez` and `org.bluez.mesh`. A user's policy overrides the default context's whatever the
file, so BlueZ's own allow no longer reaches them; admins and everyone else keep it. Their apps
cannot see Bluetooth at all: pairing is the admins', and the devices they pair reach a seat as
Hyprseat assigns them. Names the system does not know are skipped by both dbus-daemon and
dbus-broker (checked), so a policy naming an account not yet created does not break the bus.

Both files say on their first line that hyprseatd wrote them; the package removes them when it is
removed, and the bus is told to read its policy again.

**Hostile requests.** `api::request` is how the daemon reads a datagram: anything that is not a
whole request of this version is a protocol error. A datagram is at most 64 KiB (`MAX_MESSAGE`);
what is cut is refused before it is read. serde_json stops nesting at 128 levels. The tests feed it
noise, requests with bytes flipped, dropped and added, requests cut short, JSON's own pieces in any
order, deep nesting, odd numbers and encodings, and datagrams one byte too large (daemon/tests/api.rs).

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
- **The console keyboard** (finding 4). Fix: grab (`EVIOCGRAB`) the keyboards a seat is given, on
  the descriptor the daemon hands to its compositor, so that the kernel's console sees none of their
  keys. Not done here (input.rs); to check on real hardware: seat0 on a text console, a key typed
  at a seat.
- **SysRq.** The kernel takes Alt+SysRq from every keyboard. systemd's default, `kernel.sysrq = 16`
  (sync only), is what this computer has; a larger value lets any seat reboot the computer.
- **The kernel's Bluetooth sockets.** L2CAP and RFCOMM sockets are open to every account, with no
  bus in between: the bus policy keeps seat users from bluetoothd, not from the radio.
- **The local network.** Services the admin runs on `localhost` are reachable from every seat;
  Avahi lets every account publish and browse services.
- **Rules before Hyprseat's.** A polkit rule that sorts before `50-hyprseat.rules` and says yes to
  active users wins over Hyprseat's: look at `/etc/polkit-1/rules.d` and `/usr/share/polkit-1/rules.d`.
- **Memory of the daemon.** A LUKS passphrase passes through the daemon; a core dump of it
  (root's only, in `/var/lib/systemd/coredump`) could hold one. `prctl(PR_SET_DUMPABLE, 0)` at
  start would keep it out.
