import QtQuick
import qs.services

// A person's initial in a circle, in the colour of the seat they sit at.
Rectangle {
    id: root

    property string user
    property string name    // their full name, if known
    property int colour: 0  // the seat's colour number; 0: none
    property real side: 32

    implicitWidth: Theme.px(side)
    implicitHeight: Theme.px(side)
    radius: width / 2
    color: colour > 0 ? Theme.seat(colour) : Theme.c3
    Accessible.ignored: true

    Text {
        anchors.centerIn: parent
        text: (root.name || root.user || "?").charAt(0).toUpperCase()
        textFormat: Text.PlainText
        color: root.colour > 0 ? Theme.bg : Theme.onv
        font.family: Theme.font
        font.weight: Font.DemiBold
        font.pixelSize: Math.round(root.width * 0.42)
        renderType: Text.NativeRendering
    }
}
