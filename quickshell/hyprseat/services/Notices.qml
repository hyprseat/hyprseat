pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

// The service's notices to whoever sits here, as the desktop's own notifications: the seat's
// notification daemon shows them, in its style. A stick that can be unplugged, an admin who wants
// to eject a drive you have files open on, the seat being stopped (with "Sign out now"), a device
// that comes or goes, a drive shared with you. Off for everyone with Settings → Notices to the
// seats; without a notification daemon nothing shows and nothing waits for it.
Singleton {
    id: root

    readonly property bool on: Service.settings.notices !== false

    // the drive or device by the name the rest of Hyprseat gives it
    function what(n: var): string {
        const d = n.device ? Model.device(n.device) : null;
        return d ? Model.name(d) : n.name || n.device || "";
    }
    // the desktop's icon for the device's kind
    function deviceIcon(n: var): string {
        const d = n.device ? Model.device(n.device) : null;
        if (d && Model.deviceIcon(d) === "mic")
            return "audio-input-microphone";
        return {
            pointer: "input-mouse",
            touchpad: "input-touchpad",
            controller: "input-gaming",
            audio: "audio-headphones",
            webcam: "camera-web",
            storage: "drive-removable-media",
            hub: "drive-multidisk"
        }[Model.kind(d)] || "input-keyboard";
    }
    function left(until: int): string {
        const s = Math.max(0, until - Math.floor(Date.now() / 1000));
        return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0");
    }

    // {icon, title, body, urgency, action: [key, label], expire (ms)}
    function words(n: var): var {
        const name = root.what(n);
        switch (n.kind) {
        case "unplug":
            return { icon: "drive-removable-media", title: T.f("You can unplug {drive}", { drive: name }), body: T.tr("Nothing has it open any more: it is ejected.") };
        case "eject-request":
            return { icon: "media-eject", title: T.f("{admin} wants to eject {drive}", { admin: n.by || "", drive: name }), body: T.n("You have {files} open. Save it and close it: then it ejects by itself.", "You have {files} open. Save them and close them: then it ejects by itself.", (n.files || []).length).replace("{files}", T.list((n.files || []).map(f => String(f).split("/").pop()))), urgency: "critical" };
        case "stopping":
            return { icon: "alarm-symbolic", title: T.f("{seat} stops in {time}", { seat: n.seat || "", time: root.left(n.until || 0) }), body: T.f("{admin} stopped the seat. Save what you are doing.", { admin: n.by || "" }), urgency: "critical", action: ["sign-out", T.p("leave", "Sign out now")], expire: Math.max(5, (n.until || 0) - Math.floor(Date.now() / 1000)) * 1000 };
        case "device-added":
            return { icon: root.deviceIcon(n), title: T.f("{device} is now at this seat", { device: name }), body: "" };
        case "device-removed":
            return { icon: root.deviceIcon(n), title: T.f("{device} has left this seat", { device: name }), body: "" };
        case "shared":
            return { icon: "folder-remote", title: T.f("{device} is shared with you", { device: name }), body: n.readonly ? T.tr("Read only") : T.tr("Read and write") };
        }
        return null;
    }

    function send(n: var): void {
        const w = root.words(n);
        if (!w)
            return;
        const cmd = ["notify-send", "--app-name=Hyprseat", "--icon=" + w.icon, "--urgency=" + (w.urgency || "normal")];
        if (w.expire)
            cmd.push("--expire-time=" + w.expire);
        if (w.action)
            cmd.push("--action=" + w.action[0] + "=" + w.action[1]);
        cmd.push("--", w.title);
        if (w.body)
            cmd.push(w.body);
        sender.createObject(root, { command: cmd });
    }

    Connections {
        target: Service

        function onNoticeArrived(n: var): void {
            if (root.on)
                root.send(n);
        }
    }

    // one notify-send for each notice; with an action it waits for it, and says which was chosen
    property Component sender: Component {
        Process {
            id: p

            running: true
            stdout: StdioCollector {
                onStreamFinished: {
                    if (text.trim() === "sign-out")
                        Actions.signOut();
                }
            }
            onExited: p.destroy()
        }
    }
}
