pragma Singleton

import QtQuick
import Quickshell

// Where the interface is: the window's page (and the seat it shows), the panel, the dialog open.
Singleton {
    id: root

    property bool windowOpen: false
    property bool panelOpen: false
    // seats, seat, screens, devices, drives, setups, people, system, settings, new-seat, welcome
    property string page: "seats"
    // the seat the seat page shows ("" is the computer's own, the main seat)
    property string seat: ""
    // what the devices and screens pages should show first, when opened from elsewhere
    property string focus: ""
    // the dialog over the window: "", stop, eject, share, identify, lend, search, confirm
    property string dialog: ""
    property var dialogArgs: ({})

    readonly property var pages: ["seats", "screens", "devices", "drives", "setups", "people", "system"]

    function open(page: string, arg: string): void {
        if (page === "seat")
            root.seat = arg || "";
        else if (arg)
            root.focus = arg;
        root.page = page || "seats";
        root.dialog = "";
        root.windowOpen = true;
        root.panelOpen = false;
    }

    function openSeat(name: string): void {
        open("seat", name);
    }

    function ask(dialog: string, args: var): void {
        root.dialogArgs = args || {};
        root.dialog = dialog;
        root.windowOpen = true;
        root.panelOpen = false;
    }
}
