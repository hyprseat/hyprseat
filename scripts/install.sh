#!/usr/bin/env bash
# Builds Hyprseat from this tree and installs it next to the patched compositor in /opt/hyprseat.
#
#   sudo scripts/install.sh              builds (as you), installs, enables hyprseatd.service and
#                                        (re)starts it, enables the user services for everyone
#   sudo scripts/install.sh system-files PAM services, the policy (admin = you, if none), the audio
#                                        broker's configuration and account (dev-install.sh too)
#   sudo scripts/install.sh uninstall    removes what `install` put; the compositor and the system
#                                        files stay (scripts/dev-install.sh uninstall removes them)
#   sudo scripts/install.sh login-screen on|off
#                                        this computer's login screen (SDDM's) on Hyprseat's
#                                        compositor, lending the seats their screens while nobody is
#                                        signed in (policy: lender = sddm); from the next time the
#                                        login screen starts. off: SDDM's own again
#
# What it installs:
#   /opt/hyprseat/bin/{hyprseatd,hyprseat,hyprseat-session,hyprseat-overlay,hyprseat-app,
#                      hyprseat-lease-agent}
#   /usr/local/bin/{hyprseat,hyprseat-app} -> /opt/hyprseat/bin/
#   /etc/systemd/system/hyprseatd.service (enabled)
#   /etc/systemd/user/hyprseat-{provide,panel}.service (enabled for every user: they start with a
#                                        graphical session, i.e. with Hyprland under uwsm)
#   /usr/local/share/applications/io.github.hyprseat.Hyprseat{,.Panel}.desktop
#   /opt/hyprseat/bin/hyprseat-login-compositor, /opt/hyprseat/share/hyprseat/sddm.conf (used by
#                                        `login-screen on` only)
# Rollback: sudo scripts/install.sh uninstall.
set -euo pipefail

PREFIX=/opt/hyprseat
BINS=(hyprseatd hyprseat hyprseat-session hyprseat-overlay hyprseat-app)
LINKS=(hyprseat hyprseat-app)
UNIT=/etc/systemd/system/hyprseatd.service
USER_UNITS=(hyprseat-provide.service hyprseat-panel.service)
APPS=/usr/local/share/applications
DESKTOP=(io.github.hyprseat.Hyprseat.desktop io.github.hyprseat.Hyprseat.Panel.desktop)
PAM_SERVICES=(hyprseat hyprseat-login)
POLICY_DIR=/etc/hyprseat
SYSUSERS=/etc/sysusers.d/hyprseat.conf
SDDM_DROPIN=/etc/sddm.conf.d/hyprseat.conf
SDDM_USER=sddm
HERE=$(cd "$(dirname "$0")/.." && pwd)

[[ $EUID -eq 0 ]] || { echo "run through sudo" >&2; exit 1; }
[[ -n ${SUDO_USER:-} && $SUDO_USER != root ]] || { echo "run through sudo, as yourself: the build is yours" >&2; exit 1; }

system_files() {
    for s in "${PAM_SERVICES[@]}"; do
        [[ ! -e /etc/pam.d/$s ]] || cmp -s "$HERE/dist/pam.d/$s" "/etc/pam.d/$s" ||
            { echo "/etc/pam.d/$s exists and is not ours: left alone" >&2; exit 1; }
    done
    for s in "${PAM_SERVICES[@]}"; do
        install -m644 -o root -g root "$HERE/dist/pam.d/$s" "/etc/pam.d/$s"
    done
    install -d -m755 -o root -g root "$POLICY_DIR"
    if [[ ! -e $POLICY_DIR/policy.conf ]]; then
        sed "s/@ADMIN@/$SUDO_USER/" "$HERE/packaging/dev/policy.conf.in" > "$POLICY_DIR/policy.conf"
        chown root:root "$POLICY_DIR/policy.conf"
        chmod 644 "$POLICY_DIR/policy.conf"
    fi
    install -d -m755 "$PREFIX/share/hyprseat"
    rm -rf --one-file-system "$PREFIX/share/hyprseat/audio"
    cp -r --no-preserve=ownership,mode "$HERE/packaging/audio" "$PREFIX/share/hyprseat/audio"
    chown -R root:root "$PREFIX/share/hyprseat/audio"
    find "$PREFIX/share/hyprseat/audio" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
    install -Dm644 "$HERE/packaging/sysusers/hyprseat.conf" "$SYSUSERS"
    systemd-sysusers "$SYSUSERS"
    echo "installed /etc/pam.d/{${PAM_SERVICES[*]}}, $POLICY_DIR/policy.conf, the audio broker's configuration and account"
}

case "${1:-install}" in
install)
    [[ -x $PREFIX/bin/Hyprland ]] ||
        { echo "$PREFIX/bin/Hyprland is missing: install the patched compositor first (scripts/dev-install.sh)" >&2; exit 1; }
    # built as you: never root-owned files in your tree
    sudo -u "$SUDO_USER" -H bash -lc "cd '$HERE' && cargo build --release --quiet -p hyprseatd -p hyprseat-overlay -p hyprseat-app && make -s -C agent"
    target=$(sudo -u "$SUDO_USER" -H bash -lc "cd '$HERE' && cargo metadata --format-version 1 --no-deps" |
        python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')/release
    for b in "${BINS[@]}"; do
        install -m755 -o root -g root "$target/$b" "$PREFIX/bin/$b"
    done
    install -m755 -o root -g root "$HERE/agent/build/hyprseat-lease-agent" "$PREFIX/bin/hyprseat-lease-agent"
    install -m755 -o root -g root "$HERE/packaging/sddm/hyprseat-login-compositor" "$PREFIX/bin/hyprseat-login-compositor"
    install -Dm644 -o root -g root "$HERE/packaging/sddm/hyprseat.conf" "$PREFIX/share/hyprseat/sddm.conf"
    for l in "${LINKS[@]}"; do
        ln -sfn "$PREFIX/bin/$l" "/usr/local/bin/$l"
    done
    install -Dm644 "$HERE/packaging/systemd/hyprseatd.service" "$UNIT"
    for u in "${USER_UNITS[@]}"; do
        install -Dm644 "$HERE/packaging/systemd/user/$u" "/etc/systemd/user/$u"
    done
    for d in "${DESKTOP[@]}"; do
        install -Dm644 "$HERE/packaging/desktop/$d" "$APPS/$d"
    done
    [[ -e /etc/pam.d/hyprseat ]] || system_files
    systemctl daemon-reload
    systemctl enable --quiet hyprseatd.service
    systemctl --global enable --quiet "${USER_UNITS[@]}"
    systemctl restart hyprseatd.service
    # your desktop now: its user services, if a graphical session runs (uwsm told systemd about it)
    if systemctl --user -M "$SUDO_USER@" --quiet is-active graphical-session.target 2>/dev/null; then
        systemctl --user -M "$SUDO_USER@" daemon-reload
        systemctl --user -M "$SUDO_USER@" restart "${USER_UNITS[@]}" || true
    fi
    echo "installed Hyprseat in $PREFIX/bin; hyprseatd.service enabled and running"
    ;;
system-files)
    system_files
    ;;
login-screen)
    case "${2:-}" in
    on)
        [[ -x $PREFIX/bin/hyprseat-login-compositor ]] || { echo "install Hyprseat first" >&2; exit 1; }
        getent passwd "$SDDM_USER" >/dev/null || { echo "no $SDDM_USER account: is SDDM the display manager?" >&2; exit 1; }
        "$PREFIX/bin/hyprseat" policy add lender "$SDDM_USER" >/dev/null
        install -Dm644 -o root -g root "$PREFIX/share/hyprseat/sddm.conf" "$SDDM_DROPIN"
        echo "the login screen lends the seats their screens from the next time it starts (sign out, or reboot)"
        echo "back: sudo $0 login-screen off   (from a text console: Ctrl+Alt+F3, then the same)"
        ;;
    off)
        if [[ -e $SDDM_DROPIN ]] && cmp -s "$PREFIX/share/hyprseat/sddm.conf" "$SDDM_DROPIN"; then
            rm -f "$SDDM_DROPIN"
        elif [[ -e $SDDM_DROPIN ]]; then
            echo "$SDDM_DROPIN is not the one Hyprseat installs: left alone" >&2
        fi
        "$PREFIX/bin/hyprseat" policy remove lender "$SDDM_USER" >/dev/null 2>&1 || true
        echo "SDDM's own login screen from the next time it starts"
        ;;
    *)
        echo "usage: sudo $0 login-screen on|off" >&2
        exit 2
        ;;
    esac
    ;;
uninstall)
    # the login screen first: SDDM must not be left pointing at a compositor that is gone
    if [[ -e $SDDM_DROPIN ]] && cmp -s "$PREFIX/share/hyprseat/sddm.conf" "$SDDM_DROPIN"; then
        rm -f "$SDDM_DROPIN"
    fi
    systemctl disable --now --quiet hyprseatd.service 2>/dev/null || true
    systemctl --global disable --quiet "${USER_UNITS[@]}" 2>/dev/null || true
    rm -f "$UNIT" "${USER_UNITS[@]/#//etc/systemd/user/}"
    systemctl daemon-reload
    for d in "${DESKTOP[@]}"; do rm -f "$APPS/$d"; done
    for l in "${LINKS[@]}"; do
        [[ $(readlink "/usr/local/bin/$l" 2>/dev/null) != "$PREFIX/bin/$l" ]] || rm -f "/usr/local/bin/$l"
    done
    for b in "${BINS[@]}" hyprseat-lease-agent hyprseat-login-compositor; do rm -f "$PREFIX/bin/$b"; done
    rm -f "$PREFIX/share/hyprseat/sddm.conf"
    echo "removed Hyprseat from $PREFIX/bin, its services and its applications"
    ;;
*)
    echo "usage: sudo $0 [install | system-files | login-screen on|off | uninstall]" >&2
    exit 2
    ;;
esac
