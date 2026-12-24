import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import qs.services

// A button, in one of four looks. `kind`: fill (the one action that matters most on a screen),
// tonal, ghost (quiet: grey text, no surface), danger (destructive, filled); out is tonal, text
// is ghost, dout is danger. `size`: sm, md, lg. With no text it is a round icon button, and
// `tip` names it. Pressed, its corners tighten. Disabled, it loses its look but stays readable:
// its text on a dashed outline (a quiet one, the text alone).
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
    readonly property string look: kind === "fill" ? "fill" : kind === "danger" || kind === "dout" ? "danger" : kind === "ghost" || kind === "text" ? "quiet" : "tonal"
    readonly property bool iconOnly: text === ""
    readonly property real h: size === "sm" ? 32 : size === "lg" ? 48 : 40
    readonly property real pad: look === "quiet" || size === "sm" ? 12 : size === "lg" ? 24 : 18
    // a line drawn by the caller (an outlined button on a coloured banner) leaves no surface
    property color lineColor: "transparent"
    property color bgColor: lineColor.a > 0 ? "transparent" : look === "fill" ? Theme.p : look === "tonal" ? Theme.sc : look === "danger" ? Theme.errc : "transparent"
    property color fgColor: look === "fill" ? Theme.onp : look === "tonal" ? Theme.onsc : look === "danger" ? Theme.onerrc : Theme.onv
    readonly property color shownFg: enabled ? fgColor : Theme.ol

    signal clicked

    implicitHeight: Theme.px(h)
    implicitWidth: iconOnly ? implicitHeight : row.implicitWidth + 2 * Theme.px(pad)
    Layout.fillWidth: grow
    activeFocusOnTab: enabled
    Accessible.role: Accessible.Button
    Accessible.name: text || tip
    Accessible.onPressAction: press()
    Keys.onReturnPressed: press()
    Keys.onEnterPressed: press()
    Keys.onSpacePressed: press()

    // not while what it does is being done
    function press(): void {
        if (!root.busy)
            root.clicked();
    }

    Rectangle {
        id: bg

        anchors.fill: parent
        radius: mouse.pressed ? Theme.rs : height / 2
        color: root.enabled ? root.bgColor : "transparent"
        border.width: root.enabled && root.lineColor.a > 0 ? 1 : 0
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
            opacity: !root.enabled ? 0 : mouse.pressed ? 0.16 : mouse.containsMouse || root.checked ? 0.08 : 0

            Behavior on opacity {
                NumberAnimation {
                    duration: 150
                }
            }
        }
    }

    // disabled: a dashed outline in place of the surface; none for a quiet one
    Shape {
        anchors.fill: parent
        visible: !root.enabled && root.look !== "quiet"
        preferredRendererType: Shape.CurveRenderer

        ShapePath {
            strokeColor: Theme.ol
            strokeWidth: 1
            strokeStyle: ShapePath.DashLine
            dashPattern: [4, 3]
            fillColor: "transparent"

            PathRectangle {
                x: 0.5
                y: 0.5
                width: root.width - 1
                height: root.height - 1
                radius: height / 2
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
            color: root.shownFg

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
            textFormat: Text.PlainText
            color: root.shownFg
            font.family: Theme.font
            font.weight: Font.Medium
            font.pixelSize: Theme.px(root.size === "sm" ? 13 : root.size === "lg" ? 15 : 14)
            renderType: Text.NativeRendering
        }

        Icon {
            visible: root.trailing !== ""
            name: root.trailing
            size: root.size === "sm" ? 18 : 20
            color: root.shownFg
            Layout.leftMargin: -Theme.px(2)
            Layout.rightMargin: -Theme.px(4)
        }
    }

    MouseArea {
        id: mouse

        anchors.fill: parent
        hoverEnabled: true
        cursorShape: root.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
        enabled: root.enabled && !root.busy
        onClicked: root.clicked()
    }

    Tip {
        text: root.iconOnly ? root.tip : ""
        shown: mouse.containsMouse
    }
}
