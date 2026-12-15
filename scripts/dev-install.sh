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
#
# <stage> comes from `DESTDIR=<stage> cmake --install` of the hyprseat branches (see README.md).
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
    echo "installed $PREFIX and $SESSION"
    if [[ -x $PREFIX/bin/hyprseatd ]]; then
        for s in "${PAM_SERVICES[@]}"; do
            [[ ! -e /etc/pam.d/$s ]] || cmp -s "$HERE/dist/pam.d/$s" "/etc/pam.d/$s" ||
                { echo "/etc/pam.d/$s exists and is not ours: left alone" >&2; exit 1; }
        done
        for s in "${PAM_SERVICES[@]}"; do
            install -m644 -o root -g root "$HERE/dist/pam.d/$s" "/etc/pam.d/$s"
        done
        install -d -m755 -o root -g root "$POLICY_DIR"
        if [[ ! -e $POLICY_DIR/policy.conf ]]; then
            [[ -n ${SUDO_USER:-} && $SUDO_USER != root ]] || { echo "run through sudo: the policy's admin is you" >&2; exit 1; }
            sed "s/@ADMIN@/$SUDO_USER/" "$HERE/packaging/dev/policy.conf.in" > "$POLICY_DIR/policy.conf"
            chown root:root "$POLICY_DIR/policy.conf"
            chmod 644 "$POLICY_DIR/policy.conf"
        fi
        echo "installed /etc/pam.d/{${PAM_SERVICES[*]}} and $POLICY_DIR/policy.conf"
        install -d -m755 "$PREFIX/share/hyprseat"
        cp -r --no-preserve=ownership,mode "$HERE/packaging/audio" "$PREFIX/share/hyprseat/audio"
        chown -R root:root "$PREFIX/share/hyprseat/audio"
        find "$PREFIX/share/hyprseat/audio" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
        install -Dm644 "$HERE/packaging/sysusers/hyprseat.conf" "$SYSUSERS"
        systemd-sysusers "$SYSUSERS"
        echo "installed the audio broker's configuration and account (hyprseat-audio)"
    fi
    ;;
uninstall)
    rm -rf --one-file-system "$PREFIX"
    rm -f "$SESSION"
    # the daemon's: ours only if it is the file we install
    for s in "${PAM_SERVICES[@]}"; do
        if [[ -e /etc/pam.d/$s ]] && cmp -s "$HERE/dist/pam.d/$s" "/etc/pam.d/$s"; then rm -f "/etc/pam.d/$s"; fi
    done
    rm -rf --one-file-system "$POLICY_DIR"
    # written by the daemon from the policy
    rm -f /etc/polkit-1/rules.d/50-hyprseat.rules
    # the broker's account stays (its uid may own files); without the file, nothing recreates it
    rm -f "$SYSUSERS"
    rmdir --ignore-fail-on-non-empty /usr/local/share/wayland-sessions 2>/dev/null || true
    echo "removed $PREFIX, $SESSION, /etc/pam.d/{${PAM_SERVICES[*]}}, $POLICY_DIR and the polkit rule"
    ;;
*)
    echo "usage: $0 install <stage> | uninstall" >&2
    exit 2
    ;;
esac
