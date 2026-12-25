"""The drives at the seats, for whoever the computer belongs to (test.sh)."""

import json
import time
import unittest

from person import Interface, run

STICK = "1-4.4:0781:5581"  # tv has all of its hub
DISK = "3-5:1058:25a2"  # the main seat's and, to read, studio's
OTHERS = "3-6:0951:1666", "2-5:0781:5583", "3-3:18a5:0302", "3-7:090c:1000", "5-3.2:0951:1666"
READER = "3-10:05e3:0749"
HUB, ON_IT = "3-10:05e3:0610", "3-10.1:0951:1666"


def disk(seq, size=32_000_000_000):
    return {"seq": seq, "size": size}


def door(user, name, **more):
    return {"user": user, "path": f"/run/media/{user}/{name}", "readonly": False, **more}


def volume(device, dev, name, *doors):
    return {"device": device, "dev": dev, "fstype": "vfat", "label": name, "size": 32_000_000_000, "used": 1_000_000_000,
            "ejected": [], "doors": list(doors)}


class Drives(Interface):
    def drives(self):
        self.ui.ipc("window", "drives")
        self.ui.see("Drives", "heading")

    def only(self, devices, media=()):
        """These drives and no other, so that the page needs no scrolling."""
        self.ui.household("set", devices={**dict.fromkeys((STICK, DISK, *OTHERS)), **devices}, media=media)

    def says(self, words):
        return self.ui.see(lambda name: words in name)

    def said(self, words):
        return self.ui.find(lambda name: words in name)


class Formatting(Drives):
    def setUp(self):
        super().setUp()
        # a stick is formatted once nobody has anything open there
        self.ui.household("close-files", device=STICK, user="giulia")

    def ask_to_format(self, device=STICK, name="SanDisk Ultra"):
        self.ui.ipc("window", "drives")
        self.ui.ipc("dialog", "format", json.dumps({"device": device, "name": name}))
        self.ui.see(f"Format {name}", "alert message")

    def cannot_yet(self, why):
        self.says(why)
        self.ui.click("Erase and format")
        self.assertEqual(self.ui.asked("format"), [])

    def test_says_which_stick_and_erases_that_one(self):
        self.ask_to_format()
        self.ui.see("32\u00a0GB · USB 1-4.4 · SANDISK")
        self.ui.click("Erase and format")
        self.assertIsInstance(self.ui.will_ask("format", device=STICK, fs="exfat").get("disk"), int)
        self.ui.gone("Format SanDisk Ultra", "alert message")

    def test_another_stick_in_its_place_is_not_erased(self):
        self.ask_to_format()
        self.ui.household("set", devices={STICK: {"disks": [disk(90)]}})
        self.cannot_yet("another one is in its place: nothing was erased")
        self.ui.click("Cancel")
        self.ui.gone("Format SanDisk Ultra", "alert message")

    def test_a_stick_just_plugged_in_is_waited_for(self):
        self.ui.household("set", devices={STICK: {"disks": []}})
        self.ask_to_format()
        self.cannot_yet("not ready yet")
        self.ui.household("set", devices={STICK: {"disks": [disk(90)]}})
        self.ui.see("32\u00a0GB · USB 1-4.4 · SANDISK")
        self.assertEqual(self.said("not ready"), [])
        self.ui.click("Erase and format")
        self.ui.will_ask("format", device=STICK, disk=90)

    def test_a_reader_is_formatted_with_one_card_in_it(self):
        reader = {"name": "Card Reader", "kinds": ["storage"], "seat": "tv"}
        self.only({READER: {**reader, "disks": [disk(90, 0), disk(91, 0)]}})
        self.drives()
        self.says("USB 3-10 · tv: there is no card in it")
        self.assertEqual(self.said("Format"), [])
        self.ask_to_format(READER, "Card Reader")
        self.cannot_yet("There is no card in it.")
        self.ui.household("set", devices={READER: {"disks": [disk(92), disk(93, 16_000_000_000)]}})
        self.cannot_yet("There is more than one card in it")
        self.ui.household("set", devices={READER: {"disks": [disk(94, 0), disk(93, 16_000_000_000)]}})
        self.ui.see("16\u00a0GB · USB 3-10")
        self.ui.click("Erase and format")
        self.ui.will_ask("format", device=READER, disk=93)

    def test_pulled_out_while_it_is_formatted_it_is_said_to_be_erased(self):
        self.ui.household("set", formatting=60)
        self.ask_to_format()
        self.ui.click("Erase and format")
        self.ui.will_ask("format", device=STICK)
        self.ui.household("set", devices={STICK: None}, formatting=0.1)
        self.says("it is erased, format it again")
        self.assertEqual(self.said("nothing was erased"), [])
        self.ui.click("Erase and format")
        self.assertEqual(len(self.ui.asked("format")), 1)

    def test_it_stays_until_it_is_done_and_what_went_wrong_is_said_anyway(self):
        self.ui.household("set", formatting=60)
        self.ask_to_format()
        self.ui.click("Erase and format")
        dialog = self.ui.see("Formatting…", "push button")
        self.ui.press("Escape")
        # beside it: the window's corner
        left, top = self.ui.origin(dialog.window)
        self.ui.hands.move(left + 12, top + 12)
        self.ui.hands.click()
        self.ui.see("Formatting…", "push button")
        self.assertEqual(self.ui.where().split(), ["drives", "format"])
        self.ui.household("set", formatting=0.1)
        self.ui.gone("Format SanDisk Ultra", "alert message")
        # and once it may, both do
        self.ask_to_format()
        self.ui.press("Escape")
        self.ui.gone("Format SanDisk Ultra", "alert message")
        # gone with its page: a snack says it
        self.ui.household("set", formatting=60)
        self.ask_to_format()
        self.ui.click("Erase and format")
        self.ui.see("Formatting…", "push button")
        self.drives()
        self.ui.household("set", devices={STICK: None}, formatting=0.1)
        self.says("SanDisk Ultra: it was taken out")
        self.ui.ipc("dialog", "keys", "")
        self.ui.press("Escape")
        self.assertEqual(self.ui.where(), "drives")

    def test_tab_goes_to_its_name_too(self):
        self.ask_to_format()
        for _ in range(8):
            self.ui.press("Tab")
            if (at := self.ui.focused()) and at.name == "Its name":
                break
        else:
            self.fail("Tab does not go there")
        self.ui.type("FOTO")
        self.ui.press("Tab", "Tab", "Return")
        self.ui.will_ask("format", device=STICK, label="FOTO")


class Sharing(Drives):
    def hub(self):
        """A stick on a hub that the main seat and studio have."""
        self.only({HUB: {"name": "Desk hub", "kinds": ["hub"], "hub": True}, ON_IT: {"name": "DataTraveler", "kinds": ["storage"]}},
                  [volume(ON_IT, "/dev/sdf1", "FOTO", door("elena", "FOTO"), door("marco", "FOTO"))])
        self.ui.household("share", device=HUB, **{"with": ["seat0", "studio"]})
        self.drives()

    def test_a_stick_shared_with_its_hub_stops_being_shared_with_it(self):
        self.hub()
        self.ui.click("Stop sharing")
        self.ui.will_ask("share", device=HUB, **{"with": ["seat0"]})
        self.ui.see("Desk hub no longer shared with studio")

    def test_the_shares_of_a_stick_on_a_shared_hub_are_the_hubs(self):
        self.hub()
        self.ui.click("Shares…")
        self.ui.see("Share Desk hub", "dialog")
        self.ui.click("studio", within="Share Desk hub")
        self.ui.click("Share", "push button", within="Share Desk hub")
        self.ui.will_ask("share", device=HUB, **{"with": ["seat0"]})
        self.ui.see("Desk hub shared")

    def test_a_stick_a_seat_has_with_its_hub_is_not_shared_by_itself(self):
        self.only({STICK: {}})
        self.drives()
        self.ui.see("Eject anyway…")
        self.assertEqual(self.said("Share"), [])
        # sara's own is
        self.only({OTHERS[2]: {"name": "Verbatim Store 'n' Go", "kinds": ["storage"], "seat": "guest"}},
                  [volume(OTHERS[2], "/dev/sdg1", "VERBATIM", door("sara", "VERBATIM"))])
        self.ui.click("Share…")
        self.ui.see("Share Verbatim Store 'n' Go", "dialog")

    def test_eject_anyway_says_all_that_closes(self):
        written = [{"program": "gimp", "pid": 4712, "path": "/run/media/giulia/DCIM/a.jpg"}]
        self.only({READER: {"name": "Card Reader", "kinds": ["storage"], "seat": "tv"}},
                  [volume(READER, "/dev/sdf1", "MUSIC", door("giulia", "MUSIC")),
                   volume(READER, "/dev/sdg1", "DCIM", door("giulia", "DCIM", open=written))])
        self.drives()
        # the first card's, with nothing of anyone's open
        self.assertGreater(self.ui.see("/run/media/giulia/DCIM").box[1], self.ui.see("/run/media/giulia/MUSIC").box[1])
        self.ui.point(min(self.ui.find("Eject anyway…"), key=lambda t: t.box[1]))
        self.ui.hands.click()
        self.ui.see("Eject Card Reader for everyone?", "alert message")
        self.says("All that is on it closes: MUSIC and DCIM. giulia still have files open there")
        self.ui.click("Eject", "push button")
        self.ui.will_ask("eject", device=READER, user="giulia", force=True)
        time.sleep(0.3)
        self.assertEqual(len(self.ui.asked("eject")), 1)


class SmallWindow(Drives):
    def test_every_button_stays_in_the_window(self):
        """The narrowest window, the largest text, the longest words: with every drive there may be."""
        for key, value, then in (("size", "115", "100"), ("language", "it", "en")):
            self.ui.ipc("set", key, value)
            self.addCleanup(self.ui.ipc, "set", key, then)
        self.ui.ipc("window", "drives")
        page = self.ui.see("Unità", "heading")

        def resize(width, height):
            run("hyprctl", "dispatch", f'hl.dsp.window.resize({{ x = {width}, y = {height}, window = "title:^Hyprseat$" }})')

        self.addCleanup(resize, *page.window.box[2:])
        # high enough to need no scrolling
        resize(880, 3000)
        for word in ("Formatta…", "Riapri", "Sblocca…", "Smetti di condividere"):
            self.ui.see(word, "push button")
        things = [t for t in self.ui.things() if t.window]
        wide = things[0].window.box[2]
        self.assertEqual(wide, 880)
        self.assertEqual([str(t) for t in things if not 0 <= t.box[0] <= t.box[0] + t.box[2] <= wide], [])
        # and none over another
        buttons = [t for t in things if t.role == "push button"]
        for t in buttons:
            x, y, w, h = t.box
            over = [str(o) for o in buttons if o is not t and x < o.box[0] + o.box[2] and o.box[0] < x + w
                    and y < o.box[1] + o.box[3] and o.box[1] < y + h]
            self.assertEqual(over, [], str(t))


class NotOpening(Drives):
    """A drive that opens badly, or not at all: why, and what one can do."""

    def found(self, **how):
        self.ui.ipc("window", "drives")
        self.ui.see("/run/media/giulia/SANDISK")
        self.ui.household("drive", device=STICK, now=how)

    def shut(self, **how):
        self.found(size=None, used=None, **how)

    def says(self, *words):
        return self.ui.see(lambda name: all(w in name for w in words))

    def on_its_card(self):
        """What is there on the stick's card: the first, above the next drive's name."""
        below = self.ui.see("WD Elements").box[1]
        return {t.name for t in self.ui.things() if t.box[1] < below}

    def test_one_not_ejected_elsewhere_is_only_to_be_read(self):
        self.found(problem="unclean")
        self.says("Read only", "not ejected", "repair it", "fsck")
        self.ui.see("/run/media/giulia/SANDISK")
        self.assertEqual(self.ui.find(lambda name: "Formatting erases" in name), [])
        # (ejecting one there again does not help Windows' own)
        self.ui.household("drive", device=STICK, now={"fstype": "ntfs"})
        self.says("Read only", "check it on Windows", "ntfsfix -d")

    def test_one_that_does_not_open_can_be_moved_not_shared(self):
        saras = OTHERS[2]
        self.only({saras: {"name": "Verbatim Store 'n' Go", "kinds": ["storage"], "seat": "guest"}},
                  [volume(saras, "/dev/sdg1", "VERBATIM", door("sara", "VERBATIM"))])
        self.drives()
        self.ui.see("Eject anyway…")
        buttons = lambda: {t.name for t in self.ui.things()} & {"Share…", "Eject anyway…", "Format…", "Move"}
        self.assertEqual(buttons(), {"Share…", "Eject anyway…", "Format…"})
        self.ui.household("drive", device=saras, now={"problem": "failed", "size": None, "used": None})
        self.says("does not open", "repair")
        self.assertEqual(buttons(), {"Format…", "Move"})
        self.ui.click("Move", "push button")
        # (after the main seat)
        self.ui.see("tv", "menu item")
        self.ui.press("Down", "Down", "Return")
        self.ui.will_ask("assign", device=saras, seat="tv")

    def test_what_formatting_does_not_help_does_not_offer_it(self):
        self.shut(problem="failed")
        self.says("does not open", "repair")
        for problem, words in (("held", ("a program still has it open",)), ("restart", ("Restart the computer",)),
                               ("protected", ("write-protected", "lock switch"))):
            self.ui.household("drive", device=STICK, now={"problem": problem})
            self.says(*words)
            self.assertEqual({name for name in self.on_its_card() if "Format" in name}, set(), problem)

    def test_one_where_nothing_is_recognised_is_not_called_empty(self):
        self.shut(problem="unrecognised", fstype="", label="")
        self.says("recognises nothing on it", "encrypted", "Formatting erases what is on it")
        self.ui.household("drive", device=STICK, now={"problem": "missing", "fstype": "btrfs"})
        self.says("does not open", "several disks")

    def test_the_volumes_of_one_stick_are_told_apart(self):
        self.ui.ipc("window", "drives")
        self.ui.see("Stick · USB 1-4.4, on the hub of tv")
        self.ui.household("drive", device=STICK, now={}, more={"dev": "/dev/sdb2", "fstype": "apfs", "label": "",
                                                              "problem": "unknown"})
        self.ui.see("Stick · SANDISK · USB 1-4.4, on the hub of tv")
        self.ui.see("Stick · sdb2 · USB 1-4.4, on the hub of tv")
        self.says("does not open this kind of drive", "apfs", "Formatting erases the whole stick")

    def test_the_seats_page_and_the_search_say_it_too(self):
        self.ui.ipc("seat", "tv")
        self.ui.see(lambda name: name.startswith("Open for giulia · 12"))
        self.ui.household("drive", device=STICK, now={"readonly": True})
        self.says("Open for giulia · Read only · 12")
        self.ui.household("drive", device=STICK, now={"problem": "failed", "size": None, "used": None})
        self.ui.see("It does not open")
        self.ui.press("ctrl+k")
        self.ui.see("Search")
        self.ui.type("sandisk")
        self.assertEqual(self.ui.see("SanDisk Ultra", "list item").about, "It does not open")

    def test_one_only_to_be_read_does_not_say_that_it_does_not_open_once_it_is_ejected(self):
        self.ui.ipc("main")
        self.ui.point(self.ui.see("Kingston DataTraveler"))
        self.ui.hands.scroll(3)
        self.ui.see("Ejected: it can be unplugged · 1.9\u00a0GB used of 16\u00a0GB")
        self.ui.household("drive", device="3-6:0951:1666", now={"problem": "unclean", "used": 2_000_000_000})
        self.ui.see("Ejected: it can be unplugged · 2\u00a0GB used of 16\u00a0GB")
        self.ui.press("ctrl+k")
        self.ui.see("Search")
        self.ui.type("kingston")
        self.assertEqual(self.ui.see("Kingston DataTraveler", "list item").about, "Ejected: it can be unplugged")

    def test_one_that_needs_a_repair_says_so(self):
        self.shut(problem="failed")
        self.says("does not open", "repair", "erases what is on it")
        self.ui.gone("/run/media/giulia/SANDISK")

    def test_one_of_another_kind_is_not_called_empty(self):
        self.found(problem="unknown", fstype="hfsplus", label="MAC", used=None)
        self.says("does not open this kind of drive", "hfsplus", "erases what is on it")
        self.assertEqual(self.ui.find(lambda name: "not formatted" in name), [])


if __name__ == "__main__":
    unittest.main()
