import QtQuick
import QtQuick.Layouts
import qs.services

// A box to tick (or, with `radio`, a round one among others), with its label and a hint below.
Item {
    id: root

    property bool checked: false
    property bool radio: false
    property string label
    property string hint
    property bool boxed: false   // on its own little surface, as the choices of a dialog
    default property alias extra: extraRow.data

    signal toggled

    implicitHeight: row.implicitHeight + (boxed ? Theme.px(24) : 0)
    implicitWidth: row.implicitWidth + (boxed ? Theme.px(28) : 0)
    opacity: enabled ? 1 : 0.45
    activeFocusOnTab: enabled
    Accessible.role: radio ? Accessible.RadioButton : Accessible.CheckBox
    Accessible.name: label
    Accessible.checked: checked
    Keys.onSpacePressed: toggled()
    Keys.onReturnPressed: toggled()

    Rectangle {
        anchors.fill: parent
        visible: root.boxed
        radius: Theme.px(16)
        color: Theme.c2
        border.width: root.activeFocus ? 2 : 0
        border.color: Theme.p
    }

    RowLayout {
        id: row

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.leftMargin: root.boxed ? Theme.px(14) : 0
        anchors.rightMargin: root.boxed ? Theme.px(14) : 0
        spacing: Theme.px(12)

        Rectangle {
            Layout.alignment: root.hint ? Qt.AlignTop : Qt.AlignVCenter
            Layout.topMargin: root.hint ? Theme.px(2) : 0
            implicitWidth: Theme.px(20)
            implicitHeight: Theme.px(20)
            radius: root.radio ? width / 2 : Theme.px(6)
            color: root.checked ? Theme.p : "transparent"
            border.width: root.checked ? 0 : Theme.px(2)
            border.color: Theme.ol

            Icon {
                anchors.centerIn: parent
                visible: root.checked
                name: "check"
                size: 16
                color: Theme.onp
            }
        }

        RowLayout {
            id: extraRow

            spacing: Theme.px(12)
            visible: children.length > 0
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.px(2)

            Txt {
                Layout.fillWidth: true
                text: root.label
                font.weight: Font.Medium
                wrapMode: Text.Wrap
            }
            Txt {
                Layout.fillWidth: true
                visible: root.hint !== ""
                style: "sub"
                text: root.hint
                wrapMode: Text.Wrap
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: root.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        onClicked: if (root.enabled) root.toggled()
    }
}
