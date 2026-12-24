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
# the sources. $HYPRSEAT_BUILD_DIR keeps the sources and builds (a temporary directory otherwise).
# $HYPRSEAT_BUILD_JOBS caps the parallel jobs (one for each processor otherwise).
set -euo pipefail

AQUAMARINE_TAG=${AQUAMARINE_TAG:-v0.16.0}
HYPRLAND_TAG=${HYPRLAND_TAG:-v0.57.2}
PREFIX=/opt/hyprseat

stage=$(realpath -m "${1:?usage: build-compositor.sh <stage>}")
here=$(cd "$(dirname "$0")/.." && pwd)
[[ $EUID -ne 0 ]] || { echo "build as yourself, not root" >&2; exit 1; }
[[ ! -e $stage$PREFIX ]] || { echo "$stage$PREFIX exists: give an empty stage" >&2; exit 1; }
work=${HYPRSEAT_BUILD_DIR:-$(mktemp -d)}
mkdir -p "$work"
jobs=${HYPRSEAT_BUILD_JOBS:-$(nproc)}

fetch() { # <name> <url> <tag> <patch dir>
    local src=$work/$1
    if [[ ! -d $src ]]; then
        git clone --quiet --depth 1 --branch "$3" --recurse-submodules --shallow-submodules "$2" "$src"
        git -C "$src" -c user.name=hyprseat -c user.email=hyprseat@localhost am --quiet "$here/patches/$4"/*.patch
    fi
    echo "$1: $3 + $(ls "$here/patches/$4"/*.patch | wc -l) patches ($(git -C "$src" rev-parse --short HEAD))"
    # what `hyprseat doctor` says it runs: name, release, patches, commit
    printf '%s %s %s %s\n' "$1" "${3#v}" "$(ls "$here/patches/$4"/*.patch | wc -l)" \
        "$(git -C "$src" rev-parse --short HEAD)" >>"$work/versions"
}

rm -f "$work/versions"

fetch aquamarine https://github.com/hyprwm/aquamarine.git "$AQUAMARINE_TAG" aquamarine
fetch Hyprland https://github.com/hyprwm/Hyprland.git "$HYPRLAND_TAG" hyprland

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
