#!/usr/bin/env bash
# The interface's icon in the tray, as the bridge keeps it, on a session bus of its own and with
# no screen: asked for, it is there with its title, pixmaps and menu (in the language asked);
# its clicks come out as events (left: the panel, by where it was clicked; right: the window; the
# menu's Settings); asked off, it goes. Nothing of the desktop's is touched.
#   tests/ui/tray.sh            HYPRSEAT_APP: the app's binary (target/debug/hyprseat-app)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app=$(realpath "${HYPRSEAT_APP:-$here/../../target/debug/hyprseat-app}")
if [[ -z ${HYPRSEAT_TRAY_BUS:-} ]]; then
    exec env -u WAYLAND_DISPLAY -u DISPLAY -u HYPRLAND_INSTANCE_SIGNATURE HYPRSEAT_TRAY_BUS=1 \
        dbus-run-session --config-file="$here/bus.conf" -- "$0" "$@"
fi
run=$(mktemp -d)
cleanup() { [[ -n ${KEEP:-} ]] && cp "$run/out" "$KEEP";  exec 3>&- || true; kill "${pid:-}" 2>/dev/null || true; wait 2>/dev/null || true; rm -rf "$run"; }
trap cleanup EXIT
mkfifo "$run/in"
# no service: the bridge says so, and the icon does not need it
HYPRSEAT_SOCKET=$run/none.sock XDG_STATE_HOME=$run/state "$app" --bridge --lang it \
    <"$run/in" >"$run/out" 2>"$run/err" &
pid=$!
exec 3>"$run/in"

fail() { echo "FAIL: $*" >&2; tail -3 "$run/err" >&2; exit 1; }
item() { gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.ListNames | grep -o "org.kde.StatusNotifierItem-[0-9]*-1" | head -1 || true; }
wait_for() { for _ in $(seq 50); do eval "$1" && return 0; sleep 0.1; done; fail "$2"; }
prop() { gdbus call --session --dest "$name" --object-path /StatusNotifierItem \
    --method org.freedesktop.DBus.Properties.Get org.kde.StatusNotifierItem "$1"; }
said() { grep -q "$1" "$run/out"; }

echo '{"id": 1, "op": "tray", "on": true}' >&3
wait_for 'said "\"id\":1,\"ok\":true"' "the bridge to answer the icon's request"
wait_for '[[ -n $(item) ]]' "the icon is there"
name=$(item)
[[ $(prop Title) == *Hyprseat* ]] || fail "its title: $(prop Title)"
[[ $(prop IconPixmap) == *"22, 22"* ]] || fail "its icon has no 22 px pixmap"
[[ $(prop Menu) == *"/MenuBar"* ]] || fail "no menu without Caelestia: $(prop Menu)"
menu=$(gdbus call --session --dest "$name" --object-path /MenuBar \
    --method com.canonical.dbusmenu.GetLayout -- 0 -1 '[]')
for l in "Il tuo pannello" "Apri Hyprseat" "Impostazioni"; do
    [[ $menu == *"$l"* ]] || fail "the menu has no $l: $menu"
done
echo "ok: the icon, its title, its pixmaps, its menu in Italian"

gdbus call --session --dest "$name" --object-path /StatusNotifierItem \
    --method org.kde.StatusNotifierItem.Activate -- 640 12 >/dev/null
wait_for 'said "{\"do\":\"panel\",\"x\":640,\"y\":12},\"event\":\"tray\""' "the panel asked, by the icon"
gdbus call --session --dest "$name" --object-path /StatusNotifierItem \
    --method org.kde.StatusNotifierItem.SecondaryActivate -- 0 0 >/dev/null
wait_for 'said "\"do\":\"window\""' "the window asked"
gdbus call --session --dest "$name" --object-path /MenuBar --method com.canonical.dbusmenu.Event \
    -- 4 clicked '<"">' 0 >/dev/null
wait_for 'said "\"do\":\"settings\""' "the settings asked, from the menu"
echo "ok: left click the panel, right click the window, the menu's Settings"

echo '{"id": 2, "op": "tray", "on": false}' >&3
wait_for '[[ -z $(item) ]]' "the icon to go"
echo '{"id": 3, "op": "tray", "on": true}' >&3
wait_for '[[ -n $(item) ]]' "the icon back"
echo "ok: off, and on again"
