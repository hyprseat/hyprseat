pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Hyprland

// What Hyprseat adds to Hyprland while it runs, without touching anyone's files: the window
// floating and centred, blur behind the panel, two shortcuts. Added with `hyprctl eval` (Lua:
// every Hyprland from 0.57) or `hyprctl keyword` (an older one, on hyprland.conf) when the shell
// starts and whenever Hyprland reloads its configuration; one turned off goes away at once. The
// fourth piece, the icon and panel at sign-in, is the user unit `hyprseat-panel.service`.
Singleton {
    id: root

    // Lua (`hyprctl eval`) or hyprland.conf (`hyprctl keyword`): asked of Hyprland itself
    property bool lua: true
    property bool known: false
    property bool _stillMade: false
    property var _made: ({})
    // the binds Hyprland has now (`hyprctl binds -j`), to say whether a combination is free
    property var binds: []
    // the unit that starts the icon and the panel at sign-in: on, or off (null: no unit)
    property var autostart: null

    readonly property string ipc: "qs -p " + Quickshell.shellDir + " ipc call hyprseat"
    readonly property var keys: [
        { id: "panel", pref: "key_panel", combo: Prefs.keyPanel, what: "Hyprseat: open the panel", call: "panel" },
        { id: "window", pref: "key_window", combo: Prefs.keyWindow, what: "Hyprseat: open the window", call: "window seats" }
    ]

    // "SUPER ALT, P" (as hyprland.conf writes it) → "SUPER + ALT + P" (as Lua does)
    function luaCombo(c: string): string {
        const at = c.lastIndexOf(",");
        const mods = c.slice(0, at).trim().split(/[\s+]+/).filter(x => x);
        return mods.concat([c.slice(at + 1).trim()]).join(" + ");
    }
    // the key caps of a combination: ["Super", "Alt", "P"]
    function caps(c: string): var {
        const at = c.lastIndexOf(",");
        const name = { SUPER: "Super", ALT: "Alt", CTRL: "Ctrl", CONTROL: "Ctrl", SHIFT: "Shift" };
        return c.slice(0, at).trim().split(/[\s+]+/).filter(x => x).map(m => name[m.toUpperCase()] || m).concat([c.slice(at + 1).trim()]);
    }
    // the mask Hyprland gives a combination's modifiers
    function mask(c: string): int {
        const bits = { SHIFT: 1, CTRL: 4, CONTROL: 4, ALT: 8, MOD1: 8, SUPER: 64, MOD4: 64, WIN: 64 };
        let m = 0;
        for (const x of c.slice(0, c.lastIndexOf(",")).trim().split(/[\s+]+/))
            m |= bits[x.toUpperCase()] || 0;
        return m;
    }
    // free: no bind of someone else's on it (ours do not count, nor those of a submap)
    function free(c: string): bool {
        const key = c.slice(c.lastIndexOf(",") + 1).trim().toLowerCase();
        const m = root.mask(c);
        return !root.binds.some(b => b.modmask === m && !b.submap && String(b.key).toLowerCase() === key && !String(b.description || "").startsWith("Hyprseat"));
    }

    // the shortcuts that go in: a combination that a bind of yours has is left to it (Hyprland would
    // run both)
    readonly property var added: root.keys.filter(k => root.free(k.combo))

    // not a piece of choice: the panel and Show move by themselves (the panel out from under the
    // bar), so Hyprland's own animation of layers (sliding them in across the bar) is kept off
    // them; and their blur is of what is under every layer (xray), as the bar's own, so that next
    // to Caelestia's bar the panel is the same surface, not the bar blurred into it
    readonly property string stillRule: "hl.layer_rule({ match = { namespace = \"^hyprseat-(panel|show)$\" }, no_anim = true, xray = true })"

    // what each piece adds, as it is sent: Lua, or the keyword lines
    function code(id: string): string {
        const out = [];
        if (id === "window")
            out.push(root.lua ? "hl.window_rule({ match = { class = \"^org.quickshell$\", title = \"^Hyprseat$\" }, float = true, center = true })" : "windowrule = match:class ^(org.quickshell)$, match:title ^(Hyprseat)$, float on, center on");
        else if (id === "blur")
            out.push(root.lua ? "hl.layer_rule({ match = { namespace = \"^hyprseat-panel$\" }, blur = true, ignore_alpha = 0.3 })" : "layerrule = match:namespace ^(hyprseat-panel)$, blur on, ignore_alpha 0.3");
        else if (id === "still")
            out.push(root.lua ? root.stillRule : "layerrule = match:namespace ^(hyprseat-(panel|show))$, no_anim on, xray on");
        else if (id === "keys")
            for (const k of root.added)
                out.push(root.lua ? "hl.bind(\"" + root.luaCombo(k.combo) + "\", hl.dsp.exec_cmd(\"" + root.ipc + " " + k.call + "\"), { description = \"" + k.what + "\" })" : "bindd = " + k.combo + ", " + k.what + ", exec, " + root.ipc + " " + k.call);
        else if (id === "autostart")
            out.push(root._unitCode(root.autostart !== false));
        return out.join("\n");
    }

    // the commands of the switch at sign-in. The unit is enabled for everyone (`--global`), which
    // a user's own `disable` does not undo: off masks it, for them alone. On takes the mask away,
    // and enables it only where it is not enabled for everyone
    function _unitCode(on: bool): string {
        const does = what => "systemctl --user " + what + " hyprseat-panel.service";
        return on ? does("unmask") + "\n" + does("is-enabled -q") + " || " + does("enable") : does("mask");
    }

    // the Lua that turns a piece on or off: each kept in HYPRSEAT, so that it can be taken away
    function _lua(id: string, on: bool): string {
        if (id === "keys") {
            let s = "HYPRSEAT = HYPRSEAT or {}; for _, b in ipairs(HYPRSEAT.keys or {}) do b:remove() end; HYPRSEAT.keys = {};";
            if (on)
                for (const k of root.added)
                    s += " table.insert(HYPRSEAT.keys, hl.bind(\"" + root.luaCombo(k.combo) + "\", hl.dsp.exec_cmd(\"" + root.ipc + " " + k.call + "\"), { description = \"" + k.what + "\" }));";
            return s;
        }
        const make = id === "window" ? "hl.window_rule({ match = { class = \"^org.quickshell$\", title = \"^Hyprseat$\" }, float = true, center = true })" : "hl.layer_rule({ match = { namespace = \"^hyprseat-panel$\" }, blur = true, ignore_alpha = 0.3 })";
        // made again once each start: one left by an older Hyprseat may say something else
        const again = root._made[id] ? "" : "if HYPRSEAT." + id + " then HYPRSEAT." + id + ":set_enabled(false) end; HYPRSEAT." + id + " = nil; ";
        root._made[id] = true;
        return "HYPRSEAT = HYPRSEAT or {}; " + again + "if HYPRSEAT." + id + " then HYPRSEAT." + id + ":set_enabled(" + on + ") elseif " + on + " then HYPRSEAT." + id + " = " + make + " end";
    }

    // puts each piece as the preferences say, once the binds there are now are read
    function apply(): void {
        if (!root.known)
            return;
        runner.queue = runner.queue.concat([["hyprctl", "binds", "-j"], root._commands]);
        runner.next();
    }
    function _commands(): var {
        const on = { window: Prefs.pieceWindow, blur: Prefs.pieceBlur, keys: Prefs.pieceKeys };
        const cmds = [];
        if (root.lua) {
            // made again once each start (one left by an older Hyprseat may say less), then kept
            const again = root._stillMade ? "" : "if HYPRSEAT.still then HYPRSEAT.still:set_enabled(false) end; HYPRSEAT.still = nil; ";
            root._stillMade = true;
            cmds.push(["hyprctl", "eval", "HYPRSEAT = HYPRSEAT or {}; " + again + "HYPRSEAT.still = HYPRSEAT.still or " + root.stillRule]);
            for (const id of ["window", "blur", "keys"])
                cmds.push(["hyprctl", "eval", root._lua(id, on[id])]);
        } else {
            cmds.push(["hyprctl", "keyword", "layerrule", root.code("still").replace(/^layerrule = /, "")]);
            // a rule cannot be taken back by keyword: what is off is gone after a reload, and
            // then this runs again
            for (const k of root.added)
                cmds.push(["hyprctl", "keyword", "unbind", k.combo]);
            if (on.window)
                cmds.push(["hyprctl", "keyword", "windowrule", root.code("window").replace(/^windowrule = /, "")]);
            if (on.blur)
                cmds.push(["hyprctl", "keyword", "layerrule", root.code("blur").replace(/^layerrule = /, "")]);
            if (on.keys)
                for (const l of root.code("keys").split("\n").filter(l => l))
                    cmds.push(["hyprctl", "keyword", "bindd", l.replace(/^bindd = /, "")]);
        }
        return cmds;
    }
    // one turned off in hyprland.conf: a reload takes the rules away, then the rest come back
    function turnedOff(id: string): void {
        if (!root.lua && id !== "keys")
            runner.queue = runner.queue.concat([["hyprctl", "reload"]]);
        root.apply();
    }
    function setAutostart(on: bool): void {
        runner.queue = runner.queue.concat([["sh", "-c", root._unitCode(on)]]);
        runner.next();
    }
    function refreshBinds(): void {
        bindsProc.running = true;
    }
    function _read(binds: string): void {
        try {
            root.binds = JSON.parse(binds);
        } catch (e) {
            root.binds = [];
        }
    }

    Component.onCompleted: probe.running = true

    // which configuration Hyprland runs
    Process {
        id: probe

        command: ["hyprctl", "eval", "return"]
        stdout: StdioCollector {
            onStreamFinished: {
                // a Hyprland before Lua has no eval at all ("unknown request")
                root.lua = !text.includes("only supported with the lua") && !text.includes("unknown request");
                root.known = true;
                if (Prefs.loaded)
                    root.apply();
                unit.running = true;
            }
        }
    }

    // the commands, one after the other; a function gives its own when its turn comes
    Process {
        id: runner

        property var queue: []

        function next(): void {
            if (running || !queue.length)
                return;
            if (typeof queue[0] === "function")
                queue = queue[0]().concat(queue.slice(1));
            command = queue[0];
            queue = queue.slice(1);
            running = true;
        }

        stdout: StdioCollector {
            onStreamFinished: {
                const t = text.trim();
                if (runner.command.includes("binds"))
                    root._read(t);
                else if (t && t !== "ok")
                    console.warn("hyprseat pieces:", runner.command.join(" ").slice(0, 80), "→", t);
            }
        }
        onExited: {
            if (queue.length) {
                Qt.callLater(next);
            } else {
                root.refreshBinds();
                unit.running = true;
            }
        }
    }

    Process {
        id: bindsProc

        command: ["hyprctl", "binds", "-j"]
        stdout: StdioCollector {
            onStreamFinished: root._read(text)
        }
    }

    Process {
        id: unit

        command: ["systemctl", "--user", "is-enabled", "hyprseat-panel.service"]
        stdout: StdioCollector {
            onStreamFinished: {
                const t = text.trim();
                root.autostart = t === "enabled" ? true : t === "disabled" || t === "masked" ? false : null;
            }
        }
    }

    Connections {
        target: Prefs

        function onLoadedChanged(): void {
            if (Prefs.loaded)
                root.apply();
        }
        function onPieceWindowChanged(): void {
            Prefs.pieceWindow ? root.apply() : root.turnedOff("window");
        }
        function onPieceBlurChanged(): void {
            Prefs.pieceBlur ? root.apply() : root.turnedOff("blur");
        }
        function onPieceKeysChanged(): void {
            root.apply();
        }
        function onKeyPanelChanged(): void {
            root.apply();
        }
        function onKeyWindowChanged(): void {
            root.apply();
        }
    }

    // a reload drops what was added: add it again
    Connections {
        target: Hyprland

        function onRawEvent(event): void {
            if (event.name === "configreloaded")
                root.apply();
        }
    }
}
