pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

// The service's notices to whoever sits here, as the desktop's own notifications: the seat's
// notification daemon shows them, in its style. A stick that can be unplugged, an admin who wants
// to eject a drive you have files open on, the seat being stopped (with "Sign out now"), a device
// that comes or goes, a drive shared with you. Off for everyone with Settings → Notices to the
// seats, but for what an admin must hear: a program at a seat that went for another screen's
// picture, a seat that did not start by itself. Where no daemon shows them, as on Hyprseat's own
// desktop, the interface does (window/NoticeOverlay).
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

    // the same in the interface's own icons
    function symbol(n: var): string {
        return {
            unplug: "usb",
            "eject-request": "eject",
            stopping: "timer",
            shared: "folder_shared",
            peeked: "visibility_lock",
            "not-started": "event_busy"
        }[n.kind] || Model.deviceIcon(n.device ? Model.device(n.device) : null);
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
            // one that is off, or unplugged, is not here yet
            return { icon: root.deviceIcon(n), title: n.present !== false ? T.f("{device} is now at this seat", { device: name }) : (n.device || "").startsWith("bt:") ? T.f("{device} comes to this seat when it is turned on", { device: name }) : T.f("{device} comes to this seat when it is plugged in", { device: name }), body: "" };
        case "device-removed":
            return { icon: root.deviceIcon(n), title: T.f("{device} has left this seat", { device: name }), body: "" };
        case "shared":
            return { icon: "folder-remote", title: T.f("{device} is shared with you", { device: name }), body: n.readonly ? T.tr("Read only") : T.tr("Read and write") };
        case "peeked":
            return { icon: "security-low", title: T.f("A program at {seat} went for the picture of another screen", { seat: n.seat || "" }), body: T.f("It was {who}’s: Hyprseat ended it, and the desktop it was part of.", { who: n.by || "" }), urgency: "critical" };
        case "not-started":
            return { icon: "dialog-warning", title: T.f("{seat} did not start by itself", { seat: n.seat || "" }), body: T.f("Setup {name}: {reason}", { name: n.name || "", reason: n.reason || "" }) };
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
        // (through a shell: a program that is not installed is then one that failed)
        const marked = w.body.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
        const words = marked === w.body ? ["exec \"$@\"", "sh"].concat(cmd, w.body || []) : [root.either, "sh", marked, w.body].concat(cmd);
        sender.createObject(root, { command: ["sh", "-c"].concat(words), notice: n });
    }
    // a file's name may have a & or a < in it: a daemon that reads a body as markup, as most do, says
    // so and gets the first of the two, any other the second
    readonly property string either: "body=$2; case $(busctl --user call org.freedesktop.Notifications /org/freedesktop/Notifications org.freedesktop.Notifications GetCapabilities) in *body-markup*) body=$1 ;; esac; shift 2; exec \"$@\" \"$body\""

    // those that no daemon showed, the next one first, and the one to show now: they wait while the
    // panel is open
    property var unshown: []
    readonly property var current: Nav.panelAlive ? null : root.unshown[0] || null

    function show(n: var): void {
        // the countdown says it already (window/LeaveOverlay)
        if (n.kind === "stopping" && Service.settings.countdown !== false)
            return;
        // what asks something of the person goes first
        root.unshown = root.words(n).urgency ? [n].concat(root.unshown) : root.unshown.concat([n]);
    }
    function dismiss(): void {
        root.unshown = root.unshown.slice(1);
    }
    // what an admin must hear, they hear once, also if they were away when it came (Service)
    function told(n: var): void {
        if (n.kind === "peeked" && n.at > Prefs.peeked)
            Prefs.set("peeked", n.at);
    }

    Connections {
        target: Service

        function onNoticeArrived(n: var): void {
            if (root.on || n.kind === "peeked" || n.kind === "not-started")
                root.send(n);
        }
    }

    // one notify-send for each notice; with an action it waits for it, and says which was chosen.
    // It fails when nobody shows notifications here
    property Component sender: Component {
        Process {
            id: p

            required property var notice

            running: true
            stdout: StdioCollector {
                onStreamFinished: {
                    if (text.trim() === "sign-out")
                        Actions.signOut();
                }
            }
            onExited: code => {
                if (code === 0)
                    root.told(p.notice);
                else
                    root.show(p.notice);
                p.destroy();
            }
        }
    }
}
