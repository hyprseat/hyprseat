import QtQuick
import QtQuick.Layouts
import qs.services

// A line of text to type: a name, a search. `icon` in front, `hint` as placeholder.
Rectangle {
    id: root

    property alias text: input.text
    property string hint
    property string icon
    property string label
    property alias input: input
    property bool mono: false

    signal accepted

    implicitHeight: Theme.px(44)
    implicitWidth: Theme.px(240)
    radius: Theme.px(14)
    color: Theme.c2
    border.width: input.activeFocus ? 2 : 1
    border.color: input.activeFocus ? Theme.p : Theme.olv

    RowLayout {
        anchors.fill: parent
        anchors.leftMargin: Theme.px(root.icon ? 14 : 16)
        anchors.rightMargin: Theme.px(16)
        spacing: Theme.px(10)

        Icon {
            visible: root.icon !== ""
            name: root.icon
            color: Theme.onv
        }

        TextInput {
            id: input

            Layout.fillWidth: true
            activeFocusOnTab: true
            color: Theme.on
            selectionColor: Theme.alpha(Theme.p, 0.4)
            selectedTextColor: Theme.on
            font.family: root.mono ? Theme.mono : Theme.font
            font.pixelSize: Theme.px(14)
            clip: true
            verticalAlignment: TextInput.AlignVCenter
            Accessible.role: Accessible.EditableText
            Accessible.name: root.label || root.hint
            onAccepted: root.accepted()

            Text {
                anchors.fill: parent
                verticalAlignment: Text.AlignVCenter
                text: root.hint
                textFormat: Text.PlainText
                color: Theme.onv
                font: input.font
                visible: !input.text && !input.preeditText
                elide: Text.ElideRight
            }
        }
    }
}
