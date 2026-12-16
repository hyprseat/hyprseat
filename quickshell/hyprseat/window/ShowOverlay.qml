pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import QtQuick.Effects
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
            color: Qt.rgba(0, 0, 0, 0.28)
            opacity: 0
            Component.onCompleted: opacity = 1

            Behavior on opacity {
                NumberAnimation {
                    duration: Theme.d2
                }
            }
        }

        // its shadow, under the card
        RectangularShadow {
            anchors.fill: box
            offset.y: Theme.px(30)
            blur: Theme.px(80)
            radius: box.radius
            color: Qt.rgba(0, 0, 0, 0.5)
            opacity: box.opacity
            scale: box.scale
        }

        Rectangle {
            id: box

            anchors.centerIn: parent
            width: Math.max(Theme.px(260), col.implicitWidth + Theme.px(144))
            height: col.implicitHeight + Theme.px(96)
            radius: Theme.px(40)
            color: Theme.alpha(Theme.c1, 0.88)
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
                spacing: Theme.px(22)

                // the number in a ring that empties in the five seconds it stays
                Item {
                    id: ring

                    property real rest: 1

                    Layout.alignment: Qt.AlignHCenter
                    implicitWidth: Theme.px(112)
                    implicitHeight: Theme.px(112)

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
                                radiusX: ring.width / 2 - Theme.px(8)
                                radiusY: radiusX
                                startAngle: 0
                                sweepAngle: 360
                            }
                        }
                        ShapePath {
                            fillColor: "transparent"
                            strokeColor: Theme.seat(1)
                            strokeWidth: Theme.px(5)
                            capStyle: ShapePath.RoundCap

                            PathAngleArc {
                                centerX: ring.width / 2
                                centerY: ring.height / 2
                                radiusX: ring.width / 2 - Theme.px(8)
                                radiusY: radiusX
                                startAngle: -90
                                sweepAngle: 360 * ring.rest
                            }
                        }
                    }
                    // from full again each time Show is pressed, with the five seconds
                    NumberAnimation {
                        id: empty

                        target: ring
                        property: "rest"
                        from: 1
                        to: 0
                        duration: 5000
                    }
                    function start(): void {
                        ring.rest = 1;
                        if (!Theme.still)
                            empty.restart();
                    }
                    Component.onCompleted: start()
                    Connections {
                        target: Overlay

                        function onAtChanged(): void {
                            ring.start();
                        }
                    }

                    Txt {
                        anchors.centerIn: parent
                        size: 52
                        font.weight: Font.DemiBold
                        color: Theme.seat(1)
                        text: "1"
                    }
                }
                Txt {
                    Layout.alignment: Qt.AlignHCenter
                    size: 64
                    font.weight: Font.DemiBold
                    font.letterSpacing: -0.03 * size
                    text: T.tr("Main")
                }
                Txt {
                    Layout.alignment: Qt.AlignHCenter
                    style: "sub"
                    size: 20
                    text: (win.o ? Model.outputName(win.o) + " • " : "") + win.modelData.name
                }
            }
        }
    }
}
