//@ pragma UseQApplication
//@ pragma DefaultEnv QS_NO_RELOAD_POPUP=1
//@ pragma DefaultEnv QSG_RENDER_LOOP=threaded

import QtQuick
import Quickshell
import Quickshell.Io
import qs.services
import qs.window

// Hyprseat's interface: `qs -c hyprseat`. The window, the panel by the bar, the notices to this
// seat; opened by the tray icon, the shortcuts and `qs -c hyprseat ipc call hyprseat <what>`.
ShellRoot {
    id: shell

    LazyLoader {
        active: Nav.windowOpen
        MainWindow {}
    }

    // qs -c hyprseat ipc call hyprseat <function> [args]
    IpcHandler {
        target: "hyprseat"

        // the window, at a page: seats, screens, devices, drives, setups, people, system,
        // settings, new-seat
        function window(page: string): void {
            Nav.open(page || "seats", "");
        }
        // the window, at a seat's page ("" for the main seat)
        function seat(name: string): void {
            Nav.openSeat(name);
        }
        // the panel by the bar: opens it, or closes it if open
        function panel(): void {
            Nav.panelOpen = !Nav.panelOpen;
        }
        function close(): void {
            Nav.windowOpen = false;
            Nav.panelOpen = false;
        }
        // back from a dialog, or from a seat's page to the seats
        function back(): void {
            if (Nav.dialog)
                Nav.dialog = "";
            else if (Nav.page === "seat")
                Nav.open("seats", "");
        }
        function dialog(name: string, arg: string): void {
            Nav.ask(name, arg ? JSON.parse(arg) : {});
        }
        // for looking at the interface: a setting of app.json
        function set(key: string, value: string): void {
            let v = value;
            try {
                v = JSON.parse(value);
            } catch (e) {}
            Prefs.set(key, v);
        }
    }
}
