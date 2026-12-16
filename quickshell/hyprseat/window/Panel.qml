pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Hyprland
import qs.services
import qs.window.panel

// The panel by the bar (`hyprseat-panel`), on the screen the pointer is on. With Caelestia's bar
// on the left it comes out of the bar: flush with it, in its surface colour, rounded as its
// panels, with the concave corners where it meets the bar; Caelestia's files are not touched,
// only read. With another bar it floats beside it, by the pointer (where the icon was clicked);
// or, as the settings say, in the corner nearest the pointer. A click outside or Esc closes it.
PanelWindow {
    id: win

    // where the pointer is, and the screen it is on (hyprctl): read once, as it opens
    property var mon: null
    property real px: 0
    property real py: 0

    // reserved by bars: left, top, right, bottom
    readonly property var res: mon && mon.reserved ? mon.reserved : [0, 0, 0, 0]
    readonly property bool turned: !!mon && mon.transform % 2 === 1
    readonly property real sw: mon ? (turned ? mon.height : mon.width) / mon.scale : 1920
    readonly property real sh: mon ? (turned ? mon.width : mon.height) / mon.scale : 1080
    // the bar's side: the widest reserved one
    readonly property string side: {
        const m = Math.max(...res);
        return m > 0 ? ["left", "top", "right", "bottom"][res.indexOf(m)] : "";
    }
    readonly property string where: Prefs.panelWhere === "corner" || side === "" ? "corner" : side
    readonly property bool attached: Theme.caelestiaThere && Prefs.panelAttached && where === "left"
    readonly property real r: attached ? Theme.caeRounding : 0      // the concave corners
    readonly property real gap: attached ? 0 : Theme.px(8)
    readonly property real w: Theme.px(400)
    readonly property real maxH: sh - res[1] - res[3] - 2 * Theme.px(8) - 2 * r
    readonly property real bodyH: Math.min(panel.implicitHeight + Theme.px(32), maxH)
    readonly property real h: bodyH + 2 * r
    // the corner nearest the pointer
    readonly property bool nearTop: py < sh / 2
    readonly property bool nearLeft: px < sw / 2

    function clamp(v: real, lo: real, hi: real): real {
        return Math.max(lo, Math.min(hi, v));
    }

    screen: mon ? Quickshell.screens.find(s => s.name === mon.name) || null : null
    visible: mon !== null
    color: "transparent"
    exclusionMode: ExclusionMode.Ignore
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "hyprseat-panel"
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.OnDemand
    // attached: room for the overshoot of Caelestia's curve, past its width
    implicitWidth: attached ? w + Theme.px(48) : w
    implicitHeight: h

    anchors {
        left: where === "left" || (where !== "right" && (where !== "corner" || nearLeft))
        right: where === "right" || (where === "corner" && !nearLeft)
        top: where === "top" || (where !== "bottom" && (where !== "corner" || nearTop))
        bottom: where === "bottom" || (where === "corner" && !nearTop)
    }
    margins {
        // attached: one pixel over the bar, on its soft edge, so that no seam shows between them
        left: where === "left" ? res[0] + (attached ? -1 : gap) : where === "top" || where === "bottom" ? clamp(px - w / 2, res[0] + Theme.px(8), sw - res[2] - w - Theme.px(8)) : res[0] + Theme.px(8)
        right: res[2] + Theme.px(8)
        top: where === "top" ? res[1] + gap : where === "left" || where === "right" ? clamp(py - h / 2, res[1] + (attached ? 0 : Theme.px(8)), sh - res[3] - h - (attached ? 0 : Theme.px(8))) : res[1] + Theme.px(8)
        bottom: res[3] + Theme.px(8)
    }

    Process {
        running: true
        command: ["sh", "-c", "hyprctl -j cursorpos; echo '\n--'; hyprctl -j monitors"]
        stdout: StdioCollector {
            onStreamFinished: {
                try {
                    const parts = text.split("\n--");
                    const at = JSON.parse(parts[0]);
                    const mons = JSON.parse(parts[1]);
                    const m = mons.find(x => {
                        const t = x.transform % 2 === 1;
                        const lw = (t ? x.height : x.width) / x.scale, lh = (t ? x.width : x.height) / x.scale;
                        return at.x >= x.x && at.x < x.x + lw && at.y >= x.y && at.y < x.y + lh;
                    }) || mons.find(x => x.focused) || mons[0];
                    win.px = at.x - m.x;
                    win.py = at.y - m.y;
                    win.mon = m;
                } catch (e) {
                    console.warn("panel: where the pointer is:", e);
                    Nav.panelOpen = false;
                }
            }
        }
    }

    HyprlandFocusGrab {
        active: win.visible && Nav.panelOpen
        windows: [win]
        onCleared: Nav.panelOpen = false
    }

    // only the panel itself takes clicks, not the room its motion needs
    mask: Region {
        item: body
    }

    Item {
        id: frame

        // how far out it is: 1 put away, 0 out. Attached to Caelestia's bar it moves as
        // Caelestia's own panels do (its bar's popouts): the surface grows out of the bar, the
        // rows slide in with it, cut at its edge, on Caelestia's curve and time, the same way
        // back when it closes. Otherwise it comes from its side, a little smaller, and fades.
        // It starts once the window shows (before, it does not know its screen) and the window
        // stays until it is put away.
        property real out: 1
        readonly property bool across: win.where === "top" || win.where === "bottom"
        readonly property real sign: win.where === "left" || win.where === "top" ? -1 : 1
        // the surface's width now (attached: grown out of the bar, past its width as the curve
        // overshoots)
        readonly property real bw: win.attached ? Math.max(0, win.w * (1 - out)) : win.w

        anchors.fill: parent
        focus: true
        Keys.onEscapePressed: Nav.panelOpen = false
        opacity: win.attached ? 1 : Math.max(0, Math.min(1, 1 - out))
        scale: win.attached ? 1 : 1 - 0.06 * Math.max(0, out)
        transformOrigin: win.where === "left" ? Item.Left : win.where === "right" ? Item.Right : win.where === "bottom" ? Item.Bottom : Item.Top
        transform: Translate {
            x: win.attached || frame.across ? 0 : frame.sign * Theme.px(24) * frame.out
            y: !win.attached && frame.across ? frame.sign * Theme.px(24) * frame.out : 0
        }

        function go(to: real): void {
            if (Theme.still) {
                motion.stop();
                frame.out = to;
                if (to === 1)
                    Nav.panelAlive = false;
                return;
            }
            motion.to = to;
            motion.restart();
        }

        Connections {
            target: win

            function onVisibleChanged(): void {
                if (!win.visible)
                    return;
                frame.go(0);
                panel.play(win.attached);
            }
        }
        Connections {
            target: Nav

            function onPanelOpenChanged(): void {
                if (win.visible)
                    frame.go(Nav.panelOpen ? 0 : 1);
                else if (!Nav.panelOpen)
                    Nav.panelAlive = false;
            }
        }
        NumberAnimation {
            id: motion

            target: frame
            property: "out"
            duration: win.attached ? Theme.caeSpatial : to === 1 ? Theme.d2 : Theme.d3
            easing.type: Easing.BezierSpline
            easing.bezierCurve: win.attached ? [0.38, 1.21, 0.22, 1, 1, 1] : Theme.emph
            onFinished: {
                if (frame.out === 1 && !Nav.panelOpen)
                    Nav.panelAlive = false;
            }
        }

        // where it takes clicks
        Item {
            id: body

            width: frame.bw
            height: win.h
        }

        // attached: out of the bar, with its concave corners above and below
        Shape {
            anchors.fill: parent
            visible: win.attached && frame.bw > 0
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                id: outline

                readonly property real c: Math.min(Theme.caeRounding, win.bodyH / 2, frame.bw / 2)

                strokeWidth: -1
                fillColor: Theme.alpha(Theme.caeSurface, Theme.caeAlpha)
                startX: 0
                startY: 0

                PathArc {
                    x: win.r
                    y: win.r
                    radiusX: win.r
                    radiusY: win.r
                    direction: PathArc.Counterclockwise
                }
                PathLine {
                    x: Math.max(win.r, frame.bw - outline.c)
                    y: win.r
                }
                PathArc {
                    x: Math.max(win.r, frame.bw)
                    y: win.r + outline.c
                    radiusX: outline.c
                    radiusY: outline.c
                }
                PathLine {
                    x: Math.max(win.r, frame.bw)
                    y: win.r + win.bodyH - outline.c
                }
                PathArc {
                    x: Math.max(win.r, frame.bw - outline.c)
                    y: win.r + win.bodyH
                    radiusX: outline.c
                    radiusY: outline.c
                }
                PathLine {
                    x: win.r
                    y: win.r + win.bodyH
                }
                PathArc {
                    x: 0
                    y: win.h
                    radiusX: win.r
                    radiusY: win.r
                    direction: PathArc.Counterclockwise
                }
                PathLine {
                    x: 0
                    y: 0
                }
            }
        }

        // with another bar, or in a corner: on its own
        Rectangle {
            width: win.w
            height: win.h
            visible: !win.attached
            radius: Theme.px(28)
            color: Theme.alpha(Theme.bg, Theme.dark ? 0.88 : 0.92)
            border.width: 1
            border.color: Theme.alpha(Theme.olv, 0.6)
        }

        // the rows, cut at the surface's edge (attached: they slide in with it, as Caelestia's)
        Item {
            width: win.attached ? frame.bw : win.w
            height: win.h
            clip: win.attached

            Flickable {
                id: flick

                x: win.attached ? (-win.w - 5) * frame.out : 0
                y: win.r
                width: win.w
                height: win.bodyH
                contentWidth: width
                contentHeight: panel.implicitHeight + Theme.px(32)
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                interactive: contentHeight > height

                QuickPanel {
                    id: panel

                    x: Theme.px(16)
                    y: Theme.px(16)
                    width: flick.width - Theme.px(32)
                }
            }
        }
    }
}
