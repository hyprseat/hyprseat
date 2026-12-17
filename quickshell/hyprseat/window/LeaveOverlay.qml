pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import QtQuick.Effects
import Quickshell
import Quickshell.Wayland
import qs.services
import qs.components

// A seat asked to stop (Stop with Ask to leave): on each of its screens, at the top, the time
// left in a ring of the seat's colour, who stops it, Sign out now and Hide. Over what is there,
// taking no keys and no clicks but its own: there is work to save. Hidden, it comes back for the
// last seconds. Off with the countdown setting (Settings, for the whole computer).
Variants {
    model: Overlay.leaving ? Quickshell.screens : []

    PanelWindow {
        id: win

        required property var modelData
        readonly property var look: Model.look(Service.mySeat)
        readonly property bool late: Overlay.left <= Overlay.last
        readonly property color k: late ? Theme.err : look.number ? Theme.seat(look.colour) : Theme.p

        screen: modelData
        anchors.top: true
        margins.top: Theme.px(64)
        implicitWidth: card.width + Theme.px(120)
        implicitHeight: card.height + Theme.px(120)
        exclusionMode: ExclusionMode.Ignore
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "hyprseat-leave"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
        color: "transparent"
        mask: Region {
            item: card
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
            border.color: Theme.alpha(win.k, 0.7)
            opacity: 0
            scale: Theme.still ? 1 : 0.94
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
            Behavior on border.color {
                ColorAnimation {
                    duration: Theme.d2
                }
            }

            RowLayout {
                id: row

                anchors.centerIn: parent
                spacing: Theme.px(20)

                // the time left, in a ring that empties with it
                Item {
                    id: ring

                    readonly property real all: Math.max(1, Overlay.leaveUntil - Overlay.leaveFrom)

                    Layout.alignment: Qt.AlignVCenter
                    implicitWidth: Theme.px(84)
                    implicitHeight: Theme.px(84)

                    Shape {
                        anchors.fill: parent
                        preferredRendererType: Shape.CurveRenderer

                        ShapePath {
                            fillColor: "transparent"
                            strokeColor: Theme.c3
                            strokeWidth: Theme.px(5)

                            PathAngleArc {
                                centerX: ring.width / 2
                                centerY: ring.height / 2
                                radiusX: ring.width / 2 - Theme.px(4)
                                radiusY: radiusX
                                startAngle: 0
                                sweepAngle: 360
                            }
                        }
                        ShapePath {
                            fillColor: "transparent"
                            strokeColor: win.k
                            strokeWidth: Theme.px(5)
                            capStyle: ShapePath.RoundCap

                            PathAngleArc {
                                centerX: ring.width / 2
                                centerY: ring.height / 2
                                radiusX: ring.width / 2 - Theme.px(4)
                                radiusY: radiusX
                                startAngle: -90
                                sweepAngle: 360 * Math.min(1, Overlay.left / ring.all)
                            }
                        }
                    }
                    Txt {
                        anchors.centerIn: parent
                        readonly property int s: Math.ceil(Overlay.left)

                        text: Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0")
                        font.family: Theme.mono
                        font.pixelSize: Theme.px(Overlay.left >= 600 ? 15 : 19)
                        font.weight: Font.DemiBold
                        color: win.late ? Theme.err : Theme.on
                    }
                }

                ColumnLayout {
                    Layout.alignment: Qt.AlignVCenter
                    Layout.maximumWidth: Theme.px(360)
                    spacing: Theme.px(4)

                    Txt {
                        Layout.fillWidth: true
                        style: "t3"
                        text: Overlay.noticeBy ? T.f("{admin} is stopping this seat", { admin: Overlay.noticeBy }) : T.tr("This seat is being stopped")
                        elide: Text.ElideRight
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        wrapMode: Text.WordWrap
                        text: T.tr("Save what you are doing: when the time is up, what is open closes.")
                    }
                    RowLayout {
                        Layout.topMargin: Theme.px(10)
                        spacing: Theme.px(8)

                        Btn {
                            kind: "fill"
                            size: "sm"
                            icon: "logout"
                            text: T.p("leave", "Sign out now")
                            onClicked: Actions.signOut()
                        }
                        Btn {
                            kind: "out"
                            size: "sm"
                            visible: !win.late
                            text: T.tr("Hide")
                            tip: T.f("It comes back for the last {n} seconds", { n: Overlay.last })
                            onClicked: Overlay.hideLeave()
                        }
                    }
                }
            }
        }
    }
}
