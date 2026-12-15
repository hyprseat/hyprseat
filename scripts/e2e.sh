#!/usr/bin/env bash
# End-to-end tests.
#   scripts/e2e.sh [test_lease]   display: needs `sudo tests/e2e/vkms.sh up` once, runs unprivileged
#   sudo scripts/e2e.sh test_input   input isolation: needs `sudo tests/e2e/usbgadget.sh up`, runs as
#                                    root (isolating is what needs it); build first, as yourself
#   sudo scripts/e2e.sh test_daemon  the daemon end to end: both of the above, the test account mslab14,
#                                    and `cargo build`; n seats at once with the test accounts mslab15 (and mslab16)
# HYPRSEAT_E2E_KEEP=1 keeps every log; failing tests always keep theirs.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
[[ $EUID -eq 0 ]] || make -s -C "$ROOT/agent" # never leave root-owned build files
cd "$ROOT/tests/e2e"
exec python3 -m unittest -v "${@:-test_lease}"
