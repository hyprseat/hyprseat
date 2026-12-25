"""The setups, for whoever the computer belongs to: what putting one back asks first (test.sh)."""

from person import Interface


class Setups(Interface):

    def apply(self, setup):
        """Presses the button of that setup: the first one under its name."""
        ui = self.ui
        ui.ipc("window", "setups")
        under = ui.see(setup).box[1]
        ui.point(min((b for b in ui.find("Apply", "push button") if b.box[1] > under), key=lambda b: b.box[1]))
        ui.hands.click()

    def applied(self):
        return [r["name"] for r in self.ui.asked("setup-apply") if not r.get("plan")]

    def test_a_setup_that_stops_somebodys_seat_asks_first_and_says_whose(self):
        ui = self.ui
        self.apply("Homework")
        ui.see("Apply Homework?", "alert message")
        said = ui.see(lambda t: "is in." in t).name
        self.assertIn("tv stops: giulia is in.", said)
        self.assertIn("guest stops: sara is in.", said)
        # marco's and the empty one are in the setup as they are
        self.assertNotIn("marco", said)
        self.assertNotIn("kids", said)
        ui.press("Escape")
        ui.gone("Apply Homework?")
        self.assertEqual(self.applied(), [])
        self.apply("Homework")
        ui.click("Apply", "push button", within="Apply Homework?")
        ui.see("Homework applied")
        self.assertEqual(self.applied(), ["Homework"])

    def test_what_runs_now_is_saved_as_it_is_offered(self):
        ui = self.ui
        ui.ipc("window", "setups")
        ui.click("Save what runs now")
        ui.click("Evening, Homework…", "text")
        # a name the service refuses stays there, to be corrected
        ui.type("x" * 41)
        ui.click("Save", "push button")
        ui.will_ask("setup-save", name="x" * 41)
        ui.see(lambda t: "bad setup name" in t)
        ui.click("Evening, Homework…", "text")
        ui.press("ctrl+a")
        ui.type("Movie night")
        ui.click("Save", "push button")
        ui.see("Setup Movie night saved")
        # (the sound of tv's screen follows it, as any does by itself: that is not for a setup to keep)
        self.assertEqual(ui.will_ask("setup-save", name="Movie night")["audio"], ["DP-3"])
        ui.gone("Evening, Homework…", "text")

    def test_a_setup_that_stops_nobody_asks_nothing(self):
        # studio has its login screen in it
        self.ui.household("signs-out", seat="studio")
        self.apply("Full house")
        self.ui.see("Full house applied", timeout=8)
        self.assertEqual(self.applied(), ["Full house"])
        self.ui.gone("Apply Full house?")

    def test_a_hub_is_called_by_its_name_whichever_half_of_it_a_setup_has(self):
        half = "4-3:2109:2815"
        self.ui.household("share", device=half, **{"with": ["studio"]})
        self.ui.household("setup-save", name="Homework", seats=["studio"], shares=[half], starts="manual")
        self.ui.ipc("window", "setups")
        self.ui.see("USB3.0 Hub shared with studio")
