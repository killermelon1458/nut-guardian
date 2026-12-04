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

## Recreate the qualification guest used for this release

The repository scripts automate the same disposable setup. Use an
owner-approved, sufficiently free mounted filesystem and a new private
directory. For this run, existing Ubuntu and Zorin VM disks were not
reused because their in-guest data and credentials were outside scope.
The clean [Ubuntu Noble 2026-10-17 cloud image](https://cloud-images.ubuntu.com/noble/20261017/)
has a 3.5 GiB virtual disk and its download allocated about 593 MiB.
The maximum possible allocation was bounded by the new overlay's virtual
disk plus the shared-to-this-run base and small fixture files, under
4.3 GiB. 2 vCPUs and 1.5 GiB RAM were assigned. There is no bridged
network, USB passthrough, shared host folder or host management socket.

```sh
work=$(mktemp -d /path/on/approved-storage/.nut-guardian-vm-031.XXXXXXXX)
origin=https://cloud-images.ubuntu.com/noble/20261017
curl -fsSL "$origin/SHA256SUMS" -o "$work/SHA256SUMS"
curl -fsSL --max-filesize 900000000 "$origin/noble-server-cloudimg-amd64.img" -o "$work/noble-server-cloudimg-amd64.img"
(cd "$work" && rg '[ *]noble-server-cloudimg-amd64\.img$' SHA256SUMS | sha256sum --check)
tools/qualification-vm.sh boot "$work"
# Continue after guest SSH and the marker are ready.
git archive HEAD README.md config deploy docs hooks tools |
  tools/qualification-vm.sh ssh "$work" 'mkdir -p guardian-qual && tar -x -C guardian-qual'
tar -c target/release/nut-guardian |
  tools/qualification-vm.sh ssh "$work" 'tar -x -C guardian-qual'
tools/qualification-vm.sh ssh "$work" 'cd guardian-qual && ./tools/qualification-vm-provision.sh'
```

After the guest-only tests, preserve serial and scoped journal evidence
outside the temporary directory. Stop and clean the two qualification-only
QCOW2 images plus seed and generated key. The cleanup refuses a running
guest, an open image, and an external backing chain.

```sh
tools/qualification-vm.sh stop "$work"
tools/qualification-vm.sh cleanup "$work"
# Preserve its small serial log before removing the now-unused directory.
```

## 2026-12-04 qualification record

The clean Ubuntu guest reported systemd 255.4-1ubuntu8.18 and pkcheck 124.
The harmless broker accepted the intended main process and rejected a
separate process with the same UID. The real system installer succeeded
after removing the harmless trial units. With the broker socket stopped,
both fixed system workers accepted the protection-unavailable mock
message. The healthy provider continued promptly in both directed stall
cases. The other provider failed about 10 seconds later.

At 12:08:19 CST the guest reported five rejected low-battery requests
and retained commitment. Both mock providers then accepted the terminal
failure alerts. After Guardian explicitly observed the unavailable
broker and it was restored, the guest logged a new retry series at
12:09:29 CST. The QEMU process exited normally and the guest kernel
reported `Power down`. A cold start and then an explicit guest reboot
both recovered online telemetry. The protected boot history did not
authorize a new shutdown. See [guest results](evidence/0.3.1-vm.log).

### Storage accounting

- Mount free before creation: **2,147,489,513,472 bytes**.
- Peak observed allocation: **709,959,680 bytes** (about 677 MiB).
  The downloaded base accounted for 621,289,472 bytes and the overlay
  for 88,088,576 bytes.
- Mount free after cleanup: **2,147,489,517,568 bytes**. Free space is a
  filesystem snapshot shared with other host workloads.
- Deleted: the downloaded Noble base, private QCOW2 overlay, seed ISO,
  cloud-init seed files and generated SSH material. No snapshots or
  libvirt domain were created. Existing libvirt VM images were checked
  separately and remained untouched. No qualification VM process or
  storage directory remains.
- Retained: the scoped evidence log (7,954 bytes), installer and replay
  evidence, and the two small serial logs (83,992 and 159,837 bytes) in
  the repository's ignored local work directory. The guarded lifecycle
  and guest provisioning scripts recreate the environment from the
  verified clean image.
