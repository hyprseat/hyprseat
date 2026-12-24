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

    def test_a_setup_that_stops_nobody_asks_nothing(self):
        # studio has its login screen in it
        self.ui.household("signs-out", seat="studio")
        self.apply("Full house")
        self.ui.see("Full house applied", timeout=8)
        self.assertEqual(self.applied(), ["Full house"])
        self.ui.gone("Apply Full house?")
