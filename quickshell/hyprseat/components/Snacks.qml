pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services

// What just happened, at the bottom: in the inverse colours, with Undo or Retry when there is
// one; the service's refusals in its error colours.
ColumnLayout {
    id: root

    spacing: Theme.px(10)
    z: 50

    Repeater {
        model: Notify.snacks

        delegate: Rectangle {
            id: snack

            required property var modelData

            Layout.fillWidth: true
            implicitHeight: row.implicitHeight + Theme.px(snack.modelData.error ? 28 : 22)
            radius: Theme.px(16)
            color: snack.modelData.error ? Theme.errc : Theme.on
            scale: 0.92
            opacity: 0
            Accessible.role: Accessible.AlertMessage
            Accessible.name: modelData.text
            Component.onCompleted: {
                scale = 1;
                opacity = 1;
            }

            Behavior on scale {
                NumberAnimation {
                    duration: Theme.d2
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.spring
                }
            }
            Behavior on opacity {
                NumberAnimation {
                    duration: Theme.d1
                }
            }

            RowLayout {
                id: row

                anchors.verticalCenter: parent.verticalCenter
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: Theme.px(18)
                anchors.rightMargin: Theme.px(8)
                spacing: Theme.px(10)

                Icon {
                    visible: snack.modelData.error
                    name: "error"
                    color: Theme.onerrc
                }
                Txt {
                    Layout.fillWidth: true
                    text: snack.modelData.text
                    color: snack.modelData.error ? Theme.onerrc : Theme.bg
                    wrapMode: Text.Wrap
                    elide: Text.ElideNone
                    maximumLineCount: 3
                    Accessible.ignored: true
                }
                Btn {
                    visible: snack.modelData.action !== ""
                    kind: snack.modelData.error ? "out" : "text"
                    size: "sm"
                    text: snack.modelData.action
                    fgColor: snack.modelData.error ? Theme.onerrc : Theme.inversePrimary
                    lineColor: snack.modelData.error ? Theme.onerrc : "transparent"
                    onClicked: {
                        if (snack.modelData.act)
                            snack.modelData.act();
                        Notify.dismiss(snack.modelData.id);
                    }
                }
                Btn {
                    visible: snack.modelData.action === ""
                    kind: "ghost"
                    size: "sm"
                    icon: "close"
                    tip: T.tr("Close")
                    fgColor: snack.modelData.error ? Theme.onerrc : Theme.bg
                    onClicked: Notify.dismiss(snack.modelData.id)
                }
            }
        }
    }
}
