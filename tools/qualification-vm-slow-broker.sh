#!/usr/bin/env bash
# Guest only. Checks an armed user service against a broker that starts slowly.
# Run after qualification-vm-user-arm.sh with the live broker enabled. The guest
# powers off at the end.
set -euo pipefail
name=nut-guardian-qualification-031
test "$(hostname)" = "$name"
grep -Fxq "$name" /etc/guardian-vm-marker
export XDG_RUNTIME_DIR="/run/user/$UID"
delay=${1:-6}
unit=nut-guardian-broker-user@.service
events="$HOME/logs/nut_guardian/events.jsonl"
receipts="$HOME/guardian-mock-receipts.jsonl"
count() { grep -c "$1" "$2" || true; }
slow() {
    sudo install -d "/etc/systemd/system/$unit.d"
    # The delay is inside the running broker, as it is on an overloaded host.
    printf '[Service]\nExecStart=\nExecStart=/bin/sh -c "sleep %s; exec %s broker-serve user-host %s"\n' \
        "$1" /usr/local/libexec/nut-guardian/nut-guardian "$USER" | sudo tee "/etc/systemd/system/$unit.d/slow.conf" >/dev/null
    sudo systemctl daemon-reload
}
pages=$(count unavailable "$receipts")
slow "$delay"
# Restarting the service makes it check the broker at once.
systemctl --user restart nut-guardian.service
sleep $((delay + 6))
echo "slow checks logged: $(count capability_check_slow "$events")"
echo "failed checks logged: $(count '"capability_unavailable"' "$events")"
echo "failure notifications: $(($(count unavailable "$receipts") - pages))"
"$HOME/.local/libexec/nut-guardian/nut-guardian" --runtime "$XDG_RUNTIME_DIR/nut-guardian" status --json |
    python3 -c 'import json,sys; c=json.load(sys.stdin)["capabilities"]["host_shutdown"]; print("host shutdown:", c["effective"])'
echo "Starting a simulated low battery. The guest must power off."
sync
echo 'OB LB' | sudo tee /run/nut-guardian-vm-power >/dev/null
