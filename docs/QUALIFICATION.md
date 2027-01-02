# Qualifying a host

Software tests cannot prove that a particular UPS, battery, wiring arrangement or
workload behaves as expected. Use this guide to qualify each host. Record the
results, chosen thresholds and remaining risks in that host's own documentation.

Every step that reboots a host, moves a load to battery, changes NUT permissions or
sends a real message needs the owner's approval. Resolve known wiring faults with a
qualified electrician first.

| Step | What it establishes |
| --- | --- |
| 1. Reboot | Guardian starts at boot, before login, with fresh telemetry and no commitment carried over from an earlier boot |
| 2. Utility transfer | `OB` and `OL` arrive promptly and in the right order. Watch with `upsc UPS@HOST ups.status` |
| 3. Battery reserve | Usable time under a measured load, compared with the threshold, the full shutdown time and a margin for a service restart |
| 4. Audible alarm | The commands and reported states in [BEEPER.md](BEEPER.md) match what is heard |
| 5. Broker trial | The harmless trial in [USER-SHUTDOWN.md](USER-SHUTDOWN.md) or the system-role trial below |
| 6. Graceful shutdown | Commitment, broker acceptance, workload stop times, storage and final poweroff in an attended test |
| 7. Recovery | How the host actually returns: operator action, firmware power-on or an external controller |

## Load and runtime readings

Treat `ups.load` and `battery.runtime` as advisory until compared with an independent
meter. Some units report a stale or coarse load while online and a different one on
battery. Two signs of an unreliable value are no change when equipment is added and a
jump at transfer. `tools/correlate.py` records UPS, CPU and GPU readings together for
such a comparison. Keep the measured load, including short peaks, below both the VA
and watt ratings.

## Choosing thresholds

Thresholds are host policy and live in the profile. Check them without hardware by
replaying synthetic samples:

```sh
nut-guardian --config PROFILE validate
nut-guardian --config PROFILE simulate samples.jsonl
```

`validate` checks syntax, known fields, references and safety rules. It cannot tell
whether a threshold suits the battery. `simulate` shows which decisions a sequence of
readings produces and never runs an effect.

## System-role broker trial

On a target with none of the trial paths installed, and with approval for the root
changes:

```sh
getent passwd nut-guardian || sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin nut-guardian
sudo install -d -o root -g root -m 0755 /usr/local/libexec/nut-guardian
sudo install -o root -g root -m 0755 target/release/nut-guardian /usr/local/libexec/nut-guardian/nut-guardian
sudo install -o root -g root -m 0644 deploy/broker/nut-guardian-broker-trial.socket deploy/broker/nut-guardian-broker-trial@.service deploy/broker/nut-guardian-broker-trial-client.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl start nut-guardian-broker-trial.socket
sudo systemctl start nut-guardian-broker-trial-client.service
sudo -u nut-guardian /usr/local/libexec/nut-guardian/nut-guardian broker-trial
sudo journalctl -b -u 'nut-guardian-broker-trial*' --no-pager
```

The trial service must succeed and the manual call must be rejected. To undo the
trial, stop the socket and client, remove the three unit files and run
`sudo systemctl daemon-reload`.

## System-role notification credentials

The system role gives each notification worker only its own credentials. The account
that owns the source files runs:

```sh
./deploy/delegate-notification-credentials.sh --pushover-credentials FILE \
    --email-env FILE --recipient-env NAME [--env-prefix PREFIX]
sudo install -m 0644 deploy/notifier/*.socket deploy/notifier/*@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl start nut-guardian-notify-pushover.socket nut-guardian-notify-email.socket
```

The root-only copies disappear at reboot, so provision them again or add a reviewed
boot service. The workers cannot reach private address ranges, which also blocks a
private SMTP relay.

## Moving between user and system scope

```sh
./deploy/migrate.sh to-system /absolute/path/to/reviewed-system.toml observation
./deploy/migrate.sh to-user /absolute/path/to/user-profile.toml observation
```

The tool refuses to run during an outage, a communication fault or a pending
shutdown, and restores the original scope if the new one fails to start.

## Disposable virtual machine

`tools/qualification-vm.sh` creates a marked guest, and the other `qualification-vm-*`
scripts exercise the broker and notification workers inside it with synthetic
credentials and a fake NUT server. Use it to test broker changes before they reach a
real host. The guest scripts refuse to run anywhere else.

The example uses an [Ubuntu Noble cloud image](https://cloud-images.ubuntu.com/noble/).
Choose a release directory and a location with about 5 GB free.

```sh
work=$(mktemp -d /path/with/space/.nut-guardian-vm-031.XXXXXXXX)
origin=https://cloud-images.ubuntu.com/noble/RELEASE
curl -fsSL "$origin/SHA256SUMS" -o "$work/SHA256SUMS"
curl -fsSL "$origin/noble-server-cloudimg-amd64.img" -o "$work/noble-server-cloudimg-amd64.img"
(cd "$work" && sha256sum --check --ignore-missing SHA256SUMS)
tools/qualification-vm.sh boot "$work"
git archive HEAD README.md config deploy docs hooks tests/fixtures tools |
  tools/qualification-vm.sh ssh "$work" 'mkdir -p guardian-qual && tar -x -C guardian-qual'
tar -c target/release/nut-guardian |
  tools/qualification-vm.sh ssh "$work" 'tar -x -C guardian-qual'
# User-service role. For the system role use qualification-vm-provision-032.sh in a fresh guest.
tools/qualification-vm.sh ssh "$work" 'cd guardian-qual && ./tools/qualification-vm-user-arm.sh'
# After arming with the live broker: a broker that needs six seconds must cause no
# alert and must still shut the guest down. Remove its slow.conf drop-in afterwards.
tools/qualification-vm.sh ssh "$work" 'cd guardian-qual && ./tools/qualification-vm-slow-broker.sh 6'
tools/qualification-vm.sh stop "$work"
tools/qualification-vm.sh cleanup "$work"
```

## UPS output control

Guardian has no live control of UPS output. Interrupting it affects every load on the
protected outlets and needs one qualified native NUT controller.
