pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// One seat (Nav.seat; "" is the main seat, this computer's own desktop): who is in it, its
// screens and their audio, its drives, its devices as a tree under their hubs, what is shared
// with it, and the technical details.
Page {
    id: page

    readonly property bool main: Nav.seat === ""
    // who is at the main seat, for admins and for themselves: logind tells anyone, Hyprseat does not
    readonly property var mainSession: Service.admin || Service.onMain ? Service.sessions.find(x => x.seat === "seat0" && x["class"] === "user") || null : null
    readonly property var s: main ? ({
            seat: "",
            user: mainSession ? mainSession.user : Service.onMain ? Service.me : "",
            outputs: Service.outputs.filter(o => o.connected && !o.seat && o.enabled).map(o => o.name),
            devices: [],
            number: 1,
            colour: 1,
            view: "on",
            since: mainSession ? mainSession.since : 0,
            session: mainSession
        }) : (x => x && !x.hidden ? x : null)(Model.seat(Nav.seat))
    readonly property string name: main ? T.tr("Main") : Nav.seat
    readonly property bool admin: Service.admin
    readonly property var tag: s ? Model.stateTag(s.view, s) : ({})
    readonly property var tree: Model.treeOf(main ? "" : Nav.seat)
    readonly property var devices: tree.reduce((all, t) => all.concat(t.device, t.children), [])
    readonly property int plugged: devices.filter(d => d.present).length
    readonly property int off: devices.filter(d => Model.off(d)).length
    readonly property int unpaired: devices.filter(d => d.unpaired).length
    readonly property int unplugged: devices.length - plugged - off - unpaired
    readonly property var drives: Service.media.filter(m => {
        const d = Model.device(m.device);
        return d && (d.seat || "") === (main ? "" : Nav.seat);
    })
    // shared with this seat; for the main seat, what it shares with others
    readonly property var shared: main ? Service.devices.filter(d => !d.seat && (d.shared || []).length) : Model.sharedWith(Nav.seat)
    readonly property var lentFree: Service.outputs.filter(o => o.connected && !o.seat && !o.enabled)
    readonly property var setup: {
        const cur = (Service.setups || []).find(x => x.name === Service.currentSetup);
        return cur && !main && cur.seats.some(x => x.seat === Nav.seat) ? cur.name : "";
    }

    // the seat stopped while it was shown: back to the seats (not before the service has said
    // what runs: the page may open first)
    property bool seen: false
    Component.onCompleted: if (!s && Service.seatsKnown)
        Qt.callLater(Nav.open, "seats", "")
    onSChanged: {
        if (s)
            seen = true;
        else if ((seen || Service.seatsKnown) && Nav.page === "seat")
            Qt.callLater(Nav.open, "seats", "");
    }

    title: ""
    summary: ""

    // ← Seats
    Btn {
        Layout.leftMargin: -Theme.px(10)
        Layout.bottomMargin: -Theme.px(8)
        kind: "text"
        size: "sm"
        icon: "arrow_back"
        text: T.tr("Seats")
        fgColor: Theme.onv
        onClicked: Nav.open("seats", "")
    }

    // ---- header: the seat, then what to do with it, beside it or (in a narrow window) under it ----
    GridLayout {
        Layout.fillWidth: true
        columns: chip.width + called.implicitWidth + doing.implicitWidth + Theme.px(48) > page.width - Theme.px(64) ? 1 : 2
        columnSpacing: Theme.px(16)
        rowSpacing: Theme.px(14)
        visible: !!page.s

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.px(16)

            SeatChip {
                id: chip

                size: "xl"
                number: page.s ? page.s.number : 1
                colour: page.s ? page.s.colour : 1
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.px(4)

                RowLayout {
                    id: called

                    Layout.fillWidth: true
                    spacing: Theme.px(10)
                    Txt {
                        Layout.fillWidth: true
                        Layout.maximumWidth: Math.ceil(implicitWidth)
                        style: "t1"
                        text: page.name
                    }
                    Tag {
                        kind: page.tag.kind || ""
                        icon: page.tag.icon || ""
                        spin: !!page.tag.spin
                        text: page.tag.label || ""
                    }
                    Tag {
                        visible: page.main ? Service.onMain : (page.s && page.s.seat === Service.mySeat)
                        kind: "p"
                        text: T.tr("you")
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    size: 13.5
                    wrapMode: Text.Wrap
                    text: {
                        if (!page.s)
                            return "";
                        if (page.main)
                            return T.tr("This computer’s own desktop: it lends the seats their screens");
                        const parts = [];
                        if (page.s.started)
                            parts.push(T.f("Started at {time}", { time: Model.clock(page.s.started) }));
                        if (page.setup)
                            parts.push(T.f("in the setup {name}", { name: page.setup }));
                        return parts.join(" · ");
                    }
                }
            }
        }
        RowLayout {
            id: doing

            spacing: Theme.px(16)

            Btn {
                kind: "out"
                icon: "visibility"
                text: T.tr("Show")
                onClicked: Actions.show(page.main ? null : page.s)
            }
            Btn {
                visible: page.admin && !page.main
                kind: "tonal"
                icon: "restart_alt"
                text: T.tr("Restart")
                busy: page.s ? !!Actions.busy[page.s.seat] : false
                enabled: page.s && page.s.view !== "starting"
                onClicked: Actions.restart(page.s, null)
            }
            Btn {
                visible: page.admin && !page.main
                kind: "dout"
                icon: "stop_circle"
                text: T.tr("Stop")
                enabled: page.s && page.s.view !== "starting"
                onClicked: Nav.ask("stop", { seat: page.s.seat })
            }
        }
    }

    // ---- two columns, or one in a narrow window ----
    GridLayout {
        Layout.fillWidth: true
        columns: page.narrow ? 1 : 2
        columnSpacing: Theme.px(14)
        rowSpacing: Theme.px(14)
        visible: !!page.s

        ColumnLayout {
            Layout.alignment: Qt.AlignTop
            Layout.fillWidth: true
            Layout.preferredWidth: 100
            spacing: Theme.px(14)

            // who
            Section {
                title: T.tr("Who")

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(12)

                    Avatar {
                        visible: !!page.s && page.s.user !== ""
                        user: page.s ? page.s.user : ""
                        side: 48
                        colour: page.s ? page.s.colour : 1
                    }
                    IconBox {
                        visible: !!page.s && page.s.user === ""
                        name: "login"
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Txt {
                            style: "t3"
                            text: page.s ? (page.s.user || T.tr("Nobody")) : ""
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            wrapMode: Text.Wrap
                            text: {
                                const s = page.s;
                                if (!s)
                                    return "";
                                if (!s.user || s.view === "login")
                                    return T.tr("Whoever sits there signs in with their account");
                                const parts = [s.since ? T.f("Signed in at {time}", { time: Model.clock(s.since) }) : T.tr("Signed in")];
                                if (s.view === "locked")
                                    parts.push(T.tr("screen locked"));
                                else if (!page.main)
                                    parts.push(T.tr("Hyprland with their own configuration"));
                                return parts.join(" · ");
                            }
                        }
                    }
                }
                Btn {
                    visible: page.admin && !page.main
                    kind: "out"
                    size: "sm"
                    text: T.tr("Change person…")
                    onClicked: Actions.askPerson(page.s)
                }
            }

            // screens
            Section {
                title: T.tr("Screens")
                gap: 12

                Btn {
                    Layout.alignment: Qt.AlignRight
                    Layout.topMargin: -Theme.px(36)
                    visible: !page.main && (page.admin || !!page.s && page.s.seat === Service.mySeat)
                    kind: "text"
                    size: "sm"
                    icon: "dashboard"
                    text: T.tr("Layout…")
                    onClicked: Nav.open("layout", page.s.seat)
                }

                Repeater {
                    model: page.s ? page.s.outputs : []

                    delegate: Rectangle {
                        id: scr

                        required property string modelData
                        readonly property var o: Model.output(modelData)
                        readonly property var route: (Service.audio || []).find(a => a.output === modelData) || null

                        Layout.fillWidth: true
                        implicitHeight: scrCol.implicitHeight + Theme.px(28)
                        radius: Theme.px(18)
                        color: Theme.c2

                        ColumnLayout {
                            id: scrCol

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(14)
                            spacing: Theme.px(12)

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Theme.px(12)

                                IconBox {
                                    name: Model.outputIcon(scr.o)
                                    color: Theme.c3
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 0
                                    Txt {
                                        Layout.fillWidth: true
                                        font.weight: Font.Medium
                                        text: Model.outputName(scr.o)
                                    }
                                    RowLayout {
                                        spacing: Theme.px(8)
                                        Txt {
                                            style: "mono"
                                            color: Theme.onv
                                            text: scr.modelData
                                        }
                                        Txt {
                                            style: "sub"
                                            text: Model.resolution(scr.o)
                                        }
                                        Tag {
                                            visible: (Service.dpms[scr.modelData] || "On") === "Off"
                                            kind: "warn"
                                            icon: "tv_off"
                                            text: T.tr("Off")
                                        }
                                    }
                                }
                                Btn {
                                    kind: "ghost"
                                    size: "sm"
                                    icon: "visibility"
                                    tip: T.f("Show the name on {screen}", { screen: Model.outputName(scr.o) })
                                    onClicked: page.main ? Overlay.flash() : Service.act("show", { output: scr.modelData })
                                }
                                Btn {
                                    visible: page.main && page.admin && Service.onMain && page.s.outputs.length > 1
                                    kind: "out"
                                    size: "sm"
                                    text: T.tr("Lend…")
                                    Accessible.name: T.f("Lend the {screen}", { screen: Model.outputName(scr.o) })
                                    onClicked: Nav.ask("lend", { output: scr.modelData })
                                }
                                Btn {
                                    visible: !page.main && page.admin && page.s.outputs.length > 1
                                    kind: "ghost"
                                    size: "sm"
                                    icon: "remove_from_queue"
                                    tip: T.f("Take the {screen} off {seat}", { screen: Model.outputName(scr.o), seat: page.s ? page.s.seat : "" })
                                    onClicked: Actions.askScreenOff(page.s, scr.modelData)
                                }
                            }

                            // where its audio goes
                            ColumnLayout {
                                Layout.fillWidth: true
                                visible: !page.main && scr.route !== null
                                spacing: Theme.px(6)

                                Txt {
                                    style: "sub"
                                    color: Theme.on
                                    font.weight: Font.Medium
                                    text: T.tr("Its audio")
                                }
                                Seg {
                                    Layout.fillWidth: true
                                    tray: Theme.c3
                                    enabled: page.admin
                                    label: T.f("Audio of {screen}", { screen: Model.outputName(scr.o) })
                                    value: scr.route && scr.route.detached && scr.route.to === "seat0" ? "main" : "follow"
                                    options: [
                                        { value: "follow", label: T.f("With the screen, to {seat}", { seat: page.s ? page.s.seat : "" }) },
                                        { value: "main", label: T.tr("On the main seat") }
                                    ]
                                    onPicked: v => Service.act("audio", v === "main" ? { output: scr.modelData, to: "seat0" } : { output: scr.modelData })
                                }
                            }
                        }
                    }
                }

                // the main seat's lent screens nobody uses
                Repeater {
                    model: page.main ? page.lentFree : []

                    delegate: Rectangle {
                        id: lent

                        required property var modelData

                        Layout.fillWidth: true
                        implicitHeight: lentRow.implicitHeight + Theme.px(24)
                        radius: Theme.px(18)
                        color: "transparent"
                        border.width: 1
                        border.color: Theme.olv

                        RowLayout {
                            id: lentRow

                            anchors.fill: parent
                            anchors.margins: Theme.px(12)
                            spacing: Theme.px(12)

                            IconBox {
                                name: "screen_share"
                                color: Theme.alpha(Theme.p, 0.14)
                                fg: Theme.p
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0
                                Txt {
                                    Layout.fillWidth: true
                                    font.weight: Font.Medium
                                    text: T.f("{screen} lent", { screen: Model.outputName(lent.modelData) })
                                }
                                Txt {
                                    Layout.fillWidth: true
                                    style: "sub"
                                    wrapMode: Text.Wrap
                                    text: T.tr("Free: no seat uses it")
                                }
                            }
                            Btn {
                                visible: page.admin && Service.onMain
                                kind: "ghost"
                                size: "sm"
                                text: T.tr("Take back")
                                Accessible.name: T.f("Take back the {screen}", { screen: Model.outputName(lent.modelData) })
                                onClicked: Actions.reclaim(lent.modelData.name)
                            }
                        }
                    }
                }

                Btn {
                    Layout.leftMargin: -Theme.px(8)
                    visible: page.admin && !page.main && page.lentFree.length > 0
                    kind: "text"
                    size: "sm"
                    icon: "add"
                    text: T.tr("Add a free screen")
                    onClicked: Actions.askScreen(page.s)
                }
            }

            // drives
            Section {
                visible: page.drives.length > 0
                title: T.tr("Drives")

                Repeater {
                    model: page.drives

                    delegate: RowLayout {
                        id: drive

                        required property var modelData
                        readonly property var d: Model.device(modelData.device)
                        readonly property var users: modelData.doors.map(x => x.user)

                        Layout.fillWidth: true
                        spacing: Theme.px(12)

                        IconBox {
                            name: "usb"
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            Txt {
                                Layout.fillWidth: true
                                font.weight: Font.Medium
                                text: drive.d ? drive.d.name : drive.modelData.label
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: {
                                    const m = drive.modelData, parts = [Model.volume(m), Model.driveState(m)];
                                    if (drive.users.length && m.doors.every(x => x.readonly))
                                        parts.push(T.tr("Read only"));
                                    if (m.size)
                                        parts.push(m.used === undefined ? Model.bytes(m.size) : T.f("{used} used of {size}", { used: Model.bytes(m.used), size: Model.bytes(m.size) }));
                                    return parts.filter(x => x).join(" · ");
                                }
                            }
                        }
                        Btn {
                            visible: page.admin && drive.users.length > 0
                            kind: "out"
                            size: "sm"
                            text: T.tr("Eject…")
                            Accessible.name: T.f("Eject {drive}", { drive: drive.d ? drive.d.name : drive.modelData.label })
                            onClicked: Nav.ask("eject", { device: drive.modelData.device, user: drive.users.includes(Service.me) ? null : drive.users[0] })
                        }
                    }
                }
            }
        }

        ColumnLayout {
            Layout.alignment: Qt.AlignTop
            Layout.fillWidth: true
            Layout.preferredWidth: 115
            spacing: Theme.px(14)

            // devices
            Card {
                Layout.fillWidth: true
                implicitHeight: devCol.implicitHeight + Theme.px(22)

                ColumnLayout {
                    id: devCol

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.margins: Theme.px(10)
                    anchors.bottomMargin: Theme.px(12)
                    spacing: Theme.px(2)

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.margins: Theme.px(8)
                        Txt {
                            Layout.fillWidth: true
                            style: "lbl"
                            text: T.tr("Devices")
                        }
                        Txt {
                            style: "sub"
                            text: [T.n("{n} plugged in", "{n} plugged in", page.plugged), page.unplugged ? T.n("{n} unplugged", "{n} unplugged", page.unplugged) : "", page.off ? T.n("{n} off", "{n} off", page.off) : "", page.unpaired ? T.n("{n} not paired", "{n} not paired", page.unpaired) : ""].filter(x => x).join(" · ")
                        }
                    }

                    Txt {
                        Layout.fillWidth: true
                        Layout.margins: Theme.px(8)
                        visible: page.tree.length === 0
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: T.tr("No devices of its own: it uses what is shared with it.")
                    }

                    Repeater {
                        model: page.tree

                        delegate: ColumnLayout {
                            id: branch

                            required property var modelData
                            readonly property var d: modelData.device

                            Layout.fillWidth: true
                            spacing: Theme.px(2)

                            DeviceRow {
                                device: branch.d
                                big: true
                            }
                            // what hangs from a hub
                            Item {
                                Layout.fillWidth: true
                                visible: branch.modelData.children.length > 0
                                implicitHeight: kids.implicitHeight

                                Rectangle {
                                    x: Theme.px(27)
                                    width: Theme.px(2)
                                    height: parent.height
                                    color: Theme.olv
                                }
                                ColumnLayout {
                                    id: kids

                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.leftMargin: Theme.px(45)
                                    spacing: Theme.px(2)

                                    Repeater {
                                        model: branch.modelData.children

                                        delegate: DeviceRow {
                                            required property var modelData

                                            device: modelData
                                        }
                                    }
                                }
                            }
                        }
                    }

                    Flow {
                        visible: page.admin || (!page.main && !!page.s && page.s.seat === Service.mySeat)
                        Layout.fillWidth: true
                        Layout.topMargin: Theme.px(6)
                        Layout.leftMargin: Theme.px(8)
                        spacing: Theme.px(8)

                        Btn {
                            visible: !page.main && page.admin
                            kind: "tonal"
                            size: "sm"
                            icon: "add"
                            text: T.tr("Add…")
                            onClicked: Actions.askAdd(page.s)
                        }
                        Btn {
                            visible: page.admin
                            kind: "ghost"
                            size: "sm"
                            icon: "ads_click"
                            text: T.tr("Find by pressing a key")
                            onClicked: Nav.ask("identify", {})
                        }
                        Btn {
                            visible: !page.main
                            kind: "ghost"
                            size: "sm"
                            icon: "keyboard"
                            text: T.tr("Keyboard layout…")
                            onClicked: Nav.ask("keyboard", { seat: page.s.seat })
                        }
                    }
                }
            }

            // shared
            Section {
                visible: page.shared.length > 0
                title: page.main ? T.tr("Shared with other seats") : T.f("Shared with {seat}", { seat: Nav.seat })

                Repeater {
                    model: page.shared

                    delegate: RowLayout {
                        id: sh

                        required property var modelData
                        readonly property var d: page.main ? modelData : modelData.device

                        Layout.fillWidth: true
                        spacing: Theme.px(12)

                        IconBox {
                            name: (sh.d.kinds || []).includes("storage") ? "hard_drive" : Model.deviceIcon(sh.d)
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            Txt {
                                Layout.fillWidth: true
                                font.weight: Font.Medium
                                text: Model.name(sh.d)
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                text: page.main ? T.f("With {seats}", { seats: T.list((sh.d.shared || []).filter(w => !w.startsWith("seat0")).map(w => w.endsWith(":ro") ? T.f("{seat} (read only)", { seat: w.slice(0, -3) }) : w)) }) : (sh.modelData.ro ? T.tr("From the main seat · read only") : T.tr("From the main seat · both use it"))
                            }
                        }
                        Btn {
                            visible: page.admin && !page.main
                            kind: "ghost"
                            size: "sm"
                            text: T.tr("Unshare")
                            Accessible.name: T.f("Unshare {device}", { device: Model.name(sh.d) })
                            onClicked: Actions.unshare(sh.d, Nav.seat)
                        }
                        Btn {
                            visible: page.admin && page.main
                            kind: "ghost"
                            size: "sm"
                            text: T.tr("Change…")
                            Accessible.name: T.f("Change who uses {device}", { device: Model.name(sh.d) })
                            onClicked: Nav.ask("share", { device: sh.d.id })
                        }
                    }
                }
            }
        }
    }

    // ---- technical details ----
    Rectangle {
        id: tech

        property bool open: false

        Layout.fillWidth: true
        visible: !!page.s
        implicitHeight: techCol.implicitHeight + Theme.px(8)
        radius: Theme.px(20)
        color: "transparent"
        border.width: 1
        border.color: Theme.olv

        ColumnLayout {
            id: techCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(4)
            anchors.leftMargin: Theme.px(16)
            anchors.rightMargin: Theme.px(16)
            spacing: 0

            Item {
                Layout.fillWidth: true
                implicitHeight: Theme.px(40)
                activeFocusOnTab: true
                Accessible.role: Accessible.Button
                Accessible.name: T.tr("Technical details")
                Accessible.expandable: true
                Accessible.expanded: tech.open
                Accessible.onPressAction: tech.open = !tech.open
                Keys.onSpacePressed: tech.open = !tech.open
                Keys.onReturnPressed: tech.open = !tech.open

                RowLayout {
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Theme.px(6)
                    Icon {
                        name: tech.open ? "arrow_drop_down" : "arrow_right"
                        color: Theme.onv
                    }
                    Txt {
                        color: Theme.onv
                        font.weight: Font.Medium
                        text: T.tr("Technical details")
                        Accessible.ignored: true
                    }
                }
                Ring {}
                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: tech.open = !tech.open
                }
            }

            GridLayout {
                Layout.fillWidth: true
                Layout.bottomMargin: Theme.px(14)
                visible: tech.open
                columns: 2
                columnSpacing: Theme.px(16)
                rowSpacing: Theme.px(6)

                Repeater {
                    model: page.techRows

                    delegate: Txt {
                        required property var modelData
                        required property int index

                        Layout.preferredWidth: index % 2 ? -1 : Theme.px(180)
                        Layout.fillWidth: index % 2 === 1
                        style: index % 2 ? "mono" : "body"
                        size: index % 2 ? 12 : 13
                        color: index % 2 ? Theme.on : Theme.onv
                        text: modelData
                        textFormat: Text.PlainText
                        wrapMode: Text.WrapAnywhere
                    }
                }
            }
        }
    }

    readonly property var techRows: {
        const s = page.s;
        if (!s)
            return [];
        const sess = s.session;
        // its path, when it starts: else the check says why it does not
        const compositor = (Doctor.checks.find(c => c.id === "compositor" && c.status === "ok") || {}).detail || "Hyprland";
        const rows = [];
        if (page.main) {
            rows.push(T.tr("logind seat"), "seat0" + (sess ? " · " + T.f("session {id} of {user}", { id: sess.session, user: sess.user }) : ""));
            rows.push(T.tr("Screens"), s.outputs.map(o => o + " " + ((Model.output(o) || {}).card || "")).join(", "));
        } else {
            rows.push(T.tr("logind seat"), "seat-hyprseat-" + s.seat + (sess ? " · " + T.f("session {id} of {user}", { id: sess.session, user: sess.user }) : ""));
            rows.push(T.tr("Compositor"), T.f("{path}, started by hyprseatd", { path: compositor }) + (s.pid ? " (pid " + s.pid + ")" : ""));
            rows.push(T.tr("Leased screens"), s.outputs.map(o => T.f("{output} from {card}", { output: o, card: (Model.output(o) || {}).card || "?" })).join(", ") || "—");
            rows.push(T.tr("Devices it holds"), s.devices.join(", ") || "—");
        }
        rows.push(T.tr("Log"), "journalctl -u hyprseatd");
        return rows;
    }

    // a card with a label at the top
    component Section: Card {
        id: sec

        property string title
        property int gap: 14
        default property alias content: secCol.data

        Layout.fillWidth: true
        implicitHeight: secCol.implicitHeight + Theme.px(36)

        ColumnLayout {
            id: secCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(18)
            spacing: Theme.px(sec.gap)

            Txt {
                style: "lbl"
                text: sec.title
            }
        }
    }

    // a device of the tree; `big` for the first level
    component DeviceRow: Rectangle {
        id: row

        property var device
        property bool big: false
        readonly property bool hovered: hover.hovered

        Layout.fillWidth: true
        implicitHeight: devRow.implicitHeight + Theme.px(big ? 16 : 12)
        radius: Theme.px(big ? 16 : 14)
        color: hovered ? Theme.alpha(Theme.on, 0.04) : "transparent"
        opacity: device && device.present ? 1 : 0.75

        HoverHandler {
            id: hover
        }

        RowLayout {
            id: devRow

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.leftMargin: Theme.px(8)
            anchors.rightMargin: Theme.px(8)
            spacing: Theme.px(12)

            IconBox {
                visible: row.big
                name: Model.deviceIcon(row.device)
                color: row.device && row.device.hub ? Theme.alpha(Theme.p, 0.16) : Theme.c2
                fg: row.device && row.device.hub ? Theme.p : Theme.onv
            }
            Icon {
                visible: !row.big
                name: Model.deviceIcon(row.device)
                color: Theme.onv
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                Txt {
                    Layout.fillWidth: true
                    font.weight: Font.Medium
                    text: Model.name(row.device)
                }
                // its port, and what is to know: beside it, or under it where there is no room
                GridLayout {
                    Layout.fillWidth: true
                    columns: width - port.implicitWidth - columnSpacing < Math.min(note.implicitWidth, Theme.px(120)) ? 1 : 2
                    columnSpacing: Theme.px(8)
                    rowSpacing: 0
                    Txt {
                        id: port

                        Layout.alignment: Qt.AlignTop
                        style: "mono"
                        color: Theme.onv
                        text: Model.port(row.device)
                    }
                    Txt {
                        id: note

                        Layout.fillWidth: true
                        visible: text !== ""
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: !row.device ? "" : !row.device.present ? (page.main ? "" : Model.off(row.device) ? T.tr("comes here when you turn it on") : row.device.unpaired ? T.tr("comes back here once it is paired again") : T.tr("comes back here when you plug it in again")) : row.device.hub && !page.main ? T.tr("also what you plug into it later") : row.device.removable === "fixed" ? T.tr("it always stays here") : ""
                    }
                }
            }
            Tag {
                readonly property var why: Model.awayTag(row.device)

                visible: row.device && !row.device.present
                kind: why.kind
                icon: why.icon
                text: why.label
            }
            Btn {
                // (what hangs from a seat's hub goes where the hub goes)
                visible: page.admin && row.device && row.device.selectable && row.device.removable !== "fixed" && !(Model.hubOf(row.device) || {}).seat
                // on a hub, and on the row the pointer or the keyboard is at
                opacity: row.device && row.device.hub || row.hovered || activeFocus ? 1 : 0
                kind: "ghost"
                size: "sm"
                icon: row.device && row.device.hub ? "more_vert" : "swap_horiz"
                tip: T.f("Move {device}", { device: Model.name(row.device) })
                onClicked: Actions.askMove(row.device)
            }
        }
    }
}
