pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.components
import qs.services

// Where a seat's screens go on its desktop (`layout`): dragged on a plan, turned, at a resolution.
// Hyprseat keeps it and puts it in the desktop of whoever is signed in there; a screen their own
// Hyprland configuration places is theirs, and shows locked. For admins and the seat's own user.
// Layout units: a screen's mode divided by its scale, as Hyprland places them.
Page {
    id: page

    readonly property string seat: Nav.seat
    readonly property var s: Service.seats.find(x => x.seat === seat) || null
    readonly property bool mine: !!s && s.seat === Service.mySeat
    readonly property bool can: Service.admin || mine
    // the daemon's answer: {seat, saved, screens, live, configured, known}
    property var lay: null
    // the screens as edited: {id, name, kind, modes: {"WxH": [hz...]}, order, best, res, hz,
    // scale, rot, flip, x, y, locked, unplugged}; `orig` as they were
    property var list: []
    property var orig: []
    property string sel: ""
    property bool busy: false
    property bool applied: false
    // the plan's scale and origin, kept still while a screen is dragged
    property var view: ({ k: 0.1, ox: 0, oy: 0 })
    property string dragging: ""

    readonly property var cur: list.find(x => x.id === sel) || list[0] || null
    readonly property var both: overlaps(list)
    readonly property bool clean: JSON.stringify(list) === JSON.stringify(orig)
    readonly property string user: s ? s.user || "" : ""

    title: ""
    summary: ""

    function reload(): void {
        if (!seat)
            return;
        Service.ask("layout", { seat: seat }, a => {
            if (!a.ok || !a.layout)
                return;
            page.lay = a.layout;
            // an edit in progress stays; the plan follows the desktop otherwise
            if (page.clean || !page.list.length) {
                const l = page.build(a.layout);
                page.list = l;
                page.orig = JSON.parse(JSON.stringify(l));
                if (!l.find(x => x.id === page.sel))
                    page.sel = l.length ? (l.find(x => !x.locked && !x.unplugged) || l[0]).id : "";
                page.fit();
            }
        });
    }

    Component.onCompleted: reload()
    onSeatChanged: reload()
    Connections {
        target: Service
        function onLayoutsChanged(): void {
            page.reload();
        }
    }

    // ---- the model ----
    function size(m: string): var {
        const wh = m.split("@")[0].split("x").map(Number);
        return wh.length === 2 && wh[0] > 0 && wh[1] > 0 ? wh : [1920, 1080];
    }
    function hz(m: string): real {
        const h = m.split("@")[1];
        return h ? Number(h) : 0;
    }
    function build(l: var): var {
        const out = [];
        const theirs = l.configured || [];
        const seen = {};
        for (const sc of l.screens || []) {
            if (sc.disabled)
                continue;
            seen[sc.name] = true;
            const modes = {}, order = [];
            for (const m of sc.modes || []) {
                const r = m.split("@")[0];
                if (!modes[r]) {
                    modes[r] = [];
                    order.push(r);
                }
                const h = hz(m);
                if (h && !modes[r].some(x => Math.round(x) === Math.round(h)))
                    modes[r].push(h);
            }
            for (const r of order)
                modes[r].sort((a, b) => b - a);
            const res = sc.mode.split("@")[0];
            if (!modes[res]) {
                modes[res] = [hz(sc.mode)];
                order.push(res);
            }
            const at = sc.position.split("x").map(Number);
            out.push({
                id: sc.name,
                name: Model.outputName(Model.output(sc.name)) || sc.description || sc.name,
                kind: Model.outputIcon(Model.output(sc.name)) || "desktop_windows",
                modes: modes,
                order: order,
                best: order[0] || res,
                res: res,
                hz: modes[res].find(x => Math.abs(x - hz(sc.mode)) < 0.5) || hz(sc.mode),
                scale: Number(sc.scale) || 1,
                rot: (sc.transform % 4) * 90,
                flip: sc.transform >= 4,
                x: at[0] || 0,
                y: at[1] || 0,
                locked: theirs.includes(sc.name),
                unplugged: false
            });
        }
        // the seat's other screens (unplugged, or nobody signed in to say): as kept
        const names = Object.keys(l.saved || {}).concat(page.s ? page.s.outputs : []);
        for (const n of names) {
            if (seen[n])
                continue;
            seen[n] = true;
            const p = (l.saved || {})[n] || {};
            const res = p.mode ? p.mode.split("@")[0] : "";
            const at = (p.position || "").split("x").map(Number);
            const t = p.transform || 0;
            const modes = {};
            if (res)
                modes[res] = p.mode.includes("@") ? [hz(p.mode)] : [];
            out.push({
                id: n,
                name: Model.outputNameOf(n),
                kind: Model.outputIcon(Model.output(n)) || "desktop_windows",
                modes: modes,
                order: res ? [res] : [],
                best: res,
                res: res,
                hz: p.mode ? hz(p.mode) : 0,
                scale: Number(p.scale) || 1,
                rot: (t % 4) * 90,
                flip: t >= 4,
                x: at.length === 2 ? at[0] : 0,
                y: at.length === 2 ? at[1] : 0,
                locked: false,
                unplugged: true
            });
        }
        return out;
    }
    // as if not turned, then as turned
    function flat(x: var): var {
        const wh = size(x.res || "1920x1080");
        return [Math.round(wh[0] / x.scale), Math.round(wh[1] / x.scale)];
    }
    function dims(x: var): var {
        const f = flat(x);
        return x.rot % 180 ? [f[1], f[0]] : f;
    }
    function overlaps(all: var): var {
        const on = all.filter(x => !x.unplugged);
        for (let i = 0; i < on.length; i++)
            for (let j = i + 1; j < on.length; j++) {
                const a = on[i], b = on[j];
                const da = dims(a), db = dims(b);
                if (a.x < b.x + db[0] && b.x < a.x + da[0] && a.y < b.y + db[1] && b.y < a.y + da[1])
                    return [a, b];
            }
        return null;
    }
    // an edge this close to another's sticks to it
    function snap(x: var, nx: real, ny: real): var {
        const near = Theme.px(12) / view.k;
        const d = dims(x);
        let bx = null, by = null;
        for (const o of list) {
            if (o.id === x.id)
                continue;
            const od = dims(o);
            for (const c of [o.x + od[0], o.x - d[0], o.x, o.x + od[0] - d[0]])
                if (Math.abs(nx - c) < near && (bx === null || Math.abs(nx - c) < Math.abs(nx - bx)))
                    bx = c;
            for (const c of [o.y, o.y + od[1] - d[1], o.y + (od[1] - d[1]) / 2, o.y + od[1], o.y - d[1]])
                if (Math.abs(ny - c) < near && (by === null || Math.abs(ny - c) < Math.abs(ny - by)))
                    by = c;
        }
        return [Math.round(bx === null ? nx : bx), Math.round(by === null ? ny : by)];
    }
    function put(id: string, f: var): void {
        list = list.map(x => x.id === id ? Object.assign({}, x, f(x)) : x);
        applied = false;
    }
    // the plan around all the screens, with room to move
    function fit(): void {
        if (!list.length)
            return;
        let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
        for (const x of list) {
            const d = dims(x);
            x0 = Math.min(x0, x.x);
            y0 = Math.min(y0, x.y);
            x1 = Math.max(x1, x.x + d[0]);
            y1 = Math.max(y1, x.y + d[1]);
        }
        const w = Math.max(plan.width, 200), h = Math.max(plan.height, 200);
        const k = Math.min((w * 0.7) / (x1 - x0), (h * 0.7) / (y1 - y0), 0.25);
        view = { k: k, ox: (x0 + x1) / 2 - w / 2 / k, oy: (y0 + y1) / 2 - h / 2 / k };
    }
    // in a row, left to right as they are now, top edges together; one its user places stays put
    function inRow(): void {
        const lock = list.find(x => x.locked);
        const free = list.filter(x => !x.locked).sort((a, b) => a.x - b.x);
        let x = lock ? lock.x : free.reduce((t, s) => t + dims(s)[0], 0);
        const at = {};
        for (const s of free.slice().reverse()) {
            x -= dims(s)[0];
            at[s.id] = { x: x, y: lock ? lock.y : 0 };
        }
        list = list.map(s => at[s.id] ? Object.assign({}, s, at[s.id]) : s);
        applied = false;
        fit();
    }
    // each screen changed, as a place: what was kept, with what changed now
    function apply(): void {
        const todo = [];
        for (const x of list) {
            const o = orig.find(y => y.id === x.id);
            if (x.locked || !o || JSON.stringify(o) === JSON.stringify(x))
                continue;
            const p = Object.assign({}, ((lay || {}).saved || {})[x.id] || {});
            if (x.x !== o.x || x.y !== o.y)
                p.position = x.x + "x" + x.y;
            if (x.scale !== o.scale)
                p.scale = String(x.scale);
            if (x.rot !== o.rot || x.flip !== o.flip)
                p.transform = x.rot / 90 + (x.flip ? 4 : 0);
            if (x.res !== o.res || x.hz !== o.hz)
                p.mode = x.res + (x.hz ? "@" + x.hz.toFixed(2).replace(/\.?0+$/, "") : "");
            todo.push({ seat: seat, output: x.id, place: p });
        }
        busy = true;
        const next = () => {
            const r = todo.shift();
            if (!r) {
                busy = false;
                applied = true;
                orig = JSON.parse(JSON.stringify(list));
                return;
            }
            Service.act("layout", r, next, msg => {
                busy = false;
                Notify.error(msg);
            });
        };
        next();
    }
    function forget(id: string): void {
        Service.act("layout", { seat: seat, output: id, forget: true }, () => {
            page.orig = [];
            page.list = [];
            page.reload();
        });
    }

    // ← the seat
    Btn {
        Layout.leftMargin: -Theme.px(10)
        Layout.bottomMargin: -Theme.px(8)
        kind: "text"
        size: "sm"
        icon: "arrow_back"
        text: page.seat
        fgColor: Theme.onv
        onClicked: Nav.open("seat", page.seat)
    }

    // ---- header: the seat's, with the button beside it or (in a narrow window) under it ----
    GridLayout {
        Layout.fillWidth: true
        columns: chip.width + titled.implicitWidth + names.implicitWidth + Theme.px(48) > page.width - Theme.px(64) ? 1 : 2
        columnSpacing: Theme.px(16)
        rowSpacing: Theme.px(14)

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.px(16)

            SeatChip {
                id: chip

                size: "xl"
                number: page.s ? page.s.number : 1
                colour: page.s ? page.s.colour : 1
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.px(4)
                Txt {
                    id: titled

                    Layout.fillWidth: true
                    style: "t1"
                    text: T.tr("Screen layout")
                }
                Txt {
                    Layout.fillWidth: true
                    style: "sub"
                    size: 13.5
                    wrapMode: Text.Wrap
                    text: {
                        const on = page.list.filter(x => !x.unplugged).length, off = page.list.length - on;
                        const parts = [page.seat];
                        if (page.user)
                            parts.push(page.user);
                        if (page.lay && page.lay.live)
                            parts.push(off ? T.n("{n} connected", "{n} connected", on) + ", " + T.n("{n} unplugged", "{n} unplugged", off) : T.n("{n} screen", "{n} screens", on));
                        return parts.join(" · ");
                    }
                }
            }
        }
        Btn {
            id: names

            kind: "out"
            icon: "visibility"
            text: T.tr("Show the names")
            enabled: page.list.some(x => !x.unplugged)
            onClicked: {
                for (const x of page.list)
                    if (!x.unplugged)
                        Service.act("show", { output: x.id });
            }
        }
    }

    // nobody signed in there, or a desktop that cannot say which screens are its user's
    Rectangle {
        Layout.fillWidth: true
        visible: !!page.lay && (!page.lay.live || !page.lay.known)
        implicitHeight: noteRow.implicitHeight + Theme.px(24)
        radius: Theme.px(16)
        color: Theme.alpha(Theme.ter, 0.12)

        RowLayout {
            id: noteRow

            anchors.fill: parent
            anchors.margins: Theme.px(12)
            spacing: Theme.px(12)
            Icon {
                name: "info"
                color: Theme.ter
            }
            Txt {
                Layout.fillWidth: true
                wrapMode: Text.Wrap
                text: !page.lay ? "" : !page.lay.live ? T.f("{seat} is not running: the layout is put when it starts. The resolutions show then.", { seat: page.seat }) : T.tr("This desktop’s Hyprland cannot say which screens its own configuration places: Hyprseat puts all of them.")
            }
        }
    }

    // ---- the plan ----
    Card {
        id: plan

        Layout.fillWidth: true
        Layout.preferredHeight: Theme.px(380)
        level: 0
        clip: true
        border.width: 1
        border.color: Theme.olv
        onWidthChanged: if (!page.dragging)
            page.fit()
        Accessible.role: Accessible.Pane
        Accessible.name: T.f("The screens of {seat}, as they are", { seat: page.seat })

        // a dotted grid
        Canvas {
            anchors.fill: parent
            opacity: 0.6
            onPaint: {
                const g = getContext("2d");
                g.reset();
                g.fillStyle = Theme.olv;
                const step = Theme.px(20);
                for (let x = step / 2; x < width; x += step)
                    for (let y = step / 2; y < height; y += step)
                        g.fillRect(x, y, 1.2, 1.2);
            }
            onWidthChanged: requestPaint()
            onHeightChanged: requestPaint()
        }

        Txt {
            anchors.centerIn: parent
            visible: !page.list.length && !!page.lay
            style: "sub"
            text: T.tr("No screens yet")
        }

        Repeater {
            // by their names: the one held, or with the keyboard, stays the same as it moves
            model: ScriptModel {
                values: page.list
                objectProp: "id"
            }

            delegate: Rectangle {
                id: box

                required property var modelData
                readonly property var d: page.dims(modelData)
                readonly property var f: page.flat(modelData)
                readonly property bool on: !!page.cur && page.cur.id === modelData.id
                readonly property bool fixed: !page.can || modelData.locked
                readonly property color fg: modelData.unplugged ? (on ? Theme.on : Theme.onv) : on ? Theme.onpc : modelData.locked ? Theme.onv : Theme.onsc

                x: (modelData.x - page.view.ox) * page.view.k
                y: (modelData.y - page.view.oy) * page.view.k
                width: d[0] * page.view.k
                height: d[1] * page.view.k
                z: page.dragging === modelData.id ? 2 : 1
                radius: Theme.px(12)
                color: modelData.unplugged ? "transparent" : on ? Theme.pc : modelData.locked ? Theme.c3 : Theme.sc
                border.width: on ? Theme.px(2.5) : 0
                border.color: Theme.p
                clip: true
                activeFocusOnTab: true
                Accessible.role: Accessible.Button
                Accessible.name: T.f("{name}, {port}, x {x} y {y}", { name: modelData.name, port: modelData.id, x: modelData.x, y: modelData.y })
                Accessible.description: modelData.unplugged ? T.tr("unplugged") : box.d[0] + "×" + box.d[1]
                Accessible.onPressAction: page.sel = modelData.id
                Keys.onPressed: e => {
                    if (box.fixed)
                        return;
                    const step = e.modifiers & Qt.ShiftModifier ? 100 : 10;
                    const dx = e.key === Qt.Key_Left ? -step : e.key === Qt.Key_Right ? step : 0;
                    const dy = e.key === Qt.Key_Up ? -step : e.key === Qt.Key_Down ? step : 0;
                    if (dx || dy) {
                        page.put(box.modelData.id, s => ({ x: s.x + dx, y: s.y + dy }));
                        e.accepted = true;
                    }
                }
                onActiveFocusChanged: if (activeFocus)
                    page.sel = modelData.id

                Behavior on x {
                    enabled: page.dragging !== box.modelData.id
                    NumberAnimation {
                        duration: Theme.d2
                        easing.type: Easing.OutCubic
                    }
                }
                Behavior on y {
                    enabled: page.dragging !== box.modelData.id
                    NumberAnimation {
                        duration: Theme.d2
                        easing.type: Easing.OutCubic
                    }
                }
                Behavior on width {
                    NumberAnimation {
                        duration: Theme.d2
                        easing.type: Easing.OutCubic
                    }
                }
                Behavior on height {
                    NumberAnimation {
                        duration: Theme.d2
                        easing.type: Easing.OutCubic
                    }
                }

                // unplugged: a dashed edge
                Canvas {
                    anchors.fill: parent
                    visible: box.modelData.unplugged && !box.on
                    onPaint: {
                        const g = getContext("2d");
                        g.reset();
                        g.strokeStyle = Theme.ol;
                        g.lineWidth = Theme.px(1.5);
                        g.setLineDash([4, 4]);
                        g.strokeRect(1, 1, width - 2, height - 2);
                    }
                    onWidthChanged: requestPaint()
                    onHeightChanged: requestPaint()
                }

                // its face, turned as the screen is: the stand at its bottom edge
                Item {
                    id: face

                    anchors.centerIn: parent
                    width: box.f[0] * page.view.k
                    height: box.f[1] * page.view.k
                    rotation: box.modelData.rot

                    Behavior on rotation {
                        RotationAnimation {
                            duration: Theme.d2
                            direction: RotationAnimation.Shortest
                            easing.type: Easing.OutCubic
                        }
                    }

                    ColumnLayout {
                        anchors.centerIn: parent
                        anchors.verticalCenterOffset: stand.visible ? -Theme.px(4) : 0
                        width: parent.width - Theme.px(12)
                        spacing: Theme.px(1)
                        // (in a small one there is room for its words only)
                        Icon {
                            Layout.alignment: Qt.AlignHCenter
                            visible: words.implicitHeight + Theme.px(24 + 18) <= face.height
                            name: box.modelData.locked ? "lock" : box.modelData.kind
                            size: 22
                            color: box.fg
                        }
                        ColumnLayout {
                            id: words

                            Layout.fillWidth: true
                            spacing: Theme.px(1)
                            Txt {
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignHCenter
                                elide: Text.ElideRight
                                font.weight: Font.DemiBold
                                color: box.fg
                                text: box.modelData.name
                                Accessible.ignored: true
                            }
                            Txt {
                                Layout.fillWidth: true
                                visible: box.modelData.name !== box.modelData.id
                                horizontalAlignment: Text.AlignHCenter
                                style: "mono"
                                color: box.fg
                                opacity: 0.8
                                text: box.modelData.id
                                Accessible.ignored: true
                            }
                            Txt {
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignHCenter
                                style: "sub"
                                color: box.fg
                                opacity: 0.8
                                text: box.modelData.unplugged ? T.tr("unplugged") : box.d[0] + "×" + box.d[1]
                                Accessible.ignored: true
                            }
                        }
                    }
                    Rectangle {
                        id: stand

                        anchors.horizontalCenter: parent.horizontalCenter
                        anchors.bottom: parent.bottom
                        anchors.bottomMargin: Theme.px(5)
                        visible: words.implicitHeight + Theme.px(18) <= face.height
                        width: Theme.px(34)
                        height: Theme.px(4)
                        radius: height / 2
                        color: box.fg
                        opacity: 0.55
                    }
                }

                MouseArea {
                    property real sx: 0
                    property real sy: 0
                    property real ox: 0
                    property real oy: 0

                    anchors.fill: parent
                    // up and down too: the page does not scroll instead
                    preventStealing: true
                    cursorShape: box.fixed ? Qt.PointingHandCursor : pressed ? Qt.ClosedHandCursor : Qt.OpenHandCursor
                    onPressed: m => {
                        page.sel = box.modelData.id;
                        if (box.fixed)
                            return;
                        const p = mapToItem(plan, m.x, m.y);
                        sx = p.x;
                        sy = p.y;
                        ox = box.modelData.x;
                        oy = box.modelData.y;
                        page.dragging = box.modelData.id;
                    }
                    onPositionChanged: m => {
                        if (page.dragging !== box.modelData.id)
                            return;
                        const p = mapToItem(plan, m.x, m.y);
                        const at = page.snap(box.modelData, ox + (p.x - sx) / page.view.k, oy + (p.y - sy) / page.view.k);
                        if (at[0] !== box.modelData.x || at[1] !== box.modelData.y)
                            page.put(box.modelData.id, () => ({ x: at[0], y: at[1] }));
                    }
                    onReleased: page.dragging = ""
                    onCanceled: page.dragging = ""
                }
            }
        }

        RowLayout {
            anchors.left: parent.left
            anchors.bottom: parent.bottom
            anchors.margins: Theme.px(14)
            spacing: Theme.px(8)
            Tag {
                visible: !!page.both
                kind: "err"
                icon: "warning"
                text: page.both ? T.f("{a} and {b} overlap", { a: page.both[0].name, b: page.both[1].name }) : ""
            }
            Tag {
                readonly property var d: page.list.find(x => x.id === page.dragging) || null
                visible: !!d
                kind: "p"
                icon: "straighten"
                text: d ? T.f("{name}: x {x}, y {y}", { name: d.name, x: d.x, y: d.y }) : ""
            }
        }
    }

    // ---- the screen picked ----
    Card {
        id: detail

        readonly property var c: page.cur
        readonly property bool fixed: !page.can || !c || c.locked

        Layout.fillWidth: true
        visible: !!c
        implicitHeight: detCol.implicitHeight + Theme.px(36)

        ColumnLayout {
            id: detCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(18)
            spacing: Theme.px(14)

            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(12)
                IconBox {
                    name: detail.c ? detail.c.kind : ""
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Txt {
                        style: "t3"
                        text: detail.c ? detail.c.name : ""
                    }
                    RowLayout {
                        spacing: Theme.px(8)
                        Txt {
                            style: "mono"
                            color: Theme.onv
                            text: detail.c ? detail.c.id : ""
                        }
                        Txt {
                            style: "sub"
                            text: !detail.c ? "" : detail.c.unplugged ? T.tr("Unplugged: it goes here when it is back") : detail.c.locked ? T.f("Connected · {user} places it", { user: page.user }) : T.tr("Connected")
                        }
                    }
                }
                Btn {
                    visible: page.can && !!detail.c && !detail.c.locked && !!((page.lay || {}).saved || {})[detail.c.id]
                    kind: "ghost"
                    size: "sm"
                    icon: "restart_alt"
                    tip: T.tr("Let Hyprland place it again")
                    onClicked: page.forget(detail.c.id)
                }
            }

            // its user's configuration places it
            Rectangle {
                Layout.fillWidth: true
                visible: !!detail.c && detail.c.locked
                implicitHeight: lockRow.implicitHeight + Theme.px(24)
                radius: Theme.px(16)
                color: Theme.alpha(Theme.ter, 0.12)

                RowLayout {
                    id: lockRow

                    anchors.fill: parent
                    anchors.margins: Theme.px(12)
                    spacing: Theme.px(12)
                    Icon {
                        name: "lock"
                        color: Theme.ter
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: Theme.px(2)
                        Txt {
                            Layout.fillWidth: true
                            wrapMode: Text.Wrap
                            text: T.f("{user}’s Hyprland configuration says where this screen goes: that holds.", { user: page.user })
                        }
                        Txt {
                            Layout.fillWidth: true
                            style: "mono"
                            color: Theme.onv
                            elide: Text.ElideRight
                            text: detail.c ? "hl.monitor({ output = \"" + detail.c.id + "\", … })" : ""
                        }
                    }
                }
            }

            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Theme.px(18)
                rowSpacing: Theme.px(16)

                // position
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    Layout.alignment: Qt.AlignTop
                    spacing: Theme.px(6)
                    Txt {
                        style: "lbl"
                        text: T.tr("Position")
                    }
                    RowLayout {
                        spacing: Theme.px(8)
                        Repeater {
                            model: ["x", "y"]
                            delegate: RowLayout {
                                id: axis

                                required property string modelData

                                function show(): void {
                                    if (!num.input.activeFocus)
                                        num.text = detail.c ? String(detail.c[axis.modelData]) : "";
                                }
                                function take(): void {
                                    const v = parseInt(num.text, 10);
                                    if (!isNaN(v) && detail.c && v !== detail.c[axis.modelData])
                                        page.put(detail.c.id, () => axis.modelData === "x" ? { x: v } : { y: v });
                                }

                                Layout.fillWidth: true
                                spacing: Theme.px(6)
                                Component.onCompleted: show()
                                Connections {
                                    target: page
                                    function onCurChanged(): void {
                                        axis.show();
                                    }
                                }
                                Connections {
                                    target: num.input
                                    function onEditingFinished(): void {
                                        axis.take();
                                    }
                                }
                                Txt {
                                    style: "sub"
                                    text: axis.modelData
                                    Accessible.ignored: true
                                }
                                Field {
                                    id: num

                                    Layout.fillWidth: true
                                    implicitWidth: Theme.px(80)
                                    enabled: !detail.fixed
                                    opacity: enabled ? 1 : 0.5
                                    mono: true
                                    label: T.tr("Position") + " " + axis.modelData
                                    input.validator: IntValidator {
                                        bottom: -99999
                                        top: 99999
                                    }
                                }
                            }
                        }
                    }
                }

                // scale
                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    Layout.alignment: Qt.AlignTop
                    spacing: Theme.px(6)
                    Txt {
                        style: "lbl"
                        text: T.tr("Scale")
                    }
                    Seg {
                        Layout.fillWidth: true
                        enabled: !detail.fixed
                        opacity: enabled ? 1 : 0.5
                        label: T.tr("Scale")
                        value: detail.c ? detail.c.scale : 1
                        options: {
                            const v = [1, 1.25, 1.5, 2];
                            if (detail.c && !v.includes(detail.c.scale))
                                v.push(detail.c.scale);
                            return v.sort((a, b) => a - b).map(x => ({ value: x, label: Qt.locale(T.lang).toString(x) }));
                        }
                        onPicked: v => page.put(detail.c.id, () => ({ scale: v }))
                    }
                    Txt {
                        style: "sub"
                        text: detail.c ? T.f("Room on the desktop: {size}", { size: page.dims(detail.c).join("×") }) : ""
                    }
                }

                // rotation: where the screen's bottom edge goes
                ColumnLayout {
                    Layout.columnSpan: 2
                    Layout.fillWidth: true
                    spacing: Theme.px(6)
                    Txt {
                        style: "lbl"
                        text: T.tr("Rotation: where the screen’s bottom edge is")
                    }
                    RowLayout {
                        id: rots

                        Layout.fillWidth: true
                        spacing: Theme.px(8)
                        Accessible.role: Accessible.Grouping
                        Accessible.name: T.tr("Rotation: where the screen’s bottom edge is")
                        Keys.onPressed: e => Radio.arrows(e, rots)
                        Repeater {
                            model: [[0, T.tr("Bottom · normal")], [90, T.tr("Left")], [180, T.tr("Top · upside down")], [270, T.tr("Right")]]
                            delegate: Tile {
                                id: rt

                                required property var modelData

                                on: !!detail.c && detail.c.rot === modelData[0]
                                enabled: !detail.fixed
                                text: modelData[1]
                                onPicked: page.put(detail.c.id, () => ({ rot: rt.modelData[0] }))

                                // a monitor on its stand, an arrow up its face, turned as the tile says
                                Item {
                                    Layout.alignment: Qt.AlignHCenter
                                    implicitWidth: Theme.px(40)
                                    implicitHeight: Theme.px(40)
                                    rotation: rt.modelData[0]
                                    Rectangle {
                                        x: Theme.px(6)
                                        y: Theme.px(9)
                                        width: Theme.px(28)
                                        height: Theme.px(18)
                                        radius: Theme.px(3)
                                        color: "transparent"
                                        border.width: Theme.px(2.2)
                                        border.color: rt.fg
                                        Icon {
                                            anchors.centerIn: parent
                                            name: "arrow_upward"
                                            size: 13
                                            color: rt.fg
                                        }
                                    }
                                    Rectangle {
                                        x: Theme.px(18.9)
                                        y: Theme.px(27)
                                        width: Theme.px(2.2)
                                        height: Theme.px(4)
                                        color: rt.fg
                                    }
                                    Rectangle {
                                        x: Theme.px(17)
                                        y: Theme.px(30)
                                        width: Theme.px(6)
                                        height: Theme.px(2.2)
                                        radius: height / 2
                                        color: rt.fg
                                    }
                                }
                            }
                        }
                    }
                }

                // resolution
                ColumnLayout {
                    Layout.columnSpan: 2
                    Layout.fillWidth: true
                    visible: !!detail.c && detail.c.order.length > 0
                    spacing: Theme.px(6)
                    Txt {
                        style: "lbl"
                        text: T.tr("Resolution")
                    }
                    GridLayout {
                        id: ress

                        Layout.fillWidth: true
                        columns: 3
                        columnSpacing: Theme.px(8)
                        rowSpacing: Theme.px(8)
                        Accessible.role: Accessible.Grouping
                        Accessible.name: T.tr("Resolution")
                        Keys.onPressed: e => Radio.arrows(e, ress)
                        Repeater {
                            model: detail.c ? detail.c.order : []
                            delegate: Tile {
                                id: rs

                                required property string modelData
                                readonly property var wh: page.size(modelData)
                                readonly property var rates: detail.c ? detail.c.modes[modelData] || [] : []

                                function aspect(): string {
                                    const g = (a, b) => b ? g(b, a % b) : a;
                                    const d = g(wh[0], wh[1]);
                                    const r = wh[0] / d + ":" + wh[1] / d;
                                    return { "8:5": "16:10", "64:27": "21:9", "43:18": "21:9", "12:5": "21:9" }[r] || (wh[0] / d > 32 ? "" : r);
                                }

                                on: !!detail.c && detail.c.res === modelData
                                enabled: !detail.fixed
                                wide: true
                                text: wh[0] + "×" + wh[1]
                                sub: [aspect(), rates.length ? T.f("up to {hz} Hz", { hz: Math.round(rates[0]) }) : ""].filter(x => x).join(" · ")
                                best: !!detail.c && detail.c.best === modelData && detail.c.order.length > 1
                                onPicked: page.put(detail.c.id, s => ({ res: rs.modelData, hz: rs.rates.find(h => Math.round(h) === Math.round(s.hz)) || rs.rates[0] || 0 }))
                            }
                        }
                    }
                }

                // refresh rate
                ColumnLayout {
                    Layout.columnSpan: 2
                    Layout.fillWidth: true
                    visible: !!detail.c && (detail.c.modes[detail.c.res] || []).length > 1
                    spacing: Theme.px(6)
                    Txt {
                        style: "lbl"
                        text: detail.c ? T.f("Refresh rate at {res}", { res: detail.c.res.replace("x", "×") }) : ""
                    }
                    Seg {
                        enabled: !detail.fixed
                        opacity: enabled ? 1 : 0.5
                        label: T.tr("Refresh rate")
                        value: detail.c ? Math.round(detail.c.hz) : 0
                        options: detail.c ? (detail.c.modes[detail.c.res] || []).map(h => ({ value: Math.round(h), label: Math.round(h) + " Hz" })) : []
                        onPicked: v => page.put(detail.c.id, s => ({ hz: s.modes[s.res].find(h => Math.round(h) === v) }))
                    }
                }
            }
        }
    }

    // ---- what to do ----
    RowLayout {
        Layout.fillWidth: true
        visible: page.can
        spacing: Theme.px(10)

        Btn {
            Layout.leftMargin: -Theme.px(8)
            kind: "text"
            size: "sm"
            icon: "view_column"
            text: T.tr("Put them in a row")
            enabled: page.list.filter(x => !x.locked).length > 1
            onClicked: page.inRow()
        }
        Item {
            Layout.fillWidth: true
        }
        Tag {
            visible: page.applied && page.clean
            kind: "ok"
            icon: "check"
            text: T.tr("Applied")
        }
        Btn {
            kind: "out"
            text: T.tr("Cancel")
            enabled: !page.clean && !page.busy
            onClicked: {
                page.list = JSON.parse(JSON.stringify(page.orig));
                page.fit();
            }
        }
        Btn {
            kind: "fill"
            icon: "check"
            text: T.tr("Apply")
            busy: page.busy
            enabled: !page.clean && !page.both && !page.busy
            onClicked: page.apply()
        }
    }

    // a choice among a few, as a tile: its picture (the children), its words
    component Tile: Rectangle {
        id: tile

        property bool on: false
        property string text
        property string sub
        property bool best: false
        property bool wide: false
        default property alias content: pic.data
        readonly property color fg: on ? Theme.onsc : Theme.onv

        signal picked

        Layout.fillWidth: true
        Layout.preferredWidth: 1
        implicitHeight: Math.max(Theme.px(wide ? 64 : 76), tileCol.implicitHeight + Theme.px(20))
        radius: Theme.px(on ? 12 : 16)
        color: on ? Theme.sc : hover.containsMouse && enabled ? Theme.c3 : Theme.c2
        border.width: on ? 2 : 1
        border.color: on ? Theme.p : Theme.olv
        opacity: enabled ? 1 : 0.5
        activeFocusOnTab: enabled
        Accessible.role: Accessible.RadioButton
        Accessible.name: text + (sub ? ", " + sub : "")
        Accessible.description: best ? T.tr("recommended") : ""
        Accessible.checkable: true
        Accessible.checked: on
        Accessible.onPressAction: picked()
        Accessible.onToggleAction: picked()
        Keys.onSpacePressed: picked()
        Keys.onReturnPressed: picked()

        Behavior on radius {
            NumberAnimation {
                duration: Theme.d1
            }
        }

        Rectangle {
            anchors.fill: parent
            anchors.margins: -3
            radius: parent.radius + 3
            color: "transparent"
            border.width: 2
            border.color: Theme.p
            visible: tile.activeFocus
        }

        ColumnLayout {
            id: tileCol

            anchors.verticalCenter: parent.verticalCenter
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.leftMargin: Theme.px(tile.wide ? 14 : 8)
            anchors.rightMargin: Theme.px(tile.wide ? 14 : 8)
            spacing: Theme.px(tile.wide ? 2 : 6)

            ColumnLayout {
                id: pic

                Layout.alignment: Qt.AlignHCenter
                visible: children.length > 0
            }
            RowLayout {
                Layout.fillWidth: true
                spacing: Theme.px(8)
                Txt {
                    Layout.fillWidth: true
                    horizontalAlignment: tile.wide ? Text.AlignLeft : Text.AlignHCenter
                    font.weight: Font.Medium
                    size: tile.wide ? 15 : 13
                    color: tile.fg
                    text: tile.text
                    Accessible.ignored: true
                }
                Tag {
                    visible: tile.best
                    kind: "p"
                    text: T.tr("recommended")
                    Accessible.ignored: true
                }
            }
            Txt {
                Layout.fillWidth: true
                visible: tile.sub !== ""
                style: "sub"
                color: tile.fg
                opacity: 0.8
                text: tile.sub
                Accessible.ignored: true
            }
        }

        MouseArea {
            id: hover

            anchors.fill: parent
            hoverEnabled: true
            cursorShape: tile.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
            onClicked: if (tile.enabled)
                tile.picked()
        }
    }
}
