"""A mouse and a keyboard for the interface's tests: a Wayland client that has nothing but the two
(zwlr_virtual_pointer_v1, zwp_virtual_keyboard_v1). They stay for as long as the test does, as real
ones do: what comes and goes with each click or key loses some. Standard library only."""

import os
import socket
import struct
import subprocess
import tempfile
import time

DISPLAY = 1
LEFT, RIGHT = 0x110, 0x111
# the keys of a US keyboard, by their Linux codes
KEYS = {"Escape": 1, "BackSpace": 14, "Tab": 15, "Return": 28, "space": 57, "Home": 102, "Up": 103, "Page_Up": 104,
        "Left": 105, "Right": 106, "End": 107, "Down": 108, "Page_Down": 109, "Delete": 111}
for first, row in ((2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'`"), (43, "\\zxcvbnm,./")):
    KEYS.update({c: first + i for i, c in enumerate(row)})
MODIFIERS = {"shift": (42, 1), "ctrl": (29, 4), "alt": (56, 8), "super": (125, 64)}
SHIFTED = dict(zip('!@#$%^&*()_+{}:"~|<>?', "1234567890-=[];'`\\,./"))


class Hands:
    def __init__(self, width, height):
        """On a screen of that size (logical pixels), the only one of its session."""
        self.size, self.at = (width, height), (0, 0)
        self.last, self.names = DISPLAY, {}
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))
        self.socket.settimeout(5)
        self.registry = self.new()
        self.send(DISPLAY, 1, self.registry)
        self.wait()
        seat = self.bind("wl_seat")
        manager, self.pointer = self.bind("zwlr_virtual_pointer_manager_v1"), self.new()
        self.send(manager, 0, seat, self.pointer)
        manager, self.keyboard = self.bind("zwp_virtual_keyboard_manager_v1"), self.new()
        self.send(manager, 0, seat, self.keyboard)
        keymap = subprocess.run(["xkbcli", "compile-keymap", "--layout", "us"], capture_output=True, check=True).stdout + b"\0"
        with tempfile.TemporaryFile() as f:
            f.write(keymap)
            f.flush()
            self.send(self.keyboard, 0, 1, len(keymap), fds=[f.fileno()])
        self.wait()

    def close(self):
        self.socket.close()

    # ---- the protocol ----

    def send(self, to, request, *args, fds=()):
        data = b"".join(a if isinstance(a, bytes) else struct.pack("=I", a & 0xffffffff) for a in args)
        socket.send_fds(self.socket, [struct.pack("=II", to, (8 + len(data)) << 16 | request) + data], fds)

    def new(self):
        """The number of the next object: the protocol wants them one after the other."""
        self.last += 1
        return self.last

    def bind(self, what):
        if what not in self.names:
            raise LookupError(f"the compositor has no {what}")
        text, bound = what.encode() + b"\0", self.new()
        self.send(self.registry, 0, self.names[what], len(text), text + b"\0" * (-len(text) % 4), 1, bound)
        return bound

    def wait(self):
        """Until the compositor has done all it was asked (wl_display.sync)."""
        done = self.new()
        self.send(DISPLAY, 0, done)
        waiting = b""
        while True:
            while len(waiting) >= 8 and len(waiting) >= (size := struct.unpack_from("=I", waiting, 4)[0] >> 16):
                sender, word = struct.unpack_from("=II", waiting)
                data, waiting = waiting[8:size], waiting[size:]
                if sender == DISPLAY and word & 0xffff == 0:
                    raise RuntimeError(f"the compositor refused: {data[12:].decode(errors='replace')}")
                if sender == self.registry and word & 0xffff == 0:
                    name, length = struct.unpack_from("=II", data)
                    self.names[data[8:8 + length - 1].decode()] = name
                if sender == done:
                    return
            waiting += self.socket.recv(1 << 16)

    @staticmethod
    def now():
        return int(time.monotonic() * 1000)

    # ---- the mouse ----

    def move(self, x, y):
        self.at = int(x), int(y)
        self.send(self.pointer, 1, self.now(), *self.at, *self.size)
        self.send(self.pointer, 4)
        self.wait()

    def button(self, down, button=LEFT):
        self.send(self.pointer, 2, self.now(), button, int(down))
        self.send(self.pointer, 4)
        self.wait()

    def click(self, button=LEFT):
        self.button(True, button)
        time.sleep(0.03)
        self.button(False, button)

    def drag(self, x, y, steps=12):
        """From where it is to there with the button held, in steps as a hand does."""
        (left, top), x, y = self.at, int(x), int(y)
        self.button(True)
        for i in range(1, steps + 1):
            self.move(left + (x - left) * i // steps, top + (y - top) * i // steps)
            time.sleep(0.02)
        self.button(False)

    def scroll(self, down):
        """That many steps of the wheel, up if negative."""
        self.send(self.pointer, 5, 0)
        self.send(self.pointer, 7, self.now(), 0, int(down * 15 * 256), int(down))
        self.send(self.pointer, 4)
        self.wait()

    # ---- the keyboard ----

    def key(self, name, *modifiers):
        """A key pressed and let go, with those modifiers held."""
        held = [MODIFIERS[m] for m in modifiers]
        for code, _ in held:
            self.send(self.keyboard, 1, self.now(), code, 1)
        self.send(self.keyboard, 2, sum(mask for _, mask in held), 0, 0, 0)
        self.send(self.keyboard, 1, self.now(), KEYS[name], 1)
        self.wait()
        time.sleep(0.01)
        self.send(self.keyboard, 1, self.now(), KEYS[name], 0)
        for code, _ in reversed(held):
            self.send(self.keyboard, 1, self.now(), code, 0)
        self.send(self.keyboard, 2, 0, 0, 0, 0)
        self.wait()

    def type(self, text):
        for c in text:
            if c in SHIFTED or c.isupper():
                self.key(SHIFTED.get(c, c.lower()), "shift")
            else:
                self.key("space" if c == " " else c)
