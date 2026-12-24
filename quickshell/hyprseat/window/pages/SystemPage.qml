pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.services
import qs.components

// The system: `hyprseat doctor`'s checks (what is not right first, with what to do), checking
// again, the report to copy, the versions, putting things back after a problem, the log.
Page {
    id: page

    readonly property bool admin: Service.admin
    readonly property var bad: Doctor.checks.filter(c => c.status !== "ok")
    readonly property var good: Doctor.checks.filter(c => c.status === "ok")
    property bool recovering: false

    // a check's name, in the user's language
    function label(c: var): string {
        return Doctor.label(c);
    }
    function shown(c: var): string {
        return Doctor.shown(c);
    }
    function advice(c: var): var {
        return Doctor.advice(c);
    }
    function version(v: var): string {
        return Doctor.version(v);
    }
    // the report: the checks and the versions, as plain text
    function report(): string {
        const lines = [T.f("Hyprseat — checked at {time}", { time: Model.clock(Math.floor(Doctor.at / 1000)) })];
        for (const c of Doctor.checks)
            lines.push((c.status === "ok" ? "ok   " : c.status === "warn" ? "warn " : "FAIL ") + page.label(c) + (c.detail ? " — " + c.detail : ""));
        lines.push("");
        for (const [k, name] of [["hyprseat", "Hyprseat"], ["hyprland", "Hyprland"], ["aquamarine", "Aquamarine"], ["quickshell", "Quickshell"]]) {
            const v = Doctor.versions[k];
            lines.push(name + " " + page.version(v) + (v && v.commit ? " (" + v.commit + ")" : ""));
        }
        return lines.join("\n");
    }

    title: T.tr("System")
    summary: {
        if (!Doctor.at)
            return Doctor.running ? T.tr("Checking…") : "";
        const fails = Doctor.checks.filter(c => c.status === "fail").length;
        const warns = Doctor.checks.filter(c => c.status === "warn").length;
        const parts = [T.f("Checked at {time}", { time: Model.clock(Math.floor(Doctor.at / 1000)) }), T.n("{n} fine", "{n} fine", page.good.length)];
        if (fails)
            parts.push(T.n("{n} to fix", "{n} to fix", fails));
        if (warns)
            parts.push(T.n("{n} to know", "{n} to know", warns));
        return parts.join(" · ");
    }
    actions: [
        Btn {
            kind: "out"
            icon: "refresh"
            text: T.tr("Check again")
            busy: Doctor.running
            onClicked: Doctor.run()
        },
        Btn {
            kind: "tonal"
            icon: "content_copy"
            text: T.tr("Copy the report")
            enabled: Doctor.at > 0
            onClicked: {
                Quickshell.clipboardText = page.report();
                Notify.show(T.tr("Report copied"));
            }
        }
    ]

    GridLayout {
        Layout.fillWidth: true
        columns: page.narrow ? 1 : 2
        columnSpacing: Theme.px(14)
        rowSpacing: Theme.px(14)

        // ---- the checks ----
        Card {
            Layout.fillWidth: true
            Layout.preferredWidth: 1.6
            Layout.alignment: Qt.AlignTop
            radius: Theme.px(24)
            implicitHeight: checks.implicitHeight + Theme.px(16)
            Accessible.role: Accessible.Grouping
            Accessible.name: T.tr("Checks")

            ColumnLayout {
                id: checks

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(8)
                spacing: Theme.px(2)

                Repeater {
                    model: page.bad

                    delegate: Rectangle {
                        id: warn

                        required property var modelData
                        readonly property bool fail: modelData.status === "fail"
                        readonly property var a: page.advice(modelData)
                        readonly property color fg: fail ? Theme.onerrc : Theme.onwarnc

                        Layout.fillWidth: true
                        Layout.bottomMargin: Theme.px(6)
                        implicitHeight: wCol.implicitHeight + Theme.px(28)
                        radius: Theme.px(18)
                        color: fail ? Theme.errc : Theme.warnc

                        ColumnLayout {
                            id: wCol

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(14)
                            spacing: Theme.px(8)

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: Theme.px(10)
                                Icon {
                                    Layout.alignment: Qt.AlignTop
                                    name: warn.fail ? "error" : "warning"
                                    color: warn.fg
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: Theme.px(2)
                                    Txt {
                                        Layout.fillWidth: true
                                        font.weight: Font.DemiBold
                                        color: warn.fg
                                        text: page.label(warn.modelData)
                                    }
                                    Txt {
                                        Layout.fillWidth: true
                                        size: 13
                                        color: warn.fg
                                        wrapMode: Text.Wrap
                                        text: warn.a.text
                                    }
                                }
                            }
                            RowLayout {
                                Layout.leftMargin: Theme.px(30)
                                spacing: Theme.px(8)
                                Btn {
                                    visible: warn.a.page !== ""
                                    size: "sm"
                                    kind: "fill"
                                    bgColor: warn.fg
                                    fgColor: warn.color
                                    text: warn.a.go
                                    onClicked: Nav.open(warn.a.page, "")
                                }
                                Btn {
                                    size: "sm"
                                    kind: "text"
                                    fgColor: warn.fg
                                    text: T.tr("In the guide")
                                    trailing: "open_in_new"
                                    onClicked: Qt.openUrlExternally(Links.guide)
                                }
                            }
                        }
                    }
                }

                Repeater {
                    model: page.good

                    delegate: RowLayout {
                        id: ok

                        required property var modelData

                        Layout.fillWidth: true
                        Layout.margins: Theme.px(7)
                        Layout.leftMargin: Theme.px(10)
                        Layout.rightMargin: Theme.px(10)
                        spacing: Theme.px(12)

                        Icon {
                            name: "check_circle"
                            fill: true
                            size: 18
                            color: Theme.ok
                        }
                        Txt {
                            Layout.fillWidth: true
                            size: 13.5
                            elide: Text.ElideRight
                            text: page.label(ok.modelData)
                        }
                        Txt {
                            Layout.maximumWidth: Theme.px(250)
                            style: "mono"
                            color: Theme.onv
                            elide: Text.ElideRight
                            text: page.shown(ok.modelData)
                        }
                    }
                }

                // still waiting for the first answer
                RowLayout {
                    visible: Doctor.checks.length === 0
                    Layout.margins: Theme.px(14)
                    spacing: Theme.px(10)
                    Spinner {
                        visible: Doctor.running
                    }
                    Txt {
                        color: Theme.onv
                        text: Doctor.running ? T.tr("Checking…") : T.tr("The checks did not run: is Hyprseat installed?")
                    }
                }
            }
        }

        // ---- the side ----
        ColumnLayout {
            Layout.fillWidth: true
            Layout.preferredWidth: 1
            Layout.alignment: Qt.AlignTop
            spacing: Theme.px(14)

            Card {
                Layout.fillWidth: true
                radius: Theme.px(24)
                implicitHeight: vCol.implicitHeight + Theme.px(36)

                ColumnLayout {
                    id: vCol

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.margins: Theme.px(18)
                    spacing: Theme.px(10)

                    Txt {
                        style: "lbl"
                        text: T.tr("Versions")
                    }
                    Repeater {
                        model: [["hyprseat", "Hyprseat"], ["hyprland", "Hyprland"], ["aquamarine", "Aquamarine"], ["quickshell", "Quickshell"]]

                        delegate: RowLayout {
                            required property var modelData

                            Layout.fillWidth: true
                            spacing: Theme.px(10)
                            Txt {
                                Layout.fillWidth: true
                                size: 13.5
                                color: Theme.onv
                                text: modelData[1]
                            }
                            Txt {
                                style: "mono"
                                color: Theme.on
                                text: page.version(Doctor.versions[modelData[0]])
                            }
                        }
                    }
                }
            }

            Card {
                Layout.fillWidth: true
                radius: Theme.px(24)
                implicitHeight: rCol.implicitHeight + Theme.px(36)

                ColumnLayout {
                    id: rCol

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.margins: Theme.px(18)
                    spacing: Theme.px(10)

                    Txt {
                        style: "lbl"
                        text: T.tr("After a problem")
                    }
                    Txt {
                        Layout.fillWidth: true
                        size: 13.5
                        color: Theme.onv
                        wrapMode: Text.Wrap
                        text: T.tr("Brings back to the main seat the devices no seat holds any more, and turns on the ports left off. The seats that are on stay as they are. A lent screen you take back from Screens.")
                    }
                    Btn {
                        visible: page.admin
                        size: "sm"
                        kind: "tonal"
                        icon: "reset_wrench"
                        text: T.tr("Put back in place")
                        busy: page.recovering
                        onClicked: {
                            page.recovering = true;
                            Service.ask("recover", null, r => {
                                page.recovering = false;
                                if (!r.ok)
                                    Notify.error(r.error ? r.error.message : "");
                                else
                                    Notify.show((r.recovered || []).length ? T.n("{n} thing put back", "{n} things put back", r.recovered.length) : T.tr("Nothing was out of place"));
                            });
                        }
                    }
                }
            }

            Card {
                Layout.fillWidth: true
                radius: Theme.px(24)
                implicitHeight: lCol.implicitHeight + Theme.px(36)

                ColumnLayout {
                    id: lCol

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.margins: Theme.px(18)
                    spacing: Theme.px(10)

                    Txt {
                        style: "lbl"
                        text: T.tr("Log")
                    }
                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: cmd.implicitHeight + Theme.px(20)
                        radius: Theme.px(12)
                        color: Theme.c2

                        Txt {
                            id: cmd

                            anchors.verticalCenter: parent.verticalCenter
                            x: Theme.px(12)
                            style: "mono"
                            color: Theme.on
                            text: "journalctl -u hyprseatd -f"
                        }
                    }
                    Btn {
                        Layout.leftMargin: -Theme.px(8)
                        size: "sm"
                        kind: "ghost"
                        icon: "terminal"
                        text: T.tr("Open in a terminal")
                        onClicked: Quickshell.execDetached(["sh", "-c", "if command -v xdg-terminal-exec >/dev/null; then exec xdg-terminal-exec journalctl -u hyprseatd -f; else exec \"${TERMINAL:-foot}\" -e journalctl -u hyprseatd -f; fi"])
                    }
                }
            }
        }
    }
}
