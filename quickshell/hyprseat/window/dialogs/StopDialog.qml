import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// Stopping a seat: whoever is in it is asked first (a minute to save), or it stops at once. What
// happens after is said before.
Dialog {
    id: root

    readonly property var seat: Model.seat(Nav.dialogArgs.seat) || ({ seat: Nav.dialogArgs.seat, user: "", outputs: [], devices: [], number: 1, colour: 1 })
    readonly property bool someone: seat.user !== "" && seat.view !== "login"
    property string way: "ask"

    alert: true
    title: T.f("Stop {seat}?", { seat: seat.seat })
    sub: someone ? (seat.since ? T.f("{user} has been in for {time}", { user: seat.user, time: Model.duration(seat.since) }) : T.f("{user} is in", { user: seat.user })) : T.tr("Nobody has signed in: the login screen is up")
    lead: Component {
        SeatChip {
            size: "l"
            number: root.seat.number
            colour: root.seat.colour
        }
    }

    ColumnLayout {
        id: ways

        Layout.fillWidth: true
        visible: root.someone
        spacing: Theme.px(6)
        Accessible.role: Accessible.Grouping
        Accessible.name: root.title
        Keys.onPressed: e => Radio.arrows(e, ways)

        Check {
            Layout.fillWidth: true
            boxed: true
            radio: true
            checked: root.way === "ask"
            label: T.f("Ask {user} to sign out", { user: root.seat.user })
            hint: T.tr("They see a notice with a minute to save. Then the seat stops.")
            onToggled: root.way = "ask"
        }
        Check {
            Layout.fillWidth: true
            boxed: true
            radio: true
            checked: root.way === "now"
            label: T.tr("Stop now")
            hint: T.tr("The apps close now. What is not saved is lost.")
            onToggled: root.way = "now"
        }
    }

    ColumnLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Theme.px(2)
        spacing: Theme.px(6)

        Txt {
            style: "sub"
            color: Theme.on
            font.weight: Font.Medium
            text: T.tr("After")
        }
        Repeater {
            model: root.seat.outputs

            delegate: RowLayout {
                required property string modelData

                spacing: Theme.px(8)
                Icon {
                    name: Model.outputIcon(Model.output(modelData))
                    size: 18
                    color: Theme.onv
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    wrapMode: Text.Wrap
                    text: T.f("{screen} stays free: take it back from Screens", { screen: Model.outputNameOf(modelData) })
                }
            }
        }
        RowLayout {
            visible: root.seat.devices.length > 0
            spacing: Theme.px(8)
            Icon {
                name: "keyboard"
                size: 18
                color: Theme.onv
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                wrapMode: Text.Wrap
                text: T.tr("Its devices go back to the main seat; Restart as it was takes them again")
            }
        }
    }

    buttons: [
        Item {
            Layout.fillWidth: true
        },
        Btn {
            kind: "ghost"
            text: T.tr("Cancel")
            onClicked: Nav.dialog = ""
        },
        Btn {
            kind: root.someone && root.way === "ask" ? "fill" : "danger"
            text: !root.someone ? T.f("Stop {seat}", { seat: root.seat.seat }) : root.way === "ask" ? T.tr("Ask and stop") : T.tr("Stop now")
            focus: true
            onClicked: {
                Actions.stop(root.seat, root.someone && root.way === "ask" ? 60 : 0);
                Nav.dialog = "";
            }
        }
    ]
}
