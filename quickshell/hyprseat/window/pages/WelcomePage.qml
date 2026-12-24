pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.services
import qs.components

// The first time an admin opens Hyprseat: what is there (and the exact command when something
// that matters is not), the look and what is added to Hyprland, who may use the seats, and the
// three things a seat needs, with what there is now. "Skip, I'll do it later" works at every
// step; either way it does not come back (app.json: onboarded).
Item {
    id: page

    property int step: 0
    property var accounts: []
    readonly property var users: Service.policy.users || []
    // the accounts a person could sit with: not yours, not the login screen's
    readonly property var people: accounts.filter(a => a.name !== Service.me && a.name !== Service.policy.greeter)
    readonly property bool blocked: step === 0 && !Service.up

    function fetchAccounts(): void {
        Service.ask("accounts", null, r => page.accounts = r.ok ? r.accounts || [] : []);
    }
    function done(then: string): void {
        Prefs.set("onboarded", true);
        // this page goes away with the first line: Nav does the rest
        Nav.open("seats", "");
        if (then === "new-seat")
            Nav.open("new-seat", "");
    }
    function copy(text: string): void {
        Quickshell.clipboardText = text;
        Notify.show(T.tr("Command copied"));
    }

    Component.onCompleted: {
        Doctor.run();
        fetchAccounts();
    }

    focus: true
    Keys.onReturnPressed: if (page.step < 3 && !page.blocked)
        page.step++

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // ---- header: where we are, and the way out ----
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Theme.px(20)
            Layout.leftMargin: Theme.px(28)
            Layout.rightMargin: Theme.px(28)
            spacing: Theme.px(12)

            RowLayout {
                Layout.preferredWidth: Theme.px(220)
                Layout.fillWidth: false
                spacing: Theme.px(12)
                Logo {
                    side: 26
                }
                Txt {
                    style: "t3"
                    text: "Hyprseat"
                }
            }
            Item {
                Layout.fillWidth: true
            }
            Row {
                spacing: Theme.px(8)
                Accessible.role: Accessible.List
                Accessible.name: T.tr("Steps")

                Repeater {
                    model: [T.tr("Checks"), T.tr("Appearance"), T.tr("People"), T.tr("Ready")]

                    delegate: Rectangle {
                        required property string modelData
                        required property int index

                        width: Theme.px(index === page.step ? 28 : 8)
                        height: Theme.px(8)
                        radius: height / 2
                        color: index <= page.step ? Theme.p : Theme.c3
                        Accessible.role: Accessible.ListItem
                        Accessible.name: modelData + (index === page.step ? ", " + T.tr("current step") : "")

                        Behavior on width {
                            NumberAnimation {
                                duration: Theme.d2
                                easing.type: Easing.BezierSpline
                                easing.bezierCurve: Theme.spring
                            }
                        }
                    }
                }
            }
            Item {
                Layout.fillWidth: true
            }
            Item {
                Layout.preferredWidth: Theme.px(220)
                implicitHeight: skip.implicitHeight

                Btn {
                    id: skip

                    anchors.right: parent.right
                    kind: "ghost"
                    size: "sm"
                    text: T.tr("Skip, I’ll do it later")
                    onClicked: page.done("")
                }
            }
        }

        // ---- the step ----
        Flickable {
            id: flick

            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: width
            contentHeight: body.implicitHeight + Theme.px(24)
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            ColumnLayout {
                id: body

                x: (flick.width - width) / 2
                y: Theme.px(12)
                width: Math.min(flick.width - Theme.px(56), Theme.px(760))
                spacing: Theme.px(20)

                // 1 · checks
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: page.step === 0
                    spacing: Theme.px(22)

                    Heading {
                        title: T.tr("More people, one computer")
                        text: T.tr("Each seat has its own screen, its own keyboard and its own desktop, and runs on this computer together with yours. First I check that everything is there.")
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: checkCol.implicitHeight + Theme.px(16)
                        radius: Theme.px(24)
                        color: Theme.c1

                        ColumnLayout {
                            id: checkCol

                            // what is worth seeing here: the ones that matter for a first seat, and any
                            // other that is not right; the service first, not running when it does not
                            // answer (the rest is checked without it)
                            readonly property var rows: {
                                const main = ["service", "admin", "greeter", "compositor", "outputs", "free-input"];
                                const rest = Doctor.checks.filter(c => c.id !== "service" && (main.includes(c.id) || c.status !== "ok"));
                                const service = Service.up ? Doctor.checks.filter(c => c.id === "service") : [{ id: "service", status: "fail" }];
                                return service.concat(rest).sort((a, b) => {
                                    const i = x => main.includes(x.id) ? main.indexOf(x.id) : 50;
                                    return i(a) - i(b);
                                });
                            }

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(8)
                            spacing: Theme.px(2)

                            RowLayout {
                                Layout.margins: Theme.px(12)
                                visible: Doctor.running && !Doctor.at
                                spacing: Theme.px(12)
                                Spinner {}
                                Txt {
                                    color: Theme.onv
                                    text: T.tr("Checking…")
                                }
                            }
                            Repeater {
                                model: checkCol.rows

                                delegate: Check1 {
                                    Layout.fillWidth: true
                                }
                            }
                        }
                    }
                }

                // 2 · appearance
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: page.step === 1
                    spacing: Theme.px(18)

                    Heading {
                        title: T.tr("It fits your desktop")
                        text: T.tr("Everything can be changed later, in Settings.")
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: lookRow.implicitHeight + Theme.px(32)
                        radius: Theme.px(24)
                        color: Theme.c1

                        RowLayout {
                            id: lookRow

                            readonly property bool own: Theme.source.id === "hyprseat"

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.leftMargin: Theme.px(18)
                            anchors.rightMargin: Theme.px(18)
                            spacing: Theme.px(16)

                            Row {
                                spacing: Theme.px(4)
                                Repeater {
                                    model: ["p", "pc", "c3", "ter", "bg"].map(k => Theme[k])

                                    delegate: Rectangle {
                                        required property color modelData

                                        width: Theme.px(22)
                                        height: width
                                        radius: width / 2
                                        color: modelData
                                        border.width: 1
                                        border.color: Theme.alpha(Theme.on, 0.2)
                                    }
                                }
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Theme.px(2)
                                Txt {
                                    Layout.fillWidth: true
                                    font.weight: Font.Medium
                                    text: lookRow.own ? T.tr("Hyprseat’s colours") : T.f("Colours of {source}", { source: Theme.source.name })
                                }
                                Txt {
                                    Layout.fillWidth: true
                                    style: "sub"
                                    wrapMode: Text.Wrap
                                    textFormat: Text.RichText
                                    text: lookRow.own ? T.tr("No colours of your desktop found: these are Hyprseat’s own.") : T.f("Found in {where}. They change with the wallpaper.", { where: "<span style=\"font-family:'" + Theme.mono + "'\">" + Theme.source.where + "</span>" })
                                }
                            }
                            Btn {
                                kind: "out"
                                size: "sm"
                                visible: !lookRow.own || Prefs.colours !== "auto"
                                text: Prefs.colours === "hyprseat" ? T.tr("Use the ones found") : T.tr("Use Hyprseat’s")
                                onClicked: Prefs.set("colours", Prefs.colours === "hyprseat" ? "auto" : "hyprseat")
                            }
                        }
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: pieceCol.implicitHeight + Theme.px(16)
                        radius: Theme.px(24)
                        color: Theme.c1

                        ColumnLayout {
                            id: pieceCol

                            readonly property var keys: Pieces.keys.map(k => Pieces.caps(k.combo).join(" + "))
                            readonly property bool keysFree: Pieces.keys.every(k => Pieces.free(k.combo))

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(8)
                            spacing: Theme.px(2)

                            Txt {
                                Layout.margins: Theme.px(12)
                                Layout.bottomMargin: Theme.px(4)
                                style: "lbl"
                                text: T.tr("Added to Hyprland, without touching your files")
                            }
                            PieceRow {
                                icon: "select_window"
                                label: T.tr("Floating, centred window")
                                hint: T.tr("It does not go into the tiling")
                                on: Prefs.pieceWindow
                                onFlip: v => Prefs.set("piece_window", v)
                            }
                            PieceRow {
                                icon: "blur_on"
                                label: T.tr("Blur behind the panel")
                                hint: Theme.caelestiaThere ? T.tr("As Caelestia’s panels") : T.tr("As your bar’s panels")
                                on: Prefs.pieceBlur
                                onFlip: v => Prefs.set("piece_blur", v)
                            }
                            PieceRow {
                                icon: "keyboard"
                                label: T.list(pieceCol.keys)
                                hint: pieceCol.keysFree ? T.tr("Panel and window. You do not use them already: checked") : T.tr("Panel and window. One is taken already: change it in Settings")
                                on: Prefs.pieceKeys
                                onFlip: v => Prefs.set("piece_keys", v)
                            }
                            PieceRow {
                                icon: "play_circle"
                                label: T.tr("Icon and panel at sign-in")
                                hint: Pieces.autostart === null ? T.tr("They start with your session (the unit hyprseat-panel.service is not installed)") : T.tr("They start with your session")
                                on: Pieces.autostart === true
                                enabled: Pieces.autostart !== null
                                onFlip: v => Pieces.setAutostart(v)
                            }
                        }
                    }
                }

                // 3 · people
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: page.step === 2
                    spacing: Theme.px(18)

                    Heading {
                        title: T.tr("Who will use the seats?")
                        text: T.tr("Only the accounts you choose here can sign in. Each one sees their own desktop and cannot touch yours.")
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: accCol.implicitHeight + Theme.px(16)
                        radius: Theme.px(24)
                        color: Theme.c1

                        ColumnLayout {
                            id: accCol

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(8)
                            spacing: Theme.px(2)

                            Txt {
                                Layout.margins: Theme.px(12)
                                Layout.bottomMargin: Theme.px(4)
                                style: "lbl"
                                text: T.tr("Accounts of this computer")
                            }
                            Txt {
                                Layout.margins: Theme.px(12)
                                visible: page.people.length === 0
                                style: "sub"
                                text: T.tr("No other account yet.")
                            }
                            Repeater {
                                model: page.people

                                delegate: Check {
                                    id: acc

                                    required property var modelData
                                    readonly property bool on: page.users.includes(modelData.name)

                                    Layout.fillWidth: true
                                    checked: on
                                    label: modelData.name
                                    hint: modelData.last_login ? T.f("Last sign-in: {when}", { when: Model.ago(modelData.last_login) }) : T.tr("Never signed in on this computer")
                                    onToggled: Service.act("policy-edit", { add: !acc.on, role: "user", name: acc.modelData.name })

                                    Avatar {
                                        user: acc.modelData.name
                                        name: acc.modelData.full_name || ""
                                        colour: Model.personColour(acc.modelData.name)
                                    }
                                }
                            }
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(6)

                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            wrapMode: Text.Wrap
                            text: T.tr("Someone missing? Hyprseat does not make accounts: this is how, then Check again.")
                        }
                        CommandRow {
                            command: "sudo useradd -m " + T.tr("name") + " && sudo passwd " + T.tr("name")
                            onAgain: page.fetchAccounts()
                        }
                    }
                }

                // 4 · ready
                ColumnLayout {
                    id: ready

                    Layout.fillWidth: true
                    visible: page.step === 3
                    spacing: Theme.px(18)

                    readonly property var free: Service.outputs.filter(o => o.connected && !o.seat && !o.enabled)
                    readonly property var lendable: Service.outputs.filter(o => o.connected && !o.seat && o.enabled && Model.outputKind(o) !== "laptop")
                    readonly property var input: Service.devices.filter(d => (d.present || Model.off(d)) && d.selectable && !d.hub && !d.seat && !(d.shared || []).length && d.removable !== "fixed" && ["keyboard", "pointer"].includes(Model.kind(d)))

                    Heading {
                        title: T.tr("Ready")
                        text: T.tr("A seat needs three things. Here is what there is now:")
                    }

                    GridLayout {
                        Layout.fillWidth: true
                        columns: 3
                        columnSpacing: Theme.px(12)

                        Need {
                            icon: "desktop_windows"
                            title: T.tr("A screen")
                            ok: ready.free.length + ready.lendable.length > 0
                            tag: ready.free.length ? T.n("{n} free", "{n} free", ready.free.length) : ready.lendable.length ? T.n("{n} to lend", "{n} to lend", ready.lendable.length) : T.tr("To plug in")
                            text: {
                                const r = ready;
                                if (r.free.length)
                                    return T.n("{screens} is free: you take it while making the seat.", "{screens} are free: you take one while making the seat.", r.free.length).replace("{screens}", T.list(r.free.map(o => Model.outputName(o))));
                                if (r.lendable.length)
                                    return T.n("{screens} is yours now: you lend it while making the seat.", "{screens} are yours now: you lend one while making the seat.", r.lendable.length).replace("{screens}", T.list(r.lendable.map(o => Model.outputName(o))));
                                return T.tr("Plug in one more screen: your desktop keeps the laptop’s.");
                            }
                        }
                        Need {
                            icon: "keyboard"
                            title: T.tr("Keyboard or mouse")
                            ok: ready.input.length > 0
                            tag: ok ? T.n("{n} free", "{n} free", ready.input.length) : T.tr("To plug in")
                            text: {
                                const devices = T.list(ready.input.map(d => Model.nameNow(d)));
                                if (ready.input.some(d => !d.present))
                                    return T.f("{devices}: you press or move them while making the seat, or choose them from a list.", { devices: devices });
                                return ok ? T.f("{devices}: you press or move them while making the seat.", { devices: devices }) : T.tr("Plug in a USB one. While making the seat press a key and Hyprseat recognises it.");
                            }
                        }
                        Need {
                            icon: "group"
                            title: T.tr("A person")
                            ok: page.users.length > 0
                            tag: ok ? T.n("{n} ready", "{n} ready", page.users.length) : T.tr("Nobody")
                            text: ok ? T.f("{people}, with their account.", { people: T.list(page.users) }) : T.tr("Nobody chosen: go back and choose at least one account. Without one, nobody can sign in at the login screen either.")
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: Theme.px(4)
                        spacing: Theme.px(12)

                        Btn {
                            kind: "fill"
                            size: "lg"
                            icon: "add"
                            text: T.tr("Make the first seat")
                            onClicked: page.done("new-seat")
                        }
                        Btn {
                            kind: "out"
                            size: "lg"
                            text: T.tr("Open Hyprseat")
                            onClicked: page.done("")
                        }
                        Item {
                            Layout.fillWidth: true
                        }
                        Btn {
                            kind: "ghost"
                            icon: "menu_book"
                            text: T.tr("How it works, in 5 minutes")
                            onClicked: Qt.openUrlExternally(Links.guide)
                        }
                    }
                }
            }
        }

        // ---- back, next ----
        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Theme.px(28)
            Layout.topMargin: Theme.px(18)
            Layout.bottomMargin: Theme.px(24)
            spacing: Theme.px(10)

            Btn {
                visible: page.step > 0
                kind: "ghost"
                icon: "arrow_back"
                text: T.tr("Back")
                onClicked: page.step--
            }
            Txt {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignRight
                style: "sub"
                text: page.blocked ? T.tr("Start the service, then Check again") : ""
            }
            Btn {
                visible: page.step < 3
                kind: "fill"
                enabled: !page.blocked
                text: T.tr("Next")
                trailing: "arrow_forward"
                onClicked: page.step++
            }
        }
    }

    // a step's title and what it is about
    component Heading: ColumnLayout {
        id: hd

        property string title
        property string text

        Layout.fillWidth: true
        spacing: Theme.px(8)

        Txt {
            Layout.fillWidth: true
            style: "t1"
            size: 34
            wrapMode: Text.Wrap
            text: hd.title
            Accessible.role: Accessible.Heading
        }
        Txt {
            Layout.fillWidth: true
            Layout.maximumWidth: Theme.px(660)
            size: 15.5
            color: Theme.onv
            wrapMode: Text.Wrap
            text: hd.text
        }
    }

    // a command to copy, and Check again
    component CommandRow: RowLayout {
        id: cmd

        property string command
        signal again

        Layout.fillWidth: true
        spacing: Theme.px(8)

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: cmdText.implicitHeight + Theme.px(18)
            radius: Theme.px(10)
            color: Theme.bg

            Txt {
                id: cmdText

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                anchors.leftMargin: Theme.px(12)
                anchors.rightMargin: Theme.px(12)
                style: "mono"
                color: Theme.on
                wrapMode: Text.WrapAnywhere
                text: cmd.command
            }
        }
        Btn {
            kind: "tonal"
            size: "sm"
            icon: "content_copy"
            text: T.tr("Copy")
            onClicked: page.copy(cmd.command)
        }
        Btn {
            kind: "out"
            size: "sm"
            icon: "refresh"
            text: T.tr("Check again")
            onClicked: cmd.again()
        }
    }

    // one of the checks: ok, to know, or to fix (with the command, when there is one)
    component Check1: RowLayout {
        id: ck

        required property var modelData
        readonly property var c: modelData
        readonly property bool ok: c.status === "ok"
        // (one that says why it does not answer is running)
        readonly property string fix: c.id === "service" && !ok && !Service.why ? "sudo systemctl enable --now hyprseatd" : ""

        Layout.margins: Theme.px(9)
        Layout.leftMargin: Theme.px(12)
        Layout.rightMargin: Theme.px(12)
        spacing: Theme.px(12)

        Icon {
            Layout.alignment: Qt.AlignTop
            name: ck.ok ? "check_circle" : ck.c.status === "warn" ? "info" : "cancel"
            fill: true
            size: 22
            color: ck.ok ? Theme.ok : ck.c.status === "warn" ? Theme.warn : Theme.err
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.px(4)

            Txt {
                Layout.fillWidth: true
                font.weight: Font.Medium
                wrapMode: Text.Wrap
                text: {
                    const c = ck.c;
                    switch (c.id) {
                    case "service":
                        return ck.ok ? T.tr("The service answers") : Service.why ? T.tr("Hyprseat’s service does not answer") : T.tr("The hyprseatd service is not running");
                    case "admin":
                        return ck.ok ? T.tr("You are an admin") : T.tr("You are not an admin");
                    case "greeter":
                        return ck.ok ? T.tr("Login screen for the seats") : T.tr("No login screen for the seats");
                    case "compositor":
                        return ck.ok ? T.tr("Hyprland for the seats") : T.tr("Hyprland for the seats does not start");
                    case "outputs":
                        return T.n("{n} screen connected", "{n} screens connected", Service.outputs.filter(o => o.connected).length);
                    case "free-input":
                        return ck.ok ? T.tr("A spare keyboard or mouse") : T.tr("No spare keyboard or mouse");
                    }
                    return Doctor.label(c);
                }
            }
            Txt {
                Layout.fillWidth: true
                visible: text !== ""
                style: "sub"
                wrapMode: Text.Wrap
                text: {
                    const c = ck.c;
                    if (c.id === "service" && !ck.ok)
                        return Service.why || T.tr("Without the service no seat starts. It is turned on once, then it starts by itself at boot.");
                    if (c.id === "free-input" && !ck.ok)
                        return T.tr("Each seat needs at least one. Plug them in when you like: it is not needed to go on.");
                    if (c.id === "outputs" && !ck.ok)
                        return T.tr("A seat needs a screen more than your desktop keeps: plug one in, or lend one of yours.");
                    if (c.id === "admin" && !ck.ok)
                        return T.tr("Only an admin makes seats. An admin adds you in People.");
                    return ck.ok ? "" : Doctor.advice(c).text;
                }
            }
            CommandRow {
                visible: ck.fix !== ""
                Layout.topMargin: Theme.px(4)
                command: ck.fix
                onAgain: {
                    Service.retry();
                    Doctor.run();
                }
            }
        }
        Txt {
            Layout.alignment: Qt.AlignTop
            Layout.topMargin: Theme.px(2)
            Layout.maximumWidth: Theme.px(260)
            visible: ck.ok
            style: "mono"
            color: Theme.onv
            elide: Text.ElideRight
            text: {
                const c = ck.c;
                const v = Doctor.versions;
                if (c.id === "service")
                    return "hyprseatd " + (Service.hello.daemon || "");
                if (c.id === "admin")
                    return Service.me;
                if (c.id === "compositor" && v.hyprland && typeof v.hyprland === "object")
                    return v.hyprland.patches ? T.n("{v} + {n} patch", "{v} + {n} patches", v.hyprland.patches).replace("{v}", v.hyprland.release) : v.hyprland.release;
                if (c.id === "outputs")
                    return Service.outputs.filter(o => o.connected).map(o => o.name).join(", ");
                if (c.id === "free-input")
                    return Doctor.shown(c);
                return c.detail || "";
            }
        }
    }

    // one of the pieces added to Hyprland
    component PieceRow: RowLayout {
        id: pr

        property string icon
        property string label
        property string hint
        property bool on
        signal flip(bool v)

        Layout.fillWidth: true
        Layout.margins: Theme.px(9)
        Layout.leftMargin: Theme.px(12)
        Layout.rightMargin: Theme.px(12)
        spacing: Theme.px(14)

        Icon {
            name: pr.icon
            color: Theme.onv
        }
        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.px(2)
            Txt {
                Layout.fillWidth: true
                font.weight: Font.Medium
                text: pr.label
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                wrapMode: Text.Wrap
                text: pr.hint
            }
        }
        Toggle {
            label: pr.label
            checked: pr.on
            enabled: pr.enabled
            onToggled: v => pr.flip(v)
        }
    }

    // one of the three things a seat needs
    component Need: Rectangle {
        id: nd

        property string icon
        property string title
        property string text
        property string tag
        property bool ok

        Layout.fillWidth: true
        Layout.preferredWidth: 1
        Layout.fillHeight: true
        implicitHeight: ndCol.implicitHeight + Theme.px(36)
        radius: Theme.px(24)
        color: Theme.c1
        border.width: nd.ok ? 0 : Theme.px(1.5)
        border.color: Theme.alpha(Theme.warn, 0.6)

        ColumnLayout {
            id: ndCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(18)
            spacing: Theme.px(10)

            RowLayout {
                Layout.fillWidth: true
                Icon {
                    name: nd.icon
                    size: 26
                    color: Theme.p
                }
                Item {
                    Layout.fillWidth: true
                }
                Tag {
                    kind: nd.ok ? "ok" : "warn"
                    icon: nd.ok ? "check" : "info"
                    text: nd.tag
                }
            }
            Txt {
                Layout.fillWidth: true
                style: "t3"
                text: nd.title
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                size: 13
                wrapMode: Text.Wrap
                text: nd.text
            }
        }
    }
}
