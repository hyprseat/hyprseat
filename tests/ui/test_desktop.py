"""What the interface brings to the desktop it runs in: its shortcuts, the service's notices (test.sh)."""

import json
import os
import socket
import time

from person import RUN, Interface, run


class Desktop(Interface):

    @staticmethod
    def until(what, timeout=4):
        until = time.monotonic() + timeout
        while not what():
            if time.monotonic() > until:
                return False
            time.sleep(0.05)
        return True

    # ---- the window ----

    def test_the_window_fits_a_small_screen(self):
        ui = self.ui
        window = lambda: next((c for c in json.loads(run("hyprctl", "-j", "clients")) if c["title"] == "Hyprseat"), None)
        was = json.loads(run("hyprctl", "-j", "monitors"))[0]
        mode = lambda size, scale: run("hyprctl", "eval", f'hl.monitor({{ output = "{was["name"]}", mode = "{size}", position = "0x0", scale = "{scale}" }})')
        self.addCleanup(lambda: self.until(lambda: json.loads(run("hyprctl", "-j", "monitors"))[0]["width"] == was["width"]))
        self.addCleanup(mode, f"{was['width']}x{was['height']}@60", was["scale"])
        # as wide as a page wants it, on a screen with room
        self.assertEqual(window()["size"], [1120, 780])
        for size, scale, wide, high in (("1024x768", 1, 1024, 768), ("1920x1080", 1.5, 1280, 720)):
            with self.subTest(screen=size, scale=scale):
                ui.ipc("close")
                self.assertTrue(self.until(lambda: not window()))
                mode(size + "@60", scale)
                self.assertTrue(self.until(lambda: json.loads(run("hyprctl", "-j", "monitors"))[0]["width"] == int(size.split("x")[0])))
                ui.ipc("window", "seats")
                self.assertTrue(self.until(window))
                (x, y), (w, h) = window()["at"], window()["size"]
                self.assertTrue(x >= 0 and y >= 0 and x + w <= wide and y + h <= high, (x, y, w, h))
                self.assertTrue(w >= 880 and h >= 600, (w, h))

    def test_two_admins_with_their_own_colours_do_not_answer_one_another(self):
        """The seats' colours turn from the main desktop's: two of them signed in at once, each with theirs,
        and the last who said it has it."""
        ui = self.ui
        ui.household("policy-edit", by="elena", name="marta", role="admin", add=True)
        mine = ui.will_ask("settings")["hue"]
        ui.household("settings", by="marta", hue=(mine + 100) % 360)
        time.sleep(2.5)
        self.assertEqual([r["hue"] for r in ui.asked("settings")], [mine])

    # ---- the shortcuts ----

    def binds(self):
        """What each key of Super+Alt does, as the compositor has it."""
        found = {}
        for b in json.loads(run("hyprctl", "-j", "binds")):
            if b["modmask"] == 64 + 8:
                found.setdefault(b["key"].upper(), []).append(b["description"])
        return found

    def test_a_shortcut_somebody_elses_bind_has_is_left_to_it(self):
        ui = self.ui
        self.assertTrue(self.until(lambda: {"P", "H"} <= self.binds().keys()), self.binds())
        ours = self.binds()
        ui.ipc("set", "piece_keys", "false")
        self.addCleanup(ui.ipc, "set", "piece_keys", "true")
        self.assertTrue(self.until(lambda: self.binds() == {}), self.binds())
        run("hyprctl", "eval", 'MINE = hl.bind("SUPER + ALT + P", hl.dsp.exec_cmd("true"), { description = "Mine" })')
        self.addCleanup(run, "hyprctl", "eval", "MINE:remove()")
        ui.ipc("set", "piece_keys", "true")
        self.assertTrue(self.until(lambda: "H" in self.binds()), self.binds())
        self.assertEqual(self.binds(), {"P": ["Mine"], "H": ours["H"]})
        ui.ipc("window", "settings")
        ui.see("Settings", "heading")
        # further down the page
        for _ in range(5):
            if ui.find("Taken"):
                break
            ui.press("Page_Down")
            time.sleep(0.3)
        ui.see("Taken")

    # ---- the notices, as the desktop's own notifications ----

    def test_a_files_name_is_shown_as_it_is(self):
        ui = self.ui
        plain = RUN / "plain-notifications"
        self.addCleanup(plain.unlink, missing_ok=True)

        def said(name):
            ui.household("notice", kind="eject-request", device="3-6:0951:1666", name="KINGSTON", by="elena", files=[name])
            before = len(self.shown)
            self.assertTrue(self.until(lambda: len(ui.asked("notify")) > before), "nothing was shown")
            self.shown = ui.asked("notify")
            return self.shown[-1]["body"]

        self.shown = []
        # markup to most notification daemons
        self.assertIn("R&amp;B &lt;live&gt;.mp3", said("R&B <live>.mp3"))
        plain.touch()
        self.assertIn("R&B <live>.mp3", said("R&B <live>.mp3"))
        # a name with nothing of the kind in it needs no question
        asked = len(ui.asked("busctl"))
        self.assertEqual(asked, 2)
        self.assertIn("You have thesis.odt open.", said("thesis.odt"))
        self.assertEqual(len(ui.asked("busctl")), asked)

    # ---- the notices, where no notification daemon shows them ----

    @staticmethod
    def service(op, **what):
        with socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET) as s:
            s.connect(os.environ["HYPRSEAT_SOCKET"])
            s.send(json.dumps({"op": op, **what}).encode())
            return json.loads(s.recv(1 << 16))

    def layers(self):
        return [layer["namespace"] for screen in json.loads(run("hyprctl", "-j", "layers")).values()
                for layer in sum(screen["levels"].values(), [])]

    def notice(self):
        """One comes: a stick of theirs is ejected."""
        nobody = RUN / "no-notifications"
        nobody.touch()
        self.addCleanup(nobody.unlink)
        for op in ("mount", "eject"):
            self.assertTrue(self.service(op, device="3-6:0951:1666")["ok"])

    def test_a_notice_shows_and_goes_at_a_click(self):
        ui = self.ui
        self.notice()
        ui.see("You can unplug Kingston DataTraveler", "alert message")
        self.assertIn("hyprseat-notice", self.layers())
        # what is typed still goes where it went
        ui.press("ctrl+k")
        ui.type("sett")
        self.assertEqual(ui.focused().role, "text")
        ui.click("You can unplug Kingston DataTraveler", "alert message")
        ui.gone("You can unplug Kingston DataTraveler")
        self.assertNotIn("hyprseat-notice", self.layers())

    def test_a_notice_waits_while_the_panel_is_open(self):
        ui = self.ui
        ui.ipc("panel")
        self.assertTrue(self.until(lambda: "hyprseat-panel" in self.layers()))
        self.notice()
        time.sleep(1)
        self.assertNotIn("hyprseat-notice", self.layers())
        ui.ipc("panel")
        ui.see("You can unplug Kingston DataTraveler", "alert message")
        ui.click("You can unplug Kingston DataTraveler", "alert message")
        ui.gone("You can unplug Kingston DataTraveler")
