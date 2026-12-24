pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services

// The seats as rows, one a seat, with the room's numbers and colours: the main seat first, then
// each running one, then the screens lent that no seat uses. Calm unless something needs doing:
// only an exception has a colour. `dense`: the list (44 px rows under its headings: seat, who,
// screens, state), else rows under the room, with the screens and devices in words. Someone
// else's seat, to one who is not an admin, says only whether it is free. `selected`: the seat lit
// in the room too; `picked` asks to light one (-1: none).
ColumnLayout {
    id: root

    property bool dense: false
    property int selected: -1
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
        Accessible.ignored: true

        Txt {
            Layout.preferredWidth: Theme.px(190)
            style: "h"
            text: T.tr("Seat")
        }
        Txt {
            Layout.preferredWidth: Theme.px(150)
            style: "h"
            text: T.tr("Who")
        }
        Txt {
            Layout.fillWidth: true
            style: "h"
            text: T.tr("Screens")
        }
        Txt {
            Layout.preferredWidth: Theme.px(200)
            style: "h"
            text: T.tr("State")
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
                    Layout.preferredWidth: Theme.px(root.dense ? 190 : 222)
                    number: 0
                    icon: "desktop_windows"
                    title: Model.outputName(free.modelData)
                    subtitle: T.tr("free screen")
                    Accessible.name: T.f("Show {seat} in the room", { seat: title })
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    text: T.tr("Lent by your desktop: no seat uses it")
                }
                Btn {
                    kind: "tonal"
                    size: "sm"
                    text: T.tr("Take back")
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
        Keys.onSpacePressed: root.picked(root.selected === number ? -1 : number)
        Keys.onReturnPressed: root.picked(root.selected === number ? -1 : number)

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
            onTapped: root.picked(root.selected === picker.number ? -1 : picker.number)
        }
        HoverHandler {
            cursorShape: Qt.PointingHandCursor
        }
    }

    // a seat's exception: the only state in colour
    component Exception: Rectangle {
        id: exc

        property string text
        property string icon
        property string kind: "warn"

        implicitWidth: excRow.implicitWidth + Theme.px(20)
        implicitHeight: Theme.px(28)
        radius: Theme.rs
        color: kind === "err" ? Theme.errc : Theme.warnc

        RowLayout {
            id: excRow

            anchors.centerIn: parent
            spacing: Theme.px(6)

            Icon {
                name: exc.icon
                size: 16
                color: exc.kind === "err" ? Theme.onerrc : Theme.onwarnc
            }
            Txt {
                size: 12.5
                font.weight: Font.Medium
                color: exc.kind === "err" ? Theme.onerrc : Theme.onwarnc
                text: exc.text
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
                Layout.preferredWidth: Theme.px(root.dense ? 190 : 222)
                number: row.s.number
                colour: row.s.colour
                title: row.s.seat
                subtitle: row.screens
                Accessible.name: T.f("Show {seat} in the room", { seat: row.s.seat })
            }
            ColumnLayout {
                Layout.preferredWidth: Theme.px(root.dense ? 150 : 210)
                Layout.fillWidth: !root.dense
                spacing: 0
                Txt {
                    Layout.fillWidth: true
                    color: row.quiet ? Theme.onv : Theme.on
                    text: row.who
                }
                Txt {
                    Layout.fillWidth: true
                    visible: text !== ""
                    style: "sub"
                    text: row.devices
                }
            }
            Txt {
                Layout.fillWidth: true
                visible: root.dense
                size: 13
                color: Theme.onv
                text: row.screens
            }
            // the main seat has no state: under the room its devices take the space, in the list the
            // columns stay in line
            Item {
                visible: root.dense || !row.main
                Layout.preferredWidth: Theme.px(root.dense ? 200 : 230)
                implicitHeight: Theme.px(28)

                RowLayout {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: row.st.exc === "" && row.st.text !== ""
                    spacing: Theme.px(6)

                    Icon {
                        visible: row.st.icon !== ""
                        name: row.st.icon
                        size: 16
                        color: Theme.onv
                    }
                    Txt {
                        size: 12.5
                        color: Theme.onv
                        text: row.st.text
                    }
                }
                Exception {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: row.st.exc !== ""
                    kind: row.st.exc
                    icon: row.st.icon
                    text: row.st.text
                }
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
