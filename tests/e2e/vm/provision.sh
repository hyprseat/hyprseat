#!/usr/bin/env bash
# Inside the end-to-end test VM, as root: makes it a computer scripts/e2e.sh runs on.
# tests/e2e/vm/run.sh runs it, one step at a time:
#
#   provision.sh packages                   pacman -Syu, and what the build and the tests need
#   provision.sh system                     the test accounts, Hyprseat's accounts, a keyboard layout
#   provision.sh compositor packages <dir>  /opt/hyprseat from <dir>/hyprseat-compositor*.pkg.tar.zst
#   provision.sh compositor build <file>    /opt/hyprseat built here, and kept in <file>
#   provision.sh compositor tarball <file>  /opt/hyprseat from such a <file>, if it still starts
#   provision.sh build                      Hyprseat and the lease agent, as the VM's user
#   provision.sh devices                    VKMS, the USB gadgets, uhid
#
# It creates accounts and upgrades the system: it refuses to run anywhere but in the VM run.sh made
# (cloud-init writes /etc/hyprseat-e2e-vm there).
set -euo pipefail

die() { echo "provision.sh: $*" >&2; exit 1; }
[[ $EUID -eq 0 ]] || die "run as root"
[[ -e /etc/hyprseat-e2e-vm ]] || die "not the end-to-end test VM (tests/e2e/vm/run.sh)"

REPO=$(cd "$(dirname "$0")/../../.." && pwd)
VM_USER=$(stat -c %U "$REPO")  # the VM's account: the tree is its
VM_HOME=$(getent passwd "$VM_USER" | cut -d: -f6)
LAB_USERS=(mslab14 mslab15 mslab16)

# what the tests and the seats in them run; what builds it all is the package's makedepends
PACKAGES=(
    python acl procps-ng dbus polkit kbd xkeyboard-config
    # sticks: FAT, exFAT, NTFS, encrypted
    dosfstools exfatprogs ntfsprogs cryptsetup
    # the seats' desktops and login screens
    xorg-xwayland foot grim hyprlock sddm quickshell ttf-material-symbols-variable ttf-dejavu
    # sound
    pipewire pipewire-audio pipewire-pulse wireplumber
    # the interface's tests: what a screen reader would see of it
    at-spi2-core
    # not run: polkit has to know their actions (test_seat_users_cannot_stop_the_computer)
    networkmanager rtkit
)

packages() {
    local build
    mapfile -t build < <(bash -c 'source "$1" && printf "%s\n" "${makedepends[@]}"' _ \
        "$REPO/packaging/arch/hyprseat-git/PKGBUILD")
    (( ${#build[@]} )) || die "no makedepends in hyprseat-git's PKGBUILD"
    pacman -Syu --noconfirm --needed base-devel "${build[@]}" "${PACKAGES[@]}"
}

system() {
    local m u
    for m in vkms dummy_hcd uhid libcomposite usb_f_hid usb_f_mass_storage; do
        modinfo -n "$m" >/dev/null 2>&1 || die "this kernel ($(uname -r)) has no $m"
    done
    # the throwaway test accounts, password locked: a test that signs one in gives it a password of
    # its own and locks it again
    for u in "${LAB_USERS[@]}"; do
        useradd -m -s /bin/bash -c "Hyprseat end-to-end test account" "$u"
        passwd -q -l "$u"
    done
    # Hyprseat's own: the login screens' account and the audio broker's
    systemd-sysusers "$REPO/packaging/sysusers/hyprseat.conf"
    # the computer's keyboard layout, which the login screens take: not the one they fall back on
    localectl set-keymap it
    localectl set-x11-keymap it pc105 "" terminate:ctrl_alt_bksp
    # the interface, where the package puts it
    install -d /etc/xdg/quickshell
    cp -R --no-preserve=ownership,mode "$REPO/quickshell/hyprseat" /etc/xdg/quickshell/hyprseat
    find /etc/xdg/quickshell/hyprseat -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
}

starts() { LD_BIND_NOW=1 /opt/hyprseat/bin/Hyprland --version; }

compositor() {
    local how=${1:?packages, build or tarball} what=${2:?a directory or a file} u home
    case $how in
        packages) pacman -U --noconfirm "$what"/hyprseat-compositor*.pkg.tar.zst ;;
        build)
            # as the VM's user (build-compositor.sh refuses root); a job may take 1.5 GB
            local jobs
            jobs=$(awk -v cpus="$(nproc)" '/^MemTotal:/ {j = int($2 / 1536 / 1024); print j < 1 ? 1 : j < cpus ? j : cpus}' /proc/meminfo)
            as_user env HYPRSEAT_BUILD_DIR="$VM_HOME/compositor-build" HYPRSEAT_BUILD_JOBS="$jobs" \
                bash "$REPO/scripts/build-compositor.sh" "$VM_HOME/compositor"
            tar -C "$VM_HOME/compositor" --owner=0 --group=0 --numeric-owner --zstd -cf "$what" opt
            chown "$VM_USER:" "$what"
            tar --zstd -xf "$what" -C /
            ;;
        tarball) tar --zstd -xf "$what" -C / ;;
        *) die "compositor packages, build or tarball" ;;
    esac
    starts || die "/opt/hyprseat/bin/Hyprland does not start"
    # the configuration Hyprland writes for who has none: the tests count on the accounts having it
    for u in "${LAB_USERS[@]}"; do
        home=$(getent passwd "$u" | cut -d: -f6)
        install -d -o "$u" -g "$u" "$home/.config" "$home/.config/hypr"
        install -m 644 -o "$u" -g "$u" /opt/hyprseat/share/hypr/hyprland.lua "$home/.config/hypr/hyprland.lua"
    done
}

as_user() { runuser -u "$VM_USER" -- env HOME="$VM_HOME" "$@"; }

build() {
    as_user bash -c 'cd "$1" && cargo build --locked && make -C agent' _ "$REPO"
    # the tests run what is in target/debug, but the interface starts the installed app
    install -m 755 "$REPO/target/debug/hyprseat-app" /opt/hyprseat/bin/hyprseat-app
}

devices() {
    # owned by the VM's user, as when that user runs them with sudo
    SUDO_USER=$VM_USER "$REPO/tests/e2e/vkms.sh" up
    SUDO_USER=$VM_USER "$REPO/tests/e2e/usbgadget.sh" up
    modprobe uhid
}

case ${1:-} in
    packages|system|compositor|build|devices) "$@" ;;
    *) die "packages, system, compositor <how> <what>, build or devices" ;;
esac
