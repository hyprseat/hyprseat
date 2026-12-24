import QtQuick
import QtQuick.Layouts
import qs.services

// The service does not answer, or not us: the seats go on as they are, but nothing can be changed from
// here.
Rectangle {
    id: root

    property bool compact: false

    visible: Service.known && !Service.up
    implicitHeight: col.implicitHeight + Theme.px(32)
    radius: Theme.px(20)
    color: Theme.errc
    z: 40
    Accessible.role: Accessible.AlertMessage
    Accessible.name: T.tr("Hyprseat’s service does not answer")

    RowLayout {
        anchors.fill: parent
        anchors.margins: Theme.px(16)
        spacing: Theme.px(12)

        Icon {
            Layout.alignment: Qt.AlignTop
            name: "cloud_off"
            color: Theme.onerrc
        }

        ColumnLayout {
            id: col

            Layout.fillWidth: true
            spacing: Theme.px(6)

            Txt {
                Layout.fillWidth: true
                text: T.tr("Hyprseat’s service does not answer")
                color: Theme.onerrc
                font.weight: Font.DemiBold
                wrapMode: Text.Wrap
                Accessible.ignored: true
            }
            Txt {
                Layout.fillWidth: true
                size: 13
                visible: Service.why !== ""
                text: Service.why
                color: Theme.onerrc
                wrapMode: Text.Wrap
            }
            Txt {
                Layout.fillWidth: true
                size: 13
                text: T.tr("The seats keep working; from here nothing can be changed until it is back.")
                color: Theme.onerrc
                wrapMode: Text.Wrap
            }
        }

        Btn {
            Layout.alignment: Qt.AlignTop
            kind: "out"
            size: "sm"
            text: T.tr("Retry")
            fgColor: Theme.onerrc
            lineColor: Theme.onerrc
            onClicked: Service.retry()
        }
        Btn {
            Layout.alignment: Qt.AlignTop
            kind: "text"
            size: "sm"
            text: T.tr("What to do")
            fgColor: Theme.onerrc
            onClicked: Nav.open("system")
        }
    }
}
