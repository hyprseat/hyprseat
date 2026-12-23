#!/usr/bin/env bash
# Development install of the patched compositor, side by side with the stock packages (root).
#
#   dev-install.sh install <stage>   copies <stage>/opt/hyprseat to /opt/hyprseat, adds the
#                                    "Hyprland (Hyprseat)" session to SDDM and, if the stage has the
#                                    daemon, its PAM services (/etc/pam.d/hyprseat and
#                                    hyprseat-login), a policy (/etc/hyprseat/policy.conf:
#                                    admin = whoever ran sudo), the audio broker's configuration
#                                    ($PREFIX/share/hyprseat/audio) and its system account
#                                    (hyprseat-audio, through /etc/sysusers.d/hyprseat.conf)
#   dev-install.sh uninstall         removes all of it; the stock session never changes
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
    [[ ! -e $PREFIX ]] || { echo "$PREFIX exists: uninstall first" >&2; exit 1; }
    cp -a --no-preserve=ownership "$STAGE$PREFIX" "$PREFIX"
    chown -R root:root "$PREFIX"
    install -Dm644 "$HERE/packaging/dev/hyprland-hyprseat.desktop" "$SESSION"
    install -m755 "$HERE/packaging/arch/hyprseat-start-hyprland" "$PREFIX/bin/hyprseat-start-hyprland"
    echo "installed $PREFIX and $SESSION"
    if [[ -x $PREFIX/bin/hyprseatd ]]; then
        # the same as an install of Hyprseat itself
        bash "$HERE/scripts/install.sh" system-files
    fi
    ;;
uninstall)
    # Hyprseat's services and applications first
    bash "$HERE/scripts/install.sh" uninstall || true
    rm -rf --one-file-system "$PREFIX"
    rm -f "$SESSION"
    # the daemon's: ours only if it is the file we install
    for s in "${PAM_SERVICES[@]}"; do
        if [[ -e /etc/pam.d/$s ]] && cmp -s "$HERE/dist/pam.d/$s" "/etc/pam.d/$s"; then rm -f "/etc/pam.d/$s"; fi
    done
    rm -rf --one-file-system "$POLICY_DIR"
    # written by the daemon from the policy (no package owns the bus policy: tell the bus)
    rm -f /etc/polkit-1/rules.d/50-hyprseat.rules
    if [[ -e /etc/dbus-1/system.d/hyprseat.conf ]]; then
        rm -f /etc/dbus-1/system.d/hyprseat.conf
        busctl call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true
    fi
    # the broker's account stays (its uid may own files); without the file, nothing recreates it
    rm -f "$SYSUSERS"
    rmdir --ignore-fail-on-non-empty /usr/local/share/wayland-sessions 2>/dev/null || true
    echo "removed $PREFIX, $SESSION, /etc/pam.d/{${PAM_SERVICES[*]}}, $POLICY_DIR, the polkit rule and the bus policy"
    ;;
*)
    echo "usage: $0 install <stage> | uninstall" >&2
    exit 2
    ;;
esac
