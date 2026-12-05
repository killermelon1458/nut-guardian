#!/usr/bin/env bash
set -euo pipefail
umask 077

repo=$(builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." >/dev/null && builtin pwd -P)
scope=user
mode=dry_run
replace_profile=false
user_host_binary=/usr/local/libexec/nut-guardian/nut-guardian
binary="$repo/target/release/nut-guardian"
profile="$repo/config/example.toml"
usage() {
    echo "Usage: $0 [--user|--system] [--binary FILE] [--profile FILE] [--replace-profile] [--mode dry_run|observation|host_shutdown]"
}
while (($#)); do
    case "$1" in
        --user|--system) scope=${1#--}; shift ;;
        --binary) binary=${2:?missing binary}; shift 2 ;;
        --profile) profile=${2:?missing profile}; shift 2 ;;
        --replace-profile) replace_profile=true; shift ;;
        --mode) mode=${2:?missing mode}; shift 2 ;;
        --fallback-profile) echo "Automatic profile substitution was removed" >&2; exit 2 ;;
        --help) usage; exit ;;
        *) usage >&2; exit 2 ;;
    esac
done
[[ $EUID -ne 0 ]] || { echo "Run this installer as the operator. It invokes sudo for system changes." >&2; exit 1; }
for command in install mktemp flock readlink systemctl cmp; do command -v "$command" >/dev/null; done
binary=$(readlink -f -- "$binary")
profile=$(readlink -f -- "$profile")
[[ -x $binary && -f $profile ]] || { echo "Missing release binary or profile" >&2; exit 1; }
case "$mode" in
    dry_run) validation=--initial ;;
    observation) validation=--observation ;;
    host_shutdown)
        if [[ $scope == user ]]; then
            [[ $(id -un) == obtuse ]] || { echo "The user host broker is scoped to Obtuse." >&2; exit 1; }
            [[ -f $user_host_binary && ! -L $user_host_binary ]] &&
                cmp -s "$binary" "$user_host_binary" ||
                { echo "Install the reviewed release as the root-owned broker binary before activating user host mode." >&2; exit 1; }
        fi
        validation=--host-deployment
        ;;
    *) echo "Unsupported deployment mode: $mode" >&2; exit 2 ;;
esac
"$binary" --config "$profile" validate
if [[ $scope == user ]]; then opposite=(systemctl --system); else opposite=(systemctl --user); fi
opposite_state=$("${opposite[@]}" show nut-guardian.service -p ActiveState -p UnitFileState --value 2>/dev/null || true)
if grep -Eq '^(active|activating|reloading|deactivating|enabled|enabled-runtime)$' <<< "$opposite_state"; then
    echo "The other Guardian scope is active or enabled. Use deploy/migrate.sh to change scope." >&2
    exit 1
fi
if [[ $scope == user ]]; then
    service_dir="$HOME/.config/systemd/user"
    config_dir="$HOME/.config/nut-guardian"
    binary_dir="$HOME/.local/libexec/nut-guardian"
    backup_dir="$HOME/.local/state/nut-guardian-installer"
    state_dir="$HOME/.local/state/nut-guardian"
    runtime_dir="${XDG_RUNTIME_DIR:?systemd user runtime unavailable}/nut-guardian"
    systemctl_cmd=(systemctl --user)
    root=()
    as_service=()
    unit="$repo/deploy/nut-guardian-user.service"
    mkdir -p -- "$service_dir" "$config_dir" "$binary_dir" "$backup_dir"
else
    command -v sudo >/dev/null
    command -v useradd >/dev/null
    if ! sudo -n true; then sudo -v; fi
    service_dir=/etc/systemd/system
    config_dir=/etc/nut-guardian
    binary_dir=/usr/local/libexec/nut-guardian
    backup_dir=/var/backups/nut-guardian
    state_dir=/var/lib/nut-guardian
    runtime_dir=/run/nut-guardian
    if $replace_profile; then echo "--replace-profile is limited to user-service transitions." >&2; exit 2; fi
    systemctl_cmd=(sudo systemctl)
    root=(sudo)
    as_service=(sudo -u nut-guardian)
    unit="$repo/deploy/nut-guardian.service"
    if ! getent passwd nut-guardian >/dev/null; then
        sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin nut-guardian
    fi
    sudo install -d -o root -g root -m 0755 "$binary_dir"
    sudo install -d -o root -g nut-guardian -m 0750 "$config_dir"
    sudo install -d -o root -g root -m 0700 "$backup_dir"
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
lockfile="${XDG_RUNTIME_DIR:-$HOME}/nut-guardian-installer.lock"
exec 9>"$lockfile"
flock -n 9 || { echo "Another installer is running" >&2; exit 1; }

config="$config_dir/guardian.toml"
installed_binary="$binary_dir/nut-guardian"
installed_unit="$service_dir/nut-guardian.service"
declare -a targets=("$installed_binary" "$installed_unit")
declare -a inputs=(binary unit) modes=(0755 0644)
# Install optional adapters and operational references with the same ownership,
# backups and rollback as the executable. These adapters are inactive by default.
assets=(tools/notify.py tools/notify_socket.py tools/correlate.py tools/measure.py hooks/demo.sh README.md docs/CONFIGURATION.md docs/SECURITY.md docs/ARCHITECTURE.md docs/OPERATIONS.md docs/SHUTDOWN.md docs/RECOVERY.md docs/BEEPER.md docs/LOAD-INVESTIGATION.md docs/OWNER-QUALIFICATION.md docs/OBTUSE-NOTIFICATIONS.md docs/OBTUSE-USER-SHUTDOWN.md docs/VM-QUALIFICATION-0.3.1.md docs/PHYSICAL-QUALIFICATION-0.3.2.md)
"${root[@]}" install -d -m 0755 "$binary_dir/docs"
for input in "${assets[@]}"; do
    basename=${input##*/}
    if [[ $input == docs/* ]]; then targets+=("$binary_dir/docs/$basename")
    else targets+=("$binary_dir/$basename"); fi
    inputs+=("$basename")
    case "$input" in *.sh|*.py) modes+=(0755);; *) modes+=(0644);; esac
    install -m 0644 -- "$repo/$input" "$work/$basename"
done

# Keep all privileged operations in fixed destinations. Stage a stable copy of
# caller-owned artifacts before any privileged install, and never run them as root.
install -m 0755 -- "$binary" "$work/binary"
install -m 0644 -- "$unit" "$work/unit"
if [[ $scope == user && $mode == host_shutdown ]]; then
    sed -i "s|^ExecStart=%h/.local/libexec/nut-guardian/nut-guardian |ExecStart=$user_host_binary |" "$work/unit"
    grep -q "^ExecStart=$user_host_binary " "$work/unit"
fi
install -m 0600 -- "$profile" "$work/profile"
if [[ $scope == system ]]; then
    chmod 0711 "$work"
    sudo chgrp nut-guardian "$work/profile"
    chmod 0640 "$work/profile"
fi

if "${root[@]}" test -L "$config"; then
    echo "Refusing symlink configuration $config" >&2
    exit 1
fi
selected="$work/profile"
if $replace_profile; then
    # Keep the current operator profile unless an explicit same-scope
    # cutover is requested during fresh, online and uncommitted monitoring.
    command -v python3 >/dev/null
    test -f "$config"
    if ! systemctl --user is-active --quiet nut-guardian.service ||
        ! "$installed_binary" --runtime "$runtime_dir" status --json | python3 -c '
import json, sys
s = json.load(sys.stdin)
sys.exit(0 if s["power"] == "online" and s["communication_healthy"]
         and not s["state"]["committed"] and s["phase"] == "normal"
         and not s["state"]["uncertain_start"] else 1)
'; then
        echo "Refusing to replace the profile without online, normal, uncommitted monitoring." >&2
        exit 1
    fi
elif "${root[@]}" test -e "$config"; then
    selected="$config"
fi
# The currently effective profile and all privileged prerequisites are checked
# under the final identity before replacing the installed executable or unit.
"${as_service[@]}" "$work/binary" --config "$selected" validate "$validation"
"${as_service[@]}" "$work/binary" --config "$selected" telemetry >/dev/null
if [[ $mode == host_shutdown ]]; then
    command -v python3 >/dev/null
    # Historical harmless-trial evidence is an owner qualification gate.
    # Only current prerequisites and the actual service health gate the install.
fi

backup=$("${root[@]}" mktemp -d "$backup_dir/backup.XXXXXXXX")
check_target() {
    if "${root[@]}" test -L "$1"; then
        echo "Refusing symlink installation target $1" >&2
        exit 1
    fi
    if "${root[@]}" test -f "$1"; then
        "${root[@]}" cp -p -- "$1" "$backup/$2"
    elif "${root[@]}" test -e "$1"; then
        echo "Invalid installation target $1" >&2
        exit 1
    fi
}
for i in "${!targets[@]}"; do check_target "${targets[i]}" "${inputs[i]}"; done
check_target "$config" guardian.toml
check_target "$state_dir/state.json" state.json
check_target "$state_dir/state.backup.json" state.backup.json
check_target "$state_dir/initialized" initialized

replace() {
    local input=$1 output=$2 mode=$3
    shift 3
    local stage
    stage=$("${root[@]}" mktemp "${output}.new.XXXXXXXX")
    "${root[@]}" install -m "$mode" "$@" -- "$input" "$stage"
    "${root[@]}" mv -fT -- "$stage" "$output"
}

previously_active=false
if "${systemctl_cmd[@]}" is-active --quiet nut-guardian.service; then previously_active=true; fi
previously_enabled=false
if "${systemctl_cmd[@]}" is-enabled --quiet nut-guardian.service; then previously_enabled=true; fi
rollback() {
    local status=$?
    trap - ERR
    echo "Installation failed. Restoring binary and unit from $backup" >&2
    "${systemctl_cmd[@]}" stop nut-guardian.service || true
    if ! $previously_enabled; then "${systemctl_cmd[@]}" disable nut-guardian.service || true; fi
    for i in "${!targets[@]}"; do
        if "${root[@]}" test -f "$backup/${inputs[i]}"; then
            replace "$backup/${inputs[i]}" "${targets[i]}" "${modes[i]}"
        else
            "${root[@]}" rm -f -- "${targets[i]}"
        fi
    done
    if $replace_profile; then replace "$backup/guardian.toml" "$config" 0600; fi
    # The v1 wire format is backward readable. Keep the most recent runtime
    # safety evidence while also retaining the pre-upgrade copies in the backup.
    "${systemctl_cmd[@]}" daemon-reload || true
    if $previously_active; then "${systemctl_cmd[@]}" start nut-guardian.service || true; fi
    echo "Operator configuration, state and logs retained." >&2
    exit "$status"
}
trap rollback ERR

if $replace_profile || ! "${root[@]}" test -e "$config"; then
    if [[ $scope == system ]]; then replace "$work/profile" "$config" 0640 -o root -g nut-guardian
    else replace "$work/profile" "$config" 0600; fi
fi
for i in "${!targets[@]}"; do replace "$work/${inputs[i]}" "${targets[i]}" "${modes[i]}"; done
"${as_service[@]}" "$installed_binary" --config "$config" validate "$validation"
"${as_service[@]}" "$installed_binary" --config "$config" telemetry >/dev/null
"${systemctl_cmd[@]}" daemon-reload
"${systemctl_cmd[@]}" enable nut-guardian.service
"${systemctl_cmd[@]}" restart nut-guardian.service
for ((attempt=0; attempt<15; attempt++)); do
    if "${systemctl_cmd[@]}" is-active --quiet nut-guardian.service &&
        status=$("${as_service[@]}" "$installed_binary" --runtime "$runtime_dir" status --json 2>/dev/null) &&
        [[ $status == *'"communication_healthy":true'* && $status == *'"profile_fallback":false'* ]] &&
        { [[ $mode != host_shutdown ]] || printf '%s' "$status" | python3 -c '
import json, sys
s = json.load(sys.stdin)
capabilities = s["capabilities"]
sys.exit(0 if capabilities["host_shutdown"]["effective"] == "live" and
         all(c["requested"] != "live" or c["effective"] == "live"
             for c in capabilities.values()) else 1)'; }; then
        trap - ERR
        echo "Installed and verified NUT Guardian ($mode, $scope systemd). Backup: $backup"
        exit 0
    fi
    sleep 1
done
echo "Guardian startup or requested live capability verification did not succeed" >&2
false
