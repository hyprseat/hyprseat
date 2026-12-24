pragma Singleton

import QtQuick
import Quickshell

// Where the interface is: the window's page (and the seat it shows), the panel, the dialog open.
Singleton {
    id: root

    property bool windowOpen: false
    property bool panelOpen: false
    // the panel's window: there while it is open and while it goes away
    property bool panelAlive: false
    onPanelOpenChanged: if (panelOpen)
        panelAlive = true
    // "Bye, giulia" on the seat's screens, while it signs out
    property bool bye: false
    // the app launcher (Super+Space in Hyprseat's desktop for someone without their own)
    property bool launcher: false
    // seats, seat, layout (the seat's screens), screens, devices, drives, setups, people, system,
    // settings, welcome
    property string page: "seats"
    // the seat the seat page shows ("" is the computer's own, the main seat)
    property string seat: ""
    // what the devices and screens pages should show first, when opened from elsewhere
    property string focus: ""
    // the dialog over the window: "", stop, eject, share, identify, lend, search, confirm, pick,
    // keys, new-seat
    property string dialog: ""
    property var dialogArgs: ({})
    // the dialog is in the middle of something it has to tell the end of: neither Esc nor a click
    // beside it closes it
    property bool busy: false
    // how much of the window's bottom the snacks and the service's banner cover: the pages scroll
    // past it, so that their last row can come out from under them
    property real covered: 0

    readonly property var pages: ["seats", "screens", "devices", "drives", "setups", "people", "system"]

    // (arg untyped: a typed string left out arrives as the word "undefined")
    function open(page: string, arg: var): void {
        arg = typeof arg === "string" ? arg : "";
        // a new seat's steps are a dialog over the page there is
        if (page === "new-seat") {
            ask("new-seat", { output: arg || "" });
            return;
        }
        if (page === "seat" || page === "layout")
            root.seat = arg || "";
        else if (arg)
            root.focus = arg;
        root.page = page || "seats";
        root.dialog = "";
        root.windowOpen = true;
        root.panelOpen = false;
    }

    // Esc, a click beside the dialog
    function dismiss(): void {
        if (!root.busy)
            root.dialog = "";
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
