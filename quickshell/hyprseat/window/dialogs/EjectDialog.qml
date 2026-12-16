pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.services
import qs.components

// Ejecting a drive: tried at once; if files are open there, which and in what, and the choice
// between telling whoever has them open (it ejects by itself once they close them) and
// ejecting anyway. Nav.ask("eject", {device, user}): `user` whose doors (an admin's, for a seat).
Dialog {
    id: root

    readonly property var a: Nav.dialogArgs
    readonly property var d: Model.device(a.device)
    readonly property var m: Service.media.find(x => x.device === a.device) || null
    readonly property string who: a.user || Service.me
    readonly property var whose: Model.seatOfUser(who)
    readonly property string what: d ? Model.name(d) : (m ? m.label : a.device || "")
    property string phase: "trying"   // trying, open, asked
    property var files: []

    alert: phase !== "trying"
    title: phase === "trying" ? T.f("Ejecting {drive}…", { drive: what }) : T.f("{drive} is still in use", { drive: what })
    sub: phase === "trying" ? "" : whose ? T.f("At {seat}, {user} has these files open:", { seat: whose.seat, user: who }) : T.f("{user} has these files open:", { user: who })
    icon: "eject"
    iconBg: phase === "trying" ? Theme.c3 : Theme.warnc
    iconFg: phase === "trying" ? Theme.onv : Theme.onwarnc

    function eject(force: bool, wait: bool): void {
        Service.ask("eject", { device: a.device, user: a.user || null, force: force, wait: wait }, r => {
            if (r.ok && r.waiting) {
                root.phase = "asked";
            } else if (r.ok) {
                Nav.dialog = "";
                Notify.show((r.unplug || []).length ? T.f("{drive} can be unplugged", { drive: root.what }) : T.f("{drive} ejected for {user}", { drive: root.what, user: root.who }));
            } else if (r.open && r.open.length) {
                root.files = r.open;
                root.phase = "open";
            } else {
                Nav.dialog = "";
                Notify.error(r.error ? r.error.message : "");
            }
        });
    }

    Component.onCompleted: eject(false, false)

    // the program by its name, as the menus call it
    function program(p: string): string {
        const e = DesktopEntries.heuristicLookup(p);
        if (e)
            return e.name;
        const known = { "soffice.bin": "LibreOffice", libreoffice: "LibreOffice", gimp: "GIMP", vlc: "VLC", mpv: "mpv" }[p];
        return known || (p ? p[0].toUpperCase() + p.slice(1) : "");
    }

    Spinner {
        Layout.alignment: Qt.AlignHCenter
        visible: root.phase === "trying"
    }

    Rectangle {
        Layout.fillWidth: true
        visible: root.phase !== "trying"
        implicitHeight: fileCol.implicitHeight + Theme.px(12)
        radius: Theme.px(18)
        color: Theme.c2

        ColumnLayout {
            id: fileCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(6)
            spacing: Theme.px(2)

            Repeater {
                model: root.files

                delegate: RowLayout {
                    id: file

                    required property var modelData
                    readonly property string base: modelData.path ? modelData.path.split("/").pop() : ""

                    Layout.fillWidth: true
                    Layout.margins: Theme.px(8)
                    spacing: Theme.px(12)

                    Icon {
                        name: !file.base ? "folder_open" : /\.(png|jpe?g|gif|webp|heic|raw|tiff?)$/i.test(file.base) ? "image" : /\.(mp4|mkv|avi|mov|webm|mp3|flac|ogg|wav)$/i.test(file.base) ? "movie" : "description"
                        color: Theme.onv
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Txt {
                            Layout.fillWidth: true
                            style: "mono"
                            size: 12.5
                            color: Theme.on
                            text: file.base || T.tr("the drive itself")
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            text: root.program(file.modelData.program)
                        }
                    }
                }
            }
        }
    }

    Rectangle {
        Layout.fillWidth: true
        visible: root.phase === "open"
        implicitHeight: lossRow.implicitHeight + Theme.px(24)
        radius: Theme.px(16)
        color: Theme.errc

        RowLayout {
            id: lossRow

            anchors.fill: parent
            anchors.margins: Theme.px(12)
            anchors.leftMargin: Theme.px(14)
            spacing: Theme.px(10)
            Icon {
                name: "warning"
                color: Theme.onerrc
            }
            Txt {
                Layout.fillWidth: true
                size: 13
                color: Theme.onerrc
                wrapMode: Text.Wrap
                text: T.f("If you eject it now, what {user} has not saved is lost.", { user: root.who })
            }
        }
    }

    Rectangle {
        Layout.fillWidth: true
        visible: root.phase === "asked"
        implicitHeight: askRow.implicitHeight + Theme.px(24)
        radius: Theme.px(16)
        color: Theme.alpha(Theme.p, 0.12)

        RowLayout {
            id: askRow

            anchors.fill: parent
            anchors.margins: Theme.px(12)
            anchors.leftMargin: Theme.px(14)
            spacing: Theme.px(10)
            Spinner {
                size: 22
            }
            Txt {
                Layout.fillWidth: true
                size: 13
                wrapMode: Text.Wrap
                text: root.whose ? T.f("Notice shown at {seat}. It ejects by itself when {user} closes the files.", { seat: root.whose.seat, user: root.who }) : T.f("{user} was told. It ejects by itself when they close the files.", { user: root.who })
            }
        }
    }

    buttons: [
        Btn {
            kind: "ghost"
            text: root.phase === "asked" ? T.tr("Close") : T.tr("Cancel")
            onClicked: Nav.dialog = ""
        },
        Item {
            Layout.fillWidth: true
        },
        Btn {
            visible: root.phase !== "trying"
            kind: "dout"
            text: T.tr("Eject anyway")
            onClicked: root.eject(true, false)
        },
        Btn {
            visible: root.phase !== "trying" && root.who !== Service.me
            kind: "fill"
            icon: "notifications"
            text: T.f("Tell {user}", { user: root.who })
            enabled: root.phase === "open"
            onClicked: root.eject(false, true)
        }
    ]
}
