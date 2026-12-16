pragma Singleton

import QtQuick
import Quickshell

// What the buttons do, said once: each asks the service and says how it went (a snackbar).
Singleton {
    id: root

    // the seats being restarted or stopped right now, so their buttons can wait
    property var busy: ({})

    function _busy(seat, on): void {
        const b = Object.assign({}, root.busy);
        if (on)
            b[seat] = true;
        else
            delete b[seat];
        root.busy = b;
    }

    // the seat's name on its screens for five seconds; the main seat's on ours
    function show(seat: var): void {
        if (!seat || !seat.seat) {
            Overlay.flash();
            return;
        }
        if (!seat.outputs.length)
            return;
        Service.act("show", { output: seat.outputs[0] });
    }

    // starts a seat as it was (a stopped one, or one to restart)
    function start(spec: var, done: var): void {
        root._busy(spec.seat, true);
        Service.act("start", {
            seat: spec.seat,
            user: spec.user && spec.user !== "-" ? spec.user : null,
            outputs: spec.outputs,
            devices: spec.devices
        }, a => {
            root._busy(spec.seat, false);
            Service.ask("forget", { seat: spec.seat });
            if (done)
                done(true);
        }, m => {
            root._busy(spec.seat, false);
            Notify.error(m);
            if (done)
                done(false);
        });
    }

    // stops a seat and starts it again with the same screens, devices and person
    function restart(seat: var): void {
        const spec = { seat: seat.seat, user: seat.user, outputs: seat.outputs, devices: seat.devices };
        root._busy(seat.seat, true);
        Service.act("stop", { seat: seat.seat }, () => {
            root.start(spec, ok => {
                if (ok)
                    Notify.show(T.f("{seat} started again", { seat: seat.seat }));
            });
        }, m => {
            root._busy(seat.seat, false);
            Notify.error(m);
        });
    }

    // stops a seat: at once, or giving whoever is in it `grace` seconds
    function stop(seat: var, grace: int): void {
        Service.act("stop", { seat: seat.seat, grace: grace > 0 ? grace : null }, a => {
            if (a.until)
                Notify.show(T.f("{user} has a minute to save: then {seat} stops", { user: seat.user, seat: seat.seat }));
            else
                Notify.show(T.f("{seat} stopped", { seat: seat.seat }), T.tr("Start again"), () => root.start(seat));
        });
    }

    // a screen of the computer's own desktop for the seats, and back
    function lend(output: string): void {
        Service.act("lend", { output: output }, () => Notify.show(T.f("{screen} lent: free for the seats", { screen: Model.outputNameOf(output) })));
    }

    function reclaim(output: string): void {
        Service.act("reclaim", { output: output }, () => Notify.show(T.f("{screen} is yours again", { screen: Model.outputNameOf(output) })));
    }

    // moves a device to a seat ("" or null: back to the main seat), with Undo
    function move(device: var, seat: string): void {
        const from = device.seat || null;
        Service.act("assign", { device: device.id, seat: seat || null }, () => {
            Notify.show(T.f("{device} moved to {seat}", { device: Model.shortName(device), seat: seat || T.tr("Main") }), T.tr("Undo"), () => Service.act("assign", { device: device.id, seat: from }));
        });
    }
}
