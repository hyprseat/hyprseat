pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// Whose is this keyboard? Press a key or move a mouse anywhere: what it is and whose it is
// shows here, again and again until the dialog closes. What is pressed is not read.
Dialog {
    id: root

    property var found: null      // {device, name, kind, seat, shared}
    property var before: null
    property bool open: true

    function listen(): void {
        if (!root.open)
            return;
        Service.ask("identify", { held: true, seconds: 60, exclude: root.found ? [root.found.device] : [] }, a => {
            // the dialog may be gone by the time a device is used
            if (!root || !root.open)
                return;
            if (a.ok && a.identified) {
                if (root.found)
                    root.before = root.found;
                root.found = a.identified;
            }
            a.ok ? Qt.callLater(root.listen) : relisten.restart();
        });
    }
    // the service did not listen (it is starting again?): asked again in a moment, not at once
    Timer {
        id: relisten

        interval: 1000
        onTriggered: root.listen()
    }

    Component.onCompleted: listen()
    Component.onDestruction: open = false

    readonly property var d: found ? Model.device(found.device) : null
    readonly property var holder: found && found.seat ? Model.seat(found.seat) : null

    title: T.tr("Press a key or move a mouse")
    sub: T.tr("At any seat: what it is and whose it is shows here.")
    icon: "touch_app"
    iconBg: Theme.p
    iconFg: Theme.onp

    Rectangle {
        Layout.fillWidth: true
        implicitHeight: foundCol.implicitHeight + Theme.px(32)
        radius: Theme.px(20)
        color: Theme.c2

        ColumnLayout {
            id: foundCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(16)
            spacing: Theme.px(12)

            RowLayout {
                Layout.fillWidth: true
                visible: !root.found
                spacing: Theme.px(12)
                Spinner {}
                Txt {
                    Layout.fillWidth: true
                    color: Theme.onv
                    text: T.tr("Waiting for a key or a movement…")
                }
            }

            RowLayout {
                Layout.fillWidth: true
                visible: !!root.found
                spacing: Theme.px(14)

                IconBox {
                    name: Model.deviceIcon(root.d || { kinds: [root.found ? root.found.kind : ""] })
                    color: root.holder ? Theme.mix(Theme.seat(root.holder.colour), Theme.c3, 0.18) : Theme.c3
                    fg: root.holder ? Theme.seat(root.holder.colour) : Theme.onv
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Txt {
                        Layout.fillWidth: true
                        style: "t3"
                        text: root.d ? Model.name(root.d) : (root.found ? root.found.name : "")
                    }
                    RowLayout {
                        spacing: Theme.px(8)
                        Txt {
                            style: "mono"
                            color: Theme.onv
                            text: Model.port(root.d)
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            text: {
                                if (!root.d)
                                    return "";
                                const hub = Model.hubOf(root.d);
                                return hub && hub.seat ? T.f("in the hub of {seat}", { seat: hub.seat }) : "";
                            }
                        }
                    }
                }
                RowLayout {
                    spacing: Theme.px(6)
                    SeatChip {
                        size: "s"
                        number: root.holder ? root.holder.number : 1
                        colour: root.holder ? root.holder.colour : 1
                    }
                    Txt {
                        font.weight: Font.Medium
                        text: root.holder ? root.holder.seat : T.tr("Main")
                    }
                }
            }

            RowLayout {
                visible: !!root.found
                Layout.leftMargin: Theme.px(54)
                spacing: Theme.px(8)
                Btn {
                    // (what hangs from a seat's hub goes where the hub goes)
                    visible: Service.admin && !!root.d && !(Model.hubOf(root.d) || {}).seat
                    kind: "tonal"
                    size: "sm"
                    icon: "swap_horiz"
                    text: T.tr("Move…")
                    onClicked: Actions.askMove(root.d)
                }
                Btn {
                    kind: "ghost"
                    size: "sm"
                    text: T.tr("Go to the device")
                    onClicked: Nav.open("devices", root.found.device)
                }
            }
        }
    }

    Txt {
        Layout.fillWidth: true
        style: "sub"
        wrapMode: Text.Wrap
        visible: !!root.found
        text: root.before ? T.f("Press or move another device to see it. Before this one: {device}, {seat}.", {
            device: root.before.name,
            seat: root.before.seat || T.tr("Main")
        }) : T.tr("Press or move another device to see it.")
    }

    buttons: [
        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.px(6)
            Kbd {
                text: "Esc"
            }
            Txt {
                style: "sub"
                text: T.tr("or the button to finish")
            }
        },
        Btn {
            kind: "tonal"
            text: T.tr("Done")
            onClicked: Nav.dialog = ""
        }
    ]
}
