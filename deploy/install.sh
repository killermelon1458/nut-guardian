#!/usr/bin/env bash
set -euo pipefail
umask 077

repo=$(builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." >/dev/null && builtin pwd -P)
scope=user
binary="$repo/target/release/nut-guardian"
profile="$repo/config/example.toml"
usage() {
    echo "Usage: $0 [--user|--system] [--binary FILE] [--profile FILE]"
}
while (($#)); do
    case "$1" in
        --user|--system) scope=${1#--}; shift ;;
        --binary) binary=${2:?missing binary}; shift 2 ;;
        --profile) profile=${2:?missing profile}; shift 2 ;;
        --help) usage; exit ;;
        *) usage >&2; exit 2 ;;
    esac
done
[[ $EUID -ne 0 ]] || { echo "Run this installer as the operator. It invokes sudo for system changes." >&2; exit 1; }
for command in install mktemp flock readlink systemctl cmp; do command -v "$command" >/dev/null; done
binary=$(readlink -f -- "$binary")
profile=$(readlink -f -- "$profile")
[[ -x $binary && -f $profile ]] || { echo "Missing release binary or profile" >&2; exit 1; }
"$binary" --config "$profile" validate --initial
if [[ $scope == user ]]; then
    service_dir="$HOME/.config/systemd/user"
    config_dir="$HOME/.config/nut-guardian"
    binary_dir="$HOME/.local/libexec/nut-guardian"
    backup_dir="$HOME/.local/state/nut-guardian-installer"
    runtime_dir="${XDG_RUNTIME_DIR:?systemd user runtime unavailable}/nut-guardian"
    systemctl_cmd=(systemctl --user)
    root=()
    as_service=()
    unit="$repo/deploy/nut-guardian-user.service"
    mkdir -p -- "$service_dir" "$config_dir" "$binary_dir" "$backup_dir"
else
    command -v sudo >/dev/null
    command -v useradd >/dev/null
    sudo -v
    service_dir=/etc/systemd/system
    config_dir=/etc/nut-guardian
    binary_dir=/usr/local/libexec/nut-guardian
    backup_dir=/var/backups/nut-guardian
    runtime_dir=/run/nut-guardian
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
lockfile="${XDG_RUNTIME_DIR:-$HOME}/nut-guardian-installer-$scope.lock"
exec 9>"$lockfile"
flock -n 9 || { echo "Another installer is running" >&2; exit 1; }

config="$config_dir/guardian.toml"
installed_binary="$binary_dir/nut-guardian"
installed_unit="$service_dir/nut-guardian.service"
declare -a targets=("$installed_binary" "$installed_unit")
declare -a inputs=(binary unit) modes=(0755 0644)
# Install optional adapters and operational references with the same ownership,
# backups and rollback as the executable. These adapters are inactive by default.
assets=(tools/notify.py tools/correlate.py tools/measure.py hooks/demo.sh README.md docs/CONFIGURATION.md docs/ARCHITECTURE.md docs/OPERATIONS.md docs/SHUTDOWN.md docs/RECOVERY.md docs/BEEPER.md docs/LOAD-INVESTIGATION.md)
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
install -m 0600 -- "$profile" "$work/profile"
"$work/binary" --config "$work/profile" validate --initial

if [[ $scope == system ]]; then chmod 0711 "$work"; fi
if "${root[@]}" test -L "$config"; then
    echo "Refusing symlink configuration $config" >&2
    exit 1
fi
if "${root[@]}" test -e "$config"; then
    "${as_service[@]}" "$work/binary" --config "$config" validate --initial 2>/dev/null ||
        { echo "Existing configuration could not be validated by staged binary or service identity" >&2; exit 1; }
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
    "${systemctl_cmd[@]}" daemon-reload || true
    if $previously_active; then "${systemctl_cmd[@]}" start nut-guardian.service || true; fi
    echo "Operator configuration, state and logs retained." >&2
    exit "$status"
}
trap rollback ERR

if ! "${root[@]}" test -e "$config"; then
    if [[ $scope == system ]]; then replace "$work/profile" "$config" 0640 -o root -g nut-guardian
    else replace "$work/profile" "$config" 0600; fi
fi
for i in "${!targets[@]}"; do replace "$work/${inputs[i]}" "${targets[i]}" "${modes[i]}"; done
"${as_service[@]}" "$installed_binary" --config "$config" validate --initial
"${as_service[@]}" "$installed_binary" --config "$config" telemetry >/dev/null
"${systemctl_cmd[@]}" daemon-reload
"${systemctl_cmd[@]}" enable nut-guardian.service
"${systemctl_cmd[@]}" restart nut-guardian.service
for ((attempt=0; attempt<15; attempt++)); do
    if "${systemctl_cmd[@]}" is-active --quiet nut-guardian.service &&
        "${as_service[@]}" "$installed_binary" --runtime "$runtime_dir" status --json 2>/dev/null | grep -q '"communication_healthy":true'; then
        trap - ERR
        echo "Installed and verified dry-run NUT Guardian ($scope systemd). Backup: $backup"
        exit 0
    fi
    sleep 1
done
false
