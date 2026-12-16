import QtQuick
import QtQuick.Layouts
import qs.services

// A dialog's frame: something at the start of the header (an icon, a seat's chip), its title and
// what it is about; then its body; the buttons at the bottom, the main one last.
Rectangle {
    id: root

    property string title
    property string sub
    property string icon
    property color iconBg: Theme.c3
    property color iconFg: Theme.onv
    property Component lead: null   // instead of the icon, e.g. a seat's chip
    default property alias body: bodyCol.data
    property alias buttons: foot.data
    property bool alert: false

    signal closed

    width: Theme.px(520)
    implicitHeight: col.implicitHeight
    radius: Theme.px(28)
    color: Theme.c1
    border.width: 1
    border.color: Theme.olv
    Accessible.role: alert ? Accessible.AlertMessage : Accessible.Dialog
    Accessible.name: title

    // swallow clicks: they are not for the scrim behind
    MouseArea {
        anchors.fill: parent
    }

    ColumnLayout {
        id: col

        anchors.left: parent.left
        anchors.right: parent.right
        spacing: 0

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Theme.px(22)
            Layout.leftMargin: Theme.px(24)
            Layout.rightMargin: Theme.px(24)
            Layout.bottomMargin: Theme.px(6)
            spacing: Theme.px(14)

            Loader {
                Layout.alignment: Qt.AlignTop
                active: root.lead !== null
                visible: active
                sourceComponent: root.lead
            }
            IconBox {
                Layout.alignment: Qt.AlignTop
                visible: root.lead === null && root.icon !== ""
                name: root.icon
                color: root.iconBg
                fg: root.iconFg
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: Theme.px(2)

                Txt {
                    Layout.fillWidth: true
                    style: "t2"
                    text: root.title
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.Heading
                }
                Txt {
                    Layout.fillWidth: true
                    visible: root.sub !== ""
                    style: "sub"
                    text: root.sub
                    wrapMode: Text.Wrap
                }
            }
        }

        ColumnLayout {
            id: bodyCol

            Layout.fillWidth: true
            Layout.topMargin: Theme.px(12)
            Layout.bottomMargin: Theme.px(12)
            Layout.leftMargin: Theme.px(24)
            Layout.rightMargin: Theme.px(24)
            spacing: Theme.px(12)
        }

        RowLayout {
            id: foot

            Layout.fillWidth: true
            Layout.topMargin: Theme.px(2)
            Layout.leftMargin: Theme.px(24)
            Layout.rightMargin: Theme.px(24)
            Layout.bottomMargin: Theme.px(22)
            spacing: Theme.px(10)
        }
    }
}
