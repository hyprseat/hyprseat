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
    // what is held down now, as it is pressed: the modifiers, then "…" for the key to come
    property var held: []
    // a key pressed with no modifier: said, not taken
    property string alone: ""
    readonly property var shown: held.length ? held.concat(["…"]) : alone ? [alone] : Pieces.caps(root.combo || root.now)
    // each key pressed moves the field a little, so that it is clear it is listening
    signal pressed

    title: T.f("A new shortcut: {what}", { what: piece.id === "panel" ? T.tr("Open the panel") : T.tr("Open Hyprseat") })
    sub: T.tr("Press the combination, with at least one of Super, Ctrl and Alt.")
    icon: "keyboard"

    // the modifier keys down now, counted from their own presses and releases (with what the
    // event says, in case one was down before the dialog opened)
    property var down: ({})
    // a combination just taken: what is still held is not shown again until a new modifier
    property bool quiet: false
    readonly property var modName: ({ [Qt.Key_Meta]: "Super", [Qt.Key_Super_L]: "Super", [Qt.Key_Super_R]: "Super", [Qt.Key_Control]: "Ctrl", [Qt.Key_Alt]: "Alt", [Qt.Key_AltGr]: "Alt", [Qt.Key_Shift]: "Shift" })

    function isMod(e: var): bool {
        return root.modName[e.key] !== undefined;
    }
    // the modifiers held, in Hyprland's order
    function mods(e: var): var {
        const on = Object.assign({}, root.down);
        if (e) {
            if (e.modifiers & Qt.MetaModifier)
                on.Super = true;
            if (e.modifiers & Qt.ControlModifier)
                on.Ctrl = true;
            if (e.modifiers & Qt.AltModifier)
                on.Alt = true;
            if (e.modifiers & Qt.ShiftModifier)
                on.Shift = true;
        }
        return ["Super", "Ctrl", "Alt", "Shift"].filter(m => on[m]);
    }
    // a key let go: the modifiers still down
    function release(e: var): void {
        if (e.isAutoRepeat)
            return;
        e.accepted = true;
        if (!root.isMod(e))
            return;
        const d = Object.assign({}, root.down);
        delete d[root.modName[e.key]];
        root.down = d;
        if (!root.quiet)
            root.held = root.mods(null);
    }
    // a key press, as a combination; modifiers alone are not one yet, but they show as held
    function take(e: var): void {
        if (e.isAutoRepeat)
            return;
        if (root.isMod(e)) {
            const d = Object.assign({}, root.down);
            d[root.modName[e.key]] = true;
            root.down = d;
            root.quiet = false;
            root.held = root.mods(e);
            root.alone = "";
            root.pressed();
            e.accepted = true;
            return;
        }
        const mods = root.mods(e).map(m => m.toUpperCase());
        if (e.key === Qt.Key_Escape && !mods.length)
            return;
        e.accepted = true;
        root.pressed();
        let key = e.text && /^[a-z0-9]$/i.test(e.text) ? e.text.toUpperCase() : "";
        if (!key) {
            const named = { [Qt.Key_Space]: "space", [Qt.Key_Return]: "Return", [Qt.Key_Tab]: "Tab", [Qt.Key_F1]: "F1", [Qt.Key_F2]: "F2", [Qt.Key_F3]: "F3", [Qt.Key_F4]: "F4", [Qt.Key_F5]: "F5", [Qt.Key_F6]: "F6", [Qt.Key_F7]: "F7", [Qt.Key_F8]: "F8", [Qt.Key_F9]: "F9", [Qt.Key_F10]: "F10", [Qt.Key_F11]: "F11", [Qt.Key_F12]: "F12" };
            key = named[e.key] || (e.key >= Qt.Key_A && e.key <= Qt.Key_Z ? String.fromCharCode(e.key) : e.key >= Qt.Key_0 && e.key <= Qt.Key_9 ? String.fromCharCode(e.key) : "");
        }
        if (!key)
            return;
        if (!mods.some(m => m !== "SHIFT")) {
            root.alone = key;
            return;
        }
        root.alone = "";
        root.combo = mods.join(" ") + ", " + key;
        root.held = [];
        root.quiet = true;
    }

    Item {
        id: catcher

        Layout.fillWidth: true
        implicitHeight: Theme.px(96)
        focus: true
        Keys.onPressed: e => root.take(e)
        Keys.onReleased: e => root.release(e)
        Component.onCompleted: forceActiveFocus()
        // focus gone (the pointer elsewhere): nothing is held for it any more
        onActiveFocusChanged: if (!activeFocus) {
            root.held = [];
            root.down = {};
        }

        Rectangle {
            id: field

            anchors.fill: parent
            radius: Theme.px(18)
            color: root.held.length ? Theme.alpha(Theme.p, 0.10) : Theme.c2
            border.width: catcher.activeFocus ? 2 : 1
            border.color: catcher.activeFocus ? Theme.p : Theme.olv

            Behavior on color {
                ColorAnimation {
                    duration: Theme.d1
                }
            }
            SequentialAnimation {
                id: tap

                NumberAnimation {
                    target: field
                    property: "scale"
                    to: Theme.still ? 1 : 0.985
                    duration: 60
                }
                NumberAnimation {
                    target: field
                    property: "scale"
                    to: 1
                    duration: Theme.d1
                    easing.type: Easing.OutBack
                }
            }
            Connections {
                target: root

                function onPressed(): void {
                    tap.restart();
                }
            }

            ColumnLayout {
                anchors.centerIn: parent
                spacing: Theme.px(10)

                Row {
                    Layout.alignment: Qt.AlignHCenter
                    spacing: Theme.px(6)

                    Repeater {
                        model: root.shown

                        delegate: Kbd {
                            required property string modelData
                            required property int index

                            text: modelData
                            // held keys full, the one to come faint; the combination there is
                            // until one is pressed, faint
                            opacity: root.held.length ? (index < root.held.length ? 1 : 0.45) : root.combo || root.alone ? 1 : 0.45
                            scale: 0.8
                            Component.onCompleted: scale = 1

                            Behavior on scale {
                                NumberAnimation {
                                    duration: Theme.d1
                                    easing.type: Easing.OutBack
                                }
                            }
                        }
                    }
                }
                Txt {
                    Layout.alignment: Qt.AlignHCenter
                    visible: root.held.length > 0 || root.alone !== ""
                    style: "sub"
                    text: root.alone ? T.tr("With Super, Ctrl or Alt as well") : root.held.every(m => m === "Shift") ? T.tr("Shift alone is not enough: also Super, Ctrl or Alt") : T.tr("Now the key")
                }
                Tag {
                    Layout.alignment: Qt.AlignHCenter
                    visible: root.combo !== "" && !root.held.length && !root.alone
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
