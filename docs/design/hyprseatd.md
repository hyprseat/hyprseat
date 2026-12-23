# hyprseatd (M2)

M3 extends it (greeter, seats that outlive the primary session): see `m3.md`; M4 (devices of every
kind, shared, storage, audio): `m4.md`; M5 (what the GUI needs: screens, events, identify, setups):
`m5.md`.

The only component that runs as root. It turns a request from the primary seat's user ("give
HDMI-A-1 and these USB devices to a session of user B") into the privileged operations it needs,
checks every postcondition on the real system, and undoes everything when the seat ends or when
anything in between dies.

## Pieces

```
 primary user's session (UID A)                         root
 ┌──────────────────────────────────┐                 ┌──────────────────────────────────┐
 │ hyprseat provide ────── api.sock ─┼── JSON + fd ──► │ hyprseatd                        │
 │   │ socketpair, on request        │                 │  policy (/etc/hyprseat)          │
 │   └► hyprseat-lease-agent ◄───────┼── HSAG ────────►│  input: isolate / release (udev) │
 │        (detached, wp_drm_lease)   │                 │  seat: B supervised, lease+input │
 └──────────────────────────────────┘                 └───────────────┬──────────────────┘
                                                        AQ_SUPERVISOR │ DRM_DEVICE, INPUT_ADD
                                                                      ▼
                                                        Hyprland B (UID B, no extra groups)
```

- **API socket** `/run/hyprseat/api.sock`, `SOCK_SEQPACKET`, one JSON object per datagram
  (`{"v": 1, "op": ...}`), file descriptors by `SCM_RIGHTS`. Callers are identified by
  `SO_PEERCRED`; what they may do comes from the policy, never from the request.
- **Lease.** Only a client of A's compositor can hold a DRM lease of A's output, and the lease
  dies with that client. So the lease holder stays the agent, running as A in A's session. Since M3
  the session's display provider (`hyprseat provide`, see `m3.md`) starts it when the daemon asks,
  detached, with one end of a socketpair (`HYPRSEAT_AGENT_FD`, unchanged from M1), and hands the
  other end to the daemon on the provider's connection: from then on the daemon speaks HSAG
  to the agent exactly as the M1 tests do, and validates the lease fd it receives (a DRM lease of
  the requested connector).
- **Input.** `hyprseatd::input`: runtime udev rule + software unplug of the port (see
  `daemon/src/input.rs`). Evdev descriptors go to B through `INPUT_ADD`; the daemon keeps its copy
  and can revoke it.
- **Audio.** `hyprseatd::broker` (M4, `m4.md`): the daemon runs the audio broker (PipeWire,
  WirePlumber and pipewire-pulse as `hyprseat-audio`, configs in `packaging/audio`, sockets in
  `/run/hyprseat-audio`), gives it the HDMI cards of discrete GPUs (`72-hyprseat-audio.rules`), and
  while a user is on a seat runs a bridge that brings the seat's output audio into the user's own
  PipeWire. Without the `hyprseat-audio` account there is no broker (`--audio none` too).
- **Storage.** `hyprseatd::storage` (M4, `m4.md`): filesystems of seats and shares are mounted once
  in `/run/hyprseat/media` (root's) and shown to each user who may use them through an idmapped
  door in `/run/media/<user>` (`--user-media` elsewhere, for tests). Shared devices live in the
  daemon's own seat, `seat-hyprseat-shared`.
- **B.** Started by the daemon through `hyprseat-session`, a root helper per seat: it opens a PAM
  session for the secondary user (service `hyprseat`, `dist/pam.d/hyprseat`; `pam_systemd` makes it a
  logind session of type `wayland`, with `/run/user/<B>` and the user's systemd and bus), runs B in
  it as that user with no supplementary groups, passes on SIGTERM/SIGINT/SIGHUP and closes the
  session when B exits. A helper and not the daemon, because `pam_systemd` moves its caller into
  the new session: the session's leader must be a process that lives and dies with B. The daemon
  watches the helper; killing its process group ends B too. B's config is in
  `/run/hyprseat/<uid>/` (one seat per user), its output in `/run/hyprseat/seat-hyprseat-<name>.log`
  (root's, kept until the seat starts again). The seat is not yet a logind seat (no
  `master-of-seat` device): the session has none.

### What the daemon trusts
- The agent fd comes from the requesting primary user, and so does whatever the agent sends: the
  daemon only checks that it is a DRM device. A primary user can lend what they can open, and
  nothing more; that is the point of the policy's `admin`.
- B gets only descriptors: the lease, and evdev nodes of the isolated devices. It opens no device by
  path, except Aquamarine reopening the KMS node on GPUs without a render node (VKMS in the tests,
  which grant B an ACL on it; real GPUs have a world-accessible render node).

### When a seat ends
The lease ends and the output stays leasable on A, out of A's desktop, until A's config says
otherwise (`leasable = false`). Giving it back to A's desktop by itself is a product decision for
M3.

## Policy

`/etc/hyprseat/policy.conf`, root-owned and not writable by anyone else (refused otherwise):

```
# manages seats: lends outputs and devices, edits the policy, may suspend or power off
admin = alice
# may log in on a seat
user = bob
# the account login screens run as
greeter = hyprseat-greeter
# ports allowed although the firmware does not report them removable (never fixed ones)
allow-port = 5-1
```

`primary`/`secondary` (the names before M3) still read as `admin`/`user`.

### Who writes it
Written at install (the development install puts in whoever ran sudo as `admin`), then edited
**through the daemon**: `hyprseat policy` shows it, `hyprseat policy add|remove <admin|user|greeter>
<name>` edits it, for admins and root. The daemon checks the result as it does at load (nobody both
admin and user, never root as user, the greeter with no other role, at least one admin), writes it
atomically (temporary file, fsync, rename; comments are not kept) and applies it to what starts
next: a running seat is not affected. `allow-port` stays root's, by hand, and needs a restart.

### The computer is the admins'
A seat user's session has no logind seat, which logind counts as active and local: by default it
could suspend, power off or reboot everyone. The daemon keeps `/etc/polkit-1/rules.d/50-hyprseat.rules`
in step with the policy (at start and after every edit; polkit reloads it by itself): seat users and
the greeter account get `NO` for logind's power actions (with their `-multiple-sessions` and
`-ignore-inhibit` variants) and for blocking sleep or shutdown, so an admin's suspend always goes
through. A seat's own standby is its desktop's business (its idle daemon turns its screen off and
locks it). The rule stays when the daemon stops; uninstall removes it.

## Recovery from the real state

The daemon keeps no state that the system does not already show:

- If the daemon dies, B loses its supervisor and exits by itself (protocol: supervisor loss), and
  the agent loses its channel and exits, which ends the lease: A takes the output back. Under
  systemd neither loses anything: systemd's file descriptor store keeps both channels open, and
  the next daemon takes the seat over (`restart.md`).
- If A dies, its leases die with its DRM master; the seat keeps B running headless and asks A's
  next display provider for the output (`m3.md`).
- Isolated input is the only thing that outlives it: the rule files
  `/run/udev/rules.d/72-seat-hyprseat-*.rules`. They name their devices, so at startup the daemon
  releases every device of every seat it does not run. They live in `/run`: a reboot also clears
  them, and the devices then enumerate normally.

The rule files are the journal: they name their devices, and the real state (the running
compositors, the logind sessions, the mounts) is the rest of it.

A thread of the daemon that panics ends the whole daemon (a panic hook aborts): a poisoned lock
would otherwise leave it running and refusing everything, which systemd cannot see. systemd starts
it again (`Restart=on-failure`), and it recovers as above; setups that start by themselves bring
their seats back.

`hyprseatd.service` has no sandboxing options, on purpose. The daemon mounts the seats' storage for
their users, so it must stay in the host's mount namespace (`ProtectSystem`, `ProtectHome`,
`PrivateTmp` and the like would give it one of its own, and its mounts would show nowhere else);
and the seats' sessions are its descendants, so what limits it (`NoNewPrivileges`, seccomp filters
such as `RestrictRealtime` or `SystemCallFilter`) would limit every desktop a seat runs: no sudo,
no realtime audio. Its boundary is the API instead: a closed set of operations, the peer's
credentials, the policy.

## API v1

| op | from | does |
|---|---|---|
| `hello` | anyone | protocol version, daemon version, whether the caller has a display provider |
| `devices` | anyone | USB devices: port, id, name, removable, seat holding it, what each is (`kinds`); a seat's claims with nothing plugged too (`present: false`), named as last seen |
| `status` | anyone | seats: name, user, outputs, devices, state, number and colour (the same for everyone, kept in `memory.json`), `stopping` when a stop with grace is pending |
| `provide` | an admin | the connection becomes the caller's display provider (`m3.md`) |
| `start` | an admin with a provider | `{seat, outputs, devices, user?}`: isolates, leases (the outputs connected now, the others as they are connected), shows the login screen (or starts `user`'s desktop) |
| `stop` | the user who started it, or root | `{seat, grace?}`: stops B, releases input, ends the lease; with `grace`, whoever is signed in gets a notice and that long (or until they sign out) |
| `recover` | an admin, or root | releases input no seat holds, enables ports a replug left disabled |
| `assign` | the seats' owner, or root | `{device, seat?}`: moves a device to a running seat, or back to the owner's own seat without `seat`, at once (revoked from the compositor that had it, rules rewritten, the device replugged) |
| `policy` | anyone | the policy the daemon applies |
| `policy-edit` | an admin, or root | `{add, role, name}`: checked, written, applied to what starts next |
| `outputs` | anyone | connectors: monitor plugged, driven, its maker, model and size (`size_mm`), the seat holding it (`m5.md`) |
| `show` | an admin, root, the seat's user | `{output, seconds?}`: the seat's name on that screen for a few seconds; a free screen (admins) lit with its own name, through a lease (m5.md) |
| `watch` | anyone | the connection becomes an event stream: `{"event": kind}` when an op's answer changes |
| `media`, `share`, `audio` | see `m4.md` | |
| `eject` | whoever has a door; admins for others | `{device, force?, user?, wait?}` (the CLI also takes a path in the stick): refused while something is open there, naming the programs and the files (`open`), unless `force`; with `wait`, the door's user gets a notice and it is ejected once they close them |
| `mount` | whoever ejected | `{device}`: their doors open again, while the device is still theirs |
| `identify` | an admin, or root | `{exclude?, seconds?, held?}`: the free device used next, and its kind; with `held`, devices of seats and shares too, and whose |
| `notices` | anyone | the caller's notices of the last ten minutes: a drive to unplug, an eject asked by an admin, their seat stopping, a device arriving or leaving, a share |
| `setups`, `setup-save`, `setup-apply`, `setup-delete` | anyone lists; admins change | setups (`m5.md`) |
| `setup-edit` | an admin | `{name, rename?, starts?, seats?, shares?, audio?}`: a saved setup changed without running it; it keeps only what is named |
| `settings` | anyone reads; admins and root change | `{transition?, notices?, hue?}`: what holds for the whole computer (`memory.json`); `hue` (0–359), the main desktop's palette the seats' colours turn from, as an admin's interface says it |
| `seat-colour` | an admin, or root | `{seat, colour}`: one of the 16 seat colours, for a seat running or not yet |
| `layout` | an admin, root, the user signed in at the seat | `{seat, output?, place?, forget?}`: where the seat's screens go on its desktop (`place`: `mode`, `position`, `scale`, `transform`; a field absent stays as the desktop has it), kept in `memory.json`; answers with what is kept, the screens as the desktop has them, and those its user's configuration places (see below) |

Requests are `{"v": 1, "op": ..., <fields>}`; an unknown field is a protocol error. A seat ends
when it is stopped, when B exits, or when the daemon gets `SIGTERM`; losing the agent only leaves
it waiting for its outputs (`status` says `waiting`). `SIGTERM` stops every seat cleanly, so nothing
is left for recovery.

Errors: `{"ok": false, "error": {"kind": "refused"|"failed"|"protocol", "message": ...}}`.

### Compatibility
API v1 only grows, from 1.0 on:
- ops and fields are added, never removed, renamed or given another meaning;
- what the daemon sends (answers, events, a provider's request) is read leniently: a client
  ignores a field it does not know, which came from a newer daemon;
- what the daemon is asked is read strictly: a field it does not know is a protocol error, so a
  newer client learns that the daemon is older instead of having part of its request dropped;
- `hello` says the API's version and the daemon's; a change that breaks these rules would be v2.

`daemon/tests/api.rs` (`api_v1_only_grows`) holds the daemon to it.

## A seat's layout
`layout` keeps, by seat name and output, where each screen goes; the daemon puts it in the desktop of
whoever is signed in at the seat, as runtime monitor rules (`hl.monitor` by `eval`), through that
compositor's own sockets in their runtime directory (`daemon/src/layout.rs`). It talks only to a
socket that answers as that user (SO_PEERCRED), and reads at most 1 MiB of each answer. It puts the
layout when the desktop starts, when a screen comes (`monitoradded`), when the configuration is
reloaded (`configreloaded`: a reload drops runtime rules) and when the layout changes.

A rule naming a screen replaces, for that screen, the rule it had (the configuration's for every
screen, `output = ""`, or one naming it by `desc:`): what it leaves out would be the compositor's
default, not what that one said (a laptop's panel would get scale 1.6 where the configuration said
1, and lose its 10-bit colour). So each rule says `inherit = true` (Hyprland patch 0010: the rule
starts as the one the screen has now) and all of the screen's place, what the layout leaves out as
the desktop has it now. A compositor without 0010 refuses `inherit`: the rule is given again
without it. A screen not there gets its rule when it comes.

The same holds for the main desktop's screens: `lend`, `reclaim`, and the screens `reclaim` moves
back. When a screen goes or comes, the compositor places again the screens it places itself
(`auto`): they slid, their windows with them, and one taken back at a position of its own pushed
them after it. So `lend` and `reclaim` keep the desktop's other screens where they are, in the same
`eval` as the screen's own rule (one change, nothing moves twice). Only with 0010: a rule without
`inherit` would lose what their own rule says; whether the compositor knows it is asked with a
rule that changes nothing (the screen as leasable as it is).

A screen lent keeps the workspaces it had, to take them back with it; not those of a screen lent
before it, which the compositor put on it when that one went: those go back to that one.

A screen the user's own configuration places is theirs. `hyprctl monitorrules` (Hyprland patch 0009)
lists the monitor rules with whether the configuration said each: a rule of the configuration that
names an output (or matches one by `desc:`) keeps Hyprseat away from it; the catch-all `""` does
not. A compositor without the command gets the whole layout (`known: false`).

While the seat shows its login screen, its compositor is the greeter account's (Hyprseat's own
configuration, no monitor rules): the layout is put there the same way, through that account's
sockets (SO_PEERCRED: the greeter account), so the login screen is already where the seat's
screens are.

## A desktop for someone without their own

A seat's compositor is Hyprland with the user's own configuration. Without one
(`~/.config/hypr/hyprland.lua`, or an older `hyprland.conf`), Hyprland would write its example in
their home, which starts kitty, dolphin and hyprlauncher whether installed or not. Instead the
daemon writes Hyprseat's desktop (`apps::desktop_config`, root's, 0644, `<seat>.desktop.lua` in its
runtime directory) and starts Hyprland with `--config` on it: the keyboard of the computer
(localectl: `/etc/vconsole.conf`, else Xorg's `00-keyboard.conf`), the usual window and
workspace keys, and three keys through `hyprseat-app`: `--launcher` (the interface's app launcher,
also opened at the start), `--terminal` (the setting `terminal`, else the first of
`apps::TERMINALS` installed in /usr/local/bin or /usr/bin) and `--browser` (the user's default for
https through GIO, else the first of `apps::BROWSERS`). Only with Hyprseat's interface (`--panel`):
without it there is no launcher, and Hyprland keeps its own behaviour. The setting holds a
program's name (letters, digits, `.`, `_`, `+`, `-`), installed when set; the user's session runs
it as them. The login screen's compositor gets the same keyboard.

A seat may keep a keyboard of its own (`keyboard`, kept in memory.json, an XKB layout and
variant checked against `base.lst`). It goes where Hyprseat wrote the configuration (`Live::ours`:
the login screen, Hyprseat's desktop), by `hyprctl eval` of `input` settings, from the same
follower that puts the layout: as the compositor starts, after a reload, and at once when it
changes. A user's own configuration is never overridden.

## Devices that come back
A seat's udev rules match the port and the kind of device, so a device of the seat unplugged and
plugged again on the same port (or re-enumerated by a resume) is isolated for the seat again. Each
seat's thread listens to udev's events (netlink) and, on any input event, reconciles: nodes udev
isolated for the seat (`ID_SEAT`) and not given yet go to the compositor; nodes that are gone are
revoked and removed. A device on another port, or a new one, is the admin's until `assign`.
