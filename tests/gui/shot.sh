#!/usr/bin/env bash
# Screenshots of the app against fake_hyprseatd.py, in a headless weston: nothing real is shown or
# touched. As yourself:
#   tests/gui/shot.sh <out dir> [<app args>...]     e.g. --page devices, --new-seat
# HYPRSEAT_APP is the app's binary (target/debug/hyprseat-app); SHOT_DARK=1 for the dark style;
# HYPRSEAT_SOCKET a running daemon to show instead of the stand-in; HYPRSEAT_SHOT_AS=giulia (with a
# debug build) shows it as that user of the stand-in, e.g. with --panel; SHOT_SETTINGS the app's
# settings (app.json) to show it with.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(realpath "${1:?out dir}"); shift
app=$(realpath "${HYPRSEAT_APP:-$here/../../target/debug/hyprseat-app}")
mkdir -p "$out"
run=$(mktemp -d)
chmod 700 "$run"
pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$run"; }
trap cleanup EXIT
export XDG_RUNTIME_DIR=$run
# the app keeps a little state (seats stopped lately): the stand-in's, not yours; SHOT_STATE to give one
export XDG_STATE_HOME=${SHOT_STATE:-$run/state}
# and its settings: the stand-in's (SHOT_SETTINGS to give some), never yours
export HYPRSEAT_SETTINGS=${SHOT_SETTINGS:-$run/app.json}
# HYPRSEAT_SOCKET: a real daemon's socket instead of the stand-in
socket=${HYPRSEAT_SOCKET:-$run/api.sock}
[[ -n ${HYPRSEAT_SOCKET:-} ]] || { python3 "$here/fake_hyprseatd.py" "$socket" & pids+=($!); }
weston --backend=headless --renderer=pixman --width="${SHOT_WIDTH:-1280}" --height="${SHOT_HEIGHT:-820}" \
    --socket=wl-shot --idle-time=0 --debug --shell=kiosk >"$run/weston.log" 2>&1 & pids+=($!)
for _ in $(seq 50); do [[ -S $run/wl-shot && -S $socket ]] && break; sleep 0.1; done
style=()
[[ ${SHOT_DARK:-} == 1 ]] && style=(ADW_DEBUG_COLOR_SCHEME=prefer-dark)
# no session bus: an app already open on the desktop would be asked instead (one instance); no
# hyprctl: the stand-in's screens are not this desktop's
env WAYLAND_DISPLAY=wl-shot GDK_BACKEND=wayland HYPRSEAT_SOCKET="$socket" GTK_A11Y=none DBUS_SESSION_BUS_ADDRESS=disabled: HYPRSEAT_HYPRCTL=/bin/false "${style[@]}" \
    "$app" "$@" >"$run/app.log" 2>&1 & pids+=($!)
sleep "${SHOT_WAIT:-3}"
(cd "$out" && WAYLAND_DISPLAY=wl-shot weston-screenshooter >/dev/null 2>&1)
ls -t "$out"/*.png | head -1
grep -v "^$" "$run/app.log" | head -20 >&2 || true
