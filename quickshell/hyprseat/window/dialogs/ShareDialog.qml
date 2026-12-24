pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// Sharing a device, or some together, with some seats, each with its permission (drives: read
// only, or read and write). The service gives a shared device only to those named: the main seat
// is one of the rows, ticked when it has it now. Nav.ask("share", {device}) or ({devices: [ids],
// done}): done runs once they are shared.
Dialog {
    id: root

    readonly property var ds: (Nav.dialogArgs.devices || [Nav.dialogArgs.device]).map(id => Model.sharedAs(Model.device(id))).filter((x, i, all) => !!x && all.indexOf(x) === i)
    readonly property var d: ds.length === 1 ? ds[0] : null
    readonly property bool drive: ds.some(x => (x.kinds || []).includes("storage"))
    readonly property var m: d ? Service.media.find(x => x.device === d.id) || null : null
    // seat → "off", "ro" or "rw"; the main seat is "seat0". Several devices: what they all have,
    // or "some" where they differ: left so, each keeps what it has there
    property var modes: {
        const out = {};
        for (const seat of ["seat0"].concat(Model.seats.map(s => s.seat))) {
            const all = root.ds.map(x => root.modeOf(x, seat));
            out[seat] = all.length && all.every(v => v === all[0]) ? all[0] : "some";
        }
        return out;
    }
    function modeOf(x: var, seat: string): string {
        const was = x.shared || [];
        if (was.length)
            return was.includes(seat) ? "rw" : was.includes(seat + ":ro") ? "ro" : "off";
        return (x.seat || "seat0") === seat ? "rw" : "off";
    }
    readonly property var rows: [{ seat: "seat0", name: T.tr("Main"), who: Service.me, number: 1, colour: 1 }].concat(Model.seats.map(s => ({
                    seat: s.seat,
                    name: s.seat,
                    who: s.user || "",
                    number: s.number,
                    colour: s.colour
                })))
    readonly property bool sharing: Object.keys(modes).some(k => modes[k] !== "off")

    // the seats a device goes to: "seat" or "seat:ro" (read only is for drives)
    function withFor(x: var): var {
        const disk = (x.kinds || []).includes("storage");
        return Object.keys(root.modes).map(k => [k, root.modes[k] === "some" ? root.modeOf(x, k) : root.modes[k]]).filter(e => e[1] !== "off").map(e => e[1] === "ro" && disk ? e[0] + ":ro" : e[0]);
    }

    function set(seat: string, mode: string): void {
        const c = Object.assign({}, modes);
        c[seat] = mode;
        modes = c;
    }

    title: d ? T.f("Share {device}", { device: Model.name(d) }) : T.n("Share {n} device", "Share {n} devices", ds.length)
    sub: {
        if (!d)
            return T.list(ds.map(x => Model.shortName(x)));
        const parts = [];
        if (m && m.size)
            parts.push(Model.bytes(m.size));
        parts.push(d.seat ? T.f("at {seat}", { seat: d.seat }) : T.tr("on the main seat"));
        parts.push(Model.port(d));
        return parts.join(" · ");
    }
    icon: !d ? "devices" : drive ? "hard_drive" : Model.deviceIcon(d)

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
                        checked: r.mode !== "off" && r.mode !== "some"
                        label: r.modelData.name
                        hint: r.mode === "some" ? T.tr("Has some of them: they stay as they are") : r.modelData.who
                        onToggled: root.set(r.modelData.seat, r.mode === "off" || r.mode === "some" ? (root.drive ? "ro" : "rw") : "off")

                        SeatChip {
                            size: "s"
                            number: r.modelData.number
                            colour: r.modelData.colour
                            Accessible.ignored: true
                        }
                    }
                    Seg {
                        visible: root.drive && r.mode !== "off" && r.mode !== "some"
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
            text: root.sharing ? T.tr("Share") : T.tr("Stop sharing")
            onClicked: {
                const ds = root.ds, on = root.sharing, done = Nav.dialogArgs.done;
                const ws = ds.map(x => root.withFor(x));
                Nav.dialog = "";
                if (done)
                    done();
                if (ds.length === 1) {
                    const dev = ds[0];
                    Service.act("share", { device: Model.claimOf(dev), with: ws[0] }, () => Notify.show(on ? T.f("{device} shared", { device: Model.name(dev) }) : T.f("{device} is no longer shared", { device: Model.name(dev) })));
                    return;
                }
                let left = ds.length;
                ds.forEach((x, i) => Service.act("share", { device: Model.claimOf(x), with: ws[i] }, () => {
                    if (--left === 0)
                        Notify.show(on ? T.n("{n} device shared", "{n} devices shared", ds.length) : T.n("{n} device no longer shared", "{n} devices no longer shared", ds.length));
                }));
            }
        }
    ]
}
