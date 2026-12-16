import QtQuick
import qs.services

// A seat's number in its colour: small in lists, medium on cards, large in headers. The number is
// always there, so seats are told apart without telling colours apart.
Rectangle {
    id: root

    property int number: 1
    property int colour: number
    property string size: "m"    // s, m, l
    readonly property real side: size === "s" ? 22 : size === "l" ? 44 : 28
    readonly property color k: Theme.seat(colour)

    implicitWidth: Theme.px(side)
    implicitHeight: Theme.px(side)
    radius: Theme.px(size === "s" ? 7 : size === "l" ? 15 : 10)
    color: Theme.alpha(k, 0.15)
    border.width: Math.max(1, Theme.px(1.5))
    border.color: Theme.alpha(k, 0.5)
    Accessible.role: Accessible.StaticText
    Accessible.name: T.f("Seat {n}", { n: number })

    Text {
        anchors.centerIn: parent
        text: root.number
        color: root.k
        font.family: Theme.font
        font.weight: Font.DemiBold
        font.pixelSize: Theme.px(root.size === "s" ? 11 : root.size === "l" ? 19 : 13)
        renderType: Text.NativeRendering
    }
}
