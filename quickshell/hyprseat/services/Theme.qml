pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Hyprland
import "colour.js" as C

// The look: colours from the desktop (the first source found, or the one chosen), the seats'
// sixteen colours, sizes and motion. Every component takes its colours and timings from here.
Singleton {
    id: root

    readonly property string home: Quickshell.env("HOME")
    readonly property string stateHome: Quickshell.env("XDG_STATE_HOME") || home + "/.local/state"
    readonly property string cacheHome: Quickshell.env("XDG_CACHE_HOME") || home + "/.cache"
    readonly property string configHome: Quickshell.env("XDG_CONFIG_HOME") || home + "/.config"

    // ---- where the colours come from, in the order they are tried ----
    // each: id, name, where (a path or a setting), what it gives, found, roles (a scheme), dots
    readonly property var sources: [
        {
            id: "caelestia",
            name: "Caelestia",
            where: "~/.local/state/caelestia/scheme.json",
            gives: T.tr("The whole M3 scheme"),
            roles: caelestia.roles
        },
        {
            id: "matugen",
            name: "matugen",
            where: "~/.local/state/hyprseat/matugen.json",
            gives: T.tr("The whole M3 scheme"),
            roles: matugen.roles
        },
        {
            id: "wal",
            name: T.tr("wallust or pywal"),
            where: "~/.cache/wal/colors.json",
            gives: T.tr("The terminal’s 16 colours"),
            roles: wal.roles
        },
        {
            id: "gtk",
            name: T.tr("GTK theme accent"),
            where: "org.gnome.desktop.interface accent-color",
            gives: T.tr("One accent"),
            roles: gtk.roles
        },
        {
            id: "hyprland",
            name: T.tr("Window border"),
            where: "general:col.active_border",
            gives: T.tr("The active border"),
            roles: border.roles
        },
        {
            id: "hyprseat",
            name: T.tr("Hyprseat’s palette"),
            where: T.tr("always there"),
            gives: T.tr("Always there"),
            roles: root.builtin
        }
    ]

    // the source in use: the chosen one if it is there, else the first found
    readonly property var source: {
        const want = Prefs.colours;
        const found = root.sources.filter(s => s.roles !== null);
        return found.find(s => s.id === want) || found[0];
    }
    readonly property var roles: source.roles

    // Hyprseat's own palette: there when nothing else is
    readonly property var builtin: ({
            dark: true,
            bg: "#0a0c11",
            c0: "#0f1218",
            c1: "#141821",
            c2: "#1a1f2a",
            c3: "#212734",
            bright: "#29303f",
            on: "#e8ecf5",
            onv: "#a4adbf",
            ol: "#6e7890",
            olv: "#39404f",
            p: "#86cbff",
            onp: "#00344f",
            pc: "#1d4b6b",
            onpc: "#cbe6ff",
            s: "#b8c7da",
            sc: "#2a384a",
            onsc: "#c9d6e8",
            ter: "#d2b6ff",
            terc: "#4b3a6e",
            ontc: "#ecdcff",
            err: "#ff8590",
            errc: "#7d1f2b",
            onerrc: "#ffd9dc",
            ok: "#8fdcaa",
            okc: "#1f4a32",
            onokc: "#bff2d0",
            warn: "#f3c66d",
            warnc: "#5a4300",
            onwarnc: "#ffe3a8"
        })

    // ---- the roles, as every component uses them ----
    readonly property bool dark: roles.dark
    readonly property color bg: roles.bg
    readonly property color c0: roles.c0
    readonly property color c1: roles.c1
    readonly property color c2: roles.c2
    readonly property color c3: roles.c3
    readonly property color bright: roles.bright
    readonly property color on: roles.on
    readonly property color onv: roles.onv
    readonly property color ol: roles.ol
    readonly property color olv: roles.olv
    readonly property color p: roles.p
    readonly property color onp: roles.onp
    readonly property color pc: roles.pc
    readonly property color onpc: roles.onpc
    readonly property color s: roles.s
    readonly property color sc: roles.sc
    readonly property color onsc: roles.onsc
    readonly property color ter: roles.ter
    readonly property color terc: roles.terc
    readonly property color ontc: roles.ontc
    readonly property color err: roles.err
    readonly property color errc: roles.errc
    readonly property color onerrc: roles.onerrc
    readonly property color ok: roles.ok
    readonly property color okc: roles.okc
    readonly property color onokc: roles.onokc
    readonly property color warn: roles.warn
    readonly property color warnc: roles.warnc
    readonly property color onwarnc: roles.onwarnc

    // the primary for text on the inverse surface (snackbars)
    readonly property color inversePrimary: C.tone(C.toLch(roles.p).h, 36, roles.dark ? 40 : 80)

    // the seats' colours: same lightness and chroma, the hue turned by the golden angle from the main
    // desktop's palette, the same on every screen: an admin there says which (`settings.hue`),
    // everyone else takes it. They say each of theirs once: with two admins signed in, each with their
    // own, the last who changed has it (or they would go on answering one another for ever)
    readonly property int hue: Math.round(C.oklch(roles.p).h) % 360
    readonly property bool hueSays: Service.admin && Service.onMain
    readonly property var seatColours: C.seats(roles.p, roles.dark, hueSays || Service.settings.hue === undefined ? null : Service.settings.hue)
    onHueChanged: hueSettled.restart()
    onHueSaysChanged: hueSettled.restart()
    Connections {
        target: Service

        function onSettingsChanged(): void {
            hueSettled.restart();
        }
    }
    property int hueSaid: -1
    // at the start the sources are read one after the other, each better than the one before: the
    // seats are told the last one, and their colours change once
    Timer {
        id: hueSettled

        interval: 700
        onTriggered: {
            const now = Service.settings.hue;
            if (!root.hueSays || !Service.up || now === root.hue || (now !== undefined && root.hueSaid === root.hue))
                return;
            root.hueSaid = root.hue;
            Service.act("settings", { hue: root.hue });
        }
    }
    function seat(n: int): color {
        return seatColours[Math.max(0, Math.min(15, (n || 1) - 1))];
    }
    // a colour over another, as CSS color-mix(in srgb, a w, b)
    function mix(a: color, b: color, w: real): color {
        return Qt.rgba(a.r * w + b.r * (1 - w), a.g * w + b.g * (1 - w), a.b * w + b.b * (1 - w), a.a * w + b.a * (1 - w));
    }
    function alpha(c: color, a: real): color {
        return Qt.rgba(c.r, c.g, c.b, a);
    }

    // ---- sizes ----
    readonly property real k: Prefs.size / 100
    function px(n: real): real {
        return Math.round(n * k);
    }
    // the corners: small (a pressed button, a chip), medium (rows, fields), large (cards, dialogs);
    // a button at rest is round
    readonly property real rs: px(10)
    readonly property real rm: px(18)
    readonly property real rl: px(28)

    // ---- tokens (DESIGN.md): spacing and the type scale (the corners are just above) ----
    // spacing: these steps and no others
    readonly property real gap1: px(4)
    readonly property real gap2: px(8)
    readonly property real gap3: px(12)
    readonly property real gap4: px(16)
    readonly property real gap5: px(24)
    readonly property real gap6: px(32)
    readonly property real gap7: px(48)
    // the type scale, as Txt's styles: size in points before px(), and weight. `h` heads a section,
    // in sentence case: nothing is written in capitals.
    readonly property var type: ({
            t1: { size: 28, weight: Font.DemiBold },
            t2: { size: 18, weight: Font.DemiBold },
            t3: { size: 15, weight: Font.DemiBold },
            body: { size: 14, weight: Font.Normal },
            sub: { size: 12.5, weight: Font.Normal },
            h: { size: 12.5, weight: Font.DemiBold },
            mono: { size: 11.5, weight: Font.Normal }
        })
    // ---- end of tokens ----

    readonly property string font: rubik.name || "Rubik"
    readonly property string mono: jetbrains.name || "JetBrains Mono"
    readonly property string icons: "Material Symbols Rounded"

    // ---- motion: rich or measured; none when the system asks for less ----
    property bool systemCalm: false
    readonly property bool still: systemCalm
    readonly property bool rich: Prefs.motion === "rich" && !still
    readonly property int d1: still ? 0 : rich ? 200 : 120
    readonly property int d2: still ? 0 : rich ? 400 : 180
    readonly property int d3: still ? 0 : rich ? 600 : 240
    readonly property int stagger: still ? 0 : rich ? 50 : 12
    // cubic-bezier(.42,1.67,.21,.9) and (.05,.7,.1,1); measured: (.2,0,0,1)
    readonly property var spring: rich ? [0.42, 1.67, 0.21, 0.9, 1, 1] : [0.2, 0, 0, 1, 1, 1]
    readonly property var emph: rich ? [0.05, 0.7, 0.1, 1, 1, 1] : [0.2, 0, 0, 1, 1, 1]

    // ---- Caelestia's own look, for the panel attached to its bar ----
    property var caelestiaShell: null
    readonly property bool caelestiaThere: caelestia.roles !== null
    readonly property int caeRounding: caelestiaShell && caelestiaShell.border && caelestiaShell.border.rounding !== undefined ? caelestiaShell.border.rounding : 25
    readonly property int caeThickness: caelestiaShell && caelestiaShell.border && caelestiaShell.border.thickness !== undefined ? caelestiaShell.border.thickness : 10
    readonly property var caeTransparency: caelestiaShell && caelestiaShell.appearance && caelestiaShell.appearance.transparency ? caelestiaShell.appearance.transparency : ({ enabled: false, base: 0.85, layers: 0.4 })
    readonly property color caeSurface: caelestiaRaw && caelestiaRaw.surface ? "#" + caelestiaRaw.surface : bg
    property var caelestiaRaw: null
    property bool caeLight: false
    // Caelestia's time for its panels' motion (expressive default spatial, 500 ms) with its own
    // scale of times
    readonly property int caeSpatial: Math.round(500 * (caelestiaShell && caelestiaShell.appearance && caelestiaShell.appearance.anim && caelestiaShell.appearance.anim.durations && caelestiaShell.appearance.anim.durations.scale !== undefined ? caelestiaShell.appearance.anim.durations.scale : 1))
    // how opaque Caelestia draws its bar and panels: its transparency's base, 0.1 less with a
    // light scheme (as its Colours.qml does), or opaque without transparency
    readonly property real caeAlpha: caeTransparency.enabled ? Math.max(0, Math.min(1, (caeTransparency.base !== undefined ? caeTransparency.base : 0.85) - (caeLight ? 0.1 : 0))) : 1

    FontLoader {
        id: rubik

        source: Qt.resolvedUrl("../assets/fonts/Rubik.ttf")
    }

    FontLoader {
        id: jetbrains

        source: Qt.resolvedUrl("../assets/fonts/JetBrainsMono.ttf")
    }

    // ---- the sources ----
    // Caelestia: its scheme, M3 names
    FileView {
        id: caelestia

        property var roles: null

        path: root.stateHome + "/caelestia/scheme.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoadFailed: roles = null
        onLoaded: {
            try {
                const s = JSON.parse(text());
                root.caelestiaRaw = s.colours;
                root.caeLight = s.mode === "light";
                roles = root.fromM3(s.colours, s.mode !== "light");
            } catch (e) {
                roles = null;
            }
        }
    }

    // matugen: the template Hyprseat ships (/opt/hyprseat/share/hyprseat/matugen/hyprseat.json)
    // writes the same shape, without the mode: dark or light by its background
    FileView {
        id: matugen

        property var roles: null

        path: root.stateHome + "/hyprseat/matugen.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoadFailed: roles = null
        onLoaded: {
            try {
                const s = JSON.parse(text());
                const dark = s.mode ? s.mode !== "light" : C.lightness("#" + String(s.colours.background).replace(/^#/, "")) < 0.5;
                roles = root.fromM3(s.colours, dark);
            } catch (e) {
                roles = null;
            }
        }
    }

    // pywal and wallust: sixteen colours; the scheme grows from the most colourful of them
    FileView {
        id: wal

        property var roles: null

        path: root.cacheHome + "/wal/colors.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoadFailed: roles = null
        onLoaded: {
            try {
                const s = JSON.parse(text());
                const cs = [];
                for (let i = 1; i <= 6; i++)
                    cs.push(s.colors["color" + i]);
                const seed = cs.reduce((a, b) => C.toLch(b).C > C.toLch(a).C ? b : a);
                const dark = C.lightness(s.special.background) < 0.5;
                roles = C.scheme(seed, dark);
            } catch (e) {
                roles = null;
            }
        }
    }

    // GTK's accent and whether the desktop is dark; also whether it asks for less motion
    property bool prefersLight: false
    Process {
        id: gsettings

        command: ["sh", "-c", "for k in accent-color color-scheme enable-animations; do gsettings get org.gnome.desktop.interface $k 2>/dev/null || echo -; done"]
        running: true
        stdout: StdioCollector {
            onStreamFinished: {
                const [accent, scheme, anim] = text.trim().split("\n").map(s => s.replace(/'/g, ""));
                root.prefersLight = scheme === "prefer-light";
                root.systemCalm = anim === "false";
                const named = {
                    blue: "#3584e4",
                    teal: "#2190a4",
                    green: "#3a944a",
                    yellow: "#c88800",
                    orange: "#ed5b00",
                    red: "#e62d42",
                    pink: "#d56199",
                    purple: "#9141ac",
                    slate: "#6f8396"
                };
                gtk.roles = named[accent] ? C.scheme(named[accent], !root.prefersLight) : null;
            }
        }
    }
    QtObject {
        id: gtk

        property var roles: null
    }
    Process {
        command: ["gsettings", "monitor", "org.gnome.desktop.interface"]
        running: true
        stdout: SplitParser {
            onRead: gsettings.running = true
        }
    }

    // Hyprland's active border: one or two colours (a gradient: the second gives the tertiary hue)
    Process {
        id: hyprBorder

        command: ["hyprctl", "getoption", "general:col.active_border", "-j"]
        running: true
        stdout: StdioCollector {
            onStreamFinished: {
                try {
                    const g = JSON.parse(text).gradient || "";
                    const cs = g.split(" ").filter(s => /^[0-9a-fA-F]{8}$/.test(s)).map(s => "#" + s.slice(2));
                    border.roles = cs.length ? C.scheme(cs[0], !root.prefersLight, cs[1]) : null;
                } catch (e) {
                    border.roles = null;
                }
            }
        }
    }
    QtObject {
        id: border

        property var roles: null
    }
    Connections {
        target: Hyprland

        function onRawEvent(event): void {
            if (event.name === "configreloaded")
                hyprBorder.running = true;
        }
    }

    // Caelestia's shell settings: rounding, the frame's thickness, transparency
    FileView {
        path: root.configHome + "/caelestia/shell.json"
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoadFailed: root.caelestiaShell = null
        onLoaded: {
            try {
                root.caelestiaShell = JSON.parse(text());
            } catch (e) {
                root.caelestiaShell = null;
            }
        }
    }

    // an M3 scheme by its usual names (Caelestia's, matugen's) as our roles; what it lacks is
    // grown from its primary
    function fromM3(c, dark): var {
        const h = k => c[k] ? "#" + String(c[k]).replace(/^#/, "") : undefined;
        return C.fill({
            bg: h("background"),
            c0: h("surfaceContainerLow"),
            c1: h("surfaceContainer"),
            c2: h("surfaceContainerHigh"),
            c3: h("surfaceContainerHighest"),
            bright: h("surfaceBright"),
            on: h("onSurface"),
            onv: h("onSurfaceVariant"),
            ol: h("outline"),
            olv: h("outlineVariant"),
            p: h("primary"),
            onp: h("onPrimary"),
            pc: h("primaryContainer"),
            onpc: h("onPrimaryContainer"),
            s: h("secondary"),
            sc: h("secondaryContainer"),
            onsc: h("onSecondaryContainer"),
            ter: h("tertiary"),
            terc: h("tertiaryContainer"),
            ontc: h("onTertiaryContainer"),
            err: h("error"),
            errc: h("errorContainer"),
            onerrc: h("onErrorContainer"),
            ok: h("success"),
            okc: h("successContainer"),
            onokc: h("onSuccessContainer")
        }, dark);
    }
}
