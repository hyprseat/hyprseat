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
            // nothing behind lights up, says its name or scrolls
            hoverEnabled: true
            onWheel: w => w.accepted = true
            onClicked: Nav.dismiss()
        }
    }

    // whether that is in the dialog, or one of its edges
    function holds(it: Item): bool {
        for (let p = it; p; p = p.parent)
            if (p === root)
                return true;
        return false;
    }

    // what had the keyboard before the dialog, and has it again after
    readonly property Item focused: root.Window.activeFocusItem
    property Item before: null
    onFocusedChanged: if (focused && focused !== root.Window.contentItem && !root.holds(focused))
        before = focused
    // false: it is not there any more
    function giveBack(): bool {
        if (!root.before || !root.before.visible || !root.before.enabled)
            return false;
        root.before.forceActiveFocus(Qt.OtherFocusReason);
        return true;
    }

    // Tab and Shift+Tab go round the dialog's own controls, not those of the page behind it
    function cycle(forward: bool): void {
        let it = root.focused;
        for (let i = 0; it && i < 500; i++) {
            it = it.nextItemInFocusChain(forward);
            if (it && it !== first && it !== last && root.holds(it) && it.visible && it.enabled) {
                it.forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason);
                break;
            }
        }
    }
    // before its first control and after its last: Tab gets here from a control, which does not
    // tell the dialog, and goes on round
    component Edge: Item {
        property bool forward

        activeFocusOnTab: root.visible
        onActiveFocusChanged: if (activeFocus)
            root.cycle(forward)
    }
    Edge {
        id: first

        forward: false
    }

    Loader {
        id: loader

        anchors.centerIn: parent
        active: Nav.dialog !== ""
        focus: true
        Keys.onTabPressed: root.cycle(true)
        Keys.onBacktabPressed: root.cycle(false)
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
            // the keys go to the dialog, not to the page behind it: to what in it asks for them, or
            // to the dialog itself, and Tab to its first control
            loader.forceActiveFocus();
            if (root.focused === loader)
                item.forceActiveFocus();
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

    Edge {
        id: last

        forward: true
    }
}
