import QtQuick
import qs.services
import qs.components

// The dialog over the window, if any (Nav.dialog), on a scrim that closes it.
Item {
    id: root

    visible: loader.source != ""
    z: 100

    Rectangle {
        anchors.fill: parent
        color: Qt.rgba(0, 0, 0, 0.45)
        opacity: root.visible ? 1 : 0

        Behavior on opacity {
            NumberAnimation {
                duration: Theme.d1
            }
        }

        MouseArea {
            anchors.fill: parent
            onClicked: Nav.dialog = ""
        }
    }

    Loader {
        id: loader

        anchors.centerIn: parent
        active: Nav.dialog !== ""
        focus: true
        source: {
            const d = {
                stop: "dialogs/StopDialog.qml",
                eject: "dialogs/EjectDialog.qml",
                share: "dialogs/ShareDialog.qml",
                identify: "dialogs/IdentifyDialog.qml",
                lend: "dialogs/LendDialog.qml",
                search: "dialogs/SearchDialog.qml",
                confirm: "dialogs/ConfirmDialog.qml",
                setup: "dialogs/SetupDialog.qml",
                person: "dialogs/PersonDialog.qml",
                move: "dialogs/MoveDialog.qml"
            }[Nav.dialog];
            return d || "";
        }
        onLoaded: {
            item.scale = Theme.rich ? 0.92 : 1;
            item.opacity = 0;
            pop.restart();
        }

        ParallelAnimation {
            id: pop

            NumberAnimation {
                target: loader.item
                property: "scale"
                to: 1
                duration: Theme.d2
                easing.type: Easing.BezierSpline
                easing.bezierCurve: Theme.spring
            }
            NumberAnimation {
                target: loader.item
                property: "opacity"
                to: 1
                duration: Theme.d1
            }
        }
    }
}
