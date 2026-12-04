#!/usr/bin/env bash
# Transactionally switch the existing operator's Guardian service scope.
set -euo pipefail
umask 077
repo=$(builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
direction=${1:?usage: migrate.sh to-system|to-user PROFILE MODE}
profile=$(realpath -e -- "${2:?supply the reviewed target profile}")
mode=${3:-observation}
[[ $EUID != 0 ]]
[[ $mode == observation || $mode == dry_run || $mode == host_shutdown ]]
[[ $direction != to-user || $mode != host_shutdown ]]
if ! sudo -n true; then sudo -v; fi
runtime=${XDG_RUNTIME_DIR:-/run/user/$UID}
exec 9>"$runtime/nut-guardian-migration.lock"
flock -n 9
unit=nut-guardian.service
binary="$repo/target/release/nut-guardian"
backup_root="$HOME/.local/state/nut-guardian-migrations"
mkdir -p "$backup_root"
backup=$(mktemp -d "$backup_root/backup.XXXXXXXX")
u_config="$HOME/.config/nut-guardian/guardian.toml"
u_state="$HOME/.local/state/nut-guardian"
s_config=/etc/nut-guardian/guardian.toml
s_state=/var/lib/nut-guardian
if [[ $direction == to-system ]]; then
    from=(systemctl --user) to=(sudo systemctl --system)
    from_root=() to_root=(sudo) as_target=(sudo -u nut-guardian)
    from_cfg="$u_config" to_cfg="$s_config" from_state="$u_state" to_state="$s_state"
    from_run="$runtime/nut-guardian" to_run=/run/nut-guardian
    from_app="$HOME/.local/libexec/nut-guardian/nut-guardian"
    state_owner=(-o nut-guardian -g nut-guardian) scope=--system
    if ! getent passwd nut-guardian >/dev/null; then
        sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin nut-guardian
    fi
elif [[ $direction == to-user ]]; then
    from=(sudo systemctl --system) to=(systemctl --user)
    from_root=(sudo) to_root=() as_target=()
    from_cfg="$s_config" to_cfg="$u_config" from_state="$s_state" to_state="$u_state"
    from_run=/run/nut-guardian to_run="$runtime/nut-guardian"
    from_app=/usr/local/libexec/nut-guardian/nut-guardian
    state_owner=() scope=--user
else
    echo "Invalid migration direction" >&2; exit 2
fi
"${from[@]}" is-active --quiet "$unit"
if "${to[@]}" is-active --quiet "$unit" || "${to[@]}" is-enabled --quiet "$unit"; then
    echo "Target service is already active or enabled" >&2; exit 1
fi
src_enabled=no
if "${from[@]}" is-enabled --quiet "$unit"; then src_enabled=yes; fi
"${from_root[@]}" cat "$from_cfg" > "$backup/source.config"
if "${to_root[@]}" test -f "$to_cfg"; then
    "${to_root[@]}" cat "$to_cfg" > "$backup/target.config"
    cmp "$profile" "$backup/target.config" || { echo "Existing target config differs; review it explicitly before migration" >&2; exit 1; }
fi
install -m 0600 "$profile" "$backup/selected.config"
python3 - "$backup/source.config" "$backup/selected.config" <<'PY'
import sys,tomllib
a,b=(tomllib.load(open(p,"rb")) for p in sys.argv[1:])
assert (a["server"],a["ups"])==(b["server"],b["ups"]), "source and target UPS differ"
PY
case "$mode" in
    host_shutdown) validator=--host-deployment ;;
    observation) validator=--observation ;;
    dry_run) validator=--initial ;;
esac
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
chmod 0711 "$stage"
install -m 0755 "$binary" "$stage/nut-guardian"
install -m 0600 "$profile" "$stage/target.toml"
if [[ $direction == to-system ]]; then
    sudo chgrp nut-guardian "$stage/target.toml"
    chmod 0640 "$stage/target.toml"
fi
"${as_target[@]}" "$stage/nut-guardian" --config "$stage/target.toml" validate "$validator"
"${as_target[@]}" "$stage/nut-guardian" --config "$stage/target.toml" telemetry > "$backup/target.telemetry"
check_source() {
    "${from_root[@]}" "$from_app" --runtime "$from_run" status --json > "$backup/source.status"
    python3 - "$backup/source.status" <<'PY'
import json,sys
s=json.load(open(sys.argv[1]))
st=s["state"]
assert s["communication_healthy"] and s["power"]=="online" and s["phase"]=="normal", "refusing migration during an outage or communication failure"
assert s.get("status_boot_matches",True) and s.get("status_age_ms",0)<=7000
assert not st["committed"] and not st["preparation"] and not st.get("notifications")
PY
}
check_source
for file in state.json state.backup.json initialized; do
    if "${to_root[@]}" test -f "$to_state/$file"; then
        "${to_root[@]}" cat "$to_state/$file" > "$backup/target.$file"
    fi
done
for file in safety.json safety-journal.json; do
    if "${to_root[@]}" test -f "$to_run/$file"; then
        "${to_root[@]}" cat "$to_run/$file" > "$backup/target.$file"
    fi
done
rollback() {
    local status=$?
    trap - ERR INT TERM
    "${to[@]}" disable --now "$unit" || true
    for file in state.json state.backup.json initialized safety.json safety-journal.json; do
        local parent="$to_state"
        [[ $file != safety* ]] || parent="$to_run"
        if [[ -e $backup/target.$file ]]; then
            "${to_root[@]}" install -m0600 "${state_owner[@]}" "$backup/target.$file" "$parent/$file" || true
        else
            "${to_root[@]}" rm -f -- "$parent/$file" || true
        fi
    done
    if [[ ! -e $backup/target.config ]]; then "${to_root[@]}" rm -f -- "$to_cfg" || true; fi
    if [[ $src_enabled == yes ]]; then "${from[@]}" enable "$unit" || true; fi
    "${from[@]}" start "$unit" || { echo "Source restart failed; see $backup" >&2; exit 1; }
    echo "Restored source scope after failed migration. Backup: $backup" >&2
    exit "$((status == 0 ? 1 : status))"
}

check_source
trap rollback ERR INT TERM
"${from[@]}" disable --now "$unit"
for entry in "$from_state/state.json" "$from_state/state.backup.json" "$from_run/safety.json" "$from_run/safety-journal.json"; do
    if "${from_root[@]}" test -f "$entry"; then
        "${from_root[@]}" cat "$entry" > "$backup/source.${entry##*/}"
    fi
done
python3 - "$backup" <<'PY'
import json,pathlib,sys
p=pathlib.Path(sys.argv[1])
state=max((json.loads(f.read_text()) for f in p.glob("source.*.json")),
          key=lambda item:item.get("generation",0))
assert state["boot_id"]==pathlib.Path("/proc/sys/kernel/random/boot_id").read_text().strip()
assert state["last_power"]=="online" and not state["committed"] and not state["preparation"] and not state.get("notifications")
(p/"selected.state").write_text(json.dumps(state))
PY
"${to_root[@]}" install -d -m0700 "${state_owner[@]}" "$to_state"
for file in state.json state.backup.json; do
    "${to_root[@]}" install -m0600 "${state_owner[@]}" "$backup/selected.state" "$to_state/$file"
done
# Keep the marker's contents consistent with the durable writer.
if "${from_root[@]}" test -f "$from_state/initialized"; then
    "${from_root[@]}" cat "$from_state/initialized" > "$backup/source.initialized"
    "${to_root[@]}" install -m0600 "${state_owner[@]}" "$backup/source.initialized" "$to_state/initialized"
fi
"${to_root[@]}" install -d -m0700 "${state_owner[@]}" "$to_run"
for file in safety.json safety-journal.json; do
    "${to_root[@]}" install -m0600 "${state_owner[@]}" "$backup/selected.state" "$to_run/$file"
done
"$repo/deploy/install.sh" "$scope" --mode "$mode" --profile "$profile"
"${to[@]}" is-active --quiet "$unit"
if "${from[@]}" is-active --quiet "$unit"; then false; fi
trap - ERR INT TERM
echo "Only the target scope is active. Migration backup: $backup"
