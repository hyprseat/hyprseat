pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Effects
import Quickshell
import Quickshell.Wayland
import Quickshell.Hyprland
import qs.services
import qs.components

// The app launcher of Hyprseat's desktop for someone without their own (`hyprseat-app
// --launcher`, Super+Space there): the installed apps, found by typing; Enter or a click starts
// one, Escape or a click beside it closes it. On the screen in focus.
PanelWindow {
    id: win

    property string query: ""
    property int at: 0
    readonly property var apps: {
        const q = win.query.trim().toLowerCase();
        const all = DesktopEntries.applications.values.filter(e => !e.noDisplay);
        const hit = e => [e.name, e.genericName].concat(e.keywords || []).some(s => String(s || "").toLowerCase().includes(q));
        // names that start with what is typed first, then the others, each by name
        const starts = e => String(e.name).toLowerCase().startsWith(q) ? 0 : 1;
        return all.filter(e => !q || hit(e)).sort((a, b) => starts(a) - starts(b) || String(a.name).localeCompare(String(b.name)));
    }

    // the apps shown at once: as many as a small screen has room for, eight at most
    readonly property real rest: search.implicitHeight + keys.implicitHeight + Theme.px(44)
    readonly property int rows: Math.max(2, Math.min(8, Math.floor((height - Theme.px(32) - rest) / Theme.px(48))))

    function run(e: var): void {
        if (!e)
            return;
        e.execute();
        Nav.launcher = false;
    }

    screen: Quickshell.screens.find(s => s.name === Hyprland.focusedMonitor?.name) ?? Quickshell.screens[0]
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "hyprseat-launcher"
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive
    color: "transparent"

    // a click beside it closes it
    MouseArea {
        anchors.fill: parent
        onClicked: Nav.launcher = false
    }

    RectangularShadow {
        anchors.fill: box
        offset.y: Theme.px(24)
        blur: Theme.px(60)
        radius: box.radius
        color: Qt.rgba(0, 0, 0, 0.45)
    }

    Rectangle {
        id: box

        anchors.horizontalCenter: parent.horizontalCenter
        // (where it is does not depend on how many apps there are: it stays there while one types)
        y: Math.min(parent.height * 0.22, (parent.height - win.rest - win.rows * Theme.px(48)) / 2)
        width: Math.min(Theme.px(560), parent.width - Theme.px(32))
        height: col.implicitHeight + Theme.px(24)
        radius: Theme.px(28)
        color: Theme.alpha(Theme.c1, 0.96)
        border.width: 1
        border.color: Theme.olv

        // clicks on it stay on it
        MouseArea {
            anchors.fill: parent
        }

        ColumnLayout {
            id: col

            anchors.fill: parent
            anchors.margins: Theme.px(12)
            spacing: Theme.px(8)

            Field {
                id: search

                Layout.fillWidth: true
                icon: "search"
                hint: T.tr("Search apps")
                label: T.tr("Search apps")
                Component.onCompleted: input.forceActiveFocus()
                onTextChanged: {
                    win.query = text;
                    win.at = 0;
                }
                onAccepted: win.run(win.apps[win.at])
                input.Keys.onPressed: ev => {
                    if (ev.key === Qt.Key_Escape) {
                        Nav.launcher = false;
                    } else if (ev.key === Qt.Key_Down || (ev.key === Qt.Key_Tab && !(ev.modifiers & Qt.ShiftModifier))) {
                        win.at = Math.min(win.at + 1, win.apps.length - 1);
                    } else if (ev.key === Qt.Key_Up || ev.key === Qt.Key_Backtab) {
                        win.at = Math.max(win.at - 1, 0);
                    } else {
                        return;
                    }
                    ev.accepted = true;
                }
            }

            ListView {
                id: list

                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(count, win.rows) * Theme.px(48)
                visible: count > 0
                clip: true
                model: win.apps
                currentIndex: win.at
                highlightMoveDuration: Theme.d1
                boundsBehavior: Flickable.StopAtBounds

                delegate: Rectangle {
                    id: row

                    required property var modelData
                    required property int index

                    width: list.width
                    height: Theme.px(48)
                    radius: Theme.px(16)
                    color: index === win.at ? Theme.sc : hover.containsMouse ? Theme.c2 : "transparent"

                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: Theme.px(12)
                        anchors.rightMargin: Theme.px(12)
                        spacing: Theme.px(12)

                        Image {
                            Layout.preferredWidth: Theme.px(28)
                            Layout.preferredHeight: Theme.px(28)
                            sourceSize.width: Theme.px(28)
                            sourceSize.height: Theme.px(28)
                            source: row.modelData.icon ? Quickshell.iconPath(row.modelData.icon, "application-x-executable") : Quickshell.iconPath("application-x-executable", true)
                            asynchronous: true
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0

                            Txt {
                                Layout.fillWidth: true
                                text: row.modelData.name
                                color: row.index === win.at ? Theme.onsc : Theme.on
                            }
                            Txt {
                                Layout.fillWidth: true
                                visible: text !== ""
                                style: "sub"
                                text: row.modelData.genericName || row.modelData.comment || ""
                            }
                        }
                    }

                    MouseArea {
                        id: hover

                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: win.run(row.modelData)
                    }
                }
            }

            Txt {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.px(12)
                Layout.bottomMargin: Theme.px(4)
                visible: win.apps.length === 0
                style: "sub"
                text: T.tr("No app by that name")
            }

            // the desktop's other keys
            Flow {
                id: keys

                Layout.fillWidth: true
                Layout.leftMargin: Theme.px(8)
                Layout.topMargin: Theme.px(4)
                spacing: Theme.px(16)

                Repeater {
                    model: [
                        { keys: ["Super", "Space"], what: T.tr("Apps") },
                        { keys: ["Super", "↵"], what: T.tr("Terminal") },
                        { keys: ["Super", "B"], what: T.tr("Browser") },
                        { keys: ["Super", "Q"], what: T.tr("Close the window") },
                        { keys: ["Super", "L"], what: T.tr("Lock") },
                        { keys: ["Super", "Shift", "E"], what: T.tr("Sign out") }
                    ]

                    delegate: Row {
                        id: hintRow

                        required property var modelData

                        spacing: Theme.px(4)

                        Repeater {
                            model: hintRow.modelData.keys

                            delegate: Kbd {
                                required property string modelData

                                text: modelData
                            }
                        }
                        Txt {
                            anchors.verticalCenter: parent.verticalCenter
                            leftPadding: Theme.px(4)
                            style: "sub"
                            text: hintRow.modelData.what
                        }
                    }
                }
            }
        }
    }
}
