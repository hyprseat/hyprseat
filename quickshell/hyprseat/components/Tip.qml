import QtQuick
import qs.services

// A short name shown under what the pointer rests on, after a moment.
Rectangle {
    id: root

    property string text
    property bool shown: false

    visible: opacity > 0
    opacity: shown && text !== "" && delay.done ? 1 : 0
    z: 1000
    anchors.top: parent.bottom
    anchors.topMargin: Theme.px(6)
    anchors.horizontalCenter: parent.horizontalCenter
    implicitWidth: label.implicitWidth + Theme.px(16)
    implicitHeight: label.implicitHeight + Theme.px(8)
    radius: Theme.px(8)
    color: Theme.on

    Behavior on opacity {
        NumberAnimation {
            duration: 120
        }
    }

    Timer {
        id: delay

        property bool done: false

        interval: 600
        running: root.shown && root.text !== ""
        onRunningChanged: if (!running && !root.shown) done = false
        onTriggered: done = true
    }

    onShownChanged: if (!shown) delay.done = false

    Text {
        id: label

        anchors.centerIn: parent
        text: root.text
        color: Theme.bg
        font.family: Theme.font
        font.pixelSize: Theme.px(12)
        renderType: Text.NativeRendering
    }
}
