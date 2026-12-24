"""What the service has to tell whoever is at the interface, as their desktop shows it (programs.py), or as
the interface does where nothing shows notifications: also when one of the two starts anew."""

import json
import os
import subprocess
import time
import unittest
from pathlib import Path

from person import RUN, Interface, run

CONFIG = os.environ["SHOT_CONFIG"]
SETTINGS = Path(os.environ["HYPRSEAT_SETTINGS"])
PEEKED = "A program at studio went for the picture of another screen"


def until(said, what):
    """Waits for it, ten seconds at most."""
    end = time.monotonic() + 10
    while not (now := said()):
        if time.monotonic() > end:
            raise AssertionError(what)
        time.sleep(0.05)
    return now


def answers():
    return subprocess.run(["qs", "-p", CONFIG, "ipc", "call", "hyprseat", "where"], capture_output=True, timeout=10).returncode == 0


class Notices(Interface):

    def setUp(self):
        super().setUp()
        self.looks(more_than=0)
        self.before = 0

    def looks(self, more_than):
        """Until the interface has read the notices so many times: what is there at the first is not
        news to it."""
        until(lambda: self.ui.household("notices-are")["looked"] > more_than, "the interface does not read the notices")

    def has(self, *notices):
        """The service's notices for whoever looks, all of them."""
        self.ui.household("notices-are", notices=[{"by": "marco", "seat": "studio", "name": "WD", **n} for n in notices])

    def shown(self, *titles):
        """These, and no others, come up on the desktop after those already looked at."""
        said = until(lambda: len(now := self.ui.asked("notify")) >= self.before + len(titles) and now, f"{titles} were not shown")
        self.assertEqual([n["title"] for n in said[self.before:]], list(titles))
        self.before = len(said)

    def stop(self):
        run("qs", "-p", CONFIG, "kill")
        until(lambda: not answers(), "the interface does not stop")

    def start(self):
        looked = self.ui.household("notices-are")["looked"]
        with open(RUN / "qs.log", "a") as log:
            subprocess.run(["setsid", "-f", "qs", "-p", CONFIG], stdout=log, stderr=log, check=True)
        until(answers, "the interface does not start")
        self.looks(more_than=looked)

    def last_told(self, at=None):
        """When what this admin was last told of came; `at`: from now on."""
        kept = json.loads(SETTINGS.read_text())
        if at is not None:
            SETTINGS.write_text(json.dumps({**kept, "peeked": at}))
        return kept.get("peeked")

    def test_a_service_that_starts_again_is_still_heard(self):
        now = int(time.time())
        self.has(dict(id=1, kind="unplug", at=now - 60))
        self.shown("You can unplug WD")
        # it counts from 1 again, and what it had said before is gone
        self.has(dict(id=1, kind="shared", at=now))
        self.shown("WD is shared with you")

    def test_an_admin_who_was_away_hears_it_when_the_interface_starts_and_once(self):
        now = int(time.time())
        old = [dict(id=7, kind="peeked", at=now - 3600), dict(id=8, kind="unplug", at=now - 60)]
        self.stop()
        self.has(*old)
        self.last_told(at=0)  # nothing yet, whatever the test before this one showed them
        self.start()
        self.shown(PEEKED)
        until(lambda: self.last_told() == now - 3600, "it is not remembered")
        self.stop()
        self.start()
        self.has(*old, dict(id=9, kind="shared", at=now))
        self.shown("WD is shared with you")

    def test_without_notifications_it_is_told_until_somebody_sees_it(self):
        ui = self.ui
        nobody = RUN / "no-notifications"
        nobody.touch()
        self.addCleanup(nobody.unlink)
        now = int(time.time())
        self.stop()
        self.has(dict(id=7, kind="peeked", at=now - 3600))
        self.last_told(at=0)
        for _ in range(2):  # they were not there the first time
            self.start()
            ui.see(PEEKED, "alert message")
            self.assertEqual(self.last_told(), 0)
            self.stop()
        self.start()
        ui.see(PEEKED, "alert message")
        ui.click(PEEKED, "alert message")
        until(lambda: self.last_told() == now - 3600, "it is not remembered")
        ui.gone(PEEKED)

    def test_an_admin_hears_it_with_the_notices_to_the_seats_off(self):
        now = int(time.time())
        self.ui.household("settings", notices=False)
        self.addCleanup(self.ui.household, "settings", notices=True)
        self.has(dict(id=1, kind="unplug", at=now), dict(id=2, kind="peeked", at=now), dict(id=3, kind="shared", at=now))
        self.shown(PEEKED)


if __name__ == "__main__":
    unittest.main()
