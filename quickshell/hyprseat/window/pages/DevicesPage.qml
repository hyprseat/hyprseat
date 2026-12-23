pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The devices: by seat (what hangs from a hub under it) or by USB bus, filtered by kind and by
// what is typed; each moved to a seat with a menu, or shared. Built-in keyboards and touchpads
// stay with the main seat: your way back in.
Page {
    id: page

    property string view: Nav.focus === "by-port" ? "port" : "seat"     // seat, port
    property string kindFilter: "all"
    property string q: ""
    readonly property string focusId: Nav.focus
    readonly property bool admin: Service.admin

    // drives too (what is plugged where, to give or share); their files are on their own page
    readonly property var all: Service.devices
    readonly property var kinds: [["all", T.tr("All kinds")], ["keyboard", T.tr("Keyboards")], ["pointer", T.tr("Mice and touchpads")], ["controller", T.tr("Controllers")], ["audio", T.tr("Audio")], ["webcam", T.tr("Webcams")], ["storage", T.tr("Drives")], ["hub", T.tr("Hubs")]]

    function kindOf(d: var): string {
        if (d.hub)
            return "hub";
        const k = Model.kind(d);
        return k === "touchpad" ? "pointer" : k;
    }
    // built-in input stays: it is how one gets back in; so do the Main seat's last keyboard and
    // mouse, wherever they are plugged
    function builtIn(d: var): bool {
        return d.removable === "fixed" && !d.selectable;
    }
    function keeps(d: var): bool {
        return page.builtIn(d) || !!d.last;
    }
    function under(h: var, d: var): bool {
        return Model.hangs(h, d);
    }
    function hubOf(d: var): var {
        return page.all.find(h => h.hub && page.under(h, d)) || null;
    }
    function matches(d: var): bool {
        if (page.kindFilter !== "all" && page.kindOf(d) !== page.kindFilter)
            return false;
        const q = page.q.trim().toLowerCase();
        if (!q)
            return true;
        return (Model.name(d) + " " + d.name + " " + Model.port(d) + " " + (d.seat || T.tr("Main"))).toLowerCase().includes(q);
    }
    // the line under a device's name
    function note(d: var): string {
        if (page.builtIn(d))
            return T.tr("your way back in");
        if (d.last)
            return d.last === "keyboard" ? T.tr("the Main seat’s only keyboard: your way back in") : T.tr("the Main seat’s only mouse: your way back in");
        if ((d.kinds || [])[0] === "port")
            return d.seat ? T.f("what you plug in here goes to {seat}", { seat: d.seat }) : "";
        if (!d.present)
            return d.seat ? T.f("goes back to {seat} when you plug it in again", { seat: d.seat }) : "";
        if (d.hub) {
            const ks = [];
            for (const c of page.all.filter(c => page.under(d, c))) {
                const w = { keyboard: T.tr("keyboard"), pointer: T.tr("mouse"), touchpad: T.tr("touchpad"), controller: T.tr("controller"), audio: T.tr("headset"), webcam: T.tr("webcam") }[Model.kind(c)];
                if (w && !ks.includes(w))
                    ks.push(w);
            }
            return T.list(ks);
        }
        if (Model.kind(d) === "storage")
            return d.seat ? T.tr("a drive: its files on the Drives page") : T.tr("a drive: your desktop opens it");
        if (page.hubOf(d))
            return T.tr("from the hub");
        const k = d.kinds || [];
        if (k.includes("keyboard") && k.includes("pointer"))
            return T.tr("keyboard and mouse, one receiver");
        if (k.includes("keyboard") && k.includes("touchpad"))
            return T.tr("keyboard with touchpad");
        return "";
    }

    readonly property var groups: {
        const shown = page.all.filter(d => page.matches(d) || (d.hub && page.all.some(c => page.under(d, c) && page.matches(c))));
        const out = [];
        // a list with each hub followed by what hangs from it
        const tree = list => {
            const rows = [];
            for (const d of list.filter(x => !list.some(h => h.hub && page.under(h, x)))) {
                rows.push({ d: d, indent: false });
                if (d.hub)
                    for (const c of list.filter(c => page.under(d, c)).sort((a, b) => Model.portOf(a).localeCompare(Model.portOf(b), undefined, { numeric: true })))
                        rows.push({ d: c, indent: true });
            }
            return rows;
        };
        if (page.view === "seat") {
            const seats = [{ seat: "", name: T.tr("Main"), number: 1, colour: 1 }].concat(Model.seats.map(s => ({ seat: s.seat, name: s.seat, number: s.number, colour: s.colour })));
            for (const s of seats) {
                const mine = shown.filter(d => (d.seat || "") === s.seat);
                mine.sort((a, b) => (page.keeps(b) ? 1 : 0) - (page.keeps(a) ? 1 : 0) || (a.present ? 0 : 1) - (b.present ? 0 : 1));
                if (mine.length)
                    out.push({ title: s.name, seat: s, icon: "", rows: tree(mine), count: mine.length });
            }
        } else {
            const buses = {};
            for (const d of shown) {
                // under its hub, on the hub's bus (a USB 3 hub's USB 2 half is on another)
                const b = d.removable === "fixed" ? "internal" : Model.portOf(page.hubOf(d) || d).split("-")[0];
                (buses[b] = buses[b] || []).push(d);
            }
            const keys = Object.keys(buses).filter(k => k !== "internal").sort((a, b) => Number(a) - Number(b));
            if (buses.internal)
                keys.push("internal");
            for (const b of keys) {
                const list = buses[b].sort((x, y) => Model.portOf(x).localeCompare(Model.portOf(y), undefined, { numeric: true }));
                out.push({ title: b === "internal" ? T.tr("Built in") : "USB " + b, seat: null, icon: b === "internal" ? "laptop" : "usb", rows: tree(list), count: list.length });
            }
        }
        return out;
    }

    readonly property int plugged: all.filter(d => d.present && (d.kinds || [])[0] !== "port").length
    readonly property int sharedCount: all.filter(d => (d.shared || []).filter(w => !w.startsWith("seat0")).length).length
    readonly property int waiting: all.filter(d => !d.present && d.seat).length

    title: T.tr("Devices")
    summary: {
        const parts = [T.n("{n} plugged in", "{n} plugged in", plugged)];
        if (sharedCount)
            parts.push(T.n("{n} shared", "{n} shared", sharedCount));
        if (waiting)
            parts.push(T.n("{n} unplugged that a seat waits for", "{n} unplugged that seats wait for", waiting));
        return parts.join(" · ");
    }
    actions: [
        Btn {
            visible: page.admin
            kind: "out"
            icon: "ads_click"
            text: T.tr("Find by pressing a key")
            onClicked: Nav.ask("identify", {})
        }
    ]

    // ---- search and view ----
    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.px(10)

        Field {
            Layout.fillWidth: true
            radius: height / 2
            icon: "search"
            hint: T.tr("Name, port or seat")
            text: page.q
            onTextChanged: page.q = text
        }
        Seg {
            implicitHeight: Theme.px(44)
            label: T.tr("Group")
            value: page.view
            options: [
                { value: "seat", icon: "chair", label: T.tr("By seat") },
                { value: "port", icon: "usb", label: T.tr("By port") }
            ]
            onPicked: v => page.view = v
        }
    }

    // ---- kinds ----
    Flow {
        Layout.fillWidth: true
        spacing: Theme.px(6)

        Repeater {
            model: page.kinds

            delegate: Btn {
                required property var modelData
                readonly property int count: page.all.filter(d => d.present && (modelData[0] === "all" || page.kindOf(d) === modelData[0]) && (d.kinds || [])[0] !== "port").length

                visible: modelData[0] === "all" || count > 0
                size: "sm"
                kind: page.kindFilter === modelData[0] ? "tonal" : "out"
                text: modelData[1] + "  " + count
                Accessible.role: Accessible.RadioButton
                Accessible.checked: page.kindFilter === modelData[0]
                onClicked: page.kindFilter = modelData[0]
            }
        }
    }

    // ---- the groups ----
    Repeater {
        model: page.groups

        delegate: Card {
            id: group

            required property var modelData

            Layout.fillWidth: true
            radius: Theme.px(24)
            implicitHeight: gCol.implicitHeight + Theme.px(16)

            ColumnLayout {
                id: gCol

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(8)
                spacing: Theme.px(2)

                RowLayout {
                    Layout.fillWidth: true
                    Layout.margins: Theme.px(8)
                    Layout.bottomMargin: Theme.px(6)
                    spacing: Theme.px(10)

                    SeatChip {
                        visible: !!group.modelData.seat
                        size: "s"
                        number: group.modelData.seat ? group.modelData.seat.number : 1
                        colour: group.modelData.seat ? group.modelData.seat.colour : 1
                    }
                    Icon {
                        visible: !group.modelData.seat
                        name: group.modelData.icon || "usb"
                        color: Theme.onv
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "t3"
                        text: group.modelData.title
                    }
                    Txt {
                        style: "sub"
                        text: group.modelData.count
                    }
                }

                Repeater {
                    model: group.modelData.rows

                    delegate: DeviceRow {
                        required property var modelData

                        device: modelData.d
                        indent: modelData.indent
                        owner: page.view === "port"
                    }
                }
            }
        }
    }

    // ---- nothing ----
    Card {
        Layout.fillWidth: true
        visible: page.groups.length === 0
        radius: Theme.px(24)
        implicitHeight: noneCol.implicitHeight + Theme.px(80)

        ColumnLayout {
            id: noneCol

            anchors.centerIn: parent
            spacing: Theme.px(8)
            Icon {
                Layout.alignment: Qt.AlignHCenter
                name: "search_off"
                size: 32
                color: Theme.onv
            }
            Txt {
                Layout.alignment: Qt.AlignHCenter
                color: Theme.onv
                text: T.f("Nothing with “{q}”.", { q: page.q })
            }
            Btn {
                Layout.alignment: Qt.AlignHCenter
                kind: "text"
                size: "sm"
                text: T.tr("Show all")
                onClicked: {
                    page.q = "";
                    page.kindFilter = "all";
                }
            }
        }
    }

    SeatMenu {
        id: menu
    }

    // one device
    component DeviceRow: Rectangle {
        id: row

        property var device
        property bool indent: false
        property bool owner: false
        readonly property bool portOnly: (device.kinds || [])[0] === "port"
        readonly property bool focused: page.focusId === device.id
        readonly property var holder: device.seat ? Model.seat(device.seat) : null
        readonly property var sharedTo: (device.shared || []).filter(w => !w.startsWith("seat0")).map(w => w.replace(/:ro$/, ""))

        Layout.fillWidth: true
        Layout.leftMargin: indent ? Theme.px(27) : 0
        implicitHeight: rowLay.implicitHeight + Theme.px(16)
        radius: Theme.px(16)
        color: focused || (menu.opened && menu.device === device) ? Theme.c2 : hov.hovered ? Theme.alpha(Theme.on, 0.03) : "transparent"
        opacity: !device.present || portOnly ? 0.78 : 1

        HoverHandler {
            id: hov
        }

        Rectangle {
            visible: row.indent
            width: Theme.px(2)
            height: parent.height
            color: Theme.olv
        }

        RowLayout {
            id: rowLay

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.leftMargin: Theme.px(row.indent ? 14 : 8)
            anchors.rightMargin: Theme.px(8)
            spacing: Theme.px(12)

            IconBox {
                name: row.portOnly ? "usb" : Model.deviceIcon(row.device)
                color: row.device.hub ? Theme.alpha(Theme.p, 0.16) : row.portOnly ? "transparent" : Theme.c2
                fg: row.device.hub ? Theme.p : Theme.onv
                border.width: row.portOnly ? Theme.px(1.5) : 0
                border.color: Theme.ol
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.px(1)
                Txt {
                    Layout.fillWidth: true
                    font.weight: Font.Medium
                    text: row.portOnly ? T.tr("Nothing plugged in") : Model.name(row.device)
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(8)
                    Txt {
                        style: "mono"
                        color: Theme.onv
                        text: Model.port(row.device)

                        // how it is connected, for the curious
                        HoverHandler {
                            id: linkHover
                        }
                        Tip {
                            text: Model.linkLine(row.device)
                            shown: linkHover.hovered
                        }
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        text: [page.note(row.device), Model.aboutLine(row.device)].filter(x => x).join(" · ")
                    }
                }
            }
            // how it charges, what else it offers: photos, files, internet through the cable
            Row {
                spacing: Theme.px(2)
                visible: offersRep.count > 0

                Repeater {
                    id: offersRep

                    model: Model.badges(row.device)

                    delegate: Item {
                        id: offer

                        required property var modelData

                        width: Theme.px(26)
                        height: Theme.px(26)
                        Accessible.role: Accessible.StaticText
                        Accessible.name: modelData.label

                        Icon {
                            anchors.centerIn: parent
                            name: offer.modelData.icon
                            size: 18
                            color: Theme.onv
                        }
                        HoverHandler {
                            id: offerHover
                        }
                        Tip {
                            text: offer.modelData.label
                            shown: offerHover.hovered
                        }
                    }
                }
            }
            Tag {
                id: batteryTag

                visible: Model.batteryText(row.device) !== ""
                kind: (row.device.about || {}).battery < 15 ? "warn" : ""
                icon: Model.batteryIcon(row.device)
                text: Model.batteryText(row.device)

                HoverHandler {
                    id: batteryHover
                }
                Tip {
                    text: Model.chargeOf(row.device) ? Model.chargeOf(row.device).label : ""
                    shown: batteryHover.hovered
                }
            }
            Tag {
                visible: page.keeps(row.device)
                icon: "shield"
                text: T.tr("Stays here")
            }
            Tag {
                visible: row.sharedTo.length > 0
                kind: "ter"
                icon: "share"
                text: T.f("Shared with {seats}", { seats: T.list(row.sharedTo) })
            }
            Tag {
                visible: row.device.hub && !!row.device.seat
                kind: "p"
                icon: "hub"
                text: T.tr("The whole hub")
            }
            Tag {
                visible: row.portOnly
                kind: "p"
                icon: "usb"
                text: T.tr("The whole port")
            }
            Tag {
                visible: !row.device.present && !row.portOnly
                kind: "warn"
                icon: "power_off"
                text: T.tr("Not plugged in")
            }
            RowLayout {
                visible: row.owner
                Layout.preferredWidth: Theme.px(96)
                Layout.fillWidth: false
                spacing: Theme.px(6)
                SeatChip {
                    size: "s"
                    number: row.holder ? row.holder.number : 1
                    colour: row.holder ? row.holder.colour : 1
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    text: row.holder ? row.holder.seat : row.device.seat || T.tr("Main")
                }
            }
            // the actions, in a column of their own so that the owners line up
            RowLayout {
                Layout.preferredWidth: row.owner ? Theme.px(116) : -1
                Layout.fillWidth: false
                spacing: Theme.px(4)
                visible: page.admin

                Item {
                    Layout.fillWidth: true
                }

                Btn {
                    id: moveBtn

                    visible: page.admin && !page.keeps(row.device) && row.device.present && !row.portOnly && !(row.indent && page.hubOf(row.device) && page.hubOf(row.device).seat)
                    kind: "tonal"
                    size: "sm"
                    text: T.tr("Move")
                    onClicked: {
                        menu.parent = moveBtn;
                        menu.x = moveBtn.width - menu.width;
                        menu.y = moveBtn.height + Theme.px(6);
                        menu.show(row.device);
                    }
                }
                Btn {
                    visible: page.admin && !page.keeps(row.device) && row.device.present && !row.portOnly && !(row.indent && page.hubOf(row.device) && page.hubOf(row.device).seat)
                    kind: "ghost"
                    size: "sm"
                    icon: "share"
                    tip: T.f("Share {device}", { device: Model.name(row.device) })
                    onClicked: Nav.ask("share", { device: row.device.id })
                }
                Btn {
                    visible: page.admin && !row.device.present && !row.portOnly && !!row.device.seat
                    kind: "ghost"
                    size: "sm"
                    text: T.tr("Forget")
                    onClicked: Actions.forget(row.device)
                }
                Btn {
                    visible: page.admin && row.portOnly && !!row.device.seat
                    kind: "ghost"
                    size: "sm"
                    text: T.tr("Free it")
                    onClicked: Actions.forget(row.device)
                }
            }
        }
    }
}
