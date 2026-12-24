import QtQuick
import qs.services

// A key on the keyboard: Esc, Enter, Ctrl K.
Rectangle {
    property string text
    property bool told: true    // to a screen reader

    implicitWidth: label.implicitWidth + Theme.px(14)
    implicitHeight: label.implicitHeight + Theme.px(6)
    radius: Theme.px(7)
    color: Theme.c3

    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Theme.px(2)
        radius: parent.radius
        color: Theme.olv
    }

    Txt {
        id: label

        anchors.centerIn: parent
        style: "mono"
        font.weight: Font.Medium
        text: parent.text
        Accessible.ignored: !parent.told
    }
}
