pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The seats: the room (the computer's screens as they stand, each seat's in its colour) over a
// row a seat, or past eight seats the list under a strip of the room; and those stopped lately,
// to start again as they were.
Page {
    id: page

    readonly property var seats: Model.seats
    // the screens of the computer's own desktop, and those it lends that no seat uses
    readonly property var mainScreens: Service.outputs.filter(o => o.connected && !o.seat && o.enabled)
    readonly property var lentFree: Service.outputs.filter(o => o.connected && !o.seat && !o.enabled)
    readonly property string view: Prefs.seatsView === "auto" ? (seats.length > 8 ? "list" : "room") : Prefs.seatsView
    readonly property bool admin: Service.admin
    // the seat lit in the room and in the rows (0: the free screens, -1: none)
    property int selected: -1

    title: T.tr("Seats")
    summary: {
        if (!seats.length)
            return T.tr("No seat besides the main one");
        const mine = Model.seat(Service.mySeat);
        if (!admin && mine)
            return T.f("You are at {n}, {seat}. Of the others you see only whether they are free or in use.", { n: mine.number, seat: mine.seat });
        const parts = [T.n("{n} running besides the main seat", "{n} running besides the main seat", seats.length)];
        if (Service.currentSetup)
            parts.push(T.f("setup {name}", { name: Service.currentSetup }));
        if (lentFree.length)
            parts.push(T.n("{n} free screen", "{n} free screens", lentFree.length));
        return parts.join(" · ");
    }

    actions: [
        Seg {
            visible: page.seats.length > 0
            implicitHeight: Theme.px(38)
            label: T.tr("View")
            value: page.view
            options: [
                { value: "room", icon: "living", label: T.tr("Room") },
                { value: "list", icon: "view_list", label: T.tr("List") }
            ]
            onPicked: v => {
                page.selected = -1;
                Prefs.set("seats_view", v);
            }
        },
        Btn {
            // the empty page has its own
            visible: page.admin && page.seats.length > 0
            kind: "fill"
            icon: "add"
            text: T.tr("New seat")
            onClicked: Nav.open("new-seat")
        }
    ]

    // ---- nothing yet ----
    Card {
        Layout.fillWidth: true
        visible: page.seats.length === 0
        radius: Theme.px(28)
        implicitHeight: empty.implicitHeight + Theme.px(88)

        ColumnLayout {
            id: empty

            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.top
            anchors.topMargin: Theme.px(48)
            width: parent.width - Theme.px(80)
            spacing: Theme.px(18)

            Rectangle {
                Layout.alignment: Qt.AlignHCenter
                implicitWidth: Theme.px(88)
                implicitHeight: Theme.px(88)
                radius: Theme.px(28)
                color: Theme.c2

                Logo {
                    anchors.centerIn: parent
                    side: 52
                }
            }
            ColumnLayout {
                Layout.alignment: Qt.AlignHCenter
                spacing: Theme.px(8)

                Txt {
                    Layout.alignment: Qt.AlignHCenter
                    style: "t2"
                    size: 22
                    text: T.tr("No seats yet")
                }
                Txt {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.maximumWidth: Theme.px(520)
                    horizontalAlignment: Text.AlignHCenter
                    color: Theme.onv
                    wrapMode: Text.Wrap
                    text: T.tr("A seat is a screen, a keyboard and a mouse for another person, with their own desktop. This computer already has what it takes:")
                }
            }
            ColumnLayout {
                Layout.alignment: Qt.AlignHCenter
                Layout.preferredWidth: Theme.px(440)
                spacing: Theme.px(8)

                Repeater {
                    model: page.readiness

                    delegate: Rectangle {
                        id: ready

                        required property var modelData

                        Layout.fillWidth: true
                        implicitHeight: rr.implicitHeight + Theme.px(24)
                        radius: Theme.px(16)
                        color: Theme.c2

                        RowLayout {
                            id: rr

                            anchors.fill: parent
                            anchors.margins: Theme.px(12)
                            anchors.leftMargin: Theme.px(14)
                            spacing: Theme.px(12)

                            Icon {
                                name: ready.modelData.icon
                                fill: true
                                color: ready.modelData.ok ? Theme.ok : ready.modelData.info ? Theme.p : Theme.warn
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0
                                Txt {
                                    Layout.fillWidth: true
                                    font.weight: Font.Medium
                                    text: ready.modelData.title
                                }
                                Txt {
                                    Layout.fillWidth: true
                                    style: "sub"
                                    wrapMode: Text.Wrap
                                    text: ready.modelData.sub
                                }
                            }
                        }
                    }
                }
            }
            Btn {
                Layout.alignment: Qt.AlignHCenter
                visible: page.admin
                kind: "fill"
                size: "lg"
                icon: "add"
                text: T.tr("Create the first seat")
                onClicked: Nav.open("new-seat")
            }
        }
    }

    // what a first seat would have: a free screen, a free keyboard and mouse, someone to sit
    readonly property var readiness: {
        const free = Service.outputs.filter(o => o.connected && !o.seat);
        // those here before the Bluetooth ones that are off: a seat can have these too
        const freeDev = Service.devices.filter(d => (d.present || Model.off(d)) && d.selectable && !d.seat && !d.hub && d.removable !== "fixed").sort((a, b) => b.present - a.present);
        const kb = freeDev.filter(d => (d.kinds || []).includes("keyboard"));
        const ms = freeDev.filter(d => (d.kinds || []).some(k => k === "pointer" || k === "touchpad"));
        const out = [];
        out.push(lentFree.length ? {
            ok: true,
            icon: "check_circle",
            title: T.tr("A free screen"),
            sub: T.f("{screen}, lent by your desktop", { screen: Model.outputName(lentFree[0]) })
        } : free.length > 1 ? {
            ok: true,
            icon: "check_circle",
            title: T.tr("A screen to lend"),
            sub: T.f("{screen}, now on your desktop", { screen: Model.outputName(free[free.length - 1]) })
        } : {
            icon: "warning",
            title: T.tr("No free screen"),
            sub: T.tr("Plug in one more screen: one stays yours")
        });
        out.push(kb.length && ms.length ? {
            ok: true,
            icon: "check_circle",
            title: T.tr("A free keyboard and mouse"),
            sub: kb[0].present && ms[0].present ? T.f("{keyboard} and {mouse}, on ports {a} and {b}", { keyboard: kb[0].name, mouse: ms[0].name, a: Model.port(kb[0]), b: Model.port(ms[0]) }) : T.list([Model.nameNow(kb[0]), Model.nameNow(ms[0])])
        } : {
            icon: "warning",
            title: T.tr("No free keyboard or mouse"),
            sub: T.tr("Plug in a USB keyboard and mouse: yours stay yours")
        });
        out.push({
            info: true,
            icon: "info",
            title: T.tr("Who sits there"),
            sub: T.tr("Someone from People, or any seat user with the login screen")
        });
        return out;
    }

    // ---- the room, and a row a seat; past eight, the list under a strip of the room ----
    RoomView {
        Layout.fillWidth: true
        visible: page.seats.length > 0 && (page.view === "room" || page.seats.length > 8)
        mini: page.view === "list"
        selected: page.selected
        onPicked: n => page.selected = n
    }
    SeatList {
        id: seatList

        Layout.fillWidth: true
        visible: page.seats.length > 0
        dense: page.view === "list"
        tight: page.narrow
        selected: page.selected
        onPicked: n => page.selected = n
    }

    // ---- stopped lately ----
    ColumnLayout {
        Layout.fillWidth: true
        visible: page.recent.length > 0
        spacing: Theme.px(10)

        Txt {
            Layout.leftMargin: Theme.px(4)
            style: "h"
            text: T.tr("Stopped lately")
        }

        Repeater {
            model: page.recent

            delegate: Rectangle {
                id: gone

                required property var modelData

                Layout.fillWidth: true
                implicitHeight: goneRow.implicitHeight + Theme.px(20)
                radius: Theme.px(20)
                color: "transparent"
                border.width: 1
                border.color: Theme.olv

                RowLayout {
                    id: goneRow

                    anchors.fill: parent
                    anchors.margins: Theme.px(10)
                    anchors.leftMargin: Theme.px(14)
                    spacing: Theme.px(12)

                    SeatChip {
                        number: gone.modelData.number || 1
                        colour: gone.modelData.colour || gone.modelData.number || 1
                        opacity: 0.7
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Txt {
                            font.weight: Font.Medium
                            text: gone.modelData.seat
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            text: {
                                const m = gone.modelData;
                                const what = m.outputs.map(o => Model.outputNameOf(o)).concat([seatList.devicesInWords(m.devices)]).filter(x => x);
                                const when = m.at ? (m.by_me ? T.f("Stopped {when} by {user}", { when: Model.ago(m.at), user: Service.me }) : T.f("Stopped {when}", { when: Model.ago(m.at) })) : T.tr("Stopped");
                                return when + (what.length ? " · " + what.join(", ") : "");
                            }
                        }
                    }
                    Btn {
                        visible: page.admin
                        kind: "ghost"
                        size: "sm"
                        text: T.tr("Forget")
                        Accessible.name: T.f("Forget {seat}", { seat: gone.modelData.seat })
                        onClicked: Service.ask("forget", { seat: gone.modelData.seat }, () => Service.ask("recent", null, a => Service.recent = a.recent || []))
                    }
                    Btn {
                        visible: page.admin
                        kind: "tonal"
                        size: "sm"
                        icon: "replay"
                        text: T.tr("Restart as it was")
                        Accessible.name: T.f("Restart {seat} as it was", { seat: gone.modelData.seat })
                        busy: !!Actions.busy[gone.modelData.seat]
                        onClicked: Actions.start(gone.modelData, ok => {
                            if (ok)
                                Notify.show(T.f("{seat} started again", { seat: gone.modelData.seat }));
                        })
                    }
                }
            }
        }
    }

    // the seats stopped lately that are not running again
    readonly property var recent: Service.recent.filter(r => !Model.seat(r.seat))
}
