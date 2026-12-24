pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.services
import qs.components

// A new seat, in five steps and the start: its screens; its keyboard and mouse, found by pressing
// and moving them; who sits there; its name, colour, audio and setup; all of it once more, with
// the command that does the same. Then it starts (NewSeat), and the steps can be closed.
// Nav.ask("new-seat", {output}): `output` comes already chosen.
Rectangle {
    id: root

    property int step: NewSeat.plan && NewSeat.going ? 5 : 0
    // step 1: the screens chosen
    property var outs: []
    // step 2: the devices, [{device, name, kind, how, whole}]
    property var found: []
    property string extra: ""      // "" | "input" | "other": a list to choose from
    property bool listening: false
    // step 3: "" the login screen, or who goes in at once
    property string who: ""
    property bool other: false     // someone not in the list
    // step 4
    property string name: ""
    property bool named: false     // changed by hand: not proposed any more
    property int colour: 0
    property string audio: "follow"
    property string setup: ""
    property bool setupsOpen: false
    // step 5
    property bool showCmd: false

    // ---- what the steps know ----
    readonly property var screens: Service.outputs.filter(o => o.connected).sort((a, b) => order(a) - order(b))
    readonly property var picked: outs.map(n => Model.output(n)).filter(o => o)
    readonly property var lent: picked.filter(o => mine(o))
    // your desktop's screens that stay with it
    readonly property var staying: Model.desktopScreens.filter(o => !outs.includes(o.name))
    readonly property var users: (Service.policy.users || []).filter(u => u !== Service.policy.greeter)
    readonly property var taken: Model.seats.filter(s => s.seat).map(s => s.seat)
    readonly property var usedColours: [1].concat(Model.seats.filter(s => s.seat).map(s => s.colour))
    readonly property int number: {
        const l = Model.look(name);
        if (l.number > 0)
            return l.number;
        const used = Model.seats.map(s => s.number);
        for (let n = 2; n <= 16; n++)
            if (!used.includes(n))
                return n;
        return 0;
    }
    readonly property var sinks: picked.filter(o => (Service.audio || []).some(a => a.output === o.name))
    readonly property bool hasInput: found.some(d => ["keyboard", "pointer", "controller"].includes(d.kind))
    readonly property bool nameOk: /^[a-z0-9-]{1,32}$/.test(name) && name !== "shared"
    readonly property bool nameFree: !taken.includes(name)
    readonly property string why: {
        if (step === 0 && !outs.length)
            return T.tr("Pick at least one screen");
        if (step === 1 && !hasInput)
            return T.tr("It needs at least a keyboard or a mouse");
        if (step === 2 && other && !who)
            return T.tr("Write the account’s name");
        if (step === 3 && !name)
            return T.tr("It needs a name");
        if (step === 3 && !nameOk)
            return T.tr("Only lowercase letters, digits and dashes");
        if (step === 3 && !nameFree)
            return T.tr("A seat with this name is running");
        return "";
    }

    function order(o: var): int {
        const s = o.seat ? Model.seat(o.seat) : null;
        return Model.outputKind(o) === "laptop" ? 0 : !o.seat && o.enabled ? 1 : s ? 1 + s.number : 99;
    }
    function mine(o: var): bool {
        return !!o && !o.seat && o.enabled;
    }
    function free(o: var): bool {
        return !!o && !o.seat && !o.enabled;
    }
    // what a screen cannot be chosen for, if anything: another seat's, the last screen of your
    // desktop (the Main seat keeps at least one; the laptop's own too, with another plugged in)
    function locked(o: var): string {
        if (o.seat)
            return o.seat;
        if (Model.desktopScreens.some(x => x.name === o.name) && !outs.includes(o.name) && staying.length <= 1)
            return T.tr("Your only screen");
        return "";
    }
    function toggleOut(n: string): void {
        root.outs = root.outs.includes(n) ? root.outs.filter(x => x !== n) : root.outs.concat([n]);
    }
    function shortScreen(o: var): string {
        return Model.outputName(o);
    }

    function kindOf(d: var): string {
        const k = d.kinds || [];
        if (k.includes("pointer") || k.includes("touchpad"))
            return "pointer";
        if (k.includes("keyboard"))
            return "keyboard";
        if (k.includes("controller"))
            return "controller";
        return "other";
    }
    // built-in keyboards and touchpads (a laptop's): with them, the Main seat always has a way back in
    readonly property bool builtInInput: Service.devices.some(d => d.removable === "fixed" && !d.selectable && ["keyboard", "pointer", "touchpad"].includes(Model.kind(d)))
    // the devices free to take: here (or Bluetooth ones that are off), nobody's but the computer's,
    // not the laptop's own
    readonly property var freeDevices: Service.devices.filter(d => (d.present || Model.off(d)) && d.selectable && !d.hub && !d.seat && !(d.shared || []).length && !(d.kinds || []).includes("port") && !(d.kinds || []).includes("storage"))
    function has(id: string): bool {
        return root.found.some(f => f.device === id);
    }
    function add(f: var): void {
        if (!root.has(f.device))
            root.found = root.found.concat([f]);
    }
    function drop(id: string): void {
        root.found = root.found.filter(f => f.device !== id);
    }
    function flipWhole(id: string): void {
        root.found = root.found.map(f => f.device === id ? Object.assign({}, f, { whole: !f.whole }) : f);
    }
    function listen(): void {
        if (root.listening)
            return;
        root.listening = true;
        Service.ask("identify", { seconds: 60, exclude: root.found.map(f => f.device) }, a => {
            if (!root)
                return;
            root.listening = false;
            if (a.ok && a.identified && root.step === 1)
                root.add({ device: a.identified.device, name: a.identified.name, kind: a.identified.kind, how: a.identified.kind === "pointer" ? "moved" : "pressed", whole: false });
            if (root.step === 1 && Nav.dialog === "new-seat")
                a.ok ? Qt.callLater(root.listen) : relisten.restart();
        });
    }
    // the service did not listen (it is starting again?): asked again in a moment, not at once
    Timer {
        id: relisten

        interval: 1000
        onTriggered: if (root.step === 1)
            root.listen()
    }

    // the name it is given, until it is changed by hand: the one it had last time on one of
    // these screens, or the screen's maker
    readonly property var lastTime: Service.recent.find(r => r.outputs.some(o => outs.includes(o)) && !taken.includes(r.seat)) || null
    function propose(): void {
        if (root.named)
            return;
        let n = root.lastTime ? root.lastTime.seat : "";
        if (!n && root.picked.length) {
            const o = root.picked[0];
            n = (Model.maker(o.maker) || Model.outputKind(o)).toLowerCase().replace(/[^a-z0-9-]/g, "");
        }
        if (!n)
            n = "seat";
        let m = n, i = 2;
        while (root.taken.includes(m))
            m = n + "-" + i++;
        root.name = m;
        if (!root.colour) {
            const l = Model.look(m);
            if (l.number > 0)
                root.colour = l.colour;
            else
                for (let c = 2; c <= 16; c++)
                    if (!root.usedColours.includes(c)) {
                        root.colour = c;
                        break;
                    }
            if (!root.colour)
                root.colour = root.number || 2;
        }
    }

    function deviceArg(f: var): string {
        return f.whole ? f.device.split(":")[0] : f.device;
    }
    readonly property string command: {
        const lines = [];
        for (const o of lent)
            lines.push("hyprseat lend " + o.name);
        lines.push("hyprseat colour " + name + " " + colour);
        lines.push("hyprseat start " + name + outs.map(o => " --output " + o).join("") + found.map(f => " --device " + deviceArg(f)).join("") + (who ? " --user " + who : ""));
        if (audio === "main")
            for (const o of sinks)
                lines.push("hyprseat audio " + o.name + " seat0");
        if (setup) {
            const u = Service.setups.find(x => x.name === setup);
            if (u)
                lines.push("hyprseat setup edit " + setup + u.seats.map(x => x.seat).concat([name]).map(n => " --seat " + n).join(""));
        }
        return lines.join("\n");
    }

    function go(n: int): void {
        if (n === 1)
            Qt.callLater(root.listen);
        if (n === 3) {
            root.propose();
            nameField.text = root.name;
        }
        root.extra = "";
        root.step = n;
    }
    function start(): void {
        const p = {
            name: root.name,
            outputs: root.outs.slice(),
            lend: root.lent.map(o => o.name),
            devices: root.found.map(f => root.deviceArg(f)),
            user: root.who,
            addUser: root.who !== "" && !root.users.includes(root.who),
            colour: root.colour,
            audio: root.sinks.length ? root.audio : "follow",
            setup: root.setup
        };
        root.step = 5;
        NewSeat.go(p);
    }
    function again(): void {
        NewSeat.reset();
        root.outs = [];
        root.found = [];
        root.who = "";
        root.other = false;
        root.name = "";
        root.named = false;
        root.colour = 0;
        root.audio = "follow";
        root.setup = "";
        root.showCmd = false;
        root.go(0);
    }
    function secs(t: real): string {
        return t === undefined ? "" : Number(t).toLocaleString(Qt.locale(T.lang), "f", 1) + " s";
    }

    Component.onCompleted: {
        if (root.step === 5)
            return;
        NewSeat.reset();
        const o = Model.output(Nav.dialogArgs.output || "");
        if (o && !root.locked(o))
            root.outs = [o.name];
    }

    // Enter: the next step, as the main button
    function enter(): void {
        if (root.step < 5 && root.why === "")
            root.step === 4 ? root.start() : root.go(root.step + 1);
    }

    // each step from its top; what had the keyboard in the one before is not there any more
    onStepChanged: {
        flick.contentY = 0;
        root.forceActiveFocus();
    }

    focus: true
    Keys.onReturnPressed: root.enter()
    Keys.onEnterPressed: root.enter()
    width: Math.min(Theme.px(720), (Window.width || Theme.px(760)) - Theme.px(32))
    height: Math.min(Theme.px(640), (Window.height || Theme.px(680)) - Theme.px(40))
    radius: Theme.px(28)
    color: Theme.c1
    border.width: 1
    border.color: Theme.olv
    clip: true
    Accessible.role: Accessible.Dialog
    Accessible.name: T.tr("New seat")

    MouseArea {
        anchors.fill: parent
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // ---- header: the seat to be, the steps ----
        ColumnLayout {
            Layout.fillWidth: true
            Layout.topMargin: Theme.px(22)
            Layout.leftMargin: Theme.px(24)
            Layout.rightMargin: Theme.px(24)
            spacing: Theme.px(18)

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(14)

                SeatChip {
                    size: "l"
                    number: root.number || 0
                    colour: root.colour || root.number || 2
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(2)
                    Txt {
                        Layout.fillWidth: true
                        style: "t2"
                        text: T.tr("New seat")
                        Accessible.role: Accessible.Heading
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        text: root.step < 5 ? T.f("Step {n} of 5", { n: root.step + 1 }) : NewSeat.error ? T.tr("It did not start") : NewSeat.done ? T.tr("Started") : T.tr("Starting…")
                    }
                }
                Btn {
                    Layout.alignment: Qt.AlignTop
                    kind: "ghost"
                    icon: "close"
                    tip: T.tr("Close")
                    onClicked: Nav.dialog = ""
                }
            }

            // the steps: a dot each, joined by the way done so far, each name whole under its dot
            RowLayout {
                Layout.fillWidth: true
                spacing: 0

                Repeater {
                    model: [T.tr("Screens"), T.tr("Keyboard and mouse"), T.tr("Who"), T.tr("Name and more"), T.tr("Summary")]

                    delegate: Item {
                        id: st

                        required property string modelData
                        required property int index
                        readonly property bool done: index < root.step
                        readonly property bool cur: index === root.step
                        readonly property real gap: dot.width / 2 + Theme.px(6)

                        Layout.fillWidth: true
                        Layout.preferredWidth: 1
                        // the dots stay in line when a name takes two
                        Layout.alignment: Qt.AlignTop
                        implicitHeight: dot.height + Theme.px(6) + label.implicitHeight
                        Accessible.role: Accessible.StaticText
                        Accessible.name: modelData + (done ? ", " + T.tr("done") : cur ? ", " + T.tr("current step") : "")

                        // the way in, from the step before, and the way on, to the next
                        Rectangle {
                            visible: st.index > 0
                            x: 0
                            y: dot.y + dot.height / 2 - height / 2
                            width: st.width / 2 - st.gap
                            height: Theme.px(2)
                            radius: height / 2
                            color: st.index <= root.step ? Theme.p : Theme.c3
                        }
                        Rectangle {
                            visible: st.index < 4
                            x: st.width / 2 + st.gap
                            y: dot.y + dot.height / 2 - height / 2
                            width: st.width / 2 - st.gap
                            height: Theme.px(2)
                            radius: height / 2
                            color: st.index < root.step ? Theme.p : Theme.c3
                        }
                        Rectangle {
                            id: dot

                            anchors.horizontalCenter: parent.horizontalCenter
                            width: Theme.px(24)
                            height: Theme.px(24)
                            radius: width / 2
                            color: st.done ? Theme.p : "transparent"
                            border.width: st.done ? 0 : st.cur ? Theme.px(2) : Theme.px(1.5)
                            border.color: st.cur ? Theme.p : Theme.ol

                            Icon {
                                anchors.centerIn: parent
                                visible: st.done
                                name: "check"
                                size: 15
                                color: Theme.onp
                            }
                            Txt {
                                anchors.centerIn: parent
                                visible: !st.done
                                size: 12
                                font.weight: Font.DemiBold
                                color: st.cur ? Theme.p : Theme.onv
                                text: st.index + 1
                                Accessible.ignored: true
                            }
                        }
                        Txt {
                            id: label

                            anchors.top: dot.bottom
                            anchors.topMargin: Theme.px(6)
                            x: Theme.px(2)
                            width: st.width - Theme.px(4)
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.Wrap
                            maximumLineCount: 2
                            size: 12.5
                            font.weight: st.cur ? Font.DemiBold : Font.Normal
                            color: st.cur ? Theme.on : Theme.onv
                            text: st.modelData
                            Accessible.ignored: true
                        }
                    }
                }
            }
        }

        // ---- the step ----
        InSight {
            view: flick
        }
        Flickable {
            id: flick

            Layout.fillWidth: true
            Layout.fillHeight: true
            contentWidth: width
            contentHeight: body.implicitHeight + Theme.px(40)
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            ColumnLayout {
                id: body

                x: Theme.px(24)
                y: Theme.px(20)
                width: flick.width - Theme.px(48)
                spacing: Theme.px(14)

                // 1 · screens
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: root.step === 0
                    spacing: Theme.px(14)

                    RowLayout {
                        Layout.fillWidth: true
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: Theme.px(2)
                            Txt {
                                style: "t3"
                                text: T.tr("On which screens?")
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: T.tr("One or more. The seat uses them all together, as one desktop.")
                            }
                        }
                        Btn {
                            kind: "out"
                            size: "sm"
                            icon: "visibility"
                            text: T.tr("Show the names on the screens")
                            onClicked: {
                                Overlay.flash();
                                for (const s of Model.seats)
                                    if (s.seat && s.outputs.length)
                                        Service.act("show", { output: s.outputs[0] });
                                for (const o of root.screens)
                                    if (!o.enabled && !o.seat)
                                        Service.act("show", { output: o.name });
                            }
                        }
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: tiles.implicitHeight + Theme.px(32)
                        radius: Theme.px(20)
                        color: Theme.c2

                        Flow {
                            id: tiles

                            readonly property real tallest: Math.max(0, ...root.screens.map(o => root.tileSize(o)[1]))

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(16)
                            spacing: Theme.px(10)

                            Repeater {
                                model: root.screens

                                delegate: Rectangle {
                                    id: tile

                                    required property var modelData
                                    readonly property var o: modelData
                                    readonly property var sz: root.tileSize(o)
                                    readonly property var s: o.seat ? Model.seat(o.seat) : null
                                    // drawn as held: another seat's, or the last of your desktop
                                    readonly property bool held: !!s || lock !== ""
                                    readonly property string lock: root.locked(o)
                                    readonly property bool on: root.outs.includes(o.name)
                                    readonly property bool open: root.free(o) || (root.mine(o) && !lock)
                                    readonly property color k: s ? Theme.seat(s.colour) : Theme.seat(1)
                                    readonly property string whoText: o.seat ? o.seat : root.mine(o) ? (lock ? T.tr("Your only screen") : T.tr("Of the Main seat")) : T.tr("Free")

                                    width: sz[0] + Theme.px(10)
                                    height: tiles.tallest + Theme.px(52)
                                    radius: Theme.px(16)
                                    color: on ? Theme.alpha(Theme.p, 0.14) : tileHover.hovered && open ? Theme.alpha(Theme.on, 0.05) : "transparent"
                                    enabled: open || on
                                    opacity: enabled ? 1 : 0.45
                                    activeFocusOnTab: enabled
                                    Accessible.role: Accessible.CheckBox
                                    Accessible.name: Model.outputName(o) + ", " + whoText
                                    Accessible.checkable: true
                                    Accessible.checked: on
                                    Accessible.onPressAction: root.toggleOut(o.name)
                                    Accessible.onToggleAction: root.toggleOut(o.name)
                                    Keys.onSpacePressed: if (open)
                                        root.toggleOut(o.name)

                                    HoverHandler {
                                        id: tileHover

                                        cursorShape: tile.open ? Qt.PointingHandCursor : Qt.ArrowCursor
                                    }
                                    TapHandler {
                                        enabled: tile.open
                                        onTapped: root.toggleOut(tile.o.name)
                                    }
                                    Ring {
                                        radius: Theme.px(20)
                                    }

                                    Rectangle {
                                        id: scr

                                        x: Theme.px(5)
                                        y: Theme.px(5) + tiles.tallest - height
                                        width: tile.sz[0]
                                        height: tile.sz[1]
                                        radius: Theme.px(9)
                                        color: tile.on ? Theme.mix(Theme.p, Theme.c1, 0.22) : tile.held ? Theme.mix(tile.k, Theme.c1, 0.12) : Theme.c1
                                        border.width: tile.on || tile.held ? Theme.px(2) : 0
                                        border.color: tile.on ? Theme.p : Theme.alpha(tile.k, 0.55)

                                        Canvas {
                                            anchors.fill: parent
                                            visible: !tile.on && !tile.held
                                            onPaint: {
                                                const c = getContext("2d");
                                                c.reset();
                                                c.strokeStyle = Theme.ol;
                                                c.lineWidth = Theme.px(2);
                                                c.setLineDash([3, 2]);
                                                const r = Theme.px(9);
                                                c.beginPath();
                                                c.roundedRect(1, 1, width - 2, height - 2, r, r);
                                                c.stroke();
                                            }
                                        }
                                        Icon {
                                            anchors.centerIn: parent
                                            name: Model.outputIcon(tile.o)
                                            color: tile.on ? Theme.p : tile.held ? tile.k : Theme.onv
                                        }
                                        SeatChip {
                                            x: Theme.px(5)
                                            y: Theme.px(5)
                                            visible: !tile.on && (!!tile.s || tile.o.enabled)
                                            size: "s"
                                            number: tile.s ? tile.s.number : 1
                                            colour: tile.s ? tile.s.colour : 1
                                            Accessible.ignored: true
                                        }
                                        Icon {
                                            anchors.right: parent.right
                                            anchors.top: parent.top
                                            anchors.margins: Theme.px(4)
                                            visible: tile.on
                                            name: "check_circle"
                                            fill: true
                                            color: Theme.p
                                        }
                                    }
                                    Txt {
                                        anchors.top: scr.bottom
                                        anchors.topMargin: Theme.px(4)
                                        anchors.horizontalCenter: parent.horizontalCenter
                                        width: parent.width - Theme.px(4)
                                        horizontalAlignment: Text.AlignHCenter
                                        elide: Text.ElideRight
                                        size: 12
                                        font.weight: Font.Medium
                                        text: Model.outputKind(tile.o) === "laptop" ? T.tr("Laptop") : Model.outputName(tile.o)
                                        Accessible.ignored: true
                                    }
                                    Txt {
                                        anchors.bottom: parent.bottom
                                        anchors.bottomMargin: Theme.px(5)
                                        anchors.horizontalCenter: parent.horizontalCenter
                                        width: parent.width - Theme.px(4)
                                        horizontalAlignment: Text.AlignHCenter
                                        elide: Text.ElideRight
                                        style: "sub"
                                        size: 11.5
                                        text: tile.whoText
                                        Accessible.ignored: true
                                    }
                                }
                            }
                        }
                    }

                    // your desktop's screen: where your windows go
                    Rectangle {
                        Layout.fillWidth: true
                        visible: root.lent.length > 0
                        implicitHeight: lendRow.implicitHeight + Theme.px(24)
                        radius: Theme.px(16)
                        color: Theme.alpha(Theme.p, 0.1)

                        RowLayout {
                            id: lendRow

                            anchors.fill: parent
                            anchors.leftMargin: Theme.px(14)
                            anchors.rightMargin: Theme.px(14)
                            spacing: Theme.px(10)
                            Icon {
                                name: "screen_share"
                                color: Theme.p
                            }
                            Txt {
                                Layout.fillWidth: true
                                size: 13
                                wrapMode: Text.Wrap
                                text: T.n("The {screens} is on your desktop: when the seat starts, your windows move to {where}.", "The {screens} are on your desktop: when the seat starts, your windows move to {where}.", root.lent.length).replace("{screens}", T.list(root.lent.map(o => Model.outputName(o)))).replace("{where}", T.list(root.staying.map(o => Model.outputKind(o) === "laptop" ? T.tr("the laptop") : Model.outputName(o))))
                            }
                        }
                    }

                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: T.tr("The other seats’ screens cannot be taken here: first stop the seat, or take the screen off on its page.")
                    }
                }

                // 2 · keyboard and mouse
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: root.step === 1
                    spacing: Theme.px(14)

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: Math.max(Theme.px(104), pressRow.implicitHeight + Theme.px(40))
                        radius: Theme.px(20)
                        color: Theme.c2

                        RowLayout {
                            id: pressRow

                            anchors.fill: parent
                            anchors.margins: Theme.px(20)
                            spacing: Theme.px(20)

                            Item {
                                implicitWidth: Theme.px(64)
                                implicitHeight: Theme.px(64)

                                Repeater {
                                    model: 2

                                    delegate: Rectangle {
                                        id: ping

                                        required property int index

                                        anchors.fill: parent
                                        radius: width / 2
                                        color: Theme.p
                                        opacity: 0
                                        visible: !Theme.still && !root.hasInput

                                        SequentialAnimation on scale {
                                            running: ping.visible && root.step === 1
                                            loops: Animation.Infinite
                                            PauseAnimation {
                                                duration: ping.index * 900
                                            }
                                            // up to the card's edge, never over it
                                            NumberAnimation {
                                                from: 0.6
                                                to: 1.45
                                                duration: 1800
                                                easing.type: Easing.BezierSpline
                                                easing.bezierCurve: Theme.emph
                                            }
                                        }
                                        SequentialAnimation on opacity {
                                            running: ping.visible && root.step === 1
                                            loops: Animation.Infinite
                                            PauseAnimation {
                                                duration: ping.index * 900
                                            }
                                            NumberAnimation {
                                                from: 0.55
                                                to: 0
                                                duration: 1800
                                            }
                                        }
                                    }
                                }
                                Rectangle {
                                    anchors.fill: parent
                                    radius: width / 2
                                    color: Theme.p

                                    Icon {
                                        anchors.centerIn: parent
                                        name: root.found.some(f => f.kind === "keyboard") && !root.found.some(f => f.kind === "pointer") ? "mouse" : "keyboard"
                                        size: 30
                                        color: Theme.onp
                                    }
                                }
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Theme.px(4)

                                readonly property bool kb: root.found.some(f => f.kind === "keyboard")
                                readonly property bool ms: root.found.some(f => f.kind === "pointer")

                                Txt {
                                    Layout.fillWidth: true
                                    style: "t3"
                                    wrapMode: Text.Wrap
                                    text: parent.kb && parent.ms ? T.tr("Both found") : parent.kb ? T.tr("Now move the mouse") : parent.ms ? T.tr("Now press a key on the keyboard") : T.tr("Press a key on the keyboard you want to use")
                                }
                                Txt {
                                    Layout.fillWidth: true
                                    style: "sub"
                                    size: 13
                                    wrapMode: Text.Wrap
                                    text: parent.kb && parent.ms ? T.tr("If one is missing, press or move again: it is added.") : parent.kb ? T.tr("Or press another key, if keyboard and mouse are one piece.") : parent.ms ? T.tr("Or move another mouse, if this seat has two.") : T.tr("On the new keyboard, not on this one. Hyprseat recognises it and puts it below.")
                                }
                            }
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(6)

                        Repeater {
                            // by their ids: each stays the same when another comes, or it changes
                            model: ScriptModel {
                                values: root.found
                                objectProp: "device"
                            }

                            delegate: Rectangle {
                                id: fd

                                required property var modelData
                                readonly property var d: Model.device(modelData.device)

                                Layout.fillWidth: true
                                implicitHeight: Theme.px(60)
                                radius: Theme.px(16)
                                color: Theme.c1
                                border.width: 1
                                border.color: Theme.olv

                                RowLayout {
                                    anchors.fill: parent
                                    anchors.leftMargin: Theme.px(12)
                                    anchors.rightMargin: Theme.px(8)
                                    spacing: Theme.px(12)

                                    IconBox {
                                        name: Model.deviceIcon(fd.d || { kinds: [fd.modelData.kind] })
                                        color: Theme.okc
                                        fg: Theme.onokc
                                    }
                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 0
                                        Txt {
                                            Layout.fillWidth: true
                                            elide: Text.ElideRight
                                            font.weight: Font.Medium
                                            text: fd.d ? Model.name(fd.d) : fd.modelData.name
                                        }
                                        Txt {
                                            Layout.fillWidth: true
                                            style: "sub"
                                            readonly property string port: Model.port(fd.d || { id: fd.modelData.device })
                                            readonly property string how: ({ pressed: T.tr("you pressed a key"), moved: T.tr("you moved it"), list: T.tr("chosen from the list") })[fd.modelData.how] + (Model.off(fd.d) ? " · " + T.tr("off") : "")
                                            textFormat: Text.RichText
                                            text: "<span style=\"font-family:'" + Theme.mono + "'\">" + port + "</span> · " + how
                                            Accessible.name: port + " · " + how
                                        }
                                    }
                                    Check {
                                        // a Bluetooth device is on none
                                        visible: !fd.modelData.device.startsWith("bt:")
                                        label: T.tr("Whole port")
                                        Accessible.name: T.f("Whole port: {device}", { device: fd.d ? Model.name(fd.d) : fd.modelData.name })
                                        checked: fd.modelData.whole
                                        onToggled: root.flipWhole(fd.modelData.device)
                                    }
                                    Btn {
                                        kind: "ghost"
                                        size: "sm"
                                        icon: "close"
                                        tip: T.f("Take off {device}", { device: fd.d ? Model.name(fd.d) : fd.modelData.name })
                                        onClicked: root.drop(fd.modelData.device)
                                    }
                                }
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: -Theme.px(8)
                        spacing: Theme.px(8)

                        Btn {
                            kind: "ghost"
                            size: "sm"
                            icon: "list"
                            checked: root.extra === "input"
                            text: T.tr("Choose from a list")
                            onClicked: root.extra = root.extra === "input" ? "" : "input"
                        }
                        Btn {
                            kind: "ghost"
                            size: "sm"
                            icon: "add"
                            checked: root.extra === "other"
                            text: T.tr("Headphones, controllers, webcams…")
                            onClicked: root.extra = root.extra === "other" ? "" : "other"
                        }
                        Item {
                            Layout.fillWidth: true
                        }
                    }

                    // the free devices, to choose from
                    Rectangle {
                        id: pick

                        readonly property var rows: root.freeDevices.filter(d => (root.extra === "input") === ["keyboard", "pointer"].includes(root.kindOf(d)))

                        Layout.fillWidth: true
                        visible: root.extra !== ""
                        implicitHeight: pickCol.implicitHeight + Theme.px(12)
                        radius: Theme.px(18)
                        color: Theme.c2

                        ColumnLayout {
                            id: pickCol

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(6)
                            spacing: 0

                            Txt {
                                Layout.margins: Theme.px(10)
                                visible: pick.rows.length === 0
                                style: "sub"
                                text: root.extra === "input" ? T.tr("No keyboard or mouse is free") : T.tr("Nothing else is free")
                            }
                            Repeater {
                                model: ScriptModel {
                                    values: pick.rows
                                    objectProp: "id"
                                }

                                delegate: Check {
                                    required property var modelData

                                    Layout.fillWidth: true
                                    label: Model.name(modelData)
                                    hint: [Model.port(modelData), Model.away(modelData)].filter(x => x).join(" · ")
                                    checked: root.has(modelData.id)
                                    onToggled: root.has(modelData.id) ? root.drop(modelData.id) : root.add({ device: modelData.id, name: Model.name(modelData), kind: root.kindOf(modelData), how: "list", whole: false })
                                }
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(6)
                        Icon {
                            Layout.alignment: Qt.AlignTop
                            name: "lock"
                            size: 16
                            color: Theme.onv
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            wrapMode: Text.Wrap
                            text: root.builtInInput ? T.tr("The laptop’s keyboard and touchpad always stay with the Main seat: they are the way back in.") : T.tr("The Main seat keeps its last keyboard and mouse: they are the way back in. For this seat, plug in others.")
                        }
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: T.tr("“Whole port”: what you plug into that port later goes to this seat too. Handy for a hub or a receiver you change often.")
                    }
                }

                // 3 · who
                ColumnLayout {
                    id: whoCol

                    Layout.fillWidth: true
                    visible: root.step === 2
                    spacing: Theme.px(10)
                    Accessible.role: Accessible.Grouping
                    Accessible.name: T.tr("Who sits there?")
                    Keys.onPressed: e => Radio.arrows(e, whoCol)

                    Txt {
                        style: "t3"
                        text: T.tr("Who sits there?")
                    }

                    Opt {
                        id: whoever

                        Layout.fillWidth: true
                        label: T.tr("Whoever comes, with their account")
                        hint: T.tr("Whoever sits there signs in with their account")
                        Accessible.description: T.tr("Recommended") + ". " + hint
                        checked: root.who === "" && !root.other
                        onPicked: {
                            root.who = "";
                            root.other = false;
                        }

                        IconBox {
                            name: "login"
                            color: Theme.c3
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: Theme.px(2)
                            RowLayout {
                                spacing: Theme.px(8)
                                Txt {
                                    font.weight: Font.Medium
                                    text: whoever.label
                                    Accessible.ignored: true
                                }
                                Tag {
                                    kind: "p"
                                    text: T.tr("Recommended")
                                    Accessible.ignored: true
                                }
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: whoever.hint
                                Accessible.ignored: true
                            }
                        }
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: oneCol.implicitHeight + Theme.px(28)
                        radius: Theme.px(18)
                        color: Theme.c2

                        ColumnLayout {
                            id: oneCol

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(14)
                            anchors.leftMargin: Theme.px(16)
                            anchors.rightMargin: Theme.px(16)
                            spacing: Theme.px(6)

                            Txt {
                                font.weight: Font.Medium
                                text: T.tr("Or someone goes in at once")
                            }
                            Txt {
                                Layout.fillWidth: true
                                Layout.bottomMargin: Theme.px(4)
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: T.tr("Without a password: you open it from here. Good for children or a TV in the living room.")
                            }
                            GridLayout {
                                Layout.fillWidth: true
                                columns: 2
                                columnSpacing: Theme.px(6)
                                rowSpacing: Theme.px(6)

                                Repeater {
                                    model: root.users

                                    delegate: Opt {
                                        id: person

                                        required property string modelData
                                        readonly property var at: Model.seatOfUser(modelData)

                                        Layout.fillWidth: true
                                        Layout.preferredWidth: 1
                                        compact: true
                                        surface: Theme.c1
                                        label: modelData
                                        hint: at ? (at.seat ? T.f("Already at {seat}", { seat: at.seat }) : T.tr("At the Main seat")) : T.tr("Free now")
                                        enabled: !at
                                        checked: root.who === modelData && !root.other
                                        onPicked: {
                                            root.other = false;
                                            root.who = modelData;
                                        }

                                        Avatar {
                                            user: person.modelData
                                            colour: person.at ? person.at.colour : 0
                                        }
                                        ColumnLayout {
                                            Layout.fillWidth: true
                                            spacing: 0
                                            Txt {
                                                font.weight: Font.Medium
                                                text: person.label
                                                Accessible.ignored: true
                                            }
                                            Txt {
                                                Layout.fillWidth: true
                                                style: "sub"
                                                elide: Text.ElideRight
                                                text: person.hint
                                                Accessible.ignored: true
                                            }
                                        }
                                    }
                                }
                            }
                            Txt {
                                visible: root.users.length === 0
                                style: "sub"
                                text: T.tr("Nobody is a seat user yet: add them in People.")
                            }
                        }
                    }

                    Btn {
                        Layout.leftMargin: -Theme.px(8)
                        visible: Service.admin && !root.other
                        kind: "ghost"
                        size: "sm"
                        icon: "person_add"
                        text: T.tr("An account not in the list…")
                        onClicked: {
                            root.other = true;
                            root.who = "";
                            otherField.input.forceActiveFocus();
                        }
                    }
                    Field {
                        id: otherField

                        Layout.fillWidth: true
                        visible: root.other
                        icon: "person"
                        label: T.tr("The account’s name")
                        hint: root.who && !root.users.includes(root.who) ? T.tr("It becomes a seat user, as in People.") : ""
                        text: root.other ? root.who : ""
                        onTextChanged: if (root.other)
                            root.who = text.trim().toLowerCase()
                    }
                }

                // 4 · name and more
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: root.step === 3
                    spacing: Theme.px(18)

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(6)
                        Txt {
                            font.weight: Font.Medium
                            text: T.tr("Name")
                        }
                        Field {
                            id: nameField

                            Layout.fillWidth: true
                            label: T.tr("Name")
                            text: root.name
                            onTextChanged: {
                                const t = text.toLowerCase().replace(/[^a-z0-9-]/g, "");
                                if (t !== text)
                                    text = t;
                                if (t !== root.name) {
                                    root.name = t;
                                    root.named = true;
                                }
                            }
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            wrapMode: Text.Wrap
                            text: root.named ? T.tr("Lowercase letters, digits and dashes.") : root.lastTime ? T.tr("Lowercase letters, digits and dashes. It is the name it had last time on this screen: change it as you like.") : T.tr("Lowercase letters, digits and dashes. Proposed from the screen: change it as you like.")
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(8)
                        Txt {
                            font.weight: Font.Medium
                            text: T.tr("Colour")
                        }
                        Flow {
                            id: colours

                            Layout.fillWidth: true
                            spacing: Theme.px(6)
                            Accessible.role: Accessible.Grouping
                            Accessible.name: T.tr("Colour")
                            Keys.onPressed: e => Radio.arrows(e, colours)

                            Repeater {
                                model: 16

                                delegate: Rectangle {
                                    id: sw

                                    required property int index
                                    readonly property int n: index + 1
                                    readonly property bool sel: root.colour === n
                                    readonly property bool used: root.usedColours.includes(n)
                                    readonly property color k: Theme.seat(n)

                                    width: Theme.px(32)
                                    height: width
                                    radius: Theme.px(11)
                                    color: Theme.alpha(k, sel ? 0.3 : 0.14)
                                    border.width: Theme.px(sel ? 2.5 : 1.5)
                                    border.color: Theme.alpha(k, sel ? 1 : 0.45)
                                    opacity: used && !sel ? 0.4 : 1
                                    scale: sel ? 1.08 : 1
                                    activeFocusOnTab: true
                                    Accessible.role: Accessible.RadioButton
                                    Accessible.name: used ? T.f("Colour {n}, already in use", { n: n }) : T.f("Colour {n}", { n: n })
                                    Accessible.checkable: true
                                    Accessible.checked: sel
                                    Accessible.onPressAction: root.colour = n
                                    Accessible.onToggleAction: root.colour = n
                                    Keys.onSpacePressed: root.colour = n

                                    Ring {
                                        anchors.margins: -Theme.px(3)
                                        radius: Theme.px(14)
                                    }
                                    Txt {
                                        anchors.centerIn: parent
                                        size: 12
                                        font.weight: Font.DemiBold
                                        color: sw.k
                                        text: sw.n
                                        Accessible.ignored: true
                                    }
                                    MouseArea {
                                        anchors.fill: parent
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: root.colour = sw.n
                                    }
                                }
                            }
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "sub"
                            wrapMode: Text.Wrap
                            text: T.tr("You see it on the chip, on the map of the screens and on the screen that shows while it starts. The colours follow your palette.")
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        visible: Service.audio !== null
                        spacing: Theme.px(16)

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: Theme.px(2)
                            Txt {
                                font.weight: Font.Medium
                                text: T.tr("Audio")
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: root.sinks.length ? T.f("The {screen} has speakers: the sound usually comes out there", { screen: Model.outputName(root.sinks[0]) }) : T.tr("These screens have no speakers: the seat’s sound goes to the headphones or speakers it has")
                            }
                        }
                        Seg {
                            Layout.preferredWidth: Theme.px(300)
                            visible: root.sinks.length > 0
                            label: T.tr("Audio")
                            value: root.audio
                            options: [
                                { value: "follow", label: T.tr("With the screen") },
                                { value: "main", label: T.tr("To the Main seat") }
                            ]
                            onPicked: v => root.audio = v
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        visible: Service.setups.length > 0
                        spacing: Theme.px(16)

                        ColumnLayout {
                            Layout.fillWidth: true
                            Layout.alignment: Qt.AlignTop
                            spacing: Theme.px(2)
                            Txt {
                                font.weight: Font.Medium
                                text: T.tr("Put it in a setup too")
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: T.tr("It will start with the others of that setup")
                            }
                        }
                        ColumnLayout {
                            Layout.preferredWidth: Theme.px(300)
                            Layout.fillWidth: false
                            spacing: Theme.px(4)

                            Rectangle {
                                Layout.fillWidth: true
                                implicitHeight: Theme.px(44)
                                radius: Theme.px(12)
                                color: "transparent"
                                border.width: setupFocus.activeFocus ? 2 : 1
                                border.color: setupFocus.activeFocus ? Theme.p : Theme.olv

                                Item {
                                    id: setupFocus

                                    anchors.fill: parent
                                    activeFocusOnTab: true
                                    Accessible.role: Accessible.ComboBox
                                    Accessible.name: T.tr("Put it in a setup too")
                                    Accessible.description: root.setup || T.tr("None")
                                    Accessible.expandable: true
                                    Accessible.expanded: root.setupsOpen
                                    Accessible.onPressAction: flip()
                                    Keys.onSpacePressed: flip()

                                    // the keyboard goes to the choice there is, and comes back here
                                    function flip(): void {
                                        root.setupsOpen = !root.setupsOpen;
                                        if (root.setupsOpen)
                                            setupRep.itemAt(setupRep.model.indexOf(root.setup)).forceActiveFocus();
                                    }
                                }
                                RowLayout {
                                    anchors.fill: parent
                                    anchors.leftMargin: Theme.px(16)
                                    anchors.rightMargin: Theme.px(12)
                                    Txt {
                                        Layout.fillWidth: true
                                        text: root.setup || T.tr("None")
                                        Accessible.ignored: true
                                    }
                                    Icon {
                                        name: root.setupsOpen ? "expand_less" : "expand_more"
                                        color: Theme.onv
                                    }
                                }
                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: root.setupsOpen = !root.setupsOpen
                                }
                            }
                            Rectangle {
                                Layout.fillWidth: true
                                visible: root.setupsOpen
                                implicitHeight: setupCol.implicitHeight + Theme.px(8)
                                radius: Theme.px(12)
                                color: Theme.c2

                                ColumnLayout {
                                    id: setupCol

                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.top: parent.top
                                    anchors.margins: Theme.px(4)
                                    spacing: 0
                                    Accessible.role: Accessible.Grouping
                                    Accessible.name: T.tr("Put it in a setup too")
                                    Keys.onPressed: e => Radio.arrows(e, setupCol, true)

                                    Repeater {
                                        id: setupRep

                                        model: [""].concat(Service.setups.map(u => u.name))

                                        delegate: Check {
                                            required property string modelData

                                            Layout.fillWidth: true
                                            radio: true
                                            label: modelData || T.tr("None")
                                            checked: root.setup === modelData
                                            onToggled: {
                                                root.setup = modelData;
                                                if (activeFocus)
                                                    setupFocus.forceActiveFocus();
                                                root.setupsOpen = false;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // 5 · summary
                ColumnLayout {
                    Layout.fillWidth: true
                    visible: root.step === 4
                    spacing: Theme.px(12)

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: recap.implicitHeight + Theme.px(12)
                        radius: Theme.px(20)
                        color: Theme.c2

                        ColumnLayout {
                            id: recap

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(6)
                            spacing: 0

                            Repeater {
                                model: {
                                    const rows = [
                                        ["desktop_windows", T.tr("Screens"), T.list(root.picked.map(o => Model.outputName(o))), 0],
                                        ["keyboard", T.tr("Devices"), T.list(root.found.map(f => {
                                            const d = Model.device(f.device);
                                            const note = f.whole ? T.tr("whole port") : Model.away(d);
                                            return (d ? Model.name(d) : f.name) + (note ? " (" + note + ")" : "");
                                        })), 1],
                                        ["person", T.tr("Who"), root.who ? T.f("{user}, goes in at once", { user: root.who }) : T.tr("Login screen"), 2],
                                        ["label", T.tr("Name"), T.f("{name} · colour {n}", { name: root.name, n: root.colour }), 3]
                                    ];
                                    if (Service.audio !== null)
                                        rows.push(["volume_up", T.tr("Audio"), !root.sinks.length ? T.tr("No speakers on the screen") : root.audio === "main" ? T.tr("To the Main seat") : T.f("The {screen}’s speakers", { screen: Model.outputName(root.sinks[0]) }), 3]);
                                    if (root.setup)
                                        rows.push(["dashboard", T.tr("Setup"), root.setup, 3]);
                                    return rows;
                                }

                                delegate: RowLayout {
                                    id: rr

                                    required property var modelData

                                    Layout.fillWidth: true
                                    Layout.margins: Theme.px(6)
                                    Layout.leftMargin: Theme.px(12)
                                    spacing: Theme.px(14)

                                    Icon {
                                        name: rr.modelData[0]
                                        color: Theme.onv
                                    }
                                    Txt {
                                        Layout.preferredWidth: Theme.px(120)
                                        style: "sub"
                                        size: 13
                                        text: rr.modelData[1]
                                    }
                                    Txt {
                                        Layout.fillWidth: true
                                        font.weight: Font.Medium
                                        wrapMode: Text.Wrap
                                        text: rr.modelData[2]
                                    }
                                    Btn {
                                        kind: "text"
                                        size: "sm"
                                        text: T.tr("Change")
                                        Accessible.name: T.f("Change: {what}", { what: rr.modelData[1] })
                                        onClicked: root.go(rr.modelData[3])
                                    }
                                }
                            }
                        }
                    }

                    Btn {
                        Layout.leftMargin: -Theme.px(8)
                        kind: "ghost"
                        size: "sm"
                        icon: "terminal"
                        text: root.showCmd ? T.tr("Hide the command") : T.tr("Show the equivalent command")
                        onClicked: root.showCmd = !root.showCmd
                    }
                    Rectangle {
                        Layout.fillWidth: true
                        visible: root.showCmd
                        implicitHeight: cmdRow.implicitHeight + Theme.px(24)
                        radius: Theme.px(14)
                        color: Theme.bg

                        RowLayout {
                            id: cmdRow

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(12)
                            anchors.leftMargin: Theme.px(14)
                            spacing: Theme.px(10)

                            Txt {
                                Layout.fillWidth: true
                                style: "mono"
                                color: Theme.on
                                wrapMode: Text.WrapAnywhere
                                lineHeight: 1.6
                                text: root.command
                            }
                            Btn {
                                Layout.alignment: Qt.AlignTop
                                kind: "ghost"
                                size: "sm"
                                icon: "content_copy"
                                tip: T.tr("Copy the command")
                                onClicked: {
                                    Quickshell.clipboardText = root.command;
                                    Notify.show(T.tr("Command copied"));
                                }
                            }
                        }
                    }
                }

                // 6 · the start
                ColumnLayout {
                    id: startCol

                    Layout.fillWidth: true
                    visible: root.step === 5
                    spacing: Theme.px(16)

                    readonly property var p: NewSeat.plan || ({ name: "", outputs: [], devices: [], user: "" })
                    readonly property string screen: p.outputs.length ? Model.outputNameOf(p.outputs[0]) : ""
                    // its devices that are off: they do not work yet
                    readonly property var off: p.devices.map(id => Model.device(id)).filter(d => Model.off(d))

                    Rectangle {
                        Layout.fillWidth: true
                        visible: NewSeat.done || NewSeat.error !== ""
                        Accessible.role: Accessible.AlertMessage
                        Accessible.name: endTitle.text
                        implicitHeight: endRow.implicitHeight + Theme.px(40)
                        radius: Theme.px(20)
                        color: NewSeat.error ? Theme.errc : Theme.okc

                        RowLayout {
                            id: endRow

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.margins: Theme.px(20)
                            spacing: Theme.px(18)

                            Icon {
                                name: NewSeat.error ? "error" : "check_circle"
                                fill: true
                                size: 40
                                color: NewSeat.error ? Theme.onerrc : Theme.onokc
                            }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: Theme.px(2)
                                Txt {
                                    id: endTitle

                                    style: "t2"
                                    Accessible.ignored: true
                                    color: NewSeat.error ? Theme.onerrc : Theme.onokc
                                    text: NewSeat.error ? T.f("{name} did not start", { name: startCol.p.name }) : T.f("{name} is ready", { name: startCol.p.name })
                                }
                                Txt {
                                    Layout.fillWidth: true
                                    size: 13
                                    wrapMode: Text.Wrap
                                    color: NewSeat.error ? Theme.onerrc : Theme.onokc
                                    text: {
                                        if (NewSeat.error)
                                            return NewSeat.error;
                                        const at = { user: startCol.p.user, screen: startCol.screen };
                                        if (!startCol.off.length)
                                            return at.user ? T.f("{user} is in, on the {screen}. Keyboard and mouse already work.", at) : T.f("On the {screen}, whoever sits there signs in with their account. Keyboard and mouse already work.", at);
                                        return (at.user ? T.f("{user} is in, on the {screen}.", at) : T.f("On the {screen}, whoever sits there signs in with their account.", at)) + " " + T.n("{devices} works once it is turned on.", "{devices} work once they are turned on.", startCol.off.length, { devices: T.list(startCol.off.map(d => Model.shortName(d))) });
                                    }
                                }
                            }
                        }
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: progCol.implicitHeight + Theme.px(12)
                        radius: Theme.px(20)
                        color: Theme.c2

                        ColumnLayout {
                            id: progCol

                            readonly property var p: startCol.p
                            readonly property string screen: startCol.screen

                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: Theme.px(6)
                            spacing: Theme.px(2)

                            Repeater {
                                model: [
                                    progCol.p.outputs.length > 1 ? T.f("{screens} go to the seat", { screens: T.list(progCol.p.outputs.map(o => Model.outputNameOf(o))) }) : T.f("{screen} goes to the seat", { screen: progCol.screen }),
                                    T.n("Device assigned: {devices}", "Devices assigned: {devices}", progCol.p.devices.length).replace("{devices}", T.list(progCol.p.devices.map(id => {
                                        const d = Model.device(id);
                                        return d ? Model.nameNow(d) : id;
                                    }))),
                                    T.f("Hyprland starts on the {screen}", { screen: progCol.screen }),
                                    progCol.p.user ? T.f("{user}’s session open", { user: progCol.p.user }) : T.tr("Login screen ready")
                                ]

                                delegate: RowLayout {
                                    id: ph

                                    required property string modelData
                                    required property int index
                                    readonly property bool done: index < NewSeat.phase
                                    readonly property bool cur: index === NewSeat.phase
                                    readonly property bool bad: cur && NewSeat.error !== ""

                                    Layout.fillWidth: true
                                    Layout.margins: Theme.px(10)
                                    Layout.leftMargin: Theme.px(12)
                                    Layout.rightMargin: Theme.px(12)
                                    spacing: Theme.px(14)
                                    Accessible.role: Accessible.StaticText
                                    Accessible.name: modelData + (done ? ", " + T.tr("done") : cur && !bad ? ", " + T.tr("current step") : "")

                                    Item {
                                        implicitWidth: Theme.px(22)
                                        implicitHeight: Theme.px(22)
                                        Icon {
                                            anchors.centerIn: parent
                                            visible: !ph.cur || ph.bad
                                            name: ph.bad ? "error" : ph.done ? "check_circle" : "radio_button_unchecked"
                                            fill: ph.done || ph.bad
                                            size: 22
                                            color: ph.bad ? Theme.err : ph.done ? Theme.ok : Theme.ol
                                        }
                                        Spinner {
                                            anchors.centerIn: parent
                                            visible: ph.cur && !ph.bad
                                        }
                                    }
                                    Txt {
                                        Layout.fillWidth: true
                                        font.weight: ph.done || ph.cur ? Font.Medium : Font.Normal
                                        color: ph.done || ph.cur ? Theme.on : Theme.onv
                                        text: ph.modelData
                                        Accessible.ignored: true
                                    }
                                    Txt {
                                        style: "sub"
                                        text: ph.done ? root.secs(NewSeat.took[ph.index]) : ""
                                    }
                                }
                            }
                        }
                    }

                    Txt {
                        Layout.fillWidth: true
                        visible: NewSeat.going
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: T.tr("You can close: the seat goes on starting and you will see it in the panel.")
                    }
                }
            }
        }

        // ---- the buttons ----
        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Theme.px(16)
            Layout.leftMargin: Theme.px(24)
            Layout.rightMargin: Theme.px(24)
            Layout.bottomMargin: Theme.px(22)
            spacing: Theme.px(10)

            Btn {
                visible: (root.step > 0 && root.step < 5) || (root.step === 5 && NewSeat.error !== "")
                kind: "ghost"
                icon: "arrow_back"
                text: T.tr("Back")
                onClicked: root.go(root.step === 5 ? 4 : root.step - 1)
            }
            Txt {
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignRight
                style: "sub"
                wrapMode: Text.Wrap
                text: root.step < 5 ? root.why : ""
            }
            Btn {
                visible: root.step === 5 && NewSeat.going
                kind: "ghost"
                text: T.tr("Close")
                onClicked: Nav.dialog = ""
            }
            Btn {
                visible: root.step === 5 && NewSeat.done
                kind: "out"
                text: T.tr("Make another")
                onClicked: root.again()
            }
            Btn {
                visible: root.step === 5 && NewSeat.done
                kind: "fill"
                text: T.tr("Done")
                onClicked: Nav.dialog = ""
            }
            Btn {
                visible: root.step === 5 && NewSeat.error !== ""
                kind: "fill"
                icon: "refresh"
                text: T.tr("Try again")
                onClicked: root.start()
            }
            Btn {
                visible: root.step < 5
                kind: "fill"
                enabled: root.why === ""
                text: root.step === 4 ? T.tr("Start") : T.tr("Next")
                trailing: root.step === 4 ? "play_arrow" : "arrow_forward"
                onClicked: root.enter()
            }
        }
    }

    More {
        view: flick
    }

    function tileSize(o: var): var {
        const px = o && o.mode ? o.mode.split("x").map(Number) : [1920, 1080];
        const w = Theme.px(px[0] >= 3840 ? 118 : px[0] >= 2560 ? (px[1] >= 1600 ? 96 : 104) : 92);
        return [w, Math.round(w * px[1] / px[0])];
    }

    // a choice of the steps: a radio, then what it is
    component Opt: Rectangle {
        id: opt

        property bool checked: false
        property bool compact: false
        property color surface: Theme.c2
        property string label    // what it is and the words below, for screen readers
        property string hint
        default property alias content: optRow.data
        signal picked

        implicitHeight: optRow.implicitHeight + Theme.px(compact ? 20 : 28)
        radius: Theme.px(18)
        color: checked ? Theme.mix(Theme.p, surface, 0.12) : optHover.hovered && enabled ? Theme.c3 : surface
        border.width: checked ? Theme.px(2) : 0
        border.color: Theme.p
        opacity: enabled ? 1 : 0.5
        activeFocusOnTab: enabled
        Accessible.role: Accessible.RadioButton
        Accessible.name: label
        Accessible.description: hint
        Accessible.checkable: true
        Accessible.checked: checked
        Accessible.onPressAction: opt.picked()
        Accessible.onToggleAction: opt.picked()
        Keys.onSpacePressed: if (enabled)
            opt.picked()

        Ring {
            radius: parent.radius + Theme.px(4)
        }

        HoverHandler {
            id: optHover

            cursorShape: opt.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        }
        TapHandler {
            enabled: opt.enabled
            onTapped: opt.picked()
        }

        RowLayout {
            id: optRow

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            anchors.leftMargin: Theme.px(opt.compact ? 12 : 16)
            anchors.rightMargin: Theme.px(opt.compact ? 12 : 16)
            spacing: Theme.px(opt.compact ? 12 : 14)

            Rectangle {
                implicitWidth: Theme.px(20)
                implicitHeight: Theme.px(20)
                radius: width / 2
                color: "transparent"
                border.width: Theme.px(2)
                border.color: opt.checked ? Theme.p : Theme.ol

                Rectangle {
                    anchors.centerIn: parent
                    visible: opt.checked
                    width: Theme.px(10)
                    height: width
                    radius: width / 2
                    color: Theme.p
                }
            }
        }
    }
}
