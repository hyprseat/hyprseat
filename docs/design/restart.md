# Seats that outlive the daemon

Until 0.3, stopping hyprseatd ended every seat, and an upgrade asked for a restart "when no seat
runs". Now a restart of the service, or a crash, leaves the seats running: their users notice
nothing, and the next daemon supervises them again. A stop (`systemctl stop`, an uninstall, a
shutdown) still ends them first, as it always did.

## What keeps a seat alive

A seat is three processes and the channels between them (`hyprseatd.md`): B, started by the
session helper in a logind session of its own; the lease agent in A's session; the daemon. Two
things end a seat when the daemon goes:

- **systemd's kill.** `KillMode=control-group` (the default) kills what is left in the service's
  cgroup. B is not in it: the session helper opens its PAM session, and `pam_systemd` moves the
  helper (and so B, which it starts next) into the session's scope (`session-N.scope`). KillMode
  stays as it is: what stays in the cgroup is the daemon's own (the audio broker, the seat panels,
  the splash), which the next daemon starts again. `KillMode=process` would leave a second broker
  beside the new one. The E2E checks that B's cgroup is a session scope.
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

When a seat ends, its names leave the store (`FDSTOREREMOVE=1`) and its record leaves the file.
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
takes it out of the store.

## Taking over

At start, before any thread or child exists, the daemon takes the descriptors systemd passes
(`LISTEN_FDS`, `LISTEN_FDNAMES`; close-on-exec from then on) and reads the state file once
(it is removed). For each record it takes the seat over (`Seat::adopt`):

- the pidfd must still be of the helper's pid (fdinfo): B did not end meanwhile;
- B's supervisor channel must be back, and a login screen's listening socket. systemd drops from
  its store what hangs up or fails: an agent that ended (the seat asks for its output again), a
  login screen's connection that went away (it connects again), an unplugged device. B's copy of
  that is dead too, but B still has a device under that name, and refuses the same one plugged in
  again, which gets the name it had: B is told to drop it (`INPUT_REMOVE`) before anything else;
- the seat's input is still isolated (its udev rule never went), its lease still its own.

The seat then runs as one started now, with one difference: B is not our child. A pidfd watches
it, and stopping it signals through the pidfd, then kills the helper's process group while the
pidfd says the group's leader is still alive, then what is left of its session, whose cgroup was
looked up as the seat was taken over. `reconcile` gives B what was plugged in while nobody watched and
takes back what was unplugged.

Somebody signing in as the service stops hears that it failed, and types their password again: the
helper that was asking PAM belongs to the daemon that goes.

A seat that cannot be taken over (B ended, a descriptor or the record is missing, the file is a
newer layout) ends as one whose daemon died: its descriptors close here, B and the agent end by
themselves, and `recover` releases its input. Names no record claims leave the store.

## What does not carry over

- The seat panels (in the service's cgroup) start again with the next daemon (`sync_panels`).
- The audio broker starts again; the outputs' and shared devices' sound has a short gap.
- Sticks are unmounted at the stop (lazily: an open file stays readable) and mounted again.
- Shares end at the stop: the devices go back to whoever shared them.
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
- `systemctl stop` still ends the seats cleanly;
- a seat started without the guard has it from the next daemon on, and keeps it across a restart and
  a SIGKILL, with one try after another meanwhile; so does a program left behind by another desktop,
  which keeps the guard there also when the service stops. All that with a unit from before the guard.
