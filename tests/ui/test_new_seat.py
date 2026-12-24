"""A new seat, and who sits at one there is: what can be chosen (test.sh)."""

from person import Interface


class NewSeat(Interface):

    def test_a_seat_takes_screens_of_two_graphics_cards(self):
        ui = self.ui
        ui.click("New seat", "push button")
        # the free ones: one on each card
        for screen in ("BenQ GW2480, Free", "Lenovo L24q-35, Free"):
            ui.click(screen, "check box")
        ticked = {t.name for t in ui.things() if t.role == "check box" and "checked" in t.states}
        self.assertLessEqual({"BenQ GW2480, Free", "Lenovo L24q-35, Free"}, ticked)

    def test_only_who_may_sit_at_a_seat_is_offered(self):
        ui = self.ui
        ui.click("Open tv")
        ui.click("Change person…", "push button")
        ui.see("Who sits at tv?")
        offered = [t.name for t in ui.things() if t.role == "radio button" and ui.inside(t, "Who sits at tv?")]
        self.assertEqual(offered, ["Login screen", "giulia", "marco", "sara", "leo"])
