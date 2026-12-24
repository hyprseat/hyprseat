import QtQuick
import QtQuick.Layouts
import qs.services

// A small label with an icon: what a device is, a state. `kind` gives its colours: "" (plain), p,
// ok, warn, err, ter.
Rectangle {
    id: root

    property string text
    property string icon
    property bool spin: false
    property string kind: ""
    property bool mono: false   // a connector, a port
    readonly property color fg: kind === "p" ? Theme.p : kind === "ok" ? Theme.onokc : kind === "warn" ? Theme.onwarnc : kind === "err" ? Theme.onerrc : kind === "ter" ? Theme.ter : Theme.onv

    implicitHeight: Theme.px(24)
    implicitWidth: row.implicitWidth + Theme.px(18)
    radius: Theme.px(8)
    color: kind === "p" ? Theme.alpha(Theme.p, 0.16) : kind === "ok" ? Theme.okc : kind === "warn" ? Theme.warnc : kind === "err" ? Theme.errc : kind === "ter" ? Theme.alpha(Theme.ter, 0.16) : Theme.c3
    Accessible.role: Accessible.StaticText
    Accessible.name: text

    RowLayout {
        id: row

        anchors.centerIn: parent
        spacing: Theme.px(5)

        Icon {
            visible: root.icon !== ""
            name: root.icon
            size: 15
            color: root.fg
            RotationAnimation on rotation {
                running: root.spin && !Theme.still
                from: 0
                to: 360
                duration: 1000
                loops: Animation.Infinite
            }
        }

        Text {
            text: root.text
            textFormat: Text.PlainText
            color: root.fg
            font.family: root.mono ? Theme.mono : Theme.font
            font.weight: Font.Medium
            font.pixelSize: Theme.px(12)
            renderType: Text.NativeRendering
        }
    }
}
