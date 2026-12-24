import QtQuick
import qs.services

// In a Flickable: what takes the keyboard in it comes into sight. Tab goes on to what is further
// down, and whoever uses the keyboard has to see where they are.
QtObject {
    id: root

    required property Flickable view
    property real covered: 0    // of its bottom, by what floats over it
    readonly property Item focused: view.Window.activeFocusItem

    onFocusedChanged: Qt.callLater(root.show)

    function show(): void {
        const it = root.focused, v = root.view;
        let p = it;
        while (p && p !== v.contentItem)
            p = p.parent;
        if (!p)
            return;
        const top = it.mapToItem(v.contentItem, 0, 0).y, m = Theme.px(24);
        const seen = v.height - root.covered;
        if (top - m < v.contentY)
            v.contentY = Math.max(0, top - m);
        else if (top + it.height + m > v.contentY + seen)
            v.contentY = Math.min(Math.max(0, v.contentHeight - v.height), top - m, top + it.height + m - seen);
    }
}
