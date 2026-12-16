#!/usr/bin/env bash
# Screenshots of the Quickshell interface (quickshell/hyprseat), in a Hyprland of its own on the
# VKMS test device (sudo tests/e2e/vkms.sh up), against the stand-in service
# (tests/ui/fake_service.py, the household of the mockup), on a D-Bus of its own: nothing of this desktop is shown, read or
# touched. As yourself:
#   tests/ui/shot.sh <out dir> <<'END'
#   ipc window seats          # qs ipc call hyprseat window seats
#   wait 1                    # seconds
#   shot seats                # <out dir>/seats.png
#   caelestia                 # also run Caelestia's shell (its bar, for the attached panel)
#   hypr dispatch ...         # hyprctl in that Hyprland
#   keys -k Tab -k space      # wtype into that Hyprland (a virtual keyboard of its own)
#   down / up                 # the stand-in service stops answering, and comes back
#   run hyprseat-overlay ...  # a program in that Hyprland's session
#   hlog virtual|permission   # the lines of Hyprland's log that match
#   END
# SHOT_SIZE (1600x1000), SHOT_PALETTE: caelestia (default: its scheme as on this computer),
# hyprseat (no source), light; SHOT_AS / SHOT_SEAT: the person and the seat the interface is
# for (the stand-in answers as them); SHOT_SETTINGS: an app.json to use; HYPRLAND: the binary;
# SHOT_PIPEWIRE=1: a PipeWire of its own (tests/ui/pipewire.conf), for the panel's volume.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out=$(realpath "${1:?out dir}")
mkdir -p "$out"
[[ ${SHOT_IN_BUS:-} == 1 ]] || exec env SHOT_IN_BUS=1 dbus-run-session -- "$0" "$@"

# short: Hyprland's sockets live under it, and a socket path has 108 bytes at most
run=$(mktemp -d "/run/user/$(id -u)/hss.XXXX")
chmod 700 "$run"
pids=()
cleanup() {
    for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done
    wait 2>/dev/null || true
    rm -rf "$run"
}
trap cleanup EXIT
export XDG_RUNTIME_DIR=$run XDG_STATE_HOME=$run/state XDG_CACHE_HOME=$run/cache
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
    HYPRSEAT_SHOT_AS=${SHOT_AS:-} python3 "$here/fake_service.py" "$socket" "$HYPRSEAT_FIXTURES" >>"$run/fake.log" 2>&1 &
    fakepid=$!
    pids+=($!)
}
fake
# an iPhone's own words, through a usbmuxd of its own (the bridge asks it: `phones`)
export HYPRSEAT_USBMUXD=$run/usbmuxd HYPRSEAT_SYSFS=$run/sys
python3 "$here/fake_usbmuxd.py" "$HYPRSEAT_USBMUXD" "$HYPRSEAT_SYSFS" >>"$run/fake.log" 2>&1 &
pids+=($!)
# a seat stopped twenty minutes ago, as the bridge remembers them
mkdir -p "$XDG_STATE_HOME/hyprseat"
cat >"$XDG_STATE_HOME/hyprseat/stopped.json" <<JSON
[{"seat": "lab", "user": "leo", "outputs": ["DP-4"], "devices": ["4-1:1a2c:4c5e", "4-2:093a:2510"], "state": "stopped",
  "pid": null, "number": 6, "colour": 6, "at": $(($(date +%s) - 1200)), "by_me": true}]
JSON

size=${SHOT_SIZE:-1600x1000}
cat >"$run/hl.lua" <<LUA
hl.config({ misc = { disable_hyprland_logo = true, disable_splash_rendering = true }, animations = { enabled = false } })
hl.monitor({ output = "Virtual-1", mode = "$size@60", position = "0x0", scale = "1" })
hl.monitor({ output = "Virtual-2", disabled = true })
LUA
python3 "$here/supervise.py" "${HYPRLAND:-/opt/hyprseat/bin/Hyprland}" "$run/hl.lua" "$run/hyprland.log" >"$run/sup.log" 2>&1 & pids+=($!)
for _ in $(seq 100); do
    sig=$(command ls "$run/hypr" 2>/dev/null | head -1 || true)
    [[ -n $sig && -S $run/hypr/$sig/.socket.sock && -S $run/wayland-1 ]] && break
    sleep 0.1
done
[[ -n ${sig:-} ]] || { cat "$run/sup.log" >&2; exit 1; }
export HYPRLAND_INSTANCE_SIGNATURE=$sig WAYLAND_DISPLAY=wayland-1

export HYPRSEAT_SOCKET=$socket HYPRSEAT_BRIDGE=${HYPRSEAT_BRIDGE:-$root/target/debug/hyprseat-app}
export HYPRSEAT_SETTINGS=$run/app.json HYPRSEAT_AS=${SHOT_AS:-} HYPRSEAT_SEAT=${SHOT_SEAT:+seat-hyprseat-$SHOT_SEAT}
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
qs -p "$config" >"$run/qs.log" 2>&1 & pids+=($!)
sleep 2

while read -r cmd rest; do
    case $cmd in
    '' | '#'*) ;;
    # its words as a shell would split them: `ipc dialog share '{"device": "3-5:1058:25a2"}'`
    ipc) eval "set -- $rest" && qs -p "$config" ipc call hyprseat "$@" 2>&1 | tee -a "$run/ipc.log" || echo "ipc $rest failed" >&2 ;;
    wait) sleep "$rest" ;;
    shot) grim "$out/$rest.png" && echo "$out/$rest.png" ;;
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
grep -iE "warn|error|fail" "$run/qs.log" | head -40 >&2 || true
