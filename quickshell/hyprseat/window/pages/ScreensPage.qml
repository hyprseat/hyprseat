pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The screens: a map of them all, each drawn to its resolution's size and shape in its seat's
// colour (dashed when free), the one chosen in detail (whose it is, lend or take back, where
// its audio goes), and the outputs with nothing plugged in.
Page {
    id: page

    readonly property var connected: Service.outputs.filter(o => o.connected)
    readonly property var empty: Service.outputs.filter(o => !o.connected)
    readonly property var lentFree: connected.filter(o => !o.seat && !o.enabled)
    property string chosen: Nav.focus && Service.outputs.some(o => o.name === Nav.focus) ? Nav.focus : ""
    readonly property var cur: Model.output(chosen) || connected.find(o => o.seat) || connected[0] || null
    readonly property bool admin: Service.admin
    property bool emptyOpen: false
    // the screens are drawn standing on one line: the tallest sets it
    readonly property real tallest: Math.max(0, ...connected.map(o => tileSize(o)[1]))

    // a screen's drawing: its width by its resolution, its height by its shape
    function tileSize(o: var): var {
        const px = o && o.mode ? o.mode.split("x").map(Number) : [1920, 1080];
        const w = Theme.px(Math.max(110, Math.min(170, 128 + (px[0] - 1920) * 0.021)));
        return [w, Math.round(w * px[1] / px[0])];
    }

    // whose: the main seat (your desktop), a seat, or nobody (lent and free)
    function holder(o: var): var {
        return o && o.seat ? Model.seat(o.seat) : null;
    }
    function colourOf(o: var): color {
        const s = holder(o);
        return s ? Theme.seat(s.colour) : o && o.enabled ? Theme.seat(1) : Theme.ol;
    }
    function whoLine(o: var): string {
        const s = holder(o);
        const off = (Service.dpms[o.name] || "On") === "Off";
        const who = s ? (s.hidden ? s.seat : s.seat + " · " + (s.user || T.tr("login"))) : o.enabled ? T.tr("Main") : T.tr("free");
        return off ? T.f("{who} · off", { who: who }) : who;
    }

    title: T.tr("Screens")
    summary: {
        const parts = [T.n("{n} connected", "{n} connected", connected.length)];
        if (lentFree.length)
            parts.push(T.n("{n} free, lent by your desktop", "{n} free, lent by your desktop", lentFree.length));
        return parts.join(" · ");
    }
    actions: [
        Btn {
            kind: "out"
            icon: "visibility"
            text: T.tr("Show on all")
            onClicked: {
                Overlay.flash();
                for (const s of Model.seats)
                    if (s.outputs.length)
                        Service.act("show", { output: s.outputs[0] });
                // and the free ones, lit a moment with their names
                if (page.admin)
                    for (const o of Service.outputs)
                        if (o.connected && !o.enabled && !o.seat)
                            Service.act("show", { output: o.name });
            }
        }
    ]

    // ---- the map ----
    Card {
        Layout.fillWidth: true
        radius: Theme.px(24)
        implicitHeight: map.implicitHeight + Theme.px(44)
        Accessible.name: T.tr("Map of the screens")

        Flow {
            id: map

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(22)
            spacing: Theme.px(16)

            Repeater {
                model: page.connected

                delegate: Rectangle {
                    id: tile

                    required property var modelData
                    readonly property var o: modelData
                    readonly property var s: page.holder(o)
                    readonly property bool sel: page.cur && page.cur.name === o.name
                    readonly property bool off: (Service.dpms[o.name] || "On") === "Off"
                    readonly property real w: page.tileSize(o)[0]
                    readonly property real h: page.tileSize(o)[1]
                    readonly property color k: page.colourOf(o)

                    width: w + Theme.px(12)
                    height: tileCol.implicitHeight + Theme.px(12) + page.tallest - h
                    radius: Theme.px(18)
                    color: sel ? Theme.c3 : tileHover.hovered ? Theme.alpha(Theme.on, 0.04) : "transparent"
                    activeFocusOnTab: true
                    Accessible.role: Accessible.Button
                    Accessible.name: Model.outputName(o) + ", " + page.whoLine(o)
                    Accessible.checked: sel
                    Keys.onSpacePressed: page.chosen = o.name
                    Keys.onReturnPressed: page.chosen = o.name

                    Behavior on color {
                        ColorAnimation {
                            duration: Theme.d1
                        }
                    }
                    HoverHandler {
                        id: tileHover
                    }
                    TapHandler {
                        onTapped: page.chosen = tile.o.name
                    }

                    ColumnLayout {
                        id: tileCol

                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.top: parent.top
                        anchors.topMargin: Theme.px(6) + page.tallest - tile.h
                        width: tile.w
                        spacing: Theme.px(6)

                        // the screen, drawn
                        Rectangle {
                            Layout.preferredWidth: tile.w
                            Layout.preferredHeight: tile.h
                            radius: Theme.px(10)
                            color: tile.s || tile.o.enabled ? Theme.mix(tile.k, Theme.c2, tile.off ? 0.06 : 0.14) : Theme.c2
                            border.width: tile.s || tile.o.enabled ? Theme.px(2) : 0
                            border.color: Theme.alpha(tile.k, tile.off ? 0.35 : 0.7)

                            // free: dashed
                            Canvas {
                                anchors.fill: parent
                                visible: !tile.s && !tile.o.enabled
                                onPaint: {
                                    const c = getContext("2d");
                                    c.reset();
                                    c.strokeStyle = Theme.ol;
                                    c.lineWidth = Theme.px(2);
                                    c.setLineDash([3, 2]);
                                    const r = Theme.px(10), w = width - 2, h = height - 2;
                                    c.beginPath();
                                    c.roundedRect(1, 1, w, h, r, r);
                                    c.stroke();
                                }
                            }
                            Icon {
                                anchors.centerIn: parent
                                name: Model.outputIcon(tile.o)
                                size: 22
                                color: tile.s || tile.o.enabled ? tile.k : Theme.onv
                                opacity: 0.85
                            }
                            SeatChip {
                                visible: !!tile.s || tile.o.enabled
                                x: Theme.px(6)
                                y: Theme.px(6)
                                size: "s"
                                number: tile.s ? tile.s.number : 1
                                colour: tile.s ? tile.s.colour : 1
                            }
                        }
                        Txt {
                            Layout.fillWidth: true
                            horizontalAlignment: Text.AlignHCenter
                            size: 12.5
                            font.weight: Font.Medium
                            text: Model.outputName(tile.o)
                        }
                        Txt {
                            Layout.fillWidth: true
                            Layout.bottomMargin: Theme.px(4)
                            horizontalAlignment: Text.AlignHCenter
                            style: "sub"
                            text: page.whoLine(tile.o)
                        }
                    }
                }
            }
        }
    }

    // ---- the one chosen ----
    Card {
        id: detail

        readonly property var o: page.cur
        readonly property var s: page.holder(o)
        readonly property bool off: !!o && (Service.dpms[o.name] || "On") === "Off"
        readonly property var route: o ? (Service.audio || []).find(a => a.output === o.name) || null : null
        readonly property var px: o && o.mode ? o.mode.split("x").map(Number) : [16, 9]

        Layout.fillWidth: true
        visible: !!o
        radius: Theme.px(24)
        implicitHeight: detRow.implicitHeight + Theme.px(40)

        RowLayout {
            id: detRow

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(20)
            spacing: Theme.px(20)

            Rectangle {
                Layout.alignment: Qt.AlignTop
                Layout.preferredWidth: Theme.px(96)
                Layout.preferredHeight: Math.round(Theme.px(96) * detail.px[1] / detail.px[0])
                radius: Theme.px(14)
                color: Theme.mix(page.colourOf(detail.o), Theme.c2, 0.14)
                border.width: Theme.px(2)
                border.color: Theme.alpha(page.colourOf(detail.o), 0.65)

                Icon {
                    anchors.centerIn: parent
                    name: Model.outputIcon(detail.o)
                    size: 34
                    color: detail.s || (detail.o && detail.o.enabled) ? page.colourOf(detail.o) : Theme.onv
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.px(14)

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: Theme.px(2)
                    Txt {
                        Layout.fillWidth: true
                        style: "t2"
                        text: Model.outputName(detail.o)
                    }
                    RowLayout {
                        spacing: Theme.px(10)
                        Txt {
                            style: "mono"
                            color: Theme.onv
                            text: detail.o ? detail.o.name : ""
                        }
                        Txt {
                            style: "sub"
                            text: Model.resolution(detail.o)
                        }
                    }
                }

                Rectangle {
                    Layout.fillWidth: true
                    Layout.maximumWidth: Theme.px(560)
                    implicitHeight: whoRow.implicitHeight + Theme.px(24)
                    radius: Theme.px(16)
                    color: Theme.c2

                    RowLayout {
                        id: whoRow

                        anchors.fill: parent
                        anchors.margins: Theme.px(12)
                        anchors.leftMargin: Theme.px(14)
                        spacing: Theme.px(10)

                        SeatChip {
                            visible: !!detail.s || (!!detail.o && detail.o.enabled)
                            number: detail.s ? detail.s.number : 1
                            colour: detail.s ? detail.s.colour : 1
                        }
                        Icon {
                            visible: !detail.s && !!detail.o && !detail.o.enabled
                            name: "check_circle"
                            color: Theme.ok
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            Txt {
                                Layout.fillWidth: true
                                font.weight: Font.Medium
                                text: detail.s ? T.f("Of the seat {seat}", { seat: detail.s.seat }) : detail.o && detail.o.enabled ? T.tr("On your desktop") : T.tr("Free")
                            }
                            Txt {
                                Layout.fillWidth: true
                                style: "sub"
                                wrapMode: Text.Wrap
                                text: {
                                    if (detail.s)
                                        return detail.off ? T.tr("Off: the seat stays on and finds it on again") : T.f("{who} is using it", { who: detail.s.hidden ? detail.s.seat : detail.s.user || T.tr("The login screen") });
                                    if (detail.o && detail.o.enabled && Model.lastScreen(detail.o))
                                        return T.tr("Your only screen: the Main seat keeps at least one");
                                    return detail.o && detail.o.enabled ? T.tr("Lend it and a seat can use it") : T.tr("Lent by your desktop: a seat can take it");
                                }
                            }
                        }
                        Btn {
                            visible: page.admin && Service.onMain && !detail.s && !!detail.o
                            kind: "tonal"
                            size: "sm"
                            text: detail.o && detail.o.enabled ? T.tr("Lend…") : T.tr("Take back")
                            enabled: !(detail.o && detail.o.enabled && Model.lastScreen(detail.o))
                            onClicked: detail.o.enabled ? Nav.ask("lend", { output: detail.o.name }) : Actions.reclaim(detail.o.name)
                        }
                        Btn {
                            visible: page.admin && !detail.s && !!detail.o && !detail.o.enabled
                            kind: "ghost"
                            size: "sm"
                            icon: "add"
                            text: T.tr("New seat")
                            onClicked: Nav.open("new-seat", detail.o.name)
                        }
                    }
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    visible: !!detail.s && detail.route !== null
                    spacing: Theme.px(6)

                    Txt {
                        font.weight: Font.Medium
                        text: T.tr("Its audio")
                    }
                    Seg {
                        Layout.fillWidth: true
                        Layout.maximumWidth: Theme.px(460)
                        enabled: page.admin
                        label: T.tr("Audio of the screen")
                        value: detail.route && detail.route.detached && detail.route.to === "seat0" ? "main" : "follow"
                        options: [
                            { value: "follow", label: T.f("With the screen, to {seat}", { seat: detail.s ? detail.s.seat : "" }) },
                            { value: "main", label: T.tr("On the main seat") }
                        ]
                        onPicked: v => Service.act("audio", v === "main" ? { output: detail.o.name, to: "seat0" } : { output: detail.o.name })
                    }
                }
            }

            Btn {
                Layout.alignment: Qt.AlignTop
                kind: "out"
                size: "sm"
                icon: "visibility"
                text: T.tr("Show")
                // a free one too: the service lights it a moment with its name (admins)
                visible: !!detail.s || (!!detail.o && (detail.o.enabled || page.admin))
                onClicked: detail.o.enabled && !detail.s ? Overlay.flash() : Service.act("show", { output: detail.o.name })
            }
        }
    }

    // ---- outputs with nothing plugged in ----
    Rectangle {
        Layout.fillWidth: true
        visible: page.empty.length > 0
        implicitHeight: emptyCol.implicitHeight
        radius: Theme.px(20)
        color: "transparent"
        border.width: 1
        border.color: Theme.olv

        ColumnLayout {
            id: emptyCol

            anchors.left: parent.left
            anchors.right: parent.right
            spacing: 0

            Item {
                Layout.fillWidth: true
                implicitHeight: Theme.px(48)
                activeFocusOnTab: true
                Accessible.role: Accessible.Button
                Accessible.name: T.f("Outputs without a screen: {n}", { n: page.empty.length })
                Keys.onSpacePressed: page.emptyOpen = !page.emptyOpen

                RowLayout {
                    anchors.verticalCenter: parent.verticalCenter
                    x: Theme.px(16)
                    spacing: Theme.px(8)
                    Icon {
                        name: page.emptyOpen ? "expand_less" : "expand_more"
                        color: Theme.onv
                    }
                    Txt {
                        color: Theme.onv
                        font.weight: Font.Medium
                        text: T.f("Outputs without a screen: {n}", { n: page.empty.length })
                    }
                }
                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: page.emptyOpen = !page.emptyOpen
                }
            }
            Flow {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.px(16)
                Layout.rightMargin: Theme.px(16)
                Layout.bottomMargin: Theme.px(16)
                visible: page.emptyOpen
                spacing: Theme.px(8)

                Repeater {
                    model: page.empty

                    delegate: Tag {
                        required property var modelData

                        mono: true
                        text: modelData.name
                    }
                }
                Txt {
                    style: "sub"
                    height: Theme.px(26)
                    verticalAlignment: Text.AlignVCenter
                    text: T.tr("A screen plugged in here shows up on your desktop.")
                }
            }
        }
    }
}
