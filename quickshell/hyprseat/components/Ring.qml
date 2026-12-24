import QtQuick
import qs.services

// Around what has the keyboard, for what has no line of its own to say it with.
Rectangle {
    anchors.fill: parent
    anchors.margins: -Theme.px(4)
    radius: Theme.rs
    color: "transparent"
    border.width: 2
    border.color: Theme.p
    visible: parent.activeFocus
}
