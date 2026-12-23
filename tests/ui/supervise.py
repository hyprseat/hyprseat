#!/usr/bin/env python3
"""Runs Hyprland on the VKMS test device (tests/e2e/vkms.sh) as a supervised session
(docs/protocol/aq-supervisor-v1.md): it gets the display from us, opens nothing by itself, and
never touches the computer's own screens or input. For looking at the interface:
    supervise.py <Hyprland> <config> <log>
SHOT_CARD=2: on the second test card. Ends when Hyprland does, or stops it when killed."""
import array
import os
import signal
import socket
import struct
import subprocess
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "e2e"))
from drm import find_test_card  # noqa: E402

MAGIC, VERSION, FMT = 0x56535141, 1, "<IHHIIi"
HELLO, DRM_DEVICE = 0x80, 0x01


def main():
    binary, config, log = sys.argv[1:4]
    card = find_test_card("hyprseat-test2" if os.environ.get("SHOT_CARD") == "2" else "hyprseat-test")
    if not card:
        sys.exit("no VKMS test device: sudo tests/e2e/vkms.sh up")
    ours, theirs = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    env = dict(os.environ, AQ_SUPERVISOR_FD=str(theirs.fileno()))
    with open(log, "wb") as out:
        hl = subprocess.Popen([binary, "--config", config], env=env, pass_fds=(theirs.fileno(),),
                              stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
    theirs.close()
    signal.signal(signal.SIGTERM, lambda *_: hl.terminate())
    kind = struct.unpack(FMT, ours.recv(64))[2]
    if kind != HELLO:
        sys.exit(f"Hyprland said {kind:#x}, not hello")
    fd = os.open(card, os.O_RDWR | os.O_CLOEXEC)
    ours.sendmsg([struct.pack(FMT, MAGIC, VERSION, DRM_DEVICE, 1, 0, 0)],
                 [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))])
    os.close(fd)
    status = struct.unpack(FMT, ours.recv(64))[5]
    if status != 0:
        hl.terminate()
        sys.exit(f"Hyprland refused the display: {status}")
    print("ready", flush=True)
    sys.exit(hl.wait())


if __name__ == "__main__":
    main()
