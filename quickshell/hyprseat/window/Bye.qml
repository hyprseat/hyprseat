pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Wayland
import qs.services
import qs.components

// "Bye, giulia": on each of the seat's screens for a moment after Sign out, before the desktop
// closes (Actions.signOut). As the service's own splash when it stops a seat (hyprseat-overlay
// --splash stop), drawn here because the desktop ends by itself.
Variants {
    model: Quickshell.screens

    PanelWindow {
        id: win

        required property var modelData
        readonly property var look: Model.look(Service.mySeat)
        readonly property color k: look.number ? Theme.seat(look.colour) : Theme.p
        readonly property real u: Math.min(height / 720, width / 1280)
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
        WlrLayershell.namespace: "hyprseat-splash"
        WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive
        color: "#0d0e12"

        Item {
            anchors.fill: parent
            opacity: 0
            Component.onCompleted: opacity = 1

            Behavior on opacity {
                NumberAnimation {
                    duration: Theme.d2
                }
            }

            // the seat's light in the middle, Hyprseat's at the bottom left
            Glow {
                x: parent.width / 2
                y: parent.height * 0.36
                r: parent.width * 0.55
                c: win.k
                a: 0.13
            }
            Glow {
                x: parent.width * 0.06
                y: parent.height * 1.02
                r: parent.width * 0.42
                c: "#785cc7"
                a: 0.3
            }

            Rectangle {
                id: tile

                visible: win.look.number > 0
                x: (parent.width - width) / 2
                y: parent.height / 2 - 170 * win.u
                width: 130 * win.u
                height: width
                radius: 36 * win.u
                color: Theme.mix(win.k, "#0d0e12", 0.2)
                border.width: 3 * win.u
                border.color: Theme.alpha(win.k, 0.75)

                Glow {
                    z: -1
                    x: tile.width / 2
                    y: tile.height / 2
                    r: 120 * win.u
                    c: win.k
                    a: 0.3
                }
                Text {
                    anchors.centerIn: parent
                    text: win.look.number
                    textFormat: Text.PlainText
                    color: win.k
                    font.family: Theme.font
                    font.weight: Font.Bold
                    font.pixelSize: 64 * win.u
                }
            }
            Text {
                id: hello

                anchors.horizontalCenter: parent.horizontalCenter
                y: (tile.visible ? tile.y + 220 * win.u : parent.height / 2 - 30 * win.u) - height / 2
                width: parent.width * 0.86
                horizontalAlignment: Text.AlignHCenter
                fontSizeMode: Text.HorizontalFit
                minimumPixelSize: 12
                text: T.f("Bye, {user}", { user: Service.me })
                textFormat: Text.PlainText
                color: "#e7e3f1"
                font.family: Theme.font
                font.weight: Font.Bold
                font.pixelSize: 84 * win.u
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                y: hello.y + hello.height / 2 + 74 * win.u - height / 2
                text: T.f("{seat} is closing", { seat: Service.mySeat })
                textFormat: Text.PlainText
                color: "#b8b4c3"
                font.family: Theme.font
                font.pixelSize: 24 * win.u
            }

            // Hyprseat, and the screen with the time
            Logo {
                x: 40 * win.u
                y: parent.height - 43 * win.u - height / 2
                side: 22 * win.u / Theme.k
                back: Theme.alpha("#e7e3f1", 0.75)
                front: Theme.alpha(Theme.p, 0.75)
            }
            Text {
                x: 72 * win.u
                y: parent.height - 43 * win.u - height / 2
                text: "Hyprseat"
                textFormat: Text.PlainText
                color: Theme.alpha("#e7e3f1", 0.7)
                font.family: Theme.font
                font.pixelSize: 15 * win.u
            }
            Text {
                anchors.right: parent.right
                anchors.rightMargin: 40 * win.u
                y: parent.height - 43 * win.u - height / 2
                text: [Model.outputName(win.o), Qt.formatTime(new Date(), "hh:mm")].filter(x => x).join(" • ")
                textFormat: Text.PlainText
                color: Theme.alpha("#e7e3f1", 0.7)
                font.family: Theme.font
                font.pixelSize: 15 * win.u
            }
        }
    }

    // a soft round light of `c` centred at (x, y)
    component Glow: Item {
        id: g

        property real r
        property color c
        property real a

        Rectangle {
            x: -g.r
            y: -g.r
            width: g.r * 2
            height: width
            radius: g.r
            gradient: null
            color: "transparent"

            Canvas {
                anchors.fill: parent
                onPaint: {
                    const ctx = getContext("2d");
                    const grad = ctx.createRadialGradient(g.r, g.r, 0, g.r, g.r, g.r);
                    const col = (al) => Qt.rgba(g.c.r, g.c.g, g.c.b, al);
                    grad.addColorStop(0, col(g.a));
                    grad.addColorStop(0.5, col(g.a * 0.35));
                    grad.addColorStop(1, col(0));
                    ctx.fillStyle = grad;
                    ctx.fillRect(0, 0, width, height);
                }
            }
        }
    }
}
