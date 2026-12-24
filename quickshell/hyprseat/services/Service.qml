pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io

// Hyprseat's service as the interface sees it: what `hyprseat-app --bridge` last said of each kind,
// and requests to it. Every page reads from here; nothing else talks to the bridge.
Singleton {
    id: root

    // whether the service answers; `known` once the bridge has said either way
    property bool up: false
    property bool known: false
    // why it answers nothing though it runs, in its words; "" when it is not there at all
    property string why: ""
    // whether the seats have come: before, a seat looked for is not known to be missing
    property bool seatsKnown: false
    property var hello: ({})

    // the API's answers, as the `watch` events bring them
    property var seats: []
    property var devices: []
    property var outputs: []
    property var media: []
    property var audio: null   // null: only admins see where audio goes
    property var policy: ({ admins: [], users: [], lenders: [], greeter: null, allow_ports: [] })
    property var setups: []
    property string currentSetup: ""
    property var notices: []
    property var settings: ({ transition: true, notices: true })
    // the known terminals installed, in the order tried (Hyprseat's desktop starts the first)
    property var terminals: []
    // logind: who is signed in where; each connector's power
    property var sessions: []
    property var dpms: ({})
    // counts the daemon's word that a seat's layout changed: what shows one asks again
    property int layouts: 0
    // the seats stopped lately (`recent`)
    property var recent: []

    // who uses this interface, and where (HYPRSEAT_AS: only for looking at it as someone else
    // against the stand-in service of the tests)
    readonly property string me: Quickshell.env("HYPRSEAT_AS") || Quickshell.env("USER") || ""
    // the seat this session sits at; "" for the computer's own desktop
    readonly property string mySeat: {
        const x = Quickshell.env("HYPRSEAT_SEAT") || Quickshell.env("XDG_SEAT") || "";
        if (x.startsWith("seat-hyprseat-"))
            return x.slice("seat-hyprseat-".length);
        return "";
    }
    readonly property bool onMain: mySeat === ""
    readonly property bool admin: (policy.admins || []).includes(me)

    signal noticeArrived(var notice)
    // the icon in the bar's tray was clicked: `{do: "panel"|"window"|"settings", x, y}`
    signal trayAsked(var what)
    // a USB 3 hub is two to the kernel (a USB 3 hub and a USB 2 one, on one connector): one row
    // here, the faster half with `ports` both halves' ports, so what hangs from either is its
    function oneBox(list: var): var {
        const byId = {};
        for (const d of list)
            byId[d.id] = d;
        const port = d => d.id.split(":")[0];
        const speed = d => d.about && d.about.speed || 0;
        const out = [];
        for (const d of list) {
            const p = d.peer && byId[d.peer];
            if (!p || !p.hub) {
                out.push(d);
                continue;
            }
            if (speed(p) > speed(d) || (speed(p) === speed(d) && port(p) < port(d)))
                continue;
            out.push(Object.assign({}, d, {
                ports: [port(d), port(p)],
                seat: d.seat || p.seat || null,
                kinds: d.kinds
            }));
        }
        return out;
    }

    // what Apple devices tell, when usbmuxd says one came, went or was trusted (the bridge's)
    signal phonesTold(var phones)

    property int _next: 1
    property var _waiting: ({})
    property var _queue: []
    property var _seenNotices: ({})
    property bool _noticesPrimed: false

    // Sends a request to the service (or one of the bridge's own) and calls `done(answer)` when it
    // is answered: `{ok: true, ...}` or `{ok: false, error: {message, raw}}`.
    function ask(op, args, done): void {
        const id = root._next++;
        const req = Object.assign({ id: id, op: op }, args || {});
        // the service refuses fields it would not write itself: what is absent, the flags it
        // leaves out when off (`on` and `add` are always written), the lists it leaves out when
        // empty (`with` is always written: empty, it ends a share; so are setup-edit's lists:
        // empty, they drop all)
        for (const k of Object.keys(req))
            if (req[k] === undefined || req[k] === null || (req[k] === false && ["force", "wait", "held"].includes(k)) || (Array.isArray(req[k]) && !req[k].length && ["exclude", "shares", "audio"].includes(k) && op !== "setup-edit"))
                delete req[k];
        if (done)
            root._waiting[id] = done;
        // before the bridge runs (it starts once the preferences are read), they wait for it
        if (bridge.running)
            bridge.write(JSON.stringify(req) + "\n");
        else
            root._queue.push(req);
    }

    // The bridge again from the start: when the service seems gone and someone asks to retry.
    function retry(): void {
        if (bridge.running)
            bridge.running = false;
        else
            bridge.running = Prefs.loaded;
    }

    // The same, the refusal shown as a snackbar unless `fail` takes it.
    function act(op, args, ok, fail): void {
        ask(op, args, a => {
            if (a.ok) {
                if (ok)
                    ok(a);
            } else if (fail) {
                fail(a.error ? a.error.message : "", a);
            } else {
                Notify.error(a.error ? a.error.message : "");
            }
        });
    }

    // The computer's own login screen: Hyprseat's, which lends the screens, or as it was.
    function loginScreen(on: bool): void {
        act("login-screen", { on: on }, r => root.hello = Object.assign({}, root.hello, { login_screen: r.login_screen, login_screen_problem: r.login_screen_problem }));
    }

    function _event(kind, data): void {
        switch (kind) {
        case "service":
            root.known = true;
            root.up = !!(data && data.up);
            const why = data && data.why || "";
            root.why = why.charAt(0).toUpperCase() + why.slice(1);
            if (root.up)
                root.hello = data;
            break;
        case "seats":
            root.seats = data ? data.seats || [] : [];
            root.seatsKnown = true;
            root.ask("recent", null, a => root.recent = a.recent || []);
            break;
        case "devices":
            root.devices = root.oneBox(data ? data.devices || [] : []);
            break;
        case "outputs":
            root.outputs = data ? data.outputs || [] : [];
            break;
        case "media":
            root.media = data ? data.media || [] : [];
            break;
        case "audio":
            root.audio = data ? data.audio || [] : null;
            break;
        case "policy":
            if (data && data.policy)
                root.policy = data.policy;
            break;
        case "setups":
            root.setups = data ? data.setups || [] : [];
            root.currentSetup = data && data.current ? data.current : "";
            break;
        case "notices":
            root._notices(data ? data.notices || [] : []);
            break;
        case "settings":
            if (data && data.settings)
                root.settings = data.settings;
            if (data && data.terminals)
                root.terminals = data.terminals;
            break;
        case "sessions":
            root.sessions = data || [];
            break;
        case "dpms":
            root.dpms = data || {};
            break;
        case "layouts":
            root.layouts++;
            break;
        case "phones":
            root.phonesTold((data && data.phones) || []);
            break;
        case "tray":
            root.trayAsked(data || {});
            break;
        }
    }

    // the icon in the bar's tray, as the settings say (the bridge keeps it while it runs)
    function _tray(): void {
        if (bridge.running)
            root.ask("tray", { on: Prefs.tray }, a => {
                if (!a.ok)
                    console.warn("hyprseat: the tray:", a.error ? a.error.raw : "");
            });
    }

    // the screens' power is looked at only while the interface is on show
    readonly property bool onShow: Nav.windowOpen || Nav.panelAlive
    onOnShowChanged: root._look()
    function _look(): void {
        if (bridge.running)
            root.ask("look", { on: root.onShow }, () => {});
    }

    // new notices are shown once; those already there when we start are not news, but for what an
    // admin must hear, who may have been away (Prefs: up to when they were told)
    function _notices(list): void {
        root.notices = list;
        for (const n of list) {
            // a service that started again counts from 1
            const key = n.id + "@" + n.at;
            if (root._seenNotices[key])
                continue;
            root._seenNotices[key] = true;
            if (root._noticesPrimed || (n.kind === "peeked" && n.at > Prefs.peeked))
                root.noticeArrived(n);
        }
        root._noticesPrimed = true;
    }

    function _line(text): void {
        let m;
        try {
            m = JSON.parse(text);
        } catch (e) {
            console.warn("hyprseat: the bridge said", text);
            return;
        }
        if (m.event !== undefined) {
            root._event(m.event, m.data);
            return;
        }
        const done = root._waiting[m.id];
        delete root._waiting[m.id];
        if (done)
            done(m);
    }

    // the bridge: the installed app (HYPRSEAT_BRIDGE: another, e.g. a development build)
    readonly property string bridgePath: Quickshell.env("HYPRSEAT_BRIDGE") || "/opt/hyprseat/bin/hyprseat-app"

    Process {
        id: bridge

        command: Prefs.language ? [root.bridgePath, "--bridge", "--lang", Prefs.language] : [root.bridgePath, "--bridge"]
        running: Prefs.loaded
        stdinEnabled: true
        stdout: SplitParser {
            onRead: line => root._line(line)
        }
        stderr: SplitParser {
            onRead: line => console.warn("hyprseat bridge:", line)
        }
        onRunningChanged: {
            if (running) {
                const q = root._queue;
                root._queue = [];
                for (const r of q)
                    bridge.write(JSON.stringify(r) + "\n");
                T.load();
                root._tray();
                root._look();
            } else {
                // it went away (or the language changed): the answers it owed will not come
                root.up = false;
                root._waiting = {};
                restart.start();
            }
        }
    }

    // another language: the bridge starts again in it (its messages, and the words of T)
    Connections {
        target: Prefs

        function onLanguageChanged(): void {
            if (bridge.running)
                bridge.running = false;
        }
        function onTrayChanged(): void {
            root._tray();
        }
    }

    Timer {
        id: restart

        interval: 1000
        onTriggered: bridge.running = Prefs.loaded
    }
}
