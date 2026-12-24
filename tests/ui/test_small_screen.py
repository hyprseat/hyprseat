"""The whole interface on a small screen (1024x768: a projector, an old monitor), with sixteen seats:
nothing runs out of the page at its sides, a dialog is all in the window, the launcher all in the
screen (test.sh)."""

import time

from person import Interface

PAGES = ("seats", "screens", "devices", "drives", "setups", "people", "system", "settings")
DIALOGS = {
    "stop": '{"seat": "tv"}',
    "keyboard": '{"seat": "tv"}',
    "eject": '{"device": "1-4.4:0781:5581", "user": "giulia"}',
    "unlock": '{"device": "2-5:0781:5583", "volume": "/dev/sde1", "name": "SanDisk Cruzer"}',
    "format": '{"device": "3-6:0951:1666", "name": "Kingston DataTraveler"}',
    "share": '{"device": "3-5:1058:25a2"}',
    "identify": "{}",
    "lend": '{"output": "DP-1"}',
    "keys": '{"pref": "key_panel"}',
    "search": "{}",
    "new-seat": "{}",
}


class SmallScreen(Interface):

    def setUp(self):
        super().setUp()
        self.addCleanup(self.look, "en", 100)

    def look(self, language, size):
        self.ui.ipc("set", "language", language)
        self.ui.ipc("set", "size", str(size))
        time.sleep(1)  # the service's own words come again in it

    def cut(self):
        """What is on the screen and runs out of the page at its sides, which leaves some room there; or the
        side menu's last line, out of the window at the bottom."""
        there = [t for t in self.ui.things() if t.window is not t]
        last = [t for t in there if t.role == "push button" and t.name in ("Settings", "Impostazioni")][:1]
        return [str(t) for t in there if t.box[0] < 0 or t.box[0] + t.box[2] > t.window.box[2] - 24
                or t in last and t.box[1] + t.box[3] > t.window.box[3]]

    def each_look(self):
        """English, then the longest words at the largest size."""
        for language, size in (("en", 100), ("it", 115)):
            self.look(language, size)
            yield f"{language} {size}%"

    def test_no_page_is_cut_at_its_side(self):
        ui = self.ui
        for look in self.each_look():
            for view in ("room", "list"):
                ui.ipc("set", "seats_view", view)
                ui.ipc("window", "seats")
                time.sleep(0.6)
                with self.subTest(page="seats", view=view, look=look):
                    self.assertEqual(self.cut(), [])
            ui.ipc("set", "seats_view", "auto")
            for page in PAGES[1:]:
                ui.ipc("window", page)
                time.sleep(0.6)
                with self.subTest(page=page, look=look):
                    self.assertEqual(self.cut(), [])
            for seat in ("tv", "studio", "main"):
                ui.ipc("main") if seat == "main" else ui.ipc("seat", seat)
                time.sleep(0.6)
                with self.subTest(page=f"the seat {seat}", look=look):
                    self.assertEqual(self.cut(), [])
            ui.ipc("window", "layout:studio")
            time.sleep(0.6)
            with self.subTest(page="layout", look=look):
                self.assertEqual(self.cut(), [])

    def test_a_dialog_is_all_in_the_window(self):
        ui = self.ui
        ui.ipc("window", "seats")
        for look in self.each_look():
            for name, about in DIALOGS.items():
                ui.ipc("dialog", name, about)
                time.sleep(0.6)
                with self.subTest(dialog=name, look=look):
                    frames = [t for t in ui.things() if t.role in ("dialog", "alert message") and t.window is not t]
                    self.assertTrue(frames, [str(t) for t in ui.things()][-8:])
                    x, y, w, h = frames[-1].box
                    _, _, width, height = frames[-1].window.box
                    self.assertTrue(x >= 0 and y >= 0 and x + w <= width and y + h <= height, str(frames[-1]))
                    inside = [t for t in frames[-1].all() if t.shown]
                    self.assertEqual([str(t) for t in inside if t.box[0] < x - 1 or t.box[0] + t.box[2] > x + w + 1], [])
                ui.ipc("back")
                time.sleep(0.2)

    def test_the_menu_of_where_to_move_is_all_in_the_window(self):
        """Also the last row's: it opens where there is room, and scrolls, the seats being more than fit."""
        ui = self.ui
        seats = [s["seat"] for s in ui.household("status")["seats"]]

        def there():
            """The seats one sees whole."""
            shown = ui.find(lambda name: True, "menu item")
            _, _, width, height = shown[0].window.box
            self.assertEqual([str(t) for t in shown if t.box[0] < 0 or t.box[0] + t.box[2] > width], [])
            return [t.name for t in shown if t.box[1] >= 0 and t.box[1] + t.box[3] <= height]

        for look in self.each_look():
            main = {"en": "Main", "it": "Principale"}[look[:2]]
            ui.ipc("window", "devices")
            with self.subTest(look=look):
                ui.click({"en": "Move", "it": "Sposta"}[look[:2]], "push button")
                ui.see(main, "menu item")
                first = there()
                self.assertGreater(len(first), 8)
                self.assertEqual(first, [main, *seats][:len(first)])
                self.assertNotIn(seats[-1], first)
                ui.press("Up")
                ui.see(seats[-1], "menu item")
                self.assertEqual(there()[-1], seats[-1])
                ui.press("Return")
                ui.will_ask("assign", seat=seats[-1])
            ui.start_over({"en": "New seat", "it": "Nuova postazione"}[look[:2]])

    def test_the_launcher_is_all_in_the_screen(self):
        ui = self.ui
        ui.ipc("close")
        for look in self.each_look():
            ui.ipc("launcher")
            self.addCleanup(ui.ipc, "window", "seats")
            time.sleep(1)
            with self.subTest(look=look):
                hint = {"en": "Search apps", "it": "Cerca app"}[look[:2]]
                ui.see(hint)
                shown = ui.things()
                screen = next(t.window for t in shown if t.name == hint)
                _, _, width, height = screen.box
                there = [t for t in shown if t.window is screen and t is not screen]
                self.assertGreater(len(there), 8, [str(t) for t in shown])
                self.assertEqual([str(t) for t in there if t.box[0] < 0 or t.box[0] + t.box[2] > width
                                  or t.box[1] < 0 or t.box[1] + t.box[3] > height], [])
            ui.press("Escape")
            ui.gone(hint)
