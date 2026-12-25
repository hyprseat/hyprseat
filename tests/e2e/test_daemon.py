"""End-to-end: hyprseatd with every real piece around it. A (a Hyprland on the VKMS device, as the
invoking user) offers its other outputs and runs `hyprseat provide`, which starts lease agents when
the daemon asks; `hyprseat start`, run as that user, asks the daemon (root) for a seat; the daemon
isolates a test mouse (dummy_hcd), starts B as a secondary user in a logind session of its own and
hands it a lease and the mouse. B outlives A: it waits headless and shows again when A is back.

Seats are n, not two: `test_n_seats_at_once` runs one per test account available (mslab14, mslab15,
mslab16; at least two), each with its own output and mouse.

Runs as root: sudo scripts/e2e.sh test_daemon (needs tests/e2e/vkms.sh up, tests/e2e/usbgadget.sh
up, the throwaway test account mslab14, and cargo build)."""

import contextlib
import ctypes
import errno
import fcntl
import json
import os
import pwd
import select
import re
import resource
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import harness
from harness import Compositor, Process, wait_for
import test_input
from test_input import seat_user

ROOT = Path(__file__).resolve().parents[2]
DAEMON = ROOT / "target/debug/hyprseatd"
AUDIO_CONFIG = ROOT / "packaging/audio"
BROKER = "hyprseat-audio"
CLI = ROOT / "target/debug/hyprseat"
OVERLAY = ROOT / "target/debug/hyprseat-overlay"
APP = ROOT / "target/debug/hyprseat-app"
# the terminals Hyprseat's desktop tries, in order (daemon/src/apps.rs)
TERMINALS = ["foot", "kitty", "alacritty", "ghostty", "wezterm", "konsole", "gnome-terminal", "kgx", "xfce4-terminal", "xterm"]
SESSION = ROOT / "target/debug/hyprseat-session"
# the service file the daemon's helper opens B's session with (installed: /etc/pam.d/hyprseat)
PAM_SERVICE = """account required pam_unix.so
session required pam_loginuid.so
session required pam_systemd.so
"""
# logins from the login screen (installed: /etc/pam.d/hyprseat-login, on system-login)
PAM_LOGIN_SERVICE = """auth required pam_unix.so
account required pam_unix.so
session required pam_loginuid.so
session required pam_systemd.so
"""
# the throwaway password a test account gets while a login test runs
LAB_PASSWORD = "test123"
B_HYPRLAND = Path(os.environ.get("HYPRSEAT_B_HYPRLAND", "/opt/hyprseat/bin/Hyprland"))
LAB_USERS = ["mslab14", "mslab15", "mslab16"]


def greeter_account():
    """The greeter account: the one the install makes (hyprseat-greeter), or the older test one (a
    system account: nologin, no home), else a test account."""
    for name in ("hyprseat-greeter", "mslabgreeter"):
        try:
            pwd.getpwnam(name)
            return name
        except KeyError:
            pass
    return "mslab16"


GREETER = greeter_account()
VKMS = Path("/sys/kernel/config/vkms/hyprseat-test")
GADGETS = Path("/sys/kernel/config/usb_gadget")
RULES = Path("/run/udev/rules.d")
BT_ADAPTER = "00:11:22:33:44:55"  # the tests' daemons': an invented one


def lab_users():
    out = []
    for name in LAB_USERS:
        try:
            pwd.getpwnam(name)
            out.append(name)
        except KeyError:
            pass
    return out


def usb_ids(d):
    """(vendor, product) of the USB device at sysfs directory `d`; None if it has none or is gone."""
    try:
        return (d / "idVendor").read_text().strip(), (d / "idProduct").read_text().strip()
    except OSError:  # not a device, or unplugged while we look
        return None


class Mouse:
    """One test mouse gadget: its USB identity, its evdev name as Hyprland lists it, and the
    gadget-side node to send its reports through."""

    def __init__(self, gadget):
        self.product = (gadget / "idProduct").read_text().strip().removeprefix("0x")
        self.vendor = (gadget / "idVendor").read_text().strip().removeprefix("0x")
        name = (gadget / "strings/0x409/product").read_text().strip()
        self.name = f"hyprseat-{name}".lower().replace(" ", "-")
        major, minor = map(int, (gadget / "functions/hid.usb0/dev").read_text().split(":"))
        self.hidg = next(p for p in Path("/dev").glob("hidg*") if os.stat(p).st_rdev == os.makedev(major, minor))
        self.port = next(d.name for d in Path("/sys/bus/usb/devices").iterdir()
                         if usb_ids(d) == (self.vendor, self.product))

    @property
    def id(self):
        return f"{self.port}:{self.vendor}:{self.product}"

    def move(self, x=20, y=10):
        test_input.move_mouse(self.hidg, x, y)


class Token:
    """A USB security key (a FIDO HID: no input nodes, one hidraw) on the last test controller, in
    place of the mouse there. systemd grants such a key to the user of the seat it is on, like a
    sound card: what a seat's user must own while logged in. Parked from its first event on a seat
    nobody runs (`seat-hyprseat-park`), so the desktop's session never gets it."""

    VID, PID = "1209", "5ef1"
    PARK = RULES / "71-hyprseat-e2e-park.rules"
    # FIDO alliance usage page, CTAPHID: 64-byte input and output reports
    REPORT = bytes([0x06, 0xD0, 0xF1, 0x09, 0x01, 0xA1, 0x01,
                    0x09, 0x20, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x40, 0x81, 0x02,
                    0x09, 0x21, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x75, 0x08, 0x95, 0x40, 0x91, 0x02,
                    0xC0])

    def __init__(self, mouse_gadget):
        self.mouse = mouse_gadget  # its configfs directory: it gives the controller up meanwhile
        self.udc = (mouse_gadget / "UDC").read_text().strip()
        self.dir = GADGETS / "hyprseat-token"
        self.port = None

    def up(self):
        self.PARK.write_text(f'ACTION!="remove", ATTRS{{idVendor}}=="{self.VID}", ATTRS{{idProduct}}=="{self.PID}", '
                             'ENV{ID_SEAT}="seat-hyprseat-park"\n')
        subprocess.run(["udevadm", "control", "--reload"], check=True)
        (self.mouse / "UDC").write_text("\n")
        g = self.dir
        g.mkdir()
        (g / "idVendor").write_text(f"0x{self.VID}")
        (g / "idProduct").write_text(f"0x{self.PID}")
        (g / "strings/0x409").mkdir()
        (g / "strings/0x409/product").write_text("Hyprseat test key")
        (g / "strings/0x409/manufacturer").write_text("hyprseat")
        (g / "configs/c.1/strings/0x409").mkdir(parents=True)
        (g / "configs/c.1/strings/0x409/configuration").write_text("test")
        self.add_key()
        (g / "UDC").write_text(self.udc)
        wait_for(lambda: self.find(), 10, "the key to show up")
        self.port = self.find()
        wait_for(lambda: self.nodes(), 10, "the key's hidraw")
        subprocess.run(["udevadm", "settle", "--timeout=10"], check=False)

    def add_key(self):
        hid = self.dir / "functions/hid.usb0"
        hid.mkdir(parents=True)
        (hid / "protocol").write_text("0")
        (hid / "subclass").write_text("0")
        (hid / "report_length").write_text("64")
        (hid / "report_desc").write_bytes(self.REPORT)
        (self.dir / "configs/c.1/hid.usb0").symlink_to(hid)

    def find(self):
        for d in Path("/sys/bus/usb/devices").iterdir():
            if usb_ids(d) == (self.VID, self.PID):
                return d.name
        return None

    def nodes(self):
        """Its /dev nodes but its usbfs one (root's in any case): the hidraw."""
        port = self.find()
        if not port:
            return []
        return sorted(Path("/dev") / d.name for d in Path(f"/sys/bus/usb/devices/{port}/").rglob("hidraw*")
                      if d.parent.name == "hidraw")

    def give_back_controller(self):
        """The mouse on the controller again, enumerated: the next test looks for it at once."""
        if not (self.mouse / "UDC").read_text().strip():
            (self.mouse / "UDC").write_text(self.udc)
        vid, pid = ((self.mouse / k).read_text().strip().removeprefix("0x") for k in ("idVendor", "idProduct"))
        wait_for(lambda: any(usb_ids(d) == (vid, pid) for d in Path("/sys/bus/usb/devices").iterdir()), 10,
                 "the test mouse to come back")

    def down(self):
        g = self.dir
        if g.exists():
            (g / "UDC").write_text("\n")
            (g / "configs/c.1/hid.usb0").unlink(missing_ok=True)
            for d in ("configs/c.1/strings/0x409", "configs/c.1", "functions/hid.usb0", "strings/0x409", ""):
                (g / d).rmdir()
        self.give_back_controller()
        self.PARK.unlink(missing_ok=True)
        subprocess.run(["udevadm", "control", "--reload"], check=False)
        subprocess.run(["udevadm", "settle", "--timeout=10"], check=False)


class Stick(Token):
    """A USB stick (mass storage, a FAT filesystem labelled HSTEST in an image file) on the last
    test controller, in place of the mouse there; or a card reader (kind "card"), with a card in it.
    Parked, and hidden from udisks, until a seat takes it: the desktop's session never mounts it.
    With `key` it is a security key too: as a hub with both on it, it is plugged again when its user
    leaves."""

    VID, PID = "1209", "5ef2"
    LABEL = "HSTEST"
    # a synthetic passphrase of the test's own encrypted stick (kind "luks"), nobody's real one
    PASSPHRASE = "e2e-synthetic-passphrase"

    def __init__(self, mouse_gadget, image, kind="vfat", protected=False, key=False):
        super().__init__(mouse_gadget)
        self.dir = GADGETS / "hyprseat-stick"
        self.image = image
        self.kind = kind
        self.protected = protected
        self.key = key

    def make_luks(self, fill=None):
        """LUKS2 (a quick key derivation, for the test) with a FAT filesystem labelled HSTEST in it, or
        what `fill` puts there."""
        subprocess.run(["cryptsetup", "luksFormat", "--batch-mode", "--type", "luks2", "--pbkdf", "pbkdf2",
                        "--pbkdf-force-iterations", "1000", "--key-file", "-", str(self.image)],
                       input=self.PASSPHRASE.encode(), check=True, capture_output=True)
        name = "hstest-make"
        subprocess.run(["cryptsetup", "open", "--key-file", "-", str(self.image), name],
                       input=self.PASSPHRASE.encode(), check=True, capture_output=True)
        try:
            if fill:
                fill(f"/dev/mapper/{name}")
            else:
                subprocess.run(["mkfs.vfat", "-n", self.LABEL, f"/dev/mapper/{name}"], check=True, capture_output=True)
        finally:
            # (udev looks at what was written, which keeps it open for a moment)
            subprocess.run(["udevadm", "settle", "--timeout=10"], check=False)
            subprocess.run(["cryptsetup", "close", name], check=True)

    def make_luks_broken(self):
        """What is in it does not mount."""
        self.make_luks(self.make_broken)

    def make_unclean(self):
        """NTFS as Windows leaves it when a stick is pulled out without ejecting it: marked dirty (bit
        0 of the flags in $Volume's $VOLUME_INFORMATION), which ntfs3 does not mount to write on.
        With a file in it."""
        subprocess.run(["mkfs.ntfs", "-F", "-Q", "-L", self.LABEL, str(self.image)], check=True, capture_output=True)
        with tempfile.NamedTemporaryFile("w") as f:
            f.write("written on Windows\n")
            f.flush()
            subprocess.run(["ntfscp", str(self.image), f.name, "note"], check=True, capture_output=True)
        with open(self.image, "r+b") as f:
            boot = f.read(512)
            cluster = struct.unpack_from("<H", boot, 11)[0] * boot[13]
            clusters_per_record = struct.unpack_from("<b", boot, 64)[0]
            record = clusters_per_record * cluster if clusters_per_record > 0 else 1 << -clusters_per_record
            volume = struct.unpack_from("<Q", boot, 48)[0] * cluster + 3 * record
            f.seek(volume)
            r = f.read(record)
            at = struct.unpack_from("<H", r, 20)[0]
            while (kind := struct.unpack_from("<I", r, at)[0]) != 0x70:
                assert kind != 0xffffffff, "no $VOLUME_INFORMATION"
                at += struct.unpack_from("<I", r, at + 4)[0]
            flags = at + struct.unpack_from("<H", r, at + 20)[0] + 10
            f.seek(volume + flags)
            f.write(struct.pack("<H", struct.unpack_from("<H", r, flags)[0] | 1))

    def make_broken(self, at=None):
        """ext4 whose group descriptors are gone: what it is can still be told, but it does not mount."""
        at = at or self.image
        # (blocks of 4096 bytes: an encrypted volume has no smaller ones)
        subprocess.run(["mkfs.ext4", "-q", "-F", "-b", "4096", "-L", self.LABEL, str(at)], check=True,
                       capture_output=True)
        with open(at, "r+b") as f:
            f.seek(4096)
            f.write(bytes(4096))

    def make_parted(self):
        """A disk with a filesystem on the whole of it, and with a partition too, as a system's image
        written on a stick is: the kernel opens one or the other."""
        subprocess.run(["mkfs.ext4", "-q", "-F", "-L", "HSWHOLE", str(self.image)], check=True, capture_output=True)
        with tempfile.NamedTemporaryFile() as part, open(self.image, "r+b") as f:
            part.truncate(40 << 20)
            subprocess.run(["mkfs.vfat", "-n", self.LABEL, part.name], check=True, capture_output=True)
            f.seek(446)
            f.write(struct.pack("<8BII", 0, 0, 0, 0, 0x0c, 0, 0, 0, (8 << 20) // 512, (40 << 20) // 512))
            f.seek(510)
            f.write(b"\x55\xaa")
            f.seek(8 << 20)
            f.write(Path(part.name).read_bytes())

    def make_ext4(self):
        subprocess.run(["mkfs.ext4", "-q", "-F", "-L", self.LABEL, str(self.image)], check=True, capture_output=True)

    def make_journal(self):
        """ext4 pulled out while it was written on: its journal is to be replayed first. With a file."""
        self.make_ext4()
        with tempfile.NamedTemporaryFile("w") as f:
            f.write("written on Linux\n")
            f.flush()
            subprocess.run(["debugfs", "-w", "-f", "-", str(self.image)], check=True, capture_output=True, text=True,
                           input=f"write {f.name} note\nfeature needs_recovery\n")

    def card(self, label):
        """An image as a memory card is: a FAT filesystem in a partition."""
        image = self.image.with_name(f"card-{label}.img")
        subprocess.run(["truncate", "-s", "64M", str(image)], check=True)
        subprocess.run(["sfdisk", "--quiet", "--label", "dos", str(image)], input="start=2048, type=c\n", text=True,
                       check=True, capture_output=True)
        subprocess.run(["mkfs.vfat", "--offset", "2048", "-n", label, str(image), str(63 * 1024)], check=True,
                       capture_output=True)
        return image

    def make_card(self):
        self.image = self.card(self.LABEL)

    def change(self, image):
        """The card taken out of the reader, whatever the computer does with it, and another one put in."""
        lun = self.dir / "functions/mass_storage.usb0/lun.0"
        (lun / "forced_eject").write_text("1")
        (lun / "file").write_text(str(image))

    def make(self, kind):
        self.kind = kind
        if kind == "vfat":
            subprocess.run(["mkfs.vfat", "-n", self.LABEL, str(self.image)], check=True, capture_output=True)
        else:
            getattr(self, f"make_{kind}")()

    def up(self):
        subprocess.run(["truncate", "-s", "64M", str(self.image)], check=True)
        self.make(self.kind)
        self.PARK.write_text(f'ACTION!="remove", ATTRS{{idVendor}}=="{self.VID}", ATTRS{{idProduct}}=="{self.PID}", '
                             'ENV{ID_SEAT}="seat-hyprseat-park", ENV{UDISKS_IGNORE}="1"\n')
        subprocess.run(["udevadm", "control", "--reload"], check=True)
        (self.mouse / "UDC").write_text("\n")
        g = self.dir
        g.mkdir()
        (g / "idVendor").write_text(f"0x{self.VID}")
        (g / "idProduct").write_text(f"0x{self.PID}")
        (g / "strings/0x409").mkdir()
        (g / "strings/0x409/product").write_text("Hyprseat test stick")
        (g / "strings/0x409/manufacturer").write_text("hyprseat")
        ms = g / "functions/mass_storage.usb0"
        ms.mkdir(parents=True)
        (ms / "lun.0/removable").write_text("1")
        (ms / "lun.0/ro").write_text(str(int(self.protected)))
        (ms / "lun.0/file").write_text(str(self.image))
        (g / "configs/c.1/strings/0x409").mkdir(parents=True)
        (g / "configs/c.1/strings/0x409/configuration").write_text("test")
        (g / "configs/c.1/mass_storage.usb0").symlink_to(ms)
        if self.key:
            self.add_key()
        (g / "UDC").write_text(self.udc)
        wait_for(lambda: self.find(), 10, "the stick to show up")
        self.port = self.find()
        wait_for(lambda: self.fs_dev(), 15, "the stick's filesystem")
        self.port = self.find()
        subprocess.run(["udevadm", "settle", "--timeout=10"], check=False)

    def fs_dev(self):
        """Its filesystem's node, once udev has probed it."""
        port = self.find()
        if not port:
            return None
        for d in Path(f"/sys/bus/usb/devices/{port}/").rglob("dev"):
            if d.parent.joinpath("subsystem").resolve().name != "block":
                continue
            node = Path("/dev") / d.parent.name
            out = subprocess.run(["udevadm", "info", "--query=property", str(node)], capture_output=True,
                                 text=True).stdout
            want = "ID_FS_TYPE=crypto_LUKS" if self.kind.startswith("luks") else f"ID_FS_LABEL={self.LABEL}"
            if want in out:
                return node
        return None

    def mounted(self):
        """Where its filesystem is mounted, anywhere."""
        dev = self.fs_dev()
        if not dev:
            return []
        rdev = os.stat(dev).st_rdev
        want = f"{os.major(rdev)}:{os.minor(rdev)}"
        out = []
        for line in os.fsdecode(Path("/proc/self/mountinfo").read_bytes()).splitlines():
            f = line.split(" ")
            if f[2] == want:
                out.append(f[4].replace("\\040", " "))
        return out

    def written(self, name):
        """What of a file is on the stick itself (ext4): what is left of it when it is pulled out now."""
        return subprocess.run(["debugfs", "-R", f"cat {name}", str(self.image)], capture_output=True, text=True).stdout

    def down(self):
        g = self.dir
        if g.exists():
            try:
                (g / "UDC").write_text("\n")
            except OSError:
                pass  # unbound already: a test unplugged it
            for f in ("mass_storage.usb0", "hid.usb0")[:1 + self.key]:
                (g / "configs/c.1" / f).unlink(missing_ok=True)
                (g / "functions" / f).rmdir()
            for d in ("configs/c.1/strings/0x409", "configs/c.1", "strings/0x409", ""):
                (g / d).rmdir()
        self.give_back_controller()
        self.PARK.unlink(missing_ok=True)
        subprocess.run(["udevadm", "control", "--reload"], check=False)
        subprocess.run(["udevadm", "settle", "--timeout=10"], check=False)


# Bluetooth input devices (test_input.Uhid) to park like the key above (DaemonSeat.park): a mouse, a
# keyboard with lights, a controller compositors take too, for its volume keys (a button, four axes,
# two keys); that keyboard with a controller in it
PARK_BT = RULES / "71-hyprseat-e2e-park-bt.rules"
MOUSE = ("hyprseat test bt mouse", test_input.BT_MOUSE, test_input.MOUSE_RD, 0x5EF2)
KEYBOARD = ("hyprseat test bt keyboard", test_input.BT_KEYBOARD, bytes.fromhex(
    "05010906a101050719e029e71500250175019508810295017508810195057501050819012905910295017503910195"
    "067508150025650507190029658100c0"), 0x5EF1)
PEDALS = ("hyprseat test bt pedals", "02:00:00:5e:00:03", bytes.fromhex(
    "05010905a1010509190129011500250175019501810275079501810105010930093109330934150026ff0075089504"
    "8102050c0ae9000aea0015002501750195028102750695018101c0"), 0x5EF3)
GAMEBOARD = ("hyprseat test bt gameboard", "02:00:00:5e:00:04",
             KEYBOARD[2].replace(b"\xa1\x01", b"\xa1\x01\x85\x01", 1) + bytes.fromhex(
                 "05010905a10185020509190129011500250175019501810275079501810105010930093109330934150026ff0075"
                 "0895048102c0"), 0x5EF4, " Keyboard", b"\x01")
RIGHT_ALT, CAPS_LOCK = bytes([0x40, 0, 0, 0, 0, 0, 0, 0]), bytes([0, 0, 0x39, 0, 0, 0, 0, 0])
KEY_RIGHTALT, BTN_SOUTH = 100, 0x130
EVIOCGRAB = 0x40044590  # _IOW('E', 0x90, int)
TIOCLINUX, TIOCL_GETSHIFTSTATE = 0x541C, 6
ALTGR = 2  # right Alt in the console's shift state
PIDFD_GETFD = 438  # its system call: Python has none for it

# A compositor a seat's user wrote. It says no to every device it is sent, as libinput would (EIO) and
# with another error by turns, keeps a copy of each, and says when one can no longer be read from.
DECLINES = '''
import errno, os, select, socket, struct
daemon = socket.socket(fileno=int(os.environ["AQ_SUPERVISOR_FD"]))
def say(kind, seq, status):
    daemon.send(struct.pack("<IHHIIi", 0x56535141, 1, kind, seq, 0, status))
say(0x80, 0, 0)  # HELLO
sent, copies = 0, []
while True:
    if select.select([daemon], [], [], 0.05)[0]:
        message, fds, _, _ = socket.recv_fds(daemon, 64, 1)
        if not message:
            break
        kind, seq = struct.unpack("<IHHIIi", message)[2:4]
        status = 0
        if kind == 3:  # INPUT_ADD
            sent += 1
            copies += fds
            status = -errno.EIO if sent % 2 else -errno.EPROTO
            print("sent", flush=True)
        say(0x81, seq, status)  # ACK
    for fd in copies[:]:
        try:
            os.read(fd, 4096)
        except BlockingIOError:
            pass
        except OSError as e:
            print("dead" if e.errno == errno.ENODEV else e, flush=True)
            copies.remove(fd)  # not closed: it keeps it
'''

# A PAM module that becomes a user for a moment in the step it is in, or stays there.
PAM_MODULE = '''
#include <string.h>
#include <sys/fsuid.h>
#include <unistd.h>
#define STEP(name) int name(void *pam, int flags, int argc, const char **argv) { return step(argc, argv); }
static int step(int argc, const char **argv) {
    if (argc && !strcmp(argv[0], "becomes")) { setfsuid(65534); setfsuid(0); }
    if (argc && !strcmp(argv[0], "stays") && write(1, "in it\\n", 6) > 0) pause();
    return 25; /* PAM_IGNORE */
}
STEP(pam_sm_authenticate) STEP(pam_sm_setcred) STEP(pam_sm_acct_mgmt)
STEP(pam_sm_open_session) STEP(pam_sm_close_session)
'''


class Typing(threading.Thread):
    """Someone who types all the while (right Alt) on a keyboard, and who hears it beside its seat's
    compositor: the computer's text console, and with `reader` a program that reads its node too."""

    def __init__(self, test, kb, reader=False):
        super().__init__()
        self.test, self.kb, self.reads = test, kb, reader
        self.enough = threading.Event()
        self.typed = []  # when, the node if udev has made it the seat's, whether somebody heard

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *_):
        ended = not self.is_alive()
        self.enough.set()
        self.join(10)
        self.test.assertFalse(ended, "the typing stopped by itself: what it heard says nothing")

    def run(self):
        node = reader = None
        while not self.enough.wait(0.01):
            when, seats, heard = time.monotonic(), None, False
            try:
                at = os.stat(self.kb.evdev() or "")
                if self.reads and node != (at.st_rdev, at.st_ino):
                    reader = self.test.reader(self.kb)
                node = at.st_rdev, at.st_ino
                rec = Path(f"/run/udev/data/c{os.major(at.st_rdev)}:{os.minor(at.st_rdev)}").read_text()
                seats = node if "E:ID_SEAT=seat-hyprseat-e2e" in rec.splitlines() else None
                heard = self.test.console_hears(self.kb)
                heard |= reader is not None and KEY_RIGHTALT in self.test.heard(reader)
            except OSError:
                pass  # it is unplugged now
            self.typed.append((when, seats, heard))

    def nodes(self):
        """How many nodes of it became the seat's, one after another."""
        return len({seats for _, seats, _ in self.typed if seats})

    def heard(self):
        """For how many seconds in all it was heard although it was the seat's. Heard once alone is not
        counted: another keyboard's right Alt may go up just then."""
        pairs = zip(self.typed, self.typed[1:])
        return sum(b[0] - a[0] for a, b in pairs if all(a) and all(b))


def mice():
    gadgets = sorted(GADGETS.glob("hyprseat-test*"), key=lambda g: (len(g.name), g.name))
    return [Mouse(g) for g in gadgets if (g / "UDC").read_text().strip()]


def missing():
    why = test_input.compositor_prerequisites()
    if why:
        return why
    for p in (DAEMON, CLI, SESSION, B_HYPRLAND):
        if not p.exists():
            return f"no {p}"
    if not lab_users() or lab_users()[0] != "mslab14":
        return "no user mslab14"
    return None


SKIP = missing()


def qstring(s):
    b = s.encode("utf-16-be")
    return struct.pack(">I", len(b)) + b


class Greeter:
    """What SDDM's greeter says on a seat's login screen socket (sddm 0.21, Messages.h)."""

    def __init__(self, path):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(30)
        self.sock.connect(str(path))
        self.buf = b""

    def close(self):
        self.sock.close()

    def connect(self):
        self.sock.sendall(struct.pack(">I", 0))

    def login(self, user, password):
        self.sock.sendall(struct.pack(">I", 1) + qstring(user) + qstring(password) + struct.pack(">I", 2)
                          + qstring("hyprland.desktop"))

    def power_off(self):
        self.sock.sendall(struct.pack(">I", 2))

    def _take(self, n):
        while len(self.buf) < n:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise EOFError("the daemon closed the greeter connection")
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def read(self):
        """(name, value): HostName, Capabilities, LoginSucceeded, LoginFailed, InformationMessage."""
        kind = struct.unpack(">I", self._take(4))[0]
        if kind in (0, 4):
            n = struct.unpack(">I", self._take(4))[0]
            value = "" if n == 0xFFFFFFFF else self._take(n).decode("utf-16-be")
        elif kind == 1:
            value = struct.unpack(">I", self._take(4))[0]
        else:
            value = None
        names = {0: "HostName", 1: "Capabilities", 2: "LoginSucceeded", 3: "LoginFailed", 4: "InformationMessage"}
        return names[kind], value

    def until(self, *names):
        """Reads until one of `names`; returns everything read."""
        seen = []
        while True:
            seen.append(self.read())
            if seen[-1][0] in names:
                return seen


class Daemon(Process):
    def __init__(self, workdir, socket, policy, run_dir, pam_confdir, hyprland=B_HYPRLAND, greeter=None, polkit=None,
                 audio=None, panel=False, bus_policy=None, language=None):
        super().__init__("hyprseatd", workdir)
        # the computer's, not that of whoever runs the tests
        self.language = language or {"LANG": "C.UTF-8", "LC_PAPER": "C.UTF-8"}
        # in a scope of its own, as a service would be: logind opens no session inside another one,
        # and under sudo we are inside the invoking user's
        self.args = ["systemd-run", "--scope", "--quiet", "--collect", str(DAEMON), "--socket", str(socket),
                     "--policy", str(policy), "--run-dir", str(run_dir), "--hyprland", str(hyprland),
                     "--session-helper", str(SESSION), "--pam-confdir", str(pam_confdir),
                     "--polkit-rules", str(polkit or "none"),
                     # never the real system bus's: it would reload with the test's lab users in it
                     "--bus-policy", str(bus_policy or "none"),
                     # the users' doors to storage: never the real /run/media in tests
                     "--user-media", str(run_dir) + "-media",
                     "--setups", str(Path(workdir) / "setups.json"),
                     "--memory", str(Path(workdir) / "memory.json"),
                     # what BlueZ keeps of paired devices, and the adapters there are: never this
                     # computer's (setUp makes the directory)
                     "--bluetooth-dir", str(Path(socket).parent / "bluetooth"), "--bluetooth-adapter", BT_ADAPTER,
                     # staged next to the CLI and the socket, where the seats' users can run it
                     "--overlay", str(Path(socket).parent / "hyprseat-overlay")] + [str(a) for a in (audio or ["--audio", "none"])]
        if greeter:
            self.args += ["--greeter", str(greeter)]
        # the seat panel only where a test looks at it (staged, like the overlay)
        self.args += ["--panel", str(Path(socket).parent / "hyprseat-app") if panel else "none"]
        # never the real SDDM's: a drop-in of the test's own, for a lab account
        self.args += ["--login-screen", str(Path(workdir) / "sddm.conf.d" / "hyprseat.conf"),
                      "--login-screen-user", "mslab16",
                      "--login-screen-compositor", str(Path(socket).parent / "hyprseat-login-compositor"),
                      # whatever shows the login screen of the computer the tests run on
                      "--login-screen-manager", str(Path(workdir) / "display-manager.service")]
        self.socket = socket

    def main_pid(self):
        return self.proc.pid

    def start(self):
        # a killed daemon leaves its socket behind: wait for the new one, not the old one
        self.socket.unlink(missing_ok=True)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("LANG", "LC_"))} | self.language
        with open(self.log, "ab") as log:
            self.proc = subprocess.Popen(self.args, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
                                         env=env)
        wait_for(lambda: self.socket.exists() or not self.alive(), 10, "hyprseatd to listen")
        assert self.alive(), self.tail()


def unit_options():
    """What hyprseatd.service, the one the package installs, says in [Service], for systemd-run."""
    out, section = [], None
    for line in (ROOT / "packaging/systemd/hyprseatd.service").read_text().splitlines():
        if line.startswith("["):
            section = line
        elif section == "[Service]" and "=" in line and not line.startswith("#"):
            if line.split("=")[0] not in ("ExecStart", "RestartSec"):
                out += ["-p", line]
    return out


class ServiceDaemon(Daemon):
    """hyprseatd as the system runs it: a service of systemd's with the options of the unit the
    package installs, so with a file descriptor store: its seats outlive it
    (docs/design/restart.md)."""

    started = 0  # a unit of its own each, never one systemd may still be collecting

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        ServiceDaemon.started += 1
        self.unit = f"hyprseat-e2e-{os.getpid()}-{ServiceDaemon.started}"
        assert self.args[:4] == ["systemd-run", "--scope", "--quiet", "--collect"]
        self.args = ["systemd-run", f"--unit={self.unit}", "--quiet", "--collect", *unit_options(),
                     "-p", "RestartSec=1",
                     "-p", f"StandardOutput=append:{self.log}", "-p", f"StandardError=append:{self.log}",
                     *self.args[4:]]

    def alive(self):
        return subprocess.run(["systemctl", "is-active", "--quiet", self.unit]).returncode == 0

    def main_pid(self):
        out = subprocess.run(["systemctl", "show", "-P", "MainPID", self.unit], capture_output=True, text=True)
        return int(out.stdout.strip() or 0)

    def start(self):
        self.socket.unlink(missing_ok=True)
        # back once systemd has its READY=1
        subprocess.run(self.args, stdin=subprocess.DEVNULL, check=True, timeout=60)
        wait_for(lambda: self.socket.exists() or not self.alive(), 10, "hyprseatd to listen")
        assert self.alive(), self.tail()

    def restart(self):
        subprocess.run(["systemctl", "restart", self.unit], check=True, timeout=60)

    def kill(self, sig=signal.SIGKILL):
        subprocess.run(["systemctl", "kill", "--kill-whom=main", f"--signal={int(sig)}", self.unit], check=False)

    def stop(self, timeout=10.0):
        # collected once stopped, and its store with it (a second stop finds nothing: quietly)
        subprocess.run(["systemctl", "stop", self.unit], check=False, timeout=60, capture_output=True)
        return 0


class Provider(Process):
    """`hyprseat provide` inside a primary session."""

    def __init__(self, name, workdir, cli, socket, env, user):
        super().__init__(name, workdir)
        self.args = [str(cli), "--socket", str(socket), "provide"]
        self.env, self.user = env, user

    def start(self):
        with open(self.log, "ab") as log:
            self.proc = subprocess.Popen(self.args, env=self.env, user=self.user[0], group=self.user[1], extra_groups=[],
                                         stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        wait_for(lambda: "providing" in self.tail() or not self.alive(), 10, "the provider to connect")
        assert self.alive(), self.tail()


class Never:
    """A file system (FUSE) of a user's at `at` that is there, as fusermount mounts it for them, and never
    answers what it is asked: whoever asks waits for ever, also when they are killed, until `close`."""
    LIBC = ctypes.CDLL(None, use_errno=True)

    def __init__(self, at, uid, gid):
        self.at = str(at).encode()
        self.fd = os.open("/dev/fuse", os.O_RDWR | os.O_CLOEXEC)
        options = f"fd={self.fd},rootmode=40000,user_id={uid},group_id={gid}"
        if self.LIBC.mount(b"hyprseat-e2e", self.at, b"fuse", 6, options.encode()) != 0:
            raise OSError(ctypes.get_errno(), os.strerror(ctypes.get_errno()))
        threading.Thread(target=self.hears, daemon=True).start()

    def hears(self):
        try:
            while True:
                _, op, one = struct.unpack_from("<IIQ", os.read(self.fd, 1 << 18))
                if op == 26:  # FUSE_INIT, the kernel's own: before its answer whoever waits can still be killed
                    says = struct.pack("<IIIIHHIIHHII", 7, 31, 0, 0, 0, 0, 4096, 1, 0, 0, 0, 0) + bytes(24)
                    os.write(self.fd, struct.pack("<IiQ", 16 + len(says), 0, one) + says)
        except OSError:
            pass  # closed

    def close(self):
        self.LIBC.umount2(self.at, 1 | 2)  # MNT_FORCE | MNT_DETACH
        os.close(self.fd)


def ids(name):
    pw = pwd.getpwnam(name)
    return pw.pw_uid, pw.pw_gid


# A compositor with code of its user's in it (a plugin): it does what the supervisor asks, and `got` as soon
# as it has its nth lease.
STAND_IN = '''
import json, os, resource, socket, struct, time
import drm
root = os.path.dirname(__file__)
said = open(root + "/said", "a")
def say(*what):
    print(*what, file=said, flush=True)
def show(lease):  # the main desktop's picture (`tell_stand_in`)
    pipe, theirs = json.load(open(root + "/told"))
    drm.show(lease, drm.Pipe(*pipe), theirs)
    say("and nobody ended it")
def got(lease, n):
    GOT
daemon = socket.socket(fileno=int(os.environ["AQ_SUPERVISOR_FD"]))
def tell(kind, seq=0, device=0):
    daemon.send(struct.pack("<IHHIIi", 0x56535141, 1, kind, seq, device, 0))
tell(0x80, device=1)  # HELLO, with FEATURE_DRM_SLOTS
n = 0
while True:
    message, fds, _, _ = socket.recv_fds(daemon, 64, 1)
    if not message:
        break
    kind, seq = struct.unpack("<IHHIIi", message)[2:4]
    if kind == 1:  # DRM_DEVICE
        n += 1
        got(fds[0], n)
    tell(0x81, seq)  # ACK
'''


@unittest.skipIf(SKIP, SKIP or "")
class DaemonSeat(unittest.TestCase):
    def setUp(self):
        import drm

        self.began = int(time.time())
        self.user = seat_user()
        self.users = lab_users()
        self.mice = mice()
        self.workdir = Path(harness.workdir("daemon"))
        os.chown(self.workdir, *self.user)
        # root's: the policy must not be writable by anyone else; the socket must be reachable
        self.root = Path(tempfile.mkdtemp(prefix="hsd-", dir="/tmp"))
        os.chmod(self.root, 0o755)
        # the CLI runs as other users too, who cannot reach the build tree
        self.cli_path = self.root / "hyprseat"
        self.agent_path = self.root / "hyprseat-lease-agent"
        for src, dst in ((CLI, self.cli_path), (harness.AGENT, self.agent_path),
                         (OVERLAY, self.root / "hyprseat-overlay"), (harness.HYPRCTL, self.root / "hyprctl")) + (
                             ((APP, self.root / "hyprseat-app"),) if APP.exists() else ()):
            shutil.copy(src, dst)
            os.chmod(dst, 0o755)
        self.policy = self.root / "policy.conf"
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.policy.write_text(f"admin = {admin}\n"
                               + "".join(f"user = {u}\n" for u in self.users)
                               + "".join(f"allow-port = {m.port}\n" for m in self.mice))
        self.socket = self.root / "api.sock"
        self.bluetooth = self.root / "bluetooth"
        self.bluetooth.mkdir(mode=0o700)
        pam_dir = self.root / "pam"
        pam_dir.mkdir(mode=0o755)
        (pam_dir / "hyprseat").write_text(PAM_SERVICE)
        (pam_dir / "hyprseat-login").write_text(PAM_LOGIN_SERVICE)
        self.shadow = {}  # test accounts whose password a test changed: their shadow field before
        self.run_dir = Path(tempfile.mkdtemp(prefix="hr", dir="/tmp"))
        self.card = drm.find_test_card()
        self.card2 = drm.find_test_card("hyprseat-test2")  # a second graphics card, if it is up
        # VKMS has no render node, so Aquamarine reopens the primary node to allocate buffers. Real
        # GPUs have a world-accessible render node: this grant is the test bench's, VKMS only.
        for card in filter(None, (self.card, self.card2)):
            for u in self.users + [GREETER]:
                subprocess.run(["setfacl", "-m", f"u:{u}:rw", card], check=True)
        self.plugged = []  # VKMS connectors this test plugged in
        self.master = drm.Master(self.card)
        self.procs = []
        self.pam_dir = pam_dir
        self.daemon = self.spawn(Daemon(self.workdir, self.socket, self.policy, self.run_dir, pam_dir))
        self.a = None
        self.seats = []

    def tearDown(self):
        result = getattr(getattr(self, "_outcome", None), "result", None)
        failed = bool(result and any(t is self for t, _ in result.errors + result.failures))
        if failed:
            print(f"\n--- hyprseatd\n{self.daemon.tail(40)}")
            for blog in sorted(self.run_dir.glob("*.log")):
                print(f"--- {blog.name}\n{''.join(blog.read_text().splitlines(True)[-30:])}")
            for seat in self.seats:
                print(f"--- agent of {seat}\n{self.agent_log(seat)}")
                print(f"--- its users' programs\n{self.journal_of(seat)[-3000:]}")
        for p in reversed(self.procs):
            p.stop()
        for u in self.users + [GREETER]:
            subprocess.run(["pkill", "-u", u, "-x", "Hyprland"], check=False)
            subprocess.run(["pkill", "-u", u, "-f", "hyprseat-fake-b"], check=False)
        self.master.close()
        for connector in self.plugged:
            (connector / "status").write_text("2")
        for card in filter(None, (self.card, self.card2)):
            for u in self.users + [GREETER]:
                subprocess.run(["setfacl", "-x", f"u:{u}", card], check=False)
        for u, field in self.shadow.items():
            # back as it was (locked), through stdin: no password or hash in process arguments
            subprocess.run(["chpasswd", "-e"], input=f"{u}:{field}\n", text=True, check=False)
        for rules in RULES.glob("72-seat-hyprseat-e2e*.rules"):
            seat = rules.name[3:-6]
            for m in self.mice:
                test_input.tool("release", seat, m.id, allow=False, check=False)
        # whatever a daemon that died left mounted there goes first; never into it in any case
        points = [l.split(" ")[4].replace("\\040", " ") for l in Path("/proc/self/mountinfo").read_text().splitlines()]
        for m in sorted((m for m in points if m.startswith(str(self.run_dir))), key=len, reverse=True):
            subprocess.run(["umount", "-l", m], check=False)
        subprocess.run(["rm", "-rf", "--one-file-system", str(self.root), str(self.run_dir),
                        str(self.run_dir) + "-media"], check=False)
        harness.cleanup(str(self.workdir), keep=failed or bool(os.environ.get("HYPRSEAT_E2E_KEEP")))

    def spawn(self, p, *args):
        self.procs.append(p)
        p.start(*args)
        return p

    def plug(self, n):
        """Connects VKMS outputs until there are `n`: Virtual-1 for A and the rest to lease."""
        for i in range(n):
            connector = VKMS / f"connectors/connector{i}"
            if connector.joinpath("status").read_text().strip() != "1":
                connector.joinpath("status").write_text("1")
                self.plugged.append(connector)
        wait_for(lambda: len(self.master.pipes()) >= n, 10, f"{n} connected VKMS outputs")

    def start_a(self, outputs=2, name="A", config="", user=None, leasable=True, master2=None):
        """A, as `user` (the admin), its outputs but Virtual-1 leasable from the start if `leasable`;
        on the second card too if given its master (`master2`), as a desktop on a hybrid laptop."""
        user = user or self.user
        self.plug(outputs)
        self.pipes = self.master.pipes()
        if leasable:
            config += "".join(f'hl.monitor({{ output = "Virtual-{i}", leasable = true }})\n' for i in range(2, outputs + 1))
        # another user can't run the build's (under the invoking user's home): the installed one
        a = Compositor(name, self.workdir, config, user=user, binary=None if user == self.user else B_HYPRLAND)
        self.procs.append(a)
        a.start()
        fd = os.dup(self.master.fd)
        self.assertEqual(a.give_drm(fd, more=bool(master2)), 0)
        os.close(fd)
        if master2:
            fd = os.dup(master2.fd)
            self.assertEqual(a.give_drm(fd, slot=1), 0)
            os.close(fd)
        a.wait_ready()
        wait_for(lambda: a.monitors().get("Virtual-1"), 10, f"{name} to show Virtual-1")
        self.a = a
        self.provider = self.spawn(Provider(f"provider-{name}", self.workdir, self.cli_path, self.socket,
                                            self.a_env(user), user))
        return a

    def a_env(self, user=None):
        user = user or self.user
        state = Path(self.workdir) / f"state-{user[0]}"
        if not state.exists():
            state.mkdir()
            os.chown(state, *user)
        return {"PATH": "/usr/bin", "HYPRSEAT_AGENT": str(self.agent_path), "XDG_RUNTIME_DIR": str(self.a.runtime),
                "WAYLAND_DISPLAY": str(self.a.runtime / self.a.wayland_display()),
                "HYPRLAND_INSTANCE_SIGNATURE": self.a.signature() or "", "HYPRSEAT_HYPRCTL": str(self.root / "hyprctl"),
                "XDG_STATE_HOME": str(state)}

    def journal_of(self, seat):
        """What the users' sessions at `seat` wrote, in this test."""
        return subprocess.run(["journalctl", "-q", "-o", "cat", "-t", f"seat-hyprseat-{seat}", "--since",
                               f"@{self.began}"], capture_output=True, text=True, errors="replace").stdout

    def agent_log(self, seat):
        try:
            return (self.a.runtime / f"hyprseat-agent-{seat}.log").read_text()
        except (OSError, AttributeError):
            return ""

    def cli(self, *args, user=None, input=None):
        """Runs hyprseat as `user` (default: the invoking user, inside A's session)."""
        uid, gid = user or self.user
        env = self.a_env() if self.a else {"PATH": "/usr/bin"}
        return subprocess.run([str(self.cli_path), "--socket", str(self.socket), *args], capture_output=True, text=True,
                              timeout=120, env=env, user=uid, group=gid, extra_groups=[],
                              input=input if input is not None else "")

    def start_seat(self, seat="e2e", user="mslab14", output="Virtual-2", mouse=0):
        """`output`: one output, or a list of them."""
        outputs = [output] if isinstance(output, str) else output
        args = [x for o in outputs for x in ("--output", o)]
        r = self.cli("start", seat, "--user", user, *args, "--device", self.mice[mouse].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}\n{self.agent_log(seat)}")
        self.seats.append(seat)
        return self.b_proc(user)

    @staticmethod
    def b_proc(user="mslab14"):
        out = subprocess.run(["pgrep", "-u", user, "-x", "Hyprland"], capture_output=True, text=True).stdout.split()
        return int(out[0]) if out else None

    @staticmethod
    def session_props(session):
        out = subprocess.run(["loginctl", "show-session", session], capture_output=True, text=True)
        if out.returncode != 0:
            return {}
        return dict(line.split("=", 1) for line in out.stdout.splitlines() if "=" in line)

    @staticmethod
    def environ(pid):
        return dict(kv.split("=", 1) for kv in Path(f"/proc/{pid}/environ").read_text().split("\0") if "=" in kv)

    def as_seat_user(self, user, *args, check=True):
        """Runs hyprseat as `user`, in their seat's session (as their panel does)."""
        pw = pwd.getpwnam(user)
        runtime = Path(f"/run/user/{pw.pw_uid}")
        sig = next((p.name for p in (runtime / "hypr").iterdir() if (p / ".socket.sock").exists()), "")
        env = {"PATH": "/usr/bin", "XDG_RUNTIME_DIR": str(runtime), "HYPRLAND_INSTANCE_SIGNATURE": sig,
               "HYPRSEAT_HYPRCTL": str(self.root / "hyprctl"), "HOME": pw.pw_dir}
        r = subprocess.run([str(self.cli_path), "--socket", str(self.socket), *args], capture_output=True, text=True,
                           timeout=30, env=env, user=pw.pw_uid, group=pw.pw_gid, extra_groups=[])
        if check:
            self.assertEqual(r.returncode, 0, r.stderr)
        return r

    @staticmethod
    def b_hyprctl(*args, user="mslab14"):
        runtime = Path(f"/run/user/{pwd.getpwnam(user).pw_uid}")
        sig = next((p.name for p in (runtime / "hypr").iterdir() if (p / ".socket.sock").exists()), None)
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), HYPRLAND_INSTANCE_SIGNATURE=sig or "")
        out = subprocess.run([str(harness.HYPRCTL), *args], env=env, capture_output=True, text=True, timeout=10)
        return out.stdout

    def b_mice(self, user):
        try:
            return {m["name"] for m in json.loads(self.b_hyprctl("-j", "devices", user=user))["mice"]}
        except (ValueError, KeyError, StopIteration, OSError):
            return None

    def b_keyboard(self, user="mslab14", keyboard=KEYBOARD):
        """Whether Caps Lock is on for `user`'s compositor, on `keyboard`; None if it has none."""
        try:
            found = json.loads(self.b_hyprctl("-j", "devices", user=user))["keyboards"]
        except (ValueError, KeyError, StopIteration, OSError):
            return None
        name = "".join([keyboard[0], *keyboard[4:5]]).lower().replace(" ", "-")
        return next((k["capsLock"] for k in found if k["name"] == name), None)

    def b_keyboards(self, user="mslab14"):
        try:
            return {k["name"] for k in json.loads(self.b_hyprctl("-j", "devices", user=user))["keyboards"]}
        except (ValueError, KeyError, StopIteration, OSError):
            return set()

    @staticmethod
    def rules(seat):
        return RULES / f"72-seat-hyprseat-{seat}.rules"

    def test_a_seat_with_the_output_and_the_mouse_then_everything_back(self):
        # their own language: not the computer's, nor a part of it (`Daemon.language`)
        self.in_home("mslab14", ".config/locale.conf", "LANG=C.utf8\nLC_TIME=C.utf8\n")
        a = self.start_a()
        v2 = self.pipes[1]
        b = self.start_seat()
        self.assertIsNotNone(b)
        self.assertEqual(os.stat(f"/proc/{b}").st_uid, pwd.getpwnam("mslab14").pw_uid)
        groups = Path(f"/proc/{b}/status").read_text().split("Groups:")[1].split("\n")[0].split()
        self.assertEqual(groups, [], "B has supplementary groups")
        # supervised, B has a watchdog (the daemon): no start-hyprland warning (Hyprland patch 0007)
        # What it writes is in the journal, as its user's: not in a file of root's, which has no end
        wait_for(lambda: "Hyprland" in self.journal_of("e2e"), 10, "B's log")
        self.assertNotIn("without start-hyprland", self.journal_of("e2e"))
        self.assertEqual((self.run_dir / "seat-hyprseat-e2e.log").read_text(), "")

        # B runs in a logind session of its own, with the usual runtime directory
        env = self.environ(b)
        # and with what a login gives anywhere: their shell and what it sets (Arch's /etc/profile reads
        # their language, and adds to PATH), their home to start in
        self.assertEqual({k: v for k, v in env.items() if k.startswith(("LANG", "LC_"))},
                         {"LANG": "C.utf8", "LC_TIME": "C.utf8"})
        self.assertEqual(env.get("SHELL"), "/bin/bash")
        self.assertIn("/usr/local/sbin", env["PATH"].split(":"))
        self.assertEqual(os.readlink(f"/proc/{b}/cwd"), pwd.getpwnam("mslab14").pw_dir)
        self.assertEqual(env.get("XDG_RUNTIME_DIR"), f"/run/user/{pwd.getpwnam('mslab14').pw_uid}")
        session = env.get("XDG_SESSION_ID")
        self.assertTrue(session, "B has no logind session")
        props = self.session_props(session)
        self.assertEqual((props.get("Name"), props.get("Type"), props.get("Class")), ("mslab14", "wayland", "user"))

        self.assertRegex(self.cli("status").stdout, r"e2e\s+running\s+Virtual-2\s+user mslab14")
        wait_for(lambda: self.master.scanout(v2), 10, "B scanning out on Virtual-2")
        self.assertNotIn("Virtual-2", [m for m, on in a.monitors().items() if on])

        mouse = self.mice[0]
        wait_for(lambda: mouse.name in (self.b_mice("mslab14") or ()), 10, "B to list the mouse")
        before = self.b_hyprctl("cursorpos")
        mouse.move()
        wait_for(lambda: self.b_hyprctl("cursorpos") != before, 5, "B's cursor to move")

        # the service may have files for many seats open; the programs of a seat (its compositor gives
        # them what it was started with) as many as anywhere
        self.assertEqual(self.files_allowed(self.daemon.proc.pid), 16384)
        self.b_hyprctl("eval", 'hl.exec_cmd("exec sleep 613")')
        sleeps = lambda: subprocess.run(["pgrep", "-u", "mslab14", "-fx", "sleep 613"], capture_output=True,
                                        text=True).stdout.split()
        wait_for(sleeps, 10, "a program in B")
        self.assertEqual(self.files_allowed(sleeps()[0]), 1024)

        r = self.cli("stop", "e2e")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIsNone(self.b_proc(), "B still running")
        self.assertIn("no secondary seats", self.cli("status").stdout)
        wait_for(lambda: self.session_props(session).get("State") in (None, "closing"), 10, "B's session to close")
        self.assertFalse(self.rules("e2e").exists())
        wait_for(lambda: self.master.lessees() == [], 10, "the lease to end")

    def test_a_desktop_that_does_not_end_leaves_nothing_behind(self):
        """Its user's programs end with the seat, those that left its process group too: also when the
        compositor hangs, and when what should end the session hangs with it."""
        self.start_a()
        took = {}
        for hung in ("compositor", "helper"):
            with self.subTest(hung):
                b = self.start_seat()
                session = self.environ(b)["XDG_SESSION_ID"]
                left = self.left_in_the_session_of(b)
                helper = int(Path(f"/proc/{b}/stat").read_text().rsplit(")", 1)[1].split()[1])
                os.kill(b, signal.SIGSTOP)
                if hung == "helper":
                    os.kill(helper, signal.SIGSTOP)
                since = time.monotonic()
                r = self.cli("stop", "e2e")
                self.assertEqual(r.returncode, 0, r.stderr)
                took[hung] = time.monotonic() - since
                self.assertLess(took[hung], 9)
                self.assertIsNotNone(left.wait(5))
                self.assertIsNone(self.b_proc())
                wait_for(lambda: self.session_props(session).get("State") is None, 15, "their session to close")
        self.assert_nothing_left()
        # the helper does not wait to be ended itself (5 s): then nobody would close the session
        self.assertLess(took["compositor"] + 1.5, took["helper"])

    def test_n_seats_at_once(self):
        import drm

        n = min(len(self.users), len(self.mice))
        if n < 2:
            self.skipTest(f"needs two test accounts and two test mice at least (users: {self.users})")
        a = self.start_a(outputs=n + 1)
        seats = [(f"e2e{i + 1}", self.users[i], f"Virtual-{i + 2}", i) for i in range(n)]
        procs = {}
        for seat, user, output, mouse in seats:
            procs[seat] = self.start_seat(seat, user, output, mouse)
            self.assertIsNotNone(procs[seat], seat)

        status = self.cli("status").stdout
        for seat, user, output, _ in seats:
            self.assertRegex(status, rf"{seat}\s+running\s+{output}\s+user {user}")
        for i, (seat, user, output, mouse) in enumerate(seats):
            wait_for(lambda i=i: self.master.scanout(self.pipes[i + 1]), 10, f"{seat} scanning out on {output}")
            # its own mouse and nobody else's
            wait_for(lambda u=user, m=mouse: self.b_mice(u) == {self.mice[m].name}, 10, f"{seat} to list only its mouse")
        self.assertEqual([m for m, on in a.monitors().items() if on], ["Virtual-1"])
        self.assertEqual(len(self.master.lessees()), n)

        # each mouse moves its own seat's cursor only
        for seat, user, _, mouse in seats:
            before = {u: self.b_hyprctl("cursorpos", user=u) for _, u, _, _ in seats}
            self.mice[mouse].move()
            wait_for(lambda u=user: self.b_hyprctl("cursorpos", user=u) != before[u], 5, f"{seat}'s cursor to move")
            time.sleep(0.2)
            for _, other, _, _ in seats:
                if other != user:
                    self.assertEqual(self.b_hyprctl("cursorpos", user=other), before[other], f"{other} moved with {seat}'s mouse")

        # a monitor of one goes and comes back: it is still that seat's
        first, rest = seats[0], seats[1:]
        seat, user, output, _ = rest[0]
        connector = VKMS / "connectors/connector2"
        connector.joinpath("status").write_text("2")
        wait_for(lambda: output not in (self.b_outputs(user) or {output}), 10, f"{seat} to lose {output}")
        connector.joinpath("status").write_text("1")
        wait_for(lambda: self.b_outputs(user) == {output} and self.master.lit(self.pipes[2].crtc), 10, f"{seat} to show on {output} again")

        # stopping one leaves the others as they were
        with drm.keeps_its_signal(self.master, self.pipes[2]):
            self.assertEqual(self.cli("stop", first[0]).returncode, 0)
            wait_for(lambda: len(self.master.lessees()) == n - 1, 10, "one lease to end")
            time.sleep(1.5)  # the main desktop has turned off what was left on that one's screen
        self.assertIsNone(self.b_proc(first[1]))
        self.assertFalse(self.rules(first[0]).exists())
        for seat, user, _, _ in rest:
            self.assertEqual(self.b_proc(user), procs[seat], f"{seat} restarted or died")
            self.assertTrue(self.rules(seat).exists())
        for i, (seat, _, output, _) in enumerate(rest, start=1):
            self.assertTrue(self.master.scanout(self.pipes[i + 1]), f"{seat} stopped showing on {output}")

        for seat, user, _, _ in rest:
            self.assertEqual(self.cli("stop", seat).returncode, 0)
        self.assertIn("no secondary seats", self.cli("status").stdout)
        self.assertEqual(list(RULES.glob("72-seat-hyprseat-e2e*.rules")), [])
        wait_for(lambda: self.master.lessees() == [], 10, "every lease to end")

    def test_refusals(self):
        self.start_a()
        gadget = self.mice[0].id
        mslab14 = ids("mslab14")
        cases = [
            (("start", "e2e", "--user", "root", "--output", "Virtual-2", "--device", gadget), None, "policy: user"),
            (("start", "e2e", "--user", "mslab14", "--output", "Virtual-2", "--device", "3-99:1234:5678"), None,
             "no port 3-99"),
            (("start", "E2E", "--user", "mslab14", "--output", "Virtual-2", "--device", gadget), None, "bad seat name"),
            (("start", "e2e", "--user", "mslab14", "--output", "Virtual-2", "--device", gadget), mslab14, "policy: admin"),
        ]
        for args, user, why in cases:
            r = self.cli(*args, user=user)
            self.assertNotEqual(r.returncode, 0, args)
            self.assertIn(why, r.stderr, args)
        self.assertIsNone(self.b_proc())
        self.assertFalse(self.rules("e2e").exists())

        # someone else's seat cannot be stopped by them
        self.start_seat()
        r = self.cli("stop", "e2e", user=mslab14)
        self.assertIn("belongs to someone else", r.stderr)
        self.assertIsNotNone(self.b_proc())
        # a seat, an output, a device and a user belong to one seat at a time
        taken = [
            ("e2e", "mslab14", "Virtual-2", gadget, "already exists"),
            ("other", "mslab14", "Virtual-3", gadget, "already"),
            ("other", "mslab14", "Virtual-2", gadget, "already belongs"),
        ]
        if len(self.mice) > 1:
            taken.append(("other", "mslab14", "Virtual-3", self.mice[1].id, "already runs seat"))
        for seat, user, output, device, why in taken:
            r = self.cli("start", seat, "--user", user, "--output", output, "--device", device)
            self.assertIn(why, r.stderr, (seat, user, output, device))

    # --- crashes and refusals while a seat is starting: each must leave nothing behind

    def restart_daemon(self, hyprland=B_HYPRLAND, greeter=None, polkit=None, audio=None, panel=False,
                       service=False, bus_policy=None, language=None):
        """Replaces the daemon with one that starts `hyprland` as B (and `greeter` on login screens);
        run as a service of systemd's with a file descriptor store if `service`."""
        self.daemon.stop()
        kind = ServiceDaemon if service else Daemon
        self.daemon = self.spawn(kind(self.workdir, self.socket, self.policy, self.run_dir, self.pam_dir, hyprland,
                                      greeter, polkit, audio, panel, bus_policy, language))

    def fake_b(self, body, interpreter="/bin/sh", name="hyprseat-fake-b"):
        """A compositor that misbehaves: a script the secondary user can run."""
        path = self.root / name
        path.write_text(f"#!{interpreter}\n{body}\n")
        path.chmod(0o755)
        return path

    def slow_b(self):
        """The real compositor, on a computer where it takes long to start."""
        return self.fake_b(f'sleep 2\nexec {B_HYPRLAND} "$@"', name="hyprseat-fake-b-slow")

    def dumps_core(self, p):
        """Ends `p` by an abort, as a panic does: whether the kernel gave its core to be kept."""
        resource.prlimit(p.pid, resource.RLIMIT_CORE, (0, 0))  # known, not stored
        p.send_signal(signal.SIGABRT)
        end = wait_for(lambda: os.waitid(os.P_PID, p.pid, os.WEXITED | os.WNOWAIT | os.WNOHANG), 20, "it to end")
        p.wait(1)
        self.assertEqual(end.si_status, signal.SIGABRT)
        return end.si_code == os.CLD_DUMPED

    def assert_no_core(self, p):
        """`p`, a program that passes secrets on, ends by an abort without a core dump."""
        dumped = self.dumps_core(p)
        with self.subTest("no core dump"):
            if not self.dumps_core(subprocess.Popen(["sleep", "60"])):
                self.skipTest("no program's core dump would show here: kernel.core_pattern names a file")
            self.assertFalse(dumped, "it dumped core")

    def in_home(self, user, path, text):
        """A file of `user`'s at home, until the test ends."""
        at = Path(pwd.getpwnam(user).pw_dir) / path
        before = at.read_text() if at.exists() else None
        self.addCleanup(lambda: at.unlink() if before is None else at.write_text(before))
        if not at.parent.exists():
            at.parent.mkdir()
            os.chown(at.parent, *ids(user))
        at.write_text(text)
        os.chown(at, *ids(user))

    @staticmethod
    def files_allowed(pid):
        """How many files a process may have open."""
        lines = Path(f"/proc/{pid}/limits").read_text().splitlines()
        return int(next(l for l in lines if l.startswith("Max open files")).split()[3])

    def left_in_the_session_of(self, b):
        """A program of B's user that left B's process group, in their session as those are."""
        session = self.environ(b)["XDG_SESSION_ID"]
        scope = Path("/sys/fs/cgroup") / Path(f"/proc/{b}/cgroup").read_text().strip()[len("0::/"):]
        self.assertEqual(scope.name, f"session-{session}.scope")
        user = os.stat(f"/proc/{b}")
        left = subprocess.Popen(["sleep", "600"], user=user.st_uid, group=user.st_gid, extra_groups=[],
                                start_new_session=True)
        self.addCleanup(left.kill)
        (scope / "cgroup.procs").write_text(str(left.pid))
        return left

    def assert_nothing_left(self, seat="e2e"):
        self.assertIn("no secondary seats", self.cli("status").stdout)
        self.assertFalse(self.rules(seat).exists(), "input left isolated")
        wait_for(lambda: self.master.lessees() == [], 10, "no lease left")
        # back on the primary seat: tags, permissions and the invoking user's ACL
        # (the rule goes before the device re-enumerates: wait for the device too)
        check = lambda: test_input.tool("check-released", f"seat-hyprseat-{seat}", self.mice[0].id,
                                        check=False).returncode == 0
        wait_for(check, 15, "the mouse to be back on the primary seat")

    def failed_start(self, why):
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(why, r.stderr)
        return r

    def test_b_dying_at_startup_undoes_the_seat(self):
        self.restart_daemon(self.fake_b("exit 1"))
        self.start_a()
        self.failed_start("did not start")
        self.assert_nothing_left()

    def test_b_never_saying_hello_times_out_and_undoes_the_seat(self):
        self.restart_daemon(self.fake_b("exec sleep 600"))
        self.start_a()
        t0 = time.monotonic()
        self.failed_start("did not start")
        self.assertLess(time.monotonic() - t0, 30)
        self.assert_nothing_left()
        wait_for(lambda: subprocess.run(["pgrep", "-u", "mslab14", "-f", "hyprseat-fake-b"]).returncode != 0, 10,
                 "the hung compositor to be killed")

    def test_a_desktop_that_was_stuck_goes_on(self):
        """A desktop that answers nothing for longer than the service waits (10 s: a computer out of
        breath, a slow plugin) is not ended for it. Once it is back it has what changed meanwhile: its
        screen taken back and given again, its mouse replugged."""
        a = self.start_a()
        b = self.start_seat()
        mouse = self.mice[0]
        wait_for(lambda: self.b_outputs() == {"Virtual-2"} and self.b_mice("mslab14") == {mouse.name}, 15,
                 "B to have its screen and its mouse")
        os.kill(b, signal.SIGSTOP)
        try:
            a.eval('hl.monitor({ output = "Virtual-2", leasable = false })')
            time.sleep(11)
            self.replug(mouse)
            time.sleep(4)
            self.assertIn("waiting", self.cli("status").stdout, self.daemon.tail(20))
        finally:
            os.kill(b, signal.SIGCONT)
        wait_for(lambda: "the compositor answers again" in self.daemon.tail(20), 10, "B's late answers")
        a.eval('hl.monitor({ output = "Virtual-2", leasable = true })')
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, lambda: f"B to have its screen again\n{self.daemon.tail(20)}")
        wait_for(lambda: self.b_mice("mslab14") == {mouse.name}, 10, lambda: f"B to have its mouse again\n{self.daemon.tail(20)}")
        before = self.b_hyprctl("cursorpos")
        # up and to the left: it may be in the corner where the screen's return put it
        mouse.move(-20, -10)
        wait_for(lambda: self.b_hyprctl("cursorpos") != before, 5, "B's cursor to move")
        self.assertEqual(self.b_proc(), b, "B lived through it all")

    def test_a_desktop_that_hangs_ends_at_once(self):
        """Stopping its seat waits for it only as long as for any other (5 s), not for its answers."""
        self.start_a()
        b = self.start_seat()
        os.kill(b, signal.SIGSTOP)
        since = time.monotonic()
        r = self.cli("stop", "e2e")
        took = time.monotonic() - since
        self.assertEqual(r.returncode, 0, r.stderr)
        self.seats.remove("e2e")
        self.assertLess(took, 9, self.daemon.tail(20))
        self.assertIsNone(self.b_proc())
        self.assert_nothing_left()

    def test_a_refusing_the_lease_undoes_the_seat(self):
        self.start_a(config='hl.config({ ecosystem = { enforce_permissions = true } })\n'
                            'hl.permission(".*/hyprseat-lease-agent", "drm-lease", "deny")\n')
        self.failed_start("refused to lease")
        self.assertIsNone(self.b_proc())
        self.assert_nothing_left()

    def test_a_card_a_seat_cannot_draw_on_undoes_the_seat(self):
        # VKMS as it is, without what setUp grants: its compositor ends as it is given the lease
        subprocess.run(["setfacl", "-x", "u:mslab14", self.card], check=True)
        self.start_a()
        self.failed_start("a seat cannot use Virtual-2")
        self.assertIsNone(self.b_proc())
        self.assert_nothing_left()

    def test_a_daemon_killed_while_a_seat_starts_is_recovered(self):
        self.restart_daemon(self.fake_b("exec sleep 600"))
        self.start_a()
        cli = subprocess.Popen([str(self.cli_path), "--socket", str(self.socket), "start", "e2e", "--user", "mslab14",
                                "--output", "Virtual-2", "--device", self.mice[0].id], env=self.a_env(), user=self.user[0],
                               group=self.user[1], extra_groups=[], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        # killed between isolating the input and the compositor's hello
        wait_for(lambda: self.rules("e2e").exists(), 10, "the seat to isolate its input")
        self.daemon.kill()
        self.daemon.proc.wait()
        _, err = cli.communicate(timeout=30)
        self.assertNotEqual(cli.returncode, 0)
        self.assertIn("hung up", err)
        self.assertTrue(self.rules("e2e").exists(), "isolation is what outlives the daemon")
        self.restart_daemon()
        self.assert_nothing_left()

    def test_no_seat_without_a_display_provider(self):
        self.start_a()
        self.provider.stop()
        # the daemon learns of it when it asks
        self.failed_start("display provider")
        self.assert_nothing_left()

    def b_outputs(self, user="mslab14"):
        try:
            return {m["name"] for m in json.loads(self.b_hyprctl("-j", "monitors", user=user))}
        except (ValueError, KeyError, StopIteration, OSError, TypeError):
            return None

    def test_b_outlives_a_and_gets_its_output_back(self):
        a = self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
        # A crashes; its provider ends with it, the agent with its Wayland connection
        a.kill()
        a.proc.wait()
        wait_for(lambda: not self.provider.alive(), 10, "the provider to end with A")
        wait_for(lambda: re.search(r"e2e\s+waiting", self.cli("status").stdout), 15, "the seat to wait for its output")
        self.assertEqual(self.b_proc(), b, "B must survive A")
        wait_for(lambda: "Virtual-2" not in (self.b_outputs() or {"Virtual-2"}), 10, "B to run headless")
        # A's death closes its DRM master, and the kernel revokes its leases with it; here the test
        # holds A's master (A got a copy of it), so the test does what the kernel would
        for lessee in self.master.lessees():
            self.master.revoke(lessee)
        # it asks by itself: then, 5 s later, 10 s after that, and only 20 s after the third time
        wait_for(lambda: "waiting for Virtual-2" in self.daemon.tail(20), 10, "the seat to ask, with nobody there")
        time.sleep(16)
        # A is back, with a provider: B gets an output again, told that there is one
        self.start_a(name="A2")
        since = time.monotonic()
        wait_for(lambda: re.search(r"e2e\s+running", self.cli("status").stdout), 25, "the seat to get its output back")
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2 again")
        self.assertLess(time.monotonic() - since, 10, "it asked only by itself")
        self.assertEqual(self.b_proc(), b)
        self.assertEqual(self.b_mice("mslab14"), {self.mice[0].name}, "B keeps its mouse throughout")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def revoke_leases(self):
        """What the kernel does when a lender's DRM master closes (here the test holds it)."""
        for lessee in self.master.lessees():
            self.master.revoke(lessee)

    def test_an_admin_puts_the_login_screen_on_hyprseat_and_back(self):
        """`login-screen on` writes SDDM's drop-in and makes its account a lender, together; `off`
        undoes both. Admins only, and never over a drop-in that is not Hyprseat's."""
        lender = "mslab16"
        self.policy.write_text(self.policy.read_text().replace(f"user = {lender}\n", ""))
        self.restart_daemon()
        dropin = self.workdir / "sddm.conf.d" / "hyprseat.conf"
        compositor = self.root / "hyprseat-login-compositor"
        self.assertIn("off", self.cli("login-screen").stdout)
        # not installed: nothing written
        r = self.cli("login-screen", "on")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("install Hyprseat", r.stderr)
        self.assertFalse(dropin.exists())
        compositor.write_text("#!/bin/sh\n")
        compositor.chmod(0o755)
        # nor where nothing would read it: the display manager is another
        manager = self.workdir / "display-manager.service"
        manager.symlink_to("/usr/lib/systemd/system/gdm.service")
        r = self.cli("login-screen", "on")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("systemctl enable --force sddm", r.stderr)
        self.assertFalse(dropin.exists())
        self.assertNotIn("lender", self.cli("policy").stdout)
        manager.unlink()
        manager.symlink_to("/usr/lib/systemd/system/sddm.service")
        # not for a user
        r = self.cli("login-screen", "on", user=ids("mslab15"))
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse(dropin.exists())
        r = self.cli("login-screen", "on")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"CompositorCommand={compositor}", dropin.read_text())
        self.assertIn(f"lender = {lender}", self.cli("policy").stdout)
        self.assertIn("on:", self.cli("login-screen").stdout)
        self.assertIn("the login screen is Hyprseat's", self.daemon.tail(5))
        # another display manager takes SDDM's place: it is on and lends nothing, and it still goes off
        manager.unlink()
        manager.symlink_to("/usr/lib/systemd/system/gdm.service")
        for said in (self.cli("login-screen").stdout, self.cli("doctor").stdout):
            self.assertIn("on, but it lends nothing: this computer's display manager is not SDDM", said)
        r = self.cli("login-screen", "off")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(dropin.exists())
        self.assertNotIn("lender", self.cli("policy").stdout)
        manager.unlink()
        manager.symlink_to("/usr/lib/systemd/system/sddm.service")
        # someone else's drop-in stays, and so does the policy
        dropin.write_text("[General]\nDisplayServer=x11\n")
        r = self.cli("login-screen", "on")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("left alone", r.stderr)
        self.assertEqual(dropin.read_text(), "[General]\nDisplayServer=x11\n")
        self.assertNotIn("lender", self.cli("policy").stdout)

    def test_the_login_screen_lends_while_nobody_is_signed_in(self):
        """seat0's login screen (policy: lender) lends a seat its screen; signing in hands it over
        to the admin's desktop, signing out back to the login screen. Neither had it leasable."""
        lender = "mslab16"
        self.policy.write_text(self.policy.read_text().replace(f"user = {lender}\n", "") + f"lender = {lender}\n")
        self.restart_daemon()
        # nobody is signed in: the login screen lends
        login = self.start_a(name="login", user=ids(lender), leasable=False)
        wait_for(lambda: f"the login screen ({ids(lender)[0]}) lends screens" in self.daemon.tail(20), 10,
                 "the daemon to take the login screen as a lender")
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2, from the login screen")
        self.assertFalse(login.monitors().get("Virtual-2"), "Virtual-2 left the login screen")
        # the lender lends, and that is all it may do
        r = self.cli("start", "x", "--user", "mslab15", "--output", "Virtual-3", user=ids(lender))
        self.assertNotEqual(r.returncode, 0)
        # someone signs in: the login screen goes (its leases with it), their desktop comes
        login.kill()
        login.proc.wait()
        self.revoke_leases()
        wait_for(lambda: re.search(r"e2e\s+waiting", self.cli("status").stdout), 15, "the seat to wait")
        a = self.start_a(name="desktop", leasable=False)
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2, from the desktop")
        self.assertFalse(a.monitors().get("Virtual-2"), "the seat's screen is not on the desktop")
        # they sign out: back to the login screen
        a.kill()
        a.proc.wait()
        self.revoke_leases()
        self.start_a(name="login2", user=ids(lender), leasable=False)
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2 again, from the login screen")
        self.assertEqual(self.b_proc(), b, "B lived through it all")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        self.assert_nothing_left()

    def test_a_seat_runs_on_the_outputs_it_has_and_takes_the_others_as_they_come(self):
        import drm

        # Virtual-3 is the seat's too, but unplugged when it starts
        self.start_a(config='hl.monitor({ output = "Virtual-3", leasable = true })\n')
        b = self.start_seat(output=["Virtual-2", "Virtual-3"])
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
        self.assertRegex(self.cli("status").stdout, r"e2e\s+running\s+Virtual-2,Virtual-3\s+user mslab14")
        # plugged in: B shows both, through one lease (a new one, which the first screen does not notice)
        with drm.keeps_its_signal(self.master, self.pipes[1]):
            self.plug(3)
            wait_for(lambda: self.b_outputs() == {"Virtual-2", "Virtual-3"}, 20, "B to show Virtual-2 and Virtual-3")
            wait_for(lambda: len(self.master.lessees()) == 1, 10, "one lease")
        self.assertEqual(self.a.monitors().get("Virtual-3"), False, "not on A's desktop")
        # unplugged again: B keeps Virtual-2 (the compositor drops the connector from the lease's
        # outputs; the lease, with both connectors, stays)
        connector = VKMS / "connectors/connector2"
        connector.joinpath("status").write_text("2")
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B to keep Virtual-2 alone")
        wait_for(lambda: re.search(r"e2e\s+running", self.cli("status").stdout), 10, "the seat to run")
        # and plugged in again: both once more
        connector.joinpath("status").write_text("1")
        wait_for(lambda: self.b_outputs() == {"Virtual-2", "Virtual-3"}, 20, "B to show Virtual-3 again")
        wait_for(lambda: len(self.master.lessees()) == 1, 10, "one lease")
        self.assertEqual(self.a.monitors().get("Virtual-3"), False, "not on A's desktop")
        self.assertEqual(self.b_proc(), b, "B must live through it all")
        # an output of a seat is no other seat's
        r = self.cli("start", "e2e2", "--user", "mslab14", "--output", "Virtual-3", "--device", self.mice[0].id)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("Virtual-3 already belongs to seat seat-hyprseat-e2e", r.stderr)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_a_seat_with_screens_on_two_graphics_cards(self):
        if not self.card2:
            self.skipTest("no second VKMS device (sudo tests/e2e/vkms.sh up)")
        import drm

        master2 = drm.Master(self.card2)
        self.addCleanup(master2.close)
        w1 = master2.pipes()[0].name  # the second card's first screen
        self.start_a(config=f'hl.monitor({{ output = "{w1}", leasable = true }})\n', master2=master2)
        b = self.start_seat(output=["Virtual-2", w1])
        # a lease of each card, in B: the first card's draws, the second card comes like a hotplugged
        # one. (Its screen does not show on VKMS: a second card shows what the first draws through a
        # copy, which needs an EGL device of the card; the physical test sees it, see
        # test_lease.TwoCards.assert_shows2.)
        wait_for(lambda: len(self.master.lessees()) == 1 and len(master2.lessees()) == 1, 15, "a lease on each card")
        wait_for(lambda: f"Starting backend for {self.card2}" in self.b_log(), 15, "B to take the second card")
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B to show Virtual-2")
        self.assertRegex(self.cli("status").stdout, rf"e2e\s+running\s+Virtual-2,{w1}\s+user mslab14")
        self.assertEqual(self.a.monitors().get(w1), False, "not on A's desktop")

        # A takes the second card's screen back: only that card's lease ends
        self.a.eval(f'hl.monitor({{ output = "{w1}", leasable = false }})')
        wait_for(lambda: master2.lessees() == [], 10, "the second card's lease to end")
        self.assertEqual(len(self.master.lessees()), 1)
        self.assertEqual(self.b_outputs(), {"Virtual-2"})
        # and lends it again: leased again, to the same B
        self.a.eval(f'hl.monitor({{ output = "{w1}", leasable = true }})')
        wait_for(lambda: len(master2.lessees()) == 1, 15, "the second card leased again")
        self.assertEqual(self.b_proc(), b, "B must live through it all")
        self.assertIn("e2e", self.cli("status").stdout)

        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        wait_for(lambda: master2.lessees() == [], 10, "the second card's lease to end")
        self.assert_nothing_left()

    def test_a_seats_layout_is_put_in_its_desktop_and_kept(self):
        self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B to show Virtual-2")
        expect = self.watcher()

        def v2():
            mons = json.loads(self.b_hyprctl("-j", "monitors") or "[]")
            m = next((m for m in mons if m["name"] == "Virtual-2"), None)
            return m and (m["x"], m["y"], m["scale"], m["transform"])
        theirs = v2()  # where mslab14's configuration puts it

        # an admin places the seat's screen: in B at once
        r = self.cli("layout", "e2e", "Virtual-2", "--at", "500x300", "--scale", "2", "--rotate", "90")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("kept: preferred at 500x300, scale 2, rotated 90", r.stdout)
        wait_for(lambda: v2() == (500, 300, 2.0, 1), 10, lambda: f"B to put Virtual-2 there (it has {v2()})")
        expect("layouts")
        # B's configuration reloaded drops runtime rules: the daemon puts it again
        self.b_hyprctl("reload")
        wait_for(lambda: v2() == (500, 300, 2.0, 1), 10, lambda: f"the layout back after a reload (B has {v2()})")
        # the user signed in there changes their own seat's; someone else may not
        self.assertEqual(self.as_seat_user("mslab14", "layout", "e2e", "Virtual-2", "--scale", "1").returncode, 0)
        wait_for(lambda: v2() == (500, 300, 1.0, 1), 10, lambda: f"B to take the seat user's change (it has {v2()})")
        other = pwd.getpwnam("mslab15")
        r = self.cli("layout", "e2e", "Virtual-2", "--at", "0x0", user=(other.pw_uid, other.pw_gid))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("not your seat", r.stderr)
        self.assertNotEqual(self.cli("layout", "e2e", "Virtual-2", "--mode", "800x600\" }").returncode, 0)
        # whether B can say which screens its configuration places (Hyprland 0009) is said
        status = self.cli("layout", "e2e").stdout
        if (self.b_hyprctl("-j", "monitorrules") or "").strip().startswith("["):
            self.assertNotIn("cannot say", status)
        else:
            self.assertIn("cannot say which screens its configuration places", status)
        # forgotten: where B's configuration puts it again
        self.assertEqual(self.cli("layout", "e2e", "Virtual-2", "--forget").returncode, 0)
        wait_for(lambda: v2() == theirs, 10, lambda: f"B to place Virtual-2 as its configuration says, {theirs} (it has {v2()})")
        self.assertEqual(self.cli("layout", "e2e", "Virtual-2", "--at", "100x0").returncode, 0)
        wait_for(lambda: v2() and v2()[0] == 100, 10, "placed again")
        self.assertEqual(self.b_proc(), b, "B lives through it all")
        # kept when the seat stops, for the next time
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        out = self.cli("layout", "e2e").stdout
        self.assertIn("e2e is not running", out)
        self.assertIn("Virtual-2\tkept: preferred at 100x0, scale auto, rotated 0\tnow: -", out)
        self.assert_nothing_left()

    def test_a_seats_layout_is_put_at_its_login_screen_too(self):
        self.greeter_daemon()
        self.start_a()
        # kept before the seat starts: put as its login screen comes
        r = self.cli("layout", "e2e", "Virtual-2", "--at", "500x300", "--scale", "2", "--rotate", "90")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("e2e is not running: the layout is put when it starts", self.cli("layout", "e2e").stdout)
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        wait_for(lambda: self.b_outputs(GREETER) == {"Virtual-2"}, 15, "the login screen to show Virtual-2")

        def v2():
            mons = json.loads(self.b_hyprctl("-j", "monitors", user=GREETER) or "[]")
            m = next((m for m in mons if m["name"] == "Virtual-2"), None)
            return m and (m["x"], m["y"], m["scale"], m["transform"])
        wait_for(lambda: v2() == (500, 300, 2.0, 1), 10, lambda: f"the login screen to put Virtual-2 there (it has {v2()})")
        # changed while it shows: at once
        self.assertEqual(self.cli("layout", "e2e", "Virtual-2", "--scale", "1").returncode, 0)
        wait_for(lambda: v2() == (500, 300, 1.0, 1), 10, lambda: f"the login screen to take the change (it has {v2()})")
        status = self.cli("layout", "e2e").stdout
        self.assertNotIn("not running", status)
        self.assertRegex(status, r"Virtual-2\tkept: preferred at 500x300, scale 1, rotated 90\tnow: \S+ at 500x300")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        self.assert_nothing_left()

    def test_a_seats_keyboard_at_its_login_screen_and_not_in_a_users_own_desktop(self):
        self.greeter_daemon()
        self.start_a()

        def kb(user):
            got = json.loads(self.b_hyprctl("-j", "getoption", "input:kb_layout", user=user) or "{}")
            var = json.loads(self.b_hyprctl("-j", "getoption", "input:kb_variant", user=user) or "{}")
            return got.get("str"), var.get("str")
        computer = next((l.split("=", 1)[1].strip().strip('"') for l in Path("/etc/vconsole.conf").read_text().splitlines()
                         if l.startswith("XKBLAYOUT=")), "")
        # kept before the seat starts; refused when XKB does not know it
        self.assertIn("no keyboard layout", self.cli("keyboard", "e2e", "klingon").stderr)
        self.assertIn("no variant", self.cli("keyboard", "e2e", "it", "intl").stderr)
        self.assertIn("is not your seat", self.cli("keyboard", "e2e", "de", user=ids("mslab15")).stderr)
        r = self.cli("keyboard", "e2e", "us", "intl")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("kept\tus (intl)", r.stdout)
        self.assertIn("not running", r.stdout)
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        wait_for(lambda: self.b_outputs(GREETER) == {"Virtual-2"}, 15, "the login screen")
        wait_for(lambda: kb(GREETER) == ("us", "intl"), 10, lambda: f"the login screen's keyboard (it has {kb(GREETER)})")
        self.assertIn("its login screen takes it", self.cli("keyboard", "e2e").stdout)
        # changed while it shows: at once; forgotten: the computer's
        self.assertEqual(self.cli("keyboard", "e2e", "de").returncode, 0)
        wait_for(lambda: kb(GREETER) == ("de", ""), 10, lambda: f"the change (it has {kb(GREETER)})")
        if computer:
            self.assertEqual(self.cli("keyboard", "e2e", "--forget").returncode, 0)
            wait_for(lambda: kb(GREETER)[0] == computer, 10, lambda: f"the computer's (it has {kb(GREETER)})")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        # a user's own configuration says its own
        self.assertEqual(self.cli("keyboard", "e2e", "de").returncode, 0)
        self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B")
        theirs = kb("mslab14")
        time.sleep(2)
        self.assertNotEqual(kb("mslab14"), ("de", ""), "the seat's keyboard went into a user's own desktop")
        self.assertEqual(kb("mslab14"), theirs)
        self.assertIn("its user's own configuration", self.cli("keyboard", "e2e").stdout)
        self.assertEqual(self.cli("keyboard", "e2e", "--forget").returncode, 0)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        self.assert_nothing_left()

    def test_someone_without_a_hyprland_configuration_gets_hyprseats_desktop(self):
        if not APP.exists():
            self.skipTest("hyprseat-app is not built")
        # mslab14 without a configuration of their own (put back after the test)
        conf = Path(pwd.getpwnam("mslab14").pw_dir) / ".config/hypr/hyprland.lua"
        aside = conf.with_name("hyprland.lua.e2e-aside")
        conf.rename(aside)
        self.addCleanup(lambda: aside.exists() and aside.replace(conf))
        # every program they start from now on says that this one is missing
        self.in_home("mslab14", ".bash_profile", "export LD_PRELOAD=/nowhere.so\n")
        self.restart_daemon(panel=True)
        self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B to show Virtual-2")
        # it goes to the journal, as theirs, and not to a file of root's: also from the shell that looked
        # for their configuration, or from what a module of PAM's starts with what the helper has
        self.assertEqual(self.environ(b).get("LD_PRELOAD"), "/nowhere.so")
        wait_for(lambda: "/nowhere.so" in self.journal_of("e2e"), 10, "what their programs say")
        self.assertEqual((self.run_dir / "seat-hyprseat-e2e.log").read_text(), "")
        helper = Path(f"/proc/{b}/stat").read_text().rsplit(")", 1)[1].split()[1]
        self.assertEqual([os.readlink(f"/proc/{helper}/fd/{fd}") for fd in (1, 2)], ["/dev/null"] * 2)
        args = Path(f"/proc/{b}/cmdline").read_bytes().split(b"\0")
        self.assertIn(b"--config", args)
        desk = Path(args[args.index(b"--config") + 1].decode())
        self.assertTrue(desk.name.endswith(".desktop.lua"), desk)
        self.assertEqual(desk.stat().st_uid, 0, "root's: the user cannot change what the daemon wrote")
        # its keys, and the computer's keyboard
        binds = {b.get("description") for b in json.loads(self.b_hyprctl("-j", "binds") or "[]")}
        self.assertTrue({"Apps", "Terminal", "Browser", "Lock", "Sign out"} <= binds, binds)
        layout = next((l.split("=", 1)[1].strip().strip('"') for l in Path("/etc/vconsole.conf").read_text().splitlines()
                       if l.startswith("XKBLAYOUT=")), "")
        if layout:
            got = json.loads(self.b_hyprctl("-j", "getoption", "input:kb_layout") or "{}")
            self.assertEqual(got.get("str"), layout)
        # Hyprland wrote no example configuration in their home
        self.assertFalse(conf.exists(), "Hyprland's example was written")
        # the launcher at the start, with an interface that has it
        if Path("/etc/xdg/quickshell/hyprseat/window/Launcher.qml").exists():
            wait_for(lambda: "hyprseat-launcher" in (self.b_hyprctl("layers") or ""), 20, "the launcher at the start")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        self.assert_nothing_left()

    def test_a_screen_its_users_configuration_places_is_left_to_it(self):
        # mslab14's configuration names Virtual-2 (put back as it was after the test)
        conf = Path(pwd.getpwnam("mslab14").pw_dir) / ".config/hypr/hyprland.lua"
        before = conf.read_text()
        self.addCleanup(conf.write_text, before)
        conf.write_text(before + '\nhl.monitor({ output = "Virtual-2", position = "0x0", scale = 1 })\n')
        self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B to show Virtual-2")
        if not (self.b_hyprctl("-j", "monitorrules") or "").strip().startswith("["):
            self.skipTest("this Hyprland cannot say which rules its configuration set (patch 0009)")

        def v2():
            m = next((m for m in json.loads(self.b_hyprctl("-j", "monitors") or "[]") if m["name"] == "Virtual-2"), None)
            return m and (m["x"], m["y"], m["scale"])

        # kept, but not put: the configuration says where it goes
        r = self.cli("layout", "e2e", "Virtual-2", "--at", "500x300", "--scale", "2")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stdout, r"Virtual-2\tkept: preferred at 500x300, scale 2, rotated 0\tnow: \S+ at 0x0, scale 1, "
                                   r"rotated 0\tits user's configuration places it")
        time.sleep(1)
        self.assertEqual(v2(), (0, 0, 1.0))
        # nor after its configuration is reloaded
        self.b_hyprctl("reload")
        time.sleep(1)
        self.assertEqual(v2(), (0, 0, 1.0))
        self.assertNotIn("layout of Virtual-2 put", self.daemon.tail(200))
        self.assertEqual(self.b_proc(), b)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        self.assert_nothing_left()

    def b_log(self, user="mslab14"):
        runtime = Path(f"/run/user/{pwd.getpwnam(user).pw_uid}")
        logs = sorted(runtime.glob("hypr/*/hyprland.log"), key=lambda p: p.stat().st_mtime)
        return logs[-1].read_text(errors="replace") if logs else ""

    def watcher(self, user=None):
        """`hyprseat watch` as `user`: returns a function that waits for an event."""
        uid, gid = user or self.user
        env = self.a_env() if self.a else {"PATH": "/usr/bin"}
        w = subprocess.Popen([str(self.cli_path), "--socket", str(self.socket), "watch"], stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True, env=env, user=uid, group=gid, extra_groups=[])
        self.addCleanup(w.kill)
        seen = []
        threading.Thread(target=lambda: [seen.append(line.strip()) for line in w.stdout], daemon=True).start()

        def expect(event, timeout=10):
            def got():
                if event in seen:
                    seen[:] = [e for e in seen if e != event]  # the others stay for later
                    return True
                return False
            wait_for(got, timeout, f"a {event} event (got {seen})")
        time.sleep(0.5)  # registered before anything changes
        return expect

    def outputs(self):
        """`hyprseat outputs`: {name: (state, seat)}."""
        out = {}
        for line in self.cli("outputs").stdout.splitlines():
            f = line.split("\t")
            out[f[0]] = (f[2], f[4])
        return out

    def test_watchers_hear_what_changes_and_outputs_name_their_seat(self):
        self.start_a(config='hl.monitor({ output = "Virtual-3", leasable = true })\n')
        admin = self.watcher()
        anyone = self.watcher(user=ids("mslab15"))
        outs = self.outputs()
        self.assertEqual(outs["Virtual-2"][1], "-")
        self.assertEqual(outs["Virtual-3"][0], "disconnected")
        self.start_seat(output=["Virtual-2", "Virtual-3"])
        for expect in (admin, anyone):
            expect("seats")
        admin("outputs")
        outs = self.outputs()
        self.assertEqual(outs["Virtual-2"][1], "seat e2e")
        self.assertEqual(outs["Virtual-3"][1], "seat e2e")
        # what changes by itself: a monitor plugged in
        self.plug(3)
        admin("outputs", 15)
        wait_for(lambda: self.outputs()["Virtual-3"][0] == "on", 15, "Virtual-3 on, for the seat")
        # a device moved
        self.assertEqual(self.cli("unassign", self.mice[0].id).returncode, 0)
        admin("devices", 15)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        anyone("seats")
        self.assertEqual(self.outputs()["Virtual-2"][1], "-")

    @staticmethod
    def layers(hyprctl):
        """The namespaces of the layer surfaces a compositor shows (`hyprctl -j layers`)."""
        try:
            data = json.loads(hyprctl) if isinstance(hyprctl, str) else hyprctl
            return [s["namespace"] for mon in (data or {}).values() for level in mon["levels"].values() for s in level]
        except (ValueError, KeyError, TypeError, AttributeError):
            return []

    def test_lend_and_reclaim_a_screen_of_the_desktop(self):
        """A screen goes from A's desktop to a seat and back where it was, with the CLI, as A's user."""
        a = self.start_a(outputs=3)
        # Virtual-3 starts on A's desktop, right of Virtual-1
        a.eval('hl.monitor({ output = "Virtual-3", leasable = false, mode = "1024x768", position = "1920x0", scale = "1" })')
        wait_for(lambda: a.monitors().get("Virtual-3"), 10, "Virtual-3 on A's desktop")
        place = lambda: next(((m["x"], m["y"], m["width"]) for m in a.hyprctl("monitors", "all") if m["name"] == "Virtual-3"), None)
        before = place()
        r = self.cli("lend", "Virtual-3")
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: not a.monitors().get("Virtual-3"), 10, "Virtual-3 off A's desktop")
        # the last screen of the desktop is not lent
        r = self.cli("lend", "Virtual-1")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("only screen", r.stderr)
        self.assertTrue(a.monitors().get("Virtual-1"))
        # a seat takes it, and it is not reclaimed from under the seat
        self.start_seat(output="Virtual-3")
        r = self.cli("reclaim", "Virtual-3")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("stop e2e first", r.stderr)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: self.outputs().get("Virtual-3", ("", ""))[1] == "-", 10, "Virtual-3 free")
        r = self.cli("reclaim", "Virtual-3")
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: a.monitors().get("Virtual-3"), 10, "Virtual-3 back on A's desktop")
        self.assertEqual(place(), before, "Virtual-3 came back elsewhere")

    def test_a_seat_goes_on_when_the_desktop_reads_its_configuration_again(self):
        """`hyprctl reload`, or a configuration saved with autoreload: the seat's screen stays the
        seat's, and comes back where it was when the seat ends."""
        config = 'hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })\n'
        a = self.start_a(leasable=False, config=config)
        wait_for(lambda: a.monitors().get("Virtual-2"), 10, "Virtual-2 on A's desktop")
        place = lambda: {m["name"]: (m["x"], m["y"], m["scale"]) for m in a.hyprctl("monitors", "all")}["Virtual-2"]
        before = place()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
        lessees = self.master.lessees()
        for scale in ("1", "2"):
            a.config.write_text(a.config.read_text().replace('scale = 1 })', f'scale = {scale} }})'))
            self.assertEqual(a.hyprctl("reload", as_json=False).strip(), "ok")
            for _ in range(10):
                self.assertIn("running", self.cli("status").stdout, self.daemon.tail(10))
                self.assertEqual(self.master.lessees(), lessees, "the seat lost its lease")
                self.assertFalse(a.monitors().get("Virtual-2"), "back on A's desktop")
                time.sleep(0.1)
        self.assertEqual((self.b_proc(), self.b_outputs()), (b, {"Virtual-2"}))
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        # stopped, a seat leaves its screens lent (they are one `hyprseat reclaim` away)
        r = self.cli("reclaim", "Virtual-2")
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: a.monitors().get("Virtual-2"), 10, "Virtual-2 back on A's desktop")
        self.assertEqual(place(), before, "Virtual-2 came back elsewhere")

    def test_screens_lent_and_taken_back_come_back_in_order_as_they_were(self):
        """Three screens the configuration places itself (`auto`), the first and the last lent, then
        taken back in the same order: each where it was, and the one in the middle (set by a rule
        naming it by description) keeps what that rule says, not the compositor's defaults."""
        a = self.start_a(outputs=3, leasable=False,
                         config='hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })\n')
        wait_for(lambda: all(a.monitors().get(f"Virtual-{i}") for i in (1, 2, 3)), 10, "three screens on A")
        mons = lambda: {m["name"]: m for m in a.hyprctl("monitors", "all")}
        desc = mons()["Virtual-2"]["description"]
        a.eval(f'hl.monitor({{ output = "desc:{desc}", mode = "preferred", position = "auto", scale = 1, '
               f'cm = "wide", supports_wide_color = 1 }})')
        wait_for(lambda: mons()["Virtual-2"]["colorManagementPreset"] == "wide", 10, "Virtual-2 wide")
        where = lambda: {n: m["x"] for n, m in mons().items() if not m["disabled"]}
        before = where()
        self.assertEqual(sorted(before, key=before.get), ["Virtual-1", "Virtual-2", "Virtual-3"], before)
        for o in ("Virtual-3", "Virtual-1"):
            r = self.cli("lend", o)
            self.assertEqual(r.returncode, 0, r.stderr)
            wait_for(lambda: not a.monitors().get(o), 10, f"{o} lent")
        for o in ("Virtual-3", "Virtual-1"):
            r = self.cli("reclaim", o)
            self.assertEqual(r.returncode, 0, r.stderr)
            wait_for(lambda: a.monitors().get(o), 10, f"{o} back")
        wait_for(lambda: where() == before, 10, lambda: f"the screens where they were: {before}, not {where()}")
        self.assertEqual(mons()["Virtual-2"]["colorManagementPreset"], "wide")

    def test_lending_and_taking_back_screens_leaves_the_others_as_they_were(self):
        """Each screen shows its workspace with its window; the first and the last are lent, then
        taken back: the one in the middle never moves nor changes workspace, the others come back
        with theirs."""
        config = 'hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })\n' + "".join(
            f'hl.window_rule({{ match = {{ class = "w{i}" }}, workspace = "{i} silent" }})\n' for i in (1, 2, 3))
        a = self.start_a(outputs=3, leasable=False, config=config)
        wait_for(lambda: all(a.monitors().get(f"Virtual-{i}") for i in (1, 2, 3)), 10, "three screens on A")
        mons = lambda: {m["name"]: m for m in a.hyprctl("monitors", "all")}
        for i in (1, 2, 3):
            a.hyprctl("dispatch", f'hl.dsp.focus({{ monitor = "Virtual-{i}" }})', as_json=False)
            a.hyprctl("dispatch", f'hl.dsp.focus({{ workspace = "{i}" }})', as_json=False)
            a.eval(f'hl.exec_cmd("foot --app-id=w{i}")')
        wait_for(lambda: len(a.hyprctl("clients")) == 3, 15, "three windows")
        a.hyprctl("dispatch", 'hl.dsp.focus({ monitor = "Virtual-2" })', as_json=False)
        state = lambda: {n: (m["x"], m["activeWorkspace"]["name"], m["focused"]) for n, m in mons().items() if not m["disabled"]}
        wait_for(lambda: state()["Virtual-2"][1:] == ("2", True), 10, "Virtual-2 focused on 2")
        before = state()
        # taken back in the order they were lent, then the other way round
        for back in (("Virtual-3", "Virtual-1"), ("Virtual-1", "Virtual-3")):
            steps = []
            for verb, o in [("lend", "Virtual-3"), ("lend", "Virtual-1")] + [("reclaim", o) for o in back]:
                r = self.cli(verb, o)
                self.assertEqual(r.returncode, 0, r.stderr)
                time.sleep(1.5)
                steps.append((verb, o, state()))
                self.assertEqual(state()["Virtual-2"], before["Virtual-2"], f"Virtual-2 changed: {steps}")
            wait_for(lambda: state() == before, 10, lambda: f"as before: {before}, not {state()} ({steps})")

    def test_show_puts_a_seats_name_on_its_screen(self):
        self.start_a()
        self.start_seat()
        on_b = lambda: self.layers(self.b_hyprctl("-j", "layers"))
        r = self.cli("show", "Virtual-2", "--seconds", "4")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(10)}")
        wait_for(lambda: "hyprseat-overlay" in on_b(), 5, "the overlay on B's screen")
        # and it stays: a card that could not be drawn would be gone by now
        time.sleep(1)
        self.assertIn("hyprseat-overlay", on_b(), self.daemon.tail(5))
        wait_for(lambda: "hyprseat-overlay" not in on_b(), 10, "the overlay gone")
        # the seat's user may too; another user may not
        r = self.cli("show", "Virtual-2", "--seconds", "1", user=ids("mslab14"))
        self.assertEqual(r.returncode, 0, r.stderr)
        r = self.cli("show", "Virtual-2", user=ids("mslab15"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("is not your seat", r.stderr)
        # one of A's own screens: the command shows it there itself
        p = subprocess.Popen([str(self.cli_path), "--socket", str(self.socket), "show", "Virtual-1", "--seconds", "2"],
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=self.a_env(),
                             user=self.user[0], group=self.user[1], extra_groups=[])
        wait_for(lambda: "hyprseat-overlay" in self.layers(self.a.hyprctl("layers")), 5, "the overlay on A's screen")
        out, err = p.communicate(timeout=10)
        self.assertEqual(p.returncode, 0, err)
        r = self.cli("show", "Virtual-9")
        self.assertIn("no output Virtual-9", r.stderr)

    def test_show_lights_a_free_screen_for_a_moment(self):
        self.start_a()
        enabled = lambda: self.outputs()["Virtual-2"][0]
        a_outputs = lambda: sorted(m["name"] for m in (self.a.hyprctl("monitors") or []))
        # the show's, as nobody (a seat's own splash is its user's)
        pids = lambda: subprocess.run(["pgrep", "-u", "nobody", "-x", "hyprseat-overla"], capture_output=True,
                                      text=True).stdout.split()
        self.assertEqual(enabled(), "off")
        a_before = a_outputs()
        # not for someone who is no admin
        r = self.cli("show", "Virtual-2", user=ids("mslab14"))
        self.assertNotEqual(r.returncode, 0)
        r = self.cli("show", "Virtual-2", "--seconds", "2")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(10)}")
        wait_for(lambda: enabled() == "on", 5, "the free screen lit")
        self.assertEqual(a_outputs(), a_before, "A's screens changed")
        overlay = pids()
        self.assertTrue(overlay, "no overlay drawing")
        wait_for(lambda: enabled() == "off", 10, "the free screen given back")
        self.assertEqual(a_outputs(), a_before)
        # a seat that takes it while it shows ends the show
        r = self.cli("show", "Virtual-2", "--seconds", "20")
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: enabled() == "on", 5, "the free screen lit")
        self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B on the screen that was shown")
        self.assertFalse(pids(), "the show outlived the seat's start")

    def test_the_app_shows_what_runs(self):
        """The interface's bridge (`hyprseat-app --bridge`, what quickshell/hyprseat talks to) against
        the real daemon: every kind the interface reads is answered, and the seats name the one
        running. (Its look is tests/ui/shot.sh's, against the stand-in service.)"""
        app = ROOT / "target/debug/hyprseat-app"
        if not app.exists():
            self.skipTest("no app build (cargo build)")
        self.start_a()
        self.start_seat()
        uid, gid = self.user
        state = Path(self.workdir) / "app-state"
        state.mkdir()
        os.chown(state, uid, gid)
        bridge = subprocess.Popen([str(app), "--bridge"],
                                  env={"PATH": "/usr/bin", "HOME": pwd.getpwuid(uid).pw_dir,
                                       "XDG_STATE_HOME": str(state), "HYPRSEAT_SOCKET": str(self.socket)},
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True, user=uid, group=gid, extra_groups=[])
        ops = ["status", "devices", "outputs", "media", "audio", "policy", "setups", "notices", "settings",
               "strings", "recent"]
        for i, op in enumerate(ops):
            bridge.stdin.write(json.dumps({"id": i, "op": op}) + "\n")
        bridge.stdin.flush()
        answers, events = {}, {}
        deadline = time.monotonic() + 20
        while len(answers) < len(ops) and time.monotonic() < deadline:
            if not select.select([bridge.stdout], [], [], 1)[0]:
                continue
            line = bridge.stdout.readline()
            if not line:
                break
            msg = json.loads(line)
            if "event" in msg:
                events[msg["event"]] = msg["data"]
            elif "id" in msg:
                answers[ops[msg["id"]]] = msg
        bridge.stdin.close()
        bridge.wait(timeout=10)
        err = bridge.stderr.read()
        self.assertEqual(sorted(answers), sorted(ops), err)
        failed = {op: a.get("error") for op, a in answers.items() if not a.get("ok")}
        # the tests' daemon runs without the audio broker: the interface says so on its page
        if (failed.get("audio") or {}).get("raw") == "no audio broker":
            del failed["audio"]
        if failed:
            self.fail(f"requests of the interface failed: {json.dumps(failed)}")
        seats = [s["seat"] for s in answers["status"].get("seats", [])]
        self.assertIn("e2e", seats, answers["status"])

    def identify(self, *args, user=None):
        uid, gid = user or self.user
        return subprocess.Popen([str(self.cli_path), "--socket", str(self.socket), "identify", *args],
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env={"PATH": "/usr/bin"},
                                user=uid, group=gid, extra_groups=[])

    def test_identify_names_the_device_used(self):
        m0, m1 = self.mice[0], self.mice[1]
        p = self.identify("--seconds", "15")
        time.sleep(1)
        m1.move()
        out, err = p.communicate(timeout=20)
        self.assertEqual(p.returncode, 0, f"{err}\n{self.daemon.tail(10)}")
        self.assertEqual(out.split("\t")[:2], [m1.id, "pointer"])
        # what is excluded (picked already) and what a seat holds are nobody's to pick
        self.start_a()
        self.start_seat(mouse=0)
        p = self.identify("--seconds", "3", "--exclude", m1.id)
        time.sleep(1)
        m0.move()
        m1.move()
        out, err = p.communicate(timeout=10)
        self.assertNotEqual(p.returncode, 0, out)
        self.assertIn("nothing was used in time", err)
        # an admin's tool
        r = self.cli("identify", "--seconds", "1", user=ids("mslab15"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("is not an admin", r.stderr)

    def setups(self):
        """`hyprseat setups`: {name: (current, starts, seats)}."""
        out = {}
        for line in self.cli("setups").stdout.splitlines():
            f = line[2:].split("\t")
            out[f[0]] = (line[0] == "*", f[1], f[3])
        return out

    def test_a_setup_that_does_not_start_by_itself_says_why(self):
        """Its screen is still off two minutes after its owner signed in (which is how long this takes)."""
        self.start_a()
        self.start_seat(user="mslab14")
        self.assertEqual(self.cli("setup", "save", "TV", "--starts", "login").returncode, 0)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        self.switch("off", 1)
        self.provider.stop()
        self.provider = self.spawn(Provider("provider-again", self.workdir, self.cli_path, self.socket,
                                            self.a_env(), self.user))
        wait_for(lambda: "starts by itself" in self.daemon.tail(20), 10, "TV to be about to start")
        self.assertNotIn("not-started", self.cli("notices").stdout)
        wait_for(lambda: "not-started" in self.cli("notices").stdout, 150, "the notice")
        self.assertRegex(self.cli("notices").stdout, r"\tnot-started\tseat e2e\tTV\tVirtual-2 is not connected\n")

    def test_setups_bring_back_what_ran(self):
        if min(len(self.users), len(self.mice)) < 2:
            self.skipTest(f"needs two test accounts and two test mice at least (users: {self.users})")
        u1, u2 = self.users[0], self.users[1]
        self.start_a(outputs=3)
        self.start_seat("e2e1", u1, "Virtual-2", 0)
        self.start_seat("e2e2", u2, "Virtual-3", 1)
        events = self.watcher()
        # everything that runs, or what is named
        r = self.cli("setup", "save", "Both")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        events("setups")
        self.assertEqual(self.cli("setup", "save", "One", "--seat", "e2e1", "--starts", "login").returncode, 0)
        self.assertEqual(self.setups(), {"Both": (True, "manual", "e2e1,e2e2"), "One": (False, "login", "e2e1")})
        # seat users may not save, nor see the setups: they say who sits where
        r = self.cli("setup", "save", "Mine", user=ids(u1))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("is not an admin", r.stderr)
        r = self.cli("setups", user=ids(u1))
        self.assertNotIn("Both", r.stdout)
        self.assertIn("only admins see the setups", r.stdout)
        # their own seat as it is; of the other, whether someone is in, not who nor with what
        status = self.cli("status", user=ids(u1)).stdout
        self.assertRegex(status, rf"e2e1\s+running\s+Virtual-2\s+user {u1}\s")
        self.assertRegex(status, r"e2e2\s+running\s+-\s+in use\s+-\s+#\d+ colour \d+")
        self.assertNotIn(u2, status)
        self.assertNotIn("Virtual-3", status)
        outputs = self.cli("outputs", user=ids(u1)).stdout
        self.assertIn("Virtual-2", outputs)
        self.assertNotIn("Virtual-3", outputs)
        devices = self.cli("devices", user=ids(u1)).stdout
        self.assertIn(self.mice[0].id, devices)
        self.assertNotIn(self.mice[1].id, devices)
        # an admin sees both as they are
        status = self.cli("status").stdout
        self.assertRegex(status, rf"e2e2\s+running\s+Virtual-3\s+user {u2}\s")
        devices = self.cli("devices").stdout
        self.assertIn(self.mice[0].id, devices)
        self.assertIn(self.mice[1].id, devices)

        # One: e2e2 stops, e2e1 goes on untouched
        b1 = self.b_proc(u1)
        r = self.cli("setup", "apply", "One", "--grace", "2")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.seats.remove("e2e2")
        status = self.cli("status").stdout
        self.assertRegex(status, r"e2e1\s+running")
        self.assertNotIn("e2e2", status)
        self.assertEqual(self.b_proc(u1), b1, "e2e1 started again")
        self.assertTrue(self.setups()["One"][0])
        # Both: e2e2 back as it was
        r = self.cli("setup", "apply", "Both")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.seats.append("e2e2")
        self.assertRegex(self.cli("status").stdout, rf"e2e2\s+\w+\s+Virtual-3\s+user {u2}")

        # kept across a restart of the daemon (which stops every seat)
        tv = VKMS / "connectors/connector1/status"
        self.addCleanup(tv.write_text, "1")
        tv.write_text("2")
        self.restart_daemon()
        self.seats.clear()
        self.assertEqual(set(self.setups()), {"Both", "One"})
        # One starts with the admin's session: a provider comes, e2e1 starts by itself once its screen
        # is on
        self.provider.stop()
        self.provider = self.spawn(Provider("provider-again", self.workdir, self.cli_path, self.socket,
                                            self.a_env(), self.user))
        wait_for(lambda: "starts by itself" in self.daemon.tail(20), 10, "One to be about to start")
        time.sleep(3)
        self.assertNotIn("e2e1", self.cli("status").stdout)
        tv.write_text("1")
        wait_for(lambda: re.search(r"e2e1\s+running", self.cli("status").stdout), 30, "One to start by itself")
        self.seats.append("e2e1")
        self.assertNotIn("e2e2", self.cli("status").stdout)

        # TV: starts when its output is connected, and stops nothing
        self.assertEqual(self.cli("setup", "apply", "Both").returncode, 0)
        self.seats.append("e2e2")
        self.assertEqual(self.cli("setup", "save", "TV", "--seat", "e2e2", "--starts", "outputs").returncode, 0)
        self.assertEqual(self.cli("stop", "e2e2").returncode, 0)
        self.seats.remove("e2e2")
        connector = VKMS / "connectors/connector2"
        connector.joinpath("status").write_text("2")
        time.sleep(3)
        self.assertNotIn("e2e2", self.cli("status").stdout)
        connector.joinpath("status").write_text("1")
        wait_for(lambda: re.search(r"e2e2\s+running", self.cli("status").stdout), 30, "TV to start by itself")
        self.seats.append("e2e2")
        self.assertRegex(self.cli("status").stdout, r"e2e1\s+running")

        # edited without running: renamed, when it starts, which of its seats it keeps
        r = self.cli("setup", "edit", "Both", "--rename", "Evening", "--seat", "e2e1", "--starts", "login")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        # one setup starts with the admin's session: One gives it up
        self.assertEqual(self.setups(), {"Evening": (False, "login", "e2e1"), "One": (False, "manual", "e2e1"),
                                         "TV": (False, "outputs", "e2e2")})
        for bad, why in ((["--seat", "nope"], "nope is not a seat"), (["--rename", "TV"], "exists already"),
                         (["--starts", "never"], "one of manual")):
            r = self.cli("setup", "edit", "Evening", *bad)
            self.assertIn(why, r.stderr)
        self.assertIn("is not an admin", self.cli("setup", "edit", "TV", "--rename", "X", user=ids(u1)).stderr)
        # root changes one, but has none of its own: a seat's screens are of the desktop of who starts it
        r = self.cli("setup", "edit", "TV", "--starts", "outputs", user=(0, 0))
        self.assertEqual(r.returncode, 0, r.stderr)
        for own in (("setup", "save", "Mine"), ("setup", "apply", "TV")):
            r = self.cli(*own, user=(0, 0))
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("ask without sudo", r.stderr)
        # a seat that runs joins it, as it runs (New seat's last step)
        r = self.cli("setup", "edit", "Evening", "--seat", "e2e1", "--seat", "e2e2")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertEqual(self.setups()["Evening"], (True, "login", "e2e1,e2e2"))
        self.assertNotIn("e2e2", self.cli("status").stdout.split("e2e1")[0], "an edit started something")

        # gone
        for name in ("Evening", "One", "TV"):
            self.assertEqual(self.cli("setup", "delete", name).returncode, 0)
        self.assertEqual(self.setups(), {})
        self.assertNotEqual(self.cli("setup", "apply", "Both").returncode, 0)

    def test_a_setup_stops_a_seat_only_if_it_must_and_with_time_to_save(self):
        if len(self.mice) < 3:
            self.skipTest("needs three test mice")
        m0, m1, m2 = self.mice[:3]
        u1, u2 = "mslab14", "mslab15"
        self.start_a(outputs=3)
        b1 = self.start_seat("e2e1", u1, "Virtual-2", 0)
        b2 = self.start_seat("e2e2", u2, "Virtual-3", 1)
        self.assertEqual(self.cli("setup", "save", "Both").returncode, 0)
        self.assertEqual(self.cli("setup", "save", "One", "--seat", "e2e1").returncode, 0)

        # other devices, the same screens and people: they go back where the setup has them, and
        # whoever works there goes on
        for args in ((m1.id, "e2e1"), (m2.id, "e2e2")):
            self.assertEqual(self.cli("assign", *args).returncode, 0, args)
        self.assertFalse(self.setups()["Both"][0])
        r = self.cli("setup", "apply", "Both")
        self.assertEqual((r.returncode, r.stdout), (0, "setup Both applied\n"), f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertEqual((self.b_proc(u1), self.b_proc(u2)), (b1, b2), "a seat started again for a device")
        self.assertTrue(self.setups()["Both"][0])
        wait_for(lambda: (self.b_mice(u1), self.b_mice(u2)) == ({m0.name}, {m1.name}), 10, "each seat to have its mouse")
        wait_for(lambda: self.on_seat0(m2, "e2e2"), 15, "the mouse of no seat to be back on the primary seat")

        # not in the setup: it stops, once whoever is there was told and had the time asked for
        admin = pwd.getpwuid(self.user[0]).pw_name
        r = self.cli("setup", "apply", "One", "--grace", "4")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.seats.remove("e2e2")
        self.assertEqual(r.stdout, f"seat e2e2 stops: {u2} has 4 s to save\nsetup One applied\n")
        self.assertRegex(self.cli("notices", user=ids(u2)).stdout, rf"stopping\tseat e2e2\tby {admin}")
        self.assertIn("stop e2e2: time is up", self.daemon.tail(40))
        self.assertNotIn("e2e2", self.cli("status").stdout)
        self.assertEqual(self.b_proc(u1), b1)

        # other screens: the same, and it starts again. Signing out does not wait for the time.
        self.assertEqual(self.cli("stop", "e2e1").returncode, 0)
        self.start_seat("e2e1", u1, "Virtual-3", 0)
        out = threading.Timer(3, self.as_seat_user, (u1, "sign-out"))
        out.start()
        r = self.cli("setup", "apply", "--grace", "90", "One")
        out.join()
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertEqual(r.stdout, f"seat e2e1 starts again: {u1} has 90 s to save\nsetup One applied\n")
        self.assertRegex(self.cli("status").stdout, rf"e2e1\s+\w+\s+Virtual-2\s+user {u1}")

    def test_seats_keep_their_colour_and_admins_set_what_holds_for_everyone(self):
        self.start_a()
        self.start_seat(user="mslab14")
        self.assertRegex(self.cli("status").stdout, r"^e2e\t.*\t#2 colour 2$")
        self.assertEqual(self.cli("colour", "e2e", "5").returncode, 0)
        self.assertRegex(self.cli("status").stdout, r"^e2e\t.*\t#2 colour 5$")
        self.assertIn("is not an admin", self.cli("colour", "e2e", "3", user=ids("mslab15")).stderr)
        self.assertIn("1 to 16", self.cli("colour", "e2e", "17").stderr)
        # what holds for the whole computer: anyone reads it, admins change it
        auto = "terminal\tauto (" + next((t for t in TERMINALS if Path("/usr/bin", t).exists()), "none installed") + ")\n"
        self.assertEqual(self.cli("settings", user=ids("mslab15")).stdout, "transition\ton\nnotices\ton\ncountdown\ton\n" + auto)
        self.assertIn("is not an admin", self.cli("settings", "notices", "off", user=ids("mslab15")).stderr)
        r = self.cli("settings", "notices", "off")
        self.assertEqual(r.stdout, "transition\ton\nnotices\toff\ncountdown\ton\n" + auto, r.stderr)
        # the terminal of Hyprseat's desktop: an installed program, by name
        self.assertIn("no program", self.cli("settings", "terminal", "no-such-terminal").stderr)
        self.assertNotEqual(self.cli("settings", "terminal", "../bin/sh").returncode, 0)
        self.assertIn("terminal\tsh\n", self.cli("settings", "terminal", "sh").stdout)
        self.assertIn("is not an admin", self.cli("settings", "terminal", "auto", user=ids("mslab15")).stderr)
        self.assertEqual(self.cli("settings", "terminal", "auto").stdout.splitlines()[-1] + "\n", auto)
        # no notices: a stop with grace still waits, and tells nobody
        self.assertEqual(self.cli("stop", "--grace", "1", "e2e").returncode, 0)
        wait_for(lambda: "e2e" not in self.cli("status").stdout, 10, "the seat to stop")
        self.seats.remove("e2e")
        self.assertEqual(self.cli("notices", user=ids("mslab14")).stdout, "")
        # all of it kept across a restart
        self.restart_daemon()
        self.assertEqual(self.cli("settings").stdout, "transition\ton\nnotices\toff\ncountdown\ton\n" + auto)
        self.provider.stop()
        self.provider = self.spawn(Provider("provider-again", self.workdir, self.cli_path, self.socket,
                                            self.a_env(), self.user))
        self.start_seat(user="mslab14")
        self.assertRegex(self.cli("status").stdout, r"^e2e\t.*\t#2 colour 5$")

    @staticmethod
    def replug(mouse):
        """A software unplug and replug of the mouse's port, as a cable (or a resume) would do."""
        port = Path(f"/sys/bus/usb/devices/{mouse.port}/port").resolve()
        (port / "disable").write_text("1")
        wait_for(lambda: not Path(f"/sys/bus/usb/devices/{mouse.port}").exists(), 5, "the mouse to go")
        (port / "disable").write_text("0")
        wait_for(lambda: Path(f"/sys/bus/usb/devices/{mouse.port}/idVendor").exists(), 10, "the mouse to come back")

    @staticmethod
    def on_seat0(mouse, seat="e2e"):
        """The mouse is back on the primary seat: tags, permissions, the invoking user's ACL."""
        return subprocess.run([str(test_input.TOOL), "--allow-port", mouse.port, "check-released",
                               f"seat-hyprseat-{seat}", mouse.id], capture_output=True, timeout=60).returncode == 0

    def test_assign_moves_a_device_at_once_and_a_replug_keeps_it(self):
        if len(self.mice) < 2:
            self.skipTest("needs two test mice")
        m0, m1 = self.mice[:2]
        self.start_a()
        b = self.start_seat(mouse=0)
        wait_for(lambda: self.b_mice("mslab14") == {m0.name}, 10, "B to list its mouse")
        self.assertTrue(self.on_seat0(m1))

        # to the seat, while B runs
        r = self.cli("assign", m1.id, "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        wait_for(lambda: self.b_mice("mslab14") == {m0.name, m1.name}, 10, "B to get the second mouse")
        self.assertFalse(self.on_seat0(m1))
        self.assertIn(m1.id, self.cli("status").stdout)
        before = self.b_hyprctl("cursorpos")
        m1.move()
        wait_for(lambda: self.b_hyprctl("cursorpos") != before, 5, "B's cursor to move with it")

        # replugged on the same port (a cable, a resume): still the seat's, given to B again
        self.replug(m1)
        wait_for(lambda: self.b_mice("mslab14") == {m0.name, m1.name}, 15, "B to get it back after a replug")
        self.assertFalse(self.on_seat0(m1))
        before = self.b_hyprctl("cursorpos")
        m1.move()
        wait_for(lambda: self.b_hyprctl("cursorpos") != before, 5, "B's cursor to move after the replug")

        # only the seat's owner (or root) moves it, and only to a seat that exists
        for args, user, why in ((("unassign", m1.id), ids("mslab14"), "not an admin"),
                                (("assign", m1.id, "nope"), None, "no seat")):
            r = self.cli(*args, user=user)
            self.assertNotEqual(r.returncode, 0, args)
            self.assertIn(why, r.stderr, args)

        # back to the admin, at once
        r = self.cli("unassign", m1.id)
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: self.b_mice("mslab14") == {m0.name}, 10, "B to lose it")
        wait_for(lambda: self.on_seat0(m1), 15, "the mouse to be back on the primary seat")
        self.assertNotIn(m1.id, self.cli("status").stdout)
        self.assertEqual(self.b_proc("mslab14"), b, "B restarted")

    def test_bluetooth_keyboards_and_mice_go_to_a_seat_by_address(self):
        ti = test_input
        kb = ti.Uhid("hyprseat test bt keyboard", ti.BT_KEYBOARD, ti.KEYBOARD_RD, 0x5EF1)
        self.addCleanup(kb.close)
        kb_id, bt_id = f"bt:{ti.BT_KEYBOARD}", f"bt:{ti.BT_MOUSE}"
        # identify names the mouse, turned on while it waits (nudges of one pixel, there and back: it
        # is still the desktop's)
        p = self.identify("--seconds", "15")
        time.sleep(1)
        bt = ti.Uhid("hyprseat test bt mouse", ti.BT_MOUSE, ti.MOUSE_RD, 0x5EF2)
        self.addCleanup(bt.close)
        while p.poll() is None:
            bt.send(bytes([0, 1, 0]))
            bt.send(bytes([0, 255, 0]))
            time.sleep(0.2)
        out, err = p.communicate(timeout=5)
        self.assertEqual(p.returncode, 0, f"{err}\n{self.daemon.tail(10)}")
        self.assertEqual(out.split("\t")[:2], [bt_id, "pointer"])
        r = self.cli("devices")
        self.assertEqual(r.returncode, 0, r.stderr)
        listed = r.stdout
        self.assertIn(kb_id, listed)
        self.assertIn(bt_id, listed)
        self.start_a()

        # a seat started with the Bluetooth keyboard, beside a USB mouse
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", kb_id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        b = self.b_proc("mslab14")
        wait_for(lambda: "hyprseat-test-bt-keyboard" in self.b_keyboards(), 15, "B to get the Bluetooth keyboard")
        self.assertEqual(ti.seat_of(kb.evdev()), "seat-hyprseat-e2e")

        # the Bluetooth mouse, assigned while B runs: B gets it, and its events
        r = self.cli("assign", bt_id, "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        wait_for(lambda: ti.BT_MOUSE_NAME in (self.b_mice("mslab14") or set()), 10, "B to get the Bluetooth mouse")
        self.assertEqual(ti.seat_of(bt.evdev()), "seat-hyprseat-e2e")
        before = self.b_hyprctl("cursorpos")
        for _ in range(5):
            bt.send(bytes([0, 20, 10]))
            time.sleep(0.02)
        wait_for(lambda: self.b_hyprctl("cursorpos") != before, 5, "B's cursor to move with it")
        self.assertIn(bt_id, self.cli("status").stdout)

        # back to the admin, at once; B keeps running
        r = self.cli("unassign", bt_id)
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: ti.BT_MOUSE_NAME not in (self.b_mice("mslab14") or {ti.BT_MOUSE_NAME}), 10, "B to lose it")
        wait_for(lambda: ti.seat_of(bt.evdev() or "") == "seat0", 15, "the mouse back on the primary seat")
        self.assertEqual(self.b_proc("mslab14"), b, "B restarted")

    def bt_known(self, address, general, keys="", adapter=BT_ADAPTER):
        """A device as BlueZ keeps it, in the test's own directory; paired if `keys` has one that pairs."""
        d = self.bluetooth / adapter / address.upper()
        d.mkdir(parents=True)
        (d / "info").write_text(f"[General]\n{general}\n{keys}")

    def test_a_paired_bluetooth_keyboard_goes_to_a_seat_before_it_is_turned_on(self):
        ti = test_input
        kb_id, name, key = f"bt:{ti.BT_KEYBOARD}", "Test Keyboard", "00112233445566778899AABBCCDDEEFF"
        nobody, unknown = "mslab15", "bt:02:00:00:5e:00:09"
        info = (ti.BT_KEYBOARD, f"Name={name}\nClass=0x002540", f"[LinkKey]\nKey={key}\nType=4\nPINLength=0\n")

        def listed(user=None):
            """Its lines in `devices`, whole."""
            r = self.cli("devices", user=user and ids(user))
            self.assertEqual(r.returncode, 0, r.stderr)
            return [line for line in r.stdout.splitlines() if kb_id in line.lower() or name in line]

        def line(place, seat=""):
            return [f"{kb_id}\t{place}\tselectable\tkeyboard\t{seat}\t{name}\t"]

        def hidden():
            """Someone else does not see it, and what they ask about it gets the answer any address gets."""
            self.assertEqual(listed(nobody), [])
            for args in (("assign", "{}", "e2e"), ("unassign", "{}"), ("share", "{}", "seat0"), ("eject", "{}"),
                         ("mount", "{}"), ("unlock", "{}"), ("format", "{}", "--yes"),
                         ("identify", "--exclude", "{}", "--seconds", "1")):
                said = [(r.returncode, r.stdout.replace(i, "{}"), r.stderr.replace(i, "{}")) for i in (kb_id, unknown)
                        for r in [self.cli(*(a.format(i) for a in args), user=ids(nobody), input="x\n")]]
                self.assertEqual(said[0], said[1], args)
                self.assertNotEqual(said[0][0], 0, args)

        def turn_on():
            kb = ti.Uhid(name, ti.BT_KEYBOARD, ti.KEYBOARD_RD, 0x5EF1)
            on.append(kb)
            wait_for(lambda: ti.seat_of(kb.evdev() or "") == "seat-hyprseat-e2e", 10, "udev to give it to the seat")
            wait_for(lambda: "test-keyboard" in self.b_keyboards(), 15, "B to get the keyboard")
            self.assertEqual(listed(), line("removable", "seat e2e"))

        def turn_off():
            on.pop().close()
            wait_for(lambda: "test-keyboard" not in self.b_keyboards(), 10, "B to lose the keyboard")
            wait_for(lambda: listed() == line("off", "seat e2e"), 5, "the keyboard to be off, and still the seat's")

        on = []
        self.addCleanup(lambda: [kb.close() for kb in on])
        self.assertEqual(listed(), [])
        self.start_a()
        admin, anyone = self.watcher(), self.watcher(user=ids(nobody))
        self.bt_known(*info)
        # one BlueZ knows and never paired, headphones, and one of an adapter the computer has no more
        self.bt_known(ti.BT_MOUSE, "Name=Test Mouse\nClass=0x002580\nTrusted=true")
        self.bt_known("02:00:00:5e:00:03", "Name=Test Headphones\nClass=0x240404", f"[LinkKey]\nKey={key}\n")
        self.bt_known("02:00:00:5e:00:04", "Name=Test Old Mouse\nClass=0x002580", f"[LinkKey]\nKey={key}\n",
                      adapter="00:11:22:33:44:66")
        # off, nobody's; who watches is told that the devices changed, and no more
        for expect in (admin, anyone):
            expect("devices")
        self.assertEqual(listed(), line("off"))
        others = self.cli("devices").stdout
        for other in (ti.BT_MOUSE, "Test Mouse", "Headphones", "Old"):
            self.assertNotIn(other, others)
        # only admins see it
        hidden()

        # given to a seat while it is off, then turned on: it goes there, and is listed once
        self.start_seat()
        self.assertNotIn("test-keyboard", self.b_keyboards())
        r = self.cli("assign", kb_id, "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertEqual(listed(), line("off", "seat e2e"))
        self.assertIn(f"\t{name}\tnot here yet\n", self.cli("notices", user=ids("mslab14")).stdout)
        # now the seat's own user sees it; nobody else does, nor learns that a seat has it
        self.assertEqual(listed("mslab14"), line("off", "seat e2e"))
        self.assertEqual(self.rules("e2e").stat().st_mode & 0o777, 0o600)
        hidden()
        # its pairing removed, and it paired again: the seat's still, by its name
        shutil.rmtree(self.bluetooth / BT_ADAPTER / ti.BT_KEYBOARD.upper())
        self.assertEqual(listed(), line("unpaired", "seat e2e"))
        self.bt_known(*info)
        self.assertEqual(listed(), line("off", "seat e2e"))
        turn_on()
        hidden()
        turn_off()

        # a setup keeps it, and brings it back while it is off
        self.assertEqual(self.cli("setup", "save", "Desk").returncode, 0)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assertEqual(listed(), line("off"))
        r = self.cli("setup", "apply", "Desk")
        self.assertEqual(r.returncode, 0, f"{r.stdout}{r.stderr}\n{self.daemon.tail(20)}")
        self.assertEqual(listed(), line("off", "seat e2e"))
        turn_on()
        turn_off()

        # nobody's again, off: not even who had it sees it
        self.assertEqual(self.cli("unassign", kb_id).returncode, 0)
        self.assertEqual(listed(), line("off"))
        self.assertEqual(listed("mslab14"), [])
        # a bug report has nothing of it, the log (which one includes) not its name; its key is nowhere
        report = Path(self.workdir) / "report.md"
        self.assertEqual(self.cli("report", str(report)).returncode, 0)
        text = report.read_text()
        report.unlink()
        self.assertFalse(name in text or ti.BT_KEYBOARD in text.lower())
        log = self.daemon.log.read_text(errors="replace")
        self.assertIn(kb_id, log)
        self.assertNotIn(name, log)
        kept = [Path(self.workdir) / f for f in ("memory.json", "setups.json")]
        for text in [text, log] + [p.read_text() for p in kept]:
            self.assertFalse(key.lower() in text.lower())

    def park(self, *devices):
        """Bluetooth input devices on a seat nobody runs from their first event: what they send while
        no seat has them goes to whoever reads their nodes and to the kernel's console, never to the
        desktop. Right Alt only, then: it shows where keys go, and does nothing there."""
        self.addCleanup(subprocess.run, ["udevadm", "control", "--reload"], check=False)
        self.addCleanup(PARK_BT.unlink, missing_ok=True)
        self.addCleanup(self.let_up)
        PARK_BT.write_text('ACTION!="remove", KERNELS=="0005:1209:5EF[1-4].*", ENV{ID_SEAT}="seat-hyprseat-park"\n')
        subprocess.run(["udevadm", "control", "--reload"], check=True)
        made = []
        for d in devices:
            made.append(test_input.Uhid(*d))
            self.addCleanup(made[-1].close)
            wait_for(lambda: self.udev_seat(made[-1].evdev()) == "seat-hyprseat-park", 10, f"{d[0]} to be parked")
        return made

    def let_up(self):
        """A test that fails may leave right Alt down for the console, which heard it go down and not up:
        then it hears one go up that it did not hear go down."""
        for _ in range(5):
            if not self.console_alt():
                return
            time.sleep(0.2)
        kb = test_input.Uhid(*KEYBOARD)
        with open(kb.evdev(), "rb") as node:
            fcntl.ioctl(node, EVIOCGRAB, 1)
            kb.send(RIGHT_ALT)
            fcntl.ioctl(node, EVIOCGRAB, 0)
            kb.send(bytes(8))
        kb.close()

    @staticmethod
    def press(kb, report, seconds=0.03):
        kb.send(report)
        time.sleep(seconds)
        kb.send(bytes(len(report)))

    def reader(self, d):
        """One more reader of a device's evdev node."""
        fd = os.open(d.evdev() or "", os.O_RDONLY | os.O_NONBLOCK | os.O_CLOEXEC)
        self.addCleanup(self._close_quiet, fd)
        return fd

    @staticmethod
    def heard(reader):
        """The keys and buttons a reader of an evdev node got since the last time."""
        keys = set()
        while True:
            try:
                data = os.read(reader, 24 * 64)
            except BlockingIOError:
                return keys
            keys |= {code for _, _, kind, code, _ in struct.iter_unpack("llHHi", data) if kind == test_input.EV_KEY}

    @staticmethod
    def console_alt():
        """Whether right Alt is down for the kernel's text console, whoever has the screen."""
        tty = os.open("/dev/tty0", os.O_RDWR | os.O_NOCTTY | os.O_CLOEXEC)
        try:
            state = bytearray([TIOCL_GETSHIFTSTATE])
            fcntl.ioctl(tty, TIOCLINUX, state)
            return state[0] & ALTGR != 0
        finally:
            os.close(tty)

    def console_hears(self, kb):
        """Whether the kernel's text console sees this keyboard's right Alt go down and up: nothing is
        typed."""
        down = []
        for report in (RIGHT_ALT, bytes(8)):
            kb.send(report)
            down.append(self.console_alt())
        return down == [True, False]

    def assert_alone(self, kb, reader, user):
        """What the keyboard sends goes to `user`'s compositor and to nobody else; the compositor
        still sets its lights."""
        with self.assertRaises(OSError) as held:
            fcntl.ioctl(reader, EVIOCGRAB, 1)
        self.assertEqual(held.exception.errno, errno.EBUSY)
        on = self.b_keyboard(user)
        self.press(kb, CAPS_LOCK)
        wait_for(lambda: self.b_keyboard(user) == (not on), 5, f"{user}'s compositor to get a key")
        wait_for(lambda: bool(kb.lights() & 2) == (not on), 5, f"{user}'s compositor to set the Caps Lock light")
        self.assertFalse(all(self.console_hears(kb) for _ in range(5)), "the computer's console hears it")
        self.assertEqual(self.heard(reader), set(), "another reader hears it")

    def sign_in_as(self, user):
        """As `user` does at the login screen, until that is gone."""
        g = Greeter(self.greeter_socket())
        g.connect()
        g.until("HostName", "Capabilities")
        g.login(user, LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        wait_for(lambda: self.b_proc(GREETER) is None, 10, "the login screen to go")

    def test_what_a_seats_keyboard_sends_is_its_compositors_alone(self):
        self.greeter_daemon()
        self.set_password("mslab15")
        kb, pedals = self.park(KEYBOARD, PEDALS)
        # no seat's: whoever reads its node gets its keys, and so does the kernel's console
        reader = self.reader(kb)
        wait_for(lambda: self.console_hears(kb), 5, "the console to hear a keyboard no seat has")
        self.assertEqual(self.heard(reader), {KEY_RIGHTALT})

        # the login screen's: passwords are typed there
        self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id,
                     "--device", f"bt:{kb.address}", "--device", f"bt:{pedals.address}")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        wait_for(lambda: self.b_keyboard(GREETER) is not None, 15, "the login screen to get the keyboard")
        reader = self.reader(kb)
        self.assert_alone(kb, reader, GREETER)

        def used(p):
            out, err = p.communicate(timeout=20)
            self.assertEqual(p.returncode, 0, f"{err}\n{self.daemon.tail(10)}")
            return out.split("\t")[:3]

        # not the computer's other devices: somebody may be using one
        ours = {self.mice[0].id, f"bt:{kb.address}", f"bt:{pedals.address}"}
        listed = {line.split("\t")[0] for line in self.cli("devices").stdout.splitlines()}
        self.assertLessEqual(ours, listed)
        look = ["--held", *(arg for d in sorted(listed - ours) for arg in ("--exclude", d))]
        waiting = self.identify(*look, "--seconds", "60", "--exclude", f"bt:{kb.address}")

        # signing in: once the login screen is gone, nobody hears what is typed before the desktop
        # has the keyboard
        self.sign_in_as("mslab15")
        with Typing(self, kb) as typing:
            wait_for(lambda: self.b_keyboard("mslab15") is not None, 20, "mslab15's desktop to get the keyboard")
        self.assertEqual(typing.heard(), 0, "the console heard it between the login screen and the desktop")
        self.assertEqual(self.heard(reader), set(), "heard between the login screen and the desktop")
        self.assert_alone(kb, reader, "mslab15")

        # identify --held names what a seat has, and takes nothing from it: the mouse (asked while the
        # login screen had it), then the keyboard
        wait_for(lambda: self.b_mice("mslab15") == {self.mice[0].name}, 10, "mslab15's desktop to get the mouse")
        self.assertIsNone(waiting.poll(), "identify answered with nothing used")
        self.mice[0].move()
        self.assertEqual(used(waiting), [self.mice[0].id, "pointer", "seat e2e"])
        waiting = self.identify(*look, "--seconds", "15")
        time.sleep(1)
        self.press(kb, RIGHT_ALT, 0.1)
        self.assertEqual(used(waiting), [f"bt:{kb.address}", "keyboard", "seat e2e"])
        self.assert_alone(kb, reader, "mslab15")

        # a controller is its user's: their games read it themselves, beside the compositor
        wait_for(lambda: self.b_keyboard("mslab15", PEDALS) is not None, 10, "the desktop to get the pedals")
        self.assertEqual(os.stat(pedals.evdev()).st_uid, ids("mslab15")[0])
        game = self.reader(pedals)
        self.press(pedals, bytes([1, 0, 0, 0, 0, 0]))
        self.assertEqual(self.heard(game), {BTN_SOUTH})

        # no seat's again
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()
        wait_for(lambda: self.udev_seat(kb.evdev()) == "seat-hyprseat-park", 15, "the keyboard to leave the seat")
        reader = self.reader(kb)
        wait_for(lambda: self.console_hears(kb), 5, "the console to hear it again")
        self.assertEqual(self.heard(reader), {KEY_RIGHTALT})

    def test_a_seats_keyboard_is_held_as_soon_as_it_is_there(self):
        # as the seat starts: a Bluetooth keyboard is back before the mouse is, and here once more by
        # itself, as one behind a hub may be, while the seat waits for its compositor
        self.restart_daemon(self.slow_b())
        kb, = self.park(KEYBOARD)
        self.start_a()
        wait_for(lambda: self.console_hears(kb), 5, "the console to hear a keyboard no seat has")
        with ThreadPoolExecutor() as pool, Typing(self, kb) as typing:
            starting = pool.submit(self.cli, "start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                                   "--device", self.mice[0].id, "--device", f"bt:{kb.address}")
            wait_for((self.run_dir / "seat-hyprseat-e2e.log").exists, 15, "the compositor to be started")
            kb.reconnect()
            r = starting.result()
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        self.assertGreaterEqual(typing.nodes(), 2, "it did not come back while the seat started")
        self.assertLess(typing.heard(), 0.25, "seconds the console went on hearing it")

    def test_a_seats_keyboard_is_held_through_a_sign_out(self):
        # one with a controller in it, which was its user's: all of it is plugged in again, so that
        # nothing they opened outlives them, and then the seat waits for the login screen's compositor
        self.greeter_daemon(hyprland=self.slow_b())
        self.set_password("mslab15")
        kb, = self.park(GAMEBOARD)
        self.start_a()
        wait_for(lambda: self.console_hears(kb), 5, "the console to hear a keyboard no seat has")
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id,
                     "--device", f"bt:{kb.address}")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        self.sign_in_as("mslab15")
        wait_for(lambda: self.b_keyboard("mslab15", GAMEBOARD) is not None, 20, "the desktop to get the keyboard")
        self.assertEqual(os.stat(kb.evdev(part="")).st_uid, ids("mslab15")[0], "the controller is not its user's")
        with Typing(self, kb, reader=True) as typing:
            self.as_seat_user("mslab15", "sign-out")
            wait_for(lambda: self.b_keyboard(GREETER, GAMEBOARD) is not None, 30, "the login screen to get the keyboard")
        self.assertGreaterEqual(typing.nodes(), 2, "it was not plugged in again")
        self.assertLess(typing.heard(), 0.25, "seconds somebody went on hearing it")

    def test_a_key_that_woke_a_keyboard_does_not_stay_down_for_the_console(self):
        # as a Bluetooth keyboard comes back: a key of it is down before the daemon can hold it
        _, kb, _ = self.start_seat_with_a_keyboard()
        given = lambda: len(re.findall(rf" given \(.*{kb.address}", self.daemon.tail(200)))
        wait_for(given, 10, "the daemon to say that B has the keyboard")

        def woken():
            before = given()
            kb.reconnect()
            wait_for(kb.evdev, 5, "the keyboard to come back", interval=0)
            kb.send(RIGHT_ALT)
            heard = self.console_alt()
            # held by then: this time, not the one before
            wait_for(lambda: given() > before, 10, "B to be given the keyboard again")
            return heard

        wait_for(woken, 20, "the console to hear the key")
        self.assertFalse(self.console_alt(), "the key stays down for the console")
        kb.send(bytes(8))

    def test_a_device_another_program_holds_first_is_said_and_goes_to_the_seat_all_the_same(self):
        # a key remapper, say, that takes what is plugged in as soon as it is there
        self.restart_daemon(service=True)
        mouse, = self.park(MOUSE)
        self.start_a()
        self.start_seat()
        r = self.cli("assign", f"bt:{mouse.address}", "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        has_it = lambda: test_input.BT_MOUSE_NAME in (self.b_mice("mslab14") or ())
        wait_for(has_it, 10, "B to get the mouse")
        mouse.reconnect()

        def take():
            try:
                fd = os.open(mouse.evdev() or "", os.O_RDONLY | os.O_NONBLOCK | os.O_CLOEXEC)
            except FileNotFoundError:
                return None
            try:
                fcntl.ioctl(fd, EVIOCGRAB, 1)
                return fd
            except OSError:  # the daemon was faster: once more
                os.close(fd)
                mouse.reconnect()
                return None

        held = wait_for(take, 10, "the mouse to come back, ours", interval=0)
        self.addCleanup(self._close_quiet, held)
        said = lambda what: self.daemon.tail(80).count(what)
        wait_for(lambda: said("another program holds it") == 1, 10, "the daemon to say so")
        wait_for(has_it, 10, "B to get the mouse all the same")
        # nor does the next daemon take it for held by the one before
        self.daemon.restart()
        wait_for(lambda: said("another program holds it") == 2, 30, "the next daemon to say so")

        def move():
            for _ in range(5):
                mouse.send(bytes([0, 20, 10]))
                time.sleep(0.02)

        # let go of: B has what it sends at once, and soon is alone with it
        fcntl.ioctl(held, EVIOCGRAB, 0)
        before = self.b_hyprctl("cursorpos")
        move()
        wait_for(lambda: self.b_hyprctl("cursorpos") != before, 5, "B's cursor to move with it")
        wait_for(lambda: said("held for the seat alone now") == 1, 5, "the daemon to hold it")
        self.heard(held)
        move()
        self.assertEqual(select.select([held], [], [], 0)[0], [], "another reader hears it")

    def test_a_compositor_that_declines_a_device_keeps_nothing_of_it(self):
        self.restart_daemon(self.fake_b(DECLINES, "/usr/bin/python3 -I"))
        kb, = self.park(KEYBOARD)
        self.start_a()
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2", "--device", self.mice[0].id,
                     "--device", f"bt:{kb.address}")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        said = lambda what: self.journal_of("e2e").splitlines().count(what)
        wait_for(lambda: said("sent") >= 2, 15, "the compositor to be sent the mouse and the keyboard")
        wait_for(lambda: said("dead") == said("sent"), 10, "every copy it kept to be dead")
        # nor does one hold its device: the daemon does, for the seat's next compositor
        wait_for(lambda: not any(self.console_hears(kb) for _ in range(3)), 5, "the daemon to hold the keyboard")
        reader = self.reader(kb)
        with Typing(self, kb) as typing:
            time.sleep(0.5)
        self.assertEqual(typing.heard(), 0, "the console hears it")
        self.assertEqual(self.heard(reader), set(), "another reader hears it")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_seat_users_cannot_stop_the_computer(self):
        # a real rule, under a name of its own, gone after the test (polkit reloads on its own)
        rules = Path("/etc/polkit-1/rules.d/49-hyprseat-e2e.rules")
        self.addCleanup(rules.unlink, missing_ok=True)
        self.restart_daemon(polkit=rules)
        lab = self.users[0]

        def may(what, user):
            r = subprocess.run(["busctl", "--system", "call", "org.freedesktop.login1", "/org/freedesktop/login1",
                                "org.freedesktop.login1.Manager", what], capture_output=True, text=True, timeout=30,
                               user=ids(user)[0], group=ids(user)[1], extra_groups=[])
            return r.stdout.split()[-1].strip('"')

        wait_for(lambda: may("CanSuspend", lab) == "no", 15, "polkit to refuse a seat user's suspend")
        for what in ("CanPowerOff", "CanReboot", "CanHibernate"):
            self.assertIn(may(what, lab), ("no", "na"), what)  # na: not available here (no swap)
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.assertNotEqual(may("CanSuspend", admin), "no", "the admin still may")

        def check(action, user, process="$$"):
            """pkcheck's answer for a process of `user` (a new one of the tests' session, if not
            said): 0 yes, 1 no, 2 only with a password."""
            return subprocess.run(["sh", "-c", f'exec pkcheck --action-id "$1" --process {process}', "sh", action],
                                  capture_output=True, text=True, timeout=30,
                                  user=ids(user)[0], group=ids(user)[1], extra_groups=[]).returncode

        # nor switch the computer's consoles; what changes it for everyone asks an admin
        self.assertEqual(check("org.freedesktop.login1.chvt", lab), 1)
        self.assertEqual(check("org.freedesktop.NetworkManager.network-control", lab), 2)
        self.assertNotEqual(check("org.freedesktop.login1.chvt", admin), 1, "the admin's consoles")
        # and a seat still starts for them, under the rule
        self.start_a()
        b = self.start_seat(user=lab)
        self.assertIsNotNone(b, "B under the rule")

        def at_the_seat(action):
            """The same for the seat's own session, which to polkit is not a local one (those above
            are, whoever they run as: they are in the session of whoever runs the tests)."""
            return subprocess.run(["pkcheck", "--action-id", action, "--process", str(b)], capture_output=True,
                                  timeout=30).returncode

        # their sound may have realtime priority, as the admin's
        for a in ("acquire-real-time", "acquire-high-priority"):
            self.assertEqual(at_the_seat(f"org.freedesktop.RealtimeKit1.{a}"), 0, a)
        self.assertEqual(at_the_seat("org.freedesktop.login1.chvt"), 1)
        self.assertEqual(at_the_seat("org.freedesktop.NetworkManager.network-control"), 2)
        self.assertEqual(at_the_seat("org.freedesktop.login1.inhibit-delay-sleep"), 0, "a locker, before sleep")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        # nor may a seat user block the admin's suspend
        r = subprocess.run(["systemd-inhibit", "--what=sleep", "--mode=block", "true"], capture_output=True,
                           text=True, timeout=30, user=ids(lab)[0], group=ids(lab)[1], extra_groups=[])
        self.assertNotEqual(r.returncode, 0, "a seat user blocked sleep")
        # the rule follows the policy
        self.assertEqual(self.cli("policy", "remove", "user", lab).returncode, 0)
        wait_for(lambda: f'"{lab}"' not in rules.read_text(), 15, "the rule to follow the policy")
        # polkit too, unless another rule (an installed Hyprseat's) still names them
        others = [r for r in rules.parent.glob("*.rules") if r != rules and f'"{lab}"' in r.read_text()]
        if not others:
            wait_for(lambda: may("CanSuspend", lab) != "no", 15, "polkit to follow the policy")
        self.assertNotIn(f'"{lab}"', rules.read_text())

    def test_seat_users_are_kept_off_bluez(self):
        # the daemon's policy, read by a bus of the test's own that lets anyone call BlueZ, as BlueZ's
        # own policy does; never the system bus's, which would apply it to the lab users
        bus = self.root / "bus"
        bus.mkdir(mode=0o755)
        # in a directory that is not there: a clean Arch has no /etc/dbus-1/system.d
        policy = bus / "system.d" / "hyprseat.conf"
        self.restart_daemon(bus_policy=policy)
        lab = self.users[0]
        admin = pwd.getpwuid(self.user[0]).pw_name
        wait_for(lambda: policy.exists() and f'"{lab}"' in policy.read_text(), 15, "the daemon to write its policy")
        sock = bus / "socket"
        (bus / "bus.conf").write_text(f"""<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>system</type>
  <listen>unix:path={sock}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <deny own="*"/>
    <deny send_type="method_call"/>
    <allow send_type="signal"/>
    <allow send_requested_reply="true" send_type="method_return"/>
    <allow send_requested_reply="true" send_type="error"/>
    <allow receive_type="method_call"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
    <allow receive_type="signal"/>
    <allow send_destination="org.freedesktop.DBus"/>
    <allow send_destination="org.bluez"/>
    <allow send_destination="org.example.Neighbour"/>
  </policy>
  <policy user="root">
    <allow own="org.bluez"/>
    <allow own="org.example.Neighbour"/>
  </policy>
  <include>{policy}</include>
</busconfig>
""")
        daemon = subprocess.Popen(["dbus-daemon", "--config-file", str(bus / "bus.conf"), "--nofork"],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(daemon.wait, 10)
        self.addCleanup(daemon.terminate)
        wait_for(sock.exists, 10, "the test's bus")
        os.chmod(sock, 0o666)
        env = {"PATH": "/usr/bin", "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={sock}"}
        for name in ("org.bluez", "org.example.Neighbour"):
            service = subprocess.Popen(["dbus-test-tool", "echo", "--system", f"--name={name}"], env=env,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            self.addCleanup(service.wait, 10)
            self.addCleanup(service.terminate)

        def call(name, user=None):
            uid, gid = ids(user) if user else (0, 0)
            r = subprocess.run(["busctl", f"--address=unix:path={sock}", "--timeout=5", "call", name, "/",
                                "org.example.Test", "Ping"], capture_output=True, text=True, timeout=30,
                               user=uid, group=gid, extra_groups=[])
            return r.returncode == 0 or r.stderr.strip()

        for name in ("org.bluez", "org.example.Neighbour"):
            wait_for(lambda: call(name) is True, 10, f"{name} on the test's bus")
        self.assertEqual(call("org.bluez", lab), "Call failed: Access denied")
        self.assertIs(call("org.example.Neighbour", lab), True, "only BlueZ is kept from them")
        self.assertIs(call("org.bluez", admin), True, "the admin's own Bluetooth")
        # doctor asks the service, which looks at the file each time
        self.assertIn("seat users are kept off", self.cli("doctor").stdout)
        aside = policy.rename(policy.with_suffix(".aside"))
        r = self.cli("doctor")
        self.assertIn(f"{policy} missing, changed", r.stdout)
        self.assertNotEqual(r.returncode, 0)
        aside.rename(policy)
        # the policy follows the policy file, once the bus reads it again
        self.assertEqual(self.cli("policy", "remove", "user", lab).returncode, 0)
        wait_for(lambda: f'"{lab}"' not in policy.read_text(), 15, "the bus policy to follow the policy")
        daemon.send_signal(signal.SIGHUP)
        wait_for(lambda: call("org.bluez", lab) is True, 15, "a former seat user to reach BlueZ")

    def test_admins_edit_the_policy_through_the_daemon(self):
        admin = pwd.getpwuid(self.user[0]).pw_name
        lab = self.users[-1]
        r = self.cli("policy", "remove", "user", lab)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn(f"user = {lab}", r.stdout)
        # written as root's, in today's names, and what the daemon applies at once
        self.assertNotIn(f"user = {lab}", self.policy.read_text())
        st = self.policy.stat()
        self.assertEqual((st.st_uid, st.st_mode & 0o777), (0, 0o644))
        self.start_a()
        r = self.cli("start", "e2e", "--user", lab, "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("policy: user", r.stderr)
        r = self.cli("policy", "add", "user", lab)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"user = {lab}", self.policy.read_text())
        self.assertIsNotNone(self.start_seat(user=lab))
        # refused: a seat user editing, a role clash, no admin left; the file is untouched
        before = self.policy.read_text()
        for args, user, why in (
            (("policy", "add", "admin", lab), ids(lab), "not an admin"),
            (("policy", "add", "admin", lab), None, "both admin and user"),
            (("policy", "remove", "admin", admin), None, "without an admin"),
            (("policy", "add", "root", "x"), None, "unknown role"),
        ):
            r = self.cli(*args, user=user)
            self.assertNotEqual(r.returncode, 0, args)
            self.assertIn(why, r.stderr, args)
        self.assertEqual(self.policy.read_text(), before)
        self.assertIn(f"admin = {admin}", self.cli("policy", user=ids(lab)).stdout, "anyone may read it")
        # what root wrote in it by hand since the daemon read it stays there
        self.policy.write_text(before + "allow-port = 9-9\n")
        self.assertEqual(self.cli("policy", "remove", "user", lab).returncode, 0)
        self.assertIn("allow-port = 9-9\n", self.policy.read_text())
        self.assertNotIn(f"user = {lab}", self.policy.read_text())
        # a line it does not understand is not lost either: it says which, and edits nothing
        wrong = self.policy.read_text() + "alow-port = 9-8\n"
        self.policy.write_text(wrong)
        r = self.cli("policy", "add", "user", lab)
        self.assertNotEqual(r.returncode, 0)
        self.assertRegex(r.stderr, rf"{re.escape(str(self.policy))}: line \d+: .*alow-port")
        self.assertEqual(self.policy.read_text(), wrong)
        self.assertNotIn(f"user = {lab}", self.cli("policy").stdout)

    def test_who_is_removed_from_the_policy_at_their_seat_gains_nothing(self):
        """Until they sign out they may still not suspend the computer, nor pair its Bluetooth devices."""
        rules = [self.root / "polkit.rules", self.root / "bus.conf"]
        self.restart_daemon(polkit=rules[0], bus_policy=rules[1])
        lab = "mslab14"
        named = lambda: [f'"{lab}"' in f.read_text() for f in rules]
        self.start_a()
        self.start_seat(user=lab)
        self.assertEqual(named(), [True, True])
        self.assertEqual(self.cli("policy", "remove", "user", lab).returncode, 0)
        self.assertNotIn(f"user = {lab}", self.policy.read_text())
        time.sleep(3)
        self.assertEqual(named(), [True, True], "they are still at their seat")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        wait_for(lambda: named() == [False, False], 10, "a former seat user to be like anybody else")

    def test_one_account_does_not_keep_the_others_from_the_service(self):
        """Each connection costs the service a thread and a descriptor, and any account may open them."""
        self.start_a()
        ask = """if True:
            import json, socket, sys
            held = []
            for i in range(int(sys.argv[2])):
                s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
                s.settimeout(10)
                s.connect(sys.argv[1])
                # who is refused is told before they ask: nobody reads their question
                try:
                    s.send(b'{"v":1,"op":"hello"}')
                except (BrokenPipeError, ConnectionResetError):
                    pass
                try:
                    said = s.recv(65536)
                except ConnectionResetError:
                    said = s.recv(65536)
                if said and json.loads(said)["ok"]:
                    held.append(s)
            print(len(held), flush=True)
            sys.stdin.read()
        """
        def connections(uid, gid, n):
            p = subprocess.Popen([sys.executable, "-c", ask, str(self.socket), str(n)], stdin=subprocess.PIPE,
                                 stdout=subprocess.PIPE, text=True, user=uid, group=gid, extra_groups=[], cwd="/")
            self.addCleanup(lambda: (p.communicate(), None))
            return p, int(p.stdout.readline())

        p, served = connections(*ids("mslab14"), 1500)
        self.assertEqual(served, 64, self.daemon.tail(5))
        # who has no account here (as in a container of somebody's) is not answered
        self.assertEqual(connections(54321, 54321, 3)[1], 0)
        # everybody else goes on, and an admin takes devices, as ever
        for user in (self.user, ids("mslab15")):
            r = self.cli("status", user=user)
            self.assertEqual(r.returncode, 0, r.stderr)
        self.start_seat()
        r = self.cli("status", user=ids("mslab14"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("you have too many connections to the service: close some first", r.stderr)
        # an admin, whom the service looked up as it started, may have more
        admins, served = connections(*self.user, 70)
        self.assertEqual(served, 70)
        for q in (p, admins):
            q.communicate()
        wait_for(lambda: self.cli("status", user=ids("mslab14")).returncode == 0, 5, "mslab14 to be heard again")

    def test_a_service_without_descriptors_left_waits_for_them(self):
        """Who connects then is still there the next moment: it does not turn round them meanwhile."""
        pid = self.daemon.proc.pid
        most = resource.prlimit(pid, resource.RLIMIT_NOFILE)
        resource.prlimit(pid, resource.RLIMIT_NOFILE, (3, most[1]))
        s = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        self.addCleanup(s.close)
        s.settimeout(10)
        s.connect(str(self.socket))
        s.send(b'{"v":1,"op":"hello"}')

        def used():
            """The processor's time it has had, in seconds."""
            fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
            return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")

        before = used()
        time.sleep(2)
        spent = used() - before
        resource.prlimit(pid, resource.RLIMIT_NOFILE, most)
        self.assertTrue(json.loads(s.recv(65536))["ok"])
        self.assertLess(spent, 0.5)
        self.assertEqual(self.daemon.tail(200).count("accept: "), 1, self.daemon.tail(20))

    def test_recover_releases_only_what_no_seat_holds(self):
        if len(self.mice) < 2:
            self.skipTest("needs two test mice")
        self.start_a()
        self.start_seat(mouse=1)
        # input isolated by nobody the daemon knows (as a daemon that died would leave it)
        test_input.tool("isolate", "seat-hyprseat-e2e-orphan", self.mice[0].id)
        self.assertTrue(self.rules("e2e-orphan").exists())
        r = self.cli("recover", user=ids("mslab14"))
        self.assertNotEqual(r.returncode, 0, "only admins and root recover")
        r = self.cli("recover")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("input of e2e-orphan released", r.stdout)
        self.assertFalse(self.rules("e2e-orphan").exists())
        self.assertTrue(self.rules("e2e").exists(), "a running seat keeps its input")
        check = lambda: test_input.tool("check-released", "seat-hyprseat-e2e-orphan", self.mice[0].id,
                                        check=False).returncode == 0
        wait_for(check, 15, "the orphan mouse to be back on the primary seat")
        self.assertIn("nothing to recover", self.cli("recover").stdout)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)

    # --- the login screen

    def set_password(self, user):
        if user not in self.shadow:
            with open("/etc/shadow") as f:
                self.shadow[user] = next(line.split(":")[1] for line in f if line.split(":")[0] == user)
        subprocess.run(["chpasswd"], input=f"{user}:{LAB_PASSWORD}\n", text=True, check=True)

    def greeter_daemon(self, greeter=None, panel=False, service=False, hyprland=B_HYPRLAND, language=None):
        """A daemon whose seats show a login screen as GREETER, for mslab14 and mslab15; `greeter`:
        the greeter the login screen runs (default: one that only waits: the test speaks for it)."""
        if greeter is None:
            greeter = self.fake_b("exec sleep 600")
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.policy.write_text(f"admin = {admin}\nuser = mslab14\nuser = mslab15\ngreeter = {GREETER}\n"
                               + "".join(f"allow-port = {m.port}\n" for m in self.mice))
        self.restart_daemon(hyprland, greeter=greeter, panel=panel, service=service, language=language)

    def greeter_at(self, seat="e2e"):
        """The login screen of `seat` speaks, as the test wants."""
        g = Greeter(self.greeter_socket(seat))
        self.addCleanup(g.close)
        g.connect()
        for _ in range(2):
            g.until("HostName", "Capabilities")
        return g

    def greeter_socket(self, seat="e2e"):
        return self.run_dir / f"seat-hyprseat-{seat}.greeter"

    def session_class(self, user):
        for line in subprocess.run(["loginctl", "list-sessions", "--no-legend"], capture_output=True,
                                   text=True).stdout.splitlines():
            fields = line.split()
            if len(fields) > 2 and fields[2] == user:
                cls = self.session_props(fields[0]).get("Class")
                # systemd's own session for the user's manager is not theirs
                if not (cls or "").startswith("manager"):
                    return cls
        return None

    def sessions_of(self, *users):
        out = subprocess.run(["loginctl", "list-sessions", "--no-legend"], capture_output=True, text=True).stdout
        return [l.split()[0] for l in out.splitlines() if len(l.split()) > 2 and l.split()[2] in users]

    @staticmethod
    def interface_of(user, *which):
        """The processes of Hyprseat's interface that `user` has: hyprseat-app, and Quickshell in its place."""
        out = subprocess.run(["pgrep", "-u", user, *which, "-x", "hyprseat-app|qs"], capture_output=True, text=True).stdout
        return out.split()

    def panel_of(self, user):
        """The one the daemon started: a launcher and a bridge have the same names."""
        return self.interface_of(user, "-P", str(self.daemon.main_pid()))

    def test_a_login_screen_logs_users_in_and_out(self):
        panel = APP.exists()
        self.greeter_daemon(panel=panel)
        self.set_password("mslab15")
        self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        self.assertRegex(self.cli("status").stdout, r"e2e\s+greeter\s+Virtual-2\s+user -")
        greeter_b = self.b_proc(GREETER)
        self.assertIsNotNone(greeter_b, "the login screen's compositor runs as the greeter account")
        self.assertEqual(self.session_class(GREETER), "greeter")
        # nothing that goes with a desktop starts with it (a bar enabled for everybody, for one)
        self.assertEqual(self.environ(greeter_b).get("HYPRLAND_NO_SD_TARGET"), "1")
        wait_for(lambda: self.b_outputs(GREETER) == {"Virtual-2"}, 15, "the login screen to show Virtual-2")
        wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")

        g = Greeter(self.greeter_socket())
        g.connect()
        got = dict(g.until("HostName", "Capabilities") + g.until("HostName", "Capabilities"))
        self.assertEqual(got["Capabilities"], 0, "no power actions on a secondary seat")
        self.assertEqual(got["HostName"], os.uname().nodename)
        # someone the policy does not let in: refused before PAM is asked
        g.login(GREETER, LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed")[-1][0], "LoginFailed")
        # a wrong password: PAM refuses, the login screen stays
        g.login("mslab15", "wrong")
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginFailed")
        self.assertEqual(self.b_proc(GREETER), greeter_b)
        self.assertIsNone(self.b_proc("mslab15"))
        # what PAM says the login screen says at once, and again after the failure, whose words it
        # writes over
        service = self.pam_dir / "hyprseat-login"
        service.write_text("auth required pam_echo.so The account is locked due to 3 failed logins.\n"
                           "auth required pam_deny.so\n")
        g.login("mslab15", LAB_PASSWORD)
        why = ("InformationMessage", "The account is locked due to 3 failed logins.")
        self.assertEqual(g.until("LoginFailed") + g.until("InformationMessage"), [why, ("LoginFailed", None), why])
        service.write_text(PAM_LOGIN_SERVICE)
        self.assertIsNone(self.b_proc("mslab15"))
        # the right one: the login screen goes, the user's desktop comes with the screen and the mouse
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        wait_for(lambda: self.b_proc(GREETER) is None, 10, "the login screen to go")
        wait_for(lambda: self.b_proc("mslab15") is not None, 15, "mslab15's desktop")
        self.assertEqual(self.session_class("mslab15"), "user")
        self.assertNotIn("HYPRLAND_NO_SD_TARGET", self.environ(self.b_proc("mslab15")))
        wait_for(lambda: self.b_outputs("mslab15") == {"Virtual-2"}, 15, "mslab15's desktop to show Virtual-2")
        wait_for(lambda: self.b_mice("mslab15") == {self.mice[0].name}, 10, "mslab15's desktop to get the mouse")
        self.assertRegex(self.cli("status").stdout, r"e2e\s+running\s+Virtual-2\s+user mslab15")
        if panel:
            # the seat panel comes with the user's desktop, as the user; the login screen had none
            self.assertEqual(self.interface_of(GREETER), [])
            it = wait_for(lambda: self.panel_of("mslab15"), 15, "mslab15's seat panel")[0]
            # with what their session has: the programs opened from it have it too (it says nothing for a
            # moment, as Quickshell takes its place)
            env = wait_for(lambda: self.environ(it), 5, "the panel's environment")
            theirs = self.environ(self.b_proc("mslab15"))
            for name in ("LANG", "SHELL", "XDG_SESSION_ID"):
                self.assertTrue(theirs.get(name), name)
                self.assertEqual(env.get(name), theirs[name])
            self.assertEqual(env["SHELL"], "/bin/bash")
            # (after Hyprseat's own programs)
            self.assertTrue(env["PATH"].endswith(":" + theirs["PATH"]), env["PATH"])
            self.assertIn("/usr/local/sbin", theirs["PATH"].split(":"))
            self.assertEqual(self.files_allowed(it), 1024)
        # what runs with the computer's own desktop (the user services) is not for a seat
        self.assertEqual(self.as_seat_user("mslab15", "on-main-seat", check=False).returncode, 1)
        # signing out (the seat panel's Sign out, as the user): back to the login screen, on the same
        # output and mouse
        self.as_seat_user("mslab15", "sign-out")
        wait_for(lambda: re.search(r"e2e\s+greeter\s+Virtual-2\s+user -", self.cli("status").stdout), 20,
                 "the login screen to be back")
        wait_for(lambda: self.b_outputs(GREETER) == {"Virtual-2"}, 15, "the login screen to show Virtual-2")
        wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")
        self.assertIsNone(self.b_proc("mslab15"))
        if panel:
            wait_for(lambda: not self.interface_of("mslab15"), 15, "the seat panel to end with the desktop")
            self.assertEqual(self.interface_of(GREETER), [])
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()
        self.assertIsNone(self.b_proc(GREETER))
        self.assertFalse(self.greeter_socket().exists())
        # what the login screen and the desktop started ends with their sessions (the fake greeter
        # here leaves the compositor's process group, as programs it starts may)
        wait_for(lambda: self.sessions_of("mslab15", GREETER) == [], 15, "their sessions to close")

    def test_the_password_of_a_login_is_in_no_core_dump(self):
        # hyprseat-session as the daemon runs it for a login, ended by an abort wherever it may be. A
        # module may become the user for a moment in any of PAM's steps, as pam_mail does in Arch's own
        # logins: that alone makes the helper dumpable again
        self.set_password("mslab15")
        module = self.root / "pam_hyprseat_e2e.so"
        subprocess.run(["cc", "-shared", "-fPIC", "-x", "c", "-", "-o", module], input=PAM_MODULE, text=True, check=True)

        def login(**steps):
            (self.pam_dir / "hyprseat-e2e").write_text(
                PAM_LOGIN_SERVICE + "".join(f"{step} optional {module} {does}\n" for step, does in steps.items()))
            ours, theirs = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
            self.addCleanup(ours.close)
            ours.settimeout(20)
            # in a scope of its own, as the daemon: logind opens no session inside another one
            p = subprocess.Popen(["systemd-run", "--scope", "--quiet", "--collect", str(SESSION), "mslab15",
                                  "--service", "hyprseat-e2e", "--pam-confdir", str(self.pam_dir), "--login-fd",
                                  str(theirs.fileno()), "--", "/bin/sh", "-c", "echo in; read end"],
                                 pass_fds=(theirs.fileno(),), stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            for end in (p.stdin.close, p.stdout.close, p.kill):
                self.addCleanup(end)
            theirs.close()
            ours.send(LAB_PASSWORD.encode())
            return p, ours

        def said(p):
            self.assertTrue(select.select([p.stdout], [], [], 20)[0], "it says nothing")
            return p.stdout.readline()

        # in the step that checks the password, and in the one after it
        for steps in ({"auth": "stays"}, {"auth": "becomes", "account": "stays"}):
            p, _ = login(**steps)
            self.assertEqual(said(p), "in it\n")
            self.assert_no_core(p)
        # while the daemon takes the screen from the login screen
        p, ours = login(account="becomes")
        self.assertEqual(ours.recv(64), b"ok")
        self.assert_no_core(p)
        # while the desktop runs
        p, ours = login(session="becomes")
        self.assertEqual(ours.recv(64), b"ok")
        ours.send(b"go")
        self.assertEqual(said(p), "in\n")
        self.assert_no_core(p)

    def test_a_login_screen_says_why_in_the_computers_language(self):
        """And where somebody is, only to who they are; and a login that takes its time holds nobody up."""
        if len(self.mice) < 2:
            self.skipTest("needs two test mice")
        self.greeter_daemon(language={"LANG": "it_IT.UTF-8", "LANGUAGE": "it"})
        self.set_password("mslab14")
        self.start_a(outputs=3)
        self.start_seat("e2e2", "mslab14", "Virtual-3", 1)
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        g = self.greeter_at()
        failed = ("LoginFailed", None)
        says = lambda what: ("InformationMessage", what)
        power = says("Da una postazione secondaria non si può spegnere il computer")
        g.power_off()
        self.assertEqual(g.until("InformationMessage"), [power])
        g.login(GREETER, LAB_PASSWORD)
        self.assertEqual(g.until("InformationMessage"), [failed, says(f"{GREETER} non può usare una postazione")])

        # whoever types mslab14's name without their password hears nothing of where they are
        g.login("mslab14", "wrong")
        self.assertEqual(g.until("LoginFailed"), [failed])
        g.power_off()
        self.assertEqual(g.until("InformationMessage"), [power], "nothing before it")
        g.login("mslab14", LAB_PASSWORD)
        self.assertEqual(g.until("InformationMessage"),
                         [failed, says("mslab14 sta già usando la postazione e2e2")])

        # PAM's own words, where the computer has the language: Arch locks an account as this does
        service = self.pam_dir / "hyprseat-login"
        if "it_IT.utf8" in subprocess.run(["locale", "-a"], capture_output=True, text=True).stdout.split():
            faillock = f"pam_faillock.so dir={self.root / 'faillock'} deny=1 unlock_time=600"
            # (authfail counts and says nothing: with "sufficient" preauth's success would let anyone in)
            service.write_text(f"auth requisite {faillock} preauth\nauth [success=1 default=bad] pam_unix.so\n"
                               f"auth [default=die] {faillock} authfail\nauth required pam_permit.so\n"
                               "account required pam_unix.so\n")
            g.login("mslab14", "wrong")
            self.assertEqual(g.until("LoginFailed"), [failed])
            g.login("mslab14", LAB_PASSWORD)
            locked = ["Account bloccato a causa di 1 accessi non riusciti.", "(10 minuti rimanenti per sbloccare)"]
            self.assertEqual(g.until("LoginFailed") + g.until("InformationMessage"),
                             [says(locked[0]), says(locked[1]), failed, says(" ".join(locked))])
        else:
            print("no it_IT.utf8 here (locale -a): PAM's own words not tried", file=sys.stderr)

        # a module that waits for them (a finger on a reader): what is said meanwhile comes at once, in
        # their language if the service has it; the seat goes on, and ends when it must
        service.write_text("auth optional pam_echo.so A secondary seat cannot power the computer off\n"
                           "auth required pam_exec.so /usr/bin/sleep 611\n")
        waits = lambda: subprocess.run(["pgrep", "-fx", "/usr/bin/sleep 611"], capture_output=True).returncode == 0
        g.login("mslab14", LAB_PASSWORD)
        self.assertEqual(g.until("InformationMessage"), [power])
        wait_for(waits, 10, "PAM to wait")
        g.power_off()
        self.assertEqual(g.until("InformationMessage"), [power])
        wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")
        self.assertRegex(self.cli("status").stdout, r"e2e\s+greeter")
        since = time.monotonic()
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assertLess(time.monotonic() - since, 9)
        self.assertEqual(g.until("LoginFailed"), [failed])
        wait_for(lambda: not waits(), 5, "what PAM started to end")
        self.assertEqual(self.cli("stop", "e2e2").returncode, 0)
        self.assert_nothing_left()

    def test_an_account_without_a_password_hears_why_it_does_not_sign_in(self):
        if subprocess.run(["systemd-detect-virt", "--quiet"]).returncode != 0:
            self.skipTest("only in a virtual machine: an account of this computer would be without a password")
        self.greeter_daemon()
        self.set_password("mslab15")  # its shadow field is put back after the test
        subprocess.run(["passwd", "--delete", "mslab15"], check=True, capture_output=True)
        (self.pam_dir / "hyprseat-login").write_text(PAM_LOGIN_SERVICE.replace("auth required pam_unix.so",
                                                                              "auth required pam_unix.so nullok"))
        self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        g = self.greeter_at()
        why = ("InformationMessage", "This account has no password: it cannot sign in at a seat")
        for typed in ("", "anything"):
            g.login("mslab15", typed)
            self.assertEqual(g.until("LoginFailed") + g.until("InformationMessage"), [why, ("LoginFailed", None), why])
        self.assertIsNone(self.b_proc("mslab15"))

    def shows(self, user, output, times):
        """What the service says to `user`, who asks for a screen's name so many times. (By no program of
        its own: the command looks into their home, and so does Python as it starts.)"""
        ask = json.dumps({"v": 1, "op": "show", "output": output, "seconds": 1}).encode()

        def answers():
            said = []
            with socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET) as s:
                s.settimeout(20)
                s.connect(str(self.socket))
                for _ in range(times):
                    s.send(ask)
                    r = json.loads(s.recv(65536))
                    said.append(r["error"]["message"] if "error" in r else "shown")
            return said

        return harness.as_user(ids(user), answers)

    def test_a_home_that_does_not_answer_holds_nobody_else_up(self):
        """A seat's user may mount a file system of their own over their home that answers nothing: whoever
        goes in there waits for ever."""
        if len(self.mice) < 2 or not APP.exists():
            self.skipTest("needs two test mice, and hyprseat-app built")
        home, (uid, gid) = pwd.getpwnam("mslab14").pw_dir, ids("mslab14")
        self.restart_daemon(panel=True)
        self.start_a(outputs=3)
        # the service finds their desktop, to start its panel, by a file of theirs: kept from it for now
        keep = """if True:
            import glob, os, time
            locks = lambda: set(glob.glob(f"/run/user/{os.getuid()}/hypr/*/hyprland.lock"))
            before = locks()
            print("ready", flush=True)
            until = time.monotonic() + 30
            while not locks() - before and time.monotonic() < until:
                time.sleep(0.002)
            lock, = locks() - before
            os.rename(lock, lock + ".kept")
            print(lock)
        """
        keeps = subprocess.Popen([sys.executable, "-c", keep], stdout=subprocess.PIPE, text=True, user=uid, group=gid,
                                 extra_groups=[], cwd="/")
        self.addCleanup(lambda: (keeps.kill(), keeps.communicate()))
        self.assertEqual(keeps.stdout.readline(), "ready\n")
        self.start_seat("e2e", "mslab14", "Virtual-2", 0)
        lock = Path(keeps.stdout.readline().strip())
        self.assertEqual(lock.name, "hyprland.lock")
        self.assertEqual(self.panel_of("mslab14"), [], "a panel without that file")
        started = lambda user: self.daemon.log.read_text().count(f"panel started for {ids(user)[0]}\n")
        never = Never(home, uid, gid)
        try:
            # their panel waits in there, and nobody else
            Path(f"{lock}.kept").rename(lock)
            wait_for(lambda: self.panel_of("mslab14"), 20, f"mslab14's seat panel\n{self.daemon.tail(20)}")
            # what is in that file is theirs to write: another screen's name is another desktop to look after
            pid, display = lock.read_text().split()
            for n in range(3):
                lock.write_text(f"{pid}\nwayland-{70 + n}\n")
                time.sleep(2.5)
            lock.write_text(f"{pid}\n{display}\n")
            # the others' go on: a panel comes with the desktop, a login screen's layout, sound
            self.start_seat("e2e2", "mslab15", "Virtual-3", 1)
            wait_for(lambda: self.panel_of("mslab15"), 20, lambda: f"mslab15's seat panel\n{self.daemon.tail(20)}")
            self.assertEqual((started("mslab14"), started("mslab15")), (1, 1), self.daemon.tail(20))

            # nor does it cost the service more to show them their screen, as often as they like
            service = Path(f"/proc/{self.daemon.proc.pid}")
            uses = lambda: [len(os.listdir(service / what)) for what in ("task", "fd")]
            before = uses()
            as_before = lambda: all(n <= b for n, b in zip(uses(), before))
            self.assertEqual(self.shows("mslab14", "Virtual-2", 25), ["shown"] * 25)
            wait_for(as_before, 20, f"threads and descriptors as before, {before} (they were {uses()})")
            # also where they lead what shows it in there by its screen's name: one waits, and no other comes
            link = Path(f"/run/user/{uid}/wayland-never")
            link.symlink_to(f"{home}/nowhere")
            self.addCleanup(link.unlink, missing_ok=True)
            lock.write_text(f"{pid}\n{link.name}\n")
            self.assertEqual(self.shows("mslab14", "Virtual-2", 25), ["shown"] + 24 * [
                "what was shown on Virtual-2 before has not ended: try again later"])
            wait_for(as_before, 20, f"threads and descriptors as before, {before} (they were {uses()})")
            self.assertEqual(self.shows("mslab15", "Virtual-3", 2), ["shown"] * 2)
            lock.write_text(f"{pid}\n{display}\n")
        finally:
            never.close()
        wait_for(lambda: self.shows("mslab14", "Virtual-2", 1) == ["shown"], 5, "theirs to be shown again")
        self.assertEqual(self.cli("stop", "e2e2").returncode, 0)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_what_systemd_grants_a_user_follows_the_user_logged_in(self):
        if len(self.mice) < 3:
            self.skipTest("needs the third test controller")
        key = Token(GADGETS / "hyprseat-test3")
        self.addCleanup(key.down)
        key.up()
        self.assertTrue(key.nodes(), "no hidraw")
        self.assertIn("uaccess", subprocess.run(["udevadm", "info", "--query=property", str(key.nodes()[0])],
                                                capture_output=True, text=True).stdout,
                      "systemd does not see a security key")
        self.greeter_daemon()
        self.set_password("mslab15")
        self.start_a()
        # the whole port: whatever is plugged into it is the seat's
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id, "--device", key.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")

        def owners():
            return {os.stat(n).st_uid for n in key.nodes()}

        # the login screen: the seat's, nobody's to open
        wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")
        wait_for(lambda: all(self.udev_seat(n) == "seat-hyprseat-e2e" for n in key.nodes()), 10,
                 "the key to be the seat's")
        self.assertEqual(owners(), {0})
        for n in key.nodes():
            self.assertEqual(os.stat(n).st_mode & 0o777, 0o600, n)

        g = Greeter(self.greeter_socket())
        g.connect()
        g.until("HostName", "Capabilities")
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        wait_for(lambda: self.b_proc("mslab15") is not None, 15, "mslab15's desktop")
        # what systemd grants a seat's user is theirs; the mouse still goes to the compositor
        wait_for(lambda: owners() == {pwd.getpwnam("mslab15").pw_uid}, 10, "the key to be mslab15's")
        wait_for(lambda: self.b_mice("mslab15") == {self.mice[0].name}, 10, "mslab15's desktop to get the mouse")
        mouse_nodes = [Path("/dev/input") / d.name for d in Path(f"/sys/bus/usb/devices/{self.mice[0].port}").rglob("event*")]
        self.assertTrue(mouse_nodes)
        self.assertEqual({os.stat(n).st_uid for n in mouse_nodes}, {0}, "an input node went to the user")
        # (what mslab15's processes would hold: root holds it here, the replug ends it all the same)
        held = [os.open(n, os.O_RDONLY | os.O_NONBLOCK) for n in key.nodes()]
        self.addCleanup(lambda: [self._close_quiet(fd) for fd in held])
        for fd in held:
            self.assertEqual(self.read_errno(fd), errno.EAGAIN, "the key is alive: nothing to read yet")

        # logout: back to root, and replugged: what was open on the key is dead
        os.kill(self.b_proc("mslab15"), signal.SIGTERM)
        wait_for(lambda: re.search(r"e2e\s+greeter", self.cli("status").stdout), 20, "the login screen to be back")
        wait_for(lambda: key.nodes() and owners() == {0}, 10, "the key to be root's again")
        for fd in held:
            self.assertIn(self.read_errno(fd), (errno.EIO, errno.ENODEV), "a descriptor of the old key still works")

        # stop: the key leaves the seat (back to where it was: parked)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        wait_for(lambda: all(self.udev_seat(n) == "seat-hyprseat-park" for n in key.nodes()), 15,
                 "the key to leave the seat")

    # storage: a stick on a seat, shared, ejected

    def stick(self, kind="vfat", protected=False, key=False):
        if len(self.mice) < 3:
            self.skipTest("needs the third test controller")
        st = Stick(GADGETS / "hyprseat-test3", self.root / "stick.img", kind, protected, key)
        self.addCleanup(st.down)
        st.up()
        return st

    def door(self, user):
        return Path(str(self.run_dir) + "-media") / user / Stick.LABEL

    @staticmethod
    def as_user(user, *cmd):
        return subprocess.run(["runuser", "-u", user, "--", *cmd], capture_output=True, text=True, timeout=10)

    def test_a_seats_stick_is_its_users_and_nobody_elses(self):
        st = self.stick()
        self.assertEqual(st.mounted(), [], "the desktop mounted the parked stick")
        self.start_a()
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", st.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick")
        # theirs: they write, and what is there is theirs
        w = self.as_user("mslab14", "sh", "-c", f"echo hi > '{door}/note' && stat -c %U '{door}/note' '{door}'")
        self.assertEqual(w.stdout.split(), ["mslab14", "mslab14"], w.stderr)
        # nobody else's: not another seat user's, not the admin's
        for other in ("mslab15", pwd.getpwuid(self.user[0]).pw_name):
            r = self.as_user(other, "ls", str(door))
            self.assertNotEqual(r.returncode, 0, f"{other} reads mslab14's stick")
        # mounted twice: where only root goes, and their door; nowhere else
        self.assertEqual(len(st.mounted()), 2, st.mounted())
        media = self.cli("media").stdout
        self.assertIn(str(door), media)
        self.assertIn(str(door), self.cli("media", user=ids("mslab14")).stdout)
        self.assertNotIn(str(door), self.cli("media", user=ids("mslab15")).stdout)

        # while something is open there, eject refuses and names it
        held = subprocess.Popen(["sh", "-c", f"exec 3<'{door}/note'; exec sleep 30"], user=ids("mslab14")[0],
                                group=ids("mslab14")[1], extra_groups=[])
        self.addCleanup(held.kill)
        time.sleep(0.5)
        r = self.cli("eject", st.port, user=ids("mslab14"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"open in sleep ({held.pid})", r.stderr)
        self.assertTrue(os.path.ismount(door))
        # forced, it closes anyway: gone from its path, and it can be unplugged
        r = self.cli("eject", "--force", st.port, user=ids("mslab14"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("can be unplugged", r.stdout)
        self.assertFalse(os.path.ismount(door))
        self.assertEqual(st.mounted(), [])
        held.kill()
        held.wait()
        # mounted again by its user only, while it is still theirs
        r = self.cli("mount", st.port, user=ids("mslab15"))
        self.assertNotEqual(r.returncode, 0)
        r = self.cli("mount", st.port, user=ids("mslab14"))
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertIn(str(door), r.stdout)
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "hi\n")
        r = self.cli("eject", f"{door}/note", user=ids("mslab15"))
        self.assertIn("on no stick of yours", r.stderr)
        # by a path in it, run from in there (as a file manager's action is): not busy because of itself
        uid, gid = ids("mslab14")
        r = subprocess.run([str(self.cli_path), "--socket", str(self.socket), "eject", f"{door}/note"], cwd=door,
                           capture_output=True, text=True, timeout=60, env={"PATH": "/usr/bin"}, user=uid, group=gid,
                           extra_groups=[])
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("can be unplugged", r.stdout)
        self.assertEqual(st.mounted(), [])
        time.sleep(3)
        self.assertEqual(st.mounted(), [], "mounted again after an eject")

        # the seat ends: the stick leaves it, mounted nowhere
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: self.udev_seat(st.fs_dev()) == "seat-hyprseat-park", 15, "the stick to leave the seat")
        self.assertEqual(st.mounted(), [])

    def test_a_stick_is_closed_before_it_is_plugged_again_as_its_user_leaves(self):
        """Signing out plugs again what its user could have open, with all that is on the same hub: a
        stick there is closed first, with what they wrote last on it."""
        st = self.stick("ext4", key=True)
        self.greeter_daemon()
        self.set_password("mslab15")
        self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id, "--device", st.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        g = Greeter(self.greeter_socket())
        g.connect()
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        door = self.door("mslab15")
        wait_for(lambda: os.path.ismount(door), 20, "mslab15's door to the stick")
        uid = ids("mslab15")[0]
        wait_for(lambda: [os.stat(n).st_uid for n in st.nodes()] == [uid], 10, "the key to be mslab15's")
        held = os.open(st.nodes()[0], os.O_RDONLY | os.O_NONBLOCK)
        self.addCleanup(self._close_quiet, held)

        w = self.as_user("mslab15", "sh", "-c", f"echo the last thing > '{door}/note'")
        self.assertEqual(w.returncode, 0, w.stderr)
        self.assertEqual(st.written("note"), "", "on the stick at once: this test shows nothing")
        os.kill(self.b_proc("mslab15"), signal.SIGTERM)
        wait_for(lambda: self.read_errno(held) in (errno.EIO, errno.ENODEV), 20, "it to be plugged again")
        self.assertEqual(st.written("note"), "the last thing\n", self.daemon.tail(20))
        # and it is as after an eject: nothing to put right on the next computer
        out = subprocess.run(["debugfs", "-R", "features", str(st.image)], capture_output=True, text=True).stdout
        self.assertIn("has_journal", out)
        self.assertNotIn("needs_recovery", out)

    def test_a_stick_not_ejected_elsewhere_opens_to_be_read(self):
        if not shutil.which("ntfscp") or not shutil.which("mkfs.ntfs"):
            self.skipTest("needs ntfsprogs")
        st = self.stick("unclean")
        self.start_a()
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", st.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick")
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "written on Windows\n")
        r = self.as_user("mslab14", "env", "LC_ALL=C", "sh", "-c", f"echo hi > '{door}/other'")
        self.assertIn("Read-only file system", r.stderr)
        # said, and why
        r = self.cli("media", user=ids("mslab14"))
        self.assertIn(f"\tmslab14\t{door}\tread-only\n", r.stdout)
        self.assertIn("not ejected where it was used last", r.stdout)
        # ejected while a program has a file open, the kernel keeps it as it is, only to be read: so it
        # opens again
        held = subprocess.Popen(["sh", "-c", f"exec 3<'{door}/note'; exec sleep 60"], user=ids("mslab14")[0],
                                group=ids("mslab14")[1], extra_groups=[])
        self.addCleanup(held.kill)
        wait_for(lambda: f"open in sleep ({held.pid})" in self.cli("eject", st.port, user=ids("mslab14")).stderr, 5,
                 "the program to have it open")
        r = self.cli("eject", "--force", st.port, user=ids("mslab14"))
        self.assertEqual((r.returncode, st.mounted()), (0, []), r.stderr)
        r = self.cli("mount", st.port, user=ids("mslab14"))
        self.assertIn(str(door), r.stdout, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "written on Windows\n")
        held.kill()
        held.wait()
        r = self.cli("eject", st.port, user=ids("mslab14"))
        self.assertIn("can be unplugged", r.stdout, r.stderr)
        self.assertEqual(st.mounted(), [])

    def test_a_stick_that_does_not_open_says_so(self):
        st = self.stick("broken")
        self.start_a()
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", st.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        said = "\t-\tdoes not open: it may need a repair\n"
        wait_for(lambda: said in self.cli("media", user=ids("mslab14")).stdout, 15, "the stick's problem to be said")
        self.assertIn("\text4\tHSTEST\t", self.cli("media", user=ids("mslab14")).stdout)
        self.assertIn(said, self.cli("media").stdout)
        self.assertNotIn("HSTEST", self.cli("media", user=ids("mslab15")).stdout)
        # tried again a few times, not for ever; in the log once
        time.sleep(7)
        tried = self.daemon.tail(400).count("Structure needs cleaning")
        self.assertEqual(tried, 1, self.daemon.tail(40))
        self.assertIn(said, self.cli("media", user=ids("mslab14")).stdout)
        # its user may start afresh
        r = self.cli("format", st.port, "--fs", "ext4", "--label", Stick.LABEL, "--yes", user=ids("mslab14"))
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick, formatted")
        self.assertNotIn("does not open", self.cli("media", user=ids("mslab14")).stdout)

    def test_a_write_protected_stick_is_only_read(self):
        st = self.stick(protected=True)
        self.start_with_stick(st)
        door = self.door("mslab14")
        mine = lambda: self.cli("media", user=ids("mslab14")).stdout
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick")
        self.assertIn(f"\tmslab14\t{door}\tread-only\n", mine())
        self.assertNotIn("\t-\t", mine(), "something is wrong with it")
        r = self.as_user("mslab14", "env", "LC_ALL=C", "sh", "-c", f"echo hi > '{door}/other'")
        self.assertIn("Read-only file system", r.stderr)
        # one that was not ejected where it was written on: what was left to do there cannot be done here
        (st.dir / "UDC").write_text("\n")
        wait_for(lambda: not st.find() and not os.path.ismount(door), 15, "the stick to go")
        image = st.dir / "functions/mass_storage.usb0/lun.0/file"
        image.write_text("\n")
        st.make("journal")
        image.write_text(str(st.image))
        (st.dir / "UDC").write_text(st.udc)
        wait_for(lambda: os.path.ismount(door), 20, lambda: f"the other stick\n{self.daemon.tail(10)}")
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "written on Linux\n")
        self.assertIn(f"\tmslab14\t{door}\tread-only\n\t-\tread-only: not ejected where it was used last", mine())

    def test_a_stick_with_partitions_opens_by_them(self):
        """Whatever there is on the whole of it as well: the kernel opens one or the other."""
        st = self.stick("parted")
        self.start_with_stick(st)
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, lambda: f"mslab14's door to the partition\n{self.daemon.tail(10)}")
        self.assertEqual(self.as_user("mslab14", "sh", "-c", f"echo hi > '{door}/note'").returncode, 0)
        media = self.cli("media", user=ids("mslab14")).stdout
        self.assertEqual(media.count(f"{st.port}:1209:5ef2\t"), 1, media)
        self.assertNotIn("does not open", media)

    def test_an_admin_ejects_a_users_stick_once_they_close_their_files(self):
        st = self.stick()
        self.start_a()
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", st.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick")
        admin = pwd.getpwuid(self.user[0]).pw_name
        # what it is, how big, how full
        self.assertRegex(self.cli("devices").stdout, rf"{re.escape(st.port)}:1209:5ef2\t\S+\t\S+\tstorage\t")
        self.assertRegex(self.cli("media").stdout, r"\tHSTEST\t[\d.]+ [kM]?B/[\d.]+ MB")
        w = self.as_user("mslab14", "sh", "-c", f"mkdir '{door}/Documenti' && echo x > '{door}/Documenti/tesi.odt'")
        self.assertEqual(w.returncode, 0, w.stderr)
        held = subprocess.Popen(["sh", "-c", f"exec 3<'{door}/Documenti/tesi.odt'; exec sleep 60"],
                                user=ids("mslab14")[0], group=ids("mslab14")[1], extra_groups=[])
        self.addCleanup(held.kill)
        time.sleep(0.5)
        # not for anyone but admins
        r = self.cli("eject", "--user", "mslab14", st.port, user=ids("mslab15"))
        self.assertIn("is not an admin", r.stderr)
        # refused, it says what is open; with --wait mslab14 is told, and it waits
        r = self.cli("eject", "--user", "mslab14", st.port)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"open in sleep ({held.pid})", r.stderr)
        r = self.cli("eject", "--user", "mslab14", "--wait", st.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertIn(f"Documenti/tesi.odt\tsleep ({held.pid})", r.stdout)
        self.assertTrue(os.path.ismount(door))
        n = self.cli("notices", user=ids("mslab14")).stdout
        self.assertRegex(n, rf"eject-request\tHyprseat test stick\tby {admin}\ttesi.odt")
        self.assertNotIn("eject-request", self.cli("notices", user=ids("mslab15")).stdout)
        # they close it: it is ejected by itself, and both are told it can be unplugged
        held.kill()
        held.wait()
        wait_for(lambda: not os.path.ismount(door), 15, "the stick ejected once its file is closed")
        wait_for(lambda: st.mounted() == [], 5, "the stick mounted nowhere, once its door is gone")
        for who in (ids("mslab14"), None):
            wait_for(lambda: "unplug\tHyprseat test stick" in self.cli("notices", user=who).stdout, 5,
                     "a notice that it can be unplugged")
        # still plugged in: ejected, for them and for admins
        self.assertIn("\tmslab14\tejected", self.cli("media", user=ids("mslab14")).stdout)
        self.assertIn("\tmslab14\tejected", self.cli("media").stdout)
        self.assertNotIn("HSTEST", self.cli("media", user=ids("mslab15")).stdout)
        # unplugged, the seat's port is listed by what was on it
        (st.dir / "UDC").write_text("\n")
        empty = rf"^{re.escape(st.port)}\tunplugged\t\S+\tport,storage\tseat e2e\tHyprseat test stick(\t.*)?$"
        try:
            wait_for(lambda: re.search(empty, self.cli("devices").stdout, re.M), 20, "the empty port, by what was on it")
        except TimeoutError:
            self.fail(self.cli("devices").stdout)

    def start_with_stick(self, st):
        self.start_a()
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", st.port)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")

    def test_a_seats_user_formats_their_stick(self):
        st = self.stick()
        self.start_with_stick(st)
        media = Path(str(self.run_dir) + "-media") / "mslab14"
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick")
        self.assertEqual(self.as_user("mslab14", "sh", "-c", f"echo hi > '{door}/note'").returncode, 0)
        # not someone else's; not without being sure; not while something is open there
        r = self.cli("format", st.port, "--yes", user=ids("mslab15"))
        self.assertIn("is not yours", r.stderr)
        r = self.cli("format", st.port, user=ids("mslab14"))
        self.assertIn("--yes", r.stderr)
        held = subprocess.Popen(["sh", "-c", f"exec 3<'{door}/note'; exec sleep 30"], user=ids("mslab14")[0],
                                group=ids("mslab14")[1], extra_groups=[])
        self.addCleanup(held.kill)
        time.sleep(0.5)
        r = self.cli("format", st.port, "--yes", user=ids("mslab14"))
        self.assertIn(f"open in sleep ({held.pid})", r.stderr)
        self.assertTrue(os.path.ismount(door))
        held.kill()
        held.wait()
        self.assertIn("too long", self.cli("format", st.port, "--fs", "vfat", "--label", "A" * 12, "--yes",
                                           user=ids("mslab14")).stderr)
        # nor the stick that is there, when another one is named
        r = self.cli("format", f"{st.port}:0781:5581", "--yes", user=ids("mslab14"))
        self.assertIn("is not plugged in", r.stderr)
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "hi\n")
        # each filesystem: erased, named, back at once as theirs
        kinds = [("vfat", "Nuova", "NUOVA"), ("ext4", "Lavoro", "Lavoro")]
        if Path("/usr/bin/mkfs.exfat").exists():
            kinds.append(("exfat", "Chiavetta", "Chiavetta"))
        for fs, label, shown in kinds:
            r = self.cli("format", st.port, "--fs", fs, "--label", label, "--yes", user=ids("mslab14"))
            self.assertEqual(r.returncode, 0, f"{fs}: {r.stderr}\n{self.daemon.tail(20)}")
            wait_for(lambda: os.path.ismount(media / shown), 20, f"the new {fs} filesystem mounted for mslab14")
            # (the seat has the port: the stick goes by its own name)
            line = next(l for l in self.cli("media").stdout.splitlines() if l.startswith(f"{st.port}:1209:5ef2\t"))
            self.assertEqual(line.split("\t")[2:4], [fs, shown], line)
            w = self.as_user("mslab14", "sh", "-c", f"ls -A '{media / shown}' | grep -vx lost+found; "
                                                    f"echo x > '{media / shown}/f' && stat -c %U '{media / shown}/f'")
            self.assertEqual(w.stdout.split(), ["mslab14"], f"{fs}: {w.stdout} {w.stderr}")
        self.assertNotIn("HSTEST", self.cli("media").stdout)

    def test_a_stick_swapped_while_format_asks_is_not_erased(self):
        st = self.stick()
        self.start_with_stick(st)
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick")
        self.assertEqual(self.as_user("mslab14", "sh", "-c", f"echo hi > '{door}/note'").returncode, 0)
        # at a terminal, it says which stick it is and asks
        uid, gid = ids("mslab14")
        ours, theirs = os.openpty()
        self.addCleanup(os.close, ours)
        cli = subprocess.Popen([str(self.cli_path), "--socket", str(self.socket), "format", st.port], stdin=theirs,
                               stderr=subprocess.PIPE, text=True, user=uid, group=gid, extra_groups=[])
        os.close(theirs)
        self.addCleanup(cli.kill)
        asked = ""
        while not asked.endswith("go on: "):
            self.assertTrue(select.select([cli.stderr], [], [], 10)[0], asked)
            asked += os.read(cli.stderr.fileno(), 4096).decode()
        self.assertIn(f"Hyprseat test stick ({st.port}:1209:5ef2), 67.1 MB, with HSTEST is erased", asked)
        # another one of the same model in its place, to the kernel; then the answer
        (st.dir / "UDC").write_text("\n")
        wait_for(lambda: not st.find() and not os.path.ismount(door), 15, "the stick to go")
        (st.dir / "UDC").write_text(st.udc)
        wait_for(lambda: os.path.ismount(door), 20, "the other stick")
        os.write(ours, b"yes\n")
        self.assertIn("another one is in its place: nothing was erased", cli.communicate(timeout=20)[1])
        self.assertNotEqual(cli.returncode, 0)
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "hi\n")

    def freeze_a_tool(self, *names):
        """Stops one of these programs in the middle of what the daemon has it do; its pid."""
        daemon, until = self.daemon.main_pid(), time.monotonic() + 15
        while time.monotonic() < until:
            for children in Path(f"/proc/{daemon}/task").glob("*/children"):
                try:
                    for pid in map(int, children.read_text().split()):
                        if Path(f"/proc/{pid}/comm").read_text().strip() in names:
                            os.kill(pid, signal.SIGSTOP)
                            time.sleep(0.02)
                            if Path(f"/proc/{pid}/stat").read_text().rpartition(")")[2].split()[0] == "T":
                                return pid
                except OSError:
                    pass  # it ended meanwhile: the next one
            time.sleep(0.001)
        self.fail(f"none of {names} was run\n{self.daemon.tail(20)}")

    def half_formatted(self, st, uid=0, gid=0):
        """Somebody formats a stick that mslab14 has: the command, and the pid of a tool frozen in the middle."""
        wait_for(lambda: os.path.ismount(self.door("mslab14")), 15, "mslab14's door to the stick")
        cli = subprocess.Popen([str(self.cli_path), "--socket", str(self.socket), "format", st.port, "--fs", "ext4",
                                "--label", st.LABEL, "--yes"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, text=True, user=uid, group=gid, extra_groups=[])
        self.addCleanup(cli.kill)
        return cli, self.freeze_a_tool("wipefs", "sfdisk", "mkfs.ext4")

    def assert_formatted(self, st):
        """It is whole, once it was given back."""
        wait_for(lambda: st.fs_dev(), 20, "the stick back")
        r = subprocess.run(["e2fsck", "-f", "-n", str(st.fs_dev())], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr + self.daemon.tail(20))

    def test_a_seat_that_stops_waits_for_its_stick_to_be_formatted(self):
        st = self.stick()
        self.start_with_stick(st)
        cli, tool = self.half_formatted(st, *ids("mslab14"))
        try:
            # it is not given back meanwhile, which would unplug it for a moment
            self.assertIn("is being formatted: wait until it is ready", self.cli("unassign", st.port).stderr)
            # the end of its seat is not refused: it waits
            stop = threading.Thread(target=self.cli, args=("stop", "e2e"))
            stop.start()
            waits = f"waiting for {st.port} (1209:5ef2) to be formatted"
            wait_for(lambda: waits in self.daemon.log.read_text(errors="replace"), 30, "the seat's end to wait")
        finally:
            os.kill(tool, signal.SIGCONT)
        said, _ = cli.communicate(timeout=60)
        self.assertEqual((cli.returncode, said), (0, f"{st.port}:1209:5ef2 formatted\n"), self.daemon.tail(20))
        stop.join(60)
        self.seats.remove("e2e")
        self.assertNotIn("e2e", self.cli("status").stdout)
        self.assert_formatted(st)

    def test_a_service_that_stops_waits_for_a_stick_to_be_formatted(self):
        self.restart_daemon(service=True)
        st = self.stick()
        self.start_a()
        self.start_seat()
        # shared, and formatted by an admin: the end of the seat does not wait for it
        r = self.cli("share", st.port, "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        cli, tool = self.half_formatted(st)
        stop = threading.Thread(target=self.daemon.stop)
        try:
            stop.start()
            waits = f"waiting for {st.port} (1209:5ef2) to be formatted"
            wait_for(lambda: waits in self.daemon.log.read_text(errors="replace"), 30, "the service's end to wait")
        finally:
            # (systemd wakes it up too, if the unit has it signal more than the daemon)
            with contextlib.suppress(ProcessLookupError):
                os.kill(tool, signal.SIGCONT)
        stop.join(60)
        self.assertFalse(self.daemon.alive())
        cli.communicate(timeout=10)
        self.assert_formatted(st)

    def test_a_card_changed_in_its_reader_gets_nothing_of_the_one_before(self):
        st = self.stick("card")
        first, second = st.image, st.card("SECOND")
        self.start_with_stick(st)
        door = self.door("mslab14")
        other = door.with_name("SECOND")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the card")
        self.assertEqual(self.as_user("mslab14", "sh", "-c", f"echo one > '{door}/note'").returncode, 0)
        # ejected and changed: each opens in its turn, with what it had
        self.assertIn("can be unplugged", self.cli("eject", st.port, user=ids("mslab14")).stdout)
        st.change(second)
        wait_for(lambda: os.path.ismount(other), 20, "the second card")
        self.assertEqual(self.as_user("mslab14", "sh", "-c", f"echo two > '{other}/note'").returncode, 0)
        self.assertIn("can be unplugged", self.cli("eject", st.port, user=ids("mslab14")).stdout)
        was = second.read_bytes()
        st.change(first)
        wait_for(lambda: os.path.ismount(door), 20, "the first card again")
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "one\n")

        def program(opens):
            """One of theirs that has a file open, until it is killed."""
            p = subprocess.Popen(["sh", "-c", f"{opens}; echo open; exec sleep 100"], stdout=subprocess.PIPE,
                                 user=ids("mslab14")[0], group=ids("mslab14")[1], extra_groups=[])
            self.addCleanup(p.stdout.close)
            self.addCleanup(p.wait)
            self.addCleanup(p.kill)
            self.assertEqual(p.stdout.readline(), b"open\n")
            return p

        def the_second_is_as_it_was():
            r = self.cli("eject", st.port, user=ids("mslab14"))
            self.assertIn("can be unplugged", r.stdout, r.stderr)
            self.assertTrue(second.read_bytes() == was, f"the second card changed: {self.daemon.tail(20)}")

        # changed without ejecting it, with much still to be written
        writes = program(f"exec 3>'{door}/much'; yes 'the first card' | head -c 8000000 >&3")
        st.change(second)
        wait_for(lambda: os.path.ismount(other), 20, "the second card in its place")
        self.assertFalse(os.path.ismount(door))
        self.assertNotIn("HSTEST", self.cli("media").stdout)
        the_second_is_as_it_was()
        writes.kill()
        writes.wait()
        st.change(first)
        wait_for(lambda: os.path.ismount(door), 20, "the first card once more")
        # ejected anyway; the program closes its file, which FAT writes, when the card is another one
        reads = program(f"exec <'{door}/note'")
        r = self.cli("eject", "--force", st.port, user=ids("mslab14"))
        self.assertEqual(r.returncode, 0, r.stderr)
        st.change(second)
        wait_for(lambda: os.path.ismount(other), 20, "the second card, after a forced eject")
        reads.kill()
        reads.wait()
        the_second_is_as_it_was()

    def test_an_encrypted_stick_is_unlocked_by_its_seats_user(self):
        st = self.stick("luks")
        self.start_with_stick(st)
        door = self.door("mslab14")
        mapped = lambda: sorted(p.name for p in Path("/dev/mapper").glob("hyprseat-*"))
        # locked: listed so, nothing mounted
        wait_for(lambda: "\t-\tlocked" in self.cli("media", user=ids("mslab14")).stdout, 15, "the locked stick")
        self.assertFalse(os.path.ismount(door))
        self.assertNotIn("crypto_LUKS", self.cli("media", user=ids("mslab15")).stdout)
        # not by someone else; not with a wrong passphrase
        r = self.cli("unlock", st.port, user=ids("mslab15"), input=Stick.PASSPHRASE + "\n")
        self.assertIn("is not yours", r.stderr)
        r = self.cli("unlock", st.port, user=ids("mslab14"), input="not-it\n")
        self.assertIn("wrong passphrase", r.stderr)
        self.assertEqual(mapped(), [])
        # theirs with the right one: mounted as any stick
        r = self.cli("unlock", st.port, user=ids("mslab14"), input=Stick.PASSPHRASE + "\n")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertIn(str(door), r.stdout)
        self.assertTrue(os.path.ismount(door))
        w = self.as_user("mslab14", "sh", "-c", f"echo hi > '{door}/note' && stat -c %U '{door}/note'")
        self.assertEqual(w.stdout.split(), ["mslab14"], w.stderr)
        self.assertEqual(len(mapped()), 1)
        self.assertNotIn(Stick.PASSPHRASE, self.daemon.log.read_text(errors="replace"))
        # ejected: locked again
        r = self.cli("eject", st.port, user=ids("mslab14"))
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: mapped() == [], 10, "the volume locked after the eject")
        wait_for(lambda: "\t-\tlocked" in self.cli("media", user=ids("mslab14")).stdout, 10, "locked in media")
        # the seat stopping locks it too
        r = self.cli("unlock", st.port, user=ids("mslab14"), input=Stick.PASSPHRASE + "\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.as_user("mslab14", "cat", f"{door}/note").stdout, "hi\n")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: mapped() == [], 15, "the volume locked once the seat stopped")
        # and unplugging it
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", st.port)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.seats.append("e2e")
        wait_for(lambda: "\t-\tlocked" in self.cli("media", user=ids("mslab14")).stdout, 15, "the locked stick")
        r = self.cli("unlock", st.port, user=ids("mslab14"), input=Stick.PASSPHRASE + "\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        (st.dir / "UDC").write_text("\n")
        wait_for(lambda: mapped() == [], 20, "the volume closed once unplugged")
        wait_for(lambda: not os.path.ismount(door), 10, "the door gone")

    def test_an_encrypted_stick_that_does_not_open_says_why(self):
        st = self.stick("luks_broken")
        self.start_with_stick(st)
        mine = lambda: self.cli("media", user=ids("mslab14")).stdout
        wait_for(lambda: "\t-\tlocked\n" in mine(), 15, "the locked stick")
        why = "does not open: it may need a repair"
        self.assertNotIn(why, mine())
        r = self.cli("unlock", st.port, user=ids("mslab14"), input=Stick.PASSPHRASE + "\n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"is unlocked, but {why}", r.stderr)
        # nothing is open from it: it is locked again after a while, and still says why
        wait_for(lambda: f"\t-\tlocked\n\t-\t{why}\n" in mine(), 30, "it to be locked again")
        self.assertEqual(list(Path("/dev/mapper").glob("hyprseat-*")), [])

    def test_a_seat_stops_after_its_grace_or_at_once(self):
        self.start_a()
        self.start_seat(user="mslab14")
        admin = pwd.getpwuid(self.user[0]).pw_name
        r = self.cli("stop", "--grace", "3", "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        self.assertIn("stops in", r.stdout)
        self.assertRegex(self.cli("notices", user=ids("mslab14")).stdout, rf"stopping\tseat e2e\tby {admin}\tin [0-3] s")
        self.assertIn("e2e", self.cli("status").stdout)
        wait_for(lambda: "e2e" not in self.cli("status").stdout, 15, "the seat to stop when its time is up")
        self.seats.remove("e2e")
        self.assert_nothing_left()
        # signing out ("Esci adesso" on the notice) does not wait for the time
        self.start_seat(user="mslab14")
        self.assertEqual(self.cli("stop", "--grace", "600", "e2e").returncode, 0)
        self.as_seat_user("mslab14", "sign-out")
        wait_for(lambda: "e2e" not in self.cli("status").stdout, 20, "the seat to stop once its user signs out")
        self.seats.remove("e2e")
        self.assert_nothing_left()
        # without grace while one is pending: now
        self.start_seat(user="mslab14")
        self.assertEqual(self.cli("stop", "--grace", "600", "e2e").returncode, 0)
        r = self.cli("stop", "e2e")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("stopped", r.stdout)
        self.seats.remove("e2e")
        self.assertNotIn("e2e", self.cli("status").stdout)

    def test_a_shared_stick_is_one_filesystem_with_a_door_per_seat(self):
        st = self.stick()
        self.start_a()
        self.start_seat(user="mslab14")
        admin = pwd.getpwuid(self.user[0]).pw_name
        r = self.cli("share", st.port, "e2e", "seat0:ro")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        b, a = self.door("mslab14"), self.door(admin)
        wait_for(lambda: os.path.ismount(b) and os.path.ismount(a), 15, "a door for each")
        self.assertEqual(self.udev_seat(st.fs_dev()), "seat-hyprseat-shared")
        self.assertRegex(self.cli("devices").stdout, rf"{re.escape(st.port)}:1209:5ef2\t.*shared e2e,seat0:ro")
        # one filesystem: what B writes, A sees at once, as A's own; A may only read
        w = self.as_user("mslab14", "sh", "-c", f"echo from-b > '{b}/shared'")
        self.assertEqual(w.returncode, 0, w.stderr)
        r = self.as_user(admin, "sh", "-c", f"cat '{a}/shared' && stat -c %U '{a}/shared'")
        self.assertEqual(r.stdout.split(), ["from-b", admin], r.stderr)
        r = self.as_user(admin, "touch", f"{a}/from-a")
        self.assertNotEqual(r.returncode, 0, "a read-only door writes")
        # one eject closes one door; the last one unmounts
        r = self.cli("eject", st.port)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("others still use it", r.stdout)
        self.assertFalse(os.path.ismount(a))
        self.assertTrue(os.path.ismount(b))
        # the share ends: back to its owner, mounted nowhere
        r = self.cli("unshare", st.port)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(st.mounted(), [])
        wait_for(lambda: self.udev_seat(st.fs_dev()) == "seat-hyprseat-park", 15, "the stick back with its owner")

    def test_a_shared_stick_is_closed_whatever_its_users_mount(self):
        """Anybody may mount a filesystem of their own (with FUSE; a tmpfs here) where they may write:
        over their door too, or under a name that is no text. The stick is closed to them all the same."""
        st = self.stick()
        self.restart_daemon(service=True)
        self.start_a()
        self.start_seat(user="mslab14")
        admin = pwd.getpwuid(self.user[0]).pw_name
        b, a = self.door("mslab14"), self.door(admin)

        def mount(at):
            subprocess.run(["mount", "-t", "tmpfs", "theirs", at], check=True)
            self.addCleanup(subprocess.run, ["umount", "-l", at], capture_output=True)

        def shared():
            r = self.cli("share", st.port, "e2e", "seat0")
            self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
            wait_for(lambda: os.path.ismount(b) and os.path.ismount(a), 15, "a door for each")
            mount(b)
            # it is seen there only: not at the admin's door, nor where the stick is mounted for all
            self.assertEqual(self.as_user(admin, "sh", "-c", f"echo hi > '{a}/note'; ls '{a}'").stdout, "note\n")
            self.assertEqual(len(st.mounted()), 3, st.mounted())

        # no longer shared with mslab14
        shared()
        self.assertEqual(self.cli("share", st.port, "seat0").returncode, 0)
        wait_for(lambda: not os.path.ismount(b), 15, "mslab14's door to close")
        self.assertEqual(len(st.mounted()), 2, st.mounted())
        # ejected by each: who does so last hears that it can be unplugged
        shared()
        r = self.cli("eject", st.port, user=ids("mslab14"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(st.mounted().count(str(b)), 0, st.mounted())
        self.assertIn("can be unplugged", self.cli("eject", st.port).stdout)
        self.assertEqual(st.mounted(), [])
        # a crash: the next daemon closes what the one before left
        self.assertEqual(self.cli("unshare", st.port).returncode, 0)
        shared()
        odd = os.fsencode(self.root) + b"/odd-\xff"
        os.mkdir(odd)
        mount(odd)
        self.next_daemon(self.daemon.kill)
        wait_for(lambda: not st.mounted(), 15, lambda: f"it to close them: {st.mounted()}\n{self.daemon.tail(30)}")
        # and so does a stop
        shared()
        self.daemon.stop()
        self.assertEqual(st.mounted(), [])

    def test_assigning_a_shared_stick_ends_its_share(self):
        st = self.stick()
        self.start_a()
        self.start_seat(user="mslab14")
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.assertEqual(self.cli("share", st.port, "seat0").returncode, 0)
        wait_for(lambda: os.path.ismount(self.door(admin)), 15, "the admin's door")
        r = self.cli("assign", st.port, "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        wait_for(lambda: os.path.ismount(self.door("mslab14")), 15, "the seat user's door")
        self.assertFalse(os.path.ismount(self.door(admin)), "the admin kept a door to a seat's stick")
        self.assertEqual(self.udev_seat(st.fs_dev()), "seat-hyprseat-e2e")
        self.assertNotIn("shared", self.cli("devices").stdout)
        # a seat's name cannot be the shares' one
        r = self.cli("start", "shared", "--output", "Virtual-2", "--device", self.mice[1].id)
        self.assertNotEqual(r.returncode, 0)

    @staticmethod
    def _close_quiet(fd):
        try:
            os.close(fd)
        except OSError:
            pass

    @staticmethod
    def read_errno(fd):
        try:
            os.read(fd, 64)
            return 0
        except OSError as e:
            return e.errno

    @staticmethod
    def udev_seat(node):
        out = subprocess.run(["udevadm", "info", "--query=property", str(node)], capture_output=True, text=True).stdout
        return next((l.split("=", 1)[1] for l in out.splitlines() if l.startswith("ID_SEAT=")), None)

    def audio_daemon(self, node="hyprseat-e2e-hdmi", devices=(), service=False, panel=False):
        """A daemon with an audio broker whose "HDMI" are two null sinks, Virtual-1's the second and
        Virtual-2's `node`; a "Yeti" too, a null sink and a null source, for the ports in `devices`
        (`PORT=NODE,NODE`). The real sound cards stay where they are, and the broker reaches the
        lab accounts' PipeWire only, never the desktop's. Returns the broker's runtime directory.
        `service`, `panel`: as restart_daemon's."""
        try:
            pwd.getpwnam(BROKER)
        except KeyError:
            self.skipTest(f"no {BROKER} account (packaging/sysusers/hyprseat.conf)")
        conf = self.root / "audio"
        shutil.copytree(AUDIO_CONFIG, conf)
        (conf / "pipewire.conf.d").mkdir()
        (conf / "pipewire.conf.d/e2e.conf").write_text("context.objects = [\n" + "".join(
            f"""  {{ factory = adapter args = {{ factory.name = support.null-audio-sink
                node.name = "{n}" media.class = {c} audio.position = [ FL FR ] }} }}\n"""
            for n, c in (("hyprseat-e2e-other", "Audio/Sink"), ("hyprseat-e2e-hdmi", "Audio/Sink"),
                         ("hyprseat-e2e-yeti", "Audio/Sink"), ("hyprseat-e2e-mic", "Audio/Source/Virtual")))
            + "]\n")
        for d, _, files in os.walk(conf):
            os.chmod(d, 0o755)
            for f in files:
                os.chmod(Path(d) / f, 0o644)
        run = self.root / "audio-run"
        runtime = self.root / "user-runtime"
        runtime.mkdir(mode=0o755)
        for u in self.users:
            (runtime / str(ids(u)[0])).symlink_to(f"/run/user/{ids(u)[0]}")
        self.restart_daemon(audio=["--audio", BROKER, "--audio-config", conf, "--audio-run-dir", run,
                                   "--audio-no-cards", "--audio-user-runtime", runtime,
                                   "--audio-output", "Virtual-1=hyprseat-e2e-other",
                                   "--audio-output", f"Virtual-2={node}"]
                            + [a for d in devices for a in ("--audio-device", d)], service=service, panel=panel)
        wait_for(lambda: (run / "pulse/native").exists(), 15, "the broker's pulse server")
        return run

    def audio_log(self, name="bridge-seat-hyprseat-e2e"):
        """What a program of the broker's said, in this test."""
        return subprocess.run(["journalctl", "-q", "-o", "cat", "-t", f"hyprseat-audio-{name}", "--since",
                               f"@{self.began}"], capture_output=True, text=True, errors="replace").stdout

    @staticmethod
    def pw(user, remote, *args):
        uid, gid = ids(user)
        env = {"PATH": "/usr/bin", "XDG_RUNTIME_DIR": str(Path(remote).parent), "PIPEWIRE_REMOTE": str(remote)}
        return subprocess.run(list(args), capture_output=True, text=True, timeout=20, env=env, user=uid, group=gid,
                              extra_groups=[]).stdout

    def bridged(self, user):
        """What the broker has brought into `user`'s own PipeWire: the properties of each node there, by
        its name in the broker."""
        try:
            objects = json.loads(self.pw(user, Path(f"/run/user/{ids(user)[0]}/pipewire-0"), "pw-dump") or "[]")
        except ValueError:
            return {}
        nodes = [{"id": o["id"], **((o.get("info") or {}).get("props") or {})} for o in objects]
        return {n["node.name"].removeprefix("hyprseat."): n for n in nodes
                if str(n.get("node.name")).startswith("hyprseat.")}

    def played_on(self, run):
        """The outputs of the broker (`run`: its runtime directory) that a bridge plays on."""
        return set(re.findall(r"(\S+):playback_FL\n\s+\|<-", self.pw(BROKER, run / "pipewire-0", "pw-link", "-l")))

    def test_a_seats_output_audio_reaches_its_user_and_nothing_else(self):
        run = self.audio_daemon()
        broker = run / "pipewire-0"
        self.start_a()
        self.start_seat(user="mslab14")
        theirs = Path(f"/run/user/{ids('mslab14')[0]}/pipewire-0")
        bridged = "hyprseat.hyprseat-e2e-hdmi"
        # in their own PipeWire, a sink of their own...
        wait_for(lambda: bridged in self.pw("mslab14", theirs, "pw-cli", "ls", "Node"), 20,
                 lambda: f"the seat's audio in mslab14's PipeWire\n{self.audio_log()}")
        self.assertNotIn("hyprseat-e2e-other", self.pw("mslab14", theirs, "pw-cli", "ls", "Node"))
        # ...that plays on the seat's output in the broker, and nowhere else
        def links():
            return self.pw(BROKER, broker, "pw-link", "-l")
        wait_for(lambda: "hyprseat-e2e-hdmi:playback_FL" in links() and "|<-" in links(), 15, "the bridge's link")
        self.assertNotRegex(links(), r"hyprseat-e2e-other:playback_FL\n\s+\|<-", "played on another output")
        # the broker reaches mslab14's PipeWire, and nothing else of theirs
        def acl(path):
            return subprocess.run(["getfacl", "-p", str(path)], capture_output=True, text=True).stdout
        self.assertIn(f"user:{BROKER}:rw", acl(theirs))
        self.assertNotIn(BROKER, acl(theirs.parent))

        # their PipeWire starts over (its usual cure): their sound is back, and they did nothing
        subprocess.run(["systemctl", "--user", "--machine=mslab14@.host", "restart", "pipewire.service"], check=True)
        wait_for(lambda: "their PipeWire ended" in self.daemon.tail(), 20, "the bridge to be missed")
        wait_for(lambda: bridged in self.pw("mslab14", theirs, "pw-cli", "ls", "Node") and "|<-" in links(), 20,
                 lambda: f"the seat's audio again\n{self.audio_log()}")

        # the seat stops: the bridge goes, and the broker's way in
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: "hyprseat-e2e-hdmi:playback_FL\n  |<-" not in links(), 10, "the bridge to go")
        wait_for(lambda: BROKER not in acl(theirs), 5, "the broker's way in to be closed")

    def test_a_seats_sound_comes_back_after_a_restart_of_the_daemon(self):
        """Within seconds, though systemd waits for all that is in the cgroup of a service it restarts,
        and the seat's panel is: open as long as somebody is signed in there. And what was sent to the
        seat from another screen still is. So it is after a crash."""
        if not APP.exists():
            self.skipTest("hyprseat-app is not built")
        run = self.audio_daemon(service=True, panel=True)
        self.start_a()
        b = self.start_seat(user="mslab14")
        hdmi, other = "hyprseat-e2e-hdmi", "hyprseat-e2e-other"

        def heard():
            return self.played_on(run) & self.bridged("mslab14").keys()

        wait_for(lambda: heard() == {hdmi}, 20, lambda: f"the seat's sound\n{self.audio_log()}")
        self.assertEqual(self.cli("audio", "Virtual-1", "e2e").returncode, 0)
        wait_for(lambda: heard() == {hdmi, other}, 20, "Virtual-1's sound at the seat")
        for times, again in enumerate((self.daemon.restart, self.daemon.kill), 1):
            wait_for(lambda: self.panel_of("mslab14"), 20, lambda: f"the seat's panel\n{self.daemon.tail(20)}")
            since = time.monotonic()
            again()
            wait_for(lambda: self.daemon.tail(200).count("taken over from the daemon before") == times, 30,
                     lambda: f"the seat to be taken over\n{self.daemon.tail(20)}")
            took = time.monotonic() - since
            self.assertEqual(self.b_proc("mslab14"), b, "B's session started again")
            wait_for(lambda: heard() == {hdmi, other}, 20,
                     lambda: f"the seat's sound again\n{self.daemon.tail(20)}\n{self.audio_log()}")
            silent = time.monotonic() - since
            self.assertLess(silent, 15, f"the next daemon had the seat after {took:.1f} s\n{self.daemon.tail(30)}")
            self.assertRegex(self.cli("audio").stdout, r"Virtual-1\te2e\thyprseat-e2e-other\tdetached")
        # both go with the seat, and the next daemon hears nothing of what was sent there
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: self.played_on(run) == set(), 10, "the bridge to go")
        self.assertNotIn("detached", self.cli("audio").stdout)
        wait_for(lambda: json.loads((self.run_dir / "seats.json").read_text())["routes"] == {}, 5,
                 "what was sent there to be forgotten")

    def test_a_seat_keeps_its_sound_where_it_was(self):
        """Once its user's PipeWire starts over, as at each sign-in: the seat's own screen plays, not
        whichever output came first, and each has the volume it had."""
        dev = self.mice[-1]
        if len(self.mice) < 2:
            self.skipTest("needs two test mice")
        self.audio_daemon(devices=[f"{dev.port}=hyprseat-e2e-yeti,hyprseat-e2e-mic"])
        self.start_a()
        self.start_seat(user="mslab14")
        theirs = Path(f"/run/user/{ids('mslab14')[0]}/pipewire-0")
        hdmi, yeti = "hyprseat-e2e-hdmi", "hyprseat-e2e-yeti"
        r = self.cli("share", dev.id, "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        wait_for(lambda: self.bridged("mslab14").keys() >= {hdmi, yeti}, 20, "both outputs in mslab14's PipeWire")

        def wpctl(*args):
            return self.pw("mslab14", theirs, "wpctl", *args)

        def plays():
            m = re.search(r'node\.name = "hyprseat\.([^"]*)"', wpctl("inspect", "@DEFAULT_AUDIO_SINK@"))
            return m and m[1]

        def volumes():
            nodes = self.bridged("mslab14")
            return {n: wpctl("get-volume", str(nodes[n]["id"])).split()[1:2] for n in (hdmi, yeti) if n in nodes}

        wait_for(lambda: plays() == hdmi, 10, lambda: f"the seat's screen to play, not {plays()}")
        nodes = self.bridged("mslab14")
        self.assertGreater(nodes[hdmi]["priority.session"], nodes[yeti]["priority.session"])
        want = {hdmi: ["0.30"], yeti: ["0.70"]}
        for n in want:
            wpctl("set-volume", str(nodes[n]["id"]), want[n][0])
        wait_for(lambda: volumes() == want, 10, lambda: f"the volumes to be set, not {volumes()}")
        time.sleep(3)  # WirePlumber writes them down a little later
        subprocess.run(["systemctl", "--user", "--machine=mslab14@.host", "restart", "pipewire.service"], check=True)
        wait_for(lambda: volumes() == want, 30, lambda: f"each output's volume again, not {volumes()}")
        wait_for(lambda: plays() == hdmi, 10, lambda: f"the seat's screen to play, not {plays()}")

    def test_the_broker_is_let_into_no_file_a_user_points_it_to(self):
        """Their runtime directory is theirs: their PipeWire may turn out to be a link to anything."""
        run = self.audio_daemon()
        theirs = self.root / "user-runtime" / str(ids("mslab14")[0])
        theirs.unlink()
        theirs.mkdir()
        (theirs / "pipewire-0").symlink_to(self.policy)
        os.chown(theirs, *ids("mslab14"))
        before = self.policy.stat()
        # and what the daemon writes where the broker's account may leave a link
        (run / "bridge-seat-hyprseat-e2e.conf").symlink_to(self.policy)
        self.start_a()
        self.start_seat(user="mslab14")
        wait_for(lambda: "pipewire-0 is not a socket of theirs" in self.daemon.tail(), 20, "the link to be refused")
        after = self.policy.stat()
        self.assertEqual((after.st_mode, after.st_uid, after.st_gid, after.st_size),
                         (before.st_mode, before.st_uid, before.st_gid, before.st_size))
        self.assertFalse((run / "bridge-seat-hyprseat-e2e.conf").is_symlink())
        self.assertNotIn(BROKER, subprocess.run(["getfacl", "-p", str(self.policy)], capture_output=True, text=True).stdout)

    def pipewire_of(self, user):
        """The PipeWire of a `user` who is signed in nowhere: of their manager, started for the test."""
        uid = ids(user)[0]
        # one left from their last sign-in ends by itself, ten seconds after it: under this test
        subprocess.run(["loginctl", "terminate-user", user], capture_output=True, check=False)
        wait_for(lambda: not Path(f"/run/systemd/users/{uid}").exists(), 20, f"what is left of {user} to end")
        subprocess.run(["systemctl", "start", f"user@{uid}.service"], check=True)
        self.addCleanup(subprocess.run, ["systemctl", "stop", f"user@{uid}.service"], check=False)
        theirs = Path(f"/run/user/{uid}/pipewire-0")
        wait_for(theirs.exists, 10, f"{user}'s PipeWire socket")
        return theirs

    def test_admins_hear_the_outputs_no_seat_holds(self):
        # mslab15, an admin here, with a display provider and a PipeWire of their own (their user
        # manager, for the test); mslab14 has the seat on Virtual-2
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.policy.write_text(f"admin = {admin}\nadmin = mslab15\nuser = mslab14\n"
                               + "".join(f"allow-port = {m.port}\n" for m in self.mice))
        theirs = self.pipewire_of("mslab15")
        self.audio_daemon()
        self.start_a()
        self.start_seat(user="mslab14")

        def sinks():
            out = self.pw("mslab15", theirs, "pw-cli", "ls", "Node")
            return {n for n in ("hyprseat.hyprseat-e2e-other", "hyprseat.hyprseat-e2e-hdmi") if n in out}

        self.assertEqual(sinks(), set(), "audio before a provider")
        # the provider watches its session through the compositor's socket: a listening one is enough
        session = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.addCleanup(session.close)
        session.bind(str(self.root / "wayland-mslab15"))
        os.chmod(self.root / "wayland-mslab15", 0o666)
        session.listen(4)
        provider = self.spawn(Provider("provider-mslab15", self.workdir, self.cli_path, self.socket,
                                       {"PATH": "/usr/bin", "WAYLAND_DISPLAY": str(self.root / "wayland-mslab15")},
                                       ids("mslab15")))
        # Virtual-1's audio, not Virtual-2's: the seat of mslab14 holds it
        wait_for(lambda: sinks() == {"hyprseat.hyprseat-e2e-other"}, 20, "the free output's audio")
        # under any card of their own: they hear what they heard before (broker::ADMINS)
        self.assertEqual(self.bridged("mslab15")["hyprseat-e2e-other"]["priority.session"], 500)
        # the seat ends: its output's audio is the admin's too
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: sinks() == {"hyprseat.hyprseat-e2e-other", "hyprseat.hyprseat-e2e-hdmi"}, 20,
                 "the audio of the output the seat left")
        # the provider (the admin's session) goes: so does its audio
        provider.stop()
        wait_for(lambda: sinks() == set(), 20, "the admin's audio to go")

    def test_an_outputs_audio_can_leave_its_monitor(self):
        # mslab15, an admin with a PipeWire of their own; mslab14's seat on Virtual-2
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.policy.write_text(f"admin = {admin}\nadmin = mslab15\nuser = mslab14\n"
                               + "".join(f"allow-port = {m.port}\n" for m in self.mice))
        admins = self.pipewire_of("mslab15")
        self.audio_daemon()
        self.start_a()
        self.start_seat(user="mslab14")
        session = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.addCleanup(session.close)
        session.bind(str(self.root / "wayland-mslab15"))
        os.chmod(self.root / "wayland-mslab15", 0o666)
        session.listen(4)
        self.spawn(Provider("provider-mslab15", self.workdir, self.cli_path, self.socket,
                            {"PATH": "/usr/bin", "WAYLAND_DISPLAY": str(self.root / "wayland-mslab15")},
                            ids("mslab15")))
        other, hdmi = "hyprseat.hyprseat-e2e-other", "hyprseat.hyprseat-e2e-hdmi"

        def sinks(user, remote):
            out = self.pw(user, remote, "pw-cli", "ls", "Node")
            return {n for n in (other, hdmi) if n in out}

        seat = Path(f"/run/user/{ids('mslab14')[0]}/pipewire-0")
        both = lambda: (sinks("mslab14", seat), sinks("mslab15", admins))
        wait_for(lambda: both() == ({hdmi}, {other}), 20, "each output's audio with its monitor")
        listed = self.cli("audio").stdout
        self.assertRegex(listed, r"Virtual-2\te2e\thyprseat-e2e-hdmi\n")
        self.assertRegex(listed, r"Virtual-1\tseat0\thyprseat-e2e-other\n")
        # Virtual-1's audio detached to the seat: it hears both, the admin nothing
        r = self.cli("audio", "Virtual-1", "e2e")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stdout, r"Virtual-1\te2e\thyprseat-e2e-other\tdetached")
        wait_for(lambda: both() == ({hdmi, other}, set()), 20, "Virtual-1's audio on the seat")
        # the seat's own output's audio to the admins: the seat keeps only what was sent to it
        self.assertEqual(self.cli("audio", "Virtual-2", "seat0").returncode, 0)
        wait_for(lambda: both() == ({other}, {hdmi}), 20, "Virtual-2's audio to the admin")
        # follow again
        self.assertEqual(self.cli("audio", "Virtual-1", "follow").returncode, 0)
        self.assertEqual(self.cli("audio", "Virtual-2", "follow").returncode, 0)
        wait_for(lambda: both() == ({hdmi}, {other}), 20, "each output's audio with its monitor again")
        # refused: an output without audio, a seat that does not run, a seat user
        self.assertIn("has no audio", self.cli("audio", "Virtual-3", "e2e").stderr)
        self.assertIn("no seat", self.cli("audio", "Virtual-1", "nope").stderr)
        self.assertNotEqual(self.cli("audio", "Virtual-1", "e2e", user=ids("mslab14")).returncode, 0)
        # what was detached to a seat ends with it
        self.assertEqual(self.cli("audio", "Virtual-1", "e2e").returncode, 0)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: sinks("mslab15", admins) == {other, hdmi}, 20, "all the audio to the admin")
        self.assertNotIn("detached", self.cli("audio").stdout)

    def shared_nodes(self, user):
        """The broker's shared "Yeti" in `user`'s own PipeWire: its nodes there, by media class."""
        remote = Path(f"/run/user/{ids(user)[0]}/pipewire-0")
        try:
            objects = json.loads(self.pw(user, remote, "pw-dump") or "[]")
        except ValueError:
            return {}
        out = {}
        for o in objects:
            props = (o.get("info") or {}).get("props") or {}
            name = props.get("node.name", "")
            if name in ("hyprseat.hyprseat-e2e-yeti", "hyprseat.hyprseat-e2e-mic"):
                out[name] = props.get("media.class")
        return out

    def test_shared_audio_reaches_each_seat_it_is_shared_with(self):
        if len(self.mice) < 3 or len(self.users) < 2:
            self.skipTest("needs three test mice and two test accounts")
        # the third mouse stands for a USB sound card: its port's audio is the broker's "Yeti"
        dev = self.mice[2]
        run = self.audio_daemon(devices=[f"{dev.port}=hyprseat-e2e-yeti,hyprseat-e2e-mic"])
        self.start_a(outputs=3)
        self.start_seat("e2e", "mslab14", "Virtual-2", 0)
        self.start_seat("e2e2", "mslab15", "Virtual-3", 1)
        both = {"hyprseat.hyprseat-e2e-yeti": "Audio/Sink", "hyprseat.hyprseat-e2e-mic": "Audio/Source"}
        self.assertEqual(self.shared_nodes("mslab14"), {})
        r = self.cli("share", dev.id, "e2e", "e2e2")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        # the headphones and the microphone, in each seat user's own PipeWire
        for u in ("mslab14", "mslab15"):
            wait_for(lambda u=u: self.shared_nodes(u) == both, 20, f"the shared audio in {u}'s PipeWire")
        # no longer shared with e2e2: its user loses it, the other keeps it
        self.assertEqual(self.cli("share", dev.id, "e2e").returncode, 0)
        wait_for(lambda: self.shared_nodes("mslab15") == {}, 20, "mslab15 to lose the shared audio")
        self.assertEqual(self.shared_nodes("mslab14"), both)
        self.assertEqual(self.cli("unshare", dev.id).returncode, 0)
        wait_for(lambda: self.shared_nodes("mslab14") == {}, 20, "mslab14 to lose the shared audio")

    def test_a_shared_device_is_open_to_its_seats_users_only(self):
        if len(self.mice) < 3 or len(self.users) < 2:
            self.skipTest("needs three test mice and two test accounts")
        key = self.stick("ext4", key=True)
        self.start_a(outputs=3)
        self.start_seat("e2e", "mslab14", "Virtual-2", 0)
        self.start_seat("e2e2", "mslab15", "Virtual-3", 1)
        r = self.cli("share", key.port, "e2e", "e2e2")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")

        def acl():
            out = subprocess.run(["getfacl", "-p", "-n", *map(str, key.nodes())], capture_output=True, text=True).stdout
            return {int(l.split(":")[1]) for l in out.splitlines() if re.match(r"user:\d+:", l)}

        b, c = ids("mslab14")[0], ids("mslab15")[0]
        wait_for(lambda: key.nodes() and acl() == {b, c}, 15, "the key open to both seat users")
        self.assertEqual({os.stat(n).st_uid for n in key.nodes()}, {0})
        self.assertEqual(self.udev_seat(key.nodes()[0]), "seat-hyprseat-shared")
        # mslab15 holds it; then it is no longer shared with e2e2: not theirs any more, and what they
        # hold is dead (the key is replugged)
        holder = subprocess.Popen(
            ["python3", "-c", "import os,sys\nfd=os.open(sys.argv[1], os.O_RDWR|os.O_NONBLOCK)\nprint('open', flush=True)\n"
             "sys.stdin.readline()\ntry:\n os.read(fd, 64); print('alive')\nexcept OSError as e: print(e.errno)",
             str(key.nodes()[0])],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, user=c, group=ids("mslab15")[1], extra_groups=[])
        self.addCleanup(holder.kill)
        self.assertEqual(holder.stdout.readline().strip(), "open")
        door = self.door("mslab14")
        wait_for(lambda: os.path.ismount(door), 15, "mslab14's door to the stick")
        w = self.as_user("mslab14", "sh", "-c", f"echo the last thing > '{door}/note'")
        self.assertEqual(w.returncode, 0, w.stderr)
        self.assertEqual(self.cli("share", key.port, "e2e").returncode, 0)
        wait_for(lambda: key.nodes() and acl() == {b}, 15, "the key open to mslab14 only")
        out, _ = holder.communicate("\n", timeout=10)
        self.assertIn(out.strip(), (str(errno.EIO), str(errno.ENODEV)), "mslab15 still reads the key")
        # it is a stick too, closed before that: what mslab14 wrote last is on it
        self.assertEqual(key.written("note"), "the last thing\n", self.daemon.tail(20))
        # unshared: back where it was, nobody's
        self.assertEqual(self.cli("unshare", key.port).returncode, 0)
        wait_for(lambda: key.nodes() and self.udev_seat(key.nodes()[0]) == "seat-hyprseat-park", 15,
                 "the key back where it was")
        self.assertEqual(acl(), set())

    def test_a_bridge_whose_output_is_gone_plays_nowhere(self):
        # the seat's output audio is not in the broker (its monitor unplugged): its stream must not
        # fall back on what the broker has (another seat's output); the broker refuses it instead
        run = self.audio_daemon(node="hyprseat-e2e-gone")
        self.start_a()
        self.start_seat(user="mslab14")
        wait_for(lambda: "No such entity" in self.audio_log(), 20, "the broker to refuse the stream")
        deadline = time.monotonic() + 3
        while time.monotonic() < deadline:
            links = self.pw(BROKER, run / "pipewire-0", "pw-link", "-l")
            self.assertNotIn("|<-", links, "the stream fell back on another node")
            time.sleep(0.1)

    def test_a_seat_needs_a_greeter_account_for_a_login_screen(self):
        self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("greeter account", r.stderr)
        self.assert_nothing_left()

    def test_the_stock_sddm_greeter_connects_and_shows(self):
        sddm = Path("/usr/bin/sddm-greeter-qt6")
        if not sddm.exists():
            self.skipTest("no sddm-greeter-qt6")
        self.greeter_daemon(greeter=sddm)
        self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        wait_for(lambda: "a greeter connected" in self.daemon.tail(), 30, "SDDM's greeter to connect")
        clients = lambda: json.loads(self.b_hyprctl("-j", "clients", user=GREETER) or "[]")
        wait_for(lambda: len(clients()) == 1, 30, "SDDM's greeter to map its window")
        print(f"\nthe login screen shows {[c.get('class') for c in clients()]}", end=" ")
        shot = os.environ.get("HYPRSEAT_SCREENSHOT")
        if shot:  # to look at it: a path writable by the greeter account
            time.sleep(3)  # the theme's first frames
            runtime = Path(f"/run/user/{pwd.getpwnam(GREETER).pw_uid}")
            display = next(p.name for p in runtime.iterdir() if p.name.startswith("wayland-") and not p.name.endswith(".lock"))
            subprocess.run(["grim", shot], env={"XDG_RUNTIME_DIR": str(runtime), "WAYLAND_DISPLAY": display},
                           user=GREETER, check=False, timeout=20)
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()
        wait_for(lambda: self.sessions_of(GREETER) == [], 15, "the login screen's session to close")

    def test_an_agent_dying_while_a_lives_is_replaced(self):
        import drm

        self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
        with drm.keeps_its_signal(self.master, self.pipes[1]):
            # by process name (comm, 15 characters): -f would match any command line naming the agent
            subprocess.run(["pkill", "-u", str(self.user[0]), "-x", "hyprseat-lease-"], check=True)
            # A revokes the lease of a client that went away; the seat asks the provider again by itself
            wait_for(lambda: self.b_outputs() == {"Virtual-2"} and re.search(r"e2e\s+running", self.cli("status").stdout)
                     and "asking for Virtual-2 again" in self.daemon.tail(), 20, "B to get Virtual-2 back")
        self.assertEqual(self.b_proc(), b)
        self.assertEqual(len(self.master.lessees()), 1, "one lease, the new one")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_b_exiting_ends_the_seat(self):
        self.start_a()
        b = self.start_seat()
        os.kill(b, signal.SIGKILL)
        wait_for(lambda: "no secondary seats" in self.cli("status").stdout, 15, "the seat to end")
        self.assertFalse(self.rules("e2e").exists())
        wait_for(lambda: self.master.lessees() == [], 10, "the lease to end")

    def assert_guarded(self):
        """The guard is on (docs/design/security.md), and there is one, whichever daemons there were.
        Skips where the kernel cannot run it: where it can, one that is off is a failure."""
        lsm = Path("/sys/kernel/security/lsm")
        modules = lsm.read_text().strip() if lsm.exists() else "none"
        if "bpf" not in modules.split(",") or not Path("/sys/kernel/btf/vmlinux").exists():
            self.skipTest(f"no BPF LSM in this kernel (its security modules: {modules})")
        guard = self.guard_check()
        self.assertEqual(guard["status"], "ok", f"{guard}\n{self.daemon.tail()}")
        wait_for(lambda: harness.guards() == 1, 5, "one guard in the kernel")

    def guard_check(self):
        """What `hyprseat doctor` says of the guard."""
        checks = json.loads(self.cli("doctor", "--json").stdout)["checks"]
        return next(c for c in checks if c["id"] == "guard")

    NVIDIAS = 0x52, 0x53  # requests of its driver's: GRANT_PERMISSIONS and REVOKE_PERMISSIONS

    def assert_kept_to_its_screen(self, lease, user="mslab14"):
        """A program of `user`'s with that lease gets no framebuffer, not even its own, by any request
        that gives one, or a buffer, for its number; nor a 32-bit program, whose requests go another way."""
        import drm

        GETFB, GETFB2, GEM_OPEN = 0xAD, 0xCE, 0x0B
        self.assertEqual(os.fstat(lease).st_rdev, os.stat(self.card).st_rdev, "not a lease of the test card")
        found, asked = harness.as_user(ids(user), lambda: [
            drm.framebuffers(lease), [drm.asked(lease, r) for r in (GETFB, GETFB2, GEM_OPEN, *self.NVIDIAS)]])
        self.assertEqual(found, [])
        self.assertEqual(asked, [errno.EACCES] * 3 + [errno.EINVAL] * 2)
        asked = harness.as_user(ids(user), lambda: [drm.asked_by_32_bits(lease, r) for r in (GETFB, GETFB2, GEM_OPEN)])
        if asked != "SIGSEGV":  # a kernel that runs no 32-bit programs
            self.assertEqual(asked, [errno.EACCES] * 3)

    def assert_named_soon(self, lease, user="mslab14"):
        """The lease of a seat that ran when the guard began has its name a moment later: nobody waits for
        it (`guard::name_held`)."""
        import drm

        wait_for(lambda: harness.as_user(ids(user), lambda: drm.framebuffers(lease)) == [], 10, "the lease to have a name")
        self.assert_kept_to_its_screen(lease, user)

    def assert_told_once(self, seat="e2e", user="mslab14"):
        """The admin, and the log, of a program that went for another screen's picture; the notice."""
        said = f"{seat}: a program of {user}'s"
        wait_for(lambda: said in self.daemon.tail(400), 10, "the daemon to hear of it")
        self.assertRegex(self.daemon.tail(400), rf"{said} \(pid \d+\) went for another screen's picture")
        self.assertEqual(self.daemon.tail(400).count("went for another screen's picture"), 1)
        notices = [line for line in self.cli("notices").stdout.splitlines() if "peeked" in line]
        self.assertEqual(len(notices), 1, notices)
        self.assertRegex(notices[0], rf"\b{seat}\b.*{user}")
        self.assertNotIn("peeked", self.cli("notices", user=ids(user)).stdout)
        return notices[0]

    def stand_in(self, got):
        """A compositor with code of its user's in it (`STAND_IN`): `got`, which has its `n`th `lease`."""
        shutil.copy(Path(__file__).with_name("drm.py"), self.root / "drm.py")
        self.said = self.root / "said"
        self.said.touch()
        self.said.chmod(0o666)  # by the seat's user, wherever a compositor's output goes
        program = self.root / "hyprseat-fake-b.py"
        program.write_text(STAND_IN.replace("GOT", got))
        return self.fake_b(f"exec python3 -B {program}")

    def tell_stand_in(self):
        """Which picture there is for it to show, the main desktop's, and where."""
        import dataclasses

        v1, v2 = self.pipes[:2]
        theirs = self.master.scanout(v1)
        (self.root / "told").write_text(json.dumps([dataclasses.astuple(v2), theirs]))
        return theirs

    def becomes(self, script):
        """What the service runs from its next start on, as an upgrade changes it: a script that ends in
        a hyprseatd with "$@"."""
        program = self.root / "hyprseatd"
        program.write_text(f"#!/bin/bash\n{script}\n")
        program.chmod(0o755)
        return program

    def upgradable_daemon(self, script, hyprland=B_HYPRLAND, room=528):
        """Replaces the daemon with a service that runs what `becomes` says."""
        self.daemon.stop()
        d = ServiceDaemon(self.workdir, self.socket, self.policy, self.run_dir, self.pam_dir, hyprland)
        d.args[d.args.index(str(DAEMON))] = str(self.becomes(script))
        d.args[d.args.index("FileDescriptorStoreMax=528")] = f"FileDescriptorStoreMax={room}"
        self.daemon = self.spawn(d)
        # (the last thing done: a guard that stays in systemd's store is not left for the next test)
        self.addCleanup(subprocess.run, ["systemctl", "clean", "--what=fdstore", d.unit], capture_output=True)

    def next_daemon(self, end):
        """`end` ends the daemon, and another takes its seats over, or says why not."""
        before, taken = self.daemon.main_pid(), self.daemon.tail(400).count("taken over")
        end()
        wait_for(lambda: self.daemon.main_pid() not in (0, before), 30, "the next daemon")
        wait_for(lambda: self.daemon.tail(400).count("taken over") > taken, 30, "the seat to be taken over")
        wait_for(lambda: self.cli("status").returncode == 0, 30, "it to answer")

    def another_build(self, was, now):
        """hyprseatd with something in its guard called otherwise, by a name as long."""
        built = DAEMON.read_bytes()
        self.assertTrue(was in built, was)
        program = self.root / f"hyprseatd-{now.strip(bytes(1)).decode().replace('/', '-')}"
        program.write_bytes(built.replace(was, now))
        program.chmod(0o755)
        return program

    def test_a_desktop_that_goes_for_another_screens_picture_ends(self):
        """Whoever has a seat's lease (its compositor, a plugin in it) is a master of the whole card to
        the kernel: the guard keeps the others' framebuffers from it, and ends who shows one, by a page
        flip here (the tests after this do it by other requests)."""
        import drm

        a = self.start_a()
        self.assert_guarded()
        # what the admin must hear is not one of the notices to the seats
        self.assertEqual(self.cli("settings", "notices", "off").returncode, 0)
        v1, v2 = self.pipes[:2]
        b = self.start_seat()
        wait_for(lambda: self.master.scanout(v2), 10, "B scanning out on Virtual-2")
        theirs = self.master.scanout(v1)
        self.assertIn(theirs, drm.framebuffers(self.master.fd), "the main desktop reaches its own")
        # something its user started there, on its own as what a panel starts is
        self.b_hyprctl("eval", 'hl.exec_cmd("setsid -f sleep 1234")')
        self.addCleanup(subprocess.run, ["pkill", "-u", "mslab14", "-x", "sleep"])
        theirs_still = lambda: subprocess.run(["pgrep", "-u", "mslab14", "-xf", "sleep 1234"], capture_output=True).stdout
        wait_for(theirs_still, 5, "a program at the seat")
        session = re.search(r"/session-(\w+)\.scope", Path(f"/proc/{b}/cgroup").read_text())[1]
        lease = drm.held_lease(b)
        self.addCleanup(os.close, lease)

        self.assert_kept_to_its_screen(lease)
        self.assertEqual(self.b_proc(), b, "nobody ends for asking")
        # one in a container has an id of its user's that is no account's (/etc/subuid): it is told as theirs
        accounts = {a.pw_uid for a in pwd.getpwall()}
        sub = next(i for i in range(165536, 1 << 31) if i not in accounts)
        self.assertEqual(harness.as_user((sub, sub), lambda: drm.flip(lease, v2, theirs)), "SIGKILL")
        wait_for(lambda: "no secondary seats" in self.cli("status").stdout, 15, "the desktop there to end")
        # all of it, as at any end
        wait_for(lambda: not theirs_still(), 5, "the programs there to end")
        wait_for(lambda: not self.session_props(session), 10, "its session to close")
        # what it kept is of no use after either
        self.assert_kept_to_its_screen(lease)
        self.assert_told_once()
        self.assert_nothing_left()
        wait_for(lambda: self.master.scanout(v2) != theirs, 10, "the picture to leave Virtual-2")
        self.assertIn(theirs, drm.framebuffers(self.master.fd), "the main desktop still has its own")
        self.assertTrue(a.alive())

    def test_a_compositor_that_goes_for_a_picture_as_it_starts(self):
        """The guard knows whose a lease is before the seat has it, and the admin hears of a desktop
        that never was: a stand-in goes for the picture as soon as it has its lease."""
        self.restart_daemon(self.stand_in('say("it gets", drm.framebuffers(lease)); show(lease)'))
        self.start_a()
        self.assert_guarded()
        theirs = self.tell_stand_in()
        since = time.monotonic()
        self.failed_start("the compositor refused the lease")
        self.assertLess(time.monotonic() - since, 10)
        self.assertEqual(self.said.read_text(), "it gets []\n")
        self.assert_told_once()
        self.assert_nothing_left()
        wait_for(lambda: self.master.scanout(self.pipes[1]) != theirs, 10, "the picture to leave Virtual-2")

    def test_a_login_screen_comes_back_from_a_desktop_that_goes_for_a_picture(self):
        """Such a desktop ends and the seat does not: whoever sits there next signs in."""
        import drm

        self.greeter_daemon()
        self.set_password("mslab15")
        self.start_a()
        self.assert_guarded()
        v1, v2 = self.pipes[:2]
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        g = Greeter(self.greeter_socket())
        g.connect()
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        wait_for(lambda: self.b_proc("mslab15") is not None, 15, "mslab15's desktop")
        wait_for(lambda: self.b_outputs("mslab15") == {"Virtual-2"}, 15, "mslab15's desktop to show Virtual-2")
        lease = drm.held_lease(self.b_proc("mslab15"))
        self.addCleanup(os.close, lease)
        theirs = self.master.scanout(v1)
        self.assertEqual(harness.as_user(ids("mslab15"), lambda: drm.commit(lease, v2, theirs)), "SIGKILL")
        wait_for(lambda: re.search(r"e2e\s+greeter\s+Virtual-2\s+user -", self.cli("status").stdout), 20,
                 "the login screen to be back")
        wait_for(lambda: self.b_outputs(GREETER) == {"Virtual-2"}, 15, "the login screen to show Virtual-2")
        wait_for(lambda: self.master.scanout(v2) not in (0, theirs), 10, "its picture there")
        self.assertIsNone(self.b_proc("mslab15"))
        # the lease that a program left behind keeps is no longer the seat's
        self.assert_kept_to_its_screen(lease, "mslab15")
        self.assert_told_once(user="mslab15")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_a_login_screen_comes_back_from_one_that_does_as_it_gets_another_lease(self):
        self.greeter_daemon()
        self.restart_daemon(self.stand_in('say(os.getuid(), "has", n); n == 2 and show(lease)'), greeter="/usr/bin/true")
        self.set_password("mslab15")
        self.start_a()
        self.assert_guarded()
        self.tell_stand_in()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        g = Greeter(self.greeter_socket())
        g.connect()
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        theirs, screen = f"{ids('mslab15')[0]} has", f"{ids(GREETER)[0]} has 1"
        wait_for(lambda: f"{theirs} 1" in self.said.read_text(), 20, "mslab15's desktop to have its lease")
        # its agent ends: the seat asks for its screen again
        subprocess.run(["pkill", "-u", str(self.user[0]), "-x", "hyprseat-lease-"], check=True)
        wait_for(lambda: f"{theirs} 2" in self.said.read_text(), 30, "it to have another")
        wait_for(lambda: self.said.read_text().count(screen) == 2, 30, "the login screen to be back")
        wait_for(lambda: re.search(r"e2e\s+greeter\s+Virtual-2\s+user -", self.cli("status").stdout), 10, "it to run")
        self.assertNotIn("nobody ended it", self.said.read_text())
        self.assert_told_once(user="mslab15")

    def test_a_running_seat_stays_guarded_across_restarts_of_the_daemon(self):
        """The guard outlives its daemon as the seats do, with whose the leases are: also that of a
        program left behind by a desktop that ended. A seat that a daemon without a guard started (an
        older Hyprseat) has it from the next one. All that also with an older unit, whose store has no
        room of the guard's own."""
        import drm

        self.upgradable_daemon(f'exec {DAEMON} "$@" --guard none', room=512)
        self.start_a(outputs=3)
        v1, v2 = self.pipes[:2]
        b = self.start_seat()
        wait_for(lambda: self.master.scanout(v2), 10, "B scanning out on Virtual-2")
        lease = drm.held_lease(b)
        self.addCleanup(os.close, lease)
        theirs = self.master.scanout(v1)
        self.assertIn(theirs, harness.as_user(ids("mslab14"), lambda: drm.framebuffers(lease)), "no guard yet")
        self.becomes(f'exec {DAEMON} "$@"')
        self.next_daemon(self.daemon.restart)
        self.assert_guarded()
        self.assert_named_soon(lease)

        # another desktop ends, but for one program of its (A's provider went with its daemon)
        self.spawn(Provider("provider-again", self.workdir, self.cli_path, self.socket, self.a_env(), self.user))
        left = drm.held_lease(self.start_seat("e2e2", "mslab15", "Virtual-3", 1))
        self.addCleanup(os.close, left)
        self.assertEqual(self.cli("stop", "e2e2").returncode, 0)
        # and they try all the while
        stop, stopping = os.pipe()

        def tries():
            found = set()
            while not select.select([stop], [], [], 0)[0]:
                found.update(drm.framebuffers(lease), drm.framebuffers(left))
            return sorted(found)

        found = harness.start_as_user(ids("mslab14"), tries)
        for end in (self.daemon.restart, self.daemon.kill):
            self.next_daemon(end)
            self.assert_guarded()
            self.assert_kept_to_its_screen(lease)
            self.assert_kept_to_its_screen(left, "mslab15")
            self.assertEqual(self.b_proc(), b, "B's session started again")
        os.write(stopping, b".")
        self.assertEqual(found(), [], "between one daemon and the next")
        self.assertNotIn("has no guard", self.daemon.tail(400))
        self.assertNotIn("will end the seats", self.daemon.tail(400))

        behind = self.left_in_the_session_of(b)
        self.assertEqual(harness.as_user(ids("mslab14"), lambda: drm.set_plane(lease, v2, theirs)), "SIGKILL")
        wait_for(lambda: "no secondary seats" in self.cli("status").stdout, 15, "the desktop there to end")
        self.assertIsNotNone(behind.wait(5), "it ends with a session that another daemon started")
        told = self.assert_told_once()
        # an admin who is away until then hears of it from the next daemon too, as something of then
        self.daemon.restart()
        self.assertEqual(self.assert_told_once(), told)
        # the service stops, the programs left behind keep their copies: the guard stays, in systemd's store
        self.daemon.stop()
        self.assertEqual(harness.guards(), 1)
        self.assert_kept_to_its_screen(lease)
        self.assert_kept_to_its_screen(left, "mslab15")
        subprocess.run(["systemctl", "clean", "--what=fdstore", self.daemon.unit], check=True)
        wait_for(lambda: harness.guards() == 0, 10, "the guard to go with its unit")

    def test_a_guard_that_cannot_start_leaves_the_one_before(self):
        """The guard of the daemon before goes on when the next one's does not start (another kernel's
        limits, a bug); one that starts, and cannot go on with what that left, gives the running seats'
        leases their names again."""
        import drm

        self.upgradable_daemon(f'exec {DAEMON} "$@"')
        self.start_a()
        self.assert_guarded()
        b = self.start_seat()
        wait_for(lambda: self.master.scanout(self.pipes[1]), 10, "B scanning out on Virtual-2")
        lease = drm.held_lease(b)
        self.addCleanup(os.close, lease)

        # with a hook that no kernel has
        hook = b"fexit/drm_framebuffer_lookup"
        self.becomes(f'exec {self.another_build(hook, hook[:-1] + b"_")} "$@"')
        self.next_daemon(self.daemon.restart)
        self.assertEqual(self.guard_check()["status"], "warn")
        self.assertEqual(harness.guards(), 1)
        self.assert_kept_to_its_screen(lease)
        self.becomes(f'exec {DAEMON} "$@"')
        self.next_daemon(self.daemon.restart)
        self.assert_guarded()
        self.assert_kept_to_its_screen(lease)

        # what systemd kept by the name of the leases' map is none
        self.becomes('eval "exec $((3 + LISTEN_FDS))</dev/null"\n'
                     'export LISTEN_FDS=$((LISTEN_FDS + 1)) LISTEN_FDNAMES="$LISTEN_FDNAMES:guard.leases.1"\n'
                     f'exec {DAEMON} "$@"')
        self.next_daemon(self.daemon.restart)
        self.assertIn("what the daemon before left does not fit", self.daemon.tail(400))
        self.assert_guarded()
        self.assert_named_soon(lease)
        self.assertEqual(self.b_proc(), b, "B's session started again")

    def test_an_admin_hears_of_a_picture_shown_while_no_service_ran(self):
        """The guard goes on alone when the daemon dies, and ends a compositor that shows the picture:
        the next daemon finds it dead, and says whose it was all the same."""
        import drm

        held = self.root / "held"
        self.upgradable_daemon(f'while [ -e {held} ]; do sleep 0.1; done\nexec {DAEMON} "$@"')
        self.start_a()
        self.assert_guarded()
        v1, v2 = self.pipes[:2]
        b = self.start_seat()
        wait_for(lambda: self.master.scanout(v2), 10, "B scanning out on Virtual-2")
        lease = drm.held_lease(b)
        self.addCleanup(os.close, lease)
        theirs = self.master.scanout(v1)

        def meanwhile():
            held.touch()
            self.daemon.kill()
            wait_for(lambda: self.cli("status").returncode != 0, 10, "the daemon to be gone")
            self.assertEqual(harness.as_user(ids("mslab14"), lambda: drm.show(lease, v2, theirs)), "SIGKILL")
            os.kill(b, signal.SIGKILL)  # had it been the compositor itself
            wait_for(lambda: self.b_proc() is None, 10, "it to be gone")
            held.unlink()

        self.next_daemon(meanwhile)
        self.assert_told_once()
        self.assert_nothing_left()

    def test_a_seats_user_holds_up_no_start_of_the_service(self):
        """systemd ends a service that takes a minute and a half to start, and every seat with it: the
        start waits neither for a compositor that does not answer, nor to look through what the programs
        of a seat have open for leases without a name."""
        self.upgradable_daemon(f'exec {DAEMON} "$@" --guard none', self.stand_in("""
    if os.fork() == 0:
        while not os.path.exists(root + "/now"):
            time.sleep(0.1)
        most = resource.getrlimit(resource.RLIMIT_NOFILE)[1]
        resource.setrlimit(resource.RLIMIT_NOFILE, (most, most))
        for fd in range(64, most):
            os.dup2(lease, fd)
        for _ in range(4):
            if os.fork() == 0:
                break
        else:
            say("programs with", most, "each")
        time.sleep(600)"""))
        self.start_a()
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        compositor = int(subprocess.run(["pgrep", "-u", "mslab14", "-o", "-f", "hyprseat-fake-b.py"],
                                        capture_output=True, text=True).stdout)

        def took(end):
            since = time.monotonic()
            self.next_daemon(end)
            self.assertNotIn("not taken over", self.daemon.tail(400))
            return time.monotonic() - since

        ordinary = took(self.daemon.restart)
        os.kill(compositor, signal.SIGSTOP)
        self.addCleanup(subprocess.run, ["kill", "-CONT", str(compositor)], capture_output=True)
        held = self.root / "held"
        self.becomes(f'while [ -e {held} ]; do sleep 0.1; done\nexec {DAEMON} "$@" --guard none')
        held.touch()
        self.daemon.kill()
        wait_for(lambda: self.cli("status").returncode != 0, 10, "the daemon to be gone")
        self.replug(self.mice[0])
        self.assertLess(took(held.unlink), ordinary + 5, "a compositor that does not answer")
        os.kill(compositor, signal.SIGCONT)

        (self.root / "now").touch()
        wait_for(lambda: "programs" in self.said.read_text(), 60, "programs with many descriptors")
        self.becomes(f'exec {DAEMON} "$@"')
        self.assertLess(took(self.daemon.restart), ordinary + 5, self.said.read_text())
        self.assert_guarded()

    def test_a_seat_gets_no_lease_that_the_guard_does_not_take(self):
        self.start_a()
        self.assert_guarded()
        with harness.guard_full():
            self.failed_start("the lease has no guard")
            self.assert_nothing_left()
        self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")

    def test_what_a_seat_is_refused_a_headset_gets(self):
        """A headset on the main desktop has a lease too, of which the guard knows nothing. NVIDIA's
        driver has requests that it needs and that no seat may make: tried with a guard that takes the test
        card's driver for NVIDIA's."""
        import drm

        self.daemon.stop()
        d = Daemon(self.workdir, self.socket, self.policy, self.run_dir, self.pam_dir)
        d.args[d.args.index(str(DAEMON))] = str(self.another_build(b"nvidia-drm\0", b"vkms\0\0\0\0\0\0\0"))
        self.daemon = self.spawn(d)
        self.start_a(outputs=3)
        self.assert_guarded()
        v1, v2, v3 = self.pipes[:3]
        seats = drm.held_lease(self.start_seat())
        self.addCleanup(os.close, seats)
        wait_for(lambda: self.master.scanout(v2), 10, "B scanning out on Virtual-2")
        headsets, lessee = self.master.lease(v3.objects)
        self.addCleanup(os.close, headsets)
        gets = lambda lease: harness.as_user(ids("mslab14"), lambda: [
            drm.framebuffers(lease), [drm.asked(lease, r) for r in self.NVIDIAS]])
        self.assertEqual(gets(seats), [[], [errno.EACCES] * 2])
        found, asked = gets(headsets)
        self.assertIn(self.master.scanout(v1), found)
        self.assertEqual(asked, [errno.EINVAL] * 2, "the driver's own answer")
        self.master.revoke(lessee)

    def test_the_guard_goes_when_the_service_stops(self):
        self.restart_daemon(service=True)
        self.assert_guarded()
        self.start_a()
        self.start_seat()
        self.daemon.stop()
        wait_for(lambda: harness.guards() == 0, 5, "the guard to go")
        left = subprocess.run(["systemctl", "show", "-P", "SubState", self.daemon.unit], capture_output=True, text=True)
        self.assertEqual(left.stdout.strip(), "dead", "the unit keeps nothing")

    def test_stopping_the_daemon_ends_its_seats_cleanly(self):
        self.start_a()
        self.start_seat()
        self.daemon.proc.send_signal(signal.SIGTERM)
        self.assertEqual(self.daemon.proc.wait(30), 0, self.daemon.tail())
        self.assertIsNone(self.b_proc())
        self.assertFalse(self.rules("e2e").exists(), "left for recovery instead of released")
        wait_for(lambda: self.master.lessees() == [], 10, "the lease to end")

    def start_seat_with_a_keyboard(self):
        """mslab14's seat with a keyboard beside its mouse: the compositor, the keyboard and one more
        reader of its node."""
        kb, = self.park(KEYBOARD)
        self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_mice("mslab14") == {self.mice[0].name}, 10, "B to list its mouse")
        r = self.cli("assign", f"bt:{kb.address}", "e2e")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(20)}")
        wait_for(lambda: self.b_keyboard() is not None, 10, "B to get the keyboard")
        return b, kb, self.reader(kb)

    def a_seat_outlives_the_daemon(self, replace):
        """A seat under a daemon run as a service: `replace` puts another daemon in its place, which
        takes the seat over, its user's session untouched, and supervises it from then on. What its
        keyboard sends stays its compositor's alone, while no daemon runs too."""
        self.restart_daemon(service=True)
        b, kb, reader = self.start_seat_with_a_keyboard()
        # in its logind session's scope, out of the daemon's cgroup: systemd leaves it alone
        self.assertIn("/session-", Path(f"/proc/{b}/cgroup").read_text())
        self.assert_alone(kb, reader, "mslab14")
        lessees = self.master.lessees()
        self.assertTrue(lessees)
        before = self.daemon.main_pid()
        with Typing(self, kb) as typing:
            replace()
            wait_for(lambda: self.daemon.main_pid() not in (0, before) and self.socket.exists(), 30,
                     "the next daemon to listen")
            wait_for(lambda: "taken over" in self.daemon.tail(80), 10, "the seat to be taken over")
        self.assertEqual(typing.heard(), 0, "the console heard it while no daemon ran")
        self.assertEqual(self.b_proc(), b, "B's session started again")
        self.assertTrue(self.rules("e2e").exists(), "the input left its seat")
        self.assertEqual(self.master.lessees(), lessees, "the lease changed")
        wait_for(lambda: "e2e" in self.cli("status").stdout, 10, "the seat to be listed again")
        self.assertEqual(self.b_mice("mslab14"), {self.mice[0].name}, "B lost its mouse")
        self.assertEqual(self.heard(reader), set(), "heard while no daemon ran")
        self.assert_alone(kb, reader, "mslab14")
        # supervised again: stopping it takes everything back
        r = self.cli("stop", "e2e")
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: self.b_proc() is None, 20, "B to end")
        self.assert_nothing_left()

    def test_a_seat_outlives_a_restart_of_the_daemon(self):
        self.a_seat_outlives_the_daemon(lambda: self.daemon.restart())

    def test_a_keyboard_unplugged_and_back_while_no_daemon_runs_is_the_seats_still(self):
        # under the name it had, which its compositor still has the old one under
        self.restart_daemon(service=True)
        b, kb, _ = self.start_seat_with_a_keyboard()
        node = kb.evdev()

        def missed():
            times = self.daemon.tail(200).count("taken over")
            self.daemon.kill()
            wait_for(lambda: self.daemon.main_pid() == 0, 10, "the daemon to end", interval=0)
            kb.reconnect()
            wait_for(lambda: self.udev_seat(kb.evdev()) == "seat-hyprseat-e2e", 10, "the keyboard to come back")
            nobody = self.daemon.main_pid() == 0
            wait_for(lambda: self.daemon.tail(200).count("taken over") > times, 30, "the seat to be taken over")
            return nobody and kb.evdev() == node

        wait_for(missed, 60, "the keyboard to come back before the next daemon")
        self.assertEqual(self.b_proc(), b, "B's session started again")
        self.assert_alone(kb, self.reader(kb), "mslab14")

    def test_a_daemon_that_takes_a_seat_over_holds_what_the_one_before_did_not(self):
        # 1.0.0-beta.1 held nothing, and its record says nothing of it: let go of on the compositor's
        # own copy
        self.restart_daemon(service=True)
        b, kb, reader = self.start_seat_with_a_keyboard()
        fd = next(int(l.name) for l in Path(f"/proc/{b}/fd").iterdir() if os.path.realpath(l) == kb.evdev())
        pidfd = os.pidfd_open(b)
        self.addCleanup(os.close, pidfd)
        copy = ctypes.CDLL(None, use_errno=True).syscall(PIDFD_GETFD, pidfd, fd, 0)
        self.assertGreaterEqual(copy, 0, os.strerror(ctypes.get_errno()))
        fcntl.ioctl(copy, EVIOCGRAB, 0)
        os.close(copy)
        path = self.run_dir / "seats.json"
        record = lambda: json.loads(path.read_text())
        wait_for(lambda: len(record()["seats"][0]["held"]) == 2, 5, "the record of the mouse and the keyboard")
        older = record()
        del older["seats"][0]["held"]
        path.write_text(json.dumps(older))
        # a key is down just then: the console heard it go down, and must hear it go up
        kb.send(RIGHT_ALT)
        self.assertTrue(self.console_alt())
        self.assertEqual(self.heard(reader), {KEY_RIGHTALT})
        self.daemon.kill()
        wait_for(lambda: "taken over" in self.daemon.tail(80), 30, "the seat to be taken over")
        self.assertEqual(self.b_proc(), b, "B's session started again")
        kb.send(bytes(8))
        self.assertFalse(self.console_alt(), "the key stays down for the console")
        wait_for(lambda: "held for the seat alone now" in self.daemon.tail(80), 5, "the daemon to hold it")
        self.heard(reader)
        self.assert_alone(kb, reader, "mslab14")

    def test_stopping_the_service_still_ends_its_seats_cleanly(self):
        # a stop, not a restart (an uninstall, a shutdown): nothing is left for a next daemon
        self.restart_daemon(service=True)
        self.start_a()
        self.start_seat()
        self.daemon.stop()
        self.assertIsNone(self.b_proc())
        self.assertFalse(self.rules("e2e").exists(), "left for recovery instead of released")
        wait_for(lambda: self.master.lessees() == [], 10, "the lease to end")

    def test_a_seat_waits_for_its_screen_when_its_user_leaves(self):
        """Signing out with the TV off, or with nobody there to lend it, does not end the seat: its login
        screen comes up when the TV does. Until then the seat can be stopped as any other."""
        self.greeter_daemon()
        self.set_password("mslab15")
        a = self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        tv = VKMS / "connectors/connector1/status"
        self.addCleanup(tv.write_text, "1")
        state = lambda: self.cli("status").stdout.split()[1]

        def login_screen():
            wait_for(lambda: state() == "greeter" and self.b_outputs(GREETER) == {"Virtual-2"}, 20,
                     lambda: f"the login screen on Virtual-2\n{self.daemon.tail(20)}")
            wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")

        def sign_in():
            login_screen()
            g = Greeter(self.greeter_socket())
            g.connect()
            g.login("mslab15", LAB_PASSWORD)
            self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
            g.close()
            wait_for(lambda: self.b_outputs("mslab15") == {"Virtual-2"}, 20, "mslab15's desktop to show Virtual-2")

        def sign_out(seconds):
            self.as_seat_user("mslab15", "sign-out")
            wait_for(lambda: self.b_proc("mslab15") is None and self.b_proc(GREETER), 15, "the desktop to end")
            until = time.monotonic() + seconds
            while time.monotonic() < until:
                self.assertRegex(self.cli("status").stdout, r"^e2e\twaiting\t", self.daemon.tail(20))
                time.sleep(0.5)
            self.assertTrue(self.rules("e2e").exists(), "its input went back")

        # the TV off, for longer than a start waits for one (15 s)
        sign_in()
        tv.write_text("2")
        sign_out(17)
        tv.write_text("1")
        # nobody there to lend it
        sign_in()
        a.kill()
        a.proc.wait()
        self.revoke_leases()
        wait_for(lambda: state() == "waiting", 15, "the seat to wait for its output")
        sign_out(3)
        self.start_a(name="A2")
        sign_in()
        # stopped while it waits: at once
        tv.write_text("2")
        sign_out(1)
        since = time.monotonic()
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assertLess(time.monotonic() - since, 4, self.daemon.tail(20))
        self.seats.remove("e2e")
        self.assertIsNone(self.b_proc(GREETER))
        self.assert_nothing_left()

    def seat_with_login_screen(self, *outputs, mouse=0):
        """The seat e2e, where mslab15 can sign in."""
        self.greeter_daemon()
        self.set_password("mslab15")
        self.start_a(outputs=1 + len(outputs))
        r = self.cli("start", "e2e", *(x for o in outputs for x in ("--output", o)), "--device", self.mice[mouse].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")

    def wait_login_screen(self, *outputs, timeout=20):
        wait_for(lambda: self.cli("status").stdout.startswith("e2e\tgreeter\t") and self.b_outputs(GREETER) == set(outputs),
                 timeout, lambda: f"the login screen on {outputs}\n{self.daemon.tail(20)}\n{self.agent_log('e2e')}")

    def sign_in(self, *outputs):
        self.wait_login_screen(*outputs)
        g = Greeter(self.greeter_socket())
        g.connect()
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        wait_for(lambda: self.b_outputs("mslab15") == set(outputs), 20, f"mslab15's desktop on {outputs}")

    def sign_out(self):
        self.as_seat_user("mslab15", "sign-out")
        wait_for(lambda: self.b_proc("mslab15") is None and self.b_proc(GREETER), 15, "the desktop to end")

    def switch(self, value, *connectors, look=None):
        """The screens on these connectors off or on; the session in front, if `look`, looks at them."""
        value = "2" if value == "off" else "1"
        for i in connectors:
            connector = VKMS / f"connectors/connector{i}"
            if connector not in self.plugged:  # as it was, at the end
                self.addCleanup((connector / "status").write_text, "1")
            (connector / "status").write_text(value)
            if look:
                look.look()
                (connector / "status").write_text(value)  # the card tells now that it knows

    def front(self, elsewhere):
        """The main desktop is in front again, and hears so from its session."""
        elsewhere.leave()
        self.assertTrue(self.a.alive(), "the main desktop is gone")
        self.assertEqual(self.a.supervisor.request(harness.Supervisor.RESUMED), 0)

    def test_a_seat_waits_for_the_main_desktop_to_be_in_front(self):
        """While another session is in front the main desktop has no card to lend a screen of. Whoever signs
        out of a seat then finds the login screen once it is back, and so does a TV switched on then."""
        import drm

        self.seat_with_login_screen("Virtual-2")
        for tv in (False, True):
            self.sign_in("Virtual-2")
            if tv:
                self.switch("off", 1)
                self.sign_out()
                time.sleep(2)
            elsewhere = drm.Elsewhere(self.card, self.master)
            if tv:
                self.switch("on", 1, look=elsewhere)
            else:
                self.sign_out()
            time.sleep(5)
            self.assertRegex(self.cli("status").stdout, r"^e2e\twaiting\t")
            self.front(elsewhere)
            self.wait_login_screen("Virtual-2")
        # asked every few seconds, it says no once
        self.assertLessEqual(self.daemon.tail(500).count("refused to lease"), 2, self.daemon.tail(40))
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_a_tv_switched_off_and_on_while_another_session_is_in_front(self):
        """A desktop at a seat cannot light its TV then. It lives, whatever it does meanwhile, and shows
        itself once it can."""
        import drm

        self.seat_with_login_screen("Virtual-2")
        self.sign_in("Virtual-2")
        b = self.b_proc("mslab15")
        mode = lambda: [(m["name"], m["width"]) for m in json.loads(self.b_hyprctl("-j", "monitors", user="mslab15"))]
        before = mode()
        for again in range(2):
            elsewhere = drm.Elsewhere(self.card, self.master)
            time.sleep(1)
            self.switch("off", 1, look=elsewhere)
            time.sleep(2)
            self.switch("on", 1, look=elsewhere)
            time.sleep(6)
            self.assertEqual(self.b_hyprctl("reload", user="mslab15").strip(), "ok")
            time.sleep(2)
            self.assertEqual(self.b_proc("mslab15"), b, "it crashed")
            self.front(elsewhere)
            wait_for(lambda: mode() == before and self.master.scanout(self.pipes[1]), 15,
                     lambda: f"mslab15's desktop to show itself again\n{self.b_hyprctl('monitors', 'all', user='mslab15')}")
        self.assertEqual(self.b_proc("mslab15"), b)

    def test_two_screens_switched_on_together(self):
        """Both off as somebody signs out, then on, one just after the other: the login screen gets the first,
        loses it as it comes up, and gets both."""
        both = ("Virtual-2", "Virtual-3")
        self.seat_with_login_screen(*both)
        for after in (0.04, 0.08, 0.12, 0.2):
            self.sign_in(*both)
            self.switch("off", 1, 2)
            self.sign_out()
            time.sleep(2)
            self.switch("on", 1)
            time.sleep(after)
            self.switch("on", 2)
            self.wait_login_screen(*both)
        self.assertNotIn("the login screen ended", self.daemon.tail(500))

    def test_a_seat_waits_for_the_main_desktop_to_have_a_screen_to_lend(self):
        """The admin signs in again with the seat's TV on and their own monitor still off: it is their only
        screen, and stays. Theirs on, the TV is the seat's."""
        a = self.start_a(leasable=False)
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
        a.kill()
        a.proc.wait()
        self.revoke_leases()
        wait_for(lambda: self.cli("status").stdout.startswith("e2e\twaiting\t"), 15, "the seat to wait")
        self.switch("off", 0)
        a = Compositor("A2", self.workdir, "", user=self.user)
        self.procs.append(a)
        a.start()
        fd = os.dup(self.master.fd)
        self.assertEqual(a.give_drm(fd), 0)
        os.close(fd)
        a.wait_ready()
        wait_for(lambda: a.monitors().get("Virtual-2"), 10, "Virtual-2 on A2's desktop")
        self.a = a
        self.provider = self.spawn(Provider("provider-A2", self.workdir, self.cli_path, self.socket, self.a_env(), self.user))
        wait_for(lambda: "only screen of this session" in self.daemon.tail(6), 15, "the refusal")
        # it asks by itself, and waits twice as long each time: 10 s, then 20
        refused = lambda: self.provider.tail(1000).count("only screen of this session")
        waited = 0
        while waited < 8:
            times, since = refused(), time.monotonic()
            wait_for(lambda: refused() > times, 30, "the seat to ask again")
            waited = time.monotonic() - since
        self.switch("on", 0)
        since = time.monotonic()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 30, lambda: f"B to show Virtual-2 again\n{self.daemon.tail(20)}")
        self.assertLess(time.monotonic() - since, 10, "it asked only by itself")
        self.assertEqual(a.monitors(), {"Virtual-1": True, "Virtual-2": False})
        self.assertEqual(self.b_proc(), b)

    def test_a_screen_that_is_off_is_the_seats_when_it_comes_on(self):
        """With nothing in the desktop's configuration that lends a screen: it was off when the seat started, or
        when the admin signed in again."""
        config = 'hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 2 })\n'
        a = self.start_a(leasable=False, config=config)
        b = self.start_seat(output=["Virtual-2", "Virtual-3"])
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
        self.plug(3)
        both = {"Virtual-2", "Virtual-3"}
        wait_for(lambda: self.b_outputs() == both, 20, lambda: f"B to show both\n{self.agent_log('e2e')}")
        self.assertEqual(a.monitors(), {"Virtual-1": True, "Virtual-2": False, "Virtual-3": False})
        self.switch("off", 1, 2)
        time.sleep(2)
        a.kill()
        a.proc.wait()
        self.revoke_leases()
        wait_for(lambda: self.cli("status").stdout.startswith("e2e\twaiting\t"), 15, "the seat to wait")
        a = self.start_a(outputs=1, name="A2", leasable=False, config=config)
        wait_for(lambda: "none of the outputs offered yet" in self.agent_log("e2e"), 15, "the seat to ask again")
        self.switch("on", 1, 2)
        wait_for(lambda: self.b_outputs() == both, 20, lambda: f"B to show both again\n{self.agent_log('e2e')}")
        self.assertEqual(a.monitors(), {"Virtual-1": True, "Virtual-2": False, "Virtual-3": False})
        self.assertEqual(self.b_proc(), b)
        # the desktop never had them: they come to it as its configuration says, on or off
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        self.switch("off", 2)
        wait_for(lambda: "Virtual-3" not in a.monitors(), 10, "Virtual-3 off")
        for o in sorted(both):
            r = self.cli("reclaim", o)
            self.assertEqual(r.returncode, 0, r.stderr)
        self.switch("on", 2)
        wait_for(lambda: a.monitors() == {"Virtual-1": True, "Virtual-2": True, "Virtual-3": True}, 10, "three screens on A2")
        self.assertEqual({m["scale"] for m in a.hyprctl("monitors")}, {2.0})

    def test_a_login_screen_and_the_desktop_after_it_outlive_restarts_of_the_daemon(self):
        self.greeter_daemon(service=True)
        self.set_password("mslab15")
        self.start_a()
        r = self.cli("start", "e2e", "--output", "Virtual-2", "--device", self.mice[0].id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        greeter_b = self.b_proc(GREETER)
        wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")
        g = Greeter(self.greeter_socket())
        g.connect()
        dict(g.until("HostName", "Capabilities") + g.until("HostName", "Capabilities"))
        self.daemon.restart()
        wait_for(lambda: "taken over" in self.daemon.tail(80), 30, "the seat to be taken over")
        self.assertEqual(self.b_proc(GREETER), greeter_b, "the login screen started again")
        # the login screen's connection is the one it had: it logs in through it
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        wait_for(lambda: self.b_proc("mslab15") is not None, 15, "mslab15's desktop")
        wait_for(lambda: self.b_mice("mslab15") == {self.mice[0].name}, 10, "mslab15's desktop to get the mouse")
        # signed in, through another restart: the desktop stays, still mslab15's
        b = self.b_proc("mslab15")
        self.daemon.restart()
        wait_for(lambda: self.daemon.tail(120).count("taken over") >= 2, 30, "the seat to be taken over again")
        self.assertEqual(self.b_proc("mslab15"), b)
        wait_for(lambda: re.search(r"e2e\s+running\s+Virtual-2\s+user mslab15", self.cli("status").stdout), 10,
                 "the seat to be listed again")
        # signing out still brings the login screen back
        self.as_seat_user("mslab15", "sign-out")
        wait_for(lambda: re.search(r"e2e\s+greeter\s+Virtual-2\s+user -", self.cli("status").stdout), 20,
                 "the login screen to be back")
        wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_a_seat_locked_from_its_panel_outlives_a_restart_of_the_daemon(self):
        """Only the program that locked it unlocks it. One that the panel had started would be gone with
        the panel, and with it the way back into the desktop."""
        if not APP.exists() or not shutil.which("hyprlock"):
            self.skipTest("hyprseat-app is not built" if not APP.exists() else "hyprlock is not installed")
        user = pwd.getpwnam("mslab14")
        config = Path(user.pw_dir) / ".config/hypr/hyprlock.conf"
        if not config.exists():  # it wants one
            self.addCleanup(config.unlink)
            config.write_text("background {\n    color = rgb(20, 20, 60)\n}\n")
        self.restart_daemon(service=True, panel=True)
        self.start_a()
        self.start_seat()

        def running(*args):
            return subprocess.run(["pgrep", "-u", "mslab14", *args], capture_output=True, text=True).stdout.split()

        def locked():
            return self.b_hyprctl("locked").strip() == "true"

        # its Lock button: a line to the panel's bridge
        bridge = wait_for(lambda: running("-f", "hyprseat-app --bridge"), 20,
                          lambda: f"the seat's panel\n{self.daemon.tail(20)}")
        with open(f"/proc/{bridge[0]}/fd/0", "wb", buffering=0) as button:
            button.write(b'{"id": 1000000, "op": "lock"}\n')
        lock = wait_for(lambda: locked() and running("-x", "hyprlock"), 20, "the seat to be locked")
        self.daemon.restart()
        wait_for(lambda: "taken over" in self.daemon.tail(80), 30, "the seat to be taken over")
        self.assertEqual(running("-x", "hyprlock"), lock, "the lock ended with the daemon")
        self.assertTrue(locked())
        # as at the right password, once it hears the signal: before that it would end it
        heard = lambda: int(re.search(r"SigCgt:\s*(\w+)", Path(f"/proc/{lock[0]}/status").read_text())[1], 16)
        wait_for(lambda: heard() >> (signal.SIGUSR1 - 1) & 1, 10, "hyprlock to hear signals")
        os.kill(int(lock[0]), signal.SIGUSR1)
        wait_for(lambda: not locked(), 10, "the seat to be unlocked")

    def test_a_seat_outlives_a_killed_daemon(self):
        # systemd starts it again (Restart=on-failure)
        self.a_seat_outlives_the_daemon(lambda: self.daemon.kill())

    def test_a_program_out_of_memory_does_not_end_the_seats(self):
        self.restart_daemon(service=True)
        self.start_a()
        self.start_seat()
        b, daemon = self.b_proc(), self.daemon.main_pid()
        # a program among the service's own (as the sound server is, or a panel) takes more memory
        # than there is for them, and the kernel ends it
        show = lambda what: subprocess.run(["systemctl", "show", "-P", what, self.daemon.unit], capture_output=True,
                                           text=True, check=True).stdout.strip()
        room = int(show("MemoryCurrent")) + (64 << 20)
        subprocess.run(["systemctl", "set-property", "--runtime", self.daemon.unit, f"MemoryMax={room}",
                        "MemorySwapMax=0"], check=True)
        procs = Path("/sys/fs/cgroup" + show("ControlGroup")) / "cgroup.procs"
        hog = subprocess.run(["sh", "-c", 'echo $$ > "$1" && echo 1000 > /proc/self/oom_score_adj && exec tail /dev/zero',
                              "sh", str(procs)], capture_output=True, timeout=60)
        self.assertEqual(hog.returncode, -signal.SIGKILL, hog.stderr)
        time.sleep(2)  # what systemd does about it, it does at once
        self.assertEqual(self.daemon.main_pid(), daemon, "the service stopped for it")
        self.assertEqual(self.b_proc(), b, "and the seat with it")
        self.assertEqual(self.b_mice("mslab14"), {self.mice[0].name})
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()

    def test_a_crashed_daemon_leaves_nothing_behind_after_restart(self):
        self.start_a()
        self.start_seat()
        # as a panic ends it
        self.assert_no_core(self.daemon.proc)
        # B loses its supervisor and exits; the agent loses its channel, which ends the lease
        wait_for(lambda: self.b_proc() is None, 15, "B to exit without its supervisor")
        wait_for(lambda: self.master.lessees() == [], 15, "the lease to end")
        self.assertTrue(self.rules("e2e").exists(), "isolation is what outlives the daemon")
        self.daemon.start()
        wait_for(lambda: not self.rules("e2e").exists(), 15, "recovery to release the mouse")


if __name__ == "__main__":
    unittest.main()
