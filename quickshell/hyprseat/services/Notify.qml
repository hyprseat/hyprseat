pragma Singleton

import QtQuick
import Quickshell

// The snackbars at the bottom of the window and the panel: what just happened, with at most one
// action (Undo, Retry); refusals of the service in its error colours.
Singleton {
    id: root

    // each: id, text, detail, error, action (a label), act (what it does)
    property var snacks: []
    property int _next: 1

    // (action and act untyped: a typed string left out arrives as the word "undefined")
    function show(text: string, action: var, act: var): void {
        root._add({ text: text, action: typeof action === "string" ? action : "", act: act || null, error: false });
    }

    function error(text: string, action: var, act: var): void {
        if (!text)
            return;
        root._add({ text: text, action: typeof action === "string" ? action : "", act: act || null, error: true });
    }

    function dismiss(id: int): void {
        root.snacks = root.snacks.filter(s => s.id !== id);
    }

    function _add(s): void {
        s.id = root._next++;
        // the same thing twice in a row is said once
        const rest = root.snacks.filter(x => x.text !== s.text).slice(-2);
        root.snacks = rest.concat([s]);
        const t = timer.createObject(root, { sid: s.id, interval: s.error ? 9000 : 5000 });
        t.start();
    }

    property Component timer: Component {
        Timer {
            property int sid

            onTriggered: {
                root.dismiss(sid);
                destroy();
            }
        }
    }
}
