pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// Search (Ctrl K): seats, screens, devices, people, and actions, done from here without opening
// the page. ↑ ↓ choose, Enter does, Tab opens the page.
Rectangle {
    id: root

    property string q: ""
    property int sel: 0

    width: Math.min(Theme.px(680), (Window.width || Theme.px(720)) - Theme.px(32))
    implicitHeight: col.implicitHeight
    radius: Theme.px(28)
    color: Theme.c1
    border.width: 1
    border.color: Theme.olv
    Accessible.role: Accessible.Dialog
    Accessible.name: T.tr("Search")

    MouseArea {
        anchors.fill: parent
    }

    readonly property var groups: [["screens", T.tr("Screens")], ["actions", T.tr("Actions")], ["seats", T.tr("Seats")], ["devices", T.tr("Devices")], ["drives", T.tr("Drives")], ["people", T.tr("People")], ["pages", T.tr("Pages")]]

    // everything there is to find: {g, icon, label, sub, t (more words to match), run, page}
    readonly property var all: {
        const out = [];
        const admin = Service.admin;
        // someone at a seat finds their seat and their drives, as their sidebar has them
        for (const o of admin ? Service.outputs.filter(x => x.connected) : []) {
            const name = Model.outputName(o);
            const lent = !o.seat && !o.enabled;
            const where = o.seat ? T.f("at {seat}", { seat: o.seat }) : lent ? T.tr("free, lent by your desktop") : T.tr("on your desktop");
            out.push({ g: "screens", icon: Model.outputIcon(o), label: name, sub: o.name + " · " + where, t: o.name + " " + (o.model || "") + " " + Model.maker(o.maker), page: ["screens", o.name] });
            if (admin && lent && Service.onMain) {
                out.push({ g: "actions", icon: "undo", label: T.f("Take back the {screen}", { screen: name }), sub: T.tr("Back on your desktop"), t: o.name, run: () => Actions.reclaim(o.name), page: ["screens", o.name] });
                out.push({ g: "actions", icon: "add", label: T.f("New seat on the {screen}", { screen: name }), sub: T.tr("Opens the steps with the screen already chosen"), t: o.name, run: () => Nav.open("new-seat", o.name), page: ["screens", o.name] });
            }
            if (admin && !o.seat && o.enabled && Service.onMain)
                out.push({ g: "actions", icon: "screen_share", label: T.f("Lend the {screen}", { screen: name }), sub: T.tr("For the seats: your windows move to your other screens"), t: o.name, run: () => Nav.ask("lend", { output: o.name }), page: ["screens", o.name] });
        }
        for (const s of Model.seats) {
            if (s.hidden) {
                out.push({ g: "seats", icon: "chair", label: s.seat, sub: Model.stateTag(s.view, s).label, t: s.seat, page: ["seats", ""] });
                continue;
            }
            const screens = s.outputs.map(x => Model.outputNameOf(x)).join(", ");
            out.push({ g: "seats", icon: "chair", label: s.seat, sub: (s.user || T.tr("login screen")) + (screens ? " · " + screens : ""), t: s.user + " " + screens, page: ["seat", s.seat] });
            out.push({ g: "actions", icon: "visibility", label: T.f("Show {seat}", { seat: s.seat }), sub: T.tr("Its name on its screens"), t: s.seat, run: () => Actions.show(s), page: ["seat", s.seat] });
            if (admin) {
                out.push({ g: "actions", icon: "restart_alt", label: T.f("Restart {seat}", { seat: s.seat }), sub: s.user ? T.f("{user} is in: what is open closes", { user: s.user }) : T.tr("Nobody is in"), t: s.seat, run: () => Actions.restart(s, null), page: ["seat", s.seat] });
                out.push({ g: "actions", icon: "stop_circle", label: T.f("Stop {seat}", { seat: s.seat }), sub: s.user ? T.f("Asks {user} first", { user: s.user }) : T.tr("Nobody is in"), t: s.seat, run: () => Nav.ask("stop", { seat: s.seat }), page: ["seat", s.seat] });
            }
        }
        if (admin)
            out.push({ g: "actions", icon: "add", label: T.tr("New seat"), sub: T.tr("A screen, a keyboard and a mouse for someone else"), t: "create", run: () => Nav.open("new-seat", ""), page: ["new-seat", ""] });
        for (const d of admin ? Service.devices.filter(x => !(x.kinds || []).includes("storage")) : []) {
            const holder = d.seat || T.tr("Main");
            out.push({ g: "devices", icon: Model.deviceIcon(d), label: Model.name(d), sub: [Model.port(d), holder, Model.away(d)].filter(x => x).join(" · "), t: d.name + " " + d.id + " " + (d.kinds || []).join(" "), page: ["devices", d.id] });
            // (what hangs from a seat's hub goes where the hub goes)
            if (admin && d.selectable && d.removable !== "fixed" && !(Model.hubOf(d) || {}).seat)
                out.push({ g: "actions", icon: "swap_horiz", label: T.f("Move {device}", { device: Model.name(d) }), sub: Model.port(d) + " · " + T.f("Now at {seat}", { seat: holder }), t: d.name + " " + d.id, run: () => Actions.askMove(d), page: ["devices", d.id] });
        }
        for (const m of Service.media) {
            const d = Model.device(m.device);
            const label = d ? Model.name(d) : m.label;
            out.push({ g: "drives", icon: "usb", label: label, sub: [Model.volume(m), Model.driveState(m)].filter(x => x).join(" · "), t: m.label + " " + m.dev, page: ["drives", m.device] });
            if (m.doors.some(x => x.user === Service.me))
                out.push({ g: "actions", icon: "eject", label: T.f("Eject {drive}", { drive: label }), sub: T.tr("Closes it for you; when nobody has it open, it can be unplugged"), t: m.label, run: () => Nav.ask("eject", { device: m.device }), page: ["drives", m.device] });
        }
        const p = Service.policy || {};
        const people = (p.admins || []).concat((p.users || []).filter(u => !(p.admins || []).includes(u)));
        for (const u of admin ? people : []) {
            const at = Model.seatOfUser(u);
            // where someone else is, is for admins to see
            const where = !admin && u !== Service.me ? "" : at ? T.f("at {seat}", { seat: at.seat }) : u === Service.me ? T.tr("on the main seat") : T.tr("not signed in");
            out.push({ g: "people", icon: "person", label: u, sub: Model.roleLabel(u) + (where ? " · " + where : ""), t: "", page: ["people", u] });
        }
        for (const [page, label, icon] of [["seats", T.tr("Seats"), "chair"], ["screens", T.tr("Screens"), "desktop_windows"], ["devices", T.tr("Devices"), "keyboard"], ["drives", T.tr("Drives"), "usb"], ["setups", T.tr("Setups"), "bookmarks"], ["people", T.tr("People"), "group"], ["system", T.tr("System"), "monitor_heart"], ["settings", T.tr("Settings"), "settings"]].filter(([page]) => admin || ["seats", "drives", "settings"].includes(page)))
            out.push({ g: "pages", icon: icon, label: label, sub: T.tr("Page"), t: page, page: [page, ""] });
        return out;
    }

    readonly property var hits: {
        const q = root.q.trim().toLowerCase();
        const words = q.split(/\s+/).filter(w => w);
        const match = r => {
            const hay = (r.label + " " + r.sub + " " + (r.t || "")).toLowerCase();
            return words.every(w => hay.includes(w));
        };
        const found = words.length ? root.all.filter(match) : root.all.filter(r => r.g === "seats" || r.g === "pages");
        const out = [];
        let i = 0;
        for (const [g, title] of root.groups) {
            const items = found.filter(r => r.g === g).slice(0, words.length ? 6 : 8).map(r => Object.assign({ i: i++ }, r));
            if (items.length)
                out.push({ title: title, items: items });
        }
        return out;
    }
    readonly property var flat: hits.reduce((a, g) => a.concat(g.items), [])

    onQChanged: sel = 0

    function go(r: var, page: bool): void {
        if (!r)
            return;
        Nav.dialog = "";
        if (r.run && !page)
            r.run();
        else if (r.page[0] === "seat")
            Nav.openSeat(r.page[1]);
        else
            Nav.open(r.page[0], r.page[1]);
    }

    ColumnLayout {
        id: col

        anchors.left: parent.left
        anchors.right: parent.right
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            Layout.margins: Theme.px(16)
            Layout.leftMargin: Theme.px(20)
            Layout.rightMargin: Theme.px(20)
            spacing: Theme.px(12)

            Icon {
                name: "search"
                color: Theme.onv
            }
            TextInput {
                id: input

                Layout.fillWidth: true
                focus: true
                text: root.q
                onTextChanged: root.q = text
                color: Theme.on
                selectionColor: Theme.alpha(Theme.p, 0.4)
                font.family: Theme.font
                font.pixelSize: Theme.px(16)
                clip: true
                Accessible.role: Accessible.EditableText
                Accessible.name: T.tr("Search")
                // the one the arrows are at, as they move
                Accessible.description: {
                    const r = root.flat[root.sel];
                    return r ? r.label + ", " + r.sub : "";
                }
                Component.onCompleted: forceActiveFocus()

                Keys.onDownPressed: root.sel = Math.min(root.flat.length - 1, root.sel + 1)
                Keys.onUpPressed: root.sel = Math.max(0, root.sel - 1)
                Keys.onReturnPressed: root.go(root.flat[root.sel], false)
                Keys.onEnterPressed: root.go(root.flat[root.sel], false)
                Keys.onTabPressed: root.go(root.flat[root.sel], true)
                Keys.onEscapePressed: Nav.dialog = ""

                Txt {
                    anchors.verticalCenter: parent.verticalCenter
                    visible: !input.text
                    size: 16
                    color: Theme.onv
                    text: T.tr("Seats, screens, devices, people, actions")
                    Accessible.ignored: true
                }
            }
            Kbd {
                text: "Esc"
            }
        }

        Sep {
            Layout.fillWidth: true
        }

        Flickable {
            id: list

            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(Theme.px(420), results.implicitHeight + Theme.px(20))
            contentHeight: results.implicitHeight + Theme.px(20)
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            ColumnLayout {
                id: results

                x: Theme.px(10)
                y: Theme.px(8)
                width: list.width - Theme.px(20)
                spacing: Theme.px(2)
                Accessible.role: Accessible.List
                Accessible.name: T.tr("Search")

                Repeater {
                    model: root.hits

                    delegate: ColumnLayout {
                        id: group

                        required property var modelData

                        Layout.fillWidth: true
                        spacing: Theme.px(2)

                        Txt {
                            Layout.topMargin: Theme.px(10)
                            Layout.leftMargin: Theme.px(12)
                            Layout.bottomMargin: Theme.px(4)
                            style: "lbl"
                            text: group.modelData.title
                        }
                        Repeater {
                            model: group.modelData.items

                            delegate: Rectangle {
                                id: res

                                required property var modelData
                                readonly property int at: modelData.i
                                readonly property bool chosen: at === root.sel

                                Layout.fillWidth: true
                                implicitHeight: resRow.implicitHeight + Theme.px(18)
                                radius: Theme.px(14)
                                color: chosen ? Theme.mix(Theme.p, Theme.c2, 0.14) : hov.hovered ? Theme.alpha(Theme.on, 0.04) : "transparent"
                                Accessible.role: Accessible.ListItem
                                Accessible.name: modelData.label
                                Accessible.description: modelData.sub
                                Accessible.selectable: true
                                Accessible.selected: chosen
                                Accessible.onPressAction: root.go(modelData, false)
                                onChosenChanged: if (chosen)
                                    list.contentY = Math.max(0, Math.min(y + group.y + results.y - Theme.px(60), list.contentHeight - list.height))

                                HoverHandler {
                                    id: hov
                                }
                                TapHandler {
                                    onTapped: root.go(res.modelData, false)
                                }

                                RowLayout {
                                    id: resRow

                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    anchors.leftMargin: Theme.px(12)
                                    anchors.rightMargin: Theme.px(12)
                                    spacing: Theme.px(12)

                                    Icon {
                                        name: res.modelData.icon
                                        color: Theme.onv
                                    }
                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 0
                                        Txt {
                                            Layout.fillWidth: true
                                            font.weight: Font.Medium
                                            text: res.modelData.label
                                            Accessible.ignored: true
                                        }
                                        Txt {
                                            Layout.fillWidth: true
                                            style: "sub"
                                            text: res.modelData.sub
                                            Accessible.ignored: true
                                        }
                                    }
                                    Kbd {
                                        visible: res.chosen
                                        text: T.tr("Enter")
                                        told: false
                                    }
                                }
                            }
                        }
                    }
                }

                Txt {
                    Layout.fillWidth: true
                    Layout.margins: Theme.px(12)
                    Layout.topMargin: Theme.px(24)
                    visible: root.flat.length === 0
                    style: "sub"
                    wrapMode: Text.Wrap
                    text: T.f("Nothing for “{q}”. Try the name of a screen, of a person or of a port, like 1-4.", { q: root.q })
                }
            }
        }

        Sep {
            Layout.fillWidth: true
        }

        RowLayout {
            Layout.margins: Theme.px(10)
            Layout.leftMargin: Theme.px(20)
            spacing: Theme.px(16)

            Repeater {
                model: [[["↑", "↓"], T.tr("choose")], [[T.tr("Enter")], T.tr("do")], [["Tab"], T.tr("open the page")]]

                delegate: RowLayout {
                    id: hint

                    required property var modelData

                    spacing: Theme.px(6)
                    Repeater {
                        model: hint.modelData[0]

                        delegate: Kbd {
                            required property string modelData

                            text: modelData
                        }
                    }
                    Txt {
                        style: "sub"
                        text: hint.modelData[1]
                    }
                }
            }
        }
    }
}
