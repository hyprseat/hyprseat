pragma Singleton

import QtQuick
import Quickshell

// A new seat on its way, from the steps' last one: it goes on when the steps are closed. The
// screens of your desktop are lent first; the colour is given before it starts, so its screen
// shows it from the first moment; then the start, and what the steps asked for after it (where
// the audio goes, the setup). Each phase says when it ended, as the steps show it:
//   0 the screens go to the seat (it is there, starting); 1 its devices are its own;
//   2 Hyprland runs on it; 3 its login screen is up, or the person is in; 4 all done.
Singleton {
    id: root

    // {name, outputs, lend, devices, user, addUser, colour, audio ("follow"|"main"), setup}
    property var plan: null
    property int phase: -1
    // how long each phase took, in seconds
    property var took: []
    property string error: ""
    property real _since: 0

    readonly property bool going: plan !== null && phase < 4 && error === ""
    readonly property bool done: plan !== null && phase >= 4

    function go(p: var): void {
        root.plan = p;
        root.took = [];
        root.error = "";
        root.phase = 0;
        root._since = Date.now();
        // someone not yet a seat user becomes one, as in People
        if (p.addUser)
            Service.act("policy-edit", { add: true, role: "user", name: p.user }, () => root._lend(p.lend.slice()), m => root._fail(m));
        else
            root._lend(p.lend.slice());
    }

    function reset(): void {
        if (root.going)
            return;
        root.plan = null;
        root.phase = -1;
        root.error = "";
    }

    function _end(n: int): void {
        // a phase ends once; those it implies end with it
        while (root.phase <= n && root.phase < 4) {
            const t = root.took.slice();
            t[root.phase] = (Date.now() - root._since) / 1000;
            root._since = Date.now();
            root.took = t;
            root.phase += 1;
        }
        if (root.phase === 4)
            root._after();
    }

    function _fail(m: string): void {
        root.error = m || T.tr("The service did not say why");
    }

    function _lend(rest: var): void {
        if (!rest.length) {
            root._colour();
            return;
        }
        const o = rest.shift();
        Service.act("lend", { output: o }, () => root._lend(rest), m => root._fail(m));
    }

    function _colour(): void {
        const p = root.plan;
        // a refused colour is not a reason not to start
        Service.ask("seat-colour", { seat: p.name, colour: p.colour }, () => root._start());
    }

    function _start(): void {
        const p = root.plan;
        Service.act("start", {
            seat: p.name,
            user: p.user || null,
            outputs: p.outputs,
            devices: p.devices
        }, () => {
            Service.ask("forget", { seat: p.name });
            root._end(2);
            root._check();
        }, m => root._fail(m));
    }

    // where it is now, from what the service says of it
    function _check(): void {
        if (!root.going)
            return;
        // read here: a binding on the seats may not have heard of the change yet
        const s = Service.seats.find(x => x.seat === root.plan.name);
        if (!s)
            return;
        if (root.phase === 0)
            root._end(0);
        if (root.phase === 1 && root.plan.devices.every(id => {
                const d = Service.devices.find(x => x.id === id);
                return d && d.seat === root.plan.name;
            }))
            root._end(1);
        if (root.phase === 3 && (root.plan.user ? s.state === "running" : s.state === "greeter"))
            root._end(3);
    }

    function _after(): void {
        const p = root.plan;
        if (p.audio === "main")
            for (const o of p.outputs)
                if ((Service.audio || []).some(a => a.output === o))
                    Service.ask("audio", { output: o, to: "seat0" });
        if (p.setup) {
            const u = Service.setups.find(x => x.name === p.setup);
            if (u)
                Service.act("setup-edit", { name: u.name, seats: u.seats.map(x => x.seat).filter(n => n !== p.name).concat([p.name]) });
        }
    }

    Connections {
        target: Service

        function onSeatsChanged(): void {
            root._check();
        }
        function onDevicesChanged(): void {
            root._check();
        }
    }

    // a login screen that never says it is up: running is enough, after a while
    Timer {
        interval: 15000
        running: root.going && root.phase === 3
        onTriggered: root._end(3)
    }
}
