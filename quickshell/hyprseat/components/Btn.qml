import QtQuick
import QtQuick.Layouts
import qs.services

// A button. `kind`: fill (the one action that matters most on a screen), tonal, out, ghost, text,
// danger (a filled destructive one), dout (an outlined destructive one). `size`: sm, md, lg. With
// no text it is a round icon button, and `tip` names it. Pressed, its corners tighten.
Item {
    id: root

    property string text
    property string icon
    property string trailing    // an icon after the text: "Open ›"
    property string kind: "tonal"
    property string size: "md"
    property string tip
    property bool busy: false
    property bool checked: false
    property bool grow: false
    readonly property bool iconOnly: text === ""
    readonly property real h: size === "sm" ? 32 : size === "lg" ? 48 : 40
    readonly property real pad: kind === "text" ? 12 : size === "sm" ? 12 : size === "lg" ? 24 : 18
    property color bgColor: kind === "fill" ? Theme.p : kind === "tonal" ? Theme.sc : kind === "danger" ? Theme.errc : "transparent"
    property color fgColor: kind === "fill" ? Theme.onp : kind === "tonal" ? Theme.onsc : kind === "danger" ? Theme.onerrc : kind === "dout" ? Theme.err : kind === "text" ? Theme.p : kind === "ghost" ? Theme.onv : Theme.on
    property color lineColor: kind === "out" ? Theme.olv : kind === "dout" ? Theme.err : "transparent"

    signal clicked

    implicitHeight: Theme.px(h)
    implicitWidth: iconOnly ? implicitHeight : row.implicitWidth + 2 * Theme.px(pad)
    Layout.fillWidth: grow
    opacity: enabled ? 1 : 0.38
    activeFocusOnTab: enabled
    Accessible.role: Accessible.Button
    Accessible.name: text || tip
    Accessible.onPressAction: clicked()
    Keys.onReturnPressed: clicked()
    Keys.onEnterPressed: clicked()
    Keys.onSpacePressed: clicked()

    Rectangle {
        id: bg

        anchors.fill: parent
        radius: mouse.pressed ? Theme.px(12) : height / 2
        color: root.bgColor
        border.width: root.lineColor.a > 0 ? 1 : 0
        border.color: root.lineColor

        Behavior on radius {
            NumberAnimation {
                duration: Theme.d1
                easing.type: Easing.BezierSpline
                easing.bezierCurve: Theme.spring
            }
        }

        Behavior on color {
            ColorAnimation {
                duration: Theme.d1
            }
        }

        // the state layer: hovered, pressed
        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            color: root.fgColor
            opacity: mouse.pressed ? 0.16 : mouse.containsMouse || root.checked ? 0.08 : 0

            Behavior on opacity {
                NumberAnimation {
                    duration: 150
                }
            }
        }
    }

    // the keyboard's focus
    Rectangle {
        anchors.fill: parent
        anchors.margins: -Theme.px(4)
        radius: bg.radius + Theme.px(4)
        color: "transparent"
        border.width: 2
        border.color: Theme.p
        visible: root.activeFocus
    }

    RowLayout {
        id: row

        anchors.centerIn: parent
        spacing: Theme.px(root.size === "sm" ? 6 : 8)

        Icon {
            visible: root.icon !== "" || root.busy
            name: root.busy ? "progress_activity" : root.icon
            size: root.size === "sm" ? 18 : 20
            color: root.fgColor

            RotationAnimation on rotation {
                running: root.busy && !Theme.still
                from: 0
                to: 360
                duration: 1000
                loops: Animation.Infinite
                onStopped: parent.rotation = 0
            }
        }

        Text {
            visible: !root.iconOnly
            text: root.text
            color: root.fgColor
            font.family: Theme.font
            font.weight: Font.Medium
            font.pixelSize: Theme.px(root.size === "sm" ? 13 : root.size === "lg" ? 15 : 14)
            renderType: Text.NativeRendering
        }

        Icon {
            visible: root.trailing !== ""
            name: root.trailing
            size: root.size === "sm" ? 18 : 20
            color: root.fgColor
            Layout.leftMargin: -Theme.px(2)
            Layout.rightMargin: -Theme.px(4)
        }
    }

    MouseArea {
        id: mouse

        anchors.fill: parent
        hoverEnabled: true
        cursorShape: Qt.PointingHandCursor
        enabled: root.enabled && !root.busy
        onClicked: root.clicked()
    }

    Tip {
        text: root.iconOnly ? root.tip : ""
        shown: mouse.containsMouse
    }
}
