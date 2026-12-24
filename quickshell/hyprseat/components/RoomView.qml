pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import qs.services

// The room: the computer's screens drawn to scale where the desktop has them (Hyprland's x, y,
// width and height), a lent one where the desktop last had it (Room), one the desktop never had
// to the right, four a row. A seat's screens are in its colour with its number; its name and who sits
// there are on its largest. A lent screen nobody uses is dashed: free. A seat waiting for its
// screen is dashed in the warning colour. Someone else's seat, to one who is not an admin, is a
// screen with its number, name and whether it is free. `selected` (a seat's number, 0 the free
// screens, -1 none) lights that seat and dims the rest; `mini` draws only the numbers, a strip
// above the list.
Rectangle {
    id: root

    property int selected: -1
    property bool mini: false
    readonly property bool admin: Service.admin

    signal picked(int number)

    // the strip, or as tall as the room needs at this width, between 180 and 300
    implicitHeight: {
        if (mini)
            return Theme.px(220);
        const p = placed;
        if (!p.length || width <= 0)
            return Theme.px(300);
        const sx = Math.max(...p.map(s => s.x + s.w)) - Math.min(...p.map(s => s.x));
        const sy = Math.max(...p.map(s => s.y + s.h)) - Math.min(...p.map(s => s.y));
        return Math.max(Theme.px(180), Math.min(Theme.px(300), sy * (width - 2 * pad) / sx + 2 * pad + under));
    }
    radius: Theme.rl
    color: Theme.c1
    clip: true
    Accessible.role: Accessible.Grouping
    Accessible.name: T.tr("Room")

    // one the desktop never had: its shape, in a 1920 × 1080 place
    function shape(o: var): var {
        const m = o && o.mode ? o.mode.split("x").map(Number) : [];
        if (m.length !== 2 || !(m[0] > 0) || !(m[1] > 0))
            return [1920, 1080];
        return m[0] / m[1] >= 16 / 9 ? [1920, Math.round(1920 * m[1] / m[0])] : [Math.round(1080 * m[0] / m[1]), 1080];
    }

    // every screen: the main seat's, each seat's (one, unnamed, for a seat whose screens are not
    // told), the free ones
    readonly property var screens: {
        const list = [];
        const add = (o, name, num, colour, seat, free) => list.push({
                o: o,
                name: name,
                num: num,
                colour: colour,
                seat: seat,
                free: free,
                at: name ? Room.at(name) : null,
                shape: root.shape(o)
            });
        const mains = Service.outputs.filter(o => o.connected && !o.seat && o.enabled);
        for (const o of mains)
            add(o, o.name, 1, 1, null, false);
        if (!mains.length)
            add(null, "", 1, 1, null, false);
        for (const s of Model.seats) {
            const outs = s.hidden ? [] : s.outputs;
            for (const n of outs)
                add(Model.output(n), n, s.number, s.colour, s, false);
            if (!outs.length)
                add(null, "", s.number, s.colour, s, false);
        }
        for (const o of Service.outputs.filter(o => o.connected && !o.seat && !o.enabled))
            add(o, o.name, 0, 1, null, true);
        return list;
    }

    // placed: the known where they are, the others to the right of them, four a row; each seat's
    // largest carries its words
    readonly property var placed: {
        const known = screens.filter(s => s.at);
        const right = known.length ? Math.max(...known.map(s => s.at[0] + s.at[2])) + 160 : 0;
        const top = known.length ? Math.min(...known.map(s => s.at[1])) : 0;
        let i = 0;
        const out = screens.map(s => {
            if (s.at)
                return Object.assign({}, s, { x: s.at[0], y: s.at[1], w: s.at[2], h: s.at[3] });
            const col = i % 4, row = Math.floor(i++ / 4);
            return Object.assign({}, s, { x: right + col * 2080, y: top + row * 1240, w: s.shape[0], h: s.shape[1] });
        });
        const largest = {};
        out.forEach((s, j) => {
            const b = largest[s.num];
            if (b === undefined || s.w * s.h > out[b].w * out[b].h)
                largest[s.num] = j;
        });
        return out.map((s, j) => Object.assign(s, { first: s.free || largest[s.num] === j }));
    }

    readonly property real pad: Theme.px(mini ? 18 : 34)
    readonly property real under: mini ? 0 : Theme.px(12)
    readonly property var frame: {
        const p = placed;
        if (!p.length || width <= 0 || height <= 0)
            return { k: 0, ox: 0, oy: 0, minx: 0, miny: 0 };
        const minx = Math.min(...p.map(s => s.x)), maxx = Math.max(...p.map(s => s.x + s.w));
        const miny = Math.min(...p.map(s => s.y)), maxy = Math.max(...p.map(s => s.y + s.h));
        const k = Math.min((width - 2 * pad) / (maxx - minx), (height - 2 * pad - under) / (maxy - miny));
        return {
            k: k,
            minx: minx,
            miny: miny,
            ox: (width - (maxx - minx) * k) / 2,
            oy: (height - under - (maxy - miny) * k) / 2
        };
    }

    // the stands under the screens with nothing under them: a monitor's foot, a television's, a
    // laptop's keyboard; none under a projector's picture
    Repeater {
        model: root.mini ? [] : root.placed.filter(s => {
            const kind = Model.outputKind(s.o);
            return kind !== "projector" && !root.placed.some(o => o !== s && o.y >= s.y + s.h - 1 && o.y <= s.y + s.h + 400 && o.x < s.x + s.w && o.x + o.w > s.x);
        })

        delegate: Item {
            id: stand

            required property var modelData
            readonly property string kind: Model.outputKind(modelData.o)
            readonly property real bx: root.frame.ox + (modelData.x - root.frame.minx) * root.frame.k + Theme.px(3)
            readonly property real bw: Math.max(0, modelData.w * root.frame.k - Theme.px(6))

            x: kind === "laptop" ? bx - Theme.px(8) : bx
            y: root.frame.oy + (modelData.y - root.frame.miny + modelData.h) * root.frame.k - Theme.px(3) + (kind === "laptop" ? 1 : 0)
            width: kind === "laptop" ? bw + Theme.px(16) : bw
            height: Theme.px(10)
            opacity: root.selected >= 0 && root.selected !== modelData.num ? 0.4 : 1

            // a laptop's keyboard
            Rectangle {
                visible: stand.kind === "laptop"
                width: parent.width
                height: Theme.px(6)
                radius: Theme.px(3)
                color: Theme.c3
            }
            // a monitor's neck
            Rectangle {
                visible: stand.kind === "monitor"
                anchors.horizontalCenter: parent.horizontalCenter
                width: Theme.px(8)
                height: Theme.px(7)
                color: Theme.c3
            }
            // its foot, or a television's
            Rectangle {
                visible: stand.kind !== "laptop"
                x: parent.width * (stand.kind === "tv" ? 0.14 : 0.32)
                y: stand.kind === "tv" ? Theme.px(2) : Theme.px(7)
                width: parent.width * (stand.kind === "tv" ? 0.72 : 0.36)
                height: Theme.px(3)
                radius: height / 2
                color: Theme.c3
            }
        }
    }

    Repeater {
        model: root.placed

        delegate: Item {
            id: scr

            required property var modelData
            readonly property var m: modelData
            readonly property var s: m.seat
            // someone else's, to one who is not an admin: only whether it is free
            readonly property bool veiled: !!s && !!s.hidden
            readonly property bool free: m.free
            readonly property bool gone: !!s && !veiled && s.view === "waiting"
            readonly property bool own: !!s && s.seat === Service.mySeat
            readonly property bool hot: root.selected === m.num
            readonly property color k: Theme.seat(m.colour)
            // its words, on the seat's largest: the name by the number on a short one, the name and
            // who at the bottom on a taller one
            readonly property bool labels: m.first && !root.mini && width >= Theme.px(64)
            readonly property bool tall: height >= Theme.px(72)
            readonly property string label: free ? T.tr("Free") : m.num === 1 ? T.tr("Main") : s.seat
            readonly property string sub: {
                if (free)
                    return root.admin ? T.tr("lent") : "";
                if (m.num === 1)
                    return Service.onMain ? T.tr("you") : T.p("feminine", "In use");
                if (veiled)
                    return s.state === "greeter" ? T.p("feminine", "Free") : T.p("feminine", "In use");
                if (gone)
                    return T.tr("unplugged");
                if (own && !root.admin)
                    return T.tr("you");
                return s.user || (s.view === "login" ? T.p("feminine", "Free") : "");
            }
            readonly property var mark: {
                if (!s || veiled)
                    return null;
                switch (s.view) {
                case "waiting":
                    return { icon: "hourglass_empty", color: Theme.warn };
                case "error":
                    return { icon: "error", color: Theme.err };
                case "stopping":
                    return { icon: "timer", color: Theme.warn };
                case "locked":
                    return root.admin ? { icon: "lock", color: Theme.onv } : null;
                }
                return null;
            }

            function pick(): void {
                root.picked(scr.hot ? -1 : scr.m.num);
            }

            x: root.frame.ox + (m.x - root.frame.minx) * root.frame.k + Theme.px(3)
            y: root.frame.oy + (m.y - root.frame.miny) * root.frame.k + Theme.px(3) - (hot ? Theme.px(2) : 0)
            width: Math.max(0, m.w * root.frame.k - Theme.px(6))
            height: Math.max(0, m.h * root.frame.k - Theme.px(6))
            opacity: root.selected >= 0 && !hot ? 0.4 : 1
            activeFocusOnTab: true
            Accessible.role: Accessible.Button
            Accessible.name: [m.num > 0 ? T.f("Seat {n}", { n: m.num }) : "", label, sub, root.admin || own || m.num === 1 && Service.onMain ? (m.o ? Model.outputName(m.o) : "") : ""].filter(x => x).join(", ")
            Accessible.checkable: true
            Accessible.checked: hot
            Accessible.onPressAction: pick()
            Keys.onSpacePressed: pick()
            Keys.onReturnPressed: pick()

            Behavior on opacity {
                NumberAnimation {
                    duration: Theme.d1
                }
            }
            Behavior on y {
                NumberAnimation {
                    duration: Theme.d1
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.spring
                }
            }

            // lit: a halo in its colour
            Rectangle {
                anchors.fill: parent
                anchors.margins: -Theme.px(4)
                visible: scr.hot && !scr.free && !scr.gone
                radius: Theme.rs + Theme.px(4)
                color: "transparent"
                border.width: Theme.px(4)
                border.color: Theme.alpha(scr.k, 0.3)
            }
            Rectangle {
                anchors.fill: parent
                radius: Theme.rs
                color: scr.free || scr.gone ? "transparent" : Theme.mix(scr.k, Theme.c2, 0.14)
                border.width: scr.free || scr.gone ? 0 : Theme.px(2)
                border.color: scr.hot ? scr.k : Theme.alpha(scr.k, 0.6)
            }
            // free, or its seat waiting for it: dashed
            Shape {
                anchors.fill: parent
                visible: scr.free || scr.gone
                preferredRendererType: Shape.CurveRenderer

                ShapePath {
                    strokeColor: scr.gone ? Theme.warn : Theme.ol
                    strokeWidth: Math.max(1, Theme.px(1.5))
                    strokeStyle: ShapePath.DashLine
                    dashPattern: [3, 2.5]
                    fillColor: "transparent"

                    PathRectangle {
                        x: 0.75
                        y: 0.75
                        width: scr.width - 1.5
                        height: scr.height - 1.5
                        radius: Theme.rs
                    }
                }
            }
            // focused from the keyboard
            Rectangle {
                anchors.fill: parent
                anchors.margins: -Theme.px(3)
                visible: scr.activeFocus
                radius: Theme.rs + Theme.px(3)
                color: "transparent"
                border.width: Theme.px(2)
                border.color: Theme.p
            }

            SeatChip {
                id: chip

                x: root.mini ? Theme.px(4) : Theme.px(8)
                y: root.mini ? Theme.px(4) : Theme.px(8)
                visible: !scr.free && scr.width >= Theme.px(26) && scr.height >= Theme.px(26)
                size: "s"
                number: scr.m.num
                colour: scr.m.colour
                Accessible.ignored: true
            }
            Icon {
                id: mark

                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(8)
                visible: !!scr.mark && !root.mini && scr.width >= Theme.px(64)
                name: scr.mark ? scr.mark.icon : ""
                size: 17
                color: scr.mark ? scr.mark.color : Theme.onv
            }
            Txt {
                x: scr.free ? Theme.px(10) : chip.x + chip.width + Theme.px(6)
                anchors.verticalCenter: chip.verticalCenter
                width: parent.width - x - Theme.px(8) - (mark.visible ? mark.width + Theme.px(4) : 0)
                visible: scr.labels && !scr.tall && scr.height >= Theme.px(30)
                size: 12.5
                font.weight: Font.DemiBold
                text: scr.label
                Accessible.ignored: true
            }
            Column {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: Theme.px(10)
                anchors.bottomMargin: Theme.px(8)
                visible: scr.labels && scr.tall

                Txt {
                    width: parent.width
                    size: 12.5
                    font.weight: Font.DemiBold
                    text: scr.label
                    Accessible.ignored: true
                }
                Txt {
                    width: parent.width
                    visible: text !== ""
                    size: 12
                    color: scr.gone ? Theme.warn : Theme.onv
                    text: scr.sub
                    Accessible.ignored: true
                }
            }

            HoverHandler {
                id: hover

                cursorShape: Qt.PointingHandCursor
            }
            TapHandler {
                onTapped: scr.pick()
            }
            Tip {
                text: scr.Accessible.name
                shown: hover.hovered
            }
        }
    }
}
