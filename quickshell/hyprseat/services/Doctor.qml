pragma Singleton

import QtQuick
import Quickshell

// `hyprseat doctor --json`, through the bridge: the system's checks and the versions. Run when
// the window opens and on Check again.
Singleton {
    id: root

    property var checks: []
    property var versions: ({})
    property bool running: false
    property real at: 0
    readonly property int problems: checks.filter(c => c.status !== "ok").length

    function run(): void {
        root.running = true;
        Service.ask("doctor", null, a => {
            root.running = false;
            if (!a.ok)
                return;
            root.checks = a.doctor.checks || [];
            root.versions = a.doctor.versions || {};
            root.at = Date.now();
        });
    }

    Connections {
        target: Service

        function onUpChanged(): void {
            if (Service.up)
                root.run();
        }
    }
}
