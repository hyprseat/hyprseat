"""The interface as a screen reader is told of it: what is on the screen, what each thing is called,
what it is, whether it is ticked or has the keyboard. Standard library only: a D-Bus client just big
enough for AT-SPI. The tests find things by these names, so what has no name they cannot use, as
somebody who cannot see it could not.

In a session of tests/ui/shot.sh with SHOT_A11Y=1, on its own it prints what there is:
    run python3 tests/ui/atspi.py"""

import os
import socket
import struct
import sys

ALIGN = {"y": 1, "b": 4, "n": 2, "q": 2, "i": 4, "u": 4, "x": 8, "t": 8, "d": 8, "h": 4, "s": 4, "o": 4, "g": 1,
         "v": 1, "a": 4, "(": 8, "{": 8}
FIXED = {"y": "B", "b": "I", "n": "h", "q": "H", "i": "i", "u": "I", "x": "q", "t": "Q", "d": "d", "h": "I"}


def split(sig):
    """The first complete type of a D-Bus signature, and the rest."""
    if sig[0] == "a":
        one, rest = split(sig[1:])
        return "a" + one, rest
    if sig[0] in "({":
        depth = 0
        for i, c in enumerate(sig):
            depth += (c in "({") - (c in ")}")
            if depth == 0:
                return sig[:i + 1], sig[i + 1:]
    return sig[0], sig[1:]


class Reader:
    """Values out of a D-Bus message."""

    def __init__(self, data, order):
        self.data, self.order, self.at = data, order, 0

    def read(self, sig):
        kind = sig[0]
        self.at += -self.at % ALIGN[kind]
        if kind in FIXED:
            value = struct.unpack_from(self.order + FIXED[kind], self.data, self.at)[0]
            self.at += struct.calcsize(FIXED[kind])
            return bool(value) if kind == "b" else value
        if kind in "sog":
            size = self.read("y" if kind == "g" else "u")
            self.at += size + 1
            return self.data[self.at - size - 1:self.at - 1].decode()
        if kind == "v":
            return self.read(self.read("g"))
        if kind == "a":
            size = self.read("u")
            self.at += -self.at % ALIGN[sig[1]]
            end, items = self.at + size, []
            while self.at < end:
                items.append(self.read(sig[1:]))
            return dict(items) if sig[1] == "{" else items
        inner, items = sig[1:-1], []
        while inner:
            one, inner = split(inner)
            items.append(self.read(one))
        return tuple(items)


def write(out, sig, values):
    """Simple values only: all the calls here need."""
    for kind, value in zip(sig, values):
        out.extend(bytes(-len(out) % ALIGN[kind]))
        if kind in "sog":
            raw = value.encode()
            out.extend(struct.pack("<B" if kind == "g" else "<I", len(raw)) + raw + b"\0")
        else:
            out.extend(struct.pack("<" + FIXED[kind], value))


class Bus:
    def __init__(self, address):
        path = next(p[5:] for p in address.removeprefix("unix:").split(",") if p.startswith("path="))
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(5)
        self.sock.connect(path)
        self.sock.sendall(b"\0AUTH EXTERNAL " + str(os.getuid()).encode().hex().encode() + b"\r\n")
        assert self.sock.recv(256).startswith(b"OK"), "the bus refused us"
        self.sock.sendall(b"BEGIN\r\n")
        self.serial = 0
        self.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus.Hello")

    def _exactly(self, n):
        data = b""
        while len(data) < n:
            more = self.sock.recv(n - len(data))
            if not more:
                raise EOFError("the bus went away")
            data += more
        return data

    def _message(self):
        head = self._exactly(16)
        order = "<" if head[:1] == b"l" else ">"
        size, _, fields = struct.unpack(order + "III", head[4:])
        fields += -fields % 8
        rest = self._exactly(fields + size)
        reader = Reader(head + rest[:fields], order)
        reader.at = 12
        named = dict(reader.read("a(yv)"))
        body, sig, values = Reader(rest[fields:], order), named.get(8, ""), []
        while sig:
            one, sig = split(sig)
            values.append(body.read(one))
        return head[1], named, values

    def call(self, dest, path, method, sig="", *args):
        answer, = self.calls([(dest, path, method, sig, *args)])
        if isinstance(answer, LookupError):
            raise answer
        return answer

    def calls(self, several):
        """The answers to all of them, asked at once; one that failed is a LookupError."""
        answers = []
        # a program may wait for 128 answers at a time, the bus says
        for i in range(0, len(several), 100):
            asked = [self._ask(*one) for one in several[i:i + 100]]
            waiting = set(asked)
            came = {}
            while waiting:
                kind, named, values = self._message()
                serial = named.get(5)
                if serial not in waiting:
                    continue  # a signal, or the answer to a call given up
                waiting.remove(serial)
                came[serial] = LookupError(f"{named.get(4)}: {values[:1]}") if kind == 3 else values[0] if len(values) == 1 else values
            answers += [came[serial] for serial in asked]
        return answers

    def _ask(self, dest, path, method, sig="", *args):
        self.serial += 1
        iface, _, member = method.rpartition(".")
        body, fields = bytearray(), bytearray()
        write(body, sig, args)
        for code, kind, value in ((1, "o", path), (2, "s", iface), (3, "s", member), (6, "s", dest), (8, "g", sig)):
            if value:
                fields.extend(bytes(-len(fields) % 8) + bytes((code, 1)) + kind.encode() + b"\0")
                write(fields, kind, (value,))
        head = struct.pack("<cBBBIII", b"l", 1, 0, 1, len(body), self.serial, len(fields))
        self.sock.sendall(head + fields + bytes(-len(fields) % 8) + body)
        return self.serial


STATES = {4: "checked", 5: "collapsed", 7: "editable", 8: "enabled", 10: "expanded", 11: "focusable", 12: "focused",
          16: "modal", 20: "pressed", 23: "selected", 24: "sensitive", 25: "showing", 30: "visible", 41: "checkable",
          43: "read-only"}
A11Y, GET = "org.a11y.atspi.Accessible", "org.freedesktop.DBus.Properties.Get"


class Thing:
    """Something on the screen: `name`, `role`, `about` (its description), `states`, `box` (x, y, width,
    height in its window), `children`, `parent`, `window` (the one it is in), `path` (to ask it more)."""

    # 0, "in the screen's": on Wayland a program knows no more than its own window. (1, "in the
    # window's", starts again from each dialog inside it.)
    ASKED = ((GET, "ss", A11Y, "Name"), (GET, "ss", A11Y, "Description"), (A11Y + ".GetRoleName",), (A11Y + ".GetState",),
             ("org.a11y.atspi.Component.GetExtents", "u", 0), (A11Y + ".GetChildren",))

    def __init__(self, path, answers, parent=None):
        """From the answers to ASKED."""
        self.path = path
        self.name, self.about, self.role, (low, high), box, self.within = answers
        self.states = {word for bit, word in STATES.items() if (low | high << 32) >> bit & 1}
        self.box = (0, 0, 0, 0) if isinstance(box, LookupError) else tuple(box)
        self.parent, self.children = parent, []
        self.window = self if self.role in ("frame", "window", "dialog") and not (parent and parent.window) else parent and parent.window

    def all(self):
        yield self
        for child in self.children:
            yield from child.all()

    @property
    def shown(self):
        """On the screen: there is a size to it, and some of it is within its window."""
        x, y, w, h = self.box
        if not (w > 0 and h > 0 and "showing" in self.states):
            return False
        _, _, width, height = self.window.box if self.window else self.box
        return x < width and y < height and x + w > 0 and y + h > 0

    def __str__(self):
        x, y, w, h = self.box
        told = " ".join(sorted(self.states & {"checked", "focused", "focusable", "editable", "expanded", "modal", "selected"}))
        off = "" if "enabled" in self.states else " (off)"
        return f"{self.role} {self.name!r}{off} {x},{y} {w}x{h}" + (f" [{told}]" if told else "") + (f" ({self.about})" if self.about else "")


def applications(bus):
    """Every program on the accessibility bus, with all that is in it: read a level at a time, all of
    it asked at once (one thing after the other takes a program some hundred milliseconds)."""
    root = "/org/a11y/atspi/accessible/root"
    found = []
    level = [(None, app) for app in bus.call("org.a11y.atspi.Registry", root, A11Y + ".GetChildren")]
    while level:
        answers = bus.calls([(*path, *question) for _, path in level for question in Thing.ASKED])
        below = []
        for i, (parent, path) in enumerate(level):
            of_it = answers[i * len(Thing.ASKED):(i + 1) * len(Thing.ASKED)]
            # (what has no place on the screen answers all but that)
            gone = next((a for a in of_it[:4] + of_it[5:] if isinstance(a, LookupError)), None)
            if gone:
                raise gone
            thing = Thing(path, of_it, parent)
            (parent.children if parent else found).append(thing)
            below += [(thing, child) for child in thing.within]
        level = below
    return found


def show(thing, everything=False, depth=0):
    if everything or thing.shown or thing.role == "application":
        print("  " * depth + str(thing))
        for child in thing.children:
            show(child, everything, depth + 1)


if __name__ == "__main__":
    for application in applications(Bus(os.environ["AT_SPI_BUS_ADDRESS"])):
        show(application, everything="--all" in sys.argv)
