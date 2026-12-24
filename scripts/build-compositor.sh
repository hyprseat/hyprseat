#!/usr/bin/env bash
# Builds the compositor Hyprseat needs: Aquamarine and Hyprland at the upstream release the patch
# series is for, with patches/aquamarine and patches/hyprland applied, for /opt/hyprseat (next to
# the system's own Hyprland, which stays as it is). As yourself, no root:
#
#   scripts/build-compositor.sh <stage>     then: sudo scripts/dev-install.sh install <stage>
#
# <stage> gets opt/hyprseat/{bin,lib,include,share}. Needs what a Hyprland build does (Arch: the
# hyprland package's build dependencies, i.e. cmake, ninja, hyprutils, hyprlang, hyprcursor,
# hyprgraphics, hyprwayland-scanner, hyprwire, at the versions of Hyprland 0.57) and network for
# the sources. $HYPRSEAT_BUILD_DIR keeps the sources for the next time, which gets them again when the
# release or the patches have changed; both are compiled again each time (without it: a temporary
# directory, removed at the end). $HYPRSEAT_BUILD_JOBS caps the parallel jobs
# (one for each processor otherwise).
set -euo pipefail

AQUAMARINE_TAG=${AQUAMARINE_TAG:-v0.16.0}
HYPRLAND_TAG=${HYPRLAND_TAG:-v0.57.2}
PREFIX=/opt/hyprseat

stage=$(realpath -m "${1:?usage: build-compositor.sh <stage>}")
here=$(cd "$(dirname "$0")/.." && pwd)
[[ $EUID -ne 0 ]] || { echo "build as yourself, not root" >&2; exit 1; }
[[ ! -e $stage$PREFIX ]] || { echo "$stage$PREFIX exists: give an empty stage" >&2; exit 1; }
work=${HYPRSEAT_BUILD_DIR:-}
if [[ -z $work ]]; then
    work=$(mktemp -d)
    trap 'rm -rf --one-file-system "$work"' EXIT
fi
mkdir -p "$work"
jobs=${HYPRSEAT_BUILD_JOBS:-$(nproc)}

fetch() { # <name> <url> <tag> <patch dir>
    local src=$work/$1 made_of
    # noted in the tree: a kept one is built again only while it is this release with these patches
    made_of="$3 $(cat "$here/patches/$4"/*.patch | sha256sum)"
    if [[ $(cat "$src/.git/hyprseat" 2>/dev/null) != "$made_of" ]]; then
        if [[ -e $src && ! -e $src/.git/hyprseat ]]; then
            echo "$src does not say which patches it has (an older Hyprseat's script made it, or it is yours): move it away and run this again" >&2
            exit 1
        fi
        # under its name only once every patch is on
        rm -rf --one-file-system "$src.new"
        git clone --quiet --depth 1 --branch "$3" --recurse-submodules --shallow-submodules "$2" "$src.new"
        git -C "$src.new" -c user.name=hyprseat -c user.email=hyprseat@localhost am --quiet "$here/patches/$4"/*.patch
        echo "$made_of" >"$src.new/.git/hyprseat"
        rm -rf --one-file-system "$src"
        mv "$src.new" "$src"
    fi
    echo "$1: $3 + $(ls "$here/patches/$4"/*.patch | wc -l) patches ($(git -C "$src" rev-parse --short HEAD))"
    # what `hyprseat doctor` says it runs: name, release, patches, commit
    printf '%s %s %s %s\n' "$1" "${3#v}" "$(ls "$here/patches/$4"/*.patch | wc -l)" \
        "$(git -C "$src" rev-parse --short HEAD)" >>"$work/versions"
}

rm -f "$work/versions"

fetch aquamarine https://github.com/hyprwm/aquamarine.git "$AQUAMARINE_TAG" aquamarine
fetch Hyprland https://github.com/hyprwm/Hyprland.git "$HYPRLAND_TAG" hyprland

# An old build would go on with the Aquamarine of the stage it was for, and with the system's
# libraries as they were: CMake keeps where it found them, and Ninja takes one that an update has
# replaced for an older file, since it has its package's date. (cmake --fresh leaves hyprctl's.)
rm -rf --one-file-system "$work/aquamarine/build" "$work/Hyprland/build"

cmake -S "$work/aquamarine" -B "$work/aquamarine/build" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=$PREFIX -DCMAKE_INSTALL_LIBDIR=lib >/dev/null
cmake --build "$work/aquamarine/build" -j "$jobs"
DESTDIR=$stage cmake --install "$work/aquamarine/build" >/dev/null

# Hyprland builds against the staged Aquamarine and finds it in /opt/hyprseat/lib when it runs
mkdir -p "$work/pkgconfig"
# (every path in it: the include directory is written out, not relative to prefix)
sed "s|$PREFIX|$stage$PREFIX|g" "$stage$PREFIX/lib/pkgconfig/aquamarine.pc" >"$work/pkgconfig/aquamarine.pc"
PKG_CONFIG_PATH=$work/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH} \
    cmake -S "$work/Hyprland" -B "$work/Hyprland/build" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=$PREFIX -DCMAKE_INSTALL_LIBDIR=lib \
    -DCMAKE_INSTALL_RPATH=$PREFIX/lib -DBUILD_TESTING=OFF >/dev/null
cmake --build "$work/Hyprland/build" -j "$jobs"
DESTDIR=$stage cmake --install "$work/Hyprland/build" >/dev/null

install -Dm644 "$work/versions" "$stage$PREFIX/share/hyprseat/versions"

# nothing of the build's paths in what runs
if grep -E 'R(UN)?PATH' <<<"$(readelf -d "$stage$PREFIX/bin/Hyprland")" | grep -v "\[$PREFIX/lib\]" >/dev/null; then
    echo "Hyprland's runpath is not $PREFIX/lib only:" >&2
    readelf -d "$stage$PREFIX/bin/Hyprland" | grep -E 'R(UN)?PATH' >&2
    exit 1
fi
echo "staged in $stage$PREFIX: sudo scripts/dev-install.sh install $stage"
