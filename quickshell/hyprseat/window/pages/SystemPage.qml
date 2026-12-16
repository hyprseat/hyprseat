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
        const ok = c.status === "ok";
        const users = (c.detail || "").split(",").map(x => x.trim()).filter(x => x);
        switch (c.id) {
        case "service":
            return ok ? T.tr("The service answers") : T.tr("The service does not answer");
        case "provider":
            return ok ? T.tr("This session lends its screens") : T.tr("This session does not lend its screens");
        case "policy":
            return ok ? T.tr("Rules read") : T.tr("The rules cannot be read");
        case "admin":
            return ok ? T.f("{name} is an admin", { name: c.detail }) : T.f("{name} is not an admin", { name: c.detail });
        case "seat-users":
            return ok ? T.n("{n} seat user", "{n} seat users", users.length) : users.length ? T.tr("Seat users that do not exist") : T.tr("No seat user");
        case "greeter":
            return ok ? T.tr("Login screen account") : T.tr("No account for the login screen");
        case "login-screen":
            return ok ? T.tr("Login screen") : T.tr("The login screen is missing");
        case "pam":
            return ok ? T.tr("PAM sign-ins") : T.tr("PAM sign-ins are missing");
        case "compositor":
            return ok ? T.tr("The seats’ compositor") : T.tr("The seats’ compositor is missing");
        case "outputs":
            return ok ? T.tr("Screens connected") : T.tr("No screen for one more seat");
        case "free-input":
            return ok ? T.tr("Keyboards and mice free") : T.tr("No free keyboard or mouse");
        }
        return c.id;
    }
    // what an ok check shows on the right
    function shown(c: var): string {
        if (c.id === "admin")
            return "";
        if (c.id === "outputs") {
            const m = /(\d+)\s*\/\s*(\d+)/.exec(c.detail || "");
            if (m)
                return T.f("{n} of {all} outputs", { n: m[1], all: m[2] });
        }
        if (c.id === "free-input")
            return T.list((c.detail || "").split(/,\s*(?=\d)/).map(x => {
                const n = /\((.*)\)$/.exec(x.trim());
                return n ? n[1] : x.trim();
            }));
        return c.detail || "";
    }
    // what to do about one that is not right, and where to go
    function advice(c: var): var {
        switch (c.id) {
        case "free-input":
            return { text: T.tr("For another seat plug in a USB keyboard and mouse, or move them from a seat that does not use them."), go: T.tr("Go to the devices"), page: "devices" };
        case "outputs":
            return { text: T.tr("A seat needs a screen more than your desktop keeps: plug one in, or lend one of yours."), go: T.tr("Go to the screens"), page: "screens" };
        case "provider":
            return { text: T.tr("Add exec-once = hyprseat provide to your Hyprland configuration and sign in again: seats can then use your screens."), go: "", page: "" };
        case "greeter":
            return { text: T.tr("Without it, seats start only with a person chosen. Installing Hyprseat again makes it."), go: "", page: "" };
        case "login-screen":
            return { text: T.f("Without it, seats start only with a person chosen. {detail}", { detail: c.detail || "" }), go: T.tr("Settings"), page: "settings" };
        case "pam":
            return { text: T.f("Missing: {what}. Installing Hyprseat again puts them back.", { what: c.detail || "" }), go: "", page: "" };
        case "service":
            return { text: c.detail || T.tr("Start it with: systemctl start hyprseatd"), go: "", page: "" };
        }
        return { text: c.detail || "", go: "", page: "" };
    }
    function version(v: var): string {
        if (!v)
            return "—";
        if (typeof v === "string")
            return v;
        return v.patches ? T.n("{v} + {n} patch", "{v} + {n} patches", v.patches).replace("{v}", v.release) : v.release || "—";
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

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.px(14)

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
                        text: T.tr("Brings back to the main seat the screens and devices no seat holds any more. The seats that are on stay as they are.")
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
