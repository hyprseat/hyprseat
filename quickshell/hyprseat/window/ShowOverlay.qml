pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import qs.services
import qs.components

// Show, for the main seat: over whatever is on each of its screens, its number, its name and
// the screen's, for five seconds; clicks pass through. (A seat's own screens are shown by the
// service: `show`.)
Variants {
    model: Overlay.shown ? Quickshell.screens : []

    PanelWindow {
        id: win

        required property var modelData
        readonly property var o: Model.output(modelData.name)

        screen: modelData
        anchors {
            top: true
            bottom: true
            left: true
            right: true
        }
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "hyprseat-show"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        color: "transparent"
        mask: Region {}

        Rectangle {
            id: veil

            anchors.fill: parent
            color: Qt.rgba(0, 0, 0, 0.35)
            opacity: 0
            Component.onCompleted: opacity = 1

            Behavior on opacity {
                NumberAnimation {
                    duration: Theme.d2
                }
            }
        }

        Rectangle {
            id: box

            anchors.centerIn: parent
            width: Math.max(Theme.px(220), col.implicitWidth + Theme.px(64))
            height: col.implicitHeight + Theme.px(56)
            radius: Theme.px(28)
            color: Theme.c1
            border.width: Theme.px(2)
            border.color: Theme.seat(1)
            scale: Theme.still ? 1 : 0.9
            opacity: 0
            Component.onCompleted: {
                scale = 1;
                opacity = 1;
            }

            Behavior on scale {
                NumberAnimation {
                    duration: Theme.d3
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.spring
                }
            }
            Behavior on opacity {
                NumberAnimation {
                    duration: Theme.d1
                }
            }

            ColumnLayout {
                id: col

                anchors.centerIn: parent
                spacing: Theme.px(10)

                Rectangle {
                    Layout.alignment: Qt.AlignHCenter
                    implicitWidth: Theme.px(52)
                    implicitHeight: Theme.px(52)
                    radius: width / 2
                    color: Theme.c2
                    border.width: Theme.px(2)
                    border.color: Theme.alpha(Theme.seat(1), 0.4)

                    Txt {
                        anchors.centerIn: parent
                        size: 26
                        font.weight: Font.DemiBold
                        color: Theme.seat(1)
                        text: "1"
                    }
                }
                Txt {
                    Layout.alignment: Qt.AlignHCenter
                    size: 34
                    font.weight: Font.DemiBold
                    text: T.tr("Main")
                }
                Txt {
                    Layout.alignment: Qt.AlignHCenter
                    style: "sub"
                    text: (win.o ? Model.outputName(win.o) + " · " : "") + win.modelData.name
                }
            }
        }
    }
}
