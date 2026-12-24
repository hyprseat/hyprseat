import QtQuick
import qs.services

// A Material Symbols Rounded icon, by name: `Icon { name: "keyboard" }`; `fill` for the solid one.
Text {
    property string name
    property real size: 20
    property bool fill: false

    text: name
    textFormat: Text.PlainText
    color: Theme.on
    font.family: Theme.icons
    font.pixelSize: Theme.px(size)
    font.variableAxes: ({ "FILL": fill ? 1 : 0, "wght": 400, "GRAD": 0, "opsz": 24 })
    renderType: Text.NativeRendering
    verticalAlignment: Text.AlignVCenter
    horizontalAlignment: Text.AlignHCenter
    Accessible.ignored: true
}
