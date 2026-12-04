# Armed system-service qualification in a disposable VM

Obtain explicit owner approval for an identified disposable VM before running
any system installation, simulated outage that can power off the VM, or
reboot. Use a snapshot with Ubuntu 24.04, systemd 255.4 and Polkit 124,
a local unprivileged operator named `obtuse`, console access, and no
production credential mounts. The installer invokes sudo. Record
`systemctl --version`, `pkcheck --version`, the source revision, and
`sha256sum target/release/nut-guardian`. Boot recovery must be observed
from the hypervisor. These commands are for that VM only.

## Synthetic inputs and fixed provider workers

From the repository root, build the locked release. Set up a fake UPS on
port 3493 and control its power status with a text file. Start the fixture
in a terminal and leave it running:

```sh
work=$(mktemp -d /tmp/guardian-vm.XXXXXXXX)
printf 'OL\n' > "$work/power"
printf '%s\n' "$work" > "$HOME/.guardian-vm-work"
python3 - "$work/power" <<'PY'
from pathlib import Path
from socketserver import StreamRequestHandler, ThreadingTCPServer
import sys
power = Path(sys.argv[1])
class Handler(StreamRequestHandler):
    def handle(self):
        for line in self.rfile:
            if line != b"LIST VAR apc550\n":
                raise RuntimeError("read-only NUT fixture rejected request")
            status = power.read_text().strip()
            self.wfile.write(f'BEGIN LIST VAR apc550\nVAR apc550 ups.status "{status}"\nVAR apc550 battery.charge "90"\nEND LIST VAR apc550\n'.encode())
with ThreadingTCPServer(("127.0.0.1", 3493), Handler) as server:
    server.serve_forever()
PY
```

On the clean VM, create **synthetic** credential placeholders only. The
mock provider does not contact any external server. Ensure that the real
PythonEmailNotify module or its inert API fixture is installed in the VM
so the email preflight can verify its import. Shell permissions and
owner are identical to the intended source layout:

```sh
umask 077
mkdir -p "$HOME/.config/agent-notify" "$HOME/.config/obtuse"
test ! -e "$HOME/.config/agent-notify/config.json"
test ! -e "$HOME/.config/obtuse/env"
printf '%s\n' '{"pushover":{"token":"fictional","user":"fictional"}}' > "$HOME/.config/agent-notify/config.json"
printf '%s\n' 'export NOTIFY_GUARDIAN_EMAIL_ADDRESS="fixture@example.invalid"' > "$HOME/.config/obtuse/env"
getent passwd nut-guardian || sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin nut-guardian
sudo install -d -m 0755 /usr/local/libexec/nut-guardian
sudo install -m 0755 target/release/nut-guardian /usr/local/libexec/nut-guardian/
sudo install -m 0755 tools/notify.py tools/notify_socket.py /usr/local/libexec/nut-guardian/
sudo install -m 0644 deploy/notifier/*.socket deploy/notifier/*@.service /etc/systemd/system/
```

The mock provider runs inside the actual fixed provider sandbox. Install a
root-owned fixture and root override for each provider service:

```sh
work=$(cat "$HOME/.guardian-vm-work")
cat > "$work/mock-provider.py" <<'PY'
import json
from pathlib import Path
import sys
channel, loader, credential_path = sys.argv[1:4]
assert channel in ("email", "pushover")
assert loader == ("--shell-env" if channel == "email" else "--credentials")
assert Path(credential_path).is_file()
try:
    Path("/run/nut-guardian-broker/poweroff.sock").stat()
except (FileNotFoundError, PermissionError):
    pass
else:
    raise AssertionError("poweroff broker was visible to notifier")
message = json.load(sys.stdin)
assert message["version"] == 1 and message["host"] == "obtuse" and message["message"]
PY
sudo install -m 0644 "$work/mock-provider.py" /usr/local/libexec/nut-guardian/mock-provider.py
for channel in email pushover; do
    dir="/etc/systemd/system/nut-guardian-notify-$channel@.service.d"
    sudo install -d "$dir"
    printf '[Service]\nExecStart=\nExecStart=/usr/bin/python3 /usr/local/libexec/nut-guardian/notify_socket.py %s /run/nut-guardian-credentials/%s --adapter /usr/local/libexec/nut-guardian/mock-provider.py\n' "$channel" "$channel" |
        sudo tee "$dir/mock.conf" >/dev/null
done
sudo systemctl daemon-reload
sudo systemctl enable --now nut-guardian-notify-email.socket nut-guardian-notify-pushover.socket
```

This exercises the system unit, socket authorization, credential mounts,
the fixed provider command, Unix socket acknowledgment and cgroup
containment without delivering an external notification.

## Record harmless authorization before installing the real broker

Install only the three repository `nut-guardian-broker-trial*` units and
run the harmless service as in Owner Qualification, procedure 4.
Record the checksum, service identity, result, journal, and denied probe
from the same UID outside the trial MainPID. Stop and remove the trial
units after capturing evidence if desired. Historical evidence qualifies
the design under the recorded systemd version. The 0.3.1 installer does
not use unit existence or a past monotonic timestamp as current proof.

After distinct approval for real VM poweroff, install the two real broker
units and start the socket. Generate an armed VM-only profile from
`config/obtuse.toml`. Keep live typed channels, remove observation-only
simulated shutdown actions, and wire failure alerts:

```sh
work=$(cat "$HOME/.guardian-vm-work")
tools/obtuse-notification-profile.py config/obtuse.toml --enable pushover --enable email > "$work/observation.toml"
sed -E 's/^arm = false$/arm = true/; s/^host_shutdown = "simulated"$/host_shutdown = "live"/; s/, "pushover_simulated_shutdown", "email_simulated_shutdown"//g' "$work/observation.toml" > "$work/armed.toml"
sudo install -m 0644 deploy/broker/nut-guardian-broker.socket deploy/broker/nut-guardian-broker@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now nut-guardian-broker.socket
./deploy/install.sh --system --mode host_shutdown --profile "$work/armed.toml"
sudo -u nut-guardian /usr/local/libexec/nut-guardian/nut-guardian --runtime /run/nut-guardian status --json
sudo systemctl show nut-guardian.service -p User -p NoNewPrivileges -p ProtectHome -p MainPID
```

On OL, expect all three live capabilities to verify. Stop only the VM
broker socket and wait for the health probe to report unavailable. Inspect
the Guardian journal for a critical failure alert, and one independently
accepted mock action per configured channel. Telemetry must remain fresh.
Restart the VM broker socket, verify authorization recovered, and confirm
the VM-specific active profile before the poweroff step. To reproduce
Pushover/email isolation in the provider services, delay one mock provider
past the normal timeout and confirm the other delivers. Reverse the delay,
then fail both, checking per-action failures in status and audit.

## Actual VM poweroff, boot, and rollback

With the console open and hypervisor observing power state, write
`OB LB` to `"$work/power"` after the VM broker is verified. Inspect
the VM's captured console/journal for one accepted irreversible
`poweroff.target` request and actual graceful shutdown. No UPS command
should reach the mock driver. From a snapshot or an independently
supervised boot with the fixture initialized to OL, verify that the
enabled service starts without interactive login, retries acquisition if
the fixture starts later, and does not recommit from previous boot
history. For a reboot test, configure the fake telemetry fixture as a
VM-only supervised system service or start it from the VM console after
checking Guardian began on boot with the UPS unavailable.

Rollback before activation by removing the real socket and
`@.service` only after stopping the socket. Restore the verified dry
profile and run the matching repository installer, or restore the VM
snapshot. After VM poweroff, use the hypervisor console and snapshot.
Keep trial transcripts independently of the VM's current unit state.
Physical Obtuse activation requires separate approval, a boot and
grounding-fault plan, reviewed units and credential access, and successful
VM exercises. Obtuse's user-mode notification credentials and file
permissions stay unchanged. An approved future system role may mount
only these two existing files read-only inside separate workers. Review
that delegation before installing the templates, including the configured
worker UID and root-owned commands. The installer does not grant access.
