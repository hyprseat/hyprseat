pragma Singleton

import QtQuick
import Quickshell

// Show on the computer's own screens: their seat's name (the main seat's) over what is there,
// for five seconds. Seats' screens are shown by the service (`show`).
Singleton {
    id: root

    property bool shown: false
    property real at: 0

    function flash(): void {
        root.at = Date.now();
        root.shown = true;
        timer.restart();
    }

    Timer {
        id: timer

        interval: 5000
        onTriggered: root.shown = false
    }
}
