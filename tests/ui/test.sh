#!/usr/bin/env bash
# The interface used with a mouse and a keyboard, as a person does (person.py). Each test_*.py runs in
# a session of its own (shot.sh), against the stand-in service, two at a time, one on each test card.
# As yourself:
#   sudo tests/e2e/vkms.sh up && cargo build -p hyprseat-app
#   tests/ui/test.sh [test_seats | test_seats.Seats.test_... ...]
# Each file ends with how many tests passed, failed and were skipped (../e2e/run.py); one that hangs
# fails after a minute and a half. A test that fails leaves a picture and what was on the screen in
# HYPRSEAT_UI_OUT (default: a new directory, named at the end).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(realpath -m "${HYPRSEAT_UI_OUT:-$(mktemp -d)}")
export PYTHONPATH=$here PYTHONDONTWRITEBYTECODE=1 HYPRSEAT_TEST_TIME=90
export SHOT_A11Y=1 SHOT_ADMIN=elena SHOT_LANG=en LANG=en_US.UTF-8 SHOT_PALETTE=hyprseat

(( $# )) || { cd "$here"; set -- test_*.py; cd "$OLDPWD"; }
declare -A tests
for t in "$@"; do
    t=${t%.py}
    [[ -e $here/${t%%.*}.py ]] || { echo "no $here/${t%%.*}.py" >&2; exit 2; }
    tests[${t%%.*}]+=" $t"
done

# session <card> <file>: its tests, in a session of who they are for, on the screen they are about
session() {
    local with=() tests_of_it
    case $2 in
        test_at_a_seat) with=(SHOT_AS=giulia SHOT_SEAT=tv) ;;
        test_small_screen) with=(SHOT_SIZE=1024x768 HYPRSEAT_SHOT_SEATS=16) ;;
    esac
    read -ra tests_of_it <<<"${tests[$2]}"
    mkdir -p "$out/$2"
    env SHOT_CARD="$1" "${with[@]}" "$here/shot.sh" "$out/$2" -- \
        python3 "$here/../e2e/run.py" "${tests_of_it[@]}" >"$out/$2/log" 2>&1 && echo ok >"$out/$2/result" || echo failed >"$out/$2/result"
}
# the next file goes to whichever card is free: to the one that makes its directory in $taken
names=("${!tests[@]}")
taken=$(mktemp -d)
worker() {
    local name
    for name in "${names[@]}"; do
        if mkdir "$taken/$name" 2>/dev/null; then session "$1" "$name"; fi
    done
}
# interrupted: no other file starts, and this ends once the cards are free
stop() {
    local name
    for name in "${names[@]}"; do mkdir "$taken/$name" 2>/dev/null || true; done
    echo "interrupted: the tests that are running end first" >&2
    wait
    rm -r "$taken"
    exit 130
}
trap stop INT TERM
worker 1 & worker 2 & wait
trap - INT TERM
rm -r "$taken"

status=0
for name in "${names[@]}"; do
    cat "$out/$name/log"
    [[ $(<"$out/$name/result") == ok ]] || status=1
done
(( status == 0 )) || echo "pictures of what failed: $out" >&2
exit "$status"
