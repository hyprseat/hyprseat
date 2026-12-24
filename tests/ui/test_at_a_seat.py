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
