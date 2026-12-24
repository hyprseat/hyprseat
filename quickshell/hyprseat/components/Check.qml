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
    property color surface: Theme.c2
    default property alias extra: extraRow.data

    signal toggled

    implicitHeight: row.implicitHeight + (boxed ? Theme.px(24) : 0)
    implicitWidth: row.implicitWidth + (boxed ? Theme.px(28) : 0)
    opacity: enabled ? 1 : 0.45
    activeFocusOnTab: enabled
    Accessible.role: radio ? Accessible.RadioButton : Accessible.CheckBox
    Accessible.name: label
    Accessible.description: hint
    Accessible.checkable: true
    Accessible.checked: checked
    Accessible.onPressAction: toggled()
    Accessible.onToggleAction: toggled()
    Keys.onSpacePressed: toggled()
    Keys.onReturnPressed: toggled()

    Rectangle {
        anchors.fill: parent
        visible: root.boxed
        radius: Theme.px(16)
        color: root.surface
        border.width: root.activeFocus ? 2 : 0
        border.color: Theme.p
    }
    Ring {
        visible: root.activeFocus && !root.boxed
    }

    RowLayout {
        id: row

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.leftMargin: root.boxed ? Theme.px(14) : 0
        anchors.rightMargin: root.boxed ? Theme.px(14) : 0
        spacing: Theme.px(12)

        // by its label's first line when it has a hint below; centred with what it carries
        // in front (a seat's chip, an icon), as that is
        Rectangle {
            readonly property bool atTop: root.hint !== "" && extraRow.children.length === 0

            Layout.alignment: atTop ? Qt.AlignTop : Qt.AlignVCenter
            Layout.topMargin: atTop ? Theme.px(2) : 0
            implicitWidth: Theme.px(20)
            implicitHeight: Theme.px(20)
            radius: root.radio ? width / 2 : Theme.px(6)
            color: root.checked && !root.radio ? Theme.p : "transparent"
            border.width: root.checked && !root.radio ? 0 : Theme.px(2)
            border.color: root.checked ? Theme.p : Theme.ol

            // a radio: a dot in the ring
            Rectangle {
                anchors.centerIn: parent
                visible: root.radio && root.checked
                width: Theme.px(10)
                height: width
                radius: width / 2
                color: Theme.p
            }
            Icon {
                anchors.centerIn: parent
                visible: root.checked && !root.radio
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
                Accessible.ignored: true
            }
            Txt {
                Layout.fillWidth: true
                visible: root.hint !== ""
                style: "sub"
                text: root.hint
                wrapMode: Text.Wrap
                Accessible.ignored: true
            }
        }
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: root.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        onClicked: if (root.enabled) root.toggled()
    }
}
