"""End-to-end: hyprseatd with every real piece around it. A (a Hyprland on the VKMS device, as the
invoking user) offers its other outputs and runs `hyprseat provide`, which starts lease agents when
the daemon asks; `hyprseat start`, run as that user, asks the daemon (root) for a seat; the daemon
isolates a test mouse (dummy_hcd), starts B as a secondary user in a logind session of its own and
hands it a lease and the mouse. B outlives A: it waits headless and shows again when A is back.

Seats are n, not two: `test_n_seats_at_once` runs one per test account available (mslab14, mslab15,
mslab16; at least two), each with its own output and mouse.

Runs as root: sudo scripts/e2e.sh test_daemon (needs tests/e2e/vkms.sh up, tests/e2e/usbgadget.sh
up, the throwaway test account mslab14, and cargo build)."""

import errno
import json
import os
import pwd
import select
import re
import shutil
import signal
import socket
import struct
import subprocess
import tempfile
import threading
import time
import unittest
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
        hid = g / "functions/hid.usb0"
        hid.mkdir(parents=True)
        (hid / "protocol").write_text("0")
        (hid / "subclass").write_text("0")
        (hid / "report_length").write_text("64")
        (hid / "report_desc").write_bytes(self.REPORT)
        (g / "configs/c.1/strings/0x409").mkdir(parents=True)
        (g / "configs/c.1/strings/0x409/configuration").write_text("test")
        (g / "configs/c.1/hid.usb0").symlink_to(hid)
        (g / "UDC").write_text(self.udc)
        wait_for(lambda: self.find(), 10, "the key to show up")
        self.port = self.find()
        wait_for(lambda: self.nodes(), 10, "the key's hidraw")
        subprocess.run(["udevadm", "settle", "--timeout=10"], check=False)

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
    test controller, in place of the mouse there. Parked, and hidden from udisks, until a seat
    takes it: the desktop's session never mounts it."""

    VID, PID = "1209", "5ef2"
    LABEL = "HSTEST"
    # a synthetic passphrase of the test's own encrypted stick (kind "luks"), nobody's real one
    PASSPHRASE = "e2e-synthetic-passphrase"

    def __init__(self, mouse_gadget, image, kind="vfat"):
        super().__init__(mouse_gadget)
        self.dir = GADGETS / "hyprseat-stick"
        self.image = image
        self.kind = kind

    def make_luks(self):
        """LUKS2 (a quick key derivation, for the test) with a FAT filesystem labelled HSTEST in it."""
        subprocess.run(["cryptsetup", "luksFormat", "--batch-mode", "--type", "luks2", "--pbkdf", "pbkdf2",
                        "--pbkdf-force-iterations", "1000", "--key-file", "-", str(self.image)],
                       input=self.PASSPHRASE.encode(), check=True, capture_output=True)
        name = "hstest-make"
        subprocess.run(["cryptsetup", "open", "--key-file", "-", str(self.image), name],
                       input=self.PASSPHRASE.encode(), check=True, capture_output=True)
        try:
            subprocess.run(["mkfs.vfat", "-n", self.LABEL, f"/dev/mapper/{name}"], check=True, capture_output=True)
        finally:
            subprocess.run(["cryptsetup", "close", name], check=True)

    def up(self):
        subprocess.run(["truncate", "-s", "64M", str(self.image)], check=True)
        if self.kind == "luks":
            self.make_luks()
        else:
            subprocess.run(["mkfs.vfat", "-n", self.LABEL, str(self.image)], check=True, capture_output=True)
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
        (ms / "lun.0/file").write_text(str(self.image))
        (g / "configs/c.1/strings/0x409").mkdir(parents=True)
        (g / "configs/c.1/strings/0x409/configuration").write_text("test")
        (g / "configs/c.1/mass_storage.usb0").symlink_to(ms)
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
            want = "ID_FS_TYPE=crypto_LUKS" if self.kind == "luks" else f"ID_FS_LABEL={self.LABEL}"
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
        for line in Path("/proc/self/mountinfo").read_text().splitlines():
            f = line.split(" ")
            if f[2] == want:
                out.append(f[4].replace("\\040", " "))
        return out

    def down(self):
        g = self.dir
        if g.exists():
            try:
                (g / "UDC").write_text("\n")
            except OSError:
                pass  # unbound already: a test unplugged it
            (g / "configs/c.1/mass_storage.usb0").unlink(missing_ok=True)
            for d in ("configs/c.1/strings/0x409", "configs/c.1", "functions/mass_storage.usb0", "strings/0x409", ""):
                (g / d).rmdir()
        self.give_back_controller()
        self.PARK.unlink(missing_ok=True)
        subprocess.run(["udevadm", "control", "--reload"], check=False)
        subprocess.run(["udevadm", "settle", "--timeout=10"], check=False)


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
                 audio=None, panel=False, bus_policy=None):
        super().__init__("hyprseatd", workdir)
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
                     # staged next to the CLI and the socket, where the seats' users can run it
                     "--overlay", str(Path(socket).parent / "hyprseat-overlay")] + [str(a) for a in (audio or ["--audio", "none"])]
        if greeter:
            self.args += ["--greeter", str(greeter)]
        # the seat panel only where a test looks at it (staged, like the overlay)
        self.args += ["--panel", str(Path(socket).parent / "hyprseat-app") if panel else "none"]
        # never the real SDDM's: a drop-in of the test's own, for a lab account
        self.args += ["--login-screen", str(Path(workdir) / "sddm.conf.d" / "hyprseat.conf"),
                      "--login-screen-user", "mslab16",
                      "--login-screen-compositor", str(Path(socket).parent / "hyprseat-login-compositor")]
        self.socket = socket

    def start(self):
        # a killed daemon leaves its socket behind: wait for the new one, not the old one
        self.socket.unlink(missing_ok=True)
        with open(self.log, "ab") as log:
            self.proc = subprocess.Popen(self.args, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        wait_for(lambda: self.socket.exists() or not self.alive(), 10, "hyprseatd to listen")
        assert self.alive(), self.tail()


class ServiceDaemon(Daemon):
    """hyprseatd as the system runs it: a service of systemd's (Type=notify) with a file descriptor
    store, so that its seats outlive it (docs/design/restart.md)."""

    started = 0  # a unit of its own each, never one systemd may still be collecting

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        ServiceDaemon.started += 1
        self.unit = f"hyprseat-e2e-{os.getpid()}-{ServiceDaemon.started}"
        assert self.args[:4] == ["systemd-run", "--scope", "--quiet", "--collect"]
        self.args = ["systemd-run", f"--unit={self.unit}", "--quiet", "--collect", "--service-type=notify",
                     "-p", "NotifyAccess=main", "-p", "FileDescriptorStoreMax=512",
                     "-p", "FileDescriptorStorePreserve=yes", "-p", "Restart=on-failure", "-p", "RestartSec=1",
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


def ids(name):
    pw = pwd.getpwnam(name)
    return pw.pw_uid, pw.pw_gid


@unittest.skipIf(SKIP, SKIP or "")
class DaemonSeat(unittest.TestCase):
    def setUp(self):
        import drm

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

    @staticmethod
    def rules(seat):
        return RULES / f"72-seat-hyprseat-{seat}.rules"

    def test_a_seat_with_the_output_and_the_mouse_then_everything_back(self):
        a = self.start_a()
        v2 = self.pipes[1]
        b = self.start_seat()
        self.assertIsNotNone(b)
        self.assertEqual(os.stat(f"/proc/{b}").st_uid, pwd.getpwnam("mslab14").pw_uid)
        groups = Path(f"/proc/{b}/status").read_text().split("Groups:")[1].split("\n")[0].split()
        self.assertEqual(groups, [], "B has supplementary groups")
        # supervised, B has a watchdog (the daemon): no start-hyprland warning (Hyprland patch 0007)
        wait_for(lambda: "Hyprland" in (self.run_dir / "seat-hyprseat-e2e.log").read_text(errors="replace"), 10,
                 "B's log")
        self.assertNotIn("without start-hyprland", (self.run_dir / "seat-hyprseat-e2e.log").read_text(errors="replace"))

        # B runs in a logind session of its own, with the usual runtime directory
        env = dict(kv.split("=", 1) for kv in Path(f"/proc/{b}/environ").read_text().split("\0") if "=" in kv)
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

        r = self.cli("stop", "e2e")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIsNone(self.b_proc(), "B still running")
        self.assertIn("no secondary seats", self.cli("status").stdout)
        wait_for(lambda: self.session_props(session).get("State") in (None, "closing"), 10, "B's session to close")
        self.assertFalse(self.rules("e2e").exists())
        wait_for(lambda: self.master.lessees() == [], 10, "the lease to end")

    def test_n_seats_at_once(self):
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

        # stopping one leaves the others as they were
        first, rest = seats[0], seats[1:]
        self.assertEqual(self.cli("stop", first[0]).returncode, 0)
        self.assertIsNone(self.b_proc(first[1]))
        self.assertFalse(self.rules(first[0]).exists())
        wait_for(lambda: len(self.master.lessees()) == n - 1, 10, "one lease to end")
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
                       service=False, bus_policy=None):
        """Replaces the daemon with one that starts `hyprland` as B (and `greeter` on login screens);
        run as a service of systemd's with a file descriptor store if `service`."""
        self.daemon.stop()
        kind = ServiceDaemon if service else Daemon
        self.daemon = self.spawn(kind(self.workdir, self.socket, self.policy, self.run_dir, self.pam_dir, hyprland,
                                      greeter, polkit, audio, panel, bus_policy))

    def fake_b(self, body):
        """A compositor that misbehaves: a shell script the secondary user can run."""
        path = self.root / "hyprseat-fake-b"
        path.write_text(f"#!/bin/sh\n{body}\n")
        path.chmod(0o755)
        return path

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

    def test_a_refusing_the_lease_undoes_the_seat(self):
        self.start_a(config='hl.config({ ecosystem = { enforce_permissions = true } })\n'
                            'hl.permission(".*/hyprseat-lease-agent", "drm-lease", "deny")\n')
        self.failed_start("refused to lease")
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
        # A is back, with a provider: B gets an output again, by itself
        self.start_a(name="A2")
        wait_for(lambda: re.search(r"e2e\s+running", self.cli("status").stdout), 15, "the seat to get its output back")
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2 again")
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
        r = self.cli("login-screen", "off")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(dropin.exists())
        self.assertNotIn("lender", self.cli("policy").stdout)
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
        # Virtual-3 is the seat's too, but unplugged when it starts
        self.start_a(config='hl.monitor({ output = "Virtual-3", leasable = true })\n')
        b = self.start_seat(output=["Virtual-2", "Virtual-3"])
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
        self.assertRegex(self.cli("status").stdout, r"e2e\s+running\s+Virtual-2,Virtual-3\s+user mslab14")
        # plugged in: B shows both, through one lease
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
        wait_for(lambda: v2() == (500, 300, 2.0, 1), 10, f"B to put Virtual-2 there (it has {v2()})")
        expect("layouts")
        # B's configuration reloaded drops runtime rules: the daemon puts it again
        self.b_hyprctl("reload")
        wait_for(lambda: v2() == (500, 300, 2.0, 1), 10, f"the layout back after a reload (B has {v2()})")
        # the user signed in there changes their own seat's; someone else may not
        self.assertEqual(self.as_seat_user("mslab14", "layout", "e2e", "Virtual-2", "--scale", "1").returncode, 0)
        wait_for(lambda: v2() == (500, 300, 1.0, 1), 10, f"B to take the seat user's change (it has {v2()})")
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
        wait_for(lambda: v2() == theirs, 10, f"B to place Virtual-2 as its configuration says, {theirs} (it has {v2()})")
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
        wait_for(lambda: v2() == (500, 300, 2.0, 1), 10, f"the login screen to put Virtual-2 there (it has {v2()})")
        # changed while it shows: at once
        self.assertEqual(self.cli("layout", "e2e", "Virtual-2", "--scale", "1").returncode, 0)
        wait_for(lambda: v2() == (500, 300, 1.0, 1), 10, f"the login screen to take the change (it has {v2()})")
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
        wait_for(lambda: kb(GREETER) == ("us", "intl"), 10, f"the login screen's keyboard (it has {kb(GREETER)})")
        self.assertIn("its login screen takes it", self.cli("keyboard", "e2e").stdout)
        # changed while it shows: at once; forgotten: the computer's
        self.assertEqual(self.cli("keyboard", "e2e", "de").returncode, 0)
        wait_for(lambda: kb(GREETER) == ("de", ""), 10, f"the change (it has {kb(GREETER)})")
        if computer:
            self.assertEqual(self.cli("keyboard", "e2e", "--forget").returncode, 0)
            wait_for(lambda: kb(GREETER)[0] == computer, 10, f"the computer's (it has {kb(GREETER)})")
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
        self.restart_daemon(panel=True)
        self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 20, "B to show Virtual-2")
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
        wait_for(lambda: where() == before, 10, f"the screens where they were: {before}, not {where()}")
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
            wait_for(lambda: state() == before, 10, f"as before: {before}, not {state()} ({steps})")

    def test_show_puts_a_seats_name_on_its_screen(self):
        self.start_a()
        self.start_seat()
        on_b = lambda: self.layers(self.b_hyprctl("-j", "layers"))
        r = self.cli("show", "Virtual-2", "--seconds", "2")
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(10)}")
        wait_for(lambda: "hyprseat-overlay" in on_b(), 5, "the overlay on B's screen")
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
        r = self.cli("setup", "apply", "One")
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
        self.restart_daemon()
        self.seats.clear()
        self.assertEqual(set(self.setups()), {"Both", "One"})
        # One starts with the admin's session: a provider comes, e2e1 starts by itself
        self.provider.stop()
        self.provider = self.spawn(Provider("provider-again", self.workdir, self.cli_path, self.socket,
                                            self.a_env(), self.user))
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
        self.assertNotIn("e2e2", self.cli("status").stdout.split("e2e1")[0], "an edit started something")

        # gone
        for name in ("Evening", "One", "TV"):
            self.assertEqual(self.cli("setup", "delete", name).returncode, 0)
        self.assertEqual(self.setups(), {})
        self.assertNotEqual(self.cli("setup", "apply", "Both").returncode, 0)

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
        bt = ti.Uhid("hyprseat test bt mouse", ti.BT_MOUSE, ti.MOUSE_RD, 0x5EF2)
        self.addCleanup(bt.close)
        kb_id, bt_id = f"bt:{kb.address}", f"bt:{bt.address}"
        r = self.cli("devices")
        self.assertEqual(r.returncode, 0, r.stderr)
        listed = r.stdout
        self.assertIn(kb_id, listed)
        self.assertIn(bt_id, listed)
        # identify names it (a nudge of one pixel: it is still the desktop's)
        p = self.identify("--seconds", "15")
        time.sleep(1)
        bt.send(bytes([0, 1, 0]))
        out, err = p.communicate(timeout=20)
        self.assertEqual(p.returncode, 0, f"{err}\n{self.daemon.tail(10)}")
        self.assertEqual(out.split("\t")[:2], [bt_id, "pointer"])
        self.start_a()

        # a seat started with the Bluetooth keyboard, beside a USB mouse
        r = self.cli("start", "e2e", "--user", "mslab14", "--output", "Virtual-2",
                     "--device", self.mice[0].id, "--device", kb_id)
        self.assertEqual(r.returncode, 0, f"{r.stderr}\n{self.daemon.tail(30)}")
        self.seats.append("e2e")
        b = self.b_proc("mslab14")

        def b_keyboards():
            try:
                return {k["name"] for k in json.loads(self.b_hyprctl("-j", "devices"))["keyboards"]}
            except (ValueError, KeyError, StopIteration, OSError):
                return set()

        wait_for(lambda: "hyprseat-test-bt-keyboard" in b_keyboards(), 15, "B to get the Bluetooth keyboard")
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

        # nor switch the computer's consoles; what changes it for everyone asks an admin; what a
        # seat needs is polkit's, as before
        self.assertEqual(check("org.freedesktop.login1.chvt", lab), 1)
        self.assertEqual(check("org.freedesktop.NetworkManager.network-control", lab), 2)
        self.assertEqual(check("org.freedesktop.RealtimeKit1.acquire-real-time", lab), 0)
        self.assertNotEqual(check("org.freedesktop.login1.chvt", admin), 1, "the admin's consoles")
        # and a seat still starts for them, under the rule
        self.start_a()
        self.assertIsNotNone(self.start_seat(user=lab), "B under the rule")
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
        policy = bus / "hyprseat.conf"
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

    def greeter_daemon(self, greeter=None, panel=False, service=False):
        """A daemon whose seats show a login screen as GREETER, for mslab14 and mslab15; `greeter`:
        the greeter the login screen runs (default: one that only waits: the test speaks for it)."""
        if greeter is None:
            greeter = self.fake_b("exec sleep 600")
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.policy.write_text(f"admin = {admin}\nuser = mslab14\nuser = mslab15\ngreeter = {GREETER}\n"
                               + "".join(f"allow-port = {m.port}\n" for m in self.mice))
        self.restart_daemon(greeter=greeter, panel=panel, service=service)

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
    def panel_of(user):
        out = subprocess.run(["pgrep", "-u", user, "-x", "hyprseat-app"], capture_output=True, text=True).stdout
        return out.split()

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
        # the right one: the login screen goes, the user's desktop comes with the screen and the mouse
        g.login("mslab15", LAB_PASSWORD)
        self.assertEqual(g.until("LoginFailed", "LoginSucceeded")[-1][0], "LoginSucceeded")
        g.close()
        wait_for(lambda: self.b_proc(GREETER) is None, 10, "the login screen to go")
        wait_for(lambda: self.b_proc("mslab15") is not None, 15, "mslab15's desktop")
        self.assertEqual(self.session_class("mslab15"), "user")
        wait_for(lambda: self.b_outputs("mslab15") == {"Virtual-2"}, 15, "mslab15's desktop to show Virtual-2")
        wait_for(lambda: self.b_mice("mslab15") == {self.mice[0].name}, 10, "mslab15's desktop to get the mouse")
        self.assertRegex(self.cli("status").stdout, r"e2e\s+running\s+Virtual-2\s+user mslab15")
        if panel:
            # the seat panel comes with the user's desktop, as the user; the login screen had none
            self.assertEqual(self.panel_of(GREETER), [])
            wait_for(lambda: self.panel_of("mslab15"), 15, "mslab15's seat panel")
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
            wait_for(lambda: not self.panel_of("mslab15"), 15, "the seat panel to end with the desktop")
            self.assertEqual(self.panel_of(GREETER), [])
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()
        self.assertIsNone(self.b_proc(GREETER))
        self.assertFalse(self.greeter_socket().exists())
        # what the login screen and the desktop started ends with their sessions (the fake greeter
        # here leaves the compositor's process group, as programs it starts may)
        wait_for(lambda: self.sessions_of("mslab15", GREETER) == [], 15, "their sessions to close")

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

    def stick(self, kind="vfat"):
        if len(self.mice) < 3:
            self.skipTest("needs the third test controller")
        st = Stick(GADGETS / "hyprseat-test3", self.root / "stick.img", kind)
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
        # each filesystem: erased, named, back at once as theirs
        kinds = [("vfat", "Nuova", "NUOVA"), ("ext4", "Lavoro", "Lavoro")]
        if Path("/usr/bin/mkfs.exfat").exists():
            kinds.append(("exfat", "Chiavetta", "Chiavetta"))
        for fs, label, shown in kinds:
            r = self.cli("format", st.port, "--fs", fs, "--label", label, "--yes", user=ids("mslab14"))
            self.assertEqual(r.returncode, 0, f"{fs}: {r.stderr}\n{self.daemon.tail(20)}")
            wait_for(lambda: os.path.ismount(media / shown), 20, f"the new {fs} filesystem mounted for mslab14")
            line = next(l for l in self.cli("media").stdout.splitlines() if l.startswith(st.port))
            self.assertEqual(line.split("\t")[2:4], [fs, shown], line)
            w = self.as_user("mslab14", "sh", "-c", f"ls -A '{media / shown}' | grep -vx lost+found; "
                                                    f"echo x > '{media / shown}/f' && stat -c %U '{media / shown}/f'")
            self.assertEqual(w.stdout.split(), ["mslab14"], f"{fs}: {w.stdout} {w.stderr}")
        self.assertNotIn("HSTEST", self.cli("media").stdout)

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

    def audio_daemon(self, node="hyprseat-e2e-hdmi", devices=()):
        """A daemon with an audio broker whose "HDMI" are two null sinks, Virtual-1's the second and
        Virtual-2's `node`; a "Yeti" too, a null sink and a null source, for the ports in `devices`
        (`PORT=NODE,NODE`). The real sound cards stay where they are, and the broker reaches the
        lab accounts' PipeWire only, never the desktop's. Returns the broker's runtime directory."""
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
                            + [a for d in devices for a in ("--audio-device", d)])
        wait_for(lambda: (run / "pulse/native").exists(), 15, "the broker's pulse server")
        return run

    @staticmethod
    def audio_logs(run):
        return "".join(f"--- {f.name}\n{f.read_text()[-2000:]}" for f in sorted(run.glob("*.log")))

    @staticmethod
    def pw(user, remote, *args):
        uid, gid = ids(user)
        env = {"PATH": "/usr/bin", "XDG_RUNTIME_DIR": str(Path(remote).parent), "PIPEWIRE_REMOTE": str(remote)}
        return subprocess.run(list(args), capture_output=True, text=True, timeout=20, env=env, user=uid, group=gid,
                              extra_groups=[]).stdout

    def test_a_seats_output_audio_reaches_its_user_and_nothing_else(self):
        run = self.audio_daemon()
        broker = run / "pipewire-0"
        self.start_a()
        self.start_seat(user="mslab14")
        theirs = Path(f"/run/user/{ids('mslab14')[0]}/pipewire-0")
        bridged = "hyprseat.hyprseat-e2e-hdmi"
        # in their own PipeWire, a sink of their own...
        wait_for(lambda: bridged in self.pw("mslab14", theirs, "pw-cli", "ls", "Node"), 20,
                 f"the seat's audio in mslab14's PipeWire\n{(run / 'bridge-seat-hyprseat-e2e.log').read_text() if (run / 'bridge-seat-hyprseat-e2e.log').exists() else ''}")
        self.assertNotIn("hyprseat-e2e-other", self.pw("mslab14", theirs, "pw-cli", "ls", "Node"))
        # ...that plays on the seat's output in the broker, and nowhere else
        def links():
            return self.pw(BROKER, broker, "pw-link", "-l")
        wait_for(lambda: "hyprseat-e2e-hdmi:playback_FL" in links() and "|<-" in links(), 15, "the bridge's link")
        self.assertNotRegex(links(), r"hyprseat-e2e-other:playback_FL\n\s+\|<-", "played on another output")
        # the broker reaches mslab14's PipeWire, and nobody else's
        acl = subprocess.run(["getfacl", "-p", str(theirs.parent)], capture_output=True, text=True).stdout
        self.assertIn(f"user:{BROKER}:--x", acl)

        # the seat stops: the bridge goes, and the broker's way in
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.seats.remove("e2e")
        wait_for(lambda: "hyprseat-e2e-hdmi:playback_FL\n  |<-" not in links(), 10, "the bridge to go")
        acl = subprocess.run(["getfacl", "-p", str(theirs.parent)], capture_output=True, text=True).stdout
        self.assertNotIn(BROKER, acl)

    def test_admins_hear_the_outputs_no_seat_holds(self):
        # mslab15, an admin here, with a display provider and a PipeWire of their own (their user
        # manager, for the test); mslab14 has the seat on Virtual-2
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.policy.write_text(f"admin = {admin}\nadmin = mslab15\nuser = mslab14\n"
                               + "".join(f"allow-port = {m.port}\n" for m in self.mice))
        uid = ids("mslab15")[0]
        subprocess.run(["systemctl", "start", f"user@{uid}.service"], check=True)
        self.addCleanup(subprocess.run, ["systemctl", "stop", f"user@{uid}.service"], check=False)
        theirs = Path(f"/run/user/{uid}/pipewire-0")
        wait_for(theirs.exists, 10, "mslab15's PipeWire socket")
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
        uid = ids("mslab15")[0]
        subprocess.run(["systemctl", "start", f"user@{uid}.service"], check=True)
        self.addCleanup(subprocess.run, ["systemctl", "stop", f"user@{uid}.service"], check=False)
        admins = Path(f"/run/user/{uid}/pipewire-0")
        wait_for(admins.exists, 10, "mslab15's PipeWire socket")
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
        key = Token(GADGETS / "hyprseat-test3")
        self.addCleanup(key.down)
        key.up()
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
        self.assertEqual(self.cli("share", key.port, "e2e").returncode, 0)
        wait_for(lambda: key.nodes() and acl() == {b}, 15, "the key open to mslab14 only")
        out, _ = holder.communicate("\n", timeout=10)
        self.assertIn(out.strip(), (str(errno.EIO), str(errno.ENODEV)), "mslab15 still reads the key")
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
        log = run / "bridge-seat-hyprseat-e2e.log"
        wait_for(lambda: log.exists() and "No such entity" in log.read_text(), 20, "the broker to refuse the stream")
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
        self.start_a()
        b = self.start_seat()
        wait_for(lambda: self.b_outputs() == {"Virtual-2"}, 15, "B to show Virtual-2")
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

    def test_stopping_the_daemon_ends_its_seats_cleanly(self):
        self.start_a()
        self.start_seat()
        self.daemon.proc.send_signal(signal.SIGTERM)
        self.assertEqual(self.daemon.proc.wait(30), 0, self.daemon.tail())
        self.assertIsNone(self.b_proc())
        self.assertFalse(self.rules("e2e").exists(), "left for recovery instead of released")
        wait_for(lambda: self.master.lessees() == [], 10, "the lease to end")

    def a_seat_outlives_the_daemon(self, replace):
        """A seat under a daemon run as a service: `replace` puts another daemon in its place, which
        takes the seat over, its user's session untouched, and supervises it from then on."""
        self.restart_daemon(service=True)
        self.start_a()
        b = self.start_seat()
        # in its logind session's scope, out of the daemon's cgroup: systemd leaves it alone
        self.assertIn("/session-", Path(f"/proc/{b}/cgroup").read_text())
        wait_for(lambda: self.b_mice("mslab14") == {self.mice[0].name}, 10, "B to list its mouse")
        lessees = self.master.lessees()
        self.assertTrue(lessees)
        before = self.daemon.main_pid()
        replace()
        wait_for(lambda: self.daemon.main_pid() not in (0, before) and self.socket.exists(), 30,
                 "the next daemon to listen")
        wait_for(lambda: "taken over" in self.daemon.tail(80), 10, "the seat to be taken over")
        self.assertEqual(self.b_proc(), b, "B's session started again")
        self.assertTrue(self.rules("e2e").exists(), "the input left its seat")
        self.assertEqual(self.master.lessees(), lessees, "the lease changed")
        wait_for(lambda: "e2e" in self.cli("status").stdout, 10, "the seat to be listed again")
        self.assertEqual(self.b_mice("mslab14"), {self.mice[0].name}, "B lost its mouse")
        # supervised again: stopping it takes everything back
        r = self.cli("stop", "e2e")
        self.assertEqual(r.returncode, 0, r.stderr)
        wait_for(lambda: self.b_proc() is None, 20, "B to end")
        self.assert_nothing_left()

    def test_a_seat_outlives_a_restart_of_the_daemon(self):
        self.a_seat_outlives_the_daemon(lambda: self.daemon.restart())

    def test_stopping_the_service_still_ends_its_seats_cleanly(self):
        # a stop, not a restart (an uninstall, a shutdown): nothing is left for a next daemon
        self.restart_daemon(service=True)
        self.start_a()
        self.start_seat()
        self.daemon.stop()
        self.assertIsNone(self.b_proc())
        self.assertFalse(self.rules("e2e").exists(), "left for recovery instead of released")
        wait_for(lambda: self.master.lessees() == [], 10, "the lease to end")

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

    def test_a_seat_outlives_a_killed_daemon(self):
        # systemd starts it again (Restart=on-failure)
        self.a_seat_outlives_the_daemon(lambda: self.daemon.kill())

    def test_a_crashed_daemon_leaves_nothing_behind_after_restart(self):
        self.start_a()
        self.start_seat()
        self.daemon.kill()
        self.daemon.proc.wait()
        # B loses its supervisor and exits; the agent loses its channel, which ends the lease
        wait_for(lambda: self.b_proc() is None, 15, "B to exit without its supervisor")
        wait_for(lambda: self.master.lessees() == [], 15, "the lease to end")
        self.assertTrue(self.rules("e2e").exists(), "isolation is what outlives the daemon")
        self.daemon.start()
        wait_for(lambda: not self.rules("e2e").exists(), 15, "recovery to release the mouse")


if __name__ == "__main__":
    unittest.main()
