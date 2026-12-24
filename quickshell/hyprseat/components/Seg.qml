import QtQuick
import QtQuick.Layouts
import qs.services

// One choice among a few, side by side. `options`: [{value, label, icon}]; `value` the chosen one.
Rectangle {
    id: root

    property var options: []
    property var value
    property string label
    property color tray: Theme.c2

    signal picked(var value)

    implicitHeight: Theme.px(40)
    implicitWidth: row.implicitWidth + Theme.px(8)
    radius: height / 2
    color: tray
    Accessible.role: Accessible.Grouping
    Accessible.name: label
    Keys.onPressed: e => Radio.arrows(e, root)

    RowLayout {
        id: row

        anchors.fill: parent
        anchors.margins: Theme.px(4)
        spacing: Theme.px(2)

        Repeater {
            model: root.options

            delegate: Rectangle {
                id: opt

                required property var modelData
                readonly property bool on: root.value === modelData.value

                Layout.fillWidth: true
                Layout.fillHeight: true
                implicitWidth: inner.implicitWidth + Theme.px(28)
                radius: height / 2
                color: on ? Theme.sc : "transparent"
                activeFocusOnTab: true
                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.label
                Accessible.checkable: true
                Accessible.checked: on
                Accessible.onPressAction: root.picked(modelData.value)
                Accessible.onToggleAction: root.picked(modelData.value)
                Keys.onSpacePressed: root.picked(modelData.value)
                Keys.onReturnPressed: root.picked(modelData.value)

                Behavior on color {
                    ColorAnimation {
                        duration: Theme.d1
                    }
                }

                Rectangle {
                    anchors.fill: parent
                    radius: parent.radius
                    color: Theme.on
                    opacity: area.containsMouse && !opt.on ? 0.06 : 0
                }

                Rectangle {
                    anchors.fill: parent
                    radius: parent.radius
                    color: "transparent"
                    border.width: 2
                    border.color: Theme.p
                    visible: opt.activeFocus
                }

                RowLayout {
                    id: inner

                    anchors.centerIn: parent
                    spacing: Theme.px(6)

                    Icon {
                        visible: !!opt.modelData.icon
                        name: opt.modelData.icon || ""
                        size: 18
                        color: opt.on ? Theme.onsc : Theme.onv
                    }

                    Text {
                        text: opt.modelData.label
                        textFormat: Text.PlainText
                        color: opt.on ? Theme.onsc : Theme.onv
                        font.family: Theme.font
                        font.weight: Font.Medium
                        font.pixelSize: Theme.px(13)
                        renderType: Text.NativeRendering
                    }
                }

                MouseArea {
                    id: area

                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.picked(opt.modelData.value)
                }
            }
        }
    }
}
