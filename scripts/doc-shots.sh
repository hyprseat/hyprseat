#!/usr/bin/env bash
# The documentation's pictures of the interface, in the site's languages: run it when the interface
# changes, look at them all, commit them.
#   sudo tests/e2e/vkms.sh up && cargo build -p hyprseat-app -p hyprseat-overlay
#   scripts/doc-shots.sh [<out dir>]      # <language>/<name>.webp; default: site/src/assets/shots
# They show the stand-in household of tests/ui (invented people, apps and devices) in Hyprseat's own
# colours, at twice the size. The languages go side by side, each on a test card of its own.
set -euo pipefail
cd "$(dirname "$0")/.."
for tool in magick cwebp; do command -v "$tool" >/dev/null || { echo "$tool is missing" >&2; exit 1; }; done
out=$(realpath -m "${1:-site/src/assets/shots}")
bin=$(realpath -m "${HYPRSEAT_BIN:-target/debug}")
tmp=$(mktemp -d)
trap 'rm -r "$tmp"' EXIT
export HYPRSEAT_BRIDGE=$bin/hyprseat-app SHOT_SIZE=3200x2000 SHOT_SCALE=2 SHOT_PALETTE=hyprseat SHOT_ADMIN=elena

# take <language> <locale> <test card>: every picture in that language
take() {
    local lang=$1 dir=$tmp/$1 name radius
    mkdir -p "$dir" "$out/$lang"
    # the screens where they stood on the desk, for the room
    cat >"$dir/app.json" <<JSON
{"onboarded": true, "language": "$lang", "colours": "hyprseat",
 "room": {"DP-1": [0, 0, 2560, 1440], "eDP-1": [2560, 440, 1600, 1000], "HDMI-A-1": [-1920, 180, 1920, 1080],
          "DP-2": [4160, 0, 2560, 1440], "DP-3": [320, 1440, 1920, 1080], "DP-4": [6720, 360, 1920, 1080]}}
JSON
    export SHOT_LANG=$lang LANG=$2 SHOT_CARD=$3 SHOT_SETTINGS=$dir/app.json
    SHOT_APP_SIZE=1120x880 tests/ui/shot.sh "$dir" <<END
ipc window seats
wait 2
crop seats
ipc seat tv
wait 1
crop seat
ipc window layout:studio
wait 1
crop layout
ipc window devices
wait 1
crop devices
ipc dialog share '{"device": "3-4:0b0e:24b4"}'
wait 1
crop share
ipc back
ipc window drives
wait 1
crop drives
ipc window setups
wait 1
crop setups
ipc window seats
ipc window new-seat
wait 1
crop new-seat
ipc back
ipc close
ipc panel
wait 1.5
crop panel hyprseat-panel
ipc panel
wait 0.5
run $bin/hyprseat-overlay --splash start --title tv --user giulia --number 2 --colour '#feaaaa' --footer 'Samsung TV'
wait 1.5
shot starting
END
    SHOT_AS=giulia SHOT_SEAT=tv tests/ui/shot.sh "$dir" <<END
ipc panel
wait 1.5
crop at-a-seat hyprseat-panel
ipc panel
ipc launcher
wait 1.5
crop launcher 520,220 560x531
END
}

take en en_US.UTF-8 1 >"$tmp/en.log" 2>&1 & en=$!
take it it_IT.UTF-8 2 >"$tmp/it.log" 2>&1 & it=$!
wait "$en" || { cat "$tmp/en.log" >&2; exit 1; }
wait "$it" || { cat "$tmp/it.log" >&2; exit 1; }

# round corners, as on a desktop: a window's (with an outline, for a dark page), the panel's own
for f in "$tmp"/*/*.png; do
    name=$(basename "$f" .png) lang=$(basename "$(dirname "$f")")
    case $name in
    panel | at-a-seat | launcher) radius=56 outline=none ;;
    starting) radius=28 outline=none ;;
    *) radius=28 outline='#39404f' ;;
    esac
    (
        magick "$f" -alpha set \( +clone -alpha transparent -fill white -stroke none \
            -draw "roundrectangle 0,0 %[fx:w-1],%[fx:h-1] $radius,$radius" \) \
            -compose DstIn -composite -compose Over -fill none -stroke "$outline" -strokewidth 3 \
            -draw "roundrectangle 1,1 %[fx:w-2],%[fx:h-2] $radius,$radius" "$f.round.png"
        cwebp -quiet -q 90 -sharp_yuv "$f.round.png" -o "$out/$lang/$name.webp"
    ) &
done
wait
ls -l "$out"/*/*.webp
