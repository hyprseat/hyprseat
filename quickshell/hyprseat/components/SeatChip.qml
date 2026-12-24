import QtQuick
import qs.services

// A seat's number in its colour: small in lists, medium on cards, large in headers. The number is
// always there, so seats are told apart without telling colours apart.
Rectangle {
    id: root

    property int number: 1
    property int colour: number
    property string size: "m"    // s, m, l, xl (a seat's page)
    readonly property real side: ({ s: 22, l: 44, xl: 56 })[size] || 28
    readonly property color k: Theme.seat(colour)

    implicitWidth: Theme.px(side)
    implicitHeight: Theme.px(side)
    radius: Theme.px(({ s: 7, l: 15, xl: 18 })[size] || 10)
    color: Theme.alpha(k, 0.15)
    border.width: Math.max(1, Theme.px(1.5))
    border.color: Theme.alpha(k, 0.5)
    Accessible.role: Accessible.StaticText
    Accessible.name: T.f("Seat {n}", { n: number })

    Text {
        anchors.centerIn: parent
        text: root.number > 0 ? root.number : "·"
        textFormat: Text.PlainText
        color: root.k
        font.family: Theme.font
        font.weight: Font.DemiBold
        font.pixelSize: Theme.px(({ s: 11, l: 19, xl: 24 })[root.size] || 13)
        renderType: Text.NativeRendering
    }
}
