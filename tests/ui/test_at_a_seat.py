"""The interface for whoever is signed in at a seat (giulia, at tv): they see their own seat, and change
little (test.sh)."""

import unittest

from person import Interface


class AtASeat(Interface):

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

    def test_drives_are_your_seats(self):
        self.ui.ipc("window", "drives")
        self.ui.see("SanDisk Ultra")
        said = " ".join(f"{t.name} {t.about}" for t in self.ui.things())
        for mains in ("WD Elements", "Kingston DataTraveler", "your desktop opens it"):
            self.assertNotIn(mains, said)

    def test_a_service_with_no_room_for_you_says_so(self):
        why = "You have too many connections to the service: close some first"
        self.ui.household("full", seconds=5)
        self.ui.see(why)
        # it comes back by itself
        self.ui.gone(why, timeout=10)

    STICK = "1-4.4:0781:5581"

    def my_stick(self, **now):
        """Your stick is found to be so, and you look in the panel."""
        self.ui.household("drive", device=self.STICK, now=now)
        self.ui.ipc("close")
        self.ui.ipc("panel")

    def test_your_stick_opens_whatever_its_name_has_in_it(self):
        of = lambda name: {"label": name, "doors": [{"user": "giulia", "path": f"/run/media/giulia/{name}", "readonly": False}]}
        self.my_stick(**of("FOTO #1"))
        self.ui.click("Open", "push button")
        self.ui.will_ask("open", what="file:///run/media/giulia/FOTO%20%231")
        self.ui.household("drive", device=self.STICK, now=of("50% off?"))
        self.ui.ipc("window", "drives")
        self.ui.click("Open", "push button")
        self.ui.will_ask("open", what="file:///run/media/giulia/50%25%20off%3F")

    def test_the_panel_says_when_your_stick_does_not_open(self):
        self.my_stick(problem="failed", size=None, used=None)
        self.ui.see(lambda name: name.startswith("It does not open: it may need a repair"))
        self.assertEqual(self.ui.find("Eject"), [])

    def test_the_panel_says_when_your_stick_is_only_to_be_read(self):
        self.my_stick(readonly=True, used=1_000_000_000)
        self.ui.see("Read only · 32\u00a0GB · 31\u00a0GB free")

    def test_the_panel_says_which_volume_of_your_stick(self):
        self.ui.household("drive", device=self.STICK, now={}, more={"dev": "/dev/sdb2", "fstype": "apfs", "label": "",
                                                                   "problem": "unknown"})
        self.ui.ipc("close")
        self.ui.ipc("panel")
        self.ui.see(lambda name: name.startswith("SANDISK · 32"))
        self.ui.see("sdb2")

    def test_a_stick_that_does_not_open_shared_with_your_seat_is_in_the_panel_too(self):
        kingston = "3-6:0951:1666"
        self.ui.household("drive", device=kingston, now={"problem": "failed", "size": None, "used": None, "ejected": []})
        self.ui.ipc("close")
        self.ui.ipc("panel")
        self.ui.see("SanDisk Ultra")
        self.assertEqual(self.ui.find("Kingston DataTraveler"), [])
        self.ui.household("share", by="elena", device=kingston, **{"with": ["seat0", "tv:ro"]})
        self.ui.see("Kingston DataTraveler")
        self.ui.see(lambda name: name.startswith("It does not open: it may need a repair"))

    def test_your_side_of_a_shared_one_is_ejected_whatever_keeps_it_from_being_written_on(self):
        kingston = "3-6:0951:1666"
        self.ui.household("share", device=kingston, **{"with": ["seat0", "tv:ro"]})
        # (the main seat has it open still, which is not for you to know)
        door = {"user": "elena", "path": "/run/media/elena/KINGSTON", "readonly": True}
        self.ui.household("drive", device=kingston, now={"problem": "unclean", "doors": [door], "ejected": ["giulia"]})
        self.ui.press("ctrl+k")
        self.ui.see("Search")
        self.ui.type("kingston")
        self.assertEqual(self.ui.see("Kingston DataTraveler", "list item").about, "Ejected: it can be unplugged")

    def test_unlocking_says_when_what_is_in_it_does_not_open(self):
        self.my_stick(locked=True, fstype="crypto_LUKS", label="", used=None)
        self.ui.see("Encrypted, locked")
        self.ui.household("drive", device=self.STICK, now={"problem": "unknown", "inside": "apfs"})
        said = lambda name: name.startswith("The passphrase was right. Hyprseat does not open this kind of drive (apfs)")
        self.ui.see(said)
        self.ui.click("Unlock…", "push button")
        self.ui.see("Unlock SanDisk Ultra")
        self.ui.gone(said)  # (the panel closes)
        self.ui.type("prova")
        self.ui.press("Return")
        self.ui.see(said)
        self.ui.see("Unlock SanDisk Ultra")

    def test_your_stick_that_does_not_open_is_yours_to_format(self):
        self.ui.household("drive", device=self.STICK, now={"problem": "failed", "size": None, "used": None})
        self.ui.ipc("window", "drives")
        self.ui.see(lambda name: "Formatting erases what is on it" in name)
        self.ui.click("Format…", "push button")
        self.ui.see("Format SanDisk Ultra")
