#!/usr/bin/env bash
# The end-to-end tests (scripts/e2e.sh) and the interface's (tests/ui/test.sh) in a throwaway Arch
# Linux VM, QEMU with KVM: what CI runs (.github/workflows/e2e.yml), and a way to run them on a
# computer without the test accounts, VKMS or the USB gadgets. As yourself, no root:
#
#   tests/e2e/vm/run.sh [--packages DIR] [--keep] [TEST...]
#
#   TEST...         what scripts/e2e.sh runs (test_daemon.DaemonSeat.test_...), and what
#                   tests/ui/test.sh does, with ui/ before it (ui/test_seats; ui: all of the
#                   interface's). Default: everything
#   --packages DIR  the compositor from the hyprseat-compositor*.pkg.tar.zst in DIR. Without it the
#                   VM builds the compositor (scripts/build-compositor.sh, the longest part by far),
#                   kept for the next runs while the patches are the same and it still starts
#   --keep          leave the VM up after the tests, to look into it: it says how to log in, and
#                   ends when powered off or when this is interrupted
#
# Needs qemu-system-x86_64, qemu-img, a /dev/kvm you may open, git, ssh, curl, gpg and python3, and
# about 10 GB of disk. $HYPRSEAT_VM_DIR (default ~/.cache/hyprseat/vm) holds Arch's official cloud
# image (image/), the compositors built (compositor/) and the logs of each run (runs/<time>/logs/).
# $HYPRSEAT_VM_CPUS (default: all, 8 at most) and $HYPRSEAT_VM_MEMORY (default 8G) size the VM. The
# tree goes in as it is, uncommitted changes too.
#
# Fails when a test fails, and when one is skipped: the VM has all they need.
set -euo pipefail
{ # read to the end before it starts: the file may change during a run

REPO=$(cd "$(dirname "$0")/../../.." && pwd)
VM_DIR=$(realpath -m "${HYPRSEAT_VM_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/hyprseat/vm}")
CPUS=${HYPRSEAT_VM_CPUS:-$(( $(nproc) < 8 ? $(nproc) : 8 ))}
MEMORY=${HYPRSEAT_VM_MEMORY:-8G}
TESTS_TIME=60m # then they are stopped, for the counts and the logs to be there before CI's own limit
VM_USER=tester

IMAGE_URL=https://geo.mirror.pkgbuild.com/images/latest/Arch-Linux-x86_64-cloudimg.qcow2
# The key that signs Arch's images, by the fingerprint its owners give (gitlab.archlinux.org,
# archlinux/arch-boxes). The key itself comes from anywhere but the server of the image.
IMAGE_KEY=1B9A16984A4E8CB448712D2AE0B78BF4326C6F8F
IMAGE_KEY_URLS=(
    "https://keyserver.ubuntu.com/pks/lookup?op=get&options=mr&search=0x$IMAGE_KEY"
    https://gitlab.archlinux.org/archlinux/arch-boxes/-/raw/master/README.md
)

say() { printf '==> %d:%02d %s\n' $((SECONDS / 60)) $((SECONDS % 60)) "$*"; }
die() { printf 'run.sh: %s\n' "$*" >&2; exit 1; }

packages="" keep="" tests=() ui=()
while (( $# )); do
    # (joined with the others it would be no name at all, and that is test_lease alone)
    [[ ${1#ui/} == *[![:space:]]* ]] || { echo "run.sh: an empty test name" >&2; exit 2; }
    case $1 in
        --packages) packages=$(realpath "${2:?--packages DIR}"); shift 2 ;;
        --keep) keep=1; shift ;;
        -h|--help) sed -n '2,/^set /{/^#/p}' "$0"; exit 0 ;;
        -*) echo "run.sh: unknown option $1" >&2; exit 2 ;;
        ui|ui/*) ui+=("$1"); shift ;;
        *) tests+=("$1"); shift ;;
    esac
done
if (( ! ${#tests[@]} && ! ${#ui[@]} )); then
    for t in "$REPO"/tests/e2e/test_*.py; do t=${t##*/}; tests+=("${t%.py}"); done
    ui=(ui)
fi

[[ $EUID -ne 0 ]] || die "run it as yourself, not root"
# nothing asks anything: a program that read the terminal from the background would stop there, and
# this with it, at the first key somebody presses
exec </dev/null
for t in git ssh ssh-keygen scp curl gpg python3 setpriv flock; do command -v "$t" >/dev/null || die "no $t"; done
QEMU=$(command -v qemu-system-x86_64) || die "no qemu-system-x86_64"
# the qemu-img that came with it: an Android SDK puts an old one first in PATH
QEMU_IMG=$(dirname "$QEMU")/qemu-img
[[ -x $QEMU_IMG ]] || die "no $QEMU_IMG"
[[ -r /dev/kvm && -w /dev/kvm ]] || die "$(id -un) may not open /dev/kvm"
if [[ -n $packages ]]; then
    # (from inside: a [ in its name would be part of the pattern)
    (cd "$packages" && compgen -G "hyprseat-compositor*.pkg.tar.zst") >/dev/null ||
        die "no hyprseat-compositor package in $packages"
fi

# --- this run --------------------------------------------------------------------------------------
# All it makes is under $run, and what is kept for the next runs is moved from there once it is
# whole and right: runs at the same time do not meet.
mkdir -p "$VM_DIR/runs"
# all of a run but its logs; its lock last, which says that there may be something left
clean() { find "$1" -mindepth 1 -maxdepth 1 ! -name logs ! -name lock -exec rm -r {} + && rm -f "$1/lock"; }
# what was killed could not: nobody holds its lock any more
for left in "$VM_DIR"/runs/*/lock; do
    [[ ! -e $left ]] || (flock -n 9 || exit 0; clean "${left%/lock}") 9<"$left" || true
done
run=$(mktemp -d "$VM_DIR/runs/$(date +%Y%m%d-%H%M%S)-XXX")
# held for as long as this lives, and what it started: the lock has its name once it is
exec {held}>"$run/lock.new"
flock "$held"
mv "$run/lock.new" "$run/lock"
logs=$run/logs
mkdir "$logs"
say "logs in $logs"
qemu="" doing="getting the image"
finish() {
    trap '' INT TERM HUP # a second Ctrl-C would leave it half done
    set +e
    [[ -z $qemu ]] || { kill "$qemu" && wait "$qemu"; } 2>/dev/null
    [[ -e $logs/summary.md ]] || echo "The tests did not run: it ended while $doing." >"$logs/summary.md"
    clean "$run"
}
trap finish EXIT

# --- the image, downloaded when there is a newer one: its checksum, and its signature -------------
image=$VM_DIR/image/${IMAGE_URL##*/}
fetch() { # <url> <file> <curl's options>; it ends with this script, however this ends
    setpriv --pdeathsig TERM \
        curl -fL --retry 5 --retry-connrefused --connect-timeout 20 --speed-time 30 "${@:3}" -o "$2" "$1"
}
fetch "$IMAGE_URL.SHA256" "$run/image.SHA256" -sS
sum=$(cut -d' ' -f1 "$run/image.SHA256")
intact() { [[ -f $1 && $(sha256sum <"$1") == "$sum "* ]]; }
if ! intact "$image"; then
    say "downloading ${IMAGE_URL##*/}"
    # a bar for a person, nothing in a log
    if [[ -t 2 ]]; then fetch "$IMAGE_URL" "$run/image" -#; else fetch "$IMAGE_URL" "$run/image" -sS; fi
    intact "$run/image" || die "the image is not what $IMAGE_URL.SHA256 says"
    fetch "$IMAGE_URL.sig" "$run/image.sig" -sS
    mkdir -m 700 "$run/gnupg"
    GPG=(gpg --homedir "$run/gnupg" --batch --quiet --no-autostart) # no agent: there is no secret here
    for url in "${IMAGE_KEY_URLS[@]}"; do
        if fetch "$url" "$run/image.key" -sS; then "${GPG[@]}" --import "$run/image.key" 2>>"$logs/image.log" || true; fi
    done
    "${GPG[@]}" --status-fd 1 --verify "$run/image.sig" "$run/image" 2>>"$logs/image.log" |
        awk -v key="$IMAGE_KEY" '$2 == "GOODSIG" {good = 1} $2 == "VALIDSIG" && $NF == key {ours = 1} END {exit !(good && ours)}' ||
        die "the image is not signed by $IMAGE_KEY ($logs/image.log)"
    mkdir -p "$VM_DIR/image"
    mv "$run/image" "$image"
fi

# --- the VM ----------------------------------------------------------------------------------------
ssh-keygen -q -t ed25519 -N "" -C hyprseat-e2e -f "$run/key"
# the VM's own key is made here too: whatever else answers on its port is not the VM
ssh-keygen -q -t ed25519 -N "" -C hyprseat-e2e-vm -f "$run/host"
mkdir "$run/seed"
cat >"$run/seed/meta-data" <<META
instance-id: hyprseat-e2e-${run##*/}
local-hostname: hyprseat-e2e
META
cat >"$run/seed/user-data" <<DATA
#cloud-config
users:
  - name: $VM_USER
    gecos: Hyprseat end-to-end tests
    shell: /bin/bash
    sudo: ALL=(ALL) NOPASSWD:ALL
    lock_passwd: true
    ssh_authorized_keys:
      - $(cat "$run/key.pub")
ssh_pwauth: false
ssh_keys:
  ed25519_private: |
$(sed 's/^/    /' "$run/host")
  ed25519_public: $(cat "$run/host.pub")
bootcmd:
  # the clock is this computer's: half a minute waiting for a time server, at each boot
  - [systemctl, mask, --now, systemd-time-wait-sync.service]
write_files:
  - path: /etc/hyprseat-e2e-vm
    content: "made by tests/e2e/vm/run.sh: a throwaway VM for Hyprseat's end-to-end tests\n"
DATA
"$QEMU_IMG" create -q -f qcow2 -F qcow2 -b "$image" "$run/disk.qcow2" 40G
port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
echo "[127.0.0.1]:$port $(cat "$run/host.pub")" >"$run/known_hosts"

# (a path as ssh reads it in an option: in quotes, and a % twice)
in_run() { printf '"%s/%s"' "${run//%/%%}" "$1"; }
SSH=(-F /dev/null -o IdentityFile="$(in_run key)" -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes
     -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$(in_run known_hosts)" -o LogLevel=ERROR
     -o ConnectTimeout=10 -o ServerAliveInterval=15 -o ServerAliveCountMax=20)
vm() { ssh "${SSH[@]}" -p "$port" "$VM_USER@127.0.0.1" "$@"; }
# to ask whether it is up: a reboot can leave a connection waiting for an answer for five minutes
now() { timeout -k 5 15 ssh "${SSH[@]}" -p "$port" "$VM_USER@127.0.0.1" "$@"; }
to_vm() { scp -q "${SSH[@]}" -P "$port" "$1" "$VM_USER@127.0.0.1:$2"; }
from_vm() { scp -q "${SSH[@]}" -P "$port" "$VM_USER@127.0.0.1:$1" "$2"; }

step() { # <log> <what> <remote command>
    doing=$2
    say "$doing"
    vm "$3" >>"$logs/$1" 2>&1 || { tail -n 30 "$logs/$1" >&2; die "$doing failed ($logs/$1)"; }
}

wait_ssh() {
    local deadline=$(( SECONDS + 300 ))
    until now true 2>/dev/null; do
        kill -0 "$qemu" 2>/dev/null || { cat "$logs/qemu.log" >&2; die "the VM ended ($logs/console.log)"; }
        (( SECONDS < deadline )) || die "no SSH into the VM ($logs/console.log)"
        sleep 2
    done
    # cloud-init has made the account's sudo and the marker, and the boot is over
    vm 'timeout 300 sh -c "cloud-init status --wait; systemctl is-system-running --wait"' >/dev/null 2>&1 || true
}

# No graphics card: its outputs would take the names the tests' virtual ones have (Virtual-1). It
# ends with this script, however this ends. The names are relative: a comma in a path would end it.
doing="booting the VM"
say "$doing ($CPUS CPUs, $MEMORY)"
(cd "$run" && exec setpriv --pdeathsig TERM \
    "$QEMU" -name hyprseat-e2e -machine q35,accel=kvm -cpu host -smp "$CPUS" -m "$MEMORY" \
    -nodefaults -display none -serial file:logs/console.log -device virtio-rng-pci \
    -drive if=virtio,file=disk.qcow2,format=qcow2,discard=unmap \
    -drive if=virtio,driver=vvfat,dir=seed,label=cidata,read-only=on \
    -netdev "user,id=net0,ipv6=off,hostfwd=tcp:127.0.0.1:$port-:22" -device virtio-net-pci,netdev=net0,romfile= \
    </dev/null >logs/qemu.log 2>&1) &
qemu=$!
wait_ssh
rm "$run/disk.qcow2" # QEMU has it open: gone with it, even if this script is killed

doing="copying the tree" # what git has or would add, less what was deleted
comm -z23 <(git -C "$REPO" ls-files -z --cached --others --exclude-standard | sort -zu) \
          <(git -C "$REPO" ls-files -z --deleted | sort -zu) |
    tar -C "$REPO" --null -T - -czf - | vm 'mkdir hyprseat && tar -C hyprseat -xzf -'
provision='sudo bash hyprseat/tests/e2e/vm/provision.sh'

step provision.log "installing packages (pacman -Syu)" "$provision packages"
# shellcheck disable=SC2016 # the VM's kernel, not this one
if ! vm 'test -d "/usr/lib/modules/$(uname -r)/kernel"'; then
    doing="booting the upgraded kernel"
    say "$doing"
    before=$(vm cat /proc/sys/kernel/random/boot_id)
    now sudo systemctl reboot >/dev/null 2>&1 || true
    for (( i = 0; i < 100; i++ )); do
        after=$(now cat /proc/sys/kernel/random/boot_id 2>/dev/null) && [[ $after != "$before" ]] && break
        sleep 2
    done
    wait_ssh
fi
step provision.log "making the accounts and the configuration" "$provision system"

if [[ -n $packages ]]; then
    vm mkdir packages
    for p in "$packages"/hyprseat-compositor*.pkg.tar.zst; do [[ ${p##*/} == *-debug-* ]] || to_vm "$p" packages/; done
    step provision.log "installing the compositor of $packages" "$provision compositor packages packages"
else
    # the compositor of these patches and pinned releases (the build script names them): those that are
    # in the VM, the tree may have changed since
    key=$(vm 'LC_ALL=C; cd hyprseat && cat patches/{aquamarine,hyprland}/*.patch scripts/build-compositor.sh | sha256sum' |
        cut -c1-16)
    kept=$VM_DIR/compositor/$key.tar.zst
    if [[ -f $kept ]] && to_vm "$kept" compositor.tar.zst &&
        vm "$provision compositor tarball compositor.tar.zst" >>"$logs/provision.log" 2>&1; then
        say "installed the compositor built before ($kept)"
    else
        step compositor.log "building the compositor (scripts/build-compositor.sh)" "$provision compositor build compositor.tar.zst"
        from_vm compositor.tar.zst "$run/compositor.tar.zst"
        mkdir -p "$VM_DIR/compositor"
        mv "$run/compositor.tar.zst" "$kept"
    fi
fi
step build.log "building Hyprseat (cargo build)" "$provision build"
step provision.log "plugging the virtual devices (VKMS, USB gadgets, uhid)" "$provision devices"

# --- the tests ------------------------------------------------------------------------------------
status=0 start=$SECONDS
touch "$logs/e2e.log" "$logs/ui.log"
if (( ${#tests[@]} )); then
    doing="running scripts/e2e.sh"
    say "scripts/e2e.sh ${tests[*]}"
    # stopped, they end after the test they are at: 5 minutes at most, and one to clean up (run.py)
    vm "cd hyprseat && sudo HYPRSEAT_HYPRLAND=/opt/hyprseat/bin/Hyprland HYPRSEAT_HYPRCTL=/opt/hyprseat/bin/hyprctl" \
        "timeout -s INT -k 7m $TESTS_TIME scripts/e2e.sh ${tests[*]} 2>&1" |
        tee "$logs/e2e.log" || status=$?
fi
if (( ${#ui[@]} )); then
    doing="running tests/ui/test.sh"
    files=() # none: every one
    for t in "${ui[@]}"; do
        if [[ $t == ui ]]; then files=(); break; fi
        files+=("${t#ui/}")
    done
    say "tests/ui/test.sh ${files[*]}"
    code=0
    vm "cd hyprseat && HYPRSEAT_UI_OUT=ui timeout -k 1m 20m tests/ui/test.sh ${files[*]} 2>&1" |
        tee "$logs/ui.log" || code=$?
    (( status )) || status=$code
fi
took=$(( SECONDS - start ))

# what to look at afterwards: the journal, the directories failing tests leave in /tmp, and pictures
# of the interface where it was not as it should
vm 'sudo journalctl -b --no-pager -o short-monotonic' >"$logs/journal.txt" || true
if vm 'compgen -G "/tmp/hs-*" >/dev/null'; then
    vm 'cd /tmp && sudo tar --warning=no-file-ignored -czf - hs-*' >"$logs/kept.tar.gz" || true
fi
if vm '[ -d hyprseat/ui ]'; then vm 'tar -C hyprseat -czf - ui' >"$logs/ui.tar.gz" || true; fi

# run.py's counts: one line for each of its runs (test_lease as the user, the rest as root, each of
# the interface's files)
read -r passed failed skipped < <(
    awk '/^e2e: [0-9]+ passed, / {p += $2; f += $4; s += $6} END {print p + 0, f + 0, s + 0}' \
        "$logs/e2e.log" "$logs/ui.log")
{
    echo "**$passed passed, $failed failed, $skipped skipped** in $((took / 60)) min $((took % 60)) s: \`${tests[*]} ${ui[*]}\`"
    echo
    if (( status == 124 || status == 137 )); then
        echo "- stopped: it took too long"
    elif (( status && ! failed )); then
        echo "- ended with status $status"
    fi
    sed -nE 's/^e2e: (failed|skipped) /- \1 /p' "$logs/e2e.log" "$logs/ui.log"
    # shellcheck disable=SC2016 # the VM's kernel, not this one
    vm 'echo "- on Linux $(uname -r)"; sed "s/^/- with /" /opt/hyprseat/share/hyprseat/versions' || true
} >"$logs/summary.md"
say "$(sed -n 1p "$logs/summary.md")"
# e2e.sh is content with tests skipped for what a computer lacks; here nothing is lacking
(( status )) || (( passed && ! failed && ! skipped )) || status=1

if [[ -n $keep ]]; then
    say "the VM is up until 'sudo poweroff' in it, or an interrupt here:"
    printf '%q ' ssh "${SSH[@]}" -p "$port" "$VM_USER@127.0.0.1"
    echo
    wait "$qemu" || true
fi
exit "$status"
}
