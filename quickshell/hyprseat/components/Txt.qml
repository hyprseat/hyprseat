import QtQuick
import qs.services

// Text in Hyprseat's type: `style` is body (14), t1 (28), t2 (18), t3 (15), lbl (12, capitals),
// sub (12.5, the quieter colour) or mono.
Text {
    property string style: "body"
    property real size: style === "t1" ? 28 : style === "t2" ? 18 : style === "t3" ? 15 : style === "lbl" ? 12 : style === "sub" ? 12.5 : style === "mono" ? 11.5 : 14

    color: style === "lbl" || style === "sub" ? Theme.onv : Theme.on
    font.family: style === "mono" ? Theme.mono : Theme.font
    font.pixelSize: Theme.px(size)
    font.weight: style === "t1" || style === "t2" || style === "t3" ? Font.DemiBold : style === "lbl" ? Font.Medium : Font.Normal
    font.letterSpacing: Theme.px(size) * (style === "t1" ? -0.02 : style === "t2" ? -0.01 : style === "lbl" ? 0.06 : 0)
    font.capitalization: style === "lbl" ? Font.AllUppercase : Font.MixedCase
    lineHeight: style === "t1" ? 1.15 : 1.0
    renderType: Text.NativeRendering
    textFormat: Text.PlainText
    elide: Text.ElideRight
    wrapMode: Text.NoWrap

    Behavior on color {
        ColorAnimation {
            duration: Theme.d1
        }
    }
}
