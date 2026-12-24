#!/usr/bin/env bash
# End-to-end tests.
#   scripts/e2e.sh [test_lease]   display: needs `sudo tests/e2e/vkms.sh up` once, runs unprivileged
#                                  (with sudo, as the user who called it)
#   sudo scripts/e2e.sh test_input   input isolation: needs `sudo tests/e2e/usbgadget.sh up`, runs as
#                                    root (isolating is what needs it); build first, as yourself
#   sudo scripts/e2e.sh test_daemon  the daemon end to end: both of the above, the test account mslab14,
#                                    and `cargo build`; n seats at once with the test accounts mslab15 (and mslab16)
# HYPRSEAT_E2E_KEEP=1 keeps every log; failing tests always keep theirs. test_lease and the rest are
# two runs: each ends with how many tests passed, failed and were skipped, and one that skipped them
# all fails. tests/e2e/vm/run.sh runs them in a VM that has all they need.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
[[ $EUID -eq 0 ]] || make -s -C "$ROOT/agent" # never leave root-owned build files
cd "$ROOT/tests/e2e"
# an installed hyprseatd would take the test sticks and devices for the desktop: it pauses while
# the tests run (never with a seat up: the tests stop compositors of the test accounts)
if [[ $EUID -eq 0 ]] && systemctl is-active -q hyprseatd.service 2>/dev/null; then
    seats=$(/opt/hyprseat/bin/hyprseat status 2>/dev/null || true)
    if [[ -n $seats && $seats != "no secondary seats" ]]; then
        echo "hyprseatd.service runs seats: stop them before the tests" >&2
        exit 1
    fi
    systemctl stop hyprseatd.service
    trap 'systemctl start hyprseatd.service' EXIT
fi
# a run that was killed may have left a test screen on, or off
if [[ $EUID -eq 0 && -d /sys/kernel/config/vkms/hyprseat-test ]]; then ./vkms.sh up >/dev/null; fi
# the display tests run as whoever called sudo: Hyprland does not run as root
lease=() rest=()
for t in "${@:-test_lease}"; do
    if [[ $t == test_lease* ]]; then lease+=("$t"); else rest+=("$t"); fi
done
status=0
if (( ${#lease[@]} )); then
    if [[ $EUID -ne 0 ]]; then
        python3 run.py "${lease[@]}" || status=1
    elif [[ -n ${SUDO_USER:-} && $SUDO_USER != root ]]; then
        sudo -u "$SUDO_USER" -H --preserve-env=HYPRSEAT_E2E_KEEP,HYPRSEAT_HYPRLAND,HYPRSEAT_HYPRCTL,HYPRSEAT_AGENT \
            python3 run.py "${lease[@]}" || status=1
    else
        echo "test_lease runs as a user, not root: run it without sudo" >&2
        status=1
    fi
fi
if (( ${#rest[@]} )); then
    python3 run.py "${rest[@]}" || status=1
fi
exit $status
