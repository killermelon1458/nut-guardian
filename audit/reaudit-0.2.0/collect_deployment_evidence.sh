#!/usr/bin/env bash
# Read-only deployment evidence for the 0.2.0 re-audit. Restarts nothing, writes nothing
# outside stdout, sends nothing. Safe to rerun.
set -uo pipefail
unset CDPATH
B="$HOME/.local/libexec/nut-guardian/nut-guardian"
echo "## date"; date -Is
echo "## boot"; cat /proc/sys/kernel/random/boot_id; uptime -s
echo "## binary"; sha256sum "$B"; "$B" version
echo "## service"; systemctl --user show nut-guardian.service -p ActiveState,SubState,MainPID,NRestarts,ExecMainStartTimestamp,WatchdogTimestamp,Type,WatchdogUSec,UnitFileState,FragmentPath
echo "## linger"; loginctl show-user "$USER" -p Linger
echo "## status"; "$B" --runtime "$XDG_RUNTIME_DIR/nut-guardian" status --json | python3 -I -c '
import json,sys; s=json.load(sys.stdin); st=s["state"]
print(json.dumps({k:s.get(k) for k in ("version","mode","phase","communication_healthy","profile_fallback","durability","power")}))
print(json.dumps({"committed":st["committed"],"uncertain_start":st["uncertain_start"],"previous_boot":st.get("previous_boot"),
  "shutdown_execution":st.get("shutdown_execution"),"workloads":st["workloads"],"beeper_reported":s["sample"]["sample"]["raw"].get("ups.beeper.status")}))'
echo "## unit vs template"; diff "$(dirname "$0")/../../deploy/nut-guardian-user.service" "$HOME/.config/systemd/user/nut-guardian.service" && echo identical
echo "## operator config restrictions"; grep -nE '^mode|^arm|^enabled|^\[hooks|kind = "(notify|exec|mitigate|recover|beeper)"|unknown_power' "$HOME/.config/nut-guardian/guardian.toml"
echo "## fallback profile"; sha256sum "$HOME/.local/libexec/nut-guardian/observation.toml" "$(dirname "$0")/../../config/obtuse.toml"
echo "## broker / privilege artifacts (expect absent)"
for f in /etc/systemd/system/nut-guardian-host-poweroff.service /etc/polkit-1/rules.d/49-nut-guardian-poweroff.rules /etc/sudoers.d/nut-guardian /etc/systemd/system/nut-guardian.service /etc/nut-guardian /usr/local/libexec/nut-guardian; do [ -e "$f" ] && echo "PRESENT $f" || echo "absent $f"; done
getent passwd nut-guardian || echo "no nut-guardian account"
echo "## NUT units"; systemctl is-enabled nut-monitor.service 2>&1; systemctl is-active nut-monitor.service nut-server.service 2>&1 | paste -sd' '; systemctl list-units --all 'nut-driver@*' --no-legend
echo "## polkit / systemd versions"; pkaction --version; systemctl --version | head -1
echo "## exposure"; systemd-analyze security --user nut-guardian.service 2>/dev/null | tail -1
systemd-analyze security --offline=yes "$(dirname "$0")/../../deploy/nut-guardian.service" 2>/dev/null | tail -1
echo "## toolchain"; ls "$HOME/.rustup/toolchains"; ls -d /tmp/nut-guardian-rust 2>/dev/null && echo "(temporary 0.1.0-era toolchain still present)"
echo "## release artifacts"; (cd "$(dirname "$0")/../../target/release-artifacts/0.2.0" 2>/dev/null && sha256sum nut-guardian-*)
echo "## installer backups"; for b in "$HOME"/.local/state/nut-guardian-installer/backup.*; do echo "$b $(stat -c %y "$b" | cut -c1-19) binary=$(sha256sum "$b/binary" 2>/dev/null | cut -c1-12)"; done
echo "## first 0.2.0 install attempt (journal)"
journalctl --user -u nut-guardian.service --since "2026-12-04 05:57" --until "2026-12-04 06:00" --no-pager -o short-iso 2>/dev/null | grep -E "218|capabilit|Started|started" | head
echo "## production file times"; stat -c '%y %n' "$HOME/.config/nut-guardian/guardian.toml" "$HOME/.local/state/nut-guardian/"* "$XDG_RUNTIME_DIR/nut-guardian/safety.json"
