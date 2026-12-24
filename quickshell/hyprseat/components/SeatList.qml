pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services

// The seats as rows, one a seat, with the room's numbers and colours: the main seat first, then
// each running one, then the screens lent that no seat uses. Calm unless something needs doing:
// only an exception has a colour. `dense`: the list (44 px rows under its headings: seat, who,
// screens, state), else rows under the room, with the screens and devices in words. `tight`: a
// narrow window, without the list's screens, and with a state in the place of the devices. Someone
// else's seat, to one who is not an admin, says only whether it is free. `selected`: the seat lit
// in the room too; `picked` asks to light one (-1: none).
ColumnLayout {
    id: root

    property bool dense: false
    property bool tight: false
    property int selected: -1
    // the columns
    readonly property int seatWidth: Theme.px(!dense ? 222 : tight ? 150 : 190)
    readonly property int whoWidth: Theme.px(dense ? 150 : 210)
    readonly property int stateWidth: Theme.px(!dense ? 230 : tight ? 160 : 200)
    readonly property bool admin: Service.admin
    readonly property var mainScreens: Service.outputs.filter(o => o.connected && !o.seat && o.enabled)
    readonly property var lentFree: Service.outputs.filter(o => o.connected && !o.seat && !o.enabled)

    signal picked(int number)

    spacing: Theme.px(2)
    Accessible.role: Accessible.List
    Accessible.name: T.tr("Seats")

    // "Keyboard, mouse and controller": what kinds of devices a seat has
    function devicesInWords(ids: var): string {
        const kinds = [];
        for (const id of ids) {
            const d = Model.device(id);
            const k = d ? Model.kind(d) : "";
            const w = {
                keyboard: T.tr("keyboard"),
                pointer: T.tr("mouse"),
                touchpad: T.tr("touchpad"),
                controller: T.tr("controller"),
                audio: T.tr("headset"),
                webcam: T.tr("webcam")
            }[k];
            if (w && !kinds.includes(w))
                kinds.push(w);
        }
        const s = T.list(kinds);
        return s.charAt(0).toUpperCase() + s.slice(1);
    }

    // the state, calm or an exception: {text, icon, exc: "" | "warn" | "err"}
    function stateOf(s: var): var {
        if (s.hidden)
            return { text: "", icon: "", exc: "" };
        switch (s.view) {
        case "on":
            return { text: s.since ? T.f("since {time}", { time: Model.clock(s.since) }) : "", icon: "", exc: "" };
        case "locked":
            return { text: s.lockedSince ? T.n("Locked for {n} minute", "Locked for {n} minutes", Math.max(1, Model.minutesSince(s.lockedSince))) : T.tr("Locked"), icon: "lock", exc: "" };
        case "login":
            return { text: "", icon: "", exc: "" };
        case "off":
            return { text: T.tr("Screen off"), icon: "tv_off", exc: "" };
        case "starting":
            return { text: T.tr("Starting"), icon: "progress_activity", exc: "" };
        }
        const tag = Model.stateTag(s.view, s);
        return { text: tag.label, icon: tag.icon, exc: tag.kind === "err" ? "err" : "warn" };
    }

    // ---- the headings of the list ----
    RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Theme.gap4
        Layout.rightMargin: Theme.gap2
        Layout.preferredHeight: Theme.px(28)
        visible: root.dense
        spacing: Theme.gap4

        Txt {
            Layout.preferredWidth: root.seatWidth
            style: "h"
            text: T.tr("Seat")
            Accessible.ignored: true
        }
        Txt {
            Layout.preferredWidth: root.whoWidth
            Layout.fillWidth: root.tight
            style: "h"
            text: T.tr("Who")
            Accessible.ignored: true
        }
        Txt {
            Layout.fillWidth: true
            visible: !root.tight
            style: "h"
            text: T.tr("Screens")
            Accessible.ignored: true
        }
        Txt {
            Layout.preferredWidth: root.stateWidth
            style: "h"
            text: T.tr("State")
            Accessible.ignored: true
        }
        Item {
            implicitWidth: Theme.px(32)
        }
    }

    SeatRow {
        main: true
    }
    Repeater {
        model: Model.seats

        delegate: SeatRow {
            required property var modelData

            item: modelData
        }
    }

    // ---- a screen lent that no seat uses ----
    Repeater {
        model: root.admin && Service.onMain ? root.lentFree : []

        delegate: Rectangle {
            id: free

            required property var modelData

            Layout.fillWidth: true
            implicitHeight: Theme.px(root.dense ? 44 : 56)
            radius: Theme.rm
            color: root.selected === 0 ? Theme.c1 : "transparent"

            Behavior on color {
                ColorAnimation {
                    duration: Theme.d1
                }
            }

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: Theme.gap4
                anchors.rightMargin: Theme.gap2
                spacing: Theme.gap4

                Picker {
                    Layout.preferredWidth: root.seatWidth
                    Layout.fillWidth: root.tight
                    number: 0
                    icon: "desktop_windows"
                    title: Model.outputName(free.modelData)
                    subtitle: T.tr("free screen")
                    Accessible.name: T.f("Show {seat} in the room", { seat: title })
                }
                Txt {
                    Layout.fillWidth: true
                    visible: !root.tight
                    style: "sub"
                    text: T.tr("Lent by your desktop: no seat uses it")
                }
                Btn {
                    kind: "tonal"
                    size: "sm"
                    text: T.tr("Take back")
                    Accessible.name: T.f("Take back the {screen}", { screen: Model.outputName(free.modelData) })
                    onClicked: Actions.reclaim(free.modelData.name)
                }
            }
        }
    }

    // the seat's number and name (or a screen's icon and name): lights it in the room
    component Picker: Item {
        id: picker

        property int number: 0
        property int colour: number
        property string icon
        property string title
        property string subtitle

        Layout.fillWidth: false
        implicitWidth: inner.implicitWidth
        implicitHeight: Math.max(Theme.px(root.dense ? 36 : 44), inner.implicitHeight)
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.description: subtitle
        Accessible.checkable: true
        Accessible.checked: root.selected === number
        Accessible.onPressAction: pick()
        Keys.onSpacePressed: pick()
        Keys.onReturnPressed: pick()

        function pick(): void {
            root.picked(root.selected === number ? -1 : number);
        }

        RowLayout {
            id: inner

            anchors.fill: parent
            spacing: Theme.gap4

            SeatChip {
                visible: picker.icon === ""
                size: root.dense ? "s" : "m"
                number: picker.number
                colour: picker.colour
                Accessible.ignored: true
            }
            Icon {
                visible: picker.icon !== ""
                Layout.preferredWidth: Theme.px(root.dense ? 22 : 28)
                name: picker.icon
                size: 19
                color: Theme.onv
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                Txt {
                    Layout.fillWidth: true
                    style: "t3"
                    text: picker.title
                    Accessible.ignored: true
                }
                Txt {
                    Layout.fillWidth: true
                    visible: !root.dense && text !== ""
                    style: "sub"
                    text: picker.subtitle
                    Accessible.ignored: true
                }
            }
        }
        Rectangle {
            anchors.fill: parent
            anchors.margins: -Theme.px(2)
            visible: picker.activeFocus
            radius: Theme.px(12)
            color: "transparent"
            border.width: Theme.px(2)
            border.color: Theme.p
        }
        TapHandler {
            onTapped: picker.pick()
        }
        HoverHandler {
            cursorShape: Qt.PointingHandCursor
        }
    }

    // a seat's state (`stateOf`), in words; an exception is the only one in colour
    component StateCell: Item {
        id: cell

        property var st
        readonly property bool exc: st.exc !== ""
        readonly property color fg: !exc ? Theme.onv : st.exc === "err" ? Theme.onerrc : Theme.onwarnc

        implicitHeight: exc ? Theme.px(28) : said.implicitHeight

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            visible: cell.exc
            width: Math.min(parent.width, said.implicitWidth + Theme.px(20))
            height: Theme.px(28)
            radius: Theme.rs
            color: cell.st.exc === "err" ? Theme.errc : Theme.warnc
        }
        RowLayout {
            id: said

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.leftMargin: cell.exc ? Theme.px(10) : 0
            anchors.rightMargin: anchors.leftMargin
            anchors.verticalCenter: parent.verticalCenter
            visible: cell.st.text !== ""
            spacing: Theme.px(6)

            Icon {
                visible: cell.st.icon !== ""
                name: cell.st.icon
                size: 16
                color: cell.fg
            }
            Txt {
                Layout.fillWidth: true
                size: 12.5
                font.weight: cell.exc ? Font.Medium : Font.Normal
                color: cell.fg
                text: cell.st.text
            }
        }
    }

    // ---- one seat ----
    component SeatRow: Rectangle {
        id: row

        property var item: null
        property bool main: false
        readonly property var s: main ? ({
                seat: T.tr("Main"),
                user: "",
                outputs: root.mainScreens.map(o => o.name),
                devices: [],
                number: 1,
                colour: 1,
                view: "on"
            }) : item
        readonly property bool veiled: !main && !!s.hidden
        readonly property bool own: !main && s.seat === Service.mySeat
        // the admin knows every seat; whoever else, their own
        readonly property bool known: root.admin ? true : main ? Service.onMain : own
        readonly property var st: main || !known ? ({ text: "", icon: "", exc: "" }) : root.stateOf(s)
        readonly property string screens: known ? s.outputs.map(o => Model.outputNameOf(o)).join(", ") : ""
        readonly property string who: {
            if (main)
                return Service.onMain ? T.tr("you") : T.p("feminine", "In use");
            if (veiled)
                return s.state === "greeter" ? T.p("feminine", "Free") : T.p("feminine", "In use");
            if (own && !root.admin)
                return T.tr("you");
            if (s.user)
                return s.user;
            return s.view === "login" ? T.p("feminine", "Free") : "";
        }
        readonly property bool quiet: veiled || main && !Service.onMain || !s.user && !own
        readonly property string devices: known && !root.dense ? root.devicesInWords((main ? Service.devices.filter(d => !d.seat && d.present) : Model.devicesOf(s.seat)).map(d => d.id)) : ""
        readonly property bool opens: main ? root.admin : root.admin || own

        Layout.fillWidth: true
        implicitHeight: Math.max(Theme.px(root.dense ? 44 : 56), cells.implicitHeight + Theme.px(root.dense ? 8 : 12))
        radius: Theme.rm
        color: root.selected === s.number ? Theme.c1 : "transparent"

        Behavior on color {
            ColorAnimation {
                duration: Theme.d1
            }
        }

        RowLayout {
            id: cells

            anchors.fill: parent
            anchors.leftMargin: Theme.gap4
            anchors.rightMargin: Theme.gap2
            spacing: Theme.gap4

            Picker {
                Layout.preferredWidth: root.seatWidth
                Layout.fillWidth: root.tight && !root.dense
                number: row.s.number
                colour: row.s.colour
                title: row.s.seat
                subtitle: row.screens
                Accessible.name: T.f("Show {seat} in the room", { seat: row.s.seat })
            }
            ColumnLayout {
                Layout.preferredWidth: root.whoWidth
                Layout.fillWidth: !root.dense || root.tight
                spacing: 0
                Txt {
                    Layout.fillWidth: true
                    color: row.quiet ? Theme.onv : Theme.on
                    text: row.who
                }
                Txt {
                    Layout.fillWidth: true
                    visible: text !== "" && !under.visible
                    style: "sub"
                    text: row.devices
                }
                StateCell {
                    id: under

                    Layout.fillWidth: true
                    visible: root.tight && !root.dense && row.st.text !== ""
                    st: row.st
                }
            }
            Txt {
                Layout.fillWidth: true
                visible: root.dense && !root.tight
                size: 13
                color: Theme.onv
                text: row.screens
            }
            // the main seat has no state: under the room its devices take the space, in the list the
            // columns stay in line
            StateCell {
                visible: root.dense || !root.tight && !row.main
                Layout.preferredWidth: root.stateWidth
                st: row.st
            }
            Item {
                implicitWidth: Theme.px(32)
                implicitHeight: Theme.px(32)

                Btn {
                    anchors.centerIn: parent
                    visible: row.opens
                    kind: "ghost"
                    size: "sm"
                    icon: "chevron_right"
                    tip: row.own && !root.admin ? T.tr("Open your seat") : T.f("Open {seat}", { seat: row.s.seat })
                    onClicked: Nav.openSeat(row.main ? "" : row.s.seat)
                }
            }
        }
    }
}
