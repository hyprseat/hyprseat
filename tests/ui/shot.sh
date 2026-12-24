#!/usr/bin/env bash
# Screenshots of the Quickshell interface (quickshell/hyprseat), in a Hyprland of its own on the
# VKMS test device (sudo tests/e2e/vkms.sh up), against the stand-in service
# (tests/ui/fake_service.py, the household of the mockup), on a D-Bus of its own, with a few invented
# apps (tests/ui/apps): nothing of this desktop is shown, read or touched. As yourself:
#   tests/ui/shot.sh <out dir> <<'END'
#   ipc window seats          # qs ipc call hyprseat window seats
#   wait 1                    # seconds
#   shot seats                # <out dir>/seats.png
#   crop seats                # the same, only the window (its border left out)
#   crop panel hyprseat-panel # only that layer (its namespace)
#   crop room 280,220 820x210 # only that rectangle, in the screen's logical pixels
#   caelestia                 # also run Caelestia's shell (its bar, for the attached panel)
#   hypr dispatch ...         # hyprctl in that Hyprland
#   keys -k Tab -k space      # wtype into that Hyprland (a virtual keyboard of its own)
#   down / up                 # the stand-in service stops answering, and comes back
#   run hyprseat-overlay ...  # a program in that Hyprland's session
#   hlog virtual|permission   # the lines of Hyprland's log that match
#   END
# or a program in that session instead of the commands, whose exit code is then this one's:
#   tests/ui/shot.sh <out dir> -- <program> ...                 (as tests/ui/test.sh does)
# SHOT_SIZE (1600x1000), SHOT_SCALE (1), SHOT_APP_SIZE (what the window asks for), SHOT_CARD (1; 2: the
# second test card, for two runs side by side), SHOT_PALETTE: caelestia (default: its scheme as on this computer),
# hyprseat (no source), light; SHOT_AS / SHOT_SEAT: the person and the seat the interface is
# for (the stand-in answers as them); SHOT_ADMIN: another name for the admin than yours;
# SHOT_LANG=en: the household's names in English; SHOT_SETTINGS: an app.json to use; HYPRLAND: the binary;
# SHOT_PIPEWIRE=1: a PipeWire of its own (tests/ui/pipewire.conf), for the panel's volume.
# SHOT_A11Y=1: the interface tells what is on the screen as it would a screen reader (tests/ui/atspi.py).
# SHOT_WINDOW=1: that Hyprland in a window of this desktop instead (no VKMS needed), to use the
# interface by hand: the commands first (`ipc window new-seat`), then it stays until the window
# closes. Its keyboard layout is this desktop's. As before, nothing of this desktop is touched.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out=$(realpath -m "${1:?out dir}")
mkdir -p "$out"
# this desktop's Wayland display, for SHOT_WINDOW (an absolute path: the runtime directory changes)
if [[ -n ${SHOT_WINDOW:-} && -z ${SHOT_PARENT:-} ]]; then
    [[ -n ${WAYLAND_DISPLAY:-} ]] || { echo "SHOT_WINDOW: run it in a Wayland session" >&2; exit 1; }
    export SHOT_PARENT=$([[ $WAYLAND_DISPLAY == /* ]] && echo "$WAYLAND_DISPLAY" || echo "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY")
    export SHOT_KB_LAYOUT=$(hyprctl -j getoption input:kb_layout 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["str"])' 2>/dev/null || echo us)
    export SHOT_KB_VARIANT=$(hyprctl -j getoption input:kb_variant 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin)["str"])' 2>/dev/null || true)
fi
# a runtime directory and a D-Bus of its own, the directory first: whatever starts from that bus
# lives in it too, and never on this desktop's sockets
if [[ -z ${SHOT_RUN:-} ]]; then
    # short: Hyprland's sockets live under it, and a socket path has 108 bytes at most
    SHOT_RUN=$(mktemp -d "/run/user/$(id -u)/hss.XXXX")
    exec env SHOT_RUN="$SHOT_RUN" XDG_RUNTIME_DIR="$SHOT_RUN" GSETTINGS_BACKEND=memory \
        dbus-run-session --config-file="$here/bus.conf" -- "$0" "$@"
fi
run=$SHOT_RUN
pids=()
cleanup() {
    for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
    # what those started can outlive them (Quickshell's children do): every process of this session
    local p name
    for p in $(grep -lzFx "SHOT_RUN=$run" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3); do
        name=$(cat "/proc/$p/comm" 2>/dev/null) || continue
        [[ $p == "$$" || $p == "$PPID" || $name == dbus-daemon ]] || kill "$p" 2>/dev/null || true
    done
    wait 2>/dev/null || true
    rm -rf "$run"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR=$run XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache
# the launcher's apps: invented ones, with this computer's icons and fonts, not the apps installed here
mkdir -p "$run/data"
for d in icons fonts pixmaps mime glib-2.0 themes; do [[ ! -e /usr/share/$d ]] || ln -s "/usr/share/$d" "$run/data/$d"; done
ln -s "$here/apps" "$run/data/applications"
export XDG_DATA_HOME=$run/home XDG_DATA_DIRS=$run/data
unset WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE DISPLAY
mkdir -p "$XDG_STATE_HOME" "$XDG_CACHE_HOME"

case ${SHOT_PALETTE:-caelestia} in
caelestia) mkdir -p "$XDG_STATE_HOME/caelestia" && cp "${SHOT_SCHEME:-$HOME/.local/state/caelestia/scheme.json}" "$XDG_STATE_HOME/caelestia/scheme.json" ;;
light) mkdir -p "$XDG_STATE_HOME/hyprseat" && python3 - "$XDG_STATE_HOME/hyprseat/matugen.json" <<'PY'
import json, sys
c = {"background": "f5fbf7", "surfaceContainerLow": "eff5f1", "surfaceContainer": "e9efeb", "surfaceContainerHigh": "e3eae5",
     "surfaceContainerHighest": "dde4df", "surfaceBright": "f5fbf7", "onSurface": "171d1a", "onSurfaceVariant": "3f4945",
     "outline": "6f7975", "outlineVariant": "bfc9c3", "primary": "006b5d", "onPrimary": "ffffff", "primaryContainer": "a3f2df",
     "onPrimaryContainer": "00201b", "secondary": "4a635d", "secondaryContainer": "cde8e0", "onSecondaryContainer": "06201b",
     "tertiary": "3f6377", "tertiaryContainer": "c3e8ff", "onTertiaryContainer": "001e2c", "error": "ba1a1a",
     "errorContainer": "ffdad6", "onErrorContainer": "410002"}
json.dump({"mode": "light", "colours": c}, open(sys.argv[1], "w"))
PY
;;
esac

socket=$run/api.sock
export HYPRSEAT_FIXTURES=$run/fix
fake() {
    HYPRSEAT_SHOT_AS=${SHOT_AS:-} HYPRSEAT_SHOT_ADMIN=${SHOT_ADMIN:-} HYPRSEAT_SHOT_LANG=${SHOT_LANG:-} \
        HYPRSEAT_SHOT_ASKED=$run/asked python3 "$here/fake_service.py" "$socket" "$HYPRSEAT_FIXTURES" >>"$run/fake.log" 2>&1 &
    fakepid=$!
    pids+=($!)
}
fake
# an iPhone's own words, through a usbmuxd of its own (the bridge asks it: `phones`)
export HYPRSEAT_USBMUXD=$run/usbmuxd HYPRSEAT_SYSFS=$run/sys
python3 "$here/fake_usbmuxd.py" "$HYPRSEAT_USBMUXD" "$HYPRSEAT_SYSFS" >>"$run/fake.log" 2>&1 &
pids+=($!)
# a seat stopped twenty minutes ago, as the bridge remembers them: the admin's (a seat user never
# saw leo's seat to remember it)
mkdir -p "$XDG_STATE_HOME/hyprseat"
if [[ -z ${SHOT_AS:-} || $SHOT_AS == "$USER" ]]; then
    cat >"$XDG_STATE_HOME/hyprseat/stopped.json" <<JSON
[{"seat": "lab", "user": "leo", "outputs": ["DP-4"], "devices": ["4-1:1a2c:4c5e", "4-2:093a:2510"], "state": "stopped",
  "pid": null, "number": 6, "colour": 6, "at": $(($(date +%s) - 1200)), "by_me": true}]
JSON
fi

size=${SHOT_SIZE:-1600x1000}
hyprland=${HYPRLAND:-/opt/hyprseat/bin/Hyprland}
# hyprctl for the programs here: the one that came with that Hyprland (where it is installed, or in
# its build), whether or not this computer has another
mkdir "$run/bin"
for ctl in "$(dirname "$hyprland")"/{hyprctl/,}hyprctl; do [[ ! -f $ctl ]] || ln -sf "$(realpath "$ctl")" "$run/bin/hyprctl"; done
export PATH=$run/bin:$PATH
if [[ -n ${SHOT_WINDOW:-} ]]; then
    cat >"$run/hl.lua" <<LUA
hl.config({ misc = { disable_hyprland_logo = true, disable_splash_rendering = true },
            input = { kb_layout = "${SHOT_KB_LAYOUT:-us}", kb_variant = "${SHOT_KB_VARIANT:-}" } })
hl.monitor({ output = "WAYLAND-1", mode = "$size", position = "0x0", scale = "1" })
LUA
    # Hyprland on this desktop's Wayland display: a window of it
    WAYLAND_DISPLAY=$SHOT_PARENT "$hyprland" --config "$run/hl.lua" >"$run/hyprland.log" 2>&1 &
    hlpid=$!
    pids+=($!)
else
    # the outputs of the second test card are numbered after the first's
    if [[ ${SHOT_CARD:-1} == 2 ]]; then outputs=(Virtual-5 Virtual-6); else outputs=(Virtual-1 Virtual-2); fi
    # Hyprseat's window: as large as it asks to be, or as SHOT_APP_SIZE says
    app=""
    [[ -z ${SHOT_APP_SIZE:-} ]] || app=", size = { ${SHOT_APP_SIZE%x*}, ${SHOT_APP_SIZE#*x} }"
    cat >"$run/hl.lua" <<LUA
hl.config({ misc = { disable_hyprland_logo = true, disable_splash_rendering = true }, animations = { enabled = false },
            cursor = { invisible = true } })
hl.monitor({ output = "${outputs[0]}", mode = "$size@60", position = "0x0", scale = "${SHOT_SCALE:-1}" })
hl.monitor({ output = "${outputs[1]}", disabled = true })
hl.window_rule({ match = { class = "^org.quickshell$", title = "^Hyprseat$" }, float = true, center = true$app })
LUA
    python3 "$here/supervise.py" "$hyprland" "$run/hl.lua" "$run/hyprland.log" >"$run/sup.log" 2>&1 & pids+=($!)
fi
for _ in $(seq 100); do
    sig=$(command ls "$run/hypr" 2>/dev/null | head -1 || true)
    [[ -n $sig && -S $run/hypr/$sig/.socket.sock && -S $run/wayland-1 ]] && break
    sleep 0.1
done
[[ -n ${sig:-} ]] || { cat "$run/sup.log" "$run/hyprland.log" 2>/dev/null | tail -20 >&2; exit 1; }
export HYPRLAND_INSTANCE_SIGNATURE=$sig WAYLAND_DISPLAY=wayland-1

export HYPRSEAT_SOCKET=$socket HYPRSEAT_BRIDGE=${HYPRSEAT_BRIDGE:-$root/target/debug/hyprseat-app}
export HYPRSEAT_SETTINGS=$run/app.json HYPRSEAT_AS=${SHOT_AS:-${SHOT_ADMIN:-}} HYPRSEAT_SEAT=${SHOT_SEAT:+seat-hyprseat-$SHOT_SEAT}
# past the first start, unless SHOT_SETTINGS says otherwise
if [[ -n ${SHOT_SETTINGS:-} ]]; then cp "$SHOT_SETTINGS" "$run/app.json"; else echo '{"onboarded": true}' >"$run/app.json"; fi
# a PipeWire of its own, with two outputs that go nowhere (the panel's volume)
if [[ -n ${SHOT_PIPEWIRE:-} ]]; then
    PIPEWIRE_CONFIG_DIR=$here PIPEWIRE_CONFIG_NAME=pipewire.conf pipewire >"$run/pipewire.log" 2>&1 & pids+=($!)
    for _ in $(seq 30); do [[ -S $run/pipewire-0 ]] && break; sleep 0.1; done
    sleep 0.3
    pw-metadata -n default 0 default.audio.sink '{ "name": "hdmi_tv" }' Spa:String:JSON >/dev/null
fi
config=$root/quickshell/hyprseat
# what the interface starts and would reach this desktop (its lock, its compositor, the browser,
# notifications, units): stand-ins that write down what they are asked (tests/ui/programs.py)
for p in hyprlock loginctl systemctl notify-send busctl xdg-open xdg-terminal-exec household-app household-hyprctl; do
    ln -s "$here/programs.py" "$run/bin/$p"
done
export HYPRSEAT_HYPRCTL=$run/bin/household-hyprctl
# what a screen reader would see of it, on the test's bus: tests/ui/atspi.py reads it
if [[ -n ${SHOT_A11Y:-} ]]; then
    export AT_SPI_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1
    /usr/lib/at-spi2-registryd >"$run/registry.log" 2>&1 & pids+=($!)
    sleep 0.3
fi
qs -p "$config" >"$run/qs.log" 2>&1 & pids+=($!)
# until it can be asked something: longer on a computer that has just started
for _ in $(seq 150); do
    if qs -p "$config" ipc show 2>/dev/null | grep -q hyprseat; then break; fi
    sleep 0.2
done
sleep 1
if [[ ${2:-} == -- ]]; then
    export SHOT_OUT=$out SHOT_CONFIG=$config
    status=0
    "${@:3}" || status=$?
    (( status == 0 )) || cp "$run/qs.log" "$out/qs.log"
    exit "$status"
fi

while read -r cmd rest; do
    case $cmd in
    '' | '#'*) ;;
    # its words as a shell would split them: `ipc dialog share '{"device": "3-5:1058:25a2"}'`
    ipc) eval "set -- $rest" && qs -p "$config" ipc call hyprseat "$@" 2>&1 | tee -a "$run/ipc.log" || echo "ipc $rest failed" >&2 ;;
    wait) sleep "$rest" ;;
    shot) grim "$out/$rest.png" && echo "$out/$rest.png" ;;
    crop)
        read -r name rect <<<"$rest"
        if [[ -z $rect ]]; then
            rect=$(hyprctl -j clients | python3 -c 'import json, sys
c = json.load(sys.stdin)[0]; print("%d,%d %dx%d" % (*c["at"], *c["size"]))')
        elif [[ $rect != *,* ]]; then
            rect=$(hyprctl -j layers | python3 -c 'import json, sys
for screen in json.load(sys.stdin).values():
    for layer in sum(screen["levels"].values(), []):
        if layer["namespace"] == sys.argv[1]:
            print("%(x)d,%(y)d %(w)dx%(h)d" % layer)' "$rect")
        fi
        grim -g "$rect" "$out/$name.png" && echo "$out/$name.png"
        ;;
    hypr) hyprctl $rest ;;
    keys) wtype -s 300 -d 30 $rest -s 300 ;;
    caelestia)
        qs -c caelestia >"$run/caelestia.log" 2>&1 &
        pids+=($!)
        sleep 3
        ;;
    # a program in that Hyprland's session, in the background
    run)
        bash -c "$rest" &
        pids+=($!)
        ;;
    # the service stops answering, and comes back
    down) kill "$fakepid" && rm -f "$socket" ;;
    up) fake && sleep 1 ;;
    log) cat "$run/qs.log" "$run/ipc.log" 2>/dev/null ;;
    hlog) grep -iE "${rest:-.}" "$run/hyprland.log" ;;
    *) echo "unknown: $cmd" >&2 ;;
    esac
done
# by hand: until the window closes
if [[ -n ${SHOT_WINDOW:-} ]]; then
    echo "in its window: close it to end"
    wait "$hlpid" || true
fi
grep -iE "warn|error|fail" "$run/qs.log" | head -40 >&2 || true
