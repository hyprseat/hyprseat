pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// Erasing a seat's stick: Nav.ask("format", {device, name}). One new filesystem on it, named.
Dialog {
    id: root

    readonly property var a: Nav.dialogArgs
    property string fs: "exfat"
    property bool working: false
    property string error: ""
    readonly property int longest: fs === "vfat" ? 11 : fs === "ext4" ? 16 : 15

    title: T.f("Format {name}", { name: root.a.name || "" })
    sub: T.f("Everything on {name} is erased.", { name: root.a.name || "" })
    icon: "delete_sweep"
    alert: true

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Theme.px(10)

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
            visible: root.error !== ""
            style: "sub"
            color: Theme.err
            wrapMode: Text.Wrap
            text: root.error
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
            enabled: !root.working
            onClicked: {
                root.working = true;
                root.error = "";
                const args = { device: root.a.device, fs: root.fs };
                if (name.text.trim())
                    args.label = name.text.trim();
                Service.act("format", args, () => {
                    root.working = false;
                    Nav.dialog = "";
                }, msg => {
                    root.working = false;
                    root.error = msg;
                });
            }
        }
    ]
}
