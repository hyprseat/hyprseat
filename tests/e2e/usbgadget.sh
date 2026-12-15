#!/usr/bin/env bash
# Virtual USB devices for the input end-to-end tests: HID mouse gadgets (configfs), each plugged
# into its own dummy_hcd virtual host controller. To the kernel each is an ordinary USB mouse on its
# own bus. One per secondary seat a test runs: hyprseat-test (1209:5eee), hyprseat-test2 (1209:5eef)
# and hyprseat-test3 (1209:5ef0).
#
#   sudo tests/e2e/usbgadget.sh up     # load the modules, plug the mice; prints their ports
#   sudo tests/e2e/usbgadget.sh down   # unplug them, unload the modules
#
# A mouse, not a keyboard: should a test fail to isolate it, a stray report could only move the
# desktop's pointer, never type. The tests send no reports before isolation is verified.
# Everything lives in configfs and module state: a reboot also undoes it.
set -euo pipefail

MICE=3
VID=0x1209 # pid.codes test range
CONFIGFS=/sys/kernel/config/usb_gadget

[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }

name() { (( $1 == 1 )) && echo hyprseat-test || echo "hyprseat-test$1"; }
pid() { printf '%04x' $((0x5eee + $1 - 1)); }

port() { # vendor product
    for d in /sys/bus/usb/devices/*; do
        [[ -f $d/idVendor && $(cat $d/idVendor) == $1 && $(cat $d/idProduct) == $2 ]] && basename "$d"
    done
    return 0
}

up() {
    if grep -q '^dummy_hcd ' /proc/modules && (( $(ls /sys/class/udc | grep -c '^dummy_udc') < MICE )); then
        echo "dummy_hcd is loaded with fewer than $MICE controllers: run down first" >&2
        exit 1
    fi
    grep -q '^dummy_hcd ' /proc/modules || modprobe dummy_hcd num=$MICE
    for m in libcomposite usb_f_hid; do grep -q "^$m " /proc/modules || modprobe $m; done
    for i in $(seq 1 $MICE); do
        local G=$CONFIGFS/$(name $i)
        if [[ ! -d $G ]]; then
            mkdir "$G"
            echo $VID > "$G/idVendor"
            echo 0x$(pid $i) > "$G/idProduct"
            mkdir "$G/strings/0x409"
            # the first keeps the name the input tests know it by
            echo "Hyprseat test mouse$( (( i == 1 )) || echo " $i")" > "$G/strings/0x409/product"
            echo hyprseat > "$G/strings/0x409/manufacturer"
            mkdir "$G/functions/hid.usb0"
            echo 2 > "$G/functions/hid.usb0/protocol" # mouse
            echo 1 > "$G/functions/hid.usb0/subclass" # boot interface
            echo 4 > "$G/functions/hid.usb0/report_length"
            # 3 buttons, relative X, Y, wheel
            printf '\x05\x01\x09\x02\xa1\x01\x09\x01\xa1\x00\x05\x09\x19\x01\x29\x03\x15\x00\x25\x01\x95\x03\x75\x01\x81\x02\x95\x01\x75\x05\x81\x03\x05\x01\x09\x30\x09\x31\x09\x38\x15\x81\x25\x7f\x75\x08\x95\x03\x81\x06\xc0\xc0' \
                > "$G/functions/hid.usb0/report_desc"
            mkdir -p "$G/configs/c.1/strings/0x409"
            echo test > "$G/configs/c.1/strings/0x409/configuration"
            ln -s "$G/functions/hid.usb0" "$G/configs/c.1/"
        fi
        # one controller each: dummy_udc.0 for the first mouse, and so on
        [[ -n $(cat "$G/UDC") ]] || echo "dummy_udc.$((i - 1))" > "$G/UDC"
    done
    udevadm settle --timeout=10
    for i in $(seq 1 $MICE); do
        local p=""
        for _ in $(seq 50); do p=$(port ${VID#0x} $(pid $i)); [[ -n $p ]] && break; sleep 0.1; done
        [[ -n $p ]] || { echo "test mouse $i did not show up" >&2; exit 1; }
        echo "usb gadget $(name $i) up at ${p}:${VID#0x}:$(pid $i)"
    done
}

down() {
    for i in $(seq 1 $MICE); do
        local G=$CONFIGFS/$(name $i)
        [[ -d $G ]] || continue
        [[ -z $(cat "$G/UDC") ]] || echo "" > "$G/UDC"
        rm -f "$G/configs/c.1/hid.usb0"
        rmdir "$G/configs/c.1/strings/0x409" "$G/configs/c.1" "$G/functions/hid.usb0" "$G/strings/0x409" "$G"
    done
    for m in usb_f_hid libcomposite dummy_hcd; do
        if grep -q "^$m " /proc/modules; then modprobe -r $m || echo "$m still in use, left loaded" >&2; fi
    done
    echo "usb gadgets down"
}

case ${1:-} in
    up) up ;;
    down) down ;;
    *) echo "usage: $0 up|down" >&2; exit 2 ;;
esac
