# Aquamarine supervised session protocol, v1

Status: draft, implementation in progress (M1).

A *supervised session* lets a trusted parent process (the **supervisor**, e.g. `hyprseatd`) run an
Aquamarine compositor on DRM and input file descriptors it hands over, instead of the compositor
opening devices through libseat. This is how the secondary seat's compositor runs on a DRM lease
without being root, without seat access to any device, and without libseat.

It replaces the two ad-hoc channels of the earlier prototypes (`AQ_DRM_PHYSICAL_LAB_FD` and an input
socket), which hardcoded PCI addresses, connector names and device IDs.

The compositor opts in when the environment contains `AQ_SUPERVISOR_FD=<n>`, where `<n>` is an
inherited `AF_UNIX`/`SOCK_SEQPACKET` socket connected to the supervisor. Authorization is the
supervisor's job: whoever holds the other end of an inherited socket is trusted by construction.
Aquamarine only sanity-checks what it receives.

## Framing

One message per datagram, fixed 20 bytes, little-endian. Each message carries at most one file
descriptor, attached via `SCM_RIGHTS`.

| Offset | Type | Field |
|---|---|---|
| 0 | u32 | `magic` = `0x56535141` (`"AQSV"`) |
| 4 | u16 | `version` = 1 |
| 6 | u16 | `type` |
| 8 | u32 | `seq`: chosen by the sender of a request and echoed in its `ACK` |
| 12 | u32 | `device`: input device id chosen by the supervisor; for `DRM_DEVICE` and `DRM_REVOKED` the card's slot (see below); in `HELLO` the compositor's features; 0 when unused |
| 16 | i32 | `status`: 0 or a negative errno in replies; 0 in requests |

Anything else is a protocol error: wrong size or magic, an unexpected or missing fd, or truncated
control data. When it can, Aquamarine replies `ACK` with `-EPROTO`. It always closes any fd it
received.

## Messages

| Type | Name | Direction | FD | Meaning |
|---|---|---|---|---|
| 0x80 | `HELLO` | AQ → sup | — | Sent once at startup, before anything else. `device`: feature bits, below. |
| 0x81 | `ACK` | AQ → sup | — | Result of request `seq`. |
| 0x01 | `DRM_DEVICE` | sup → AQ | KMS fd | First message: the DRM device to drive (usually a lease). Later: its replacement after `DRM_REVOKED`, or another card. |
| 0x02 | `DRM_REVOKED` | sup → AQ | — | A card's DRM fd lost its objects (lease revoked). Its outputs are removed and the compositor keeps running without them. |
| 0x03 | `INPUT_ADD` | sup → AQ | evdev fd | Add input device `device`. |
| 0x04 | `INPUT_REMOVE` | sup → AQ | — | Remove input device `device` and close its fd. |
| 0x05 | `RESUMED` | sup → AQ | — | The computer is back from a suspend: the session goes inactive and active again, as across a VT switch, and the DRM backend restores its outputs (the console may have had the screens meanwhile). `-EAGAIN` while the device's master is not its lessor yet (a lessee may set modes only then: the primary session may not be back on its VT): ask again a moment later. A compositor without it answers `-EPROTO`. |

### Startup
1. Aquamarine sends `HELLO`.
2. The supervisor sends `DRM_DEVICE`, when it has one: the screen may be off now. Aquamarine waits
   for it as long as the channel is open, and reads nothing else (a signal does not end it:
   closing the channel does, and the process exits with 0). It checks that the fd is a KMS node, then
   replies `ACK` with 0. If the check fails it replies with an error, and the session fails to start.
3. The compositor opens the render node matching the DRM device by itself, since render nodes are
   normally world-accessible. If there is none (e.g. on VKMS), the KMS fd is also used for
   allocation.

### Several graphics cards
A seat's screens may be on more than one card (a hybrid laptop's ports are split between its
GPUs). A lease is one card's, so the supervisor hands over one per card.

- **Features.** `HELLO`'s `device` field is a set of bits: bit 0 (`FEATURE_DRM_SLOTS`) says the
  compositor drives several cards. A compositor without it sends 0: give it one card only.
- **Slots.** In `DRM_DEVICE` and `DRM_REVOKED`, the low 8 bits of `device` are the card's slot,
  a number the supervisor chooses (0 for the first card). A new slot is another card; a known slot
  is a replacement, which must be the same card as before (`-EXDEV` otherwise). A card already in
  another slot is refused with `-EEXIST`; `DRM_REVOKED` of an unknown slot with `-ENODEV`.
- **Startup.** Bit 31 (`DRM_MORE`) of the first `DRM_DEVICE` says another card follows before the
  session starts; the compositor reads `DRM_DEVICE`s (each acknowledged) until one without it. A card
  that comes later is added like a hotplugged GPU.
- **Who draws.** The first card renders. The others show what it draws through a copy (Aquamarine's
  multi-GPU path), which needs an EGL device for each of them (every real GPU has one; VKMS has
  not).
- **Losing one.** `DRM_REVOKED` of a slot removes that card's outputs only. The first card goes on
  rendering without its lease: rendering uses its render node, which a lease does not hold.
- `RESUMED` concerns every card held, and answers `-EAGAIN` until all of them may commit.

### Input
`INPUT_ADD` fds must be evdev character devices (major 13) whose node exists under `/dev/input`. The
ACK status is `-EIO` when libinput declines the device (it takes pointers, keyboards, touch and the
like, not e.g. a vendor interface with a bare `ID_INPUT`): normal for some interfaces of a USB
device, and the supervisor may simply go on with the others.
libinput's path backend needs that node to look up udev properties. In this mode Aquamarine never
opens input devices by itself. The supervisor keeps its own copy of each fd and may revoke it
(`EVIOCREVOKE`) at any time. It must still send `INPUT_REMOVE` to drop the device from the
compositor, also of a device that is gone: until then an `INPUT_ADD` of the same node, which another
device may get, is refused with `-EEXIST`. When `INPUT_ADD` fails, whatever the status, the supervisor
revokes the fd: code of the user's in the compositor (a plugin) could have kept a copy.

The supervisor may hold the device (`EVIOCGRAB`) on the fd, before it sends it or later. The hold is
the open file description's, which every copy of the fd shares and any of them can end: the
compositor alone then gets what the device sends (the kernel's text console does not), and may still
set its lights. Aquamarine never grabs an input fd nor lets one go.

### Losing and regaining the display
On `DRM_REVOKED`, Aquamarine removes every output of the device, so clients see the monitor go
away, and replies `ACK`. A later `DRM_DEVICE` brings the display back, like hotplugging a monitor.
Between the two, the compositor runs headless.

### Supervisor loss
EOF or an error on the socket means the supervisor is gone. Without a supervisor nobody can revoke
input or move the display, so the session must end: Aquamarine raises `SIGTERM` on its own process.
