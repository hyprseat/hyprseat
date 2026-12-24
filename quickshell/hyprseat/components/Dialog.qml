import QtQuick
import QtQuick.Layouts
import qs.services

// A dialog's frame: something at the start of the header (an icon, a seat's chip), its title and
// what it is about; then its body; the buttons at the bottom, the main one last. As tall as what it
// says, up to the window: then the body scrolls between the title and the buttons.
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

    width: Math.min(Theme.px(520), (Window.width || Theme.px(560)) - Theme.px(32))
    implicitHeight: col.implicitHeight
    radius: Theme.px(28)
    color: Theme.c1
    border.width: 1
    border.color: Theme.olv
    Accessible.role: alert ? Accessible.AlertMessage : Accessible.Dialog
    Accessible.name: title

    // the keys that scroll a body taller than its room, when nothing in it takes them
    Keys.onPressed: e => {
        const by = e.key === Qt.Key_PageDown ? 1 : e.key === Qt.Key_PageUp ? -1 : 0;
        if (!by || !view.interactive)
            return;
        view.contentY = Math.max(0, Math.min(view.contentHeight - view.height, view.contentY + by * (view.height - Theme.px(48))));
        e.accepted = true;
    }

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
            id: head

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

        Flickable {
            id: view

            // what the window leaves it, less the title, the buttons and their margins
            readonly property real room: (root.Window.height || Theme.px(780)) - Theme.px(40) - head.implicitHeight - foot.implicitHeight - Theme.px(52)

            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(contentHeight, Math.max(Theme.px(96), room))
            contentWidth: width
            contentHeight: bodyCol.implicitHeight + Theme.px(24)
            interactive: contentHeight > height + 1
            clip: interactive
            boundsBehavior: Flickable.StopAtBounds
            flickableDirection: Flickable.VerticalFlick

            ColumnLayout {
                id: bodyCol

                x: Theme.px(24)
                y: Theme.px(12)
                width: view.width - Theme.px(48)
                spacing: Theme.px(12)
            }

            InSight {
                view: view
            }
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

    More {
        view: view
    }
}
