#!/usr/bin/env bash
# The panel's icon in the tray, on a session bus of its own and a headless weston, against
# fake_hyprseatd.py: it is there, its menu reads as it should, its menu's "Hide this icon" saves
# the setting and takes it away, the setting brings it back, and the language follows the
# settings. Nothing of the desktop's is touched (bus, settings, screens).
#   tests/gui/tray.sh           HYPRSEAT_APP: the app's binary (target/debug/hyprseat-app)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app=$(realpath "${HYPRSEAT_APP:-$here/../../target/debug/hyprseat-app}")
if [[ -z ${HYPRSEAT_TRAY_BUS:-} ]]; then
    # nothing on that bus may reach the desktop: no display of it, no portals
    exec env -u WAYLAND_DISPLAY -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE -u XDG_CURRENT_DESKTOP \
        HYPRSEAT_TRAY_BUS=1 GDK_DEBUG=no-portals ADW_DISABLE_PORTAL=1 dbus-run-session -- "$0" "$@"
fi
run=$(mktemp -d)
chmod 700 "$run"
pids=()
cleanup() { kill "${pids[@]}" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$run"; }
trap cleanup EXIT
export XDG_RUNTIME_DIR=$run XDG_STATE_HOME=$run/state HYPRSEAT_SETTINGS=$run/app.json
python3 "$here/fake_hyprseatd.py" "$run/api.sock" & pids+=($!)
weston --backend=headless --renderer=pixman --socket=wl-tray --idle-time=0 --shell=kiosk \
    >"$run/weston.log" 2>&1 & pids+=($!)
for _ in $(seq 50); do [[ -S $run/wl-tray && -S $run/api.sock ]] && break; sleep 0.1; done
env WAYLAND_DISPLAY=wl-tray GDK_BACKEND=wayland GTK_A11Y=none HYPRSEAT_SOCKET="$run/api.sock" \
    HYPRSEAT_HYPRCTL=/bin/false LANGUAGE=it "$app" --panel --background >"$run/app.log" 2>&1 & pids+=($!)

fail() { echo "FAIL: $*" >&2; grep -v "^$" "$run/app.log" | tail -5 >&2; exit 1; }
item() { gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.ListNames | grep -o "org.kde.StatusNotifierItem-[0-9]*-1" | head -1 || true; }
wait_for() { for _ in $(seq 50); do eval "$1" && return 0; sleep 0.1; done; fail "$2"; }
labels() { gdbus call --session --dest "$1" --object-path /MenuBar \
    --method com.canonical.dbusmenu.GetLayout 0 -- -1 '[]' | grep -o "'label': <'[^']*'>"; }

wait_for '[[ -n $(item) ]]' "the icon is there"
name=$(item)
title=$(gdbus call --session --dest "$name" --object-path /StatusNotifierItem \
    --method org.freedesktop.DBus.Properties.Get org.kde.StatusNotifierItem Title)
[[ $title == *Hyprseat* ]] || fail "its title: $title"
pixmaps=$(gdbus call --session --dest "$name" --object-path /StatusNotifierItem \
    --method org.freedesktop.DBus.Properties.Get org.kde.StatusNotifierItem IconPixmap)
[[ $pixmaps == *"22, 22"* ]] || fail "its icon has no 22 px pixmap"
menu=$(labels "$name")
for l in "Il tuo pannello" "Apri Hyprseat" "Impostazioni" "Nascondi questa icona"; do
    [[ $menu == *"$l"* ]] || fail "the menu has no $l: $menu"
done
echo "ok: the icon, its title, its pixmaps, its menu"

# the menu's last entry: no more icon, and the setting says so
gdbus call --session --dest "$name" --object-path /MenuBar --method com.canonical.dbusmenu.Event \
    5 clicked '<"">' 0 >/dev/null
wait_for '[[ -z $(item) ]]' "the icon to go"
grep -q '"tray": false' "$run/app.json" || fail "the setting was not saved"
echo "ok: Hide this icon"

# the setting brings it back; another language, the menu in it
python3 -c 'import json,sys; p=sys.argv[1]; s=json.load(open(p)); s["tray"]=True; s["language"]="en"; json.dump(s,open(p,"w"))' "$run/app.json"
wait_for '[[ -n $(item) ]] && labels "$(item)" | grep -q "Your panel"' "the icon back, in English"
echo "ok: back with the setting, in the language of the settings"
