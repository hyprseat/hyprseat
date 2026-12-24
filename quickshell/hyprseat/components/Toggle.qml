import QtQuick
import qs.services

// An on/off switch: the knob grows and slides when on.
Item {
    id: root

    property bool checked: false
    property string label    // what it switches, for screen readers

    signal toggled(bool on)

    implicitWidth: Theme.px(52)
    implicitHeight: Theme.px(32)
    opacity: enabled ? 1 : 0.38
    activeFocusOnTab: enabled
    Accessible.role: Accessible.CheckBox
    Accessible.name: label
    Accessible.checked: checked
    Accessible.checkable: true
    Accessible.onPressAction: toggled(!checked)
    Accessible.onToggleAction: toggled(!checked)
    Keys.onSpacePressed: toggled(!checked)
    Keys.onReturnPressed: toggled(!checked)

    Rectangle {
        anchors.fill: parent
        radius: height / 2
        color: root.checked ? Theme.p : Theme.c3
        border.width: root.checked ? 0 : Theme.px(2)
        border.color: Theme.ol

        Behavior on color {
            ColorAnimation {
                duration: Theme.d1
            }
        }

        Rectangle {
            property real side: Theme.px(root.checked ? 24 : 16)

            width: side
            height: side
            radius: side / 2
            x: root.checked ? Theme.px(24) : Theme.px(8)
            y: (parent.height - side) / 2
            color: root.checked ? Theme.onp : Theme.ol

            Behavior on x {
                NumberAnimation {
                    duration: Theme.d2
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.spring
                }
            }

            Behavior on side {
                NumberAnimation {
                    duration: Theme.d2
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.spring
                }
            }
        }
    }

    Rectangle {
        anchors.fill: parent
        anchors.margins: -Theme.px(4)
        radius: height / 2
        color: "transparent"
        border.width: 2
        border.color: Theme.p
        visible: root.activeFocus
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: root.toggled(!root.checked)
    }
}
