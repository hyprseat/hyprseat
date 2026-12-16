pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell.Hyprland
import qs.services
import qs.components

// Lending a screen of your desktop to the seats: what happens to your windows, said before.
// Nav.ask("lend", {output}).
Dialog {
    id: root

    readonly property string output: Nav.dialogArgs.output || ""
    readonly property var o: Model.output(output)
    // the screens that stay: your windows go there
    readonly property var staying: Service.outputs.filter(x => x.connected && !x.seat && x.enabled && x.name !== output)
    readonly property var spaces: Hyprland.workspaces.values.filter(w => w.monitor && w.monitor.name === output && w.id > 0).map(w => w.name).sort()
    readonly property int windows: Hyprland.toplevels.values.filter(t => t.workspace && t.workspace.monitor && t.workspace.monitor.name === output).length
    property bool wizard: false

    Component.onCompleted: {
        Hyprland.refreshWorkspaces();
        Hyprland.refreshToplevels();
    }

    title: T.f("Lend the {screen}?", { screen: Model.outputName(o) })
    sub: o ? T.f("{output} · {mode} · now on your desktop", { output: output, mode: Model.resolution(o) }) : ""
    icon: "screen_share"

    Rectangle {
        Layout.fillWidth: true
        implicitHeight: lendRow.implicitHeight + Theme.px(28)
        radius: Theme.px(18)
        color: Theme.c2

        RowLayout {
            id: lendRow

            anchors.fill: parent
            anchors.margins: Theme.px(14)
            spacing: Theme.px(14)

            Screen {
                out: root.o
            }
            Icon {
                name: "arrow_forward"
                color: Theme.onv
            }
            Screen {
                visible: root.staying.length === 1
                out: root.staying.length === 1 ? root.staying[0] : null
            }
            Txt {
                Layout.fillWidth: true
                size: 13
                wrapMode: Text.Wrap
                text: {
                    const where = root.staying.length === 1 ? Model.outputName(root.staying[0]) : T.tr("your other screens");
                    if (!root.windows && !root.spaces.length)
                        return T.f("Nothing of yours is on it: your desktop stays on {where}.", { where: where });
                    const ws = root.spaces.length === 1 ? T.f("workspace {list}", { list: root.spaces[0] }) : T.f("workspaces {list}", { list: T.list(root.spaces) });
                    return T.f("{windows} and {spaces} move to {where}.", {
                        windows: T.n("The {n} window", "The {n} windows", root.windows),
                        spaces: ws,
                        where: where
                    });
                }
            }
        }
    }

    Check {
        Layout.fillWidth: true
        checked: root.wizard
        label: T.tr("Then make a seat on this screen")
        hint: T.tr("Otherwise it stays free, for the next seat that starts with it")
        onToggled: root.wizard = !root.wizard
    }

    Txt {
        Layout.fillWidth: true
        style: "sub"
        wrapMode: Text.Wrap
        text: T.tr("When you take it back, workspaces and windows go back where they were.")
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
            text: root.wizard ? T.tr("Lend and continue") : T.tr("Lend")
            onClicked: {
                const out = root.output, wiz = root.wizard;
                Nav.dialog = "";
                Service.act("lend", { output: out }, () => {
                    if (wiz)
                        Nav.open("new-seat", out);
                    else
                        Notify.show(T.f("{screen} lent: free for the seats", { screen: Model.outputNameOf(out) }), T.tr("Undo"), () => Actions.reclaim(out));
                });
            }
        }
    ]

    // a screen drawn to its proportions, with its name below
    component Screen: ColumnLayout {
        id: scr

        property var out: null
        readonly property real ratio: {
            const m = scr.out && scr.out.mode ? scr.out.mode.split("x").map(Number) : [16, 9];
            return m[0] / m[1];
        }

        spacing: Theme.px(6)

        Rectangle {
            Layout.alignment: Qt.AlignHCenter
            implicitHeight: Theme.px(54)
            implicitWidth: Math.min(Theme.px(110), implicitHeight * scr.ratio)
            radius: Theme.px(9)
            color: Theme.mix(Theme.seat(1), Theme.c1, 0.16)
            border.width: Theme.px(2)
            border.color: Theme.seat(1)

            Icon {
                anchors.centerIn: parent
                name: Model.outputIcon(scr.out)
                color: Theme.seat(1)
            }
        }
        Txt {
            Layout.alignment: Qt.AlignHCenter
            style: "sub"
            text: scr.out ? (Model.outputKind(scr.out) === "laptop" ? T.tr("Laptop") : Model.maker(scr.out.maker) || scr.out.name) : ""
        }
    }
}
