"""The seats, for whoever the computer belongs to: making, changing and stopping them (test.sh)."""

import time
import unittest

from person import USED, Interface


class Seats(Interface):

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

    def test_a_seat_that_did_not_start_by_itself_is_told_whatever_the_seats_are(self):
        # (the notices to the seats are off: this one is for who set it up)
        self.ui.household("settings", notices=False)
        self.ui.household("notice", kind="shared", name="WD")
        self.ui.household("notice", kind="not-started", seat="tv", name="Evening", reason="HDMI-A-1 is not connected")
        self.ui.will_ask("notify", title="tv did not start by itself", body="Setup Evening: HDMI-A-1 is not connected")
        self.assertEqual(len(self.ui.asked("notify")), 1)

    def test_everything_a_person_can_use_has_a_name(self):
        nameless = []
        for page in ("seats", "screens", "devices", "drives", "setups", "people", "system", "settings"):
            self.ui.ipc("window", page)
            time.sleep(0.6)
            nameless += [f"{page}: {t}" for t in self.ui.things() if t.role in USED and not t.name.strip()]
        self.assertEqual(nameless, [])
