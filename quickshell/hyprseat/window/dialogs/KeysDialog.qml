import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// A new combination for one of Hyprseat's shortcuts: press it here. Nav.ask("keys", {pref}):
// the preference it goes in ("key_panel" or "key_window").
Dialog {
    id: root

    readonly property var a: Nav.dialogArgs
    readonly property var piece: Pieces.keys.find(k => k.pref === a.pref) || Pieces.keys[0]
    readonly property string now: piece.combo
    // what was pressed, as hyprland.conf writes it: "SUPER ALT, P"; "" none yet
    property string combo: ""
    readonly property bool free: combo !== "" && (combo === now || Pieces.free(combo))

    title: T.f("A new shortcut: {what}", { what: piece.id === "panel" ? T.tr("Open the panel") : T.tr("Open Hyprseat") })
    sub: T.tr("Press the combination, with at least one of Super, Ctrl and Alt.")
    icon: "keyboard"

    // a key press, as a combination; modifiers alone are not one yet
    function take(e: var): void {
        const mods = [];
        if (e.modifiers & Qt.MetaModifier)
            mods.push("SUPER");
        if (e.modifiers & Qt.ControlModifier)
            mods.push("CTRL");
        if (e.modifiers & Qt.AltModifier)
            mods.push("ALT");
        if (e.modifiers & Qt.ShiftModifier)
            mods.push("SHIFT");
        if ([Qt.Key_Meta, Qt.Key_Super_L, Qt.Key_Super_R, Qt.Key_Control, Qt.Key_Alt, Qt.Key_Shift, Qt.Key_AltGr].includes(e.key))
            return;
        if (e.key === Qt.Key_Escape && !mods.length)
            return;
        e.accepted = true;
        if (!mods.some(m => m !== "SHIFT"))
            return;
        let key = e.text && /^[a-z0-9]$/i.test(e.text) ? e.text.toUpperCase() : "";
        if (!key) {
            const named = { [Qt.Key_Space]: "space", [Qt.Key_Return]: "Return", [Qt.Key_Tab]: "Tab", [Qt.Key_F1]: "F1", [Qt.Key_F2]: "F2", [Qt.Key_F3]: "F3", [Qt.Key_F4]: "F4", [Qt.Key_F5]: "F5", [Qt.Key_F6]: "F6", [Qt.Key_F7]: "F7", [Qt.Key_F8]: "F8", [Qt.Key_F9]: "F9", [Qt.Key_F10]: "F10", [Qt.Key_F11]: "F11", [Qt.Key_F12]: "F12" };
            key = named[e.key] || (e.key >= Qt.Key_A && e.key <= Qt.Key_Z ? String.fromCharCode(e.key) : e.key >= Qt.Key_0 && e.key <= Qt.Key_9 ? String.fromCharCode(e.key) : "");
        }
        if (key)
            root.combo = mods.join(" ") + ", " + key;
    }

    Item {
        id: catcher

        Layout.fillWidth: true
        implicitHeight: Theme.px(96)
        focus: true
        Keys.onPressed: e => root.take(e)
        Component.onCompleted: forceActiveFocus()

        Rectangle {
            anchors.fill: parent
            radius: Theme.px(18)
            color: Theme.c2
            border.width: catcher.activeFocus ? 2 : 1
            border.color: catcher.activeFocus ? Theme.p : Theme.olv

            ColumnLayout {
                anchors.centerIn: parent
                spacing: Theme.px(10)

                Row {
                    Layout.alignment: Qt.AlignHCenter
                    spacing: Theme.px(6)

                    Repeater {
                        model: Pieces.caps(root.combo || root.now)

                        delegate: Kbd {
                            required property string modelData

                            text: modelData
                            opacity: root.combo ? 1 : 0.45
                        }
                    }
                }
                Tag {
                    Layout.alignment: Qt.AlignHCenter
                    visible: root.combo !== ""
                    kind: root.free ? "ok" : "warn"
                    icon: root.free ? "check" : "warning"
                    text: root.free ? T.tr("Not taken") : T.tr("Taken: Hyprland already does something with it")
                }
            }
        }
        MouseArea {
            anchors.fill: parent
            onClicked: catcher.forceActiveFocus()
        }
    }

    buttons: [
        Btn {
            kind: "ghost"
            text: T.tr("Default")
            onClicked: root.combo = root.piece.id === "panel" ? "SUPER ALT, P" : "SUPER ALT, H"
        },
        Item {
            Layout.fillWidth: true
        },
        Btn {
            kind: "ghost"
            text: T.tr("Cancel")
            onClicked: Nav.dialog = ""
        },
        Btn {
            kind: "fill"
            text: T.tr("Use it")
            enabled: root.combo !== "" && root.free
            onClicked: {
                Prefs.set(root.piece.pref, root.combo);
                Nav.dialog = "";
            }
        }
    ]
}
