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


def move_mouse(node, x=20, y=10):
    """Moves the test mouse whose reports `node` sends. As from a real mouse, what nobody reads is
    lost: a write that waits would wait for ever without a desktop on seat0 (tests/e2e/vm)."""
    fd = os.open(node, os.O_WRONLY | os.O_NONBLOCK | os.O_CLOEXEC)
    try:
        for _ in range(5):
            try:
                os.write(fd, bytes([0, x & 255, y & 255, 0]))
            except BlockingIOError:
                pass
            time.sleep(0.02)
    finally:
        os.close(fd)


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
        move_mouse(hidg())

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


# Bluetooth input devices, made on uhid as bluetoothd makes Low Energy ones: bus Bluetooth, the
# device's address in `uniq`. Locally administered addresses: no real device has them.
UHID_CREATE2, UHID_DESTROY, UHID_INPUT2, UHID_OUTPUT = 11, 1, 12, 6
BUS_BLUETOOTH = 5
BT_KEYBOARD = "02:00:00:5e:00:01"
BT_MOUSE = "02:00:00:5e:00:02"
EV_KEY = 1
KEYBOARD_RD = bytes.fromhex(
    "05010906a101050719e029e71500250175019508810295017508810195067508150025650507190029658100c0"
)
MOUSE_RD = bytes.fromhex(
    "05010902a1010901a100050919012903150025019503750181029501750581010501093009311581257f750895028106c0c0"
)


class Uhid:
    """A Bluetooth HID device of our own: a keyboard or a mouse. One that is several things has an
    input device for each: `part` ends the name of the one we use, `report` starts its reports."""

    def __init__(self, name, address, rd, product, part="", report=b""):
        self.name, self.address, self.part, self.report = name, address, part, report
        self.lit = 0
        self.fd = os.open("/dev/uhid", os.O_RDWR | os.O_CLOEXEC)
        self.create = (
            struct.pack(
                "<I128s64s64sHHIIII",
                UHID_CREATE2,
                name.encode(),
                b"",
                address.encode(),
                len(rd),
                BUS_BLUETOOTH,
                0x1209,
                product,
                0,
                0,
            )
            + rd
        )
        os.write(self.fd, self.create)
        wait(lambda: self.evdev(), "the kernel to make " + name)

    def reconnect(self):
        """Gone, and coming back: without waiting for its node."""
        os.write(self.fd, struct.pack("<I", UHID_DESTROY))
        wait(lambda: not self.evdev(), "the kernel to drop it")
        os.write(self.fd, self.create)

    def evdev(self, part=None):
        """Its evdev node now (a new one after each bind of its driver), or None."""
        name = self.name + (self.part if part is None else part)
        for e in Path("/sys/class/input").glob("event*"):
            try:
                if (
                    (e / "device/uniq").read_text().strip() == self.address
                    and (e / "device/id/bustype").read_text().strip() == "0005"
                    and (e / "device/name").read_text().strip() == name
                ):
                    return f"/dev/input/{e.name}"
            except OSError:
                continue
        return None

    def send(self, report):
        report = self.report + report
        os.write(self.fd, struct.pack("<IH", UHID_INPUT2, len(report)) + report)

    def lights(self):
        """A keyboard's lights as it was last told to show them, a bit each (2: Caps Lock)."""
        while select.select([self.fd], [], [], 0)[0]:
            event = os.read(self.fd, 4380)  # struct uhid_event: its type, then the report
            if struct.unpack_from("<I", event)[0] == UHID_OUTPUT:
                self.lit = event[4]
        return self.lit

    def close(self):
        os.write(self.fd, struct.pack("<I", UHID_DESTROY))
        os.close(self.fd)


def wait(cond, what, timeout=10):
    end = time.monotonic() + timeout
    while not cond():
        if time.monotonic() > end:
            raise AssertionError(f"timed out waiting for {what}")
        time.sleep(0.05)


def seat_of(node):
    out = subprocess.run(
        ["udevadm", "info", "--query=property", f"--name={node}"], capture_output=True, text=True
    ).stdout
    return dict(l.split("=", 1) for l in out.splitlines() if "=" in l).get("ID_SEAT", "seat0")


def bt_prerequisites():
    if os.geteuid() != 0:
        return "needs root: sudo scripts/e2e.sh test_input"
    if not TOOL.exists():
        return f"no {TOOL} (cargo build -p hyprseatd)"
    if not Path("/dev/uhid").exists():
        return "no /dev/uhid (modprobe uhid)"
    return None


@unittest.skipIf(bt_prerequisites(), bt_prerequisites() or "")
class BluetoothIsolation(unittest.TestCase):
    """Bluetooth devices are claimed by address: their input and raw HID nodes leave seat0, and
    descriptors opened before die, while the connection stays (their driver is bound again).
    Events are sent only while they are isolated, never to the desktop."""

    def setUp(self):
        self.assertFalse(RULES.exists(), f"stale {RULES}")
        self.keyboard = Uhid("hyprseat test bt keyboard", BT_KEYBOARD, KEYBOARD_RD, 0x5EF1)
        self.mouse = Uhid("hyprseat test bt mouse", BT_MOUSE, MOUSE_RD, 0x5EF2)
        self.claims = [f"bt:{BT_KEYBOARD}", f"bt:{BT_MOUSE}"]

    def tearDown(self):
        tool("release", SEAT, *self.claims, check=False)
        self.keyboard.close()
        self.mouse.close()
        self.assertFalse(RULES.exists())

    def isolate(self):
        nodes = {}
        for line in tool("isolate", SEAT, *self.claims).stdout.splitlines():
            _, kind, path = line.split("\t")
            nodes.setdefault(kind, []).append(path)
        return nodes

    def test_listed_by_address(self):
        listed = {l.split("\t")[0] for l in tool("list").stdout.splitlines()}
        self.assertLessEqual(set(self.claims), listed)

    def test_isolated_by_address_and_old_descriptors_die(self):
        before = os.open(self.keyboard.evdev(), os.O_RDONLY | os.O_NONBLOCK)
        try:
            self.assertTrue(alive(before))
            nodes = self.isolate()
            self.assertFalse(alive(before), "a descriptor opened before isolation still works")
        finally:
            os.close(before)
        self.assertIn("Evdev", nodes)
        self.assertIn("Hidraw", nodes)
        self.assertEqual(len(nodes["Hidraw"]), 2)
        for paths in nodes.values():
            for p in paths:
                st = os.stat(p)
                self.assertEqual((st.st_uid, st.st_gid, st.st_mode & 0o7777), (0, 0, 0o600), p)
                self.assertFalse(opens_as(NOBODY, p), f"{p} opens as nobody")
                self.assertEqual(seat_of(p), SEAT, p)
        tool("check", SEAT, *self.claims)

    def test_an_isolated_keyboard_still_delivers_events_to_its_holder(self):
        self.isolate()
        node = self.keyboard.evdev()
        self.assertEqual(seat_of(node), SEAT)
        fd = os.open(node, os.O_RDONLY | os.O_NONBLOCK)
        try:
            self.keyboard.send(bytes([0, 0, 0x04, 0, 0, 0, 0, 0]))  # a key down
            self.keyboard.send(bytes(8))  # and up
            r, _, _ = select.select([fd], [], [], 5)
            self.assertTrue(r, "no event")
            data = os.read(fd, 24 * 16)
            types = {struct.unpack_from("llHHi", data, i)[2] for i in range(0, len(data), 24)}
            self.assertIn(EV_KEY, types)
        finally:
            os.close(fd)

    def test_release_gives_them_back_and_kills_seat_descriptors(self):
        self.isolate()
        held = os.open(self.mouse.evdev(), os.O_RDONLY | os.O_NONBLOCK)
        try:
            tool("release", SEAT, *self.claims)
            self.assertFalse(alive(held), "a descriptor opened while isolated survives the release")
        finally:
            os.close(held)
        self.assertFalse(RULES.exists())
        for d in (self.keyboard, self.mouse):
            self.assertEqual(seat_of(d.evdev()), "seat0")
        self.assertNotEqual(tool("check", SEAT, *self.claims, check=False).returncode, 0)


BT_MOUSE_NAME = "hyprseat-test-bt-mouse"


@unittest.skipIf(bt_prerequisites() or compositor_prerequisites(), "needs root, uhid and B")
class BluetoothMouseDrivesB(IsolatedMouseDrivesB):
    """The isolated Bluetooth mouse goes to B, which runs as the seat's user, and moves its cursor."""

    def setUp(self):
        super().setUp()
        self.bt = Uhid("hyprseat test bt mouse", BT_MOUSE, MOUSE_RD, 0x5EF2)

    def tearDown(self):
        super().tearDown()
        tool("release", SEAT, f"bt:{BT_MOUSE}", check=False)
        self.bt.close()

    def move(self):
        for _ in range(5):
            self.bt.send(bytes([0, 20, 10]))
            time.sleep(0.02)

    def test_b_gets_the_mouse_and_its_cursor_moves(self):
        self.start_b()
        tool("isolate", SEAT, f"bt:{BT_MOUSE}")
        _, status = self.give(self.bt.evdev(), device=1)
        self.assertEqual(status, 0)
        self.harness.wait_for(lambda: BT_MOUSE_NAME in self.b_mice(), 10, "B to list the mouse")
        before = self.b_cursor()
        self.move()
        self.harness.wait_for(lambda: self.b_cursor() != before, 5, "B's cursor to move")
        self.assertEqual(self.b.supervisor.request(self.harness.Supervisor.INPUT_REMOVE, device=1), 0)
        self.assertTrue(self.b.alive())

    test_revoking_our_copy_cuts_b_off = None
    test_release_cuts_b_off_and_b_survives = None


if __name__ == "__main__":
    unittest.main()
