#!/usr/bin/env bash
# The interface used with a mouse and a keyboard, as a person does: test_interface.py in sessions of
# its own (shot.sh), against the stand-in service. The admin's tests and those of somebody at a seat
# run side by side, one on each test card. As yourself:
#   sudo tests/e2e/vkms.sh up && cargo build -p hyprseat-app
#   tests/ui/test.sh [Admin | Admin.test_... | SeatUser ...]
# A test that fails leaves a picture and what was on the screen in HYPRSEAT_UI_OUT (default: a new
# directory, named at the end).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${HYPRSEAT_UI_OUT:-$(mktemp -d)}
export PYTHONDONTWRITEBYTECODE=1 SHOT_A11Y=1 SHOT_ADMIN=elena SHOT_LANG=en LANG=en_US.UTF-8 SHOT_PALETTE=hyprseat

(( $# )) || set -- Admin SeatUser
admin=() seat=()
for t in "$@"; do
    if [[ $t == SeatUser* ]]; then seat+=("$t"); else admin+=("$t"); fi
done
declare -A runs
if (( ${#admin[@]} )); then
    mkdir -p "$out/admin"
    SHOT_CARD=1 "$here/shot.sh" "$out/admin" -- python3 "$here/test_interface.py" "${admin[@]}" >"$out/admin/log" 2>&1 &
    runs[admin]=$!
fi
if (( ${#seat[@]} )); then
    mkdir -p "$out/seat"
    SHOT_CARD=2 SHOT_AS=giulia SHOT_SEAT=tv "$here/shot.sh" "$out/seat" -- \
        python3 "$here/test_interface.py" "${seat[@]}" >"$out/seat/log" 2>&1 &
    runs[seat]=$!
fi
status=0
for name in "${!runs[@]}"; do
    wait "${runs[$name]}" || status=1
    cat "$out/$name/log"
done
(( status == 0 )) || echo "pictures of what failed: $out" >&2
exit "$status"
