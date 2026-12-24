import QtQuick
import qs.services

// A short name shown under what the pointer rests on, after a moment: drawn over everything
// else of its window (not under the cards that come after it), inside its edges, above what it
// names when there is no room below.
Rectangle {
    id: root

    property string text
    property bool shown: false
    // what it names: where it was put
    property Item host: null

    function place(): void {
        const w = root.host ? root.host.Window.window : null;
        if (!w || !w.contentItem)
            return;
        if (root.parent !== w.contentItem)
            root.parent = w.contentItem;
        const top = root.parent;
        const p = root.host.mapToItem(top, root.host.width / 2, 0);
        const m = Theme.px(6);
        root.x = Math.max(m, Math.min(top.width - root.width - m, p.x - root.width / 2));
        const below = p.y + root.host.height + m;
        root.y = below + root.height <= top.height - m ? below : p.y - root.height - m;
    }

    Component.onCompleted: root.host = root.parent
    visible: opacity > 0
    opacity: shown && text !== "" && delay.done ? 1 : 0
    z: 1000
    implicitWidth: label.implicitWidth + Theme.px(16)
    implicitHeight: label.implicitHeight + Theme.px(8)
    radius: Theme.px(8)
    color: Theme.on

    Behavior on opacity {
        NumberAnimation {
            duration: 120
        }
    }

    Timer {
        id: delay

        property bool done: false

        interval: 600
        running: root.shown && root.text !== ""
        onRunningChanged: if (!running && !root.shown) done = false
        onTriggered: {
            root.place();
            done = true;
        }
    }

    onShownChanged: if (!shown) delay.done = false

    Text {
        id: label

        anchors.centerIn: parent
        text: root.text
        textFormat: Text.PlainText
        color: Theme.bg
        font.family: Theme.font
        font.pixelSize: Theme.px(12)
        renderType: Text.NativeRendering
    }
}
