import QtQuick
import qs.services

// An icon in a rounded square, at the start of a row.
Rectangle {
    property alias name: icon.name
    property alias fill: icon.fill
    property color fg: Theme.onv
    property real box: 40
    property alias iconSize: icon.size

    implicitWidth: Theme.px(box)
    implicitHeight: Theme.px(box)
    radius: Theme.px(box * 13 / 40)
    color: Theme.c3

    Icon {
        id: icon

        anchors.centerIn: parent
        color: parent.fg
    }
}
