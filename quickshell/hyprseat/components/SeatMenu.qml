pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import qs.services

// "Move X to": the main seat and the running seats, as a menu under the button that opened it, or as
// near as there is room in the window for all of it; with more seats than the window is high, it
// scrolls. show(device) opens it; picking a seat moves the device (with Undo).
Popup {
    id: root

    property var device: null

    // the one ↑ ↓ are on
    property int current: -1
    readonly property var choices: [{ seat: "", name: T.tr("Main"), user: Service.me, number: 1, colour: 1 }].concat(Model.seats.filter(s => !s.hidden).map(s => ({
                    seat: s.seat,
                    name: s.seat,
                    user: s.user || T.tr("login"),
                    number: s.number,
                    colour: s.colour
                })))

    function show(d: var): void {
        root.device = d;
        root.current = -1;
        list.contentY = 0;
        root.open();
    }
    function pick(c: var): void {
        const d = root.device;
        if ((d.seat || "") === c.seat)
            return;
        root.close();
        Actions.move(d, c.seat);
    }
    function step(by: int): void {
        const n = root.choices.length;
        // ↑ first of all: the last one
        let i = root.current < 0 && by < 0 ? 0 : root.current;
        for (let k = 0; k < n; k++) {
            i = (i + by + n) % n;
            if ((root.device.seat || "") !== root.choices[i].seat)
                break;
        }
        root.current = i;
        list.show(i);
    }

    width: Theme.px(280)
    margins: Theme.px(8)
    padding: Theme.px(8)
    modal: false
    focus: true
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

    enter: Transition {
        NumberAnimation {
            property: "opacity"
            from: 0
            to: 1
            duration: Theme.d1
        }
        NumberAnimation {
            property: "scale"
            from: Theme.still ? 1 : 0.92
            to: 1
            duration: Theme.d2
            easing.type: Easing.BezierSpline
            easing.bezierCurve: Theme.spring
        }
    }

    background: Rectangle {
        radius: Theme.px(20)
        color: Theme.c3
        border.width: 1
        border.color: Theme.olv
    }

    contentItem: ColumnLayout {
        spacing: Theme.px(2)
        focus: true
        Keys.onUpPressed: root.step(-1)
        Keys.onDownPressed: root.step(1)
        Keys.onReturnPressed: if (root.current >= 0)
            root.pick(root.choices[root.current])
        Keys.onEnterPressed: if (root.current >= 0)
            root.pick(root.choices[root.current])

        Txt {
            Layout.fillWidth: true
            Layout.margins: Theme.px(6)
            Layout.leftMargin: Theme.px(12)
            style: "sub"
            text: root.device ? T.f("Move {device} to", { device: Model.name(root.device) }) : ""
        }

        // (not a ListView: a screen reader is not told of the rows it makes later)
        Flickable {
            id: list

            // the row of the one ↑ ↓ are on comes into sight
            function show(i: int): void {
                const row = seats.itemAt(i);
                contentY = Math.max(Math.min(contentY, row.y), row.y + row.height - height);
            }

            Layout.fillWidth: true
            Layout.fillHeight: true
            implicitHeight: rows.implicitHeight
            contentHeight: rows.implicitHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds

            Column {
                id: rows

                width: parent.width
                spacing: Theme.px(2)

                Repeater {
                    id: seats

                    model: root.choices

                    delegate: Rectangle {
                        id: item

                        required property var modelData
                        required property int index
                        readonly property bool here: root.device && (root.device.seat || "") === modelData.seat

                        width: parent.width
                        implicitHeight: Theme.px(42)
                        radius: Theme.px(12)
                        color: (hov.hovered || root.current === index) && !here ? Theme.alpha(Theme.on, 0.08) : "transparent"
                        opacity: here ? 0.5 : 1
                        Accessible.role: Accessible.MenuItem
                        Accessible.name: modelData.name

                        HoverHandler {
                            id: hov
                        }
                        TapHandler {
                            enabled: !item.here
                            onTapped: root.pick(item.modelData)
                        }

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: Theme.px(12)
                            anchors.rightMargin: Theme.px(12)
                            spacing: Theme.px(12)

                            SeatChip {
                                size: "s"
                                number: item.modelData.number
                                colour: item.modelData.colour
                            }
                            Txt {
                                Layout.fillWidth: true
                                text: item.modelData.name
                            }
                            Txt {
                                style: "sub"
                                text: item.here ? T.tr("here now") : item.modelData.user
                            }
                        }
                    }
                }
            }
        }
    }
}
