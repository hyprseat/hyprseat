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

    // ---- a seat asked to stop: its countdown on its own screens (window/LeaveOverlay) ----
    // when it ends (seconds since the epoch), from the seat or from the notice that told it
    readonly property var mine: Service.onMain ? null : Service.seats.find(s => s.seat === Service.mySeat) || null
    property real noticeUntil: 0
    property string noticeBy: ""
    readonly property real leaveUntil: Service.onMain ? 0 : (mine && mine.stopping) || noticeUntil
    property real leaveFrom: 0
    property real now: Date.now() / 1000
    readonly property real left: Math.max(0, leaveUntil - now)
    // hidden by the person (Hide) for this countdown: back for its last seconds
    property real hiddenFor: 0
    readonly property int last: 15
    readonly property bool leaving: Service.settings.countdown !== false && leaveUntil > 0 && left > 0 && (hiddenFor !== leaveUntil || left <= last)

    function hideLeave(): void {
        root.hiddenFor = root.leaveUntil;
    }

    onLeaveUntilChanged: {
        root.now = Date.now() / 1000;
        root.leaveFrom = root.now;
    }

    Timer {
        running: root.leaveUntil > 0
        interval: 200
        repeat: true
        onTriggered: root.now = Date.now() / 1000
    }

    Connections {
        target: Service

        function onNoticeArrived(n: var): void {
            if (n.kind === "stopping" && n.until) {
                root.noticeBy = n.by || "";
                root.noticeUntil = n.until;
            }
        }
    }
}
