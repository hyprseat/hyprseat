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
    // Signs out of this desktop; at a seat, with the transition on, after "Bye, giulia" on its
    // screens for a moment
    function signOut(): void {
        Nav.panelOpen = false;
        if (Service.onMain || Service.settings.transition === false) {
            Service.act("sign-out");
            return;
        }
        Nav.bye = true;
        byeTimer.restart();
    }
    property Timer byeTimer: Timer {
        interval: 1300
        onTriggered: Service.act("sign-out", null, null, m => {
            Nav.bye = false;
            Notify.error(m);
        })
    }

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
    // stops a seat and starts it again, as it was or with `changes` (another user, one more
    // screen): {user, outputs, devices}
    function restart(seat: var, changes: var): void {
        const spec = Object.assign({ seat: seat.seat, user: seat.user, outputs: seat.outputs, devices: seat.devices }, changes || {});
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

    // moves some devices to a seat ("" back to the main seat), with one Undo for all of them
    function moveMany(devices: var, seat: string): void {
        if (devices.length === 1)
            return root.move(devices[0], seat);
        const back = devices.map(d => ({ device: d.id, seat: d.seat || null }));
        let left = devices.length, moved = 0;
        const one = () => {
            if (--left === 0 && moved)
                Notify.show(T.n("{n} device moved to {seat}", "{n} devices moved to {seat}", moved, { seat: seat || T.tr("Main") }), T.tr("Undo"), () => back.forEach(b => Service.act("assign", b)));
        };
        for (const d of devices)
            Service.act("assign", { device: d.id, seat: seat || null }, () => {
                moved++;
                one();
            }, e => {
                Notify.error(e);
                one();
            });
    }

    // ---- the questions before them ----

    // where some devices go together; `done` runs once they are on their way
    function askMoveMany(devices: var, done: var): void {
        const at = devices.map(d => d.seat || "");
        const options = [{ value: "", label: T.tr("Main"), sub: T.tr("Your desktop"), number: 1 }].concat(Model.seats.map(s => ({
                        value: s.seat,
                        label: s.seat,
                        sub: s.user || "",
                        number: s.number,
                        colour: s.colour
                    })));
        Nav.ask("pick", {
            title: T.n("Move {n} device", "Move {n} devices", devices.length),
            sub: T.list(devices.map(d => Model.shortName(d))),
            icon: "devices",
            options: options,
            value: at.every(s => s === at[0]) ? at[0] : null,
            note: devices.some(d => d.hub) ? T.tr("With what is plugged into it, now and later.") : "",
            action: T.tr("Move"),
            run: v => {
                const go = devices.filter(d => (d.seat || "") !== v);
                if (go.length)
                    root.moveMany(go, v);
                if (done)
                    done();
            }
        });
    }

    // where a device goes: the main seat or a running seat
    function askMove(device: var): void {
        const options = [{ value: "", label: T.tr("Main"), sub: T.tr("Your desktop"), number: 1 }].concat(Model.seats.map(s => ({
                        value: s.seat,
                        label: s.seat,
                        sub: s.user || "",
                        number: s.number,
                        colour: s.colour
                    })));
        Nav.ask("pick", {
            title: T.f("Move {device}", { device: Model.name(device) }),
            sub: Model.port(device),
            icon: Model.deviceIcon(device),
            options: options,
            value: device.seat || "",
            note: device.hub ? T.tr("With what is plugged into it, now and later.") : "",
            action: T.tr("Move"),
            run: v => {
                if (v !== (device.seat || ""))
                    root.move(device, v);
            }
        });
    }

    // who sits at a seat from now: it starts again with them
    function askPerson(seat: var): void {
        const p = Service.policy || {};
        const people = (p.users || []).concat((p.admins || []).filter(u => !(p.users || []).includes(u)));
        const options = [{ value: "", label: T.tr("Login screen"), sub: T.tr("Whoever sits there signs in with their account"), icon: "login" }].concat(people.map(u => {
            const at = Model.seatOfUser(u);
            return {
                value: u,
                label: u,
                sub: at && at.seat !== seat.seat ? T.f("Now at {seat}", { seat: at.seat }) : Model.roleLabel(u),
                icon: "person",
                disabled: !!at && at.seat !== seat.seat
            };
        }));
        Nav.ask("pick", {
            title: T.f("Who sits at {seat}?", { seat: seat.seat }),
            sub: T.tr("The seat starts again: what is open there closes."),
            icon: "person",
            options: options,
            value: seat.user || "",
            action: T.tr("Restart with them"),
            run: v => {
                if (v !== (seat.user || ""))
                    root.restart(seat, { user: v || null });
            }
        });
    }

    // one more screen for a seat, among the free ones (on any graphics card)
    function askScreen(seat: var): void {
        const free = Service.outputs.filter(o => o.connected && !o.seat && !o.enabled);
        Nav.ask("pick", {
            title: T.f("A screen more for {seat}", { seat: seat.seat }),
            sub: T.tr("The seat starts again with it: what is open there closes."),
            icon: "add_to_queue",
            options: free.map(o => ({
                        value: o.name,
                        label: Model.outputName(o),
                        sub: o.name + " · " + Model.resolution(o),
                        icon: Model.outputIcon(o)
                    })),
            value: free.length === 1 ? free[0].name : null,
            action: T.tr("Restart with it"),
            run: v => root.restart(seat, { outputs: seat.outputs.concat([v]) })
        });
    }

    // stops sharing a device with a seat
    function unshare(device: var, seat: string): void {
        const keep = (device.shared || []).filter(w => w !== seat && w !== seat + ":ro");
        Service.act("share", { device: device.id, with: keep }, () => Notify.show(T.f("{device} no longer shared with {seat}", { device: Model.name(device), seat: seat })));
    }

    // a device of the main seat for a seat: those it could take
    function askAdd(seat: var): void {
        const free = Service.devices.filter(d => !d.seat && d.present && d.selectable && d.removable !== "fixed" && !(d.kinds || []).includes("storage") && !(d.shared || []).length);
        Nav.ask("pick", {
            title: T.f("A device for {seat}", { seat: seat.seat }),
            sub: T.tr("From the main seat: it moves at once, whoever uses it"),
            icon: "add",
            options: free.map(d => ({
                        value: d.id,
                        label: Model.name(d),
                        sub: Model.port(d),
                        icon: Model.deviceIcon(d)
                    })),
            value: null,
            note: free.length ? "" : T.tr("Nothing free: plug one in, or find it by pressing a key."),
            action: T.tr("Move"),
            run: v => root.move(Model.device(v), seat.seat)
        });
    }

    // a seat stops waiting for a device that is not plugged in, or a port it holds
    function forget(device: var): void {
        Service.act("assign", { device: device.id, seat: null }, () => Notify.show(T.f("{device} forgotten", { device: Model.name(device) })));
    }
}
