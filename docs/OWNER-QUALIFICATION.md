# Owner qualification procedures

For Obtuse, follow the [user-service shutdown qualification](OBTUSE-USER-SHUTDOWN.md).
The owner selected direct credentials and the existing lingering user unit.
The system-role credential delegation and scope migration steps below
apply only to the optional isolated architecture.


For the current Obtuse manual-recovery policy, scoped credential delegation
and physical activation sequence, follow the [0.3.2 physical qualification
procedures](PHYSICAL-QUALIFICATION-0.3.2.md). The procedures below retain
older workflows for reference.

Run each procedure only after the owner approves that specific operation.
Obtain a console and a maintenance window for host effects. Save mode-0600
copies of the operator profile and state before changes. On Obtuse use the
existing operator account for notification and user-service steps:

```sh
cd /home/obtuse/git/nut-guardian
app="$HOME/.local/libexec/nut-guardian/nut-guardian"
cfg="$HOME/.config/nut-guardian/guardian.toml"
runtime="$XDG_RUNTIME_DIR/nut-guardian"
```

## 1. Pushover test delivery

On Obtuse, use the configured `pushover_test` action. It reads the existing
Agent Notify JSON using the Guardian adapter.

```sh
"$app" --config "$cfg" notify-test pushover_test
```

Verify provider acceptance and independent receipt on the device. No
configuration change or Guardian service restart is required for this test.

## 2. PythonEmailNotify test delivery

On Obtuse, use the configured `email_test` action. It sources the existing
trusted Bash export file through the Guardian adapter and uses the installed
PythonEmailNotify library. Guardian passes the
`NOTIFY_GUARDIAN_EMAIL_ADDRESS` value as the explicit recipient.

```sh
"$app" --config "$cfg" notify-test email_test
```

Verify SMTP acceptance and actual inbox receipt. The adapter suppresses
credential-bearing diagnostics. See [Obtuse integration](OBTUSE-NOTIFICATIONS.md)
for setup, credential paths and rollback.

## 3. Live notifications with shutdown simulated

After the one-shot channel tests, make a reviewed private profile copy.
Set the desired per-channel modes to `live` and
`host_shutdown = "simulated"`. Keep `ups_output`, `beeper`, `exec`,
`mitigation`, `recovery` and `preparation` disabled. Attach only reviewed
action IDs to desired rules and `shutdown.failure_notify`. As the owner:

```sh
"$app" --config "$trial_profile" validate --observation
install -m 0600 "$cfg" "$cfg.pre-notifications"
install -m 0600 "$trial_profile" "$cfg"
./deploy/install.sh --user --mode observation --profile "$cfg"
"$app" --runtime "$runtime" status --json
```

The restart affects Guardian. Expect healthy telemetry, selected channels
live and the host simulated. Revert on unexpected effects or unhealthy
status using `install -m 0600 "$cfg.pre-notifications" "$cfg"` followed by
`systemctl --user restart nut-guardian.service`. Use isolated replay for
outage verification.

## 4. Harmless privileged broker authorization

Prefer a disposable VM matching Obtuse's systemd and kernel. This procedure
changes root-owned files and one system account and requires separate owner
approval. Verify the checksum of the reviewed release binary and review
the three trial units before copying. On a clean target with none of the
trial paths already installed:

```sh
getent passwd nut-guardian || sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin nut-guardian
sudo install -d -o root -g root -m 0755 /usr/local/libexec/nut-guardian
sudo install -o root -g root -m 0755 target/release/nut-guardian /usr/local/libexec/nut-guardian/nut-guardian
sudo install -o root -g root -m 0644 deploy/broker/nut-guardian-broker-trial.socket /etc/systemd/system/
sudo install -o root -g root -m 0644 deploy/broker/nut-guardian-broker-trial@.service /etc/systemd/system/
sudo install -o root -g root -m 0644 deploy/broker/nut-guardian-broker-trial-client.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl start nut-guardian-broker-trial.socket
sudo systemctl start nut-guardian-broker-trial-client.service
sudo systemctl show nut-guardian-broker-trial-client.service -p User -p NoNewPrivileges -p Result -p ExecMainExitTimestampMonotonic
sudo -u nut-guardian /usr/local/libexec/nut-guardian/nut-guardian broker-trial
sudo journalctl -b -u 'nut-guardian-broker-trial*' --no-pager
```

Expect the dedicated service to succeed with NoNewPrivileges, and the
manual invocation sharing the UID to be denied. Stop on authorization,
unit startup or root-control errors. The byte protocol and distinct trial
endpoint can only acknowledge a probe. Check that
`systemctl is-enabled nut-guardian-broker.socket` returns `not-found`.
To roll back, stop the trial socket and client. Remove the three exact
trial unit files installed above and run `sudo systemctl daemon-reload`.
The 0.3.1 installer checks the current broker and notifier paths independently
of preserved trial evidence. Remove the dedicated account and staged binary only if created solely for
that trial and unused by other Guardian services. There is no UPS or
shutdown action in this procedure.

## 5. Audible alarm management

Electrical and hardware approval is required. Review the device's read-only
`"$app" --config "$cfg" capabilities` output. Create scoped local NUT
credentials per [BEEPER.md](BEEPER.md) with only the advertised
`beeper.enable` and, if approved, `beeper.mute` commands. The owner
controls any approved NUT configuration reload. Use an isolated profile
with only a trusted rule and an explicitly reviewed beeper action,
`beeper = "live"`, disabled host and UPS output, and private credentials.
Test enable first where supported:

```sh
"$app" --config "$trial_profile" validate --observation
scratch=$(mktemp -d)
timeout 20s "$app" --config "$trial_profile" --runtime "$scratch/run" --state "$scratch/state" --logs "$scratch/log" run
"$app" --config "$trial_profile" telemetry
```

Review command acknowledgment and reported state separately. Hardware
behavior and warning preservation need direct owner observation under an
approved methodology. Stop on refusal, unverified state or a lost warning.
Restore the previously observed setting with the approved enable policy
or vendor procedure. Remove the trial credential and its NUT grant at the
end. Production Obtuse remains unmanaged until the operator approves a
separate profile change.

## 6. Controlled host reboot

Approve a maintenance window, console access and backups. Confirm active
dry-run configuration, native monitor masked and broker absent. Record
`cat /proc/sys/kernel/random/boot_id`,
`loginctl show-user obtuse -p Linger`,
`systemctl --user is-enabled nut-guardian.service` and
`systemctl is-enabled nut-server.service`. From the console:

```sh
sudo systemctl reboot
# After boot
cat /proc/sys/kernel/random/boot_id
journalctl --user -b -u nut-guardian.service
"$app" --runtime "$runtime" status --json
```

Verify a new boot ID, startup before login, reconnect to the driver,
watchdog progress and no shutdown commitment based on history. On failed
startup, use the console and the known-good installer backup in Operations.
This intentionally interrupts the entire host. Choose a safe shutdown
window and coordinate affected workloads.

## 7. Actual graceful host shutdown

Use the separate [0.3.1 disposable-VM qualification](VM-QUALIFICATION-0.3.1.md).
Retain the harmless trial evidence independently of the trial unit lifecycle.
The installer verifies the current real broker, the fixed provider sockets
and the Guardian system service status. Installation does not authorize
those endpoints, and qualification evidence cannot stand in for them.
Production shutdown activation is separately approved after the VM,
hardware and workload readiness review.

## 8. NUT-managed output interruption and restoration

This release has no live Guardian UPS output-control path. Begin only with
read-only inspection, using `upsc -l localhost`, `upsc apc550@localhost`,
`upscmd -l apc550@localhost` and
`systemctl cat nut-monitor.service nut-driver@apc550.service`.
Future activation commands depend on the qualified driver, topology and
owner-approved test power plan. There must be one native shutdown
controller, verified hardware support, independent outlet/power monitoring,
console access and a plan for BIOS AC recovery. The next expected result is
a separately documented electrical procedure and supported controller
design. Failure to verify staged behavior blocks activation. Keep
`nut-monitor.service` masked and remove any trial credentials after tests.
A future interruption can affect every load on the protected outlets.

## 9. Physical ARMv6 deployment on Relic

After owner approval, first gather read-only host data:
`uname -m`, `uname -r`, `getconf LONG_BIT`, `cat /etc/os-release` and
`systemctl --version`. Verify artifact checksum and readelf ARMv6 hard-float
attributes from Architecture. Transfer the verified static artifact and repo
to an approved checkout when a maintenance window is available. As the
operator run:

```sh
./nut-guardian-armv6-musl version
./nut-guardian-armv6-musl --config config/relic.toml validate --initial
./deploy/install.sh --user --binary ./nut-guardian-armv6-musl --profile config/relic.toml
```

Verify kernel compatibility, UPS data, SD write rate and measured resource
use while Pi-hole remains healthy. Remove only Guardian with
`./deploy/uninstall.sh --user` on incompatible startup. Keep credentials,
hooks and host and beeper controls disabled during this step. Unattended
UPS behavior, alarm support and boot startup are separate physical checks.
