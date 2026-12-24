"""The interface used as a person uses it: with a pointer and a keyboard, finding things by what a
screen reader calls them (atspi.py), against the stand-in service (fake_service.py), which writes
down what it is asked to do. In a session of its own (shot.sh), so nothing here touches this desktop:

    sudo tests/e2e/vkms.sh up && cargo build -p hyprseat-app
    tests/ui/test.sh [Admin.test_...]

A test that fails leaves a picture of the screen, and what was on it, in $SHOT_OUT."""

import json
import os
import socket
import subprocess
import time
import unittest
from pathlib import Path

import atspi
from hands import Hands

RUN = Path(os.environ["XDG_RUNTIME_DIR"])
OUT = Path(os.environ.get("SHOT_OUT", "."))
# what a person can use; each must have a name
USED = {"push button", "button", "toggle button", "check box", "radio button", "combo box", "text", "entry", "slider",
        "menu item", "link", "list item"}


def run(*args):
    r = subprocess.run(args, capture_output=True, text=True, timeout=10)
    if r.returncode != 0:
        raise AssertionError(f"{' '.join(args)}: {r.stderr or r.stdout}")
    return r.stdout


class Ui:
    def __init__(self):
        self.bus = atspi.Bus(os.environ["AT_SPI_BUS_ADDRESS"])
        screen = json.loads(run("hyprctl", "-j", "monitors"))[0]
        self.hands = Hands(round(screen["width"] / screen["scale"]), round(screen["height"] / screen["scale"]))

    def close(self):
        self.hands.close()
        self.bus.sock.close()

    # ---- what is there ----

    def things(self):
        """All that is on the screen now, from the back to the front."""
        for _ in range(5):
            try:
                return [t for app in atspi.applications(self.bus) for t in app.all() if t.shown and t.role != "application"]
            except LookupError:
                time.sleep(0.05)  # something went while it was being read
        raise AssertionError("the interface does not stay still enough to be read")

    def find(self, name, role=None, within=None):
        """What is called `name` (all of it, or what a function says of it), the frontmost last."""
        said = name if callable(name) else name.__eq__
        found = [t for t in self.things() if said(t.name) and role in (None, t.role)]
        if within:
            found = [t for t in found if self.inside(t, within)]
        return found

    @staticmethod
    def inside(thing, name):
        while thing.parent:
            thing = thing.parent
            if thing.name == name:
                return True
        return False

    def see(self, name, role=None, within=None, timeout=4):
        """Waits for it to be on the screen, and still."""
        until, last = time.monotonic() + timeout, None
        while time.monotonic() < until:
            found = self.find(name, role, within)
            if found and last == found[-1].box:
                return found[-1]
            last = found[-1].box if found else None
            time.sleep(0.05)
        raise AssertionError(f"not on the screen: {role or 'anything'} called {name if isinstance(name, str) else '…'!r}")

    def gone(self, name, role=None, timeout=4):
        until = time.monotonic() + timeout
        while self.find(name, role):
            if time.monotonic() > until:
                raise AssertionError(f"still on the screen: {name!r}")
            time.sleep(0.05)

    def focused(self):
        """What has the keyboard."""
        with_it = [t for t in self.things() if "focused" in t.states and t.role not in ("frame", "window")]
        return with_it[-1] if with_it else None

    def where(self):
        """The page, the seat and the dialog the interface is at."""
        return self.ipc("where").strip()

    # ---- using it ----

    def ipc(self, *words):
        return run("qs", "-p", os.environ["SHOT_CONFIG"], "ipc", "call", "hyprseat", *words)

    def origin(self, window):
        """Where the window (or the panel) is on the screen."""
        size = window.box[2:]
        for c in json.loads(run("hyprctl", "-j", "clients")):
            if tuple(c["size"]) == size:
                return c["at"]
        for screen in json.loads(run("hyprctl", "-j", "layers")).values():
            for layer in sum(screen["levels"].values(), []):
                if (layer["w"], layer["h"]) == size:
                    return layer["x"], layer["y"]
        raise AssertionError(f"no window of {size} on the screen")

    def point(self, thing):
        """The pointer on the middle of it, scrolled into sight if it is further down."""
        for _ in range(40):
            (left, top), (x, y, w, h), height = self.origin(thing.window), thing.box, thing.window.box[3]
            seen = 0 <= y + h // 2 <= height - 8
            self.hands.move(left + x + w // 2, top + (y + h // 2 if seen else height // 2))
            time.sleep(0.03)
            if seen:
                return thing
            self.hands.scroll(1 if y > 0 else -1)
            time.sleep(0.06)
            thing = self.see(thing.name, thing.role)
        raise AssertionError(f"scrolling does not bring it into sight: {thing}")

    def click(self, name, role=None, within=None):
        thing = self.point(self.see(name, role, within))
        self.hands.click()
        time.sleep(0.1)
        return thing

    def press(self, *keys):
        """Keys, one after the other: "Tab", "Return", "ctrl+k"."""
        for key in keys:
            *held, last = key.split("+")
            self.hands.key(last, *held)
            time.sleep(0.05)

    def type(self, text):
        self.hands.type(text)
        time.sleep(0.05)

    # ---- what came of it ----

    @staticmethod
    def asked(op=None):
        """What the service was asked to do since the test began."""
        try:
            said = [json.loads(line) for line in (RUN / "asked").read_text().splitlines()]
        except FileNotFoundError:
            return []
        for request in said:
            request.pop("id", None)
        return [r for r in said if op in (None, r["op"])]

    def will_ask(self, op, timeout=3, **fields):
        """Waits for the service to be asked that, with these fields among the others."""
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            for request in self.asked(op):
                if fields.items() <= request.items():
                    return request
            time.sleep(0.05)
        raise AssertionError(f"the service was not asked to {op} with {fields}: {self.asked()}")

    def start_over(self, there="New seat"):
        """The first page (which has a button called `there`), the household as it was."""
        with socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET) as s:
            s.connect(os.environ["HYPRSEAT_SOCKET"])
            s.send(b'{"op": "again"}')
            s.recv(1 << 16)
        (RUN / "asked").unlink(missing_ok=True)
        self.ipc("close")
        self.ipc("window", "seats")
        self.see(there, "push button")


class Interface(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.ui = Ui()
        cls.addClassCleanup(cls.ui.close)

    def start_over(self):
        self.ui.start_over()

    def setUp(self):
        self.addCleanup(self.show_failure)
        self.start_over()

    def show_failure(self):
        result = self._outcome.result  # there is no public way to ask
        if any(t is self for t, _ in result.errors + result.failures):
            name = OUT / self.id().rpartition(".")[2]
            subprocess.run(["grim", f"{name}.png"], check=False)
            Path(f"{name}.txt").write_text("\n".join(map(str, self.ui.things())) + "\n\nasked: " + json.dumps(self.ui.asked()) + "\n")


@unittest.skipIf(os.environ.get("SHOT_AS"), "the session is somebody else's")
class Admin(Interface):
    """Whoever the computer belongs to."""

    def test_stopping_a_seat_asks_first_and_esc_changes_nothing(self):
        ui = self.ui
        ui.click("Open tv")
        ui.click("Stop", "push button")
        ui.see("Stop tv?", "alert message")
        ui.press("Escape")
        ui.gone("Stop tv?", "alert message")
        self.assertEqual(ui.asked("stop"), [])
        ui.click("Stop", "push button")
        ui.click("Ask and stop")
        self.assertEqual(ui.will_ask("stop", seat="tv")["grace"], 60)

    def test_everything_a_person_can_use_has_a_name(self):
        nameless = []
        for page in ("seats", "screens", "devices", "drives", "setups", "people", "system", "settings"):
            self.ui.ipc("window", page)
            time.sleep(0.6)
            nameless += [f"{page}: {t}" for t in self.ui.things() if t.role in USED and not t.name.strip()]
        self.assertEqual(nameless, [])


@unittest.skipUnless(os.environ.get("SHOT_AS"), "the session is the admin's")
class SeatUser(Interface):
    """Whoever is signed in at a seat (giulia, at tv): they see their own seat, and change little."""

    def start_over(self):
        self.ui.start_over("Open your seat")

    def test_sees_no_admin_page(self):
        there = {t.name for t in self.ui.things() if t.role == "push button"}
        self.assertLessEqual({"Seats", "Drives", "Settings"}, there)
        self.assertFalse(there & {"Screens", "Devices", "Setups", "People", "System", "New seat"})

    def test_of_the_others_sees_only_whether_they_are_free(self):
        said = " ".join(f"{t.name} {t.about}" for t in self.ui.things())
        self.assertIn("In use", said)
        for theirs in ("marco", "sara", "elena", "LG 27GL850", "Epson projector"):
            self.assertNotIn(theirs, said)


if __name__ == "__main__":
    unittest.main(verbosity=2)
