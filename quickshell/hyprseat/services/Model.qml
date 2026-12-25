pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

// What the pages show, worked out from the service's answers: each seat's state as people see it,
// readable names for screens and devices, who holds what.
Singleton {
    id: root

    // ---- seats ----
    // Each running seat, with: view (on, locked, login, off, starting, waiting, error, stopping), its
    // session (logind: since, locked), and when it was locked as far as we saw. Someone else's seat,
    // to one who is not an admin (`hidden`: the service tells only its name, number, colour and
    // state), is free or taken, and nothing of its session is shown, though logind tells it.
    readonly property var seats: Service.seats.map(s => root.enrich(s)).sort((a, b) => a.number - b.number)
    property var _lockedSince: ({})

    function enrich(s): var {
        if (s.hidden)
            return Object.assign({}, s, {
                user: "",
                view: s.state === "greeter" ? "free" : "taken",
                session: null,
                since: 0,
                lockedSince: 0
            });
        const id = "seat-hyprseat-" + s.seat;
        const sess = Service.sessions.find(x => x.seat === id && x["class"] === "user") || null;
        const user = s.user && s.user !== "-" ? s.user : "";
        const offs = s.outputs.length > 0 && s.outputs.every(o => (Service.dpms[o] || "On") === "Off");
        let view = "on";
        if (s.stopping)
            view = "stopping";
        else if (s.state === "starting")
            view = "starting";
        else if (s.state === "waiting")
            view = "waiting";
        else if (s.state === "error")
            view = "error";
        else if (s.state === "greeter" || !user)
            view = "login";
        else if (sess && sess.locked)
            view = "locked";
        else if (offs)
            view = "off";
        return Object.assign({}, s, {
            user: user,
            view: view,
            session: sess,
            since: sess ? sess.since : 0,
            lockedSince: sess && sess.locked ? (sess.locked_since || root._lockedSince[sess.session] || 0) : 0
        });
    }

    // when a session was seen to lock: "locked for 12 minutes". One already locked when we
    // started has no such time (we do not know it).
    property var _wasLocked: null
    Connections {
        target: Service

        function onSessionsChanged(): void {
            const now = Math.floor(Date.now() / 1000);
            const before = root._wasLocked;
            const was = {}, since = {};
            for (const x of Service.sessions) {
                was[x.session] = x.locked;
                if (x.locked && (root._lockedSince[x.session] || (before && before[x.session] === false)))
                    since[x.session] = root._lockedSince[x.session] || now;
            }
            root._wasLocked = was;
            root._lockedSince = since;
        }
    }

    function seat(name: string): var {
        return root.seats.find(s => s.seat === name) || null;
    }

    // a seat's number and colour, running or not: a running one's, a stopped one's as
    // remembered, else none known (number 0)
    function look(name: string): var {
        const s = root.seat(name) || (Service.recent || []).find(r => r.seat === name);
        return s ? { number: s.number, colour: s.colour } : { number: 0, colour: 1 };
    }

    // the state as a tag: label, icon, colour kind
    function stateTag(view: string, s: var): var {
        switch (view) {
        case "on":
            return { label: T.tr("Active"), icon: "check_circle", kind: "ok" };
        case "locked":
            return { label: T.tr("Locked"), icon: "lock", kind: "" };
        case "login":
            return { label: T.tr("Login screen"), icon: "login", kind: "p" };
        case "off":
            return { label: T.tr("Screen off"), icon: "tv_off", kind: "warn" };
        case "starting":
            return { label: T.tr("Starting"), icon: "progress_activity", kind: "p", spin: true };
        case "waiting":
            return { label: T.tr("Waiting for its screen"), icon: "hourglass_empty", kind: "warn" };
        case "error":
            return { label: T.tr("Not responding"), icon: "error", kind: "err" };
        case "stopping":
            return { label: s && s.stopping ? T.f("Stops at {time}", { time: root.clock(s.stopping) }) : T.tr("Stopping"), icon: "timer", kind: "warn" };
        case "free":
            return { label: T.p("feminine", "Free"), icon: "login", kind: "p" };
        case "taken":
            return { label: T.p("feminine", "In use"), icon: "person", kind: "" };
        }
        return { label: T.tr("Stopped"), icon: "stop_circle", kind: "" };
    }

    // ---- screens ----
    // the computer's own screens and the free ones are those without a seat
    function output(name: string): var {
        return Service.outputs.find(o => o.name === name) || null;
    }

    function outputsOf(seat: string): var {
        return Service.outputs.filter(o => o.seat === seat);
    }

    // laptop, projector, tv or monitor: the connector, then the size its EDID gives
    // the screens your desktop shows now: on, nobody's, and drawn by your own compositor (a GPU
    // it does not drive, a test's virtual card, has outputs "on" that are not yours). Without any
    // in common (another compositor's names) the ones on and nobody's.
    readonly property var desktopScreens: {
        const on = Service.outputs.filter(o => o.connected && !o.seat && o.enabled);
        const drawn = on.filter(o => Quickshell.screens.some(s => s.name === o.name));
        return drawn.length ? drawn : on;
    }
    // the main seat keeps at least one screen: this is its last
    function lastScreen(o: var): bool {
        return !!o && root.desktopScreens.length <= 1 && root.desktopScreens.some(x => x.name === o.name);
    }

    function outputKind(o: var): string {
        if (!o)
            return "monitor";
        if (/^(eDP|LVDS|DSI)/.test(o.name))
            return "laptop";
        if (o.size_mm && o.size_mm[0] === 0 && o.size_mm[1] === 0)
            return "projector";
        if (o.size_mm && Math.hypot(o.size_mm[0], o.size_mm[1]) > 800)
            return "tv";
        return "monitor";
    }

    function outputIcon(o: var): string {
        return { laptop: "laptop", projector: "connected_tv", tv: "tv", monitor: "desktop_windows" }[outputKind(o)];
    }

    // the maker's short name: SAM → Samsung, GSM → LG. The PNP id first from the names people
    // know the brands by (pnp.ids has the company's legal name, often not the brand's), then
    // pnp.ids shortened.
    readonly property var brands: ({
            ACI: "ASUS",
            ACR: "Acer",
            AOC: "AOC",
            APP: "Apple",
            AUS: "ASUS",
            BNQ: "BenQ",
            CMN: "Chimei",
            DEL: "Dell",
            ENC: "EIZO",
            EPI: "Envision",
            GBT: "Gigabyte",
            GSM: "LG",
            HKC: "HKC",
            HPN: "HP",
            HWP: "HP",
            IVM: "iiyama",
            LEN: "Lenovo",
            MEI: "Panasonic",
            MSI: "MSI",
            NEC: "NEC",
            PHL: "Philips",
            SAM: "Samsung",
            SEC: "Epson",
            SHP: "Sharp",
            SNY: "Sony",
            TCL: "TCL",
            TSB: "Toshiba",
            VSC: "ViewSonic",
            XMI: "Xiaomi"
        })

    function maker(code: string): string {
        if (root.brands[code])
            return root.brands[code];
        const full = root._pnp[code];
        if (!full)
            return code;
        return full.replace(/[,.]?\s+(Inc\.?|Corporation|Corp\.?|Co\.?|Ltd\.?|Limited|GmbH|Electric Company|Electronics|Display Corp\.?|Technologies|International)\b.*$/i, "").split(" ")[0];
    }

    // a screen as people call it: "Samsung TV", "Dell U2723QE", "Laptop screen"
    function outputName(o: var): string {
        if (!o)
            return "";
        const kind = outputKind(o);
        if (kind === "laptop")
            return T.tr("Laptop screen");
        const m = o.maker ? maker(o.maker) : "";
        if (kind === "tv" && m)
            return T.f("{maker} TV", { maker: m });
        if (kind === "projector" && m)
            return T.f("{maker} projector", { maker: m });
        if (m && o.model)
            return o.model.toLowerCase().startsWith(m.toLowerCase()) ? o.model : m + " " + o.model;
        return o.model || m || o.name;
    }

    function outputNameOf(name: string): string {
        return outputName(output(name)) || name;
    }

    // "3840×2160"
    function resolution(o: var): string {
        return o && o.mode ? o.mode.split("@")[0].replace("x", "×") : "";
    }

    property var _pnp: ({})
    FileView {
        path: "/usr/share/hwdata/pnp.ids"
        printErrors: false
        onLoaded: {
            const out = {};
            for (const l of text().split("\n")) {
                const t = l.indexOf("\t");
                if (t === 3)
                    out[l.slice(0, 3)] = l.slice(4).trim();
            }
            root._pnp = out;
        }
    }

    // ---- devices ----
    // (a hub by its other half too: a seat, or a setup, may have it by that one)
    function device(id: string): var {
        return Service.devices.find(d => d.id === id) || Service.devices.find(d => d.peer === id) || null;
    }

    // what to show it as: its first kind (the one the service puts first)
    function kind(d: var): string {
        const k = d && d.kinds && d.kinds.length ? d.kinds[0] : "other";
        return k === "port" && d.kinds.length > 1 ? d.kinds[1] : k;
    }

    // what it is, in words: "Audio", "Webcam"
    function kindLabel(d: var): string {
        if (deviceIcon(d) === "mic")
            return T.tr("Microphone");
        return {
            keyboard: T.tr("Keyboard"),
            pointer: T.tr("Mouse"),
            touchpad: T.tr("Touchpad"),
            controller: T.tr("Controller"),
            audio: T.tr("Audio"),
            webcam: T.tr("Webcam"),
            hub: T.tr("Hub"),
            storage: T.tr("Drive")
        }[kind(d)] || T.tr("Device");
    }

    function deviceIcon(d: var): string {
        if (d && d.hub)
            return "hub";
        // a phone or a tablet: an Apple device that syncs, or one with its files or photos
        const can = (d && d.about && d.about.can) || [];
        if (kind(d) === "other" && (can.includes("apple") || can.includes("files") || can.includes("photos"))) {
            const p = root.phones[d.id];
            return p && p.class === "iPad" ? "tablet_mac" : "smartphone";
        }
        // a USB microphone says so in its name, more or less
        if (kind(d) === "audio" && /\b(mic|microphone|yeti|snowball|quadcast|seiren|podcast|at2020|nt-usb|wave:?\s?[13])\b/i.test(d.name || ""))
            return "mic";
        return {
            keyboard: "keyboard",
            pointer: "mouse",
            touchpad: "touchpad_mouse",
            controller: "stadia_controller",
            audio: "headset_mic",
            webcam: "videocam",
            hub: "hub",
            storage: "usb",
            port: "settings_input_hdmi"
        }[kind(d)] || "usb";
    }

    // a device as people call it: built-in ones by what they are ("ITE Device(8910) Keyboard" is
    // the laptop's keyboard), the others by the name they give
    // ---- what Apple devices say of themselves (the bridge asks usbmuxd: `phones`) ----
    // by device id: {name, model, version, class}
    property var phones: ({})

    // what usbmuxd tells now; a phone it lost while still plugged in (it drops one whose pairing
    // fails half way) keeps what it told until it is unplugged
    function setPhones(list: var): void {
        const m = {};
        for (const id of Object.keys(root.phones))
            if (Service.devices.some(d => d.present && d.id === id))
                m[id] = root.phones[id];
        for (const p of list || [])
            m[p.device] = Object.assign({}, m[p.device] || {}, ...Object.keys(p).filter(k => p[k] !== "").map(k => ({ [k]: p[k] })));
        root.phones = m;
    }
    function askPhones(): void {
        if (!Service.devices.some(d => d.present && d.id.includes(":05ac:"))) {
            root.phones = {};
            return;
        }
        Service.ask("phones", {}, r => root.setPhones(r && r.phones));
    }
    // usbmuxd comes up with the phone and takes a moment: asked twice after a change
    Timer {
        id: phonesSoon

        interval: 1500
        onTriggered: {
            root.askPhones();
            phonesLater.restart();
        }
    }
    Timer {
        id: phonesLater

        interval: 5000
        onTriggered: root.askPhones()
    }
    Connections {
        target: Service

        function onDevicesChanged(): void {
            // unplugged: forgotten (another phone may come on the same port)
            const kept = {};
            for (const id of Object.keys(root.phones))
                if (Service.devices.some(d => d.present && d.id === id))
                    kept[id] = root.phones[id];
            root.phones = kept;
            phonesSoon.restart();
        }
        // usbmuxd's news, through the bridge: a phone trusted tells more at once
        function onPhonesTold(list: var): void {
            root.setPhones(list);
        }
    }
    // and now and then while one is plugged in: unlocked, a phone tells more
    Timer {
        running: Service.devices.some(d => d.present && d.id.includes(":05ac:"))
        interval: 60000
        repeat: true
        triggeredOnStart: true
        onTriggered: root.askPhones()
    }

    // what the phone tells of itself, when the one looking may know it: an admin, or the seat
    // it is at (a phone's name is often its owner's)
    function phone(d: var): var {
        const p = d ? root.phones[d.id] : null;
        return p && (Service.admin || (d.seat || "") === Service.mySeat) ? p : null;
    }
    // Apple's model codes, as people know them; others as they are
    function appleModel(code: string): string {
        const n = {
            "iPhone12,1": "iPhone 11", "iPhone12,3": "iPhone 11 Pro", "iPhone12,5": "iPhone 11 Pro Max", "iPhone12,8": "iPhone SE (2)",
            "iPhone13,1": "iPhone 12 mini", "iPhone13,2": "iPhone 12", "iPhone13,3": "iPhone 12 Pro", "iPhone13,4": "iPhone 12 Pro Max",
            "iPhone14,4": "iPhone 13 mini", "iPhone14,5": "iPhone 13", "iPhone14,2": "iPhone 13 Pro", "iPhone14,3": "iPhone 13 Pro Max",
            "iPhone14,6": "iPhone SE (3)", "iPhone14,7": "iPhone 14", "iPhone14,8": "iPhone 14 Plus",
            "iPhone15,2": "iPhone 14 Pro", "iPhone15,3": "iPhone 14 Pro Max", "iPhone15,4": "iPhone 15", "iPhone15,5": "iPhone 15 Plus",
            "iPhone16,1": "iPhone 15 Pro", "iPhone16,2": "iPhone 15 Pro Max",
            "iPhone17,1": "iPhone 16 Pro", "iPhone17,2": "iPhone 16 Pro Max", "iPhone17,3": "iPhone 16", "iPhone17,4": "iPhone 16 Plus", "iPhone17,5": "iPhone 16e",
            "iPhone18,1": "iPhone 17 Pro", "iPhone18,2": "iPhone 17 Pro Max", "iPhone18,3": "iPhone 17", "iPhone18,4": "iPhone Air"
        }[code];
        return n || code;
    }
    // which iPhones have a chip, for when the phone itself does not tell
    function chipModels(chip: string): string {
        return {
            "A12": "XS, XS Max, XR",
            "A13": "11, 11 Pro, SE (2)",
            "A14": "12, 12 mini, 12 Pro",
            "A15": "13, 14, SE (3)",
            "A16": "14 Pro, 15, 15 Plus",
            "A17 Pro": "15 Pro, 15 Pro Max",
            "A18": "16, 16 Plus, 16 Pro, 16e"
        }[chip] || "";
    }
    // what the device is beyond its name, in a few words: "iPhone 15 Pro · iOS 18.2"
    function aboutLine(d: var): string {
        if (!d)
            return "";
        const a = d.about || {};
        const p = root.phone(d);
        const parts = [];
        if (p && p.model) {
            const os = p.class === "iPad" ? "iPadOS" : p.class === "Watch" ? "watchOS" : "iOS";
            parts.push(root.appleModel(p.model) + (p.version ? " · " + os + " " + p.version : ""));
        } else if (a.chip) {
            const m = root.chipModels(a.chip);
            parts.push(m ? T.f("{chip}: iPhone {models}", { chip: a.chip, models: m }) : a.chip);
        }
        return parts.join(" · ");
    }
    // what it offers besides its kinds, as small icons with their names (on hover)
    function offers(d: var): var {
        const all = { photos: ["photo_library", T.tr("Photos")], files: ["folder", T.tr("Files")], network: ["lan", T.tr("Internet through the cable")] };
        return ((d && d.about && d.about.can) || []).filter(c => all[c]).map(c => ({ icon: all[c][0], label: all[c][1] }));
    }
    // how it charges, as an icon and its name: slowly, normally, fast, full
    function chargeOf(d: var): var {
        const c = ((d && d.about) || {}).charging;
        const all = {
            slow: ["battery_charging_30", T.tr("Charging slowly")],
            charging: ["battery_charging_full", T.tr("Charging")],
            fast: ["bolt", T.tr("Fast charging")],
            full: ["battery_full", T.tr("Charged")]
        };
        return all[c] ? { icon: all[c][0], label: all[c][1] } : null;
    }
    // its battery as a percentage, when it says it: "55%"
    function batteryText(d: var): string {
        const a = (d && d.about) || {};
        return a.battery !== undefined ? a.battery + "%" : "";
    }
    function batteryIcon(d: var): string {
        const a = (d && d.about) || {};
        const c = root.chargeOf(d);
        if (c)
            return c.icon;
        return a.battery < 15 ? "battery_alert" : a.battery < 50 ? "battery_3_bar" : a.battery < 85 ? "battery_5_bar" : "battery_full";
    }
    // the small icons of a device's row: how it charges (when no percentage says it), then what
    // it offers
    function badges(d: var): var {
        const c = root.chargeOf(d);
        return (c && root.batteryText(d) === "" ? [c] : []).concat(root.offers(d));
    }
    // the link, for the curious: "USB 2 · 480 Mbit/s · asks 500 mA"
    function linkLine(d: var): string {
        const a = (d && d.about) || {};
        const parts = [];
        if (a.speed !== undefined) {
            const gen = a.speed >= 20000 ? "USB 3.2 2×2" : a.speed >= 10000 ? "USB 3.2" : a.speed >= 5000 ? "USB 3" : a.speed >= 480 ? "USB 2" : "USB 1";
            parts.push(gen + " · " + (a.speed >= 1000 ? (a.speed / 1000) + " Gbit/s" : a.speed + " Mbit/s"));
        }
        if (a.power)
            parts.push(T.f("asks {ma} mA", { ma: a.power }));
        return parts.join(" · ");
    }

    function name(d: var): string {
        if (!d)
            return "";
        const ph = root.phone(d);
        if (ph && ph.name)
            return ph.name;
        if (d.removable === "fixed") {
            const n = {
                keyboard: T.tr("Laptop keyboard"),
                touchpad: T.tr("Touchpad"),
                pointer: T.tr("Built-in pointer"),
                webcam: T.tr("Built-in webcam"),
                audio: T.tr("Built-in audio")
            }[kind(d)];
            if (n)
                return n;
        }
        return d.name || (d.kinds && d.kinds[0] === "port" ? T.f("Port {port}", { port: d.id }) : d.id);
    }

    // the name without the maker's words when they only make it longer: "Logitech K380" → "K380"
    function shortName(d: var): string {
        if (!d)
            return "";
        const n = name(d);
        return n.replace(/^(Logitech|Razer|Microsoft|Corsair|SteelSeries|HyperX)\s+/i, "");
    }

    // the port it is on: "USB 3-1"; internal ones say so. A Bluetooth device is on none: its address
    // tells it from another of the same name
    function port(d: var): string {
        if (!d)
            return "";
        if (d.removable === "fixed")
            return ["keyboard", "webcam"].includes(kind(d)) ? T.p("feminine", "internal") : T.tr("internal");
        if (d.id.startsWith("bt:"))
            return Service.devices.some(o => o.id !== d.id && o.id.startsWith("bt:") && root.name(o) === root.name(d)) ? "Bluetooth " + d.id.slice(3).toUpperCase() : "Bluetooth";
        return "USB " + (d.ports || [d.id.split(":")[0]]).join(" · ");
    }
    // a Bluetooth device that is not connected is off, not unplugged. The service lists to admins
    // the paired keyboards and mice that are, nobody's too: one can go to a seat before it is on
    function off(d: var): bool {
        return !!d && !d.present && !d.unpaired && d.id.startsWith("bt:");
    }
    // why a device is not here now, in a word; "" when it is. A seat's that is paired no more
    // (`unpaired`) does not come back by being turned on
    function away(d: var): string {
        return !d || d.present ? "" : d.unpaired ? T.tr("not paired") : root.off(d) ? T.tr("off") : T.tr("unplugged");
    }
    // the same as a tag: label, icon, colour kind
    function awayTag(d: var): var {
        if (root.off(d))
            return { label: T.tr("Off"), icon: "power_settings_new", kind: "" };
        return d && d.unpaired ? { label: T.tr("Not paired"), icon: "bluetooth_disabled", kind: "warn" } : { label: T.tr("Not plugged in"), icon: "power_off", kind: "warn" };
    }
    // its short name, and why it is not here now: "K380 (off)"
    function nameNow(d: var): string {
        const why = root.away(d);
        return root.shortName(d) + (why ? " (" + why + ")" : "");
    }

    // the devices a seat holds (its claims, present or not), hubs before what hangs from them
    function devicesOf(seat: string): var {
        return Service.devices.filter(d => d.seat === seat);
    }

    // the USB port a device is on: "1-4.2"
    function portOf(d: var): string {
        return d ? d.id.split(":")[0] : "";
    }
    // `d` hangs from hub `h` (from either half of a USB 3 hub)
    function hangs(h: var, d: var): bool {
        return !!h && h !== d && (h.ports || [portOf(h)]).some(p => portOf(d).startsWith(p + "."));
    }
    function hubOf(d: var): var {
        return Service.devices.find(h => h.hub && hangs(h, d)) || null;
    }

    // what `share` goes by, for a device shared with the hub or port it is on: the hub, or the device
    // itself for its port (`claimOf`), which has no name of its own
    function sharedAs(d: var): var {
        return d && (d.shared || []).length && d.claim && device(d.claim) || d;
    }
    function claimOf(d: var): string {
        return (d.shared || []).length && d.claim || d.id;
    }

    // the disk that formatting a drive erases: its only one. A slot of a card reader with no card in
    // it (size 0) is none
    function disk(d: var): var {
        const cards = (d && d.disks || []).filter(x => x.size > 0);
        return cards.length === 1 ? cards[0] : null;
    }
    function empty(d: var): bool {
        return !!d && (d.disks || []).length > 0 && d.disks.every(x => !x.size);
    }

    // a seat's devices as a tree: each hub with what hangs from it, then the rest, the unplugged
    // last. [{device, children: [device]}]. `seat` "" is the main seat: what no seat holds.
    function treeOf(seat: string): var {
        const mine = Service.devices.filter(d => (d.seat || "") === seat && !(d.kinds || []).includes("storage"));
        const hubs = mine.filter(d => d.hub);
        const under = hangs;
        const top = mine.filter(d => !hubs.some(h => under(h, d)));
        const rank = d => (d.present ? 0 : 4) + (d.hub ? 0 : 1) + (d.removable === "fixed" ? 0 : 1);
        top.sort((a, b) => rank(a) - rank(b) || name(a).localeCompare(name(b)));
        return top.map(d => ({
                    device: d,
                    children: d.hub ? mine.filter(c => under(d, c)) : []
                }));
    }

    // what is shared with a seat: devices and drives; `ro` when read-only
    function sharedWith(seat: string): var {
        const out = [];
        for (const d of Service.devices)
            for (const w of d.shared || [])
                if (w === seat || w === seat + ":ro")
                    out.push({ device: d, ro: w.endsWith(":ro") });
        return out;
    }

    // ---- people ----
    function role(user: string): string {
        const p = Service.policy;
        if ((p.admins || []).includes(user))
            return "admin";
        if ((p.users || []).includes(user))
            return "user";
        return "";
    }

    // the seat someone sits at now, if any
    function roleLabel(user: string): string {
        return { admin: T.tr("Admin"), user: T.tr("Seat user") }[role(user)] || "";
    }

    function seatOfUser(user: string): var {
        return root.seats.find(s => s.user === user) || null;
    }

    // ---- time ----
    function clock(t: int): string {
        return Qt.formatTime(new Date(t * 1000), "hh:mm");
    }

    // "3 min ago", "2 h ago": for the seats stopped lately
    function ago(t: int): string {
        const m = Math.max(0, Math.round((Date.now() / 1000 - t) / 60));
        if (m < 1)
            return T.tr("just now");
        if (m < 60)
            return T.n("{n} minute ago", "{n} minutes ago", m);
        const h = Math.round(m / 60);
        if (h < 24)
            return T.n("{n} hour ago", "{n} hours ago", h);
        // by the calendar: yesterday, some days ago, else the date in the interface's language
        const then = new Date(t * 1000), today = new Date();
        const days = Math.round((new Date(today.getFullYear(), today.getMonth(), today.getDate()) - new Date(then.getFullYear(), then.getMonth(), then.getDate())) / 86400000);
        if (days <= 1)
            return T.f("yesterday, {time}", { time: then.toLocaleTimeString(Qt.locale(T.lang), "HH:mm") });
        if (days < 7)
            return T.n("{n} day ago", "{n} days ago", days);
        return then.toLocaleDateString(Qt.locale(T.lang), then.getFullYear() === today.getFullYear() ? "d MMM" : "d MMM yyyy");
    }

    // a person's colour: their seat's, the main seat's for you, else one of the free ones by
    // their name, the same each time
    function personColour(u: string): int {
        const s = seatOfUser(u);
        if (s)
            return s.colour;
        if (u === Service.me)
            return 1;
        let h = 0;
        for (let i = 0; i < u.length; i++)
            h = (h * 31 + u.charCodeAt(i)) % 997;
        return 7 + h % 10;
    }

    // how long since: "12 minutes", "1 hour and 12 minutes"
    function duration(t: int): string {
        const m = minutesSince(t);
        if (m < 60)
            return T.n("{n} minute", "{n} minutes", Math.max(1, m));
        const h = Math.floor(m / 60), r = m % 60;
        const hours = T.n("{n} hour", "{n} hours", h);
        return r ? T.f("{hours} and {minutes}", { hours: hours, minutes: T.n("{n} minute", "{n} minutes", r) }) : hours;
    }

    function minutesSince(t: int): int {
        return Math.max(0, Math.round((Date.now() / 1000 - t) / 60));
    }

    // a drive in a line: who has it open, or why nobody has
    function driveState(m: var): string {
        const users = (m.doors || []).map(x => x.user);
        if (users.length)
            return T.f("Open for {users}", { users: T.list(users) });
        if (m.locked)
            return T.tr("Encrypted, locked");
        // (one that opens only to be read is so once it is ejected too)
        if ((m.ejected || []).length)
            return T.tr("Ejected: it can be unplugged");
        return m.problem ? T.tr("It does not open") : "";
    }

    // which volume of its stick, when the stick has others ("": it is the only one)
    function volume(m: var): string {
        const others = Service.media.some(x => x.device === m.device && x.dev !== m.dev);
        return others && m.device ? m.label || String(m.dev).split("/").pop() : "";
    }

    // what keeps a drive from opening as it should, and what one can do ("": nothing)
    function driveTrouble(m: var): string {
        const why = trouble(m);
        // (it was unlocked, and is locked again)
        return why && m.locked ? T.tr("The passphrase was right.") + " " + why : why;
    }

    function trouble(m: var): string {
        switch (m.problem) {
        case "unclean":
            return T.tr("Read only: it was not ejected where it was used last, or it needs a repair.") + " " + (m.fstype === "ntfs" ? T.tr("To write on it, check it on Windows (Properties, Tools, Check), or on Linux with “ntfsfix -d”, while it is not at a seat.") : T.tr("To write on it, repair it on the computer it comes from, or on Linux with “fsck”, while it is not at a seat."));
        case "failed":
            return T.tr("It does not open: it may need a repair, on the computer it comes from.");
        case "held":
            return T.tr("It does not open: a program still has it open from before. Close that program, or unplug the drive and plug it in again.");
        case "missing":
            return T.tr("It does not open: it is on several disks, and not all of them are plugged in.");
        case "protected":
            return T.tr("It does not open while it is write-protected: move its lock switch, then plug it in again.");
        case "restart":
            return T.tr("Hyprseat cannot open it now: the computer’s system was upgraded. Restart the computer.");
        case "unrecognised":
            return T.tr("Hyprseat recognises nothing on it: it may be new, encrypted or damaged.");
        case "unknown":
            return T.f("Hyprseat does not open this kind of drive ({kind}): plug it into a computer that does.", { kind: m.inside || m.fstype });
        }
        return m.problem ? T.tr("It does not open") : "";
    }

    // a size: 32 GB, never broken over two lines (a no-break space)
    function bytes(n: real): string {
        if (!n)
            return "0 B";
        const u = ["B", "kB", "MB", "GB", "TB"];
        let i = 0;
        while (n >= 1000 && i < u.length - 1) {
            n /= 1000;
            i++;
        }
        // 12 GB, 1,5 TB: a decimal only under ten, and only when it is not zero
        const r = n >= 10 || i === 0 ? Math.round(n) : Math.round(n * 10) / 10;
        return r.toLocaleString(Qt.locale(T.lang), "f", Number.isInteger(r) ? 0 : 1) + "\u00a0" + u[i];
    }
}
