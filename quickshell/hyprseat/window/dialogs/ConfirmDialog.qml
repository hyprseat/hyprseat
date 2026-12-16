import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// A question before something that cannot be undone: Nav.ask("confirm", {title, text, icon,
// action, danger, run}).
Dialog {
    id: root

    readonly property var a: Nav.dialogArgs

    alert: true
    title: a.title || ""
    sub: a.text || ""
    icon: a.icon || "help"
    iconBg: a.danger ? Theme.errc : Theme.c3
    iconFg: a.danger ? Theme.onerrc : Theme.onv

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
            kind: root.a.danger ? "danger" : "fill"
            text: root.a.action || T.tr("OK")
            onClicked: {
                const run = root.a.run;
                Nav.dialog = "";
                if (run)
                    run();
            }
        }
    ]
}
