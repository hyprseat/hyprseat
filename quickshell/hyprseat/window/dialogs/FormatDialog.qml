pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// Erasing a seat's stick: Nav.ask("format", {device, name}). One new filesystem on it, named. What is
// erased is the stick (or the card in a reader) shown here, or nothing: another one of the same model
// on the same port has the same id, not the same disk.
Dialog {
    id: root

    readonly property var a: Nav.dialogArgs
    readonly property var d: Model.device(a.device)
    readonly property var disk: Model.disk(d)
    // the one shown: the first that is there, a moment after the stick is plugged in
    property var seen: null
    readonly property bool another: !working && seen !== null && (!disk || disk.seq !== seen.seq)
    // what tells it from the others: how big, where, what is on it
    readonly property string which: {
        const labels = Service.media.filter(m => m.device === a.device && m.label).map(m => m.label);
        return [seen ? Model.bytes(seen.size) : "", d ? Model.port(d) : "", T.list(labels)].filter(x => x).join(" · ");
    }
    property string fs: "exfat"
    property bool working: false
    // why it was not formatted, and whether it may be erased by now: refused, it is not
    property string error: ""
    property bool erased: false
    readonly property int longest: fs === "ext4" ? 16 : 11
    readonly property string problem: {
        if (root.error && (root.erased || !root.another))
            return root.error;
        if (root.another)
            return T.tr("It was unplugged, or another one is in its place: nothing was erased. Close this and start again.");
        if (root.seen)
            return "";
        if (!root.d || !root.d.present)
            return T.tr("It is not plugged in.");
        if (!(root.d.disks || []).length)
            return T.tr("One moment: it is not ready yet.");
        return Model.empty(root.d) ? T.tr("There is no card in it.") : T.tr("There is more than one card in it: leave in only the one to format.");
    }

    function format(): void {
        const args = { device: root.a.device, fs: root.fs, disk: root.seen.seq };
        if (name.text.trim())
            args.label = name.text.trim();
        root.working = true;
        root.error = "";
        Actions.format(args, root.a.name || "", (msg, refused) => {
            root.working = false;
            if (!msg) {
                Nav.dialog = "";
                return;
            }
            root.erased = root.erased || !refused;
            root.error = msg;
        });
    }

    title: T.f("Format {name}", { name: root.a.name || "" })
    sub: T.f("Everything on {name} is erased.", { name: root.a.name || "" })
    icon: "delete_sweep"
    alert: true
    onDiskChanged: if (!seen && disk)
        seen = disk
    Component.onCompleted: seen = seen || disk
    onWorkingChanged: Nav.busy = working
    Component.onDestruction: Nav.busy = false

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Theme.px(10)

        Txt {
            Layout.fillWidth: true
            visible: root.which !== ""
            elide: Text.ElideRight
            text: root.which
        }
        Seg {
            label: T.tr("Filesystem")
            value: root.fs
            options: [
                { value: "exfat", label: "exFAT" },
                { value: "vfat", label: "FAT32" },
                { value: "ext4", label: "ext4" }
            ]
            onPicked: v => root.fs = v
        }
        Txt {
            Layout.fillWidth: true
            style: "sub"
            wrapMode: Text.Wrap
            text: root.fs === "exfat" ? T.tr("Opens on Windows, macOS, Linux, TVs and cameras; files of any size.") : root.fs === "vfat" ? T.tr("Opens on almost anything, older devices too; files up to 4 GB.") : T.tr("Linux only: it keeps owners and permissions.")
        }
        Field {
            id: name

            Layout.fillWidth: true
            icon: "label"
            hint: T.f("Its name (up to {n} letters)", { n: root.longest })
            label: T.tr("Its name")
            input.maximumLength: root.longest
        }
        Txt {
            Layout.fillWidth: true
            visible: text !== ""
            style: "sub"
            color: root.seen ? Theme.err : Theme.onv
            wrapMode: Text.Wrap
            text: root.problem
        }
    }

    buttons: [
        Item {
            Layout.fillWidth: true
        },
        Btn {
            kind: "ghost"
            text: T.tr("Cancel")
            enabled: !root.working
            onClicked: Nav.dialog = ""
        },
        Btn {
            kind: "danger"
            text: root.working ? T.tr("Formatting…") : T.tr("Erase and format")
            busy: root.working
            enabled: !root.working && !root.another && root.seen !== null
            onClicked: root.format()
        }
    ]
}
