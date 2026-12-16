pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The setups: seats, shares and audio saved together, put back with a click or by themselves
// (when you sign in, when their screens come on). Each can be applied, changed or deleted at
// the side; what runs now can be saved as a new one.
Page {
    id: page

    readonly property bool admin: Service.admin
    // the one being changed: a setup's name, "+" for a new one from what runs now, "" none
    property string editing: Nav.focus && Service.setups.some(u => u.name === Nav.focus) ? Nav.focus : ""
    readonly property var cur: Service.setups.find(u => u.name === editing) || null

    // the side panel's choices
    property string edName: ""
    property string edStarts: "manual"
    property var edSeats: []
    property var edShares: []
    property var edAudio: []
    // what the panel offers: the setup's own, or what runs now
    readonly property var offerSeats: cur ? cur.seats.map(x => x.seat) : Model.seats.map(s => s.seat)
    readonly property var offerShares: cur ? (cur.shares || []).map(x => ({ device: x.device, with: x.with })) : Service.devices.filter(d => (d.shared || []).length).map(d => ({ device: d.id, with: d.shared }))
    readonly property var offerAudio: cur ? (cur.audio || []) : (Service.audio || []).filter(a => a.detached || a.to !== "seat0")

    function startsLabel(s: string): string {
        return { manual: T.tr("By hand"), login: T.tr("When you sign in"), outputs: T.tr("When its screens come on") }[s] || s;
    }
    function startsIcon(s: string): string {
        return { manual: "touch_app", login: "login", outputs: "bolt" }[s] || "schedule";
    }
    // "WD Elements shared with studio, read only"
    function shareLine(x: var): string {
        const d = Model.device(x.device);
        const name = d ? Model.name(d) : x.device;
        const to = (x.with || []).filter(w => !w.startsWith("seat0"));
        const ro = to.length > 0 && to.every(w => w.endsWith(":ro"));
        const who = T.list(to.map(w => w.replace(/:ro$/, "")));
        return ro ? T.f("{device} shared with {seats}, read only", { device: name, seats: who }) : T.f("{device} shared with {seats}", { device: name, seats: who });
    }
    function audioLine(u: var): string {
        const own = (u.audio || []).filter(a => u.seats.some(x => x.seat === a.to && x.outputs.includes(a.output)));
        const main = (u.audio || []).filter(a => a.to === "seat0");
        const parts = [];
        if (own.length)
            parts.push(T.f("Audio with the screen: {screens}", { screens: T.list(own.map(a => Model.outputNameOf(a.output))) }));
        if (main.length)
            parts.push(T.f("Audio on the main seat: {screens}", { screens: T.list(main.map(a => Model.outputNameOf(a.output))) }));
        return parts.join(" · ");
    }
    function audioChoice(a: var): string {
        return a.to === "seat0" ? T.f("Audio of {screen} on the main seat", { screen: Model.outputNameOf(a.output) }) : T.f("Audio of {screen} with the screen", { screen: Model.outputNameOf(a.output) });
    }
    // the hint under "when its screens come on": "Turn on the TV, and tv starts by itself"
    function outputsHint(): string {
        const seats = page.cur ? page.cur.seats : Model.seats;
        const first = seats.find(x => x.outputs.length);
        if (!first)
            return T.tr("When all its seats’ screens are connected");
        return T.f("Turn on {screen}, and {seat} starts by itself", { screen: Model.outputNameOf(first.outputs[0]), seat: first.seat });
    }

    // the panel is filled once per setup it opens on (also when the page opens on one, as soon
    // as the setups are known)
    property string _filled: ""
    onCurChanged: if (page.cur && page._filled !== page.editing)
        page.edit(page.editing)

    function edit(name: string): void {
        page.editing = name;
        page._filled = name;
        const u = page.cur;
        page.edName = u ? u.name : "";
        page.edStarts = u ? u.starts : "manual";
        page.edSeats = page.offerSeats.slice();
        page.edShares = page.offerShares.map(x => x.device);
        page.edAudio = page.offerAudio.map(a => a.output);
    }
    function flip(list: var, v: string): var {
        return list.includes(v) ? list.filter(x => x !== v) : list.concat([v]);
    }
    function save(): void {
        const name = page.edName.trim();
        if (!name)
            return;
        if (page.cur) {
            const u = page.cur;
            Service.act("setup-edit", {
                name: u.name,
                rename: name !== u.name ? name : null,
                starts: page.edStarts !== u.starts ? page.edStarts : null,
                seats: page.edSeats,
                shares: page.edShares,
                audio: page.edAudio
            }, () => Notify.show(T.f("Setup {name} saved", { name: name })));
        } else {
            Service.act("setup-save", {
                name: name,
                seats: page.edSeats,
                shares: page.edShares,
                audio: page.edAudio,
                starts: page.edStarts
            }, () => Notify.show(T.f("Setup {name} saved", { name: name })));
        }
        page.editing = "";
    }
    function apply(u: var): void {
        Service.ask("setup-apply", { name: u.name }, r => {
            if (!r.ok)
                Notify.error(r.error);
            else if ((r.problems || []).length)
                Notify.error(T.f("{name} applied, except: {problems}", { name: u.name, problems: r.problems.join("; ") }));
            else
                Notify.show(T.f("{name} applied", { name: u.name }));
        });
    }

    title: T.tr("Setups")
    summary: T.tr("Seats, shares and audio saved together: put back with a click, or by themselves.")
    actions: [
        Btn {
            visible: page.admin
            kind: "fill"
            icon: "bookmark_add"
            text: T.tr("Save what runs now")
            enabled: Model.seats.length > 0
            tip: Model.seats.length ? "" : T.tr("No seat runs now")
            onClicked: page.edit("+")
        }
    ]

    RowLayout {
        Layout.fillWidth: true
        spacing: Theme.px(14)

        // ---- the setups ----
        ColumnLayout {
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignTop
            spacing: Theme.px(12)

            Repeater {
                model: Service.setups

                delegate: Card {
                    id: card

                    required property var modelData
                    readonly property var u: modelData
                    readonly property bool running: Service.currentSetup === u.name
                    readonly property var shares: (u.shares || []).filter(x => (x.with || []).some(w => !w.startsWith("seat0")))
                    readonly property string audio: page.audioLine(u)

                    Layout.fillWidth: true
                    radius: Theme.px(24)
                    implicitHeight: cCol.implicitHeight + Theme.px(36)
                    border.width: page.editing === u.name ? Theme.px(2) : 0
                    border.color: Theme.p

                    ColumnLayout {
                        id: cCol

                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.margins: Theme.px(18)
                        spacing: Theme.px(12)

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: Theme.px(10)
                            Txt {
                                Layout.fillWidth: true
                                style: "t2"
                                elide: Text.ElideRight
                                text: card.u.name
                            }
                            Tag {
                                visible: card.running
                                kind: "ok"
                                icon: "play_circle"
                                text: T.tr("In use")
                            }
                        }
                        RowLayout {
                            spacing: Theme.px(6)
                            Icon {
                                name: page.startsIcon(card.u.starts)
                                size: 16
                                color: Theme.onv
                            }
                            Txt {
                                style: "sub"
                                text: card.u.starts === "outputs" ? T.tr("Starts when its screens come on") : page.startsLabel(card.u.starts)
                            }
                        }
                        Flow {
                            Layout.fillWidth: true
                            spacing: Theme.px(6)

                            Repeater {
                                model: card.u.seats

                                delegate: Rectangle {
                                    id: chip

                                    required property var modelData
                                    readonly property var look: Model.look(modelData.seat)

                                    implicitWidth: chipRow.implicitWidth + Theme.px(14)
                                    implicitHeight: Theme.px(30)
                                    radius: Theme.px(10)
                                    color: Theme.c2

                                    RowLayout {
                                        id: chipRow

                                        anchors.verticalCenter: parent.verticalCenter
                                        x: Theme.px(4)
                                        spacing: Theme.px(6)
                                        SeatChip {
                                            size: "s"
                                            number: chip.look.number
                                            colour: chip.look.colour
                                        }
                                        Txt {
                                            size: 13
                                            font.weight: Font.DemiBold
                                            text: chip.modelData.seat
                                        }
                                        Txt {
                                            style: "sub"
                                            text: chip.modelData.user || T.tr("login")
                                        }
                                    }
                                }
                            }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            visible: card.shares.length > 0 || card.audio !== ""
                            spacing: Theme.px(4)

                            Repeater {
                                model: card.shares

                                delegate: RowLayout {
                                    required property var modelData

                                    spacing: Theme.px(8)
                                    Icon {
                                        name: "share"
                                        size: 16
                                        color: Theme.onv
                                    }
                                    Txt {
                                        style: "sub"
                                        text: page.shareLine(modelData)
                                    }
                                }
                            }
                            RowLayout {
                                visible: card.audio !== ""
                                spacing: Theme.px(8)
                                Icon {
                                    name: "volume_up"
                                    size: 16
                                    color: Theme.onv
                                }
                                Txt {
                                    style: "sub"
                                    text: card.audio
                                }
                            }
                        }
                        RowLayout {
                            visible: page.admin
                            spacing: Theme.px(8)
                            Btn {
                                kind: "tonal"
                                size: "sm"
                                icon: "play_arrow"
                                text: T.tr("Apply")
                                enabled: !card.running
                                onClicked: page.apply(card.u)
                            }
                            Btn {
                                kind: "ghost"
                                size: "sm"
                                text: T.tr("Edit")
                                onClicked: page.edit(card.u.name)
                            }
                        }
                    }
                }
            }

            // none yet
            Card {
                Layout.fillWidth: true
                visible: Service.setups.length === 0
                radius: Theme.px(24)
                implicitHeight: noneCol.implicitHeight + Theme.px(64)

                ColumnLayout {
                    id: noneCol

                    anchors.centerIn: parent
                    width: parent.width - Theme.px(64)
                    spacing: Theme.px(8)
                    Icon {
                        Layout.alignment: Qt.AlignHCenter
                        name: "bookmarks"
                        size: 32
                        color: Theme.onv
                    }
                    Txt {
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignHCenter
                        wrapMode: Text.Wrap
                        color: Theme.onv
                        text: T.tr("No setup saved. Start the seats you want, share what you need, then save what runs now.")
                    }
                }
            }
        }

        // ---- changing one ----
        Rectangle {
            id: side

            Layout.preferredWidth: Theme.px(340)
            Layout.alignment: Qt.AlignTop
            visible: page.admin && page.editing !== ""
            implicitHeight: sCol.implicitHeight + Theme.px(40)
            radius: Theme.px(24)
            color: Theme.c2
            Accessible.role: Accessible.Pane
            Accessible.name: T.tr("Edit the setup")

            ColumnLayout {
                id: sCol

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(20)
                spacing: Theme.px(18)

                RowLayout {
                    Layout.fillWidth: true
                    Txt {
                        Layout.fillWidth: true
                        style: "t2"
                        text: page.cur ? T.tr("Edit") : T.tr("New setup")
                    }
                    Btn {
                        kind: "ghost"
                        size: "sm"
                        icon: "close"
                        tip: T.tr("Close")
                        onClicked: page.editing = ""
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(6)
                    Txt {
                        font.weight: Font.Medium
                        text: T.tr("Name")
                    }
                    Field {
                        Layout.fillWidth: true
                        color: Theme.c3
                        hint: T.tr("Evening, Homework…")
                        text: page.edName
                        onTextChanged: page.edName = text
                    }
                    Txt {
                        visible: !page.cur && Service.setups.some(u => u.name === page.edName.trim())
                        style: "sub"
                        color: Theme.warn
                        text: T.tr("A setup with this name is there already: this replaces it.")
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(4)
                    Txt {
                        Layout.bottomMargin: Theme.px(4)
                        font.weight: Font.Medium
                        text: T.tr("Starts")
                    }
                    Repeater {
                        model: [
                            { v: "manual", hint: T.tr("Only when you press Apply") },
                            { v: "login", hint: T.tr("As soon as you sign in on the main seat") },
                            { v: "outputs", hint: page.outputsHint() }
                        ]

                        delegate: Check {
                            required property var modelData

                            Layout.fillWidth: true
                            radio: true
                            boxed: true
                            surface: checked ? Theme.alpha(Theme.p, 0.12) : "transparent"
                            checked: page.edStarts === modelData.v
                            label: page.startsLabel(modelData.v)
                            hint: modelData.hint
                            onToggled: page.edStarts = modelData.v
                        }
                    }
                    Txt {
                        Layout.fillWidth: true
                        visible: page.edStarts === "login" && Service.setups.some(u => u.starts === "login" && u.owner === Service.me && u.name !== (page.cur ? page.cur.name : page.edName.trim()))
                        style: "sub"
                        color: Theme.warn
                        wrapMode: Text.Wrap
                        text: T.f("{name} starts when you sign in now: this takes its place.", { name: (Service.setups.find(u => u.starts === "login" && u.owner === Service.me) || {}).name || "" })
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(8)
                    Txt {
                        font.weight: Font.Medium
                        text: T.tr("Seats")
                    }
                    Flow {
                        Layout.fillWidth: true
                        spacing: Theme.px(6)

                        Repeater {
                            model: page.offerSeats

                            delegate: Rectangle {
                                id: tog

                                required property string modelData
                                readonly property var look: Model.look(modelData)
                                readonly property bool on: page.edSeats.includes(modelData)
                                readonly property color k: Theme.seat(look.colour)

                                implicitWidth: togRow.implicitWidth + Theme.px(18)
                                implicitHeight: Theme.px(32)
                                radius: height / 2
                                color: on ? Theme.alpha(k, 0.18) : "transparent"
                                border.width: on ? Theme.px(1.5) : 1
                                border.color: on ? Theme.alpha(k, 0.6) : Theme.olv
                                activeFocusOnTab: true
                                Accessible.role: Accessible.CheckBox
                                Accessible.name: modelData
                                Accessible.checked: on
                                Keys.onSpacePressed: page.edSeats = page.flip(page.edSeats, modelData)

                                RowLayout {
                                    id: togRow

                                    anchors.verticalCenter: parent.verticalCenter
                                    x: Theme.px(6)
                                    spacing: Theme.px(6)
                                    SeatChip {
                                        size: "s"
                                        number: tog.look.number
                                        colour: tog.look.colour
                                    }
                                    Txt {
                                        size: 13
                                        font.weight: Font.DemiBold
                                        color: tog.on ? Theme.on : Theme.onv
                                        text: tog.modelData
                                    }
                                }
                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: page.edSeats = page.flip(page.edSeats, tog.modelData)
                                }
                            }
                        }
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    visible: page.offerShares.length + page.offerAudio.length > 0
                    spacing: Theme.px(8)
                    Txt {
                        font.weight: Font.Medium
                        text: T.tr("Together with")
                    }
                    Repeater {
                        model: page.offerShares

                        delegate: Check {
                            required property var modelData

                            Layout.fillWidth: true
                            checked: page.edShares.includes(modelData.device)
                            label: page.shareLine(modelData)
                            onToggled: page.edShares = page.flip(page.edShares, modelData.device)
                        }
                    }
                    Repeater {
                        model: page.offerAudio

                        delegate: Check {
                            required property var modelData

                            Layout.fillWidth: true
                            checked: page.edAudio.includes(modelData.output)
                            label: page.audioChoice(modelData)
                            onToggled: page.edAudio = page.flip(page.edAudio, modelData.output)
                        }
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(8)
                    Btn {
                        visible: !!page.cur
                        kind: "ghost"
                        size: "sm"
                        fgColor: Theme.err
                        text: T.tr("Delete")
                        onClicked: {
                            const name = page.cur.name;
                            Nav.ask("confirm", {
                                title: T.f("Delete {name}?", { name: name }),
                                text: T.tr("What runs now stays as it is."),
                                icon: "delete",
                                danger: true,
                                action: T.tr("Delete"),
                                run: () => {
                                    page.editing = "";
                                    Service.act("setup-delete", { name: name }, () => Notify.show(T.f("{name} deleted", { name: name })));
                                }
                            });
                        }
                    }
                    Item {
                        Layout.fillWidth: true
                    }
                    Btn {
                        kind: "text"
                        size: "sm"
                        text: T.tr("Cancel")
                        onClicked: page.editing = ""
                    }
                    Btn {
                        kind: "fill"
                        size: "sm"
                        text: T.tr("Save")
                        enabled: page.edName.trim() !== "" && page.edSeats.length > 0
                        onClicked: page.save()
                    }
                }
            }
        }
    }
}
