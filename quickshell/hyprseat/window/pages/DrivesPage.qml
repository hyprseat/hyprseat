pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.services
import qs.components

// The drives plugged into the seats: how full each is, who has it open (seat, person, folder,
// read-only or not, the files open there), ejecting for one or for all, sharing, the ones ejected
// that can be unplugged now, and why one does not open.
Page {
    id: page

    readonly property bool admin: Service.admin

    function devOf(m: var): var {
        return Model.device(m.device);
    }
    function nameOf(m: var): string {
        const d = devOf(m);
        return d ? Model.name(d) : m.label || m.dev;
    }
    function big(m: var): bool {
        const d = devOf(m);
        const disk = Model.disk(d);
        return (m.size || (disk ? disk.size : 0)) >= 256e9;
    }
    // Chiavetta · FOTO · USB 1-4.4, sull’hub di tv
    function line(m: var): string {
        const d = devOf(m);
        const parts = [page.big(m) ? T.tr("Disk") : T.tr("Stick"), Model.volume(m)].filter(x => x);
        if (d) {
            const hub = Model.hubOf(d);
            parts.push(hub && hub.seat ? T.f("{port}, on the hub of {seat}", { port: Model.port(d), seat: hub.seat }) : Model.port(d));
        }
        if ((m.ejected || []).length && !(m.doors || []).length)
            parts.push(T.f("ejected by {users}", { users: T.list(m.ejected) }));
        if (m.locked)
            parts.push(T.tr("encrypted, locked"));
        return parts.join(" · ");
    }
    // the seat a door's user is at (the main seat when none)
    function seatOf(user: string): var {
        return Model.seatOfUser(user);
    }

    // Ejecting closes all that is on a device: a stick's other partitions, a reader's other cards
    function askEjectAnyway(m: var): void {
        const all = Service.media.filter(x => x.device === m.device && (x.doors || []).length);
        const doors = [].concat(...all.map(x => x.doors));
        const users = ds => ds.map(d => d.user).filter((u, i, us) => us.indexOf(u) === i);
        const open = users(doors.filter(d => (d.open || []).length));
        const text = open.length ? T.f("{users} still have files open there: what is not saved is lost.", { users: T.list(open) }) : T.tr("Nobody has a file open there now.");
        Nav.ask("confirm", {
            title: T.f("Eject {drive} for everyone?", { drive: page.nameOf(m) }),
            text: all.length > 1 ? T.f("All that is on it closes: {names}.", { names: T.list(all.map(x => x.label || x.dev)) }) + " " + text : text,
            icon: "eject",
            danger: true,
            action: T.tr("Eject"),
            run: () => {
                for (const u of users(doors))
                    Service.act("eject", { device: m.device, user: u === Service.me ? null : u, force: true });
            }
        });
    }
    // where to: the menu under the button that asks
    function move(btn: Item, d: var): void {
        seatMenu.parent = btn;
        seatMenu.x = btn.width - seatMenu.width;
        seatMenu.y = btn.height + Theme.px(6);
        seatMenu.show(d);
    }

    // plugged in and not mounted by Hyprseat: the main seat's own, which its desktop opens (those are
    // an admin's to see), and a seat's of which nothing is known yet
    readonly property var desk: Service.devices.filter(d => d.present && Model.kind(d) === "storage" && !Service.media.some(m => m.device === d.id) && (page.admin || d.seat === Service.mySeat))

    title: T.tr("Drives")
    summary: T.tr("Sticks and disks plugged into the seats. They come off when nobody keeps them open.")

    Repeater {
        model: Service.media

        delegate: Card {
            id: card

            required property var modelData
            readonly property var m: modelData
            readonly property var dev: page.devOf(m)
            readonly property bool gone: (m.ejected || []).length > 0 && !(m.doors || []).length
            readonly property var mine: (m.doors || []).find(d => d.user === Service.me) || null
            readonly property var sharedTo: dev ? (dev.shared || []).filter(w => !w.startsWith("seat0")) : []
            readonly property real fill: m.size ? (m.used || 0) / m.size : 0
            // one that opens: anything else is locked, or has a problem
            readonly property bool opens: !m.locked && (!m.problem || m.problem === "unclean")
            // an admin's, or the seat's user's when nobody else has it; not while it cannot be done, or
            // would be of no use
            readonly property bool formats: !["held", "protected", "restart"].includes(card.m.problem) && (page.admin || (card.opens && !card.m.problem ? !!card.mine && !card.mine.readonly && (card.m.doors || []).length === 1 : !!card.dev && card.dev.seat === Service.mySeat))
            readonly property bool several: Model.volume(m) !== ""

            Layout.fillWidth: true
            radius: Theme.px(24)
            implicitHeight: col.implicitHeight + Theme.px(36)

            ColumnLayout {
                id: col

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(18)
                spacing: Theme.px(14)

                // what it is, then what to do with it: beside it, or under it where there is no room
                GridLayout {
                    Layout.fillWidth: true
                    columns: Theme.px(52 + 14 + 14) + Math.max(what.name, driveLine.implicitWidth) + todo.implicitWidth > width ? 1 : 2
                    columnSpacing: Theme.px(14)
                    rowSpacing: Theme.px(10)

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(14)

                        IconBox {
                            box: 52
                            iconSize: 24
                            radius: Theme.px(16)
                            name: card.m.locked ? "lock" : page.big(card.m) ? "hard_drive" : "usb"
                            color: card.gone ? Theme.okc : card.opens ? Theme.sc : Theme.c3
                            fg: card.gone ? Theme.onokc : card.opens ? Theme.onsc : Theme.onv
                        }
                        ColumnLayout {
                            id: what

                            // its name and size in a line
                            readonly property real name: driveName.implicitWidth + (driveSize.visible ? Theme.px(10) + driveSize.implicitWidth : 0)

                            Layout.fillWidth: true
                            spacing: Theme.px(2)
                            // where there is no room for that, the size is under the name, and that on
                            // more lines
                            GridLayout {
                                Layout.fillWidth: true
                                columns: what.name > width ? 1 : 2
                                columnSpacing: Theme.px(10)
                                rowSpacing: Theme.px(2)
                                Txt {
                                    id: driveName
                                    Layout.fillWidth: true
                                    Layout.maximumWidth: Math.ceil(implicitWidth)
                                    style: "t2"
                                    wrapMode: Text.Wrap
                                    text: page.nameOf(card.m)
                                }
                                Txt {
                                    id: driveSize
                                    Layout.fillWidth: true
                                    style: "sub"
                                    visible: !!card.m.size
                                    text: Model.bytes(card.m.size)
                                }
                            }
                            Txt {
                                id: driveLine
                                Layout.fillWidth: true
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: page.line(card.m)
                            }
                        }
                    }
                    RowLayout {
                        id: todo

                        visible: card.gone || !!card.mine || !!card.m.locked || card.formats || cardMove.visible
                        spacing: Theme.px(14)

                        Tag {
                            visible: card.gone
                            kind: "ok"
                            icon: "check"
                            text: T.tr("You can unplug it")
                        }
                        Btn {
                            visible: card.gone && (card.m.ejected || []).includes(Service.me)
                            kind: "tonal"
                            size: "sm"
                            text: T.tr("Open again")
                            onClicked: Service.act("mount", { device: card.m.device })
                        }
                        Btn {
                            visible: !card.gone && !!card.mine
                            kind: "out"
                            size: "sm"
                            icon: "folder_open"
                            text: T.tr("Open")
                            onClicked: Qt.openUrlExternally("file://" + card.mine.path)
                        }
                        Btn {
                            visible: !!card.m.locked
                            kind: "tonal"
                            size: "sm"
                            icon: "lock_open"
                            text: T.tr("Unlock…")
                            onClicked: Nav.ask("unlock", { device: card.m.device, volume: card.m.dev, name: page.nameOf(card.m) })
                        }
                        Btn {
                            visible: !card.gone && card.formats
                            kind: "ghost"
                            size: "sm"
                            icon: "delete_sweep"
                            tip: card.several ? T.tr("Erase the whole stick and make a new filesystem") : T.tr("Erase it and make a new filesystem")
                            text: T.tr("Format…")
                            onClicked: Nav.ask("format", { device: card.m.device, name: page.nameOf(card.m) })
                        }
                        Btn {
                            id: cardMove

                            // (nor is it moved without the hub or port it was given or shared with)
                            visible: page.admin && !!card.dev && !card.dev.claim && !card.gone && !card.opens
                            kind: "tonal"
                            size: "sm"
                            text: T.tr("Move")
                            onClicked: page.move(cardMove, card.dev)
                        }
                    }
                }

                // why it does not open, or only to be read
                RowLayout {
                    Layout.fillWidth: true
                    visible: !card.gone && !!card.m.problem
                    spacing: Theme.px(10)

                    Icon {
                        Layout.alignment: Qt.AlignTop
                        name: "warning"
                        size: 18
                        color: Theme.warn
                    }
                    Txt {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        text: Model.driveTrouble(card.m) + (card.formats && !card.opens ? " " + (card.several ? T.tr("Formatting erases the whole stick.") : T.tr("Formatting erases what is on it.")) : "")
                    }
                }

                // how full
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: !card.gone && !!card.m.size && card.opens
                    spacing: Theme.px(6)

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: Theme.px(8)
                        radius: height / 2
                        color: Theme.c3
                        clip: true

                        Rectangle {
                            width: parent.width * Math.min(1, card.fill)
                            height: parent.height
                            radius: height / 2
                            color: card.fill > 0.85 ? Theme.warn : Theme.p
                        }
                    }
                    Txt {
                        style: "sub"
                        text: T.f("{used} used · {free} free", { used: Model.bytes(card.m.used || 0), free: Model.bytes(Math.max(0, (card.m.size || 0) - (card.m.used || 0))) })
                    }
                }

                // who has it open
                Rectangle {
                    Layout.fillWidth: true
                    visible: !card.gone && (card.m.doors || []).length > 0
                    implicitHeight: doors.implicitHeight + Theme.px(8)
                    radius: Theme.px(18)
                    color: Theme.c2

                    ColumnLayout {
                        id: doors

                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.margins: Theme.px(4)
                        anchors.leftMargin: Theme.px(6)
                        anchors.rightMargin: Theme.px(6)
                        spacing: 0

                        Repeater {
                            model: card.m.doors || []

                            delegate: Item {
                                id: door

                                required property var modelData
                                required property int index
                                readonly property var s: page.seatOf(modelData.user)
                                readonly property var open: modelData.open || []
                                readonly property bool sharedDoor: !!card.dev && card.dev.seat && s && s.seat !== card.dev.seat || !!card.dev && !card.dev.seat && !!s
                                readonly property var files: {
                                    const out = [];
                                    for (const f of open) {
                                        const b = f.path ? f.path.split("/").pop() : "";
                                        if (b && !out.includes(b))
                                            out.push(b);
                                    }
                                    return out;
                                }

                                Layout.fillWidth: true
                                implicitHeight: dRow.implicitHeight + Theme.px(20)

                                Rectangle {
                                    visible: door.index > 0
                                    width: parent.width
                                    height: 1
                                    color: Theme.alpha(Theme.olv, 0.6)
                                }

                                ColumnLayout {
                                    id: dRow

                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    anchors.leftMargin: Theme.px(8)
                                    anchors.rightMargin: Theme.px(8)
                                    spacing: Theme.px(8)

                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: Theme.px(12)

                                        SeatChip {
                                            id: doorChip

                                            size: "s"
                                            number: door.s ? door.s.number : 1
                                            colour: door.s ? door.s.colour : 1
                                        }
                                        ColumnLayout {
                                            Layout.preferredWidth: Theme.px(200)
                                            Layout.fillWidth: page.narrow
                                            spacing: 0
                                            Txt {
                                                Layout.fillWidth: true
                                                font.weight: Font.Medium
                                                text: (door.s ? door.s.seat : T.tr("Main")) + " · " + door.modelData.user
                                            }
                                            Txt {
                                                Layout.fillWidth: true
                                                style: "mono"
                                                color: Theme.onv
                                                elide: Text.ElideMiddle
                                                text: door.modelData.path
                                            }
                                        }
                                        Access {
                                            visible: !page.narrow
                                            only: door.modelData.readonly
                                        }
                                        OpenFiles {
                                            visible: !page.narrow
                                            files: door.files
                                            inUse: door.open.length > 0
                                        }
                                        Btn {
                                            visible: page.admin || door.modelData.user === Service.me
                                            kind: "ghost"
                                            size: "sm"
                                            text: door.sharedDoor && page.admin ? T.tr("Stop sharing") : door.modelData.user === Service.me ? T.tr("Eject for me") : T.f("Eject for {seat}", { seat: door.s ? door.s.seat : door.modelData.user })
                                            onClicked: {
                                                if (door.sharedDoor && page.admin && door.s)
                                                    Actions.unshare(card.dev, door.s.seat);
                                                else
                                                    Nav.ask("eject", { device: card.m.device, user: door.modelData.user === Service.me ? null : door.modelData.user });
                                            }
                                        }
                                    }
                                    // in a narrow window how it is open, and the files, have a line of theirs
                                    RowLayout {
                                        Layout.fillWidth: true
                                        Layout.leftMargin: doorChip.width + Theme.px(12)
                                        visible: page.narrow
                                        spacing: Theme.px(10)

                                        Access {
                                            only: door.modelData.readonly
                                        }
                                        OpenFiles {
                                            files: door.files
                                            inUse: door.open.length > 0
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    visible: page.admin && !card.gone && !!card.dev && card.opens
                    spacing: Theme.px(8)

                    Btn {
                        // (what its seat has with all of a hub or port is not shared by itself)
                        visible: !(card.dev && card.dev.seat && card.dev.claim)
                        kind: "tonal"
                        size: "sm"
                        icon: "share"
                        text: card.sharedTo.length ? T.tr("Shares…") : T.tr("Share…")
                        onClicked: Nav.ask("share", { device: card.m.device })
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                    Btn {
                        kind: "ghost"
                        size: "sm"
                        fgColor: Theme.err
                        text: T.tr("Eject anyway…")
                        onClicked: page.askEjectAnyway(card.m)
                    }
                }
            }
        }
    }

    // the main seat's: its desktop opens them (Hyprseat does not mount them); an admin may give
    // one to a seat or share it
    Repeater {
        model: page.desk

        delegate: Card {
            id: deskCard

            required property var modelData
            readonly property var d: modelData
            readonly property bool running: !!d.seat && Model.seats.some(s => s.seat === d.seat && s.state === "running")

            Layout.fillWidth: true
            radius: Theme.px(24)
            implicitHeight: deskRow.implicitHeight + Theme.px(36)

            RowLayout {
                id: deskRow

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                anchors.margins: Theme.px(18)
                spacing: Theme.px(14)

                IconBox {
                    box: 52
                    iconSize: 24
                    radius: Theme.px(16)
                    name: "usb"
                    color: Theme.c2
                    fg: Theme.onv
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(2)
                    Txt {
                        Layout.fillWidth: true
                        style: "t2"
                        text: Model.name(deskCard.d)
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: deskCard.running ? Model.empty(deskCard.d) ? T.f("{port} · {seat}: there is no card in it", { port: Model.port(deskCard.d), seat: deskCard.d.seat }) : Model.port(deskCard.d) + " · " + deskCard.d.seat : deskCard.d.seat ? T.f("{port} · for {seat}, when it starts", { port: Model.port(deskCard.d), seat: deskCard.d.seat }) : T.f("{port} · on the main seat: your desktop opens it, as any drive", { port: Model.port(deskCard.d) })
                    }
                }
                Btn {
                    visible: page.admin && !deskCard.d.seat
                    kind: "out"
                    size: "sm"
                    icon: "share"
                    text: T.tr("Share…")
                    onClicked: Nav.ask("share", { device: deskCard.d.id })
                }
                Btn {
                    id: deskMove

                    // (nor is it moved without the hub or port it was given or shared with)
                    visible: page.admin && !deskCard.d.claim
                    kind: "tonal"
                    size: "sm"
                    text: T.tr("Move")
                    onClicked: page.move(deskMove, deskCard.d)
                }
            }
        }
    }

    SeatMenu {
        id: seatMenu
    }

    // nothing plugged in
    Card {
        Layout.fillWidth: true
        visible: Service.media.length === 0 && page.desk.length === 0
        radius: Theme.px(24)
        implicitHeight: Theme.px(180)

        ColumnLayout {
            anchors.centerIn: parent
            spacing: Theme.px(8)
            Icon {
                Layout.alignment: Qt.AlignHCenter
                name: "usb"
                size: 32
                color: Theme.onv
            }
            Txt {
                Layout.alignment: Qt.AlignHCenter
                color: Theme.onv
                text: T.tr("No drive plugged into a seat.")
            }
        }
    }

    // whether they may write on it
    component Access: Tag {
        property bool only

        icon: only ? "visibility" : "edit"
        text: only ? T.tr("Read only") : T.tr("Read and write")
    }

    // what somebody has open on a drive
    component OpenFiles: RowLayout {
        id: opened

        property var files: []
        property bool inUse: false

        Layout.fillWidth: true
        spacing: Theme.px(6)

        Icon {
            name: opened.files.length ? "description" : "check"
            size: 16
            color: opened.files.length ? Theme.warn : Theme.ok
        }
        Txt {
            Layout.fillWidth: true
            style: "sub"
            elide: Text.ElideRight
            color: opened.files.length ? Theme.warn : Theme.ok
            text: opened.files.length ? T.n("{n} file open: {files}", "{n} files open: {files}", opened.files.length).replace("{files}", opened.files.join(", ")) : opened.inUse ? T.tr("A program is in it") : T.tr("No file open")
        }
    }
}
