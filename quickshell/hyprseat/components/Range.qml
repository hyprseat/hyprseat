import QtQuick
import qs.services

// A level from 0 to 100 (the volume): a thick track, a tall thin handle.
Item {
    id: root

    property real value: 0
    property string label

    signal moved(real value)

    implicitHeight: Theme.px(30)
    implicitWidth: Theme.px(200)
    activeFocusOnTab: true
    Accessible.role: Accessible.Slider
    Accessible.name: label
    Keys.onLeftPressed: moved(Math.max(0, value - 5))
    Keys.onRightPressed: moved(Math.min(100, value + 5))

    readonly property real at: width * Math.max(0, Math.min(100, value)) / 100

    Rectangle {
        anchors.verticalCenter: parent.verticalCenter
        width: parent.width
        height: Theme.px(14)
        radius: height / 2
        color: Theme.c3

        Rectangle {
            width: Math.max(height, root.at)
            height: parent.height
            radius: height / 2
            color: Theme.p
        }
    }

    Rectangle {
        x: Math.max(0, Math.min(root.width - width, root.at - width / 2))
        anchors.verticalCenter: parent.verticalCenter
        width: Theme.px(6)
        height: Theme.px(30)
        radius: Theme.px(3)
        color: Theme.p
        border.width: 0

        Rectangle {
            anchors.fill: parent
            anchors.margins: -Theme.px(4)
            z: -1
            radius: Theme.px(5)
            color: Theme.c1
        }
    }

    Rectangle {
        anchors.fill: parent
        anchors.margins: -Theme.px(6)
        radius: Theme.px(8)
        color: "transparent"
        border.width: 2
        border.color: Theme.p
        visible: root.activeFocus
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        preventStealing: true
        function set(x) {
            root.moved(Math.round(Math.max(0, Math.min(1, x / root.width)) * 100));
        }
        onPressed: e => set(e.x)
        onPositionChanged: e => set(e.x)
        onWheel: w => root.moved(Math.max(0, Math.min(100, root.value + (w.angleDelta.y > 0 ? 5 : -5))))
    }
}
