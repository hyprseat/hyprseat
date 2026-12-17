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
| 12 | u32 | `device`: input device id chosen by the supervisor (0 when unused) |
| 16 | i32 | `status`: 0 or a negative errno in replies; 0 in requests |

Anything else is a protocol error: wrong size or magic, an unexpected or missing fd, or truncated
control data. When it can, Aquamarine replies `ACK` with `-EPROTO`. It always closes any fd it
received.

## Messages

| Type | Name | Direction | FD | Meaning |
|---|---|---|---|---|
| 0x80 | `HELLO` | AQ → sup | — | Sent once at startup, before anything else. |
| 0x81 | `ACK` | AQ → sup | — | Result of request `seq`. |
| 0x01 | `DRM_DEVICE` | sup → AQ | KMS fd | First message: the DRM device to drive (usually a lease). Later: its replacement after `DRM_REVOKED`. |
| 0x02 | `DRM_REVOKED` | sup → AQ | — | The current DRM fd lost its objects (lease revoked). Outputs are removed and the compositor keeps running without them. |
| 0x03 | `INPUT_ADD` | sup → AQ | evdev fd | Add input device `device`. |
| 0x04 | `INPUT_REMOVE` | sup → AQ | — | Remove input device `device` and close its fd. |
| 0x05 | `RESUMED` | sup → AQ | — | The computer is back from a suspend: the session goes inactive and active again, as across a VT switch, and the DRM backend restores its outputs (the console may have had the screens meanwhile). `-EAGAIN` while the device's master is not its lessor yet (a lessee may set modes only then: the primary session may not be back on its VT): ask again a moment later. A compositor without it answers `-EPROTO`. |

### Startup
1. Aquamarine sends `HELLO`.
2. The supervisor must send `DRM_DEVICE` within 5 seconds. Aquamarine checks that the fd is a KMS
   node, then replies `ACK` with 0. If the check fails it replies with an error, and the session
   fails to start.
3. The compositor opens the render node matching the DRM device by itself, since render nodes are
   normally world-accessible. If there is none (e.g. on VKMS), the KMS fd is also used for
   allocation.

### Input
`INPUT_ADD` fds must be evdev character devices (major 13) whose node exists under `/dev/input`. The
ACK status is `-EIO` when libinput declines the device (it takes pointers, keyboards, touch and the
like, not e.g. a vendor interface with a bare `ID_INPUT`): normal for some interfaces of a USB
device, and the supervisor may simply go on with the others.
libinput's path backend needs that node to look up udev properties. In this mode Aquamarine never
opens input devices by itself. The supervisor keeps its own copy of each fd and may revoke it
(`EVIOCREVOKE`) at any time. It must still send `INPUT_REMOVE` to drop the device from the
compositor.

### Losing and regaining the display
On `DRM_REVOKED`, Aquamarine removes every output of the device, so clients see the monitor go
away, and replies `ACK`. A later `DRM_DEVICE` brings the display back, like hotplugging a monitor.
Between the two, the compositor runs headless.

### Supervisor loss
EOF or an error on the socket means the supervisor is gone. Without a supervisor nobody can revoke
input or move the display, so the session must end: Aquamarine raises `SIGTERM` on its own process.
