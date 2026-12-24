pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// One among some: Nav.ask("pick", {title, sub, icon, options: [{value, label, sub, icon,
// colour, number, disabled}], value, note, action, run(value)}). A seat's new person, one more
// screen for it, where a device goes.
Dialog {
    id: root

    readonly property var a: Nav.dialogArgs
    property var value: a.value === undefined ? null : a.value

    title: a.title || ""
    sub: a.sub || ""
    icon: a.icon || ""

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Theme.px(4)

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: opts.implicitHeight + Theme.px(12)
            radius: Theme.px(18)
            color: Theme.c2

            ColumnLayout {
                id: opts

                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: Theme.px(6)
                spacing: Theme.px(2)
                Accessible.role: Accessible.Grouping
                Accessible.name: root.title
                Keys.onPressed: e => Radio.arrows(e, opts)

                Repeater {
                    model: root.a.options || []

                    delegate: Check {
                        id: opt

                        required property var modelData

                        Layout.fillWidth: true
                        Layout.preferredHeight: Math.max(Theme.px(48), implicitHeight + Theme.px(16))
                        Layout.leftMargin: Theme.px(10)
                        Layout.rightMargin: Theme.px(10)
                        radio: true
                        enabled: !modelData.disabled
                        checked: JSON.stringify(root.value) === JSON.stringify(modelData.value)
                        label: modelData.label
                        hint: modelData.sub || ""
                        onToggled: root.value = modelData.value

                        SeatChip {
                            visible: !!opt.modelData.number
                            size: "s"
                            number: opt.modelData.number || 1
                            colour: opt.modelData.colour || opt.modelData.number || 1
                            Accessible.ignored: true
                        }
                        Icon {
                            visible: !opt.modelData.number && !!opt.modelData.icon
                            name: opt.modelData.icon || ""
                            color: Theme.onv
                        }
                    }
                }
            }
        }

        Txt {
            Layout.fillWidth: true
            Layout.topMargin: Theme.px(8)
            visible: !!root.a.note
            style: "sub"
            wrapMode: Text.Wrap
            text: root.a.note || ""
        }
    }

    buttons: [
        Item {
            Layout.fillWidth: true
        },
        Btn {
            kind: "ghost"
            text: T.tr("Cancel")
            onClicked: Nav.dialog = ""
        },
        Btn {
            kind: "fill"
            text: root.a.action || T.tr("OK")
            enabled: root.value !== null
            onClicked: {
                const run = root.a.run, v = root.value;
                Nav.dialog = "";
                if (run)
                    run(v);
            }
        }
    ]
}
