pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// Sharing a device with some seats, each with its permission (drives: read only, or read and
// write). The service gives a shared device only to those named: the main seat is one of the
// rows, ticked when it has it now. Nav.ask("share", {device}).
Dialog {
    id: root

    readonly property var d: Model.device(Nav.dialogArgs.device)
    readonly property bool drive: !!d && (d.kinds || []).includes("storage")
    readonly property var m: d ? Service.media.find(x => x.device === d.id) || null : null
    // seat → "off", "ro" or "rw"; the main seat is "seat0"
    property var modes: {
        const out = {};
        const was = d ? d.shared || [] : [];
        out.seat0 = !d ? "off" : was.length ? (was.includes("seat0") ? "rw" : was.includes("seat0:ro") ? "ro" : "off") : (d.seat ? "off" : "rw");
        for (const s of Model.seats) {
            out[s.seat] = was.includes(s.seat) ? "rw" : was.includes(s.seat + ":ro") ? "ro" : (d && d.seat === s.seat && !was.length ? "rw" : "off");
        }
        return out;
    }
    readonly property var rows: [{ seat: "seat0", name: T.tr("Main"), who: Service.me, number: 1, colour: 1 }].concat(Model.seats.map(s => ({
                    seat: s.seat,
                    name: s.seat,
                    who: s.user || T.tr("login screen"),
                    number: s.number,
                    colour: s.colour
                })))
    readonly property var with_: Object.keys(modes).filter(k => modes[k] !== "off").map(k => modes[k] === "ro" ? k + ":ro" : k)

    function set(seat: string, mode: string): void {
        const c = Object.assign({}, modes);
        c[seat] = mode;
        modes = c;
    }

    title: T.f("Share {device}", { device: d ? Model.name(d) : "" })
    sub: {
        if (!d)
            return "";
        const parts = [];
        if (m && m.size)
            parts.push(Model.bytes(m.size));
        parts.push(d.seat ? T.f("at {seat}", { seat: d.seat }) : T.tr("on the main seat"));
        parts.push(Model.port(d));
        return parts.join(" · ");
    }
    icon: drive ? "hard_drive" : Model.deviceIcon(d)

    Txt {
        style: "sub"
        text: T.tr("With which seats?")
    }

    Rectangle {
        Layout.fillWidth: true
        implicitHeight: rowsCol.implicitHeight + Theme.px(12)
        radius: Theme.px(18)
        color: Theme.c2

        ColumnLayout {
            id: rowsCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(6)
            spacing: Theme.px(4)

            Repeater {
                model: root.rows

                delegate: RowLayout {
                    id: r

                    required property var modelData
                    readonly property string mode: root.modes[modelData.seat] || "off"

                    Layout.fillWidth: true
                    Layout.minimumHeight: Theme.px(48)
                    Layout.leftMargin: Theme.px(10)
                    Layout.rightMargin: Theme.px(10)
                    spacing: Theme.px(12)

                    Check {
                        Layout.fillWidth: true
                        checked: r.mode !== "off"
                        label: r.modelData.name
                        hint: r.modelData.who
                        onToggled: root.set(r.modelData.seat, r.mode === "off" ? (root.drive ? "ro" : "rw") : "off")

                        SeatChip {
                            size: "s"
                            number: r.modelData.number
                            colour: r.modelData.colour
                        }
                    }
                    Seg {
                        visible: root.drive && r.mode !== "off"
                        Layout.preferredWidth: Theme.px(230)
                        tray: Theme.c1
                        label: T.f("Permission for {seat}", { seat: r.modelData.name })
                        value: r.mode
                        options: [
                            { value: "ro", label: T.tr("Read only") },
                            { value: "rw", label: T.tr("Read and write") }
                        ]
                        onPicked: v => root.set(r.modelData.seat, v)
                    }
                }
            }
        }
    }

    Txt {
        Layout.fillWidth: true
        style: "sub"
        wrapMode: Text.Wrap
        text: root.drive ? T.tr("Each sees it mounted on its own. If more seats write, do not open the same file together.") : T.tr("Every seat ticked uses it at the same time.")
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
            kind: "fill"
            text: root.with_.length ? T.tr("Share") : T.tr("Stop sharing")
            onClicked: {
                const dev = root.d, w = root.with_;
                Nav.dialog = "";
                Service.act("share", { device: dev.id, with: w }, () => Notify.show(w.length ? T.f("{device} shared", { device: Model.name(dev) }) : T.f("{device} is no longer shared", { device: Model.name(dev) })));
            }
        }
    ]
}
