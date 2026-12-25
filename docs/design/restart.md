# Seats that outlive the daemon

Until 0.3, stopping hyprseatd ended every seat, and an upgrade asked for a restart "when no seat
runs". Now a restart of the service, or a crash, leaves the seats running: their users keep their
desktops and what is open there, and the next daemon supervises them again. What they do notice is
in "What does not carry over", below. A stop (`systemctl stop`, an uninstall, a shutdown) still ends
them first, as it always did.

## What keeps a seat alive

A seat is three processes and the channels between them (`hyprseatd.md`): B, started by the
session helper in a logind session of its own; the lease agent in A's session; the daemon. Two
things end a seat when the daemon goes:

- **systemd's kill.** What is left in the service's cgroup is killed. B is not in it: the session
  helper opens its PAM session, and `pam_systemd` moves the helper (and so B, which it starts next)
  into the session's scope (`session-N.scope`; the E2E checks it). What is there is the daemon's own:
  the audio broker, the splash, the seat panels, and what was opened from those. With
  `KillMode=mixed` only the daemon is asked to end. It ends the broker itself, which gives the sound
  cards back; the rest is killed once it is gone, and the next daemon starts its own. By the default,
  `control-group`, all are asked, and the next daemon starts when the last has ended, or after
  `TimeoutStopSec` (90 s then, 120 s now), with every seat silent. In 1.0.0-beta.1 it was the 90 s
  whenever the daemon had started a panel: they had its own signal mask, which holds SIGTERM back
  (`unix::hears_signals` clears it now). `KillMode=process` would leave a second broker beside the new
  one.
- **Closed channels.** B ends its session when its supervisor channel closes ("nobody is left to
  revoke our input or move the display"), and the agent ends the lease when its channel closes.
  Both must stay open across the restart, which only a process that outlives the daemon can do:
  systemd's file descriptor store.

## The store and the state file

Under systemd with a store (`Type=notify`, `FileDescriptorStoreMax=528`: 16 seats of 32
descriptors, and 16 for the guard; systemd sets `$FDSTORE`), each seat's thread keeps, between two
events it handles (`Seat::handover`, `Daemon::keep`), and only for what changed:

- in the store (`FDSTORE=1`, one `FDNAME=<seat id>.<what>` each): B's pidfd and supervisor
  channel, the agent's channel, our copy of each input node given to B (to revoke it later; named
  after B's pid too, as each compositor numbers its input from 1; it keeps the node held for B
  alone, `security.md`), the login screen's listening socket and its connection;
- in `/run/hyprseat/seats.json` (root's, 0600, versioned): what the thread knows. The seat's spec,
  the helper's pid, who is signed in, whether the login screen shows, the lease, the cards by slot,
  the input given (protocol ids, claims, node identities, whether it is held), the nodes B declined.

The file also says where the outputs' sound was sent (`routes`, m4.md). When a seat ends, its names
leave the store (`FDSTOREREMOVE=1`), and its record and the sound sent to it leave the file.
Kept as it changes, not only at a stop, the store survives a crash: `FileDescriptorStorePreserve=yes`
keeps it until the unit is unloaded.

The guard that keeps the seats from the other screens' pictures (security.md) is there too: its
links and the maps the next daemon goes on with, under `guard.<what>.<pid>`, the pid of the daemon
that made it. The next daemon puts its own in before it takes the old ones out, so that whichever
dies the store has a whole guard; for a moment there are two, which is what the 16 are for. They are
stored with `FDPOLL=0`: a BPF map says all the time that it failed, and systemd would drop it at
once. A unit from before the guard (512, or a copy of it in `/etc`) has room enough, as the seats
never fill theirs; with less the seats end with the daemon, and its log says why.

At a stop the guard goes, after the seats; unless a program left behind at one still has its lease,
which only the guard keeps from the pictures. Then it stays, until the next daemon goes on with it or
the computer restarts (`systemctl clean --what=fdstore hyprseatd` lets it go at once).

At a SIGTERM the daemon asks systemd's job list whether a restart of its unit is queued. A restart
(`systemctl restart`, `try-restart`) leaves the seats as they are; their threads keep one last
time and exit without stopping them. A stop ends them as before: each thread stops its seat and
takes it out of the store. Either way the daemon exits only once the stick somebody is formatting is
ready, a minute at most (`m4.md`, Storage); the unit's `TimeoutStopSec` leaves it the time.

## Taking over

At start, before any thread or child exists, the daemon takes the descriptors systemd passes
(`LISTEN_FDS`, `LISTEN_FDNAMES`; close-on-exec from then on) and reads the state file once
(it is removed). For each record it takes the seat over (`Seat::adopt`):

- the pidfd must still be of the helper's pid (fdinfo): B did not end meanwhile;
- B's supervisor channel must be back, and a login screen's listening socket. systemd drops from
  its store what hangs up or fails: an agent that ended (the seat asks for its output again), a
  login screen's connection that went away (it connects again), an unplugged device. B's copy of
  that is dead too, but B still has a device under that name, and refuses the same one plugged in
  again, which gets the name it had: `reconcile` tells B to drop it first (`INPUT_REMOVE`);
- the seat's input is still isolated (its udev rule never went), its lease still its own.

The seat then runs as one started now, with one difference: B is not our child. A pidfd watches
it, and stopping it signals through the pidfd, then kills the helper's process group while the
pidfd says the group's leader is still alive, then what is left of its session, whose cgroup was
looked up as the seat was taken over. `reconcile` gives B what was plugged in while nobody watched and
takes back what was unplugged.

That is done in the seat's own thread, for it waits ten seconds for a B that does not answer. The start
of the service has a minute and a half for all the seats, or systemd ends it, and them: it waits for no
B, nor for the search for leases that have no name yet (`guard::name_held`), which one seat's programs
can make as long as they like.

Somebody signing in as the service stops hears that it failed, and types their password again: the
helper that was asking PAM belongs to the daemon that goes.

A seat that cannot be taken over (B ended, a descriptor or the record is missing, the file is a
newer layout) ends as one whose daemon died: its descriptors close here, B and the agent end by
themselves, and `recover` releases its input. Names no record claims leave the store. If B ended
because the guard ended it, the admin hears of it all the same: the record says whose it was.

## What does not carry over

- The seat panels, and what was opened from them, are in the service's cgroup: they end. The next
  daemon starts the panels again (`sync_panels`). A lock screen is not among them, wherever Lock was
  pressed: the desktop starts it itself (`desktop::lock`). When one ends without unlocking, Hyprland
  keeps the desktop locked, and nobody at the seat can undo it: that takes a text console, or an
  admin at their own desktop (the site's Troubleshooting has the command). 1.0.0-beta.1's panel did
  start it: a seat locked from there is left so by the restart of that upgrade.
- The audio broker starts again: the outputs' sound stops for a few seconds, then is where it was,
  what was sent to another seat too.
- Sticks are unmounted at the stop (lazily: an open file stays readable) and mounted again.
- Shares end at the stop, their sound with them: the devices go back to whoever shared them.
- Notices are the daemon's own, but for what an admin must hear within a day (security.md): those are
  in `memory.json`, and the next daemon goes on with them as they were.
- A seat stopping with grace (a countdown runs) stops.
- Without systemd (or without a store) a stop ends every seat as before: there is nowhere to
  keep the channels.

## Versioned state files

memory.json, setups.json and seats.json say which layout they were written in (`"version"`,
`files.rs`). An older file is read and migrated: memory.json had no version (layout 0 is layout 1),
setups.json was a bare list. A newer file (a downgrade) is refused with a message naming the
file, and nothing is written over it: setups refuse to be saved, and memory is neither read nor
written, until Hyprseat is upgraded again.

## Tests

`handover.rs`, `files.rs`, `memory.rs` and `setups.rs` test the layouts, the store's names and
telling a restart from a stop. `test_daemon` runs hyprseatd as a transient service with a store
(`ServiceDaemon`):

- a seat outlives `systemctl restart` and a SIGKILL (Restart=on-failure): the same B, the same
  lease, its mouse, its rule; what its keyboard sends meanwhile goes to nobody else; a stop through
  the new daemon then takes everything back;
- a keyboard unplugged and back while no daemon runs is B's again, under the name it had;
- a seat whose record says nothing of what is held (1.0.0-beta.1's) has it held by the next daemon,
  once no key of it is down;
- a login screen outlives a restart and signs its user in through the connection it had; that
  user's desktop outlives the next restart, and signing out brings the login screen back;
- a seat locked from its panel is locked by the same program after a restart, which unlocks it;
- with a panel open, and another output's sound sent to the seat, both outputs' sound is back a few
  seconds after a restart, and after a crash, the one sent there still so; once the seat has ended,
  the file says nothing of it;
- `systemctl stop` still ends the seats cleanly, and waits for a stick that is being formatted;
- a seat started without the guard has it from the next daemon on, and keeps it across a restart and
  a SIGKILL, with one try after another meanwhile; so does a program left behind by another desktop,
  which keeps the guard there also when the service stops. All that with a unit from before the guard;
- the guard before goes on when the next one does not start, and a new one names the seats' leases when
  what systemd kept is not what it left;
- a B that the guard ended while no daemon ran: the admin hears whose it was;
- the start takes no longer for a B that does not answer, nor for a seat whose programs have millions
  of descriptors open.
