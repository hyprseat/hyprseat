import QtQuick
import qs.services

// Text in Hyprseat's type (Theme.type): `style` is body (14), t1 (28), t2 (18), t3 (15), sub (12.5,
// the quieter colour), h (12.5, semibold, the quieter colour: a section's heading, in sentence
// case), mono, or lbl (12, capitals: the older label, not for new screens).
// A screen reader reads each one, t1, t2, h and lbl as headings: inside a control whose own name
// says it, `Accessible.ignored: true`.
Text {
    property string style: "body"
    property real size: style === "lbl" ? 12 : (Theme.type[style] || Theme.type.body).size

    color: style === "lbl" || style === "sub" || style === "h" ? Theme.onv : Theme.on
    font.family: style === "mono" ? Theme.mono : Theme.font
    font.pixelSize: Theme.px(size)
    font.weight: style === "lbl" ? Font.Medium : (Theme.type[style] || Theme.type.body).weight
    font.letterSpacing: Theme.px(size) * (style === "t1" ? -0.02 : style === "t2" ? -0.01 : style === "lbl" ? 0.06 : 0)
    font.capitalization: style === "lbl" ? Font.AllUppercase : Font.MixedCase
    lineHeight: style === "t1" ? 1.15 : 1.0
    renderType: Text.NativeRendering
    textFormat: Text.PlainText
    elide: Text.ElideRight
    wrapMode: Text.NoWrap
    Accessible.role: ["t1", "t2", "h", "lbl"].includes(style) ? Accessible.Heading : Accessible.StaticText
    Accessible.name: text
    Accessible.ignored: text === ""

    Behavior on color {
        ColorAnimation {
            duration: Theme.d1
        }
    }
}
