#!/usr/bin/env bash
# Builds Hyprseat from this tree and installs it next to the patched compositor in /opt/hyprseat.
#
#   sudo scripts/install.sh              builds (as you), installs, enables hyprseatd.service and
#                                        (re)starts it, enables the user services for everyone; the
#                                        system accounts (hyprseat-audio, hyprseat-greeter: the
#                                        seats' login screens, in the policy unless it has one)
#   sudo scripts/install.sh system-files PAM services, the policy (admin = you, if none), the audio
#                                        broker's configuration and account (dev-install.sh too)
#   sudo scripts/install.sh uninstall    removes what `install` put; the compositor and the system
#                                        files stay (scripts/dev-install.sh uninstall removes them,
#                                        all but the policy)
#   sudo scripts/install.sh login-screen on|off
#                                        this computer's login screen (SDDM's) on Hyprseat's
#                                        compositor, lending the seats their screens while nobody is
#                                        signed in (policy: lender = sddm); once SDDM or the
#                                        computer restarts, or from the second sign-out. off: SDDM's
#                                        own again. The same as `hyprseat login-screen on|off`, or
#                                        the app's Settings
#
# What it installs:
#   /opt/hyprseat/bin/{hyprseatd,hyprseat,hyprseat-session,hyprseat-overlay,hyprseat-app,
#                      hyprseat-lease-agent}
#   /usr/local/bin/{hyprseat,hyprseat-app} -> /opt/hyprseat/bin/
#   /etc/xdg/quickshell/hyprseat         the interface (Quickshell: `qs -c hyprseat`; it needs the
#                                        packages quickshell and ttf-material-symbols-variable)
#   /opt/hyprseat/share/hyprseat/matugen/hyprseat.json  a matugen template for its colours
#   /etc/systemd/system/hyprseatd.service (enabled)
#   /etc/systemd/user/hyprseat-{provide,panel}.service (enabled for every user: they start with a
#                                        graphical session, i.e. with Hyprland under uwsm)
#   /usr/local/share/applications/io.github.hyprseat.Hyprseat{,.Panel}.desktop
#   /usr/local/share/icons/hicolor/scalable/apps/io.github.hyprseat.Hyprseat.svg
#   /opt/hyprseat/bin/hyprseat-login-compositor (SDDM's compositor after `login-screen on` only)
#   /usr/local/share/man/man1/hyprseat.1, /usr/local/share/man/man8/hyprseatd.8
#   /usr/local/share/{zsh/site-functions/_hyprseat,bash-completion/completions/hyprseat,
#                     fish/vendor_completions.d/hyprseat.fish,
#                     metainfo/io.github.hyprseat.Hyprseat.metainfo.xml}
# Rollback: sudo scripts/install.sh uninstall.
set -euo pipefail

PREFIX=/opt/hyprseat
BINS=(hyprseatd hyprseat hyprseat-session hyprseat-overlay hyprseat-app)
LINKS=(hyprseat hyprseat-app)
UNIT=/etc/systemd/system/hyprseatd.service
USER_UNITS=(hyprseat-provide.service hyprseat-panel.service)
APPS=/usr/local/share/applications
ICON=/usr/local/share/icons/hicolor/scalable/apps/io.github.hyprseat.Hyprseat.svg
DESKTOP=(io.github.hyprseat.Hyprseat.desktop io.github.hyprseat.Hyprseat.Panel.desktop)
SHARE=/usr/local/share
SHELL_DIR=/etc/xdg/quickshell/hyprseat
# what goes where in $SHARE: source in this tree, destination
DOCS=(
    "packaging/man/hyprseat.1 man/man1/hyprseat.1"
    "packaging/man/hyprseatd.8 man/man8/hyprseatd.8"
    "packaging/completions/_hyprseat zsh/site-functions/_hyprseat"
    "packaging/completions/hyprseat.bash bash-completion/completions/hyprseat"
    "packaging/completions/hyprseat.fish fish/vendor_completions.d/hyprseat.fish"
    "packaging/metainfo/io.github.hyprseat.Hyprseat.metainfo.xml metainfo/io.github.hyprseat.Hyprseat.metainfo.xml"
)
PAM_SERVICES=(hyprseat hyprseat-login)
POLICY_DIR=/etc/hyprseat
SYSUSERS=/etc/sysusers.d/hyprseat.conf
SDDM_DROPIN=/etc/sddm.conf.d/hyprseat.conf
HERE=$(cd "$(dirname "$0")/.." && pwd)

[[ $EUID -eq 0 ]] || { echo "run through sudo" >&2; exit 1; }
case "${1:-install}" in
install | system-files)
    # whose build it is, and the first admin; a root shell can do the rest
    [[ -n ${SUDO_USER:-} && $SUDO_USER != root ]] || { echo "run through sudo, as yourself: the build is yours" >&2; exit 1; }
    ;;
esac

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
    versioned_files
    echo "installed /etc/pam.d/{${PAM_SERVICES[*]}}, $POLICY_DIR/policy.conf, the audio broker's configuration and account"
}

# nobody's to change, so this version's each time: the audio broker's configuration, and the system
# accounts (a newer Hyprseat may add one)
versioned_files() {
    install -d -m755 "$PREFIX/share/hyprseat"
    rm -rf --one-file-system "$PREFIX/share/hyprseat/audio"
    cp -R --no-preserve=ownership,mode "$HERE/packaging/audio" "$PREFIX/share/hyprseat/audio"
    chown -R root:root "$PREFIX/share/hyprseat/audio"
    find "$PREFIX/share/hyprseat/audio" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
    install -Dm644 "$HERE/packaging/sysusers/hyprseat.conf" "$SYSUSERS"
    systemd-sysusers "$SYSUSERS"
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
    install -Dm644 "$HERE/packaging/icons/io.github.hyprseat.Hyprseat.svg" "$ICON"
    for d in "${DOCS[@]}"; do
        read -r from to <<<"$d"
        install -Dm644 "$HERE/$from" "$SHARE/$to"
    done
    # the interface: replaced whole, so that nothing of an older one stays
    rm -rf --one-file-system "$SHELL_DIR"
    install -d -m755 "$(dirname "$SHELL_DIR")"
    cp -R --no-preserve=ownership,mode "$HERE/quickshell/hyprseat" "$SHELL_DIR"
    chown -R root:root "$SHELL_DIR"
    find "$SHELL_DIR" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
    install -Dm644 "$HERE/packaging/matugen/hyprseat.json" "$PREFIX/share/hyprseat/matugen/hyprseat.json"
    command -v uwsm >/dev/null || echo "warning: no uwsm: the \"Hyprland (Hyprseat)\" session starts through it (pacman -S uwsm)" >&2
    command -v pipewire-pulse >/dev/null ||
        echo "warning: no pipewire-pulse: the seats have no sound without it (pacman -S pipewire-pulse)" >&2
    command -v qs >/dev/null || echo "warning: no Quickshell (qs): the interface needs it (pacman -S quickshell)" >&2
    fc-list -q "Material Symbols Rounded" ||
        echo "warning: no Material Symbols Rounded font: the interface's icons need it (pacman -S ttf-material-symbols-variable)" >&2
    if [[ -e /etc/pam.d/hyprseat ]]; then
        versioned_files
    else
        system_files
    fi
    systemctl daemon-reload
    systemctl enable --quiet hyprseatd.service
    systemctl --global enable --quiet "${USER_UNITS[@]}"
    systemctl restart hyprseatd.service
    # the seats' login screens: their own account, unless the policy names one already
    for _ in $(seq 50); do "$PREFIX/bin/hyprseat" policy >/dev/null 2>&1 && break; sleep 0.1; done
    if ! grep -q '^greeter = ' <<<"$("$PREFIX/bin/hyprseat" policy 2>/dev/null)"; then
        "$PREFIX/bin/hyprseat" policy add greeter hyprseat-greeter >/dev/null &&
            echo "the seats' login screens run as hyprseat-greeter"
    fi
    # your desktop now: its user services, if a graphical session runs (uwsm told systemd about it)
    if systemctl --user -M "$SUDO_USER@" --quiet is-active graphical-session.target 2>/dev/null; then
        systemctl --user -M "$SUDO_USER@" daemon-reload
        for u in "${USER_UNITS[@]}"; do
            # masked: turned off in the app's Settings. In one command with it, none would restart
            [[ $(systemctl --user -M "$SUDO_USER@" is-enabled "$u" 2>/dev/null) == masked ]] ||
                systemctl --user -M "$SUDO_USER@" restart "$u" || true
        done
    fi
    echo "installed Hyprseat in $PREFIX/bin; hyprseatd.service enabled and running"
    ;;
system-files)
    system_files
    ;;
login-screen)
    case "${2:-}" in
    on | off)
        # the service writes the drop-in and the policy together
        "$PREFIX/bin/hyprseat" login-screen "$2"
        [[ $2 == off ]] || echo "back: sudo $0 login-screen off   (from a text console: Ctrl+Alt+F3; or remove $SDDM_DROPIN)"
        ;;
    *)
        echo "usage: sudo $0 login-screen on|off" >&2
        exit 2
        ;;
    esac
    ;;
uninstall)
    # the login screen first: SDDM must not be left pointing at a compositor that is gone
    "$PREFIX/bin/hyprseat" login-screen off >/dev/null 2>&1 || true
    if grep -qx "CompositorCommand=$PREFIX/bin/hyprseat-login-compositor" "$SDDM_DROPIN" 2>/dev/null; then
        rm -f "$SDDM_DROPIN"
    fi
    systemctl disable --now --quiet hyprseatd.service 2>/dev/null || true
    systemctl --global disable --quiet "${USER_UNITS[@]}" 2>/dev/null || true
    rm -f "$UNIT" "${USER_UNITS[@]/#//etc/systemd/user/}"
    systemctl daemon-reload
    for d in "${DESKTOP[@]}"; do rm -f "$APPS/$d"; done
    rm -f "$ICON"
    for d in "${DOCS[@]}"; do
        read -r _ to <<<"$d"
        rm -f "$SHARE/$to"
    done
    rm -rf --one-file-system "$SHELL_DIR" "$PREFIX/share/hyprseat/matugen"
    for l in "${LINKS[@]}"; do
        [[ $(readlink "/usr/local/bin/$l" 2>/dev/null) != "$PREFIX/bin/$l" ]] || rm -f "/usr/local/bin/$l"
    done
    for b in "${BINS[@]}" hyprseat-lease-agent hyprseat-login-compositor; do rm -f "$PREFIX/bin/$b"; done
    echo "removed Hyprseat from $PREFIX/bin, its services and its applications"
    ;;
*)
    echo "usage: sudo $0 [install | system-files | login-screen on|off | uninstall]" >&2
    exit 2
    ;;
esac
