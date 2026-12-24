pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Effects
import Quickshell
import Quickshell.Wayland
import Quickshell.Hyprland
import qs.services
import qs.components

// A notice of the service where no notification daemon shows it (Hyprseat's own desktop has none):
// at the top of the screen in focus, in the looks of the countdown (LeaveOverlay), and at the
// bottom while that one is there. One at a time, for some seconds or until a click; it takes no
// keys, and no clicks but its own.
Variants {
    model: Notices.current ? [Notices.current] : []

    PanelWindow {
        id: win

        required property var modelData
        // (again as the time passes: a seat that stops says how long is left)
        readonly property var words: Overlay.now ? Notices.words(modelData) : null
        readonly property var look: Model.look(Service.mySeat)
        // the screen in focus as it comes: it does not follow the pointer from then on
        property var at: null

        Component.onCompleted: at = Quickshell.screens.find(s => s.name === Hyprland.focusedMonitor?.name) ?? Quickshell.screens[0]
        screen: at
        visible: at !== null
        anchors.top: !Overlay.leaving
        anchors.bottom: Overlay.leaving
        margins.top: Theme.px(64)
        margins.bottom: Theme.px(64)
        implicitWidth: card.width + Theme.px(120)
        implicitHeight: card.height + Theme.px(120)
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "hyprseat-notice"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        color: "transparent"
        mask: Region {
            item: card
        }

        // what asks something of the person stays longer; a seat that stops, until it does
        Timer {
            running: true
            interval: win.words.expire || (win.words.urgency ? 30000 : 8000)
            onTriggered: Notices.dismiss()
        }

        RectangularShadow {
            anchors.fill: card
            offset.y: Theme.px(16)
            blur: Theme.px(48)
            radius: card.radius
            color: Qt.rgba(0, 0, 0, 0.45)
            opacity: card.opacity
            scale: card.scale
        }

        Rectangle {
            id: card

            anchors.horizontalCenter: parent.horizontalCenter
            y: Theme.px(24)
            width: row.implicitWidth + Theme.px(48)
            height: row.implicitHeight + Theme.px(40)
            radius: Theme.px(28)
            color: Theme.alpha(Theme.c1, 0.94)
            border.width: Theme.px(2)
            border.color: Theme.alpha(win.look.number ? Theme.seat(win.look.colour) : Theme.p, 0.7)
            opacity: 0
            scale: Theme.still ? 1 : 0.94
            Accessible.role: Accessible.AlertMessage
            Accessible.name: win.words.title
            Component.onCompleted: {
                opacity = 1;
                scale = 1;
            }

            Behavior on opacity {
                NumberAnimation {
                    duration: Theme.d1
                }
            }
            Behavior on scale {
                NumberAnimation {
                    duration: Theme.d3
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.spring
                }
            }

            MouseArea {
                anchors.fill: parent
                onClicked: {
                    Notices.told(win.modelData);
                    Notices.dismiss();
                }
            }

            RowLayout {
                id: row

                anchors.centerIn: parent
                spacing: Theme.px(20)

                IconBox {
                    name: Notices.symbol(win.modelData)
                    box: 48
                    iconSize: 24
                }
                ColumnLayout {
                    Layout.maximumWidth: Theme.px(360)
                    spacing: Theme.px(4)

                    Txt {
                        Layout.fillWidth: true
                        style: "t3"
                        text: win.words.title
                        wrapMode: Text.Wrap
                    }
                    Txt {
                        Layout.fillWidth: true
                        visible: text !== ""
                        style: "sub"
                        wrapMode: Text.Wrap
                        text: win.words.body
                    }
                    Btn {
                        visible: !!win.words.action
                        Layout.topMargin: Theme.px(10)
                        kind: "fill"
                        size: "sm"
                        icon: "logout"
                        text: win.words.action ? win.words.action[1] : ""
                        onClicked: Actions.signOut()
                    }
                }
            }
        }
    }
}
