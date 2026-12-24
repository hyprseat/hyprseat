#!/usr/bin/env bash
# Development install of the patched compositor, side by side with the stock packages (root).
#
#   dev-install.sh install <stage>   copies <stage>/opt/hyprseat to /opt/hyprseat, adds the
#                                    "Hyprland (Hyprseat)" session to SDDM and, if the stage has the
#                                    daemon, its PAM services (/etc/pam.d/hyprseat and
#                                    hyprseat-login), a policy (/etc/hyprseat/policy.conf:
#                                    admin = whoever ran sudo), the audio broker's configuration
#                                    ($PREFIX/share/hyprseat/audio) and its system account
#                                    (hyprseat-audio, through /etc/sysusers.d/hyprseat.conf).
#                                    Over a compositor already there, it takes its place
#   dev-install.sh uninstall         removes all of it but the policy; the stock session never
#                                    changes
# Then scripts/install.sh builds and installs Hyprseat itself (the daemon, the app, the services).
#
# <stage> comes from scripts/build-compositor.sh (the hyprseat patches on the upstream releases).
set -euo pipefail

PREFIX=/opt/hyprseat
SESSION=/usr/local/share/wayland-sessions/hyprland-hyprseat.desktop
PAM_SERVICES=(hyprseat hyprseat-login)
POLICY_DIR=/etc/hyprseat
SYSUSERS=/etc/sysusers.d/hyprseat.conf
HERE=$(cd "$(dirname "$0")/.." && pwd)

[[ $EUID -eq 0 ]] || { echo "run as root" >&2; exit 1; }

case "${1:-}" in
install)
    STAGE=${2:?stage directory}
    [[ -x $STAGE$PREFIX/bin/Hyprland && -x $STAGE$PREFIX/bin/start-hyprland ]] || { echo "$STAGE: no staged $PREFIX" >&2; exit 1; }
    if owner=$(pacman -Qqo "$PREFIX/bin/Hyprland" 2>/dev/null); then
        echo "$PREFIX is the package $owner's: remove the packages first, or update them instead" >&2
        exit 1
    fi
    again=
    [[ ! -e $PREFIX/bin/Hyprland ]] || again=" (your desktop and the seats run it once they start again)"
    # the whole of it beside what is there: if this stops half way, the old one still starts
    NEW=$PREFIX/.new
    mkdir -p "$PREFIX"
    rm -rf --one-file-system "$NEW"
    cp -a --no-preserve=ownership "$STAGE$PREFIX" "$NEW"
    chown -R root:root "$NEW"
    # then in the old compositor's place: its files go and new ones come, so that what runs keeps the
    # one it has. What scripts/install.sh put there stays: Hyprseat's programs and their files
    find -H "$PREFIX" -path "$NEW" -prune -o ! -type d ! -path "$PREFIX/bin/hyprseat*" \
        ! -path "$PREFIX/share/hyprseat/audio/*" ! -path "$PREFIX/share/hyprseat/matugen/*" -exec rm -f {} +
    cp -a --link --remove-destination "$NEW/." "$PREFIX/"
    rm -rf --one-file-system "$NEW"
    install -Dm644 "$HERE/packaging/dev/hyprland-hyprseat.desktop" "$SESSION"
    install -m755 "$HERE/packaging/arch/hyprseat-start-hyprland" "$PREFIX/bin/hyprseat-start-hyprland"
    echo "installed $PREFIX and $SESSION$again"
    if [[ -x $STAGE$PREFIX/bin/hyprseatd ]]; then
        # the same as an install of Hyprseat itself
        bash "$HERE/scripts/install.sh" system-files
    fi
    ;;
uninstall)
    # Hyprseat's services and applications first. If that fails nothing else goes: the login screen
    # may still be on this compositor
    bash "$HERE/scripts/install.sh" uninstall
    rm -rf --one-file-system "$PREFIX"
    rm -f "$SESSION"
    # the daemon's: ours only if it is the file we install
    for s in "${PAM_SERVICES[@]}"; do
        if [[ -e /etc/pam.d/$s ]] && cmp -s "$HERE/dist/pam.d/$s" "/etc/pam.d/$s"; then rm -f "/etc/pam.d/$s"; fi
    done
    # written by the daemon from the policy (no package owns the bus policy: tell the bus)
    rm -f /etc/polkit-1/rules.d/50-hyprseat.rules
    if [[ -e /etc/dbus-1/system.d/hyprseat.conf ]]; then
        rm -f /etc/dbus-1/system.d/hyprseat.conf
        busctl call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true
    fi
    # the directory the daemon made for it, unless something else is in it
    rmdir /etc/dbus-1/system.d /etc/dbus-1 2>/dev/null || true
    # the broker's account stays (its uid may own files); without the file, nothing recreates it
    rm -f "$SYSUSERS"
    rmdir --ignore-fail-on-non-empty /usr/local/share/wayland-sessions 2>/dev/null || true
    echo "removed $PREFIX, $SESSION, /etc/pam.d/{${PAM_SERVICES[*]}}, the polkit rule and the bus policy"
    if [[ -e $POLICY_DIR ]]; then
        echo "kept $POLICY_DIR: your admins, seat users and allowed ports, as the next install finds them. To remove them too: sudo rm -r $POLICY_DIR"
    fi
    ;;
*)
    echo "usage: $0 install <stage> | uninstall" >&2
    exit 2
    ;;
esac
