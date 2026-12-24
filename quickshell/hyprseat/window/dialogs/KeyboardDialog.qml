pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell.Io
import qs.services
import qs.components

// A seat's keyboard layout: Nav.ask("keyboard", {seat}). The layouts and their variants XKB
// knows (base.lst), found by typing; the computer's is first. It holds at the seat's login screen
// and in Hyprseat's desktop; a user's own Hyprland configuration says its own.
Dialog {
    id: root

    readonly property string seat: Nav.dialogArgs.seat || ""
    property var state: null
    property var all: []
    property string q: ""
    // the one chosen here: {layout, variant}, or "" for the computer's
    property var chosen: null

    function label(k: var): string {
        const l = root.all.find(e => e.layout === k.layout && e.variant === (k.variant || ""));
        return l ? l.name : k.layout + (k.variant ? " (" + k.variant + ")" : "");
    }
    readonly property var shown: {
        const q = root.q.trim().toLowerCase();
        // a layout's own name first, then the names that start with it, then the others
        const rank = e => (e.layout === q && !e.variant) ? 0 : e.name.toLowerCase().startsWith(q) ? (e.variant ? 2 : 1) : 3;
        return root.all.filter(e => !q || e.name.toLowerCase().includes(q) || e.layout === q || (e.layout + " " + e.variant).trim() === q).sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
    }

    title: T.tr("Keyboard")
    sub: T.f("The layout at {seat}'s login screen and in Hyprseat's desktop. Someone with their own Hyprland configuration keeps theirs.", { seat: root.seat })
    icon: "keyboard"

    Component.onCompleted: Service.ask("keyboard", { seat: root.seat }, r => {
        if (r.ok)
            root.state = r.keyboard;
    })

    // `! layout` and `! variant` of XKB's list: "  it   Italian", "  mac   it: Italian (Macintosh)"
    FileView {
        path: "/usr/share/X11/xkb/rules/base.lst"
        onLoaded: {
            const out = [];
            let section = "";
            for (const line of text().split("\n")) {
                if (line.startsWith("! ")) {
                    section = line.slice(2).trim();
                    continue;
                }
                const m = line.match(/^\s+(\S+)\s+(.*)$/);
                if (!m)
                    continue;
                if (section === "layout")
                    out.push({ layout: m[1], variant: "", name: m[2] });
                else if (section === "variant") {
                    const v = m[2].match(/^(\S+):\s*(.*)$/);
                    if (v)
                        out.push({ layout: v[1], variant: m[1], name: v[2] });
                }
            }
            out.sort((a, b) => a.name.localeCompare(b.name));
            root.all = out;
        }
    }

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Theme.px(8)

        Txt {
            Layout.fillWidth: true
            visible: !!root.state
            style: "sub"
            wrapMode: Text.Wrap
            text: !root.state ? "" : (root.state.kept ? T.f("Now: {name}.", { name: root.label(root.state.kept) }) : T.f("Now: the computer's, {name}.", { name: root.label(root.state.computer) })) + (root.state.now === "theirs" ? " " + T.tr("Whoever is signed in there now has their own configuration: theirs holds until they sign out.") : "")
        }

        Field {
            id: search

            Layout.fillWidth: true
            icon: "search"
            hint: T.tr("Search layouts: Italian, German, us…")
            label: T.tr("Search layouts")
            onTextChanged: root.q = text
            Component.onCompleted: input.forceActiveFocus()
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: Theme.px(300)
            radius: Theme.px(18)
            color: Theme.c2

            ListView {
                id: list

                anchors.fill: parent
                anchors.margins: Theme.px(6)
                topMargin: Theme.px(4)
                bottomMargin: Theme.px(4)
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                // the computer's first, then XKB's
                model: (root.q ? [] : [{ computer: true }]).concat(root.shown)
                // there are hundreds: one stop for Tab, then the arrows, that choose as they go
                highlightMoveDuration: 0
                Accessible.role: Accessible.Grouping
                Accessible.name: root.title
                Keys.onUpPressed: go(-1)
                Keys.onDownPressed: go(1)

                function go(by: int): void {
                    list.currentIndex = Math.max(0, Math.min(list.count - 1, list.currentIndex + by));
                    if (list.currentItem)
                        list.currentItem.toggled();
                }

                delegate: Check {
                    id: opt

                    required property var modelData
                    required property int index

                    width: list.width - Theme.px(20)
                    x: Theme.px(10)
                    height: Math.max(Theme.px(44), implicitHeight + Theme.px(12))
                    activeFocusOnTab: ListView.isCurrentItem
                    radio: true
                    label: modelData.computer ? T.tr("Like the computer") : modelData.name
                    hint: modelData.computer ? (root.state ? root.label(root.state.computer) : "") : (modelData.layout + (modelData.variant ? " " + modelData.variant : ""))
                    checked: {
                        const c = root.chosen !== null ? root.chosen : (root.state ? (root.state.kept || "") : null);
                        if (c === null)
                            return false;
                        if (modelData.computer)
                            return c === "";
                        return c !== "" && c.layout === modelData.layout && (c.variant || "") === modelData.variant;
                    }
                    onToggled: {
                        list.currentIndex = index;
                        root.chosen = modelData.computer ? "" : { layout: modelData.layout, variant: modelData.variant };
                    }
                }
            }
        }
    }

    buttons: [
        Item {
            Layout.fillWidth: true
        },
        Btn {
            kind: "ghost"
            text: T.tr("Cancel")
            onClicked: Nav.dialog = ""
        },
        Btn {
            kind: "fill"
            text: T.tr("Apply")
            enabled: root.chosen !== null
            onClicked: {
                const c = root.chosen;
                Nav.dialog = "";
                Service.act("keyboard", c === "" ? { seat: root.seat, forget: true } : { seat: root.seat, layout: c.layout, variant: c.variant });
            }
        }
    ]
}
