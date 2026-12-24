pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

// Each person's own settings, in $XDG_CONFIG_HOME/hyprseat/app.json (HYPRSEAT_SETTINGS instead,
// for tests). The tray reads the same file; every open window of this person follows changes.
Singleton {
    id: root

    readonly property string path: Quickshell.env("HYPRSEAT_SETTINGS") || ((Quickshell.env("XDG_CONFIG_HOME") || (Quickshell.env("HOME") + "/.config")) + "/hyprseat/app.json")
    property bool loaded: false

    // a catalog's language, "en", or "": the system's
    readonly property string language: a.language || ""
    // text and controls, in percent: 90, 100, 115
    readonly property int size: Math.max(90, Math.min(200, a.size || 100))
    // "auto" (the first source found) or a source's id (Theme.sources)
    readonly property string colours: a.colours || "auto"
    // "rich" or "calm"
    readonly property string motion: a.motion === "calm" ? "calm" : "rich"
    readonly property bool tray: a.tray !== false
    // the panel: by its icon or in a corner; attached to the Caelestia bar; volume; devices
    readonly property string panelWhere: a.panel_where === "corner" ? "corner" : "icon"
    readonly property bool panelAttached: a.panel_attached !== false
    readonly property bool panelVolume: a.panel_volume !== false
    readonly property bool panelDevices: a.panel_devices !== false
    // the pieces added to Hyprland at every start (Pieces), and the shortcuts' keys
    readonly property bool pieceWindow: a.piece_window !== false
    readonly property bool pieceBlur: a.piece_blur !== false
    readonly property bool pieceKeys: a.piece_keys !== false
    readonly property string keyPanel: a.key_panel || "SUPER ALT, P"
    readonly property string keyWindow: a.key_window || "SUPER ALT, H"
    // the seats page: "auto" (the room up to eight seats, the list past), "room" or "list"
    readonly property string seatsView: a.seats_view === "cards" ? "room" : a.seats_view || "auto"
    // where the desktop last had each screen ({output: [x, y, width, height]}, its logical pixels),
    // so that the room draws a lent screen where it was
    readonly property var room: a.room || ({})
    // when what this person was last told of a program that went for another screen's picture came
    // (seconds since the epoch, as in the notice)
    readonly property real peeked: a.peeked || 0
    // the first start's steps were done or skipped
    readonly property bool onboarded: !!a.onboarded

    function set(key: string, value: var): void {
        a[key] = value;
        file.writeAdapter();
    }

    FileView {
        id: file

        path: root.path
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: root.loaded = true
        onLoadFailed: err => {
            // not there yet: the defaults, written down the first time something is set
            mkdir.running = true;
            root.loaded = true;
        }

        JsonAdapter {
            id: a

            property var language: null
            property int size: 100
            property string style: "system"
            property bool tray: true
            property string colours: "auto"
            property string motion: "rich"
            property string panel_where: "icon"
            property bool panel_attached: true
            property bool panel_volume: true
            property bool panel_devices: true
            property bool piece_window: true
            property bool piece_blur: true
            property bool piece_keys: true
            property string key_panel: "SUPER ALT, P"
            property string key_window: "SUPER ALT, H"
            property string seats_view: "auto"
            property var room: ({})
            property real peeked: 0
            property bool onboarded: false
        }
    }

    Process {
        id: mkdir

        command: ["mkdir", "-p", root.path.replace(/\/[^/]*$/, "")]
    }
}
