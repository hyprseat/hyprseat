#!/usr/bin/env bash
# Whether Hyprland or Aquamarine has a release newer than the one Hyprseat's patches are for, and
# whether the patches still apply and build on it. Used by .github/workflows/upstream.yml; runs
# anywhere (as yourself: the build refuses root).
#
#   scripts/upstream-check.sh            prints "<name> <pinned> <latest>" for each; exit 0
#   scripts/upstream-check.sh build      builds the compositor on the latest releases (or the
#                                        pinned ones if none is newer): exit 1 if a patch does not
#                                        apply or the build fails; the log says which
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
pinned() { sed -n "s/^$1=\${$1:-\(v[^}]*\)}$/\1/p" "$here/scripts/build-compositor.sh"; }
latest() {
    git ls-remote --tags --refs "$1" 'v*' | sed 's|.*refs/tags/||' | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' |
        sort -V | tail -1
}

aq_pin=$(pinned AQUAMARINE_TAG)
hl_pin=$(pinned HYPRLAND_TAG)
aq_new=$(latest https://github.com/hyprwm/aquamarine.git)
hl_new=$(latest https://github.com/hyprwm/Hyprland.git)
echo "aquamarine $aq_pin $aq_new"
echo "Hyprland $hl_pin $hl_new"

[[ ${1:-} == build ]] || exit 0
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
echo "building aquamarine $aq_new and Hyprland $hl_new with patches/"
AQUAMARINE_TAG=$aq_new HYPRLAND_TAG=$hl_new HYPRSEAT_BUILD_DIR=$work/src \
    "$here/scripts/build-compositor.sh" "$work/stage"
# the staged Hyprland, with its staged library (it looks in /opt/hyprseat/lib once installed)
LD_LIBRARY_PATH=$work/stage/opt/hyprseat/lib "$work/stage/opt/hyprseat/bin/Hyprland" --version | head -3
