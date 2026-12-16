pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The seats: the computer's own first, then each running seat as a card (a list past six), and
// those stopped lately, to start again as they were.
Page {
    id: page

    readonly property var seats: Model.seats
    // the screens of the computer's own desktop, and those it lends that no seat uses
    readonly property var mainScreens: Service.outputs.filter(o => o.connected && !o.seat && o.enabled)
    readonly property var lentFree: Service.outputs.filter(o => o.connected && !o.seat && !o.enabled)
    readonly property string view: Prefs.seatsView === "auto" ? (seats.length > 6 ? "list" : "cards") : Prefs.seatsView
    readonly property bool admin: Service.admin

    title: T.tr("Seats")
    summary: {
        if (!seats.length)
            return T.tr("No seat besides the main one");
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
                { value: "cards", icon: "grid_view", label: "" },
                { value: "list", icon: "view_list", label: "" }
            ]
            onPicked: v => Prefs.set("seats_view", v)
        },
        Btn {
            visible: page.admin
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
        const freeDev = Service.devices.filter(d => d.present && d.selectable && !d.seat && !d.hub && d.removable !== "fixed");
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
            sub: T.f("{keyboard} and {mouse}, on ports {a} and {b}", { keyboard: kb[0].name, mouse: ms[0].name, a: Model.port(kb[0]), b: Model.port(ms[0]) })
        } : {
            icon: "warning",
            title: T.tr("No free keyboard or mouse"),
            sub: T.tr("Plug in a USB keyboard and mouse: yours stay yours")
        });
        out.push({
            info: true,
            icon: "info",
            title: T.tr("Who sits there"),
            sub: T.tr("Someone from People, or anyone with the login screen")
        });
        return out;
    }

    // ---- the main seat ----
    Card {
        Layout.fillWidth: true
        visible: page.seats.length > 0 && page.view === "cards"
        implicitHeight: mainRow.implicitHeight + Theme.px(32)

        RowLayout {
            id: mainRow

            anchors.fill: parent
            anchors.margins: Theme.px(16)
            anchors.leftMargin: Theme.px(18)
            spacing: Theme.px(16)

            SeatChip {
                size: "l"
                number: 1
            }
            ColumnLayout {
                Layout.preferredWidth: Theme.px(250)
                Layout.fillWidth: false
                spacing: 0

                RowLayout {
                    spacing: Theme.px(8)
                    Txt {
                        style: "t2"
                        text: T.tr("Main")
                    }
                    Tag {
                        visible: Service.onMain
                        kind: "p"
                        text: T.tr("you")
                    }
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    text: page.mainScreens.map(o => Model.outputName(o)).join(" · ")
                }
            }

            // a lent screen nobody uses: take it back
            Rectangle {
                Layout.fillWidth: true
                Layout.preferredWidth: Theme.px(400)
                visible: page.lentFree.length > 0
                implicitHeight: lentRow.implicitHeight + Theme.px(20)
                radius: Theme.px(16)
                color: Theme.c2

                RowLayout {
                    id: lentRow

                    anchors.fill: parent
                    anchors.margins: Theme.px(10)
                    anchors.leftMargin: Theme.px(12)
                    spacing: Theme.px(10)

                    Icon {
                        name: "screen_share"
                        color: Theme.p
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Txt {
                            Layout.fillWidth: true
                            font.weight: Font.Medium
                            text: page.lentFree.length === 1 ? T.f("{screen} lent", { screen: Model.outputName(page.lentFree[0]) }) : T.n("{n} screen lent", "{n} screens lent", page.lentFree.length)
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            text: T.tr("Free: no seat uses it")
                        }
                    }
                    Btn {
                        visible: page.admin && Service.onMain && page.lentFree.length === 1
                        kind: "ghost"
                        size: "sm"
                        text: T.tr("Take back")
                        onClicked: Actions.reclaim(page.lentFree[0].name)
                    }
                }
            }
            Item {
                Layout.fillWidth: true
                visible: page.lentFree.length === 0
            }
            OpenButton {
                onClicked: Nav.openSeat("")
            }
        }
    }

    // ---- the seats, as cards ----
    GridLayout {
        id: grid

        Layout.fillWidth: true
        visible: page.seats.length > 0 && page.view === "cards"
        columns: 2
        columnSpacing: Theme.px(14)
        rowSpacing: Theme.px(14)

        Repeater {
            model: page.view === "cards" ? page.seats : []

            delegate: SeatCard {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: (grid.width - grid.columnSpacing) / 2
            }
        }
    }

    // ---- the seats, as a list ----
    Card {
        Layout.fillWidth: true
        visible: page.seats.length > 0 && page.view === "list"
        implicitHeight: listCol.implicitHeight + Theme.px(12)

        ColumnLayout {
            id: listCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(6)
            spacing: Theme.px(2)

            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.px(14)
                Layout.rightMargin: Theme.px(14)
                Layout.topMargin: Theme.px(8)
                Layout.bottomMargin: Theme.px(6)
                spacing: Theme.px(14)

                Item {
                    implicitWidth: Theme.px(28)
                }
                Txt {
                    Layout.preferredWidth: Theme.px(150)
                    size: 12
                    color: Theme.onv
                    font.weight: Font.Medium
                    text: T.tr("Seat")
                }
                Txt {
                    Layout.preferredWidth: Theme.px(150)
                    size: 12
                    color: Theme.onv
                    font.weight: Font.Medium
                    text: T.tr("Who")
                }
                Txt {
                    Layout.fillWidth: true
                    size: 12
                    color: Theme.onv
                    font.weight: Font.Medium
                    text: T.tr("Screens")
                }
                Txt {
                    Layout.preferredWidth: Theme.px(170)
                    size: 12
                    color: Theme.onv
                    font.weight: Font.Medium
                    text: T.tr("State")
                }
                Item {
                    implicitWidth: Theme.px(72)
                }
            }

            SeatRow {
                main: true
            }
            Repeater {
                model: page.view === "list" ? page.seats : []

                delegate: SeatRow {
                    required property var modelData

                    item: modelData
                }
            }
        }
    }

    // ---- stopped lately ----
    ColumnLayout {
        Layout.fillWidth: true
        visible: page.recent.length > 0
        spacing: Theme.px(10)

        Txt {
            Layout.leftMargin: Theme.px(4)
            style: "lbl"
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
                                const what = m.outputs.map(o => Model.outputNameOf(o)).concat([page.devicesInWords(m.devices)]).filter(x => x);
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
                        onClicked: Service.ask("forget", { seat: gone.modelData.seat }, () => Service.ask("recent", null, a => Service.recent = a.recent || []))
                    }
                    Btn {
                        visible: page.admin
                        kind: "tonal"
                        size: "sm"
                        icon: "replay"
                        text: T.tr("Restart as it was")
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

    // "keyboard and mouse": what kinds of devices a seat had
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
                webcam: T.tr("webcam"),
                hub: T.tr("hub")
            }[k];
            if (w && !kinds.includes(w))
                kinds.push(w);
        }
        return T.list(kinds);
    }

    // the line under who is in a seat
    function personLine(s: var): string {
        switch (s.view) {
        case "login":
            return T.tr("Whoever sits there signs in with their account");
        case "locked":
            return s.lockedSince ? T.n("Screen locked for {n} minute", "Screen locked for {n} minutes", Math.max(1, Model.minutesSince(s.lockedSince))) : T.tr("Screen locked");
        case "off":
            return T.tr("The screen is off: the session stays open");
        case "starting":
            return T.tr("Starting…");
        case "waiting":
            return T.tr("Its screen is not there: it comes back with it");
        case "error":
            return T.tr("It does not answer: restart it, or stop it");
        case "stopping":
            return T.f("Stops at {time}: time to save", { time: Model.clock(s.stopping) });
        }
        return s.since ? T.f("Signed in at {time}", { time: Model.clock(s.since) }) : T.tr("Signed in");
    }

    // "Open ›"
    component OpenButton: Btn {
        kind: "tonal"
        size: "sm"
        text: T.tr("Open")
        trailing: "chevron_right"
    }

    // ---- one seat, as a card ----
    component SeatCard: Card {
        id: card

        required property var modelData
        readonly property var s: modelData
        readonly property var tag: Model.stateTag(s.view, s)
        readonly property bool mine: s.seat === Service.mySeat
        // drives are on their own page; hubs say nothing by themselves
        readonly property var devs: Model.devicesOf(s.seat).filter(d => !d.hub && !(d.kinds || []).includes("storage"))
        readonly property var shared: Model.sharedWith(s.seat)

        implicitHeight: Math.max(Theme.px(236), cardCol.implicitHeight + Theme.px(32))
        border.width: mine && !Service.admin ? Theme.px(2) : 0
        border.color: Theme.alpha(Theme.p, 0.55)

        ColumnLayout {
            id: cardCol

            anchors.fill: parent
            anchors.margins: Theme.px(16)
            spacing: Theme.px(12)

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(12)

                SeatChip {
                    size: "l"
                    number: card.s.number
                    colour: card.s.colour
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    RowLayout {
                        spacing: Theme.px(8)
                        Txt {
                            style: "t2"
                            text: card.s.seat
                        }
                        Tag {
                            visible: card.mine
                            kind: "p"
                            text: T.tr("you")
                        }
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        text: card.s.outputs.length ? card.s.outputs.map(o => Model.outputNameOf(o)).join(" · ") : T.tr("No screen")
                    }
                }
                Tag {
                    Layout.alignment: Qt.AlignTop
                    kind: card.tag.kind
                    icon: card.tag.icon
                    spin: !!card.tag.spin
                    text: card.tag.label
                }
            }

            // who is in it
            Rectangle {
                Layout.fillWidth: true
                implicitHeight: who.implicitHeight + Theme.px(20)
                radius: Theme.px(16)
                color: Theme.c2

                RowLayout {
                    id: who

                    anchors.fill: parent
                    anchors.margins: Theme.px(10)
                    anchors.leftMargin: Theme.px(12)
                    spacing: Theme.px(10)

                    Avatar {
                        visible: card.s.user !== ""
                        user: card.s.user
                        side: 30
                        colour: card.s.colour
                    }
                    Icon {
                        visible: card.s.user === ""
                        Layout.preferredWidth: Theme.px(30)
                        name: "login"
                        color: Theme.onv
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Txt {
                            Layout.fillWidth: true
                            font.weight: Font.Medium
                            text: card.s.user || T.tr("Nobody")
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            text: page.personLine(card.s)
                        }
                    }
                }
            }

            // what it holds, what is shared with it
            Flow {
                Layout.fillWidth: true
                spacing: Theme.px(6)

                Repeater {
                    model: card.devs.slice(0, 4)

                    delegate: Tag {
                        required property var modelData

                        readonly property bool port: (modelData.kinds || [])[0] === "port"

                        kind: modelData.present || port ? "" : "warn"
                        icon: port ? "usb" : modelData.present ? Model.deviceIcon(modelData) : "power_off"
                        text: port ? T.f("USB port {port}", { port: modelData.id }) : modelData.present ? Model.shortName(modelData) : T.f("{device}, unplugged", { device: Model.shortName(modelData) })
                    }
                }
                Tag {
                    visible: card.devs.length > 4
                    text: T.f("+{n}", { n: card.devs.length - 4 })
                }
                Repeater {
                    model: card.shared

                    delegate: Tag {
                        required property var modelData

                        kind: "ter"
                        icon: (modelData.device.kinds || []).includes("storage") ? "hard_drive" : "share"
                        text: modelData.ro ? T.f("{device}, read only", { device: Model.name(modelData.device) }) : T.f("{device} from the main seat", { device: Model.shortName(modelData.device) })
                    }
                }
            }

            Item {
                Layout.fillHeight: true
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(6)

                OpenButton {
                    onClicked: Nav.openSeat(card.s.seat)
                }
                Item {
                    Layout.fillWidth: true
                }
                Btn {
                    kind: "ghost"
                    size: "sm"
                    icon: "visibility"
                    tip: T.tr("Show the name on its screens")
                    onClicked: Actions.show(card.s)
                }
                Btn {
                    visible: Service.admin
                    kind: "ghost"
                    size: "sm"
                    icon: "restart_alt"
                    tip: T.tr("Restart")
                    busy: !!Actions.busy[card.s.seat]
                    enabled: card.s.view !== "starting"
                    onClicked: Actions.restart(card.s, null)
                }
                Btn {
                    visible: Service.admin
                    kind: "ghost"
                    size: "sm"
                    icon: "stop_circle"
                    tip: T.tr("Stop")
                    fgColor: Theme.err
                    enabled: card.s.view !== "starting"
                    onClicked: Nav.ask("stop", { seat: card.s.seat })
                }
            }
        }
    }

    // ---- one seat, as a row of the list ----
    component SeatRow: Rectangle {
        id: row

        property var item: null
        property bool main: false
        readonly property var s: main ? ({
                seat: T.tr("Main"),
                user: Service.onMain ? Service.me : "",
                outputs: page.mainScreens.map(o => o.name),
                number: 1,
                colour: 1,
                view: "on"
            }) : item
        readonly property var tag: Model.stateTag(s.view, s)
        readonly property bool mine: main ? Service.onMain : s.seat === Service.mySeat

        Layout.fillWidth: true
        implicitHeight: Theme.px(48)
        radius: Theme.px(16)
        color: mine ? Theme.alpha(Theme.p, 0.08) : "transparent"

        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Theme.px(14)
            anchors.rightMargin: Theme.px(8)
            spacing: Theme.px(14)

            SeatChip {
                number: row.s.number
                colour: row.s.colour
            }
            Txt {
                Layout.preferredWidth: Theme.px(150)
                font.weight: Font.Medium
                text: row.s.seat
            }
            Txt {
                Layout.preferredWidth: Theme.px(150)
                color: Theme.onv
                text: row.s.user || "—"
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                size: 13
                text: row.s.outputs.map(o => Model.outputNameOf(o)).join(" · ")
            }
            Item {
                Layout.preferredWidth: Theme.px(170)
                implicitHeight: rowTag.implicitHeight
                Tag {
                    id: rowTag

                    kind: row.tag.kind
                    icon: row.tag.icon
                    spin: !!row.tag.spin
                    text: row.tag.label
                }
            }
            RowLayout {
                Layout.preferredWidth: Theme.px(72)
                Layout.fillWidth: false
                spacing: Theme.px(2)
                Item {
                    Layout.fillWidth: true
                }
                Btn {
                    kind: "ghost"
                    size: "sm"
                    icon: "visibility"
                    tip: T.tr("Show the name on its screens")
                    onClicked: Actions.show(row.main ? null : row.s)
                }
                Btn {
                    kind: "ghost"
                    size: "sm"
                    icon: "chevron_right"
                    tip: T.f("Open {seat}", { seat: row.s.seat })
                    onClicked: Nav.openSeat(row.main ? "" : row.s.seat)
                }
            }
        }
    }
}
