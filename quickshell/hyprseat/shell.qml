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

    // what Hyprseat adds to Hyprland (the window's rule, blur, shortcuts): from the start
    readonly property bool piecesKnown: Pieces.known
    // the service's notices to whoever sits here, as the desktop's notifications: from the start
    readonly property bool noticesOn: Notices.on
    // where the desktop has each screen, remembered for the room when one is lent: from the start
    readonly property var roomKnown: Room.desk

    LazyLoader {
        active: Nav.windowOpen
        MainWindow {}
    }

    LazyLoader {
        active: Nav.panelAlive
        Panel {}
    }

    LazyLoader {
        active: Nav.bye
        Bye {}
    }

    LazyLoader {
        active: Nav.launcher
        Launcher {}
    }

    ShowOverlay {}
    LeaveOverlay {}
    NoticeOverlay {}

    // the icon in the bar's tray: left click the panel, right click (or its menu) the window
    Connections {
        target: Service

        function onTrayAsked(what): void {
            if (what.do === "panel")
                Nav.panelOpen = !Nav.panelOpen;
            else if (what.do === "settings")
                Nav.open("settings", "");
            else
                Nav.open("seats", "");
        }
    }

    // qs -c hyprseat ipc call hyprseat <function> [args]
    IpcHandler {
        target: "hyprseat"

        // the window, at a page: seats, screens, devices, drives, setups, people, system,
        // settings, new-seat
        // (`page:what` opens it at something: `setups:Evening`, `screens:HDMI-A-1`)
        function window(page: string): void {
            const at = page.indexOf(":");
            Nav.open((at < 0 ? page : page.slice(0, at)) || "seats", at < 0 ? "" : page.slice(at + 1));
        }
        // the window, at a seat's page
        function seat(name: string): void {
            Nav.openSeat(name);
        }
        // the window, at the main seat's page: this computer's own desktop
        function main(): void {
            Nav.openSeat("");
        }
        // the main seat's name over its screens, five seconds
        function flash(): void {
            Overlay.flash();
        }
        // "Bye, …" on the screens as at Sign out, without signing out: shows it, or hides it
        function bye(): void {
            Nav.bye = !Nav.bye;
        }
        // the app launcher, on the screen in focus: opens it, or closes it if open
        function launcher(): void {
            Nav.launcher = !Nav.launcher;
        }
        // the panel by the bar: opens it, or closes it if open
        function panel(): void {
            Nav.panelOpen = !Nav.panelOpen;
        }
        function close(): void {
            Nav.windowOpen = false;
            Nav.panelOpen = false;
        }
        // where the interface is: "<page> <seat> <dialog>", for tests and scripts
        function where(): string {
            return [Nav.windowOpen ? Nav.page : "closed", Nav.seat, Nav.dialog].join(" ").trim();
        }
        // back from a dialog, from a seat's page to the seats, from its layout to the seat
        function back(): void {
            if (Nav.dialog)
                Nav.dismiss();
            else if (Nav.page === "seat")
                Nav.open("seats", "");
            else if (Nav.page === "layout")
                Nav.open("seat", Nav.seat);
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
