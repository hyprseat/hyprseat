pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import qs.services
import qs.components

// Hyprseat's window: the sections on the left, the page on the right; dialogs over it.
FloatingWindow {
    id: win

    title: "Hyprseat"
    implicitWidth: 1120
    implicitHeight: 780
    minimumSize: Qt.size(880, 600)
    color: Theme.alpha(Theme.bg, Theme.dark ? 0.84 : 0.9)
    onVisibleChanged: if (!visible) Nav.windowOpen = false

    Shortcut {
        sequences: ["Ctrl+K"]
        onActivated: Nav.ask("search")
    }
    Shortcut {
        sequences: [StandardKey.Close, "Ctrl+Q"]
        onActivated: Nav.windowOpen = false
    }
    Shortcut {
        sequence: "Escape"
        onActivated: {
            if (Nav.dialog !== "")
                Nav.dialog = "";
            else if (Nav.page === "seat")
                Nav.page = "seats";
        }
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        Sidebar {
            Layout.fillHeight: true
            Layout.preferredWidth: Theme.px(236)
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            Loader {
                id: page

                anchors.fill: parent
                source: {
                    const p = {
                        seats: "pages/SeatsPage.qml",
                        seat: "pages/SeatPage.qml",
                        screens: "pages/ScreensPage.qml",
                        devices: "pages/DevicesPage.qml",
                        drives: "pages/DrivesPage.qml",
                        setups: "pages/SetupsPage.qml",
                        people: "pages/PeoplePage.qml",
                        system: "pages/SystemPage.qml",
                        settings: "pages/SettingsPage.qml"
                    }[Nav.page];
                    return p || "pages/SeatsPage.qml";
                }
            }

            ServiceDown {
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: Theme.px(24)
            }

            Snacks {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: Theme.px(24)
                width: Math.min(parent.width - Theme.px(48), Theme.px(520))
            }
        }
    }

    Dialogs {
        anchors.fill: parent
    }

    Component.onCompleted: Doctor.run()
}
