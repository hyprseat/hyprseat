"""The devices, for whoever the computer belongs to: the Bluetooth ones paired with it that are off, and
what becomes of one a seat is given (test.sh)."""

import json
import os
import socket

from person import Interface

KEYBOARD, NAMESAKE, MOUSE = (f"bt:00:11:22:33:44:{n}" for n in ("55", "77", "66"))


def ask(op, **fields):
    with socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET) as s:
        s.settimeout(10)
        s.connect(os.environ["HYPRSEAT_SOCKET"])
        s.send(json.dumps({"op": op, **fields}).encode())
        return json.loads(s.recv(1 << 16))


def put(id, name, kinds, **more):
    """One more device, or that one as it is from now, as the service lists it."""
    ask("put-device", device={"id": id, "name": name, "kinds": kinds, "present": False, **more})


class Devices(Interface):

    def look_for(self, text):
        """The devices page, with only the rows that have this in them."""
        self.ui.ipc("window", "devices")
        self.ui.click("Name, port or seat")
        self.ui.press("ctrl+a")
        self.ui.type(text)

    def reach(self, name, role):
        """Tab until that has the keyboard, then the space bar. (The new seat's dialog says where its things
        are from its own corner: the pointer would miss them.)"""
        for _ in range(60):
            thing = self.ui.focused()
            if thing and (thing.name, thing.role) == (name, role):
                return self.ui.press("space")
            self.ui.press("Tab")
        self.fail(f"Tab does not reach the {role} called {name!r}")

    def test_one_that_is_off_goes_to_a_seat_before_it_is_turned_on(self):
        ui = self.ui
        self.look_for("test keyboard")
        ui.see("Off")
        ui.click("Move", "push button")
        ui.see("tv", "menu item")
        ui.press("Down", "Return")
        ui.will_ask("assign", device=KEYBOARD, seat="tv")
        ui.see("goes to tv when you turn it on")
        ui.see("Off")

    def test_two_of_the_same_name_are_told_apart_by_their_address(self):
        ui = self.ui
        self.look_for("test keyboard")
        ui.see("Bluetooth")
        put(NAMESAKE, "Test Keyboard", ["keyboard"])
        ui.see("Bluetooth 00:11:22:33:44:55")
        ui.see("Bluetooth 00:11:22:33:44:77")
        self.look_for("44:77")
        ui.gone("Bluetooth 00:11:22:33:44:55")
        ui.see("Bluetooth 00:11:22:33:44:77")
        # and in the search, which moves one without its page
        ui.press("ctrl+k")
        ui.type("test keyboard")
        ui.see("Move Test Keyboard", "list item")
        self.assertEqual([t.about for t in ui.find("Move Test Keyboard", "list item")],
                         ["Bluetooth 00:11:22:33:44:55 · Now at Main", "Bluetooth 00:11:22:33:44:77 · Now at Main"])
        ui.press("Down", "Return")
        ui.see("Bluetooth 00:11:22:33:44:77", within="Move Test Keyboard")

    def test_a_seat_with_a_keyboard_that_is_off_says_when_it_works(self):
        ui = self.ui
        # whoever is at the stand-in moves or presses all that is free, one after the other: of that, one mouse
        for d in ask("devices")["devices"]:
            if d["present"] and not d["seat"] and d["name"] != "Logitech MX Master 3S":
                put(**{**d, "selectable": False})
        ui.click("New seat", "push button")
        ui.see("New seat", "dialog")
        self.reach("BenQ GW2480, Free", "check box")
        self.reach("Next", "push button")
        self.reach("Choose from a list", "push button")
        self.reach("Test Keyboard", "check box")
        for _ in range(3):
            self.reach("Next", "push button")
        ui.see(lambda name: "Test Keyboard (off)" in name)
        self.reach("Start", "push button")
        asked = ui.will_ask("start")
        self.assertIn(KEYBOARD, asked["devices"])
        ui.see(lambda name: name.endswith("Test Keyboard works once it is turned on."), timeout=10)
        put(KEYBOARD, "Test Keyboard", ["keyboard"], seat=asked["seat"], present=True)
        ui.see(lambda name: name.endswith("Keyboard and mouse already work."))

    def test_a_seats_one_that_is_not_paired_any_more_can_be_forgotten(self):
        ui = self.ui
        put(MOUSE, "Test Mouse", ["pointer"], seat="guest", unpaired=True)
        self.look_for("test mouse")
        ui.see("Not paired")
        ui.see("goes back to guest once it is paired again")
        ui.click("Forget")
        ui.will_ask("assign", device=MOUSE, seat=None)

    def test_the_main_seats_last_one_stays_also_when_it_is_off(self):
        ui = self.ui
        put(KEYBOARD, "Test Keyboard", ["keyboard"], selectable=False, last="keyboard")
        self.look_for("test keyboard")
        ui.see("Stays here")
        ui.see("Off")
        self.assertEqual(ui.find("Move", "push button"), [])
