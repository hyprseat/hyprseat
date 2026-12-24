pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// An encrypted stick's passphrase: Nav.ask("unlock", {device, volume, name}). Sent to the service
// only, which hands it to cryptsetup; what is in the stick then opens as any drive.
Dialog {
    id: root

    readonly property var a: Nav.dialogArgs
    property bool working: false
    property string error: ""

    function unlock(): void {
        if (!pass.text || root.working)
            return;
        root.working = true;
        root.error = "";
        const p = pass.text;
        pass.text = "";
        Service.act("unlock", { device: root.a.device, volume: root.a.volume, passphrase: p }, r => {
            root.working = false;
            // what is in it may not open all the same: the passphrase is not to be typed again
            const shut = (r.media || []).find(m => m.problem && !(m.doors || []).length);
            if (shut)
                root.error = Model.driveTrouble(Object.assign({}, shut, { locked: true }));
            else
                Nav.dialog = "";
        }, msg => {
            root.working = false;
            root.error = msg === "wrong passphrase" ? T.tr("That is not its passphrase.") : msg;
            pass.input.forceActiveFocus();
        });
    }

    title: T.f("Unlock {name}", { name: root.a.name || "" })
    sub: T.tr("It is encrypted: its passphrase opens it. It locks again when you eject it, when the seat stops or when it is unplugged.")
    icon: "lock"

    ColumnLayout {
        Layout.fillWidth: true
        spacing: Theme.px(8)

        Field {
            id: pass

            Layout.fillWidth: true
            icon: "key"
            hint: T.tr("Passphrase")
            label: T.tr("Passphrase")
            input.echoMode: TextInput.Password
            onAccepted: root.unlock()
            Component.onCompleted: input.forceActiveFocus()
        }
        Txt {
            Layout.fillWidth: true
            visible: root.error !== ""
            style: "sub"
            color: Theme.err
            wrapMode: Text.Wrap
            text: root.error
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
            icon: "lock_open"
            text: root.working ? T.tr("Unlocking…") : T.tr("Unlock")
            busy: root.working
            enabled: !root.working && pass.text !== ""
            onClicked: root.unlock()
        }
    ]
}
