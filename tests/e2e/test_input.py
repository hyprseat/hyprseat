"""End-to-end: input isolation of a real USB device (the dummy_hcd test mouse) by hyprseatd's
input module, through the hyprseat-input tool; then the isolated mouse driving a supervised
compositor (B, as the invoking user) through INPUT_ADD. Runs as root, since isolating is precisely
what needs it: sudo scripts/e2e.sh test_input (needs sudo tests/e2e/usbgadget.sh up, and
sudo tests/e2e/vkms.sh up for the compositor tests)."""

import errno
import fcntl
import pwd
import os
import select
import struct
import subprocess
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TOOL = Path(os.environ.get("HYPRSEAT_INPUT_TOOL", ROOT / "target/debug/hyprseat-input"))
SEAT = "seat-hyprseat-e2e"
RULES = Path(f"/run/udev/rules.d/72-{SEAT}.rules")
GADGET_ID = ("1209", "5eee")
NOBODY = 65534
EVIOCGNAME = 0x80FF4506  # _IOR('E', 0x06, char[255])
EV_REL = 2


def gadget_port():
    for d in Path("/sys/bus/usb/devices").iterdir():
        try:
            if ((d / "idVendor").read_text().strip(), (d / "idProduct").read_text().strip()) == GADGET_ID:
                return d.name
        except OSError:
            continue
    return None


def missing_prerequisites():
    if os.geteuid() != 0:
        return "needs root: sudo scripts/e2e.sh test_input"
    if not TOOL.exists():
        return f"no {TOOL} (cargo build -p hyprseatd)"
    if not gadget_port():
        return "no test mouse (sudo tests/e2e/usbgadget.sh up)"
    return None


SKIP = missing_prerequisites()


def tool(*args, allow=True, check=True):
    port = gadget_port()
    cmd = [str(TOOL)] + (["--allow-port", port] if allow and port else []) + list(args)
    out = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
    if check and out.returncode != 0:
        raise AssertionError(f"{' '.join(cmd)}: {out.stderr.strip()}")
    return out


def gadget():
    return f"{gadget_port()}:{GADGET_ID[0]}:{GADGET_ID[1]}"


def isolate():
    """Isolates the test mouse; returns its nodes as {kind: [path]}."""
    nodes = {}
    for line in tool("isolate", SEAT, gadget()).stdout.splitlines():
        _, kind, path = line.split("\t")
        nodes.setdefault(kind, []).append(path)
    return nodes


def alive(fd):
    """Whether a descriptor still reaches its input device."""
    try:
        fcntl.ioctl(fd, EVIOCGNAME, bytes(255))
        return True
    except OSError as e:
        if e.errno == errno.ENODEV:
            return False
        raise


def opens_as(uid, path):
    """Whether `uid` (no supplementary groups) can open `path` for reading."""
    pid = os.fork()
    if pid == 0:
        try:
            os.setgroups([])
            os.setgid(uid)
            os.setuid(uid)
            os.close(os.open(path, os.O_RDONLY | os.O_NONBLOCK))
            os._exit(0)
        except PermissionError:
            os._exit(1)
        except BaseException:
            os._exit(2)
    _, status = os.waitpid(pid, 0)
    code = os.waitstatus_to_exitcode(status)
    if code == 2:
        raise AssertionError(f"probe of {path} failed")
    return code == 0


def evdev_of_gadget():
    port = gadget_port()
    for d in Path(f"/sys/bus/usb/devices/{port}").rglob("event*"):
        if d.name[5:].isdigit() and (d / "dev").exists():
            return f"/dev/input/{d.name}"
    raise AssertionError("the test mouse has no evdev node")


def hidg(gadget="hyprseat-test"):
    """The node that sends the reports of test mouse `gadget` (there may be several)."""
    dev = Path(f"/sys/kernel/config/usb_gadget/{gadget}/functions/hid.usb0/dev").read_text()
    major, minor = map(int, dev.split(":"))
    return next(p for p in Path("/dev").glob("hidg*") if os.stat(p).st_rdev == os.makedev(major, minor))


@unittest.skipIf(SKIP, SKIP or "")
class InputIsolation(unittest.TestCase):
    def setUp(self):
        self.assertFalse(RULES.exists(), f"stale {RULES}")

    def tearDown(self):
        tool("release", SEAT, gadget(), check=False)
        self.assertFalse(RULES.exists())

    def test_refuses_without_touching_anything(self):
        out = tool("isolate", SEAT, gadget(), allow=False, check=False)
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("does not say whether its port is removable", out.stderr)
        fixed = [l.split("\t")[0] for l in tool("list").stdout.splitlines() if l.split("\t")[1] == "Fixed"]
        for dev in fixed[:1]:
            out = tool("--allow-port", dev.split(":")[0], "isolate", SEAT, dev, check=False)
            self.assertNotEqual(out.returncode, 0)
            self.assertIn("built in", out.stderr)
        self.assertNotEqual(tool("isolate", "seat0", gadget(), check=False).returncode, 0)
        self.assertFalse(RULES.exists())

    def test_isolated_nodes_are_root_only_and_old_descriptors_die(self):
        before = os.open(evdev_of_gadget(), os.O_RDONLY | os.O_NONBLOCK)
        try:
            self.assertTrue(alive(before))
            nodes = isolate()
            self.assertEqual(sorted(nodes), ["Evdev", "Hidraw", "Mouse", "Usbfs"])
            self.assertFalse(alive(before), "a descriptor opened before isolation still works")
        finally:
            os.close(before)
        self.assertTrue(RULES.exists())
        for paths in nodes.values():
            for p in paths:
                st = os.stat(p)
                self.assertEqual((st.st_uid, st.st_gid, st.st_mode & 0o7777), (0, 0, 0o600), p)
                self.assertFalse(opens_as(NOBODY, p), f"{p} opens as nobody")
        tool("check", SEAT, gadget())

    def test_an_isolated_device_still_delivers_events_to_its_holder(self):
        nodes = isolate()
        fd = os.open(nodes["Evdev"][0], os.O_RDONLY | os.O_NONBLOCK)
        try:
            with open(hidg(), "wb", buffering=0) as g:
                g.write(bytes([0, 5, 0, 0]))  # move right by 5, no buttons
            r, _, _ = select.select([fd], [], [], 5)
            self.assertTrue(r, "no event")
            data = os.read(fd, 24 * 8)
            types = {struct.unpack_from("llHHi", data, i)[2] for i in range(0, len(data), 24)}
            self.assertIn(EV_REL, types)
        finally:
            os.close(fd)

    def test_release_gives_the_device_back_and_kills_seat_descriptors(self):
        nodes = isolate()
        held = os.open(nodes["Evdev"][0], os.O_RDONLY | os.O_NONBLOCK)
        try:
            tool("release", SEAT, gadget())
            self.assertFalse(alive(held), "a descriptor opened while isolated survives the release")
        finally:
            os.close(held)
        self.assertFalse(RULES.exists())
        self.assertNotEqual(tool("check", SEAT, gadget(), check=False).returncode, 0)
        node = evdev_of_gadget()
        self.assertNotEqual(os.stat(node).st_mode & 0o7777, 0o600)

    def test_isolating_twice_is_refused_and_release_is_idempotent(self):
        isolate()
        out = tool("isolate", SEAT, gadget(), check=False)
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("already", out.stderr)
        tool("release", SEAT, gadget())
        tool("release", SEAT, gadget())

    def test_cycles(self):
        for _ in range(3):
            t0 = time.monotonic()
            isolate()
            tool("release", SEAT, gadget())
            self.assertLess(time.monotonic() - t0, 10)


def seat_user():
    """The user B runs as: whoever ran sudo."""
    name = os.environ.get("SUDO_USER")
    if not name or name == "root":
        return None
    pw = pwd.getpwnam(name)
    return pw.pw_uid, pw.pw_gid


def compositor_prerequisites():
    import harness

    if SKIP:
        return SKIP
    if not seat_user():
        return "run through sudo, as the user B should run as"
    return harness.missing_prerequisites()


EVIOCREVOKE = 0x40044591  # _IOW('E', 0x91, int)
MOUSE_NAME = "hyprseat-hyprseat-test-mouse"
B_CONFIG = 'hl.config({ animations = { enabled = false } })\n'


@unittest.skipIf(compositor_prerequisites(), compositor_prerequisites() or "")
class IsolatedMouseDrivesB(unittest.TestCase):
    """The isolated mouse goes to B as a descriptor, as hyprseatd will hand it over."""

    def setUp(self):
        import drm
        import harness

        self.harness = harness
        self.workdir = harness.workdir("input")
        self.master = drm.Master(drm.find_test_card())
        _, self.v2 = self.master.pipes()
        self.b = None
        self.fds = []

    def tearDown(self):
        if self.b:
            self.b.stop()
        for fd in self.fds:
            os.close(fd)
        self.master.close()
        tool("release", SEAT, gadget(), check=False)
        self.harness.cleanup(self.workdir, keep=False)

    def start_b(self):
        h = self.harness
        self.b = h.Compositor("B", self.workdir, B_CONFIG, user=seat_user())
        self.b.start()
        lease, _ = self.master.lease(self.v2.objects)
        self.assertEqual(self.b.give_drm(lease), 0)
        os.close(lease)
        self.b.wait_ready(timeout=30)
        h.wait_for(lambda: self.b.monitors().get("Virtual-2"), 15, "B to show Virtual-2")
        self.assertEqual(os.stat(f"/proc/{self.b.proc.pid}").st_uid, seat_user()[0])

    def b_mice(self):
        return [m["name"] for m in (self.b.hyprctl("devices") or {}).get("mice", [])]

    def b_cursor(self):
        return self.b.hyprctl("cursorpos", as_json=False).strip()

    def give(self, node, device):
        fd = os.open(node, os.O_RDWR | os.O_NONBLOCK | os.O_CLOEXEC)
        self.fds.append(fd)
        return fd, self.b.supervisor.request(self.harness.Supervisor.INPUT_ADD, fd=fd, device=device)

    def move(self):
        with open(hidg(), "wb", buffering=0) as g:
            for _ in range(5):
                g.write(bytes([0, 20, 10, 0]))
                time.sleep(0.02)

    def test_b_gets_the_mouse_and_its_cursor_moves(self):
        self.start_b()
        nodes = isolate()
        fd, status = self.give(nodes["Evdev"][0], device=1)
        self.assertEqual(status, 0)
        self.harness.wait_for(lambda: MOUSE_NAME in self.b_mice(), 10, "B to list the mouse")

        before = self.b_cursor()
        self.move()
        self.harness.wait_for(lambda: self.b_cursor() != before, 5, "B's cursor to move")

        self.assertEqual(self.b.supervisor.request(self.harness.Supervisor.INPUT_REMOVE, device=1), 0)
        self.harness.wait_for(lambda: MOUSE_NAME not in self.b_mice(), 10, "B to drop the mouse")
        self.assertTrue(self.b.alive())

    def test_revoking_our_copy_cuts_b_off(self):
        self.start_b()
        nodes = isolate()
        fd, status = self.give(nodes["Evdev"][0], device=1)
        self.assertEqual(status, 0)
        self.harness.wait_for(lambda: MOUSE_NAME in self.b_mice(), 10, "B to list the mouse")
        fcntl.ioctl(fd, EVIOCREVOKE, 0)
        here = self.b_cursor()
        self.move()
        time.sleep(0.5)
        self.assertEqual(self.b_cursor(), here, "B still reads a revoked device")
        self.assertEqual(self.b.supervisor.request(self.harness.Supervisor.INPUT_REMOVE, device=1), 0)
        self.assertTrue(self.b.alive())

    def test_release_cuts_b_off_and_b_survives(self):
        self.start_b()
        nodes = isolate()
        _, status = self.give(nodes["Evdev"][0], device=1)
        self.assertEqual(status, 0)
        self.harness.wait_for(lambda: MOUSE_NAME in self.b_mice(), 10, "B to list the mouse")
        tool("release", SEAT, gadget())
        # the device B held is gone: B drops it by itself and keeps running
        self.harness.wait_for(lambda: MOUSE_NAME not in self.b_mice(), 10, "B to drop the gone mouse")
        self.assertTrue(self.b.alive())


if __name__ == "__main__":
    unittest.main()
