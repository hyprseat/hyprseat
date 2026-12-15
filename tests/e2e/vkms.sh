#!/usr/bin/env bash
# Virtual display for the end-to-end tests: a VKMS device with four outputs, Virtual-1 and
# Virtual-2 connected, Virtual-3 and Virtual-4 disconnected until a test plugs them in (configfs
# connectors/connectorN/status: 1 connected, 2 disconnected), kept off every seat so the running desktop ignores it, and
# accessible (ACL) only to the user running sudo, so the tests themselves need no root.
#
#   sudo tests/e2e/vkms.sh up     # load vkms, create the device, owned by $SUDO_USER
#   sudo tests/e2e/vkms.sh down   # remove the device and the udev rule, unload vkms
#
# Everything lives in /run and configfs: a reboot also undoes it.
set -euo pipefail

NAME=hyprseat-test
DEV=/sys/kernel/config/vkms/$NAME
RULE=/run/udev/rules.d/72-$NAME.rules
OWNER=${SUDO_USER:-root}
OUTPUTS=4

[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }

up() {
    # the rule must exist before the device appears
    mkdir -p /run/udev/rules.d
    cat > "$RULE" <<RULES
SUBSYSTEM=="drm", KERNELS=="$NAME", ENV{ID_SEAT}="seat-$NAME", TAG-="seat", TAG-="master-of-seat", TAG-="uaccess", OWNER:="root", GROUP:="root", MODE:="0600", RUN+="/usr/bin/setfacl -m u:$OWNER:rw \$devnode"
SUBSYSTEM=="graphics", KERNELS=="$NAME", ENV{ID_SEAT}="seat-$NAME", TAG-="seat", TAG-="master-of-seat", TAG-="uaccess"
RULES
    udevadm control --reload-rules

    grep -q '^vkms ' /proc/modules || modprobe vkms create_default_dev=0

    if [[ ! -d $DEV ]]; then
        mkdir "$DEV"
        for i in $(seq 0 $((OUTPUTS - 1))); do
            mkdir "$DEV/planes/plane$i" "$DEV/crtcs/crtc$i" "$DEV/encoders/encoder$i" "$DEV/connectors/connector$i"
            echo 1 > "$DEV/planes/plane$i/type"           # primary
            echo $((i < 2 ? 1 : 2)) > "$DEV/connectors/connector$i/status"
            ln -s "$DEV/crtcs/crtc$i" "$DEV/planes/plane$i/possible_crtcs/"
            ln -s "$DEV/crtcs/crtc$i" "$DEV/encoders/encoder$i/possible_crtcs/"
            ln -s "$DEV/encoders/encoder$i" "$DEV/connectors/connector$i/possible_encoders/"
        done
    fi

    [[ $(cat "$DEV/enabled") == 1 ]] || echo 1 > "$DEV/enabled"
    udevadm settle --timeout=10

    card=$(ls /sys/devices/*/$NAME/drm/ 2>/dev/null | grep -m1 "^card" || true)
    echo "vkms $NAME up${card:+ as /dev/dri/$card}"
}

down() {
    if [[ -d $DEV ]]; then
        [[ $(cat "$DEV/enabled") == 0 ]] || echo 0 > "$DEV/enabled"
        for c in "$DEV"/connectors/connector*; do
            i=${c##*connector}
            rm -f "$DEV/connectors/connector$i/possible_encoders/encoder$i" \
                  "$DEV/encoders/encoder$i/possible_crtcs/crtc$i" \
                  "$DEV/planes/plane$i/possible_crtcs/crtc$i"
        done
        for c in "$DEV"/connectors/connector*; do
            i=${c##*connector}
            rmdir "$DEV/connectors/connector$i" "$DEV/encoders/encoder$i" "$DEV/crtcs/crtc$i" "$DEV/planes/plane$i"
        done
        rmdir "$DEV"
    fi
    rm -f "$RULE"
    udevadm control --reload-rules
    if grep -q '^vkms ' /proc/modules; then modprobe -r vkms || echo "vkms still in use, left loaded" >&2; fi
    echo "vkms $NAME down"
}

case ${1:-} in
    up) up ;;
    down) down ;;
    *) echo "usage: $0 up|down" >&2; exit 2 ;;
esac
