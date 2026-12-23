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
            else if (Nav.page === "layout")
                Nav.page = "seat";
        }
    }

    // the first time an admin opens it: the first start, once
    property bool welcomeAsked: false
    function maybeWelcome(): void {
        if (win.welcomeAsked || !Prefs.loaded || !Service.seatsKnown)
            return;
        win.welcomeAsked = true;
        if (Service.admin && !Prefs.onboarded && Nav.page === "seats" && Nav.dialog === "")
            Nav.page = "welcome";
    }
    Connections {
        target: Service

        function onSeatsKnownChanged(): void {
            win.maybeWelcome();
        }
    }
    Connections {
        target: Prefs

        function onLoadedChanged(): void {
            win.maybeWelcome();
        }
    }

    Loader {
        anchors.fill: parent
        active: Nav.page === "welcome"
        focus: active
        source: "pages/WelcomePage.qml"
    }

    RowLayout {
        anchors.fill: parent
        visible: Nav.page !== "welcome"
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
                // the page takes the keys (PageDown, End…) when nothing in it does, and again
                // when a dialog over it closes
                focus: Nav.page !== "welcome"
                Connections {
                    target: Nav

                    function onDialogChanged(): void {
                        if (Nav.dialog === "")
                            page.forceActiveFocus();
                    }
                }
                source: {
                    const p = {
                        seats: "pages/SeatsPage.qml",
                        seat: "pages/SeatPage.qml",
                        layout: "pages/LayoutPage.qml",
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
                id: down

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: Theme.px(24)
            }

            Snacks {
                id: snacks

                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: Theme.px(24)
                width: Math.min(parent.width - Theme.px(48), Theme.px(520))
            }

            Binding {
                target: Nav
                property: "covered"
                value: Math.max(down.visible ? down.height : 0, snacks.height) + (down.visible || snacks.height > 0 ? Theme.px(24) : 0)
            }
        }
    }

    Dialogs {
        anchors.fill: parent
    }

    Component.onCompleted: {
        Doctor.run();
        maybeWelcome();
    }
}
