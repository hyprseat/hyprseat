pragma Singleton

import QtQuick
import Quickshell

// The arrows among radio buttons, as everywhere else: they go to the next one, round the group, and
// choose it (`onlyMove`: not yet, in a list that closes at the choice). On what holds them:
// `Keys.onPressed: e => Radio.arrows(e, group)`; on each, what a click does as
// `Accessible.onPressAction`.
Singleton {
    function arrows(e: var, group: Item, onlyMove: var): void {
        const on = e.key === Qt.Key_Down || e.key === Qt.Key_Right;
        if (!on && e.key !== Qt.Key_Up && e.key !== Qt.Key_Left)
            return;
        const radio = it => {
            let p = it;
            while (p && p !== group)
                p = p.parent;
            return !!p && it.Accessible.role === Accessible.RadioButton;
        };
        const was = group.Window.activeFocusItem;
        // a field in the group keeps its arrows
        if (!was || !radio(was))
            return;
        e.accepted = true;
        let it = was;
        for (let i = 0; i < 500; i++) {
            it = it.nextItemInFocusChain(on);
            if (!it || it === was)
                return;
            if (radio(it)) {
                it.forceActiveFocus(on ? Qt.TabFocusReason : Qt.BacktabFocusReason);
                if (!onlyMove)
                    it.Accessible.pressAction();
                return;
            }
        }
    }
}
