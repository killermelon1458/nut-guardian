# Owner qualification procedures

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

In a private copy of the profile, set `[capabilities] pushover = "live"`
and `host_shutdown = "disabled"`. Provision the existing Pushover token
and recipient in a mode-0600 file as documented in Operations. Configure:

```toml
[actions.test_push]
kind = "notify"
command = { argv = ["/home/obtuse/.local/libexec/nut-guardian/notify.py", "pushover", "--credentials", "/home/obtuse/.config/nut-guardian/pushover.json"], timeout_ms = 10000 }
```

```sh
"$app" --config "$trial_profile" validate --observation
"$app" --config "$trial_profile" notify-test test_push
```

Run as the owner after confirming the test recipient. Verify adapter
acceptance and independent receipt on the recipient's device. A timeout,
authorization error or missing receipt leaves delivery unqualified.
Stop after the test and archive or delete the private trial profile.
The operation sends one real message and does not change the service.

## 2. PythonEmailNotify test delivery

Use a private trial copy with `email = "live"` and
`host_shutdown = "disabled"`. Verify that the service's Python supports
`from python_email_notify import EmailSender`. Point a separate
`test_mail` action at the packaged `notify.py`, using `email` as its first
argument and `--credentials /home/obtuse/.config/obtuse/env` as the
remaining arguments. Confirm the private file is owner-readable mode 0600
and has the literal keys documented in the adapter. Then run:

```sh
/usr/bin/python3 -c 'from python_email_notify import EmailSender'
"$app" --config "$trial_profile" validate --observation
"$app" --config "$trial_profile" notify-test test_mail
```

Verify SMTP acceptance and actual inbox receipt. Report a reject, timeout
or absent inbox message. This sends one email without changing the service.
Archive or delete the trial copy. The adapter does not print credentials.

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
Remove the dedicated account and staged binary only if created solely for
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

Run after procedure 4 passes and after software review, first in a disposable
VM with a fake UPS. Use the system template, root-owned verified release,
dedicated service account and a profile with `shutdown.arm = true`,
`host_shutdown = "live"` and `ups_output = "disabled"`. Approve a real
poweroff separately even on the VM. Inspect effective units and overrides
before installing only the real broker units and starting the socket:

```sh
sudo install -o root -g root -m 0644 deploy/broker/nut-guardian-broker.socket /etc/systemd/system/
sudo install -o root -g root -m 0644 deploy/broker/nut-guardian-broker@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl start nut-guardian-broker.socket
./deploy/install.sh --system --mode host_shutdown --profile "$approved_host_profile"
sudo -u nut-guardian "$app_system" --runtime /run/nut-guardian status --json
```

Here `app_system=/usr/local/libexec/nut-guardian/nut-guardian`.
An accepted request must be corroborated by independent console/VM power
state. Inject an emergency only through the VM's simulated NUT fixture.
A rejected or stalled request keeps the commitment and must be visible.
Restore the validated dry profile, stop the broker socket, remove the two
real unit files and reload PID 1 before restoring the Guardian service.
Switching installation scope also requires stopping the previous instance.
Production qualification requires workload and owner review after the VM.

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
