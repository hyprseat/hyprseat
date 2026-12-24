pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Services.Pipewire
import qs.services
import qs.components

// What the panel by the bar holds. At a seat: its sticks, volume and audio output, its devices,
// what is shared with it; Lock and Sign out. For an admin at the main seat: the setups, the
// seats, the screens to lend, the login screen, a new seat. When the service does not answer,
// it says so; Lock and Sign out stay.
ColumnLayout {
    id: root

    readonly property bool down: Service.known && !Service.up
    readonly property bool adminView: Service.onMain && Service.admin
    readonly property var here: Service.onMain ? null : Model.seat(Service.mySeat)
    readonly property int number: here ? here.number : 1
    readonly property int colour: here ? here.colour : 1

    spacing: Theme.px(16)

    // after the panel comes out: the chip springs, the rows come one after the other; the panel
    // calls it once it shows (out from under Caelestia's bar it comes whole, and does not)
    Arrive {
        id: arrive

        column: root
        after: Theme.d1
    }
    function play(whole: bool): void {
        if (whole || Theme.still)
            return;
        chip.scale = 0.4;
        bounce.start();
        arrive.play();
    }

    // ---- who and where ----
    RowLayout {
        Layout.fillWidth: true
        Layout.margins: Theme.px(6)
        Layout.bottomMargin: Theme.px(2)
        spacing: Theme.px(14)

        SeatChip {
            id: chip

            size: "l"
            number: root.number
            colour: root.colour

            SequentialAnimation on scale {
                id: bounce

                running: false
                PauseAnimation {
                    duration: Theme.d1
                }
                NumberAnimation {
                    to: 1
                    duration: Theme.d2
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.spring
                }
            }
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.px(1)
            Txt {
                Layout.fillWidth: true
                style: "t2"
                elide: Text.ElideRight
                text: Service.onMain ? T.tr("Main") : Service.mySeat
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                elide: Text.ElideRight
                text: {
                    if (root.adminView)
                        return Service.me + " · " + T.tr("admin");
                    const outs = Service.onMain ? Service.outputs.filter(o => o.connected && !o.seat && o.enabled) : Model.outputsOf(Service.mySeat);
                    return [Service.me].concat(outs.length ? [T.list(outs.map(o => Model.outputName(o)))] : []).join(" · ");
                }
            }
        }
        Btn {
            kind: "ghost"
            icon: "open_in_new"
            tip: T.tr("Open Hyprseat")
            onClicked: Service.onMain ? Nav.open("seats", "") : Nav.openSeat(Service.mySeat)
        }
    }

    // ---- the service does not answer ----
    Rectangle {
        Layout.fillWidth: true
        visible: root.down
        implicitHeight: downCol.implicitHeight + Theme.px(32)
        radius: Theme.px(20)
        color: Theme.errc
        Accessible.role: Accessible.AlertMessage
        Accessible.name: T.tr("Hyprseat does not answer")

        ColumnLayout {
            id: downCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(16)
            spacing: Theme.px(10)

            RowLayout {
                spacing: Theme.px(10)
                Icon {
                    name: "cloud_off"
                    color: Theme.onerrc
                }
                Txt {
                    font.weight: Font.DemiBold
                    color: Theme.onerrc
                    text: T.tr("Hyprseat does not answer")
                }
            }
            Txt {
                Layout.fillWidth: true
                size: 13
                wrapMode: Text.Wrap
                color: Theme.onerrc
                text: Service.why || (root.adminView ? T.tr("The seats that are on go on working, but they cannot be changed from here.") : T.tr("Your seat goes on working. Drives and shares come back when it starts again."))
            }
            RowLayout {
                spacing: Theme.px(8)
                Btn {
                    size: "sm"
                    bgColor: Theme.onerrc
                    fgColor: Theme.errc
                    text: T.tr("Try again")
                    onClicked: Service.retry()
                }
                Btn {
                    kind: "text"
                    size: "sm"
                    fgColor: Theme.onerrc
                    text: T.tr("What to do")
                    onClicked: Qt.openUrlExternally(Links.guide)
                }
            }
        }
    }

    // ================= at a seat =================

    // ---- sticks ----
    ColumnLayout {
        id: sticks

        // the drives you have, those you ejected that are still plugged in, and those at your
        // seat that do not open
        readonly property var list: Service.media.filter(m => (m.doors || []).some(d => d.user === Service.me) || (m.ejected || []).includes(Service.me) || (m.locked || m.problem) && !(m.doors || []).length && here(Model.device(m.device)))
        function here(d: var): bool {
            return !!d && (d.seat === Service.mySeat || (d.shared || []).some(w => w.split(":")[0] === Service.mySeat));
        }

        Layout.fillWidth: true
        visible: !root.adminView && !root.down && list.length > 0
        spacing: Theme.px(8)

        Txt {
            Layout.leftMargin: Theme.px(6)
            style: "h"
            text: T.tr("Drives")
            Accessible.role: Accessible.Heading
        }
        Repeater {
            model: sticks.list

            delegate: Stick {
                Layout.fillWidth: true
            }
        }
    }

    // ---- volume and output ----
    Rectangle {
        id: sound

        readonly property var sink: Pipewire.defaultAudioSink
        readonly property var sinks: Pipewire.nodes.values.filter(n => n.isSink && !n.isStream && n.audio)
        readonly property real volume: sink && sink.audio ? sink.audio.volume * 100 : 0
        readonly property bool muted: !!(sink && sink.audio && sink.audio.muted)

        // a screen's speakers by the screen's name, as the rest of Hyprseat calls it
        function label(n: var): string {
            const nick = n.nickname || "";
            const o = Service.outputs.find(x => x.connected && x.model && nick.includes(x.model));
            if (o)
                return Model.outputName(o);
            // at a seat the sound broker shows only the seat's own outputs: its one screen's
            // speakers are the one HDMI or DisplayPort output there
            const mine = Service.onMain ? null : Model.seat(Service.mySeat);
            const screens = mine ? mine.outputs || [] : [];
            if (screens.length === 1 && icon(n) === "tv" && sinks.filter(x => icon(x) === "tv").length === 1)
                return Model.outputNameOf(screens[0]);
            return nick || n.description || n.name;
        }
        function icon(n: var): string {
            const s = (n.name + " " + (n.description || "")).toLowerCase();
            if (s.includes("hdmi") || s.includes("displayport"))
                return "tv";
            if (s.includes("bluez") || s.includes("usb") || s.includes("headset") || s.includes("headphone"))
                return "headphones";
            return "speaker";
        }

        Layout.fillWidth: true
        visible: !root.adminView && !root.down && Prefs.panelVolume && sink !== null
        implicitHeight: soundCol.implicitHeight + Theme.px(26)
        radius: Theme.px(20)
        color: Theme.c1

        PwObjectTracker {
            objects: sound.sinks
        }

        ColumnLayout {
            id: soundCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(14)
            spacing: Theme.px(12)

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(12)

                Icon {
                    name: sound.muted || sound.volume === 0 ? "volume_off" : sound.volume < 50 ? "volume_down" : "volume_up"
                    color: Theme.onv

                    MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: if (sound.sink && sound.sink.audio)
                            sound.sink.audio.muted = !sound.sink.audio.muted
                    }
                }
                Range {
                    Layout.fillWidth: true
                    label: T.tr("Volume")
                    value: sound.volume
                    onMoved: v => {
                        if (sound.sink && sound.sink.audio) {
                            sound.sink.audio.muted = false;
                            sound.sink.audio.volume = v / 100;
                        }
                    }
                }
                Txt {
                    Layout.preferredWidth: Theme.px(36)
                    horizontalAlignment: Text.AlignRight
                    style: "mono"
                    color: Theme.onv
                    text: Math.round(sound.volume) + "%"
                }
            }
            Seg {
                Layout.fillWidth: true
                visible: sound.sinks.length > 1
                tray: Theme.c2
                label: T.tr("Audio output")
                value: sound.sink ? sound.sink.id : -1
                options: sound.sinks.slice(0, 3).map(n => ({
                            value: n.id,
                            label: sound.label(n),
                            icon: sound.icon(n)
                        }))
                onPicked: v => {
                    const n = sound.sinks.find(x => x.id === v);
                    if (n)
                        Pipewire.preferredDefaultAudioSink = n;
                }
            }
        }
    }

    // ---- this seat's devices ----
    ColumnLayout {
        id: devs

        readonly property var list: (Service.onMain ? [] : Model.devicesOf(Service.mySeat)).filter(d => !d.hub && !(d.kinds || []).includes("storage") && !(d.kinds || []).includes("port"))

        Layout.fillWidth: true
        visible: !root.adminView && !root.down && Prefs.panelDevices && list.length > 0
        spacing: Theme.px(8)

        Txt {
            Layout.leftMargin: Theme.px(6)
            style: "h"
            text: T.tr("On this seat")
            Accessible.role: Accessible.Heading
        }
        Flow {
            Layout.fillWidth: true
            spacing: Theme.px(6)

            Repeater {
                model: devs.list

                delegate: Tag {
                    required property var modelData
                    readonly property var why: Model.awayTag(modelData)

                    kind: modelData.present ? "" : why.kind
                    icon: modelData.present ? Model.deviceIcon(modelData) : why.icon
                    text: [Model.shortName(modelData), Model.away(modelData)].filter(x => x).join(", ")
                    Accessible.description: modelData.present ? Model.port(modelData) : Model.off(modelData) ? T.tr("Off: it comes here when you turn it on") : modelData.unpaired ? T.tr("Not paired: it comes back here once it is paired again") : T.tr("Unplugged: it comes back here when you plug it in again")
                }
            }
        }
    }

    // ---- shared with you ----
    ColumnLayout {
        id: shared

        readonly property var list: Service.onMain ? [] : Service.devices.filter(d => (d.shared || []).some(w => w.split(":")[0] === Service.mySeat) && !(d.kinds || []).includes("storage"))

        Layout.fillWidth: true
        visible: !root.adminView && !root.down && list.length > 0
        spacing: Theme.px(8)

        Txt {
            Layout.leftMargin: Theme.px(6)
            style: "h"
            text: T.tr("Shared with you")
            Accessible.role: Accessible.Heading
        }
        Repeater {
            model: shared.list

            delegate: Rectangle {
                id: sh

                required property var modelData
                readonly property var others: (modelData.shared || []).map(w => w.split(":")[0]).filter(s => s !== Service.mySeat).map(s => s === "seat0" ? T.tr("Main") : s)

                Layout.fillWidth: true
                implicitHeight: shRow.implicitHeight + Theme.px(20)
                radius: Theme.px(20)
                color: Theme.c1

                RowLayout {
                    id: shRow

                    anchors.fill: parent
                    anchors.leftMargin: Theme.px(12)
                    anchors.rightMargin: Theme.px(12)
                    spacing: Theme.px(12)

                    IconBox {
                        name: Model.deviceIcon(sh.modelData)
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(1)
                        Txt {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            font.weight: Font.Medium
                            text: Model.name(sh.modelData)
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            elide: Text.ElideRight
                            text: sh.others.length ? T.f("{kind}, also of {seats}", { kind: Model.kindLabel(sh.modelData), seats: T.list(sh.others) }) : Model.kindLabel(sh.modelData)
                        }
                    }
                }
            }
        }
    }

    // ---- lock, sign out ----
    RowLayout {
        id: session

        // signing out closes every window: a second press says it is meant
        property bool sure: false

        Layout.fillWidth: true
        Layout.topMargin: Theme.px(4)
        visible: !root.adminView
        spacing: Theme.px(8)

        Btn {
            Layout.fillWidth: true
            kind: "tonal"
            icon: "lock"
            text: T.tr("Lock")
            onClicked: {
                Nav.panelOpen = false;
                Service.act("lock");
            }
        }
        Btn {
            Layout.fillWidth: true
            kind: session.sure ? "danger" : "dout"
            icon: "logout"
            text: session.sure ? T.tr("Sign out now") : T.tr("Sign out")
            tip: session.sure ? T.tr("Open windows are closed") : ""
            onClicked: {
                if (!session.sure) {
                    session.sure = true;
                    sureTimer.restart();
                    return;
                }
                Actions.signOut();
            }
        }
        Timer {
            id: sureTimer

            interval: 4000
            onTriggered: session.sure = false
        }
    }

    // ================= admin, at the main seat =================

    // ---- setups ----
    ColumnLayout {
        id: setups

        Layout.fillWidth: true
        visible: root.adminView && !root.down && Service.setups.length > 0
        spacing: Theme.px(8)

        Txt {
            Layout.leftMargin: Theme.px(6)
            style: "h"
            text: T.tr("Setups")
            Accessible.role: Accessible.Heading
        }
        Seg {
            Layout.fillWidth: true
            visible: Service.setups.length <= 3
            tray: Theme.c2
            label: T.tr("Setups")
            value: Actions.applying || Service.currentSetup
            options: Service.setups.map(x => ({
                        value: x.name,
                        label: x.name,
                        icon: ""
                    }))
            onPicked: v => setups.apply(v)
        }
        Flow {
            Layout.fillWidth: true
            visible: Service.setups.length > 3
            spacing: Theme.px(6)

            Repeater {
                model: Service.setups.length > 3 ? Service.setups : []

                delegate: Btn {
                    id: pill

                    required property var modelData
                    readonly property bool on: Service.currentSetup === modelData.name

                    size: "sm"
                    kind: on ? "tonal" : "ghost"
                    checked: on
                    busy: Actions.applying === modelData.name
                    icon: on ? "check" : ""
                    text: modelData.name
                    tip: on ? T.tr("Running now") : T.tr("Apply this setup")
                    onClicked: setups.apply(pill.modelData.name)
                }
            }
        }

        function apply(name: string): void {
            if (name !== Service.currentSetup)
                Actions.applySetup(name);
        }
    }

    // ---- the seats ----
    ColumnLayout {
        id: seats

        property string menu: ""

        Layout.fillWidth: true
        visible: root.adminView && !root.down
        spacing: Theme.px(8)

        Txt {
            Layout.leftMargin: Theme.px(6)
            style: "h"
            text: T.tr("Seats")
            Accessible.role: Accessible.Heading
        }
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: seatCol.implicitHeight + Theme.px(12)
            radius: Theme.px(20)
            color: Theme.c1

            ColumnLayout {
                id: seatCol

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(6)
                spacing: Theme.px(2)

                Txt {
                    Layout.margins: Theme.px(10)
                    visible: Model.seats.length === 0
                    style: "sub"
                    text: T.tr("No seat is on.")
                }
                Repeater {
                    model: Model.seats

                    delegate: ColumnLayout {
                        id: row

                        required property var modelData
                        readonly property var s: modelData
                        readonly property var tag: Model.stateTag(s.view, s)

                        Layout.fillWidth: true
                        spacing: Theme.px(2)

                        RowLayout {
                            Layout.fillWidth: true
                            Layout.topMargin: Theme.px(6)
                            Layout.bottomMargin: Theme.px(6)
                            Layout.leftMargin: Theme.px(8)
                            Layout.rightMargin: Theme.px(4)
                            spacing: Theme.px(10)

                            SeatChip {
                                number: row.s.number
                                colour: row.s.colour
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0
                                Txt {
                                    Layout.fillWidth: true
                                    elide: Text.ElideRight
                                    font.weight: Font.Medium
                                    text: row.s.seat
                                }
                                Txt {
                                    Layout.fillWidth: true
                                    style: "sub"
                                    elide: Text.ElideRight
                                    text: {
                                        const s = row.s;
                                        switch (s.view) {
                                        case "login":
                                            return T.p("feminine", "Free");
                                        case "locked":
                                            return s.user + " · " + T.tr("locked");
                                        case "off":
                                            return s.user + " · " + T.tr("screen off");
                                        case "starting":
                                            return T.tr("Starting");
                                        }
                                        return s.user;
                                    }
                                }
                            }
                            // only what needs doing has a colour
                            Rectangle {
                                readonly property bool shown: ["waiting", "error", "stopping"].includes(row.s.view)

                                visible: shown
                                implicitWidth: excRow.implicitWidth + Theme.px(20)
                                implicitHeight: Theme.px(28)
                                Layout.maximumWidth: Theme.px(170)
                                radius: Theme.rs
                                color: row.tag.kind === "err" ? Theme.errc : Theme.warnc
                                clip: true

                                RowLayout {
                                    id: excRow

                                    anchors.verticalCenter: parent.verticalCenter
                                    x: Theme.px(10)
                                    width: Math.min(implicitWidth, parent.width - Theme.px(20))
                                    spacing: Theme.px(6)

                                    Icon {
                                        name: row.tag.icon
                                        size: 16
                                        color: row.tag.kind === "err" ? Theme.onerrc : Theme.onwarnc
                                    }
                                    Txt {
                                        Layout.fillWidth: true
                                        size: 12.5
                                        font.weight: Font.Medium
                                        color: row.tag.kind === "err" ? Theme.onerrc : Theme.onwarnc
                                        text: row.tag.label
                                    }
                                }
                            }
                            Btn {
                                kind: "ghost"
                                size: "sm"
                                icon: "more_horiz"
                                checked: seats.menu === row.s.seat
                                tip: T.f("More for {seat}", { seat: row.s.seat })
                                onClicked: seats.menu = seats.menu === row.s.seat ? "" : row.s.seat
                            }
                        }
                        // its menu, under it
                        RowLayout {
                            Layout.fillWidth: true
                            Layout.leftMargin: Theme.px(46)
                            Layout.bottomMargin: Theme.px(6)
                            visible: seats.menu === row.s.seat
                            spacing: Theme.px(6)

                            Btn {
                                kind: "ghost"
                                size: "sm"
                                icon: "visibility"
                                tip: T.f("Show {seat} on its screens", { seat: row.s.seat })
                                onClicked: {
                                    seats.menu = "";
                                    Actions.show(row.s);
                                }
                            }
                            Btn {
                                kind: "tonal"
                                size: "sm"
                                icon: "restart_alt"
                                busy: !!Actions.busy[row.s.seat]
                                text: T.tr("Restart")
                                onClicked: {
                                    seats.menu = "";
                                    Actions.restart(row.s);
                                }
                            }
                            Btn {
                                kind: "dout"
                                size: "sm"
                                icon: "stop_circle"
                                text: T.tr("Stop…")
                                onClicked: {
                                    seats.menu = "";
                                    Nav.ask("stop", { seat: row.s.seat });
                                }
                            }
                            Item {
                                Layout.fillWidth: true
                            }
                        }
                    }
                }
            }
        }
    }

    // ---- your screens ----
    ColumnLayout {
        id: yours

        readonly property var list: Service.outputs.filter(o => o.connected && !o.seat && Model.outputKind(o) !== "laptop")

        Layout.fillWidth: true
        visible: root.adminView && !root.down && list.length > 0
        spacing: Theme.px(8)

        Txt {
            Layout.leftMargin: Theme.px(6)
            style: "h"
            text: T.tr("Your screens")
            Accessible.role: Accessible.Heading
        }
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: mineCol.implicitHeight + Theme.px(12)
            radius: Theme.px(20)
            color: Theme.c1

            ColumnLayout {
                id: mineCol

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(6)
                spacing: Theme.px(2)

                Repeater {
                    model: yours.list

                    delegate: RowLayout {
                        id: scr

                        required property var modelData
                        readonly property bool lent: !modelData.enabled

                        Layout.fillWidth: true
                        Layout.margins: Theme.px(6)
                        Layout.leftMargin: Theme.px(10)
                        spacing: Theme.px(10)

                        Icon {
                            name: Model.outputIcon(scr.modelData)
                            color: Theme.onv
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            Txt {
                                Layout.fillWidth: true
                                elide: Text.ElideRight
                                font.weight: Font.Medium
                                text: Model.outputName(scr.modelData)
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                elide: Text.ElideRight
                                text: scr.lent ? T.tr("Lent: free for the seats") : T.tr("On your desktop")
                            }
                        }
                        Btn {
                            size: "sm"
                            kind: "tonal"
                            text: scr.lent ? T.tr("Take back") : T.tr("Lend")
                            onClicked: scr.lent ? Actions.reclaim(scr.modelData.name) : Actions.lend(scr.modelData.name)
                        }
                    }
                }
            }
        }
    }

    // ---- the login screen lends: its name once, by its switch ----
    Rectangle {
        Layout.fillWidth: true
        Layout.leftMargin: Theme.px(6)
        Layout.rightMargin: Theme.px(6)
        visible: login.visible
        implicitHeight: 1
        color: Theme.olv
    }
    RowLayout {
        id: login

        Layout.fillWidth: true
        Layout.leftMargin: Theme.px(6)
        Layout.rightMargin: Theme.px(4)
        Layout.minimumHeight: Theme.px(48)
        visible: root.adminView && !root.down && Service.hello.login_screen !== undefined
        spacing: Theme.gap3

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.px(1)
            Txt {
                Layout.fillWidth: true
                text: T.tr("Login screen")
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                wrapMode: Text.Wrap
                text: Service.hello.login_screen_problem ? T.tr("The login screen does not lend the screens") : T.tr("Lends the screens even before you sign in")
            }
        }
        Toggle {
            label: T.tr("Login screen")
            checked: !!Service.hello.login_screen
            onToggled: on => Service.loginScreen(on)
        }
    }

    // a new seat: there, without shouting
    Btn {
        Layout.alignment: Qt.AlignLeft
        visible: root.adminView && !root.down
        kind: "ghost"
        icon: "add"
        text: T.tr("New seat…")
        onClicked: Nav.open("new-seat", "")
    }

    component Stick: Rectangle {
        id: stick

        required property var modelData
        readonly property var m: modelData
        readonly property var d: Model.device(m.device)
        readonly property var door: (m.doors || []).find(x => x.user === Service.me) || null
        readonly property bool out: !door && (m.ejected || []).includes(Service.me)
        readonly property string trouble: out ? "" : Model.driveTrouble(m)
        // what is there to say when nothing is wrong
        readonly property string state: {
            if (!door)
                return trouble ? "" : Model.driveState(m);
            const free = Math.max(0, (m.size || 0) - (m.used || 0));
            const space = m.size ? T.f("{size} · {free} free", { size: Model.bytes(m.size), free: Model.bytes(free) }) : "";
            return [door.readonly && !trouble ? T.tr("Read only") : "", space].filter(x => x).join(" · ");
        }
        property string phase: ""     // "", trying, open
        property var files: []

        function eject(force: bool): void {
            stick.phase = "trying";
            Service.ask("eject", { device: m.device, force: force }, r => {
                if (r.ok) {
                    stick.phase = "";
                } else if (r.open && r.open.length) {
                    stick.files = r.open;
                    stick.phase = "open";
                } else {
                    stick.phase = "";
                    Notify.error(r.error ? r.error.message : "");
                }
            });
        }

        implicitHeight: stickCol.implicitHeight + Theme.px(24)
        radius: Theme.px(20)
        color: Theme.c1

        ColumnLayout {
            id: stickCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(12)
            spacing: Theme.px(10)

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(12)

                IconBox {
                    name: stick.out ? "check" : stick.m.locked ? "lock" : "usb"
                    color: stick.out ? Theme.okc : Theme.c3
                    fg: stick.out ? Theme.onokc : Theme.onv
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(1)
                    Txt {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        font.weight: Font.Medium
                        text: stick.d ? Model.name(stick.d) : stick.m.label || stick.m.dev
                    }
                    Txt {
                        Layout.fillWidth: true
                        visible: text !== ""
                        style: "sub"
                        elide: Text.ElideRight
                        color: stick.out ? Theme.ok : stick.phase === "open" ? Theme.warn : Theme.onv
                        text: [Model.volume(stick.m), stick.out ? T.tr("You can unplug it") : stick.phase === "trying" ? T.tr("Closing…") : stick.phase === "open" ? T.tr("It does not close: files are open") : stick.state].filter(x => x).join(" · ")
                    }
                }
                Btn {
                    visible: !stick.out && !!stick.m.locked
                    kind: "tonal"
                    size: "sm"
                    icon: "lock_open"
                    text: T.tr("Unlock…")
                    onClicked: Nav.ask("unlock", { device: stick.m.device, volume: stick.m.dev, name: stick.d ? Model.name(stick.d) : stick.m.dev })
                }
                Btn {
                    visible: !!stick.door && stick.phase !== "trying"
                    kind: "ghost"
                    size: "sm"
                    icon: "folder_open"
                    tip: T.tr("Open")
                    onClicked: {
                        Nav.panelOpen = false;
                        Qt.openUrlExternally("file://" + stick.door.path);
                    }
                }
                Btn {
                    visible: !!stick.door && stick.phase !== "trying"
                    kind: "tonal"
                    size: "sm"
                    icon: "eject"
                    text: T.tr("Eject")
                    onClicked: stick.eject(false)
                }
                Spinner {
                    visible: stick.phase === "trying"
                }
                Btn {
                    visible: stick.out
                    kind: "ghost"
                    size: "sm"
                    text: T.tr("Open again")
                    onClicked: Service.act("mount", { device: stick.m.device })
                }
            }

            Txt {
                Layout.fillWidth: true
                visible: text !== ""
                style: "sub"
                wrapMode: Text.Wrap
                text: stick.trouble
            }

            Rectangle {
                Layout.fillWidth: true
                visible: stick.phase === "open"
                implicitHeight: openCol.implicitHeight + Theme.px(24)
                radius: Theme.px(14)
                color: Theme.warnc

                ColumnLayout {
                    id: openCol

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.margins: Theme.px(12)
                    spacing: Theme.px(10)

                    Txt {
                        Layout.fillWidth: true
                        size: 13
                        wrapMode: Text.Wrap
                        color: Theme.onwarnc
                        textFormat: Text.RichText
                        text: T.n("A file is still open: {files}. Close it, or eject anyway and lose the changes not saved.", "{n} files are still open: {files}. Close them, or eject anyway and lose the changes not saved.", stick.files.length).replace("{files}", T.list(stick.files.map(f => "<span style=\"font-family:'" + Theme.mono + "'\">" + String(f.path).split("/").pop().replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</span>")))
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(8)
                        Item {
                            Layout.fillWidth: true
                        }
                        Btn {
                            kind: "text"
                            size: "sm"
                            fgColor: Theme.onwarnc
                            text: T.tr("Try again")
                            onClicked: stick.eject(false)
                        }
                        Btn {
                            size: "sm"
                            bgColor: Theme.onwarnc
                            fgColor: Theme.warnc
                            text: T.tr("Eject anyway")
                            onClicked: stick.eject(true)
                        }
                    }
                }
            }
        }
    }
}
