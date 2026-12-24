"""Processes and channels for the end-to-end tests: isolated Hyprland instances, the aquamarine
supervisor protocol (docs/protocol/aq-supervisor-v1.md) and the lease agent channel."""

import array
import contextlib
import ctypes
import errno
import json
import os
import select
import shutil
import signal
import socket
import struct
import subprocess
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
UPSTREAM = REPO.parent / "upstream"


def _tool(env, default):
    path = Path(os.environ.get(env, default))
    return path if path.exists() else None


def _newest_build():
    """The fork's build last made: build (against hyprseat-prefix) or build-opt (against
    /opt/hyprseat, as installed). An old one would miss the patches the tests count on."""
    builds = [b for b in (UPSTREAM / "Hyprland-hyprseat/build", UPSTREAM / "Hyprland-hyprseat/build-opt")
              if (b / "Hyprland").exists()]
    return max(builds, key=lambda b: (b / "Hyprland").stat().st_mtime, default=UPSTREAM / "Hyprland-hyprseat/build")


HYPRLAND = _tool("HYPRSEAT_HYPRLAND", _newest_build() / "Hyprland")
HYPRCTL = _tool("HYPRSEAT_HYPRCTL", _newest_build() / "hyprctl/hyprctl")
AGENT = _tool("HYPRSEAT_AGENT", REPO / "agent/build/hyprseat-lease-agent")


def wait_for(predicate, timeout=10.0, what="condition", interval=0.05):
    """What `predicate` returns, once it is true; `what` it waits for is told should it not be in time
    (a function: what it says then)."""
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        last = predicate()
        if last:
            return last
        time.sleep(interval)
    raise TimeoutError(f"timed out after {timeout}s waiting for {what() if callable(what) else what} (last: {last!r})")


def as_user(user, f):
    """f(), in a process of `user`'s (uid, gid) that has our descriptors: what it returns, or the
    name of the signal that ended it."""
    return start_as_user(user, f)()


def start_as_user(user, f):
    """The same meanwhile: what comes back waits for it, half a minute at most."""
    r, w = os.pipe()
    pid = os.fork()
    if pid == 0:
        try:
            os.setgroups([])
            os.setresgid(user[1], user[1], user[1])
            os.setresuid(user[0], user[0], user[0])
            os.write(w, json.dumps(f()).encode())
        finally:
            os._exit(0)
    os.close(w)

    def result():
        said, part = b"", None
        while part != b"":
            if not select.select([r], [], [], 30)[0]:
                os.kill(pid, signal.SIGKILL)
                raise TimeoutError(f"{user} takes more than half a minute")
            part = os.read(r, 1 << 16)
            said += part
        os.close(r)
        status = os.waitpid(pid, 0)[1]
        return signal.Signals(os.WTERMSIG(status)).name if os.WIFSIGNALED(status) else json.loads(said)

    return result


def _bpf(command, *numbers, at=()):
    """bpf(2), with one or two numbers and then the addresses of `at`: what it says, and the numbers as
    it left them."""
    attr = (ctypes.c_uint32 * 32)(*numbers)
    for i, a in enumerate(at):
        ctypes.c_uint64.from_buffer(attr, 8 + 8 * i).value = ctypes.addressof(a)
    return ctypes.CDLL(None, use_errno=True).syscall(321, command, attr, ctypes.sizeof(attr)), attr


def _in_kernel(maps=False):
    """BPF's programs, or its maps, that are in the kernel now, by name, each with a descriptor that is
    open while it is looked at; for root."""
    NEXT_ID, FD_BY_ID, NAME = (12, 14, 24) if maps else (11, 13, 64)
    INFO = 15
    last = 0
    while True:
        said, attr = _bpf(NEXT_ID, last)
        if said != 0:  # that was the last one
            return
        last = attr[1]
        fd = _bpf(FD_BY_ID, last)[0]
        if fd < 0:
            continue
        info = ctypes.create_string_buffer(232)
        if _bpf(INFO, fd, len(info), at=[info])[0] == 0:
            yield info.raw[NAME:NAME + 16].split(b"\0")[0].decode(), fd
        os.close(fd)


def guards():
    """How many guards (daemon/src/guard.bpf.c) are loaded in the kernel now; for root."""
    return sum(name == "guard_use" for name, _ in _in_kernel())


@contextlib.contextmanager
def guard_full():
    """The guard has no room for one more lease's name while this lasts; for root. What fills it are
    small numbers, which are the address of no lease."""
    UPDATE, DELETE = 2, 3
    leases = next(os.dup(fd) for name, fd in _in_kernel(maps=True) if name == "leases")
    filled = []
    try:
        while True:
            number = ctypes.c_uint64(len(filled))
            if _bpf(UPDATE, leases, at=[number, ctypes.c_uint64(0)])[0] != 0:
                break
            filled.append(number)
        yield
    finally:
        for number in filled:
            _bpf(DELETE, leases, at=[number])
        os.close(leases)


def _recv_with_fd(sock, size, timeout):
    if not select.select([sock], [], [], timeout)[0]:
        raise TimeoutError("no message")
    fds = array.array("i")
    data, anc, flags, _ = sock.recvmsg(size, socket.CMSG_SPACE(fds.itemsize))
    fd = -1
    for level, kind, payload in anc:
        if level == socket.SOL_SOCKET and kind == socket.SCM_RIGHTS:
            fds.frombytes(payload[: len(payload) - (len(payload) % fds.itemsize)])
            fd = fds[0]
            for extra in fds[1:]:
                os.close(extra)
    return data, fd


def _send_with_fd(sock, data, fd=-1):
    anc = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))] if fd >= 0 else []
    sock.sendmsg([data], anc)


class Supervisor:
    """Our end of AQ_SUPERVISOR_FD."""

    MAGIC, VERSION = 0x56535141, 1
    DRM_DEVICE, DRM_REVOKED, INPUT_ADD, INPUT_REMOVE, RESUMED = 0x01, 0x02, 0x03, 0x04, 0x05
    HELLO, ACK = 0x80, 0x81
    DRM_MORE = 1 << 31  # DRM_DEVICE at startup: another card follows
    FEATURE_DRM_SLOTS = 1 << 0  # HELLO: the compositor drives several cards
    _FMT = "<IHHIIi"

    def __init__(self):
        self.sock, self.child = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        self.seq = 0
        self.device = 0  # the device field of the last message (HELLO: the features)

    def close(self):
        self.sock.close()

    def receive(self, timeout=10.0):
        data, fd = _recv_with_fd(self.sock, 64, timeout)
        if not data:
            raise EOFError("compositor closed the supervisor socket")
        magic, version, kind, seq, device, status = struct.unpack(self._FMT, data)
        assert (magic, version) == (self.MAGIC, self.VERSION), data
        self.device = device
        if fd >= 0:
            os.close(fd)
        return kind, seq, status

    def request(self, kind, fd=-1, device=0, raw=None, timeout=10.0):
        """Sends a request; returns the ACK status (0 or -errno)."""
        self.seq += 1
        msg = raw if raw is not None else struct.pack(self._FMT, self.MAGIC, self.VERSION, kind, self.seq, device, 0)
        _send_with_fd(self.sock, msg, fd)
        reply, seq, status = self.receive(timeout)
        assert reply == self.ACK and (raw is not None or seq == self.seq), (reply, seq, self.seq)
        return status


class AgentChannel:
    """Our end of HYPRSEAT_AGENT_FD (agent/lease-agent.c)."""

    MAGIC = 0x47415348
    REQUEST, RELEASE = 0x01, 0x02
    GRANTED, FINISHED, DENIED = 0x81, 0x82, 0x83

    def __init__(self):
        self.sock, self.child = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        self.card = None  # the card the last event named

    def send(self, kind):
        self.sock.send(struct.pack("=IIQ", self.MAGIC, kind, 0))

    def receive(self, timeout=10.0):
        """(event, fd or -1); the card it names in `card` (its primary node's device number)."""
        data, fd = _recv_with_fd(self.sock, 32, timeout)
        if not data:
            raise EOFError("agent closed its channel")
        magic, kind, self.card = struct.unpack("=IIQ", data)
        assert magic == self.MAGIC, data
        return kind, fd


class Process:
    def __init__(self, name, workdir):
        self.name = name
        self.workdir = Path(workdir)
        self.proc = None
        self.log = self.workdir / f"{name}.out"

    def alive(self):
        return self.proc is not None and self.proc.poll() is None

    def kill(self, sig=signal.SIGKILL):
        if self.alive():
            self.proc.send_signal(sig)

    def stop(self, timeout=10.0):
        if not self.proc:
            return None
        if self.alive():
            self.proc.terminate()
            try:
                self.proc.wait(timeout)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        return self.proc.returncode

    def tail(self, lines=30):
        try:
            return "\n".join(self.log.read_text(errors="replace").splitlines()[-lines:])
        except OSError:
            return ""


class Compositor(Process):
    """A Hyprland instance with its own runtime directory and config; supervised if asked."""

    BASE_CONFIG = """
hl.config({
    misc = { disable_hyprland_logo = true, disable_splash_rendering = true, force_default_wallpaper = 0, disable_autoreload = true },
    ecosystem = { no_update_news = true, no_donation_nag = true },
    xwayland = { enabled = false },
    debug = { disable_logs = false },
})
"""

    def __init__(self, name, workdir, config="", user=None, binary=None):
        """`user`: (uid, gid) to run as, when the tests run as root (as the seat's user would be:
        no supplementary groups); None runs as ourselves. `binary`: Hyprland, if not the build's."""
        super().__init__(name, workdir)
        self.user = user
        self.binary = binary or HYPRLAND
        self.runtime = self.workdir / name  # short: unix socket paths are limited to 108 bytes
        self.runtime.mkdir(mode=0o700)
        self.config = self.workdir / f"{name}.lua"
        self.config.write_text(self.BASE_CONFIG + config)
        if user:
            for path in (self.workdir, self.runtime, self.config):
                os.chown(path, *user)
        self.supervisor = None

    def start(self, supervised=True, extra_env=None):
        env = {k: v for k, v in os.environ.items() if not k.startswith(("WAYLAND_", "HYPRLAND_", "DISPLAY", "XDG_SESSION", "AQ_"))}
        env["XDG_RUNTIME_DIR"] = str(self.runtime)
        env.update(extra_env or {})
        pass_fds = ()
        if supervised:
            self.supervisor = Supervisor()
            env["AQ_SUPERVISOR_FD"] = str(self.supervisor.child.fileno())
            pass_fds = (self.supervisor.child.fileno(),)
        creds = {}
        if self.user:
            creds = {"user": self.user[0], "group": self.user[1], "extra_groups": []}
            env["HOME"] = str(self.workdir)
        with open(self.log, "wb") as log:
            self.proc = subprocess.Popen([str(self.binary), "--config", str(self.config)], env=env, pass_fds=pass_fds,
                                         stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                                         **creds)
        if self.supervisor:
            self.supervisor.child.close()
            kind, _, _ = self.supervisor.receive(timeout=10)
            assert kind == Supervisor.HELLO, kind

    def give_drm(self, fd, slot=0, more=False):
        """Sends a card's DRM device (startup, another card, or a replacement) in `slot`; `more`
        at startup: another card follows. Returns the ACK status."""
        return self.supervisor.request(Supervisor.DRM_DEVICE, fd=fd, device=slot | (Supervisor.DRM_MORE if more else 0))

    def revoke_drm(self, slot=0):
        return self.supervisor.request(Supervisor.DRM_REVOKED, device=slot)

    def signature(self):
        hypr = self.runtime / "hypr"
        if not hypr.is_dir():
            return None
        for entry in hypr.iterdir():
            if (entry / ".socket.sock").exists():
                return entry.name
        return None

    def wayland_display(self):
        for entry in self.runtime.iterdir():
            if entry.name.startswith("wayland-") and not entry.name.endswith(".lock"):
                return entry.name
        return None

    def hyprctl(self, *args, as_json=True):
        sig = self.signature()
        if not sig:
            return None
        env = dict(os.environ, XDG_RUNTIME_DIR=str(self.runtime), HYPRLAND_INSTANCE_SIGNATURE=sig)
        cmd = [str(HYPRCTL)] + (["-j"] if as_json else []) + list(args)
        out = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=10)
        if out.returncode != 0:
            return None
        return json.loads(out.stdout) if as_json else out.stdout

    def wait_ready(self, timeout=20.0):
        wait_for(lambda: self.alive() and self.hyprctl("version") is not None, timeout, f"{self.name} to answer hyprctl")

    def monitors(self):
        """{name: enabled} for every monitor, desktop or not."""
        mons = self.hyprctl("monitors", "all") or []
        return {m["name"]: not m.get("disabled", False) for m in mons}

    def eval(self, lua):
        return self.hyprctl("eval", lua, as_json=False)

    def stop(self, timeout=10.0):
        code = super().stop(timeout)
        if self.supervisor:
            self.supervisor.close()
        return code


class Agent(Process):
    """agent/lease-agent.c, connected to a compositor, for one connector or several."""

    def __init__(self, workdir, compositor, *connectors):
        super().__init__("agent", workdir)
        self.compositor = compositor
        self.connectors = list(connectors)
        self.channel = None

    def start(self):
        self.channel = AgentChannel()
        env = dict(os.environ, XDG_RUNTIME_DIR=str(self.compositor.runtime), WAYLAND_DISPLAY=self.compositor.wayland_display(),
                   HYPRSEAT_AGENT_FD=str(self.channel.child.fileno()))
        with open(self.log, "ab") as log:
            self.proc = subprocess.Popen([str(AGENT), *self.connectors], env=env, pass_fds=(self.channel.child.fileno(),),
                                         stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        self.channel.child.close()

    def request(self):
        self.channel.send(AgentChannel.REQUEST)

    def release(self):
        self.channel.send(AgentChannel.RELEASE)

    def next_event(self, timeout=10.0):
        return self.channel.receive(timeout)

    def stop(self, timeout=10.0):
        code = super().stop(timeout)
        if self.channel:
            self.channel.sock.close()
        return code


def missing_prerequisites():
    """Why the end-to-end tests cannot run here, or None."""
    from drm import find_test_card

    if not find_test_card():
        return "no VKMS test device (sudo tests/e2e/vkms.sh up)"
    for name, path in (("Hyprland", HYPRLAND), ("hyprctl", HYPRCTL), ("lease agent", AGENT)):
        if not path:
            return f"{name} not built"
    return None


def workdir(prefix):
    return tempfile.mkdtemp(prefix="hs-", dir="/tmp")


def cleanup(path, keep):
    if not keep:
        shutil.rmtree(path, ignore_errors=True)


