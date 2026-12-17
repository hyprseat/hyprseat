import QtQuick
import QtQuick.Window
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

    // Tab and Shift+Tab go round the dialog's own controls, not those of the page behind it
    function cycle(e: var, forward: bool): void {
        const inside = it => {
            for (let p = it; p; p = p.parent)
                if (p === loader.item)
                    return true;
            return false;
        };
        let it = loader.Window.activeFocusItem;
        for (let i = 0; it && i < 500; i++) {
            it = it.nextItemInFocusChain(forward);
            if (it && inside(it) && it.visible && it.enabled) {
                it.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason);
                break;
            }
        }
        e.accepted = true;
    }

    Loader {
        id: loader

        anchors.centerIn: parent
        active: Nav.dialog !== ""
        focus: true
        Keys.onTabPressed: e => root.cycle(e, true)
        Keys.onBacktabPressed: e => root.cycle(e, false)
        source: {
            const d = {
                stop: "dialogs/StopDialog.qml",
                eject: "dialogs/EjectDialog.qml",
                share: "dialogs/ShareDialog.qml",
                identify: "dialogs/IdentifyDialog.qml",
                lend: "dialogs/LendDialog.qml",
                search: "dialogs/SearchDialog.qml",
                confirm: "dialogs/ConfirmDialog.qml",
                pick: "dialogs/PickDialog.qml",
                keys: "dialogs/KeysDialog.qml",
                keyboard: "dialogs/KeyboardDialog.qml",
                unlock: "dialogs/UnlockDialog.qml",
                format: "dialogs/FormatDialog.qml",
                "new-seat": "dialogs/NewSeatDialog.qml"
            }[Nav.dialog];
            return d || "";
        }
        onLoaded: {
            // the keys go to the dialog, not to the page behind it
            loader.forceActiveFocus();
            item.scale = Theme.still ? 1 : 0.92;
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
