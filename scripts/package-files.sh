#!/usr/bin/env bash
# Lays out Hyprseat's files for a distribution package, as a package manager wants them: under
# <destdir>, with the system's own directories (/usr, /etc), never /usr/local. The binaries come
# from a release build already done (cargo build --release; make -C agent). Used by
# packaging/arch/*/PKGBUILD; scripts/install.sh is the same for an install from this tree.
#
#   scripts/package-files.sh <destdir> <cargo release dir>
#
# The patched compositor (/opt/hyprseat/bin/Hyprland, its library) is another package's.
set -euo pipefail

dest=${1:?usage: package-files.sh <destdir> <cargo release dir>}
target=${2:?usage: package-files.sh <destdir> <cargo release dir>}
here=$(cd "$(dirname "$0")/.." && pwd)
PREFIX=/opt/hyprseat

for b in hyprseatd hyprseat hyprseat-session hyprseat-overlay hyprseat-app; do
    install -Dm755 "$target/$b" "$dest$PREFIX/bin/$b"
done
install -Dm755 "$here/agent/build/hyprseat-lease-agent" "$dest$PREFIX/bin/hyprseat-lease-agent"
install -Dm755 "$here/packaging/sddm/hyprseat-login-compositor" "$dest$PREFIX/bin/hyprseat-login-compositor"
install -d "$dest/usr/bin"
for l in hyprseat hyprseat-app; do
    ln -s "$PREFIX/bin/$l" "$dest/usr/bin/$l"
done

# services: the system one, and the user ones every graphical session starts once enabled
install -Dm644 "$here/packaging/systemd/hyprseatd.service" "$dest/usr/lib/systemd/system/hyprseatd.service"
for u in hyprseat-provide.service hyprseat-panel.service; do
    install -Dm644 "$here/packaging/systemd/user/$u" "$dest/usr/lib/systemd/user/$u"
done

# the system accounts (hyprseat-audio: the sound broker; hyprseat-greeter: the login screens)
install -Dm644 "$here/packaging/sysusers/hyprseat.conf" "$dest/usr/lib/sysusers.d/hyprseat.conf"
# PAM services, and a policy without an admin: `sudo hyprseat policy add admin <you>` names one
install -Dm644 "$here/dist/pam.d/hyprseat" "$dest/etc/pam.d/hyprseat"
install -Dm644 "$here/dist/pam.d/hyprseat-login" "$dest/etc/pam.d/hyprseat-login"
sed -e 's/^admin = @ADMIN@$/#admin = you   (sudo hyprseat policy add admin <you>)/' \
    -e 's/(development install)/(see man hyprseat, POLICY)/' \
    "$here/packaging/dev/policy.conf.in" | install -Dm644 /dev/stdin "$dest/etc/hyprseat/policy.conf"

# the interface, its launchers and icon, the matugen template, the sound broker's configuration
install -d "$dest/etc/xdg/quickshell"
cp -R --no-preserve=ownership,mode "$here/quickshell/hyprseat" "$dest/etc/xdg/quickshell/hyprseat"
find "$dest/etc/xdg/quickshell/hyprseat" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
for d in io.github.hyprseat.Hyprseat.desktop io.github.hyprseat.Hyprseat.Panel.desktop; do
    install -Dm644 "$here/packaging/desktop/$d" "$dest/usr/share/applications/$d"
done
install -Dm644 "$here/packaging/icons/io.github.hyprseat.Hyprseat.svg" \
    "$dest/usr/share/icons/hicolor/scalable/apps/io.github.hyprseat.Hyprseat.svg"
install -Dm644 "$here/packaging/matugen/hyprseat.json" "$dest$PREFIX/share/hyprseat/matugen/hyprseat.json"
install -d "$dest$PREFIX/share/hyprseat"
cp -R --no-preserve=ownership,mode "$here/packaging/audio" "$dest$PREFIX/share/hyprseat/audio"
find "$dest$PREFIX/share/hyprseat/audio" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +

# documentation, completions, metadata
install -Dm644 "$here/packaging/man/hyprseat.1" "$dest/usr/share/man/man1/hyprseat.1"
install -Dm644 "$here/packaging/man/hyprseatd.8" "$dest/usr/share/man/man8/hyprseatd.8"
install -Dm644 "$here/packaging/completions/_hyprseat" "$dest/usr/share/zsh/site-functions/_hyprseat"
install -Dm644 "$here/packaging/completions/hyprseat.bash" "$dest/usr/share/bash-completion/completions/hyprseat"
install -Dm644 "$here/packaging/completions/hyprseat.fish" "$dest/usr/share/fish/vendor_completions.d/hyprseat.fish"
install -Dm644 "$here/packaging/metainfo/io.github.hyprseat.Hyprseat.metainfo.xml" \
    "$dest/usr/share/metainfo/io.github.hyprseat.Hyprseat.metainfo.xml"
install -Dm644 "$here/LICENSE" "$dest/usr/share/licenses/hyprseat/LICENSE"

# pacman's warning after a forced upgrade that leaves the compositor unable to start
install -Dm644 "$here/packaging/arch/hyprseat-compositor.hook" "$dest/usr/share/libalpm/hooks/hyprseat-compositor.hook"
install -Dm755 "$here/packaging/arch/hyprseat-compositor-check" \
    "$dest/usr/share/libalpm/scripts/hyprseat-compositor-check"
