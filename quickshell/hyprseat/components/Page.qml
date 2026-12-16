import QtQuick
import QtQuick.Layouts
import qs.services

// A page of the window: its title and summary, actions on the right, then its sections, which
// come in one after the other when the page is shown.
Flickable {
    id: root

    property string title
    property string summary
    default property alias content: column.data
    property alias actions: actionRow.data
    property alias header: head

    contentHeight: column.implicitHeight + Theme.px(60)
    contentWidth: width
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    flickableDirection: Flickable.VerticalFlick

    ColumnLayout {
        id: column

        x: Theme.px(32)
        y: Theme.px(28)
        width: root.width - Theme.px(64)
        spacing: Theme.px(22)

        RowLayout {
            id: head

            Layout.fillWidth: true
            spacing: Theme.px(12)
            visible: root.title !== ""

            ColumnLayout {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignBottom
                spacing: Theme.px(4)

                Txt {
                    Layout.fillWidth: true
                    style: "t1"
                    text: root.title
                    Accessible.role: Accessible.Heading
                }

                Txt {
                    Layout.fillWidth: true
                    visible: root.summary !== ""
                    style: "sub"
                    size: 13.5
                    text: root.summary
                }
            }

            RowLayout {
                id: actionRow

                Layout.alignment: Qt.AlignBottom
                spacing: Theme.px(12)
            }
        }
    }

    // the sections come in from below, one after the other
    function play(): void {
        arrive.play();
    }
    Arrive {
        id: arrive

        column: column
    }

    Component.onCompleted: play()
}
