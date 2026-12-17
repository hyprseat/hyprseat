pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.services
import qs.components

// The drives plugged into the seats: how full each is, who has it open (seat, person, folder,
// read-only or not, the files open there), ejecting for one or for all, sharing, and the ones
// ejected that can be unplugged now.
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
        return (m.size || 0) >= 256e9;
    }
    // Chiavetta · USB 1-4.4, sull’hub di tv
    function line(m: var): string {
        const d = devOf(m);
        const parts = [page.big(m) ? T.tr("Disk") : T.tr("Stick")];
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

    // plugged in and not mounted by Hyprseat: the main seat's own, which its desktop opens
    readonly property var desk: Service.devices.filter(d => d.present && Model.kind(d) === "storage" && !Service.media.some(m => m.device === d.id))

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
            // an admin's, or the seat's user's when nobody else has it
            readonly property bool formats: page.admin || (card.m.locked ? !!card.dev && card.dev.seat === Service.mySeat : !!card.mine && !card.mine.readonly && (card.m.doors || []).length === 1)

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

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(14)

                    IconBox {
                        box: 52
                        iconSize: 24
                        radius: Theme.px(16)
                        name: card.m.locked ? "lock" : page.big(card.m) ? "hard_drive" : "usb"
                        color: card.gone ? Theme.okc : card.m.locked ? Theme.c3 : Theme.sc
                        fg: card.gone ? Theme.onokc : card.m.locked ? Theme.onv : Theme.onsc
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(2)
                        RowLayout {
                            spacing: Theme.px(10)
                            Txt {
                                style: "t2"
                                text: page.nameOf(card.m)
                            }
                            Txt {
                                style: "sub"
                                visible: !!card.m.size
                                text: Model.bytes(card.m.size)
                            }
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            text: page.line(card.m)
                        }
                    }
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
                        tip: T.tr("Erase it and make a new filesystem")
                        text: T.tr("Format…")
                        onClicked: Nav.ask("format", { device: card.m.device, name: page.nameOf(card.m) })
                    }
                }

                // how full
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: !card.gone && !!card.m.size && !card.m.locked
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

                                RowLayout {
                                    id: dRow

                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    anchors.leftMargin: Theme.px(8)
                                    anchors.rightMargin: Theme.px(8)
                                    spacing: Theme.px(12)

                                    SeatChip {
                                        size: "s"
                                        number: door.s ? door.s.number : 1
                                        colour: door.s ? door.s.colour : 1
                                    }
                                    ColumnLayout {
                                        Layout.preferredWidth: Theme.px(200)
                                        Layout.fillWidth: false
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
                                    Tag {
                                        icon: door.modelData.readonly ? "visibility" : "edit"
                                        text: door.modelData.readonly ? T.tr("Read only") : T.tr("Read and write")
                                    }
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: Theme.px(6)
                                        Icon {
                                            name: door.files.length ? "description" : "check"
                                            size: 16
                                            color: door.files.length ? Theme.warn : Theme.ok
                                        }
                                        Txt {
                                            Layout.fillWidth: true
                                            style: "sub"
                                            elide: Text.ElideRight
                                            color: door.files.length ? Theme.warn : Theme.ok
                                            text: door.files.length ? T.n("{n} file open: {files}", "{n} files open: {files}", door.files.length).replace("{files}", door.files.join(", ")) : door.open.length ? T.tr("A program is in it") : T.tr("No file open")
                                        }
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
                            }
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    visible: page.admin && !card.gone && !!card.dev && !card.m.locked
                    spacing: Theme.px(8)

                    Btn {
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
                        onClicked: {
                            const m = card.m, name = page.nameOf(m);
                            const open = (m.doors || []).filter(d => (d.open || []).length).map(d => d.user);
                            Nav.ask("confirm", {
                                title: T.f("Eject {drive} for everyone?", { drive: name }),
                                text: open.length ? T.f("{users} still have files open there: what is not saved is lost.", { users: T.list(open) }) : T.tr("Nobody has a file open there now."),
                                icon: "eject",
                                danger: true,
                                action: T.tr("Eject"),
                                run: () => {
                                    for (const d of m.doors || [])
                                        Service.ask("eject", { device: m.device, user: d.user === Service.me ? null : d.user, force: true }, r => {
                                            if (!r.ok)
                                                Notify.error(r.error);
                                        });
                                }
                            });
                        }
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
                        text: deskCard.running ? T.f("{port} · {seat}: nothing on it opens (not formatted, or a filesystem Hyprseat does not know)", { port: Model.port(deskCard.d), seat: deskCard.d.seat }) : deskCard.d.seat ? T.f("{port} · for {seat}, when it starts", { port: Model.port(deskCard.d), seat: deskCard.d.seat }) : T.f("{port} · on the main seat: your desktop opens it, as any stick", { port: Model.port(deskCard.d) })
                    }
                }
                Btn {
                    visible: deskCard.running && (page.admin || deskCard.d.seat === Service.mySeat)
                    kind: "ghost"
                    size: "sm"
                    icon: "delete_sweep"
                    text: T.tr("Format…")
                    onClicked: Nav.ask("format", { device: deskCard.d.id, name: Model.name(deskCard.d) })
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

                    visible: page.admin
                    kind: "tonal"
                    size: "sm"
                    text: T.tr("Move")
                    onClicked: {
                        deskMenu.parent = deskMove;
                        deskMenu.x = deskMove.width - deskMenu.width;
                        deskMenu.y = deskMove.height + Theme.px(6);
                        deskMenu.show(deskCard.d);
                    }
                }
            }
        }
    }

    SeatMenu {
        id: deskMenu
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
                text: T.tr("No stick or disk plugged into a seat.")
            }
        }
    }
}
