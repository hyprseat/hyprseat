pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Hyprland

// Where the computer's own desktop has each screen (Hyprland's x, y, width and height, in its
// logical pixels), and where it last had those it lent, whoever lent them: the room draws a lent
// screen where it stood. Watched from the start, only on the computer's own desktop (a seat's
// Hyprland has the seat's screens).
Singleton {
    id: root

    readonly property var desk: {
        const out = {};
        if (!Service.onMain)
            return out;
        for (const m of Hyprland.monitors.values) {
            const ipc = m.lastIpcObject || {};
            if (ipc.disabled)
                continue;
            const k = m.scale > 0 ? m.scale : 1;
            const w = m.width / k, h = m.height / k;
            out[m.name] = (ipc.transform || 0) % 2 ? [m.x, m.y, h, w] : [m.x, m.y, w, h];
        }
        return out;
    }

    // where a screen is, as far as known: where the desktop has it, else where it last had it
    function at(name: string): var {
        return root.desk[name] || Prefs.room[name] || null;
    }

    onDeskChanged: remember.restart()
    Component.onCompleted: Hyprland.refreshMonitors()

    // written down a moment after it changes, and only what changed
    Timer {
        id: remember

        interval: 1500
        onTriggered: {
            if (!Prefs.loaded)
                return remember.restart();
            const room = Object.assign({}, Prefs.room);
            let changed = false;
            for (const o of Service.outputs.filter(o => o.connected && root.desk[o.name])) {
                const d = root.desk[o.name].map(v => Math.round(v));
                if (!room[o.name] || room[o.name].join() !== d.join()) {
                    room[o.name] = d;
                    changed = true;
                }
            }
            if (changed)
                Prefs.set("room", room);
        }
    }

    // the service's outputs arrive after the desktop's monitors: look again then
    Connections {
        target: Service

        function onOutputsChanged(): void {
            remember.restart();
        }
    }
}
