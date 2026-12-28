#!/usr/bin/env bash
# Disposable, isolated, user-managed Ubuntu VM. No host privilege is required.
set -euo pipefail
umask 077
mode=${1:?use boot, ssh, stop, or cleanup}
directory=${2:?provide the qualification directory}
work=$(realpath -e -- "$directory")
name=nut-guardian-qualification-031
port=25231
base="$work/noble-server-cloudimg-amd64.img"
overlay="$work/guardian-overlay.qcow2"
pidfile="$work/guardian.pid"
[[ ${work##*/} == .nut-guardian-vm-031.* && -O $work && ! -L $directory ]]
shift 2

running() {
    local pid
    [[ -f $pidfile ]] || return 1
    read -r pid < "$pidfile"
    [[ $pid =~ ^[0-9]+$ && -r /proc/$pid/cmdline ]] || return 1
    tr '\0' '\n' < "/proc/$pid/cmdline" | awk -v guest="$name" -v disk="$overlay" '
        $0==guest {name_seen=1}
        index($0, "file=" disk ",")==1 {disk_seen=1}
        END {exit !(name_seen&&disk_seen)}
    '
}

guest_ssh() {
    ssh -o BatchMode=yes -o IdentitiesOnly=yes -o ConnectTimeout=4 \
        -o StrictHostKeyChecking=accept-new -o "UserKnownHostsFile=$work/known-hosts" \
        -p "$port" -i "$work/guest-key" fixture@127.0.0.1 "$@"
}

case "$mode" in
    boot)
        if running; then echo "Qualification VM is already running" >&2; exit 1; fi
        if [[ ! -e $overlay ]]; then
            test -f "$base"
            qemu-img create -q -f qcow2 -F qcow2 -b "$base" "$overlay"
            ssh-keygen -q -t ed25519 -N '' -f "$work/guest-key"
            mkdir "$work/seed"
            {
                printf '#cloud-config\nhostname: %s\nmanage_etc_hosts: true\nssh_pwauth: false\n' "$name"
                printf 'users:\n  - name: fixture\n    sudo: "ALL=(ALL) NOPASSWD:ALL"\n'
                printf '    shell: /bin/bash\n    lock_passwd: true\n    ssh_authorized_keys:\n      - '
                cat "$work/guest-key.pub"
                printf 'write_files:\n  - path: /etc/guardian-vm-marker\n    content: %s\n' "$name"
            } > "$work/seed/user-data"
            printf 'instance-id: %s\nlocal-hostname: %s\n' "$name" "$name" > "$work/seed/meta-data"
            xorriso -as mkisofs -quiet -V cidata -J -r -o "$work/seed.iso" "$work/seed"
        fi
        qemu-system-x86_64 -name "$name" -machine q35,accel=kvm -cpu host -m 1536 -smp 2 \
            -drive "file=$overlay,if=virtio,format=qcow2" \
            -drive "file=$work/seed.iso,media=cdrom,readonly=on" \
            -netdev "user,id=isolated,restrict=on,hostfwd=tcp:127.0.0.1:$port-:22" \
            -device virtio-net-pci,netdev=isolated -display none -monitor none \
            -serial "file:$work/serial.log" -pidfile "$pidfile" -daemonize
        ;;
    ssh)
        running
        guest_ssh "$@"
        ;;
    stop)
        if running; then
            guest_ssh "test \$(hostname) = $name && grep -Fxq $name /etc/guardian-vm-marker && sudo systemctl poweroff" || true
            for _ in $(seq 1 25); do running || exit 0; sleep 1; done
            if running; then
                kill -TERM "$(<"$pidfile")"
                for _ in $(seq 1 8); do running || exit 0; sleep 1; done
                echo "Qualification VM did not stop; retaining its disks" >&2
                exit 1
            fi
        fi
        ;;
    cleanup)
        if running; then echo "Stop the qualification VM before cleanup" >&2; exit 1; fi
        for image in "$overlay" "$base"; do
            if [[ -L $image ]]; then echo "Refusing symlink image: $image" >&2; exit 1; fi
            if [[ -f $image ]]; then
                if command -v fuser >/dev/null && fuser -s "$image"; then
                    echo "Image is still open: $image" >&2; exit 1
                fi
                qemu-img info --output=json "$image"
            fi
        done
        # The private run owns both the independent base and its only overlay.
        # Compare backing names before deleting. Never follow or delete an external backing file.
        if [[ -f $overlay ]]; then
            qemu-img info --output=json "$overlay" | python3 -c 'import json,sys; assert json.load(sys.stdin)["full-backing-filename"] == sys.argv[1]' "$base"
        fi
        if [[ -f $base ]]; then
            qemu-img info --output=json "$base" | python3 -c 'import json,sys; assert "backing-filename" not in json.load(sys.stdin)'
        fi
        rm -f -- "$overlay" "$base" "$work/seed.iso" "$work/guest-key" "$work/guest-key.pub" \
            "$work/known-hosts" "$work/SHA256SUMS" "$pidfile" "$work/seed/user-data" "$work/seed/meta-data"
        if [[ -d $work/seed ]]; then rmdir -- "$work/seed"; fi
        ;;
    *) echo "Use boot, ssh, stop, or cleanup" >&2; exit 2 ;;
esac
