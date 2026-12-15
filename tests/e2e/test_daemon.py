"""End-to-end: hyprseatd with every real piece around it. A (a Hyprland on the VKMS device, as the
invoking user) offers its other outputs and runs `hyprseat provide`, which starts lease agents when
the daemon asks; `hyprseat start`, run as that user, asks the daemon (root) for a seat; the daemon
isolates a test mouse (dummy_hcd), starts B as a secondary user in a logind session of its own and
hands it a lease and the mouse. B outlives A: it waits headless and shows again when A is back.

Seats are n, not two: `test_n_seats_at_once` runs one per test account available (mslab14, mslab15,
mslab16; at least two), each with its own output and mouse.

Runs as root: sudo scripts/e2e.sh test_daemon (needs tests/e2e/vkms.sh up, tests/e2e/usbgadget.sh
up, the throwaway test account mslab14, and cargo build)."""

import json
import os
import pwd
import re
import shutil
import signal
import socket
import struct
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

import harness
from harness import Compositor, Process, wait_for
import test_input
from test_input import seat_user

ROOT = Path(__file__).resolve().parents[2]
DAEMON = ROOT / "target/debug/hyprseatd"
CLI = ROOT / "target/debug/hyprseat"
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
    """The test greeter account (a system account: nologin, no home), else a test account."""
    try:
        pwd.getpwnam("mslabgreeter")
        return "mslabgreeter"
    except KeyError:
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
                         if (d / "idVendor").exists() and (d / "idVendor").read_text().strip() == self.vendor
                         and (d / "idProduct").read_text().strip() == self.product)

    @property
    def id(self):
        return f"{self.port}:{self.vendor}:{self.product}"

    def move(self):
        with open(self.hidg, "wb", buffering=0) as g:
            for _ in range(5):
                g.write(bytes([0, 20, 10, 0]))
                time.sleep(0.02)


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
    def __init__(self, workdir, socket, policy, run_dir, pam_confdir, hyprland=B_HYPRLAND, greeter=None, polkit=None):
        super().__init__("hyprseatd", workdir)
        # in a scope of its own, as a service would be: logind opens no session inside another one,
        # and under sudo we are inside the invoking user's
        self.args = ["systemd-run", "--scope", "--quiet", "--collect", str(DAEMON), "--socket", str(socket),
                     "--policy", str(policy), "--run-dir", str(run_dir), "--hyprland", str(hyprland),
                     "--session-helper", str(SESSION), "--pam-confdir", str(pam_confdir),
                     "--polkit-rules", str(polkit or "none")]
        if greeter:
            self.args += ["--greeter", str(greeter)]
        self.socket = socket

    def start(self):
        # a killed daemon leaves its socket behind: wait for the new one, not the old one
        self.socket.unlink(missing_ok=True)
        with open(self.log, "ab") as log:
            self.proc = subprocess.Popen(self.args, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
        wait_for(lambda: self.socket.exists() or not self.alive(), 10, "hyprseatd to listen")
        assert self.alive(), self.tail()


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
        for src, dst in ((CLI, self.cli_path), (harness.AGENT, self.agent_path)):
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
        # VKMS has no render node, so Aquamarine reopens the primary node to allocate buffers. Real
        # GPUs have a world-accessible render node: this grant is the test bench's, VKMS only.
        for u in self.users + [GREETER]:
            subprocess.run(["setfacl", "-m", f"u:{u}:rw", self.card], check=True)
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
        for u in self.users + [GREETER]:
            subprocess.run(["setfacl", "-x", f"u:{u}", self.card], check=False)
        for u, field in self.shadow.items():
            # back as it was (locked), through stdin: no password or hash in process arguments
            subprocess.run(["chpasswd", "-e"], input=f"{u}:{field}\n", text=True, check=False)
        for rules in RULES.glob("72-seat-hyprseat-e2e*.rules"):
            seat = rules.name[3:-6]
            for m in self.mice:
                test_input.tool("release", seat, m.id, allow=False, check=False)
        subprocess.run(["rm", "-rf", str(self.root), str(self.run_dir)], check=False)
        harness.cleanup(str(self.workdir), keep=failed)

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

    def start_a(self, outputs=2, name="A", config=""):
        self.plug(outputs)
        self.pipes = self.master.pipes()
        config += "".join(f'hl.monitor({{ output = "Virtual-{i}", leasable = true }})\n' for i in range(2, outputs + 1))
        a = Compositor(name, self.workdir, config, user=self.user)
        self.procs.append(a)
        a.start()
        fd = os.dup(self.master.fd)
        self.assertEqual(a.give_drm(fd), 0)
        os.close(fd)
        a.wait_ready()
        wait_for(lambda: a.monitors().get("Virtual-1"), 10, f"{name} to show Virtual-1")
        self.a = a
        self.provider = self.spawn(Provider(f"provider-{name}", self.workdir, self.cli_path, self.socket,
                                            self.a_env(), self.user))
        return a

    def a_env(self):
        return {"PATH": "/usr/bin", "HYPRSEAT_AGENT": str(self.agent_path), "XDG_RUNTIME_DIR": str(self.a.runtime),
                "WAYLAND_DISPLAY": str(self.a.runtime / self.a.wayland_display())}

    def agent_log(self, seat):
        try:
            return (self.a.runtime / f"hyprseat-agent-{seat}.log").read_text()
        except (OSError, AttributeError):
            return ""

    def cli(self, *args, user=None):
        """Runs hyprseat as `user` (default: the invoking user, inside A's session)."""
        uid, gid = user or self.user
        env = self.a_env() if self.a else {"PATH": "/usr/bin"}
        return subprocess.run([str(self.cli_path), "--socket", str(self.socket), *args], capture_output=True, text=True,
                              timeout=120, env=env, user=uid, group=gid, extra_groups=[])

    def start_seat(self, seat="e2e", user="mslab14", output="Virtual-2", mouse=0):
        r = self.cli("start", seat, "--user", user, "--output", output, "--device", self.mice[mouse].id)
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
             "no device at 3-99"),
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

    def restart_daemon(self, hyprland=B_HYPRLAND, greeter=None, polkit=None):
        """Replaces the daemon with one that starts `hyprland` as B (and `greeter` on login screens)."""
        self.daemon.stop()
        self.daemon = self.spawn(Daemon(self.workdir, self.socket, self.policy, self.run_dir, self.pam_dir, hyprland,
                                        greeter, polkit))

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
        self.assertNotEqual(may("CanSuspend", pwd.getpwuid(self.user[0]).pw_name), "no", "the admin still may")
        # nor may a seat user block the admin's suspend
        r = subprocess.run(["systemd-inhibit", "--what=sleep", "--mode=block", "true"], capture_output=True,
                           text=True, timeout=30, user=ids(lab)[0], group=ids(lab)[1], extra_groups=[])
        self.assertNotEqual(r.returncode, 0, "a seat user blocked sleep")
        # the rule follows the policy
        self.assertEqual(self.cli("policy", "remove", "user", lab).returncode, 0)
        wait_for(lambda: may("CanSuspend", lab) != "no", 15, "polkit to follow the policy")
        self.assertNotIn(f'"{lab}"', rules.read_text())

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

    def greeter_daemon(self, greeter=None):
        """A daemon whose seats show a login screen as GREETER, for mslab14 and mslab15; `greeter`:
        the greeter the login screen runs (default: one that only waits: the test speaks for it)."""
        if greeter is None:
            greeter = self.fake_b("exec sleep 600")
        admin = pwd.getpwuid(self.user[0]).pw_name
        self.policy.write_text(f"admin = {admin}\nuser = mslab14\nuser = mslab15\ngreeter = {GREETER}\n"
                               + "".join(f"allow-port = {m.port}\n" for m in self.mice))
        self.restart_daemon(greeter=greeter)

    def greeter_socket(self, seat="e2e"):
        return self.run_dir / f"seat-hyprseat-{seat}.greeter"

    def session_class(self, user):
        for line in subprocess.run(["loginctl", "list-sessions", "--no-legend"], capture_output=True,
                                   text=True).stdout.splitlines():
            fields = line.split()
            if len(fields) > 2 and fields[2] == user:
                return self.session_props(fields[0]).get("Class")
        return None

    def sessions_of(self, *users):
        out = subprocess.run(["loginctl", "list-sessions", "--no-legend"], capture_output=True, text=True).stdout
        return [l.split()[0] for l in out.splitlines() if len(l.split()) > 2 and l.split()[2] in users]

    def test_a_login_screen_logs_users_in_and_out(self):
        self.greeter_daemon()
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
        # logging out: back to the login screen, on the same output and mouse
        os.kill(self.b_proc("mslab15"), signal.SIGTERM)
        wait_for(lambda: re.search(r"e2e\s+greeter\s+Virtual-2\s+user -", self.cli("status").stdout), 20,
                 "the login screen to be back")
        wait_for(lambda: self.b_outputs(GREETER) == {"Virtual-2"}, 15, "the login screen to show Virtual-2")
        wait_for(lambda: self.b_mice(GREETER) == {self.mice[0].name}, 10, "the login screen to get the mouse")
        self.assertIsNone(self.b_proc("mslab15"))
        self.assertEqual(self.cli("stop", "e2e").returncode, 0)
        self.assert_nothing_left()
        self.assertIsNone(self.b_proc(GREETER))
        self.assertFalse(self.greeter_socket().exists())
        # what the login screen and the desktop started ends with their sessions (the fake greeter
        # here leaves the compositor's process group, as programs it starts may)
        wait_for(lambda: self.sessions_of("mslab15", GREETER) == [], 15, "their sessions to close")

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
