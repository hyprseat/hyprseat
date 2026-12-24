pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The settings: the look (where the colours come from, motion, size, language), the panel,
// what Hyprseat adds to Hyprland, and, for admins, what holds for the whole computer.
Page {
    id: page

    readonly property bool admin: Service.admin
    property bool showCode: false

    function langName(code: string): string {
        const l = T.languages.find(x => x[0] === code);
        return l ? l[1] : code;
    }
    function askLanguage(): void {
        Nav.ask("pick", {
            title: T.tr("Language"),
            sub: T.tr("Hyprseat and its screens on the seats"),
            icon: "translate",
            options: [{ value: "", label: T.f("As the system ({language})", { language: page.langName(T.system) }), icon: "computer" }].concat(T.languages.map(l => ({ value: l[0], label: l[1], icon: "translate" }))),
            value: Prefs.language,
            action: T.tr("Use it"),
            run: v => Prefs.set("language", v || null)
        });
    }
    function setting(key: string, on: bool): void {
        const a = {};
        a[key] = on;
        Service.act("settings", a);
    }

    title: T.tr("Settings")
    summary: T.tr("They hold for your account. Those marked with the shield hold for the whole computer and an admin changes them.")

    // ---- the look ----
    Section {
        title: T.tr("Appearance")

        Line {
            label: T.tr("Colours")
            hint: Prefs.colours === "auto" ? T.tr("The first source found; they change when you change wallpaper") : T.tr("The one you pick below, as long as it is there")

            Seg {
                Layout.preferredWidth: Theme.px(280)
                label: T.tr("Colours")
                value: Prefs.colours === "auto" ? "auto" : "mine"
                options: [
                    { value: "auto", label: T.tr("Automatic") },
                    { value: "mine", label: T.tr("Picked by me") }
                ]
                onPicked: v => Prefs.set("colours", v === "auto" ? "auto" : Theme.source.id)
            }
        }

        // the sources, in the order they are tried
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: srcCol.implicitHeight + Theme.px(12)
            radius: Theme.px(18)
            color: Theme.c2

            ColumnLayout {
                id: srcCol

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(6)
                spacing: 0

                Repeater {
                    model: Theme.sources

                    delegate: Rectangle {
                        id: src

                        required property var modelData
                        required property int index
                        readonly property bool found: modelData.roles !== null
                        readonly property bool used: Theme.source.id === modelData.id
                        readonly property bool pickable: Prefs.colours !== "auto" && found && !used

                        Layout.fillWidth: true
                        implicitHeight: Theme.px(52)
                        radius: Theme.px(14)
                        color: used ? Theme.c3 : srcHover.hovered && pickable ? Theme.alpha(Theme.on, 0.04) : "transparent"
                        activeFocusOnTab: pickable
                        Accessible.role: Accessible.Button
                        Accessible.name: modelData.name
                        Accessible.checked: used
                        Keys.onSpacePressed: if (pickable)
                            Prefs.set("colours", modelData.id)

                        HoverHandler {
                            id: srcHover
                        }
                        TapHandler {
                            enabled: src.pickable
                            onTapped: Prefs.set("colours", src.modelData.id)
                        }

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: Theme.px(10)
                            anchors.rightMargin: Theme.px(10)
                            spacing: Theme.px(12)

                            Rectangle {
                                implicitWidth: Theme.px(24)
                                implicitHeight: Theme.px(24)
                                radius: Theme.px(8)
                                color: src.used ? Theme.p : "transparent"

                                Txt {
                                    anchors.centerIn: parent
                                    size: 12
                                    font.weight: Font.DemiBold
                                    color: src.used ? Theme.onp : Theme.onv
                                    text: src.index + 1
                                }
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0
                                opacity: src.found ? 1 : 0.55
                                Txt {
                                    Layout.fillWidth: true
                                    font.weight: Font.Medium
                                    text: src.modelData.name
                                }
                                Txt {
                                    Layout.fillWidth: true
                                    style: "mono"
                                    color: Theme.onv
                                    elide: Text.ElideMiddle
                                    text: src.modelData.where
                                }
                            }
                            Row {
                                spacing: Theme.px(3)
                                visible: src.found

                                Repeater {
                                    model: src.found ? ["p", "pc", "c3", "ter", "bg"].map(k => src.modelData.roles[k]).filter(c => c) : []

                                    delegate: Rectangle {
                                        required property var modelData

                                        width: Theme.px(14)
                                        height: width
                                        radius: width / 2
                                        color: modelData
                                        border.width: 1
                                        border.color: Theme.alpha(Theme.on, 0.15)
                                    }
                                }
                            }
                            Item {
                                Layout.preferredWidth: Theme.px(page.narrow ? 92 : 116)
                                implicitHeight: srcTag.implicitHeight

                                Tag {
                                    id: srcTag

                                    anchors.right: parent.right
                                    kind: src.used ? "ok" : ""
                                    text: src.used ? T.tr("In use") : src.found ? T.tr("Available") : T.tr("Not found")
                                    opacity: src.found ? 1 : 0.7
                                }
                            }
                        }
                    }
                }
            }
        }

        Sep {
            Layout.fillWidth: true
        }

        Line {
            label: T.tr("Animations")
            hint: T.tr("If the system asks for less motion, they stop anyway")

            Seg {
                Layout.preferredWidth: Theme.px(280)
                label: T.tr("Animations")
                value: Prefs.motion
                options: [
                    { value: "rich", label: T.tr("Rich") },
                    { value: "calm", label: T.tr("Measured") }
                ]
                onPicked: v => Prefs.set("motion", v)
            }
        }
        Line {
            label: T.tr("Size")
            hint: T.tr("Text and controls, in the window and in the panel")

            Seg {
                Layout.preferredWidth: Theme.px(300)
                label: T.tr("Size")
                value: Prefs.size < 100 ? "s" : Prefs.size > 100 ? "l" : "m"
                options: [
                    { value: "s", label: T.tr("Small") },
                    { value: "m", label: T.tr("Normal") },
                    { value: "l", label: T.tr("Large") }
                ]
                onPicked: v => Prefs.set("size", { s: 90, m: 100, l: 115 }[v])
            }
        }
        Line {
            label: T.tr("Language")
            hint: T.tr("Hyprseat and its screens on the seats")

            Rectangle {
                Layout.preferredWidth: Theme.px(300)
                implicitHeight: Theme.px(44)
                radius: Theme.px(12)
                color: "transparent"
                border.width: langFocus.activeFocus ? 2 : 1
                border.color: langFocus.activeFocus ? Theme.p : Theme.olv

                Item {
                    id: langFocus

                    anchors.fill: parent
                    activeFocusOnTab: true
                    Accessible.role: Accessible.ComboBox
                    Accessible.name: T.tr("Language")
                    Keys.onSpacePressed: page.askLanguage()
                    Keys.onReturnPressed: page.askLanguage()
                }
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: Theme.px(16)
                    anchors.rightMargin: Theme.px(12)
                    Txt {
                        Layout.fillWidth: true
                        text: Prefs.language ? page.langName(Prefs.language) : T.f("As the system ({language})", { language: page.langName(T.system) })
                    }
                    Icon {
                        name: "expand_more"
                        color: Theme.onv
                    }
                }
                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: page.askLanguage()
                }
            }
        }
    }

    // ---- the panel ----
    Section {
        title: T.tr("Panel")

        Line {
            label: T.tr("Where it opens")
            hint: Prefs.panelWhere === "icon" ? T.tr("By the icon: on the side where your bar is") : T.tr("In the corner the pointer is nearest to")

            Seg {
                Layout.preferredWidth: Theme.px(320)
                label: T.tr("Where the panel opens")
                value: Prefs.panelWhere
                options: [
                    { value: "icon", label: T.tr("By the icon") },
                    { value: "corner", label: T.tr("In a corner") }
                ]
                onPicked: v => Prefs.set("panel_where", v)
            }
        }
        Line {
            visible: Theme.caelestiaThere
            label: T.tr("Attached to Caelestia’s bar")
            hint: T.tr("It comes out of the bar in its colours, as Caelestia’s panels do")

            Toggle {
                label: T.tr("Attached to Caelestia’s bar")
                checked: Prefs.panelAttached
                onToggled: on => Prefs.set("panel_attached", on)
            }
        }
        Line {
            label: T.tr("Volume and audio output")
            hint: T.tr("In the panel, at a seat")

            Toggle {
                label: T.tr("Volume and audio output")
                checked: Prefs.panelVolume
                onToggled: on => Prefs.set("panel_volume", on)
            }
        }
        Line {
            label: T.tr("The seat’s devices")
            hint: T.tr("Keyboard, mouse and controllers that are yours now")

            Toggle {
                label: T.tr("The seat’s devices")
                checked: Prefs.panelDevices
                onToggled: on => Prefs.set("panel_devices", on)
            }
        }
    }

    // ---- what Hyprseat adds to Hyprland ----
    Section {
        title: ""

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.px(12)

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.px(4)
                Txt {
                    style: "t2"
                    text: T.tr("Integration with Hyprland")
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    size: 13
                    wrapMode: Text.Wrap
                    textFormat: Text.RichText
                    text: T.f("Hyprseat adds these pieces at every start with {cmd}, without touching your files. Turn one off and it goes away at once.", { cmd: "<span style=\"font-family:'" + Theme.mono + "'; color:" + Theme.on + "\">" + (Pieces.lua ? "hyprctl eval" : "hyprctl keyword") + "</span>" })
                }
            }
            Btn {
                Layout.alignment: Qt.AlignTop
                kind: "out"
                size: "sm"
                icon: "code"
                text: page.showCode ? T.tr("Hide the commands") : T.tr("Show the commands")
                onClicked: page.showCode = !page.showCode
            }
        }

        Piece {
            which: "window"
            icon: "select_window"
            label: T.tr("Floating, centred window")
            hint: T.tr("It opens over the others, not in the tiling")
            on: Prefs.pieceWindow
            onFlip: v => Prefs.set("piece_window", v)
        }
        Piece {
            which: "blur"
            icon: "blur_on"
            label: T.tr("Blur behind the panel")
            hint: T.tr("As your bar’s panels")
            on: Prefs.pieceBlur
            onFlip: v => Prefs.set("piece_blur", v)
        }
        Piece {
            which: "keys"
            icon: "keyboard"
            label: T.tr("Shortcuts")
            hint: T.tr("Only combinations you do not use already: one that is taken is left out")
            on: Prefs.pieceKeys
            onFlip: v => Prefs.set("piece_keys", v)

            Repeater {
                model: Pieces.keys

                delegate: RowLayout {
                    id: keyRow

                    required property var modelData
                    readonly property bool free: Pieces.free(modelData.combo)

                    Layout.fillWidth: true
                    Layout.leftMargin: Theme.px(52)
                    spacing: Theme.px(10)
                    opacity: Prefs.pieceKeys ? 1 : 0.5

                    Txt {
                        Layout.fillWidth: true
                        size: 13.5
                        text: keyRow.modelData.id === "panel" ? T.tr("Open the panel") : T.tr("Open Hyprseat")
                    }
                    Row {
                        spacing: Theme.px(4)
                        Repeater {
                            model: Pieces.caps(keyRow.modelData.combo)

                            delegate: Kbd {
                                required property string modelData

                                text: modelData
                            }
                        }
                    }
                    Tag {
                        Layout.preferredWidth: Theme.px(112)
                        kind: keyRow.free ? "ok" : "warn"
                        icon: keyRow.free ? "check" : "warning"
                        text: keyRow.free ? T.tr("Not taken") : T.tr("Taken")
                    }
                    Btn {
                        kind: "ghost"
                        size: "sm"
                        text: T.tr("Change")
                        onClicked: Nav.ask("keys", { pref: keyRow.modelData.pref })
                    }
                }
            }
        }
        Piece {
            which: "autostart"
            icon: "play_circle"
            label: T.tr("Icon and panel at sign-in")
            hint: Pieces.autostart === null ? T.tr("They start with your session (the unit hyprseat-panel.service is not installed)") : T.tr("They start with your session")
            on: Pieces.autostart === true
            enabled: Pieces.autostart !== null
            onFlip: v => Pieces.setAutostart(v)
        }

        Txt {
            Layout.fillWidth: true
            style: "sub"
            wrapMode: Text.Wrap
            textFormat: Text.RichText
            text: Pieces.lua ? T.f("Your configuration is in Lua: Hyprseat knows it. With {conf} it uses {keyword}. Each case is explained in the guide.", { conf: "<span style=\"font-family:'" + Theme.mono + "'\">hyprland.conf</span>", keyword: "<span style=\"font-family:'" + Theme.mono + "'\">hyprctl keyword</span>" }) : T.f("Your configuration is hyprland.conf: Hyprseat uses {keyword}. Each case is explained in the guide.", { keyword: "<span style=\"font-family:'" + Theme.mono + "'\">hyprctl keyword</span>" })
        }
    }

    // ---- for the whole computer ----
    Section {
        visible: page.admin
        title: T.tr("For the whole computer")
        icon: "shield_person"

        Line {
            label: T.tr("A screen with the name during the passages")
            hint: T.tr("On the seat, instead of black, while it starts or closes")

            Toggle {
                label: T.tr("A screen with the name during the passages")
                checked: Service.settings.transition !== false
                onToggled: on => page.setting("transition", on)
            }
        }
        Line {
            visible: Service.hello.login_screen !== undefined
            label: T.tr("The login screen lends the screens")
            hint: Service.hello.login_screen_problem ? Doctor.notSddm : T.tr("The seats start even before someone signs in on the main seat. A change holds once the computer restarts, or from the second sign-out")

            Toggle {
                label: T.tr("The login screen lends the screens")
                checked: !!Service.hello.login_screen
                onToggled: on => Service.loginScreen(on)
            }
        }
        Line {
            label: T.tr("Notices to the seats")
            hint: T.tr("For example when a drive can be unplugged")

            Toggle {
                label: T.tr("Notices to the seats")
                checked: Service.settings.notices !== false
                onToggled: on => page.setting("notices", on)
            }
        }
        Line {
            label: T.tr("Countdown when a seat is stopped")
            hint: T.tr("On its screens: the time left to save, and Sign out now")

            Toggle {
                label: T.tr("Countdown when a seat is stopped")
                checked: Service.settings.countdown !== false
                onToggled: on => page.setting("countdown", on)
            }
        }
        Line {
            label: T.tr("Terminal")
            hint: Service.terminals.length ? T.tr("Of Hyprseat's desktop, for whoever has no Hyprland configuration of their own (Super+Return)") : T.tr("No terminal is installed: Hyprseat's desktop has none to open")

            Seg {
                visible: Service.terminals.length > 0
                label: T.tr("Terminal")
                value: Service.settings.terminal || ""
                // automatic: the first installed
                options: [{ value: "", label: T.f("Automatic ({name})", { name: Service.terminals[0] || "" }) }].concat(Service.terminals.concat(Service.settings.terminal && !Service.terminals.includes(Service.settings.terminal) ? [Service.settings.terminal] : []).map(t => ({ value: t, label: t })))
                onPicked: v => Service.act("settings", { terminal: v })
            }
        }
    }

    // ---- about ----
    Rectangle {
        Layout.fillWidth: true
        implicitHeight: aboutRow.implicitHeight + Theme.px(32)
        radius: Theme.px(24)
        color: "transparent"
        border.width: 1
        border.color: Theme.olv

        RowLayout {
            id: aboutRow

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.leftMargin: Theme.px(20)
            anchors.rightMargin: Theme.px(20)
            spacing: Theme.px(14)

            Logo {
                side: 30
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 0
                Txt {
                    Layout.fillWidth: true
                    style: "t3"
                    text: "Hyprseat " + (typeof Doctor.versions.hyprseat === "string" ? Doctor.versions.hyprseat : (Service.hello.daemon || ""))
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    text: T.tr("BSD 3-clause licence")
                }
            }
            Btn {
                kind: "ghost"
                size: "sm"
                icon: "menu_book"
                text: T.tr("Guide")
                onClicked: Qt.openUrlExternally(Links.guide)
            }
            Btn {
                kind: "ghost"
                size: "sm"
                icon: "code"
                text: T.tr("Source")
                onClicked: Qt.openUrlExternally(Links.source)
            }
            Btn {
                kind: "ghost"
                size: "sm"
                icon: "bug_report"
                text: T.tr("Report a problem")
                onClicked: Qt.openUrlExternally(Links.issues)
            }
        }
    }

    // a card with a title and its lines
    component Section: Card {
        id: sec

        property string title
        property string icon
        default property alias body: secCol.data

        Layout.fillWidth: true
        radius: Theme.px(24)
        implicitHeight: secCol.implicitHeight + Theme.px(40)
        Accessible.role: Accessible.Grouping
        Accessible.name: title

        ColumnLayout {
            id: secCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(20)
            spacing: Theme.px(18)

            RowLayout {
                visible: sec.title !== ""
                spacing: Theme.px(8)
                Icon {
                    visible: sec.icon !== ""
                    name: sec.icon
                    color: Theme.p
                }
                Txt {
                    style: "t2"
                    text: sec.title
                }
            }
        }
    }

    // a setting: its name and what it does on the left, the control on the right
    component Line: RowLayout {
        id: line

        property string label
        property string hint

        Layout.fillWidth: true
        spacing: Theme.px(16)

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.px(2)
            Txt {
                Layout.fillWidth: true
                font.weight: Font.Medium
                text: line.label
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                wrapMode: Text.Wrap
                text: line.hint
            }
        }
    }

    // one of the pieces added to Hyprland: on or off, and what it sends
    component Piece: Rectangle {
        id: piece

        property string which
        property string icon
        property string label
        property string hint
        property bool on
        default property alias more: pieceCol.data
        signal flip(bool v)

        Layout.fillWidth: true
        implicitHeight: pieceCol.implicitHeight + Theme.px(28)
        radius: Theme.px(18)
        color: Theme.c2

        ColumnLayout {
            id: pieceCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(14)
            spacing: Theme.px(10)

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(12)
                IconBox {
                    name: piece.icon
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(2)
                    Txt {
                        Layout.fillWidth: true
                        font.weight: Font.Medium
                        text: piece.label
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: piece.hint
                    }
                }
                Toggle {
                    label: piece.label
                    checked: piece.on
                    enabled: piece.enabled
                    onToggled: v => piece.flip(v)
                }
            }
            Rectangle {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.px(52)
                visible: page.showCode
                implicitHeight: codeText.implicitHeight + Theme.px(20)
                radius: Theme.px(12)
                color: Theme.bg

                Txt {
                    id: codeText

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.leftMargin: Theme.px(12)
                    anchors.rightMargin: Theme.px(12)
                    style: "mono"
                    color: Theme.on
                    wrapMode: Text.WrapAnywhere
                    lineHeight: 1.5
                    text: Pieces.code(piece.which)
                }
            }
        }
    }
}
