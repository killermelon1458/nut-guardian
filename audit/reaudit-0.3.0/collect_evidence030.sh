#!/usr/bin/env bash
# Read-only Obtuse deployment evidence for the 0.3.0 verification. Changes nothing.
set -u
unset CDPATH
app="$HOME/.local/libexec/nut-guardian/nut-guardian"
echo "date: $(date -Is)"; echo "boot_id: $(cat /proc/sys/kernel/random/boot_id)"
sha256sum "$app" "$HOME/.config/nut-guardian/guardian.toml"
systemctl --user show nut-guardian.service -p MainPID -p NRestarts -p ActiveState -p StatusText -p ActiveEnterTimestamp
"$app" --runtime "$XDG_RUNTIME_DIR/nut-guardian" status --json | python3 -c 'import json,sys; s=json.load(sys.stdin); print(json.dumps({k:s.get(k) for k in ["mode","communication_healthy","profile_fallback","protection","capabilities","action_failures","durability"]}))'
echo "nut-monitor: $(systemctl is-active nut-monitor.service) / $(systemctl is-enabled nut-monitor.service 2>&1)"
for u in nut-guardian.service nut-guardian-broker.socket nut-guardian-broker-trial.socket nut-guardian-broker-trial-client.service; do echo "system $u: $(systemctl is-enabled $u 2>&1)"; done
getent passwd nut-guardian || echo "account nut-guardian: absent"
ls -ld /run/nut-guardian-broker 2>&1
echo "linger: $(loginctl show-user "$USER" -p Linger 2>&1)"
systemctl --version | head -1; pkcheck --version 2>&1 | head -1
