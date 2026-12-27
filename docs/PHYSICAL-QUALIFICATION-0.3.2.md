# Obtuse physical qualification and selected recovery

For Obtuse, follow the [user-service shutdown qualification](OBTUSE-USER-SHUTDOWN.md).
The owner selected direct credentials and the existing lingering user unit.
The system-role credential delegation and scope migration steps below
apply only to the optional isolated architecture.


**Owner policy, 2026-12-04.** Obtuse uses manual recovery after
graceful host shutdown. Guardian does not command the downstream smart
switch or intentionally interrupt UPS output. With utility restored and
UPS output still energized, Obtuse can remain off indefinitely. The
owner can power-cycle the downstream switch, allowing BIOS power-on
after AC restoration to act. If UPS output itself drops, a later output
restoration must also restore the switch's downstream output before the
BIOS can boot the host. Verify that the switch resumes ON after an
upstream outage (or can be reached and turned on), that its control
network remains reachable when needed, and that the BIOS policy actually
starts Obtuse. Console access or a local person is the fallback. Accepted
manual availability is sufficient for an attended graceful-shutdown
qualification, independently of automated restoration.

| Recovery strategy | Availability and qualification |
| --- | --- |
| `host_recovery = "manual"` | Guardian can request graceful host shutdown through the separately approved broker. The operator restores power or starts the host. This is the default and selected Obtuse strategy. |
| `host_recovery = "ups_managed"` | A qualified native NUT controller would request late UPS output interruption and restore output after utility returns. This integration is deferred. Guardian rejects this choice with an armed host profile. The whole UPS load and downstream infrastructure are affected. |
| `host_recovery = "external"` | An independent controller, or equipment's normal boot-on-power behavior, supplies recovery. Guardian reports the selected strategy and issues no controls. Availability depends on the external mechanism. Relic expects natural boot when the UPS supplies power again. |

## December 27, 2026 unplanned qualification

Guardian 0.3.2 at `d086154` ran the armed user profile. Times are CST (UTC−06:00). The owner reported utility loss and return, receipt of the sustained-outage commitment email, a physically powered-off host, manual recovery using the downstream smart plug and a startup email with prior-boot acceptance evidence.

The first on-battery sample was at 11:14:31.220. The 5-second warning fired at +6.000 s, preparation at +16.001 s and sustained-outage commitment at +30.002 s on the boot clock. The worker started at +30.003 s. Guardian recorded one accepted graceful request, with no retry or escalation. PID 1 reached the poweroff target at 11:15:13.856 and the journal stopped at 11:15:14.039. The next boot began at 11:19:57. Guardian preserved the previous request as history and regained live broker authorization with no new commitment.

The host completed the recorded shutdown sequence. Three external USB filesystems lost connectivity and recorded journal write failures before battery detection. Three containers exceeded Docker's stop timeout. External storage continuity and clean termination of every workload failed. Physical qualification remains partial.

| Requirement | Result | Evidence and remaining work |
| --- | --- | --- |
| 1. Controlled reboot | Partially demonstrated | A distinct subsequent boot and automatic startup were observed. The supervised reboot procedure was not performed. |
| 2. Post-boot monitoring | Passed | Fresh online samples, watchdog, live providers and repeated broker probes. The expected mode for this armed deployment is live. |
| 3. Wiring and utility transfer | Partially demonstrated | Actual transfer and return observed. Electrical repair, independent outlet timing and protection of external storage remain unverified. |
| 4. Battery performance | Partially demonstrated | Host operation continued through roughly 43 seconds from detection to journal stop. The owner-reported 404-second estimate does not establish capacity, continuous duration on battery or the required 30-second reserve. |
| 5. Audible alarm management | Partially demonstrated | Enabled beeper reported by NUT. The December 5 observation covered a temporary mute. Management remains disabled. No commands or alarm playback assessment in this event. |
| 6. System credential delegation | Unverified | Optional system role outside the selected direct-credential user deployment. |
| 7. Scope migration | Unverified | Optional system migration and rollback were outside scope. |
| 8. Harmless broker trial | Passed | December 26 named-unit authentication and same-UID rejection. Actual broker dispatch and acceptance corroborate that path. |
| 9. Graceful shutdown and recovery | Partially demonstrated | First-attempt acceptance, orderly PID 1 shutdown sequence, owner-observed power-off and manual recovery. External storage failed and three workloads required forced termination. Exact halt and residual reserve are unknown. |
| 10. UPS output interruption | Unverified | Deferred. No managed output control or unattended recovery was requested. |

The observed shutdown, boot, live probe and manual recovery satisfy the need for a standalone demonstration of that sequence. Repeating it solely to obtain the same evidence is unnecessary. Before any further physical trial, review wiring and external storage power, establish measured load and reserve, and verify workload termination and recovery under supervision. A cold boot with no interactive session remains a separate question.

## Installed NUT behavior and physical limits

Obtuse has Ubuntu NUT 2.8.1-3.1ubuntu2, `usbhid-ups` and
`apc550@127.0.0.1`. The native monitor is masked. The installed
`/usr/lib/systemd/system-shutdown/nutshutdown` checks `upsmon -K` and
runs `upsdrvctl shutdown` only if the configured POWERDOWNFLAG is valid.
Primary-mode upsmon FSD establishes a shutdown sequence and a flag for
that late hook. FSD can persist in the data server until restarted.
Do not use it as a reversible power-transfer test. The package can
optionally wait and reboot to handle a power-return race. No such option
was enabled here. Normal Guardian host-mode requests use PID 1 and never
set FSD or create POWERDOWNFLAG.

Read-only discovery lists `shutdown.reboot`, `load.off.delay` and
`driver.killpower`, as well as other commands. The absence of an
advertised `shutdown.return` is not conclusive. NUT 2.8.1 usbhid-ups
tries return, then reboot, then delayed off in its driver shutdown path.
The APC HID mapping includes Back-UPS ES delayed shutdown and reboot.
A protocol acknowledgment does not prove that this firmware interrupts or
restores output as intended. [NUT 2.8.1 driver](https://github.com/networkupstools/nut/blob/v2.8.1/drivers/usbhid-ups.c#L824-L846) · [APC mapping](https://github.com/networkupstools/nut/blob/v2.8.1/drivers/apc-hid.c#L409-L430)

Utility may return before commitment, during OS shutdown, or after the
output drops. In the first case no commitment is needed if the rule
clears and policy permits cancellation. After commitment the application
does not cancel PID 1 shutdown. With continuous output neither BIOS AC
recovery nor a normal reboot is implied. A depleted battery can cut
power before applications flush. Size thresholds from observed
load, usable battery duration, worst-case workload shutdown time and
a reserve. Keep the existing **30 seconds** as the provisional outage
threshold. The suspicious 7% reported load and runtime remain advisory.

## 1. Controlled Obtuse reboot

**Independent first gate.** Verify an owner-approved maintenance window,
console access, and the current observed safeguards. Capture a pre-boot
ID and status using these commands. Only the owner-approved host session
then issues the reboot.

```sh
app="$HOME/.local/libexec/nut-guardian/nut-guardian"
runtime="$XDG_RUNTIME_DIR/nut-guardian"
cat /proc/sys/kernel/random/boot_id
"$app" --runtime "$runtime" status --json
systemctl --user is-enabled nut-guardian.service
systemctl is-enabled nut-monitor.service
sudo systemctl reboot
```

Keep the verified installer backup and a local recovery path. This
procedure causes only a host reboot and does not qualify UPS output or
the smart switch.

## 2. Post-boot service and telemetry

**After 1, or independently read-only on the running host.**

```sh
cat /proc/sys/kernel/random/boot_id
loginctl show-user obtuse -p Linger
systemctl --user show nut-guardian.service -p ActiveState -p ActiveEnterTimestamp -p WatchdogTimestamp
journalctl --user -b -u nut-guardian.service -n 30 --no-pager
upsc apc550@127.0.0.1 ups.status
"$HOME/.local/libexec/nut-guardian/nut-guardian" --runtime "$XDG_RUNTIME_DIR/nut-guardian" status --json
```

Confirm a changed boot ID after reboot, fresh OL samples, advancing
watchdog, live alerts, and simulated shutdown. Historical commitment is
diagnostic. Any current missing or degraded evidence should be explained
before physical tests.

## 3. Wiring repair and utility transfer observation

**Independent electrical prerequisite for 4, 5 (if an outage is
needed), 9 and 10.** A qualified electrician repairs and checks the
grounding fault, transfer arrangement and outlet protection. Do not
use the UPS to compensate for a wiring fault. Before approved utility
transfer, leave Guardian simulated and arrange local supervision,
independent outlet observation, a way to restore utility promptly, and
a console poweroff plan. Run a read-only watcher during transfer:

```sh
while sleep 2; do
  date -Is
  upsc apc550@127.0.0.1 ups.status
  upsc apc550@127.0.0.1 battery.charge
done
```

Compare actual OL and OB times against transfer observations. Restore
utility immediately if communications fail unexpectedly, electrical
warnings occur, or the host loses output early. Verify restoration and
logs before scheduling a longer test.

The owner completed the first short transfer on December 5, 2026 at
07:15 CST. [The physical results](BEEPER.md#obtuse-physical-observation--december-5-2026)
record the simulated commitment, successful independent notifications
and confirmed temporary mute. Grounding repair and capacity testing
remain open.

## 4. Battery performance qualification

**After 3 and with independent instrumentation.** Use an approved,
measured representative load, monitor UPS output and battery status,
and time transitions using the same watcher plus a known independent
AC load meter. Prefer an isolated/test load or a controlled shutdown
with backup and console protection. Record the usable interval to the
first agreed stop condition, the actual workload flush/stop time, and a
reserve before unexpected battery loss. Stop on early LB, unstable
output, abnormal temperature/alarm or loss of visibility. Restore
utility immediately and allow recharge between trials. Never treat this
unit's load/runtime estimates as calibrated limits.

## 5. Audible alarm control

**Read-only discovery independent. A transfer trial follows 3 if needed.**
Use `upscmd -l apc550@127.0.0.1` and
`upsc apc550@127.0.0.1 ups.beeper.status`. Approve only this kind of
dedicated local user in the root-controlled `upsd.users` for hardware
that advertises both commands:

```ini
[guardian-beeper]
    password = <owner-provisioned-private-value>
    instcmds = beeper.mute
    instcmds = beeper.enable
```

Do not add SET, FSD, wildcard commands, aliases, or output-control
permissions. Enable or reload authorization only in a separately
approved NUT maintenance step. Start with an attended enable/restoration
check. For the owner-approved routine-alarm trial use the interactive
password prompt rather than command-line secrets:

```sh
upscmd -u guardian-beeper apc550@127.0.0.1 beeper.mute
upsc apc550@127.0.0.1 ups.beeper.status
upscmd -u guardian-beeper apc550@127.0.0.1 beeper.enable
```

Record the prior reported state and actual audible result. Relic's
example assigns mute to confirmed ordinary battery operation and enable
to critical warnings where supported. Firmware may ignore a command,
lack readback or mute all alarms, including critical ones. In that case
use a safe verified hardware setting and leave Guardian unmanaged.
Never induce an electrical fault to test a warning.

## 6. Production credential delegation (optional isolated system role)

**Independent approval before system migration with live providers.**
Review the root-owned socket and service templates, the actual dynamic
UIDs, effective overrides, and cgroup IP filters. With the root-controlled
release already staged, the authorized credential owner runs:

```sh
./deploy/delegate-notification-credentials.sh
sudo install -m 0644 deploy/notifier/*.socket deploy/notifier/*@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl start nut-guardian-notify-pushover.socket nut-guardian-notify-email.socket
```

The projector reads each authoritative source under its owner UID and
pipes only the needed provider fields to mode-0600, root-owned files in
`/run`. PID 1 gives each distinct DynamicUser only its own credential
bundle. Root-only files disappear on reboot. Re-provision before enabling
delivery after reboot, or request separate approval for a reviewed boot
projection service. Missing projections degrade the relevant capability
with bounded outbox deferral. No shared file is mounted in a worker.

systemd cgroup enforcement denies loopback, link-local, RFC1918, carrier
NAT and private IPv6 destinations, except the designated resolver stub
addresses 127.0.0.53/54. Unix sockets cannot be newly opened by the
worker. This is private-network exclusion on kernels that enforce the IP
filter, not a strict provider destination allowlist. Public addresses
may change, and routed infrastructure on public ranges is not excluded.
A private SMTP relay is intentionally blocked. Before production,
verify these controls, DNS and one owner-approved delivery per
provider in the actual worker sandbox.

## 7. User-to-system migration and rollback (optional isolated system role)

**After the intended observability prerequisites and, for armed mode, 8
and distinct owner approval.** Copy the current operator profile into a
separately reviewed target file and compare endpoint, rule/action names,
alert budgets and capabilities. Never arm the source observation service.
While utility and communications are stable, use:

```sh
./deploy/migrate.sh to-system /absolute/path/to/reviewed-system.toml host_shutdown
# For a system observation-only rehearsal choose observation as the last argument.
# To restore the original owner profile:
./deploy/migrate.sh to-user /home/obtuse/.config/nut-guardian/guardian.toml observation
```

The tool rejects an active outage, failure of communications, pending
protective commitment or notification handoff, a different UPS, and an
already enabled/active destination. It saves both state layers, moves the
newest safe same-boot snapshot, prevents concurrent runtime ownership,
and restores the original service on injected startup failure. It keeps
the source disabled after successful replacement. Check both managers
and the active status before enabling any effects.

## 8. Harmless production broker qualification

**Independent of physical power transfer.** For the selected Obtuse
user role, use the exact commands in [user-service procedure 2](OBTUSE-USER-SHUTDOWN.md#2-harmless-production-authorization-trial).
The optional dedicated system role uses [Owner Qualification](OWNER-QUALIFICATION.md)
procedure 4. Each trial uses its own socket and cannot power off the
host. Verify a same-UID process outside the named unit is rejected.

## 9. Graceful host shutdown

**After 1–4 and 8, console and workload review, and explicit activation
approval.** Verify manual recovery assumptions first, including the
smart switch's restore setting and BIOS AC recovery. The selected user
role uses the [reviewed profile and installer](OBTUSE-USER-SHUTDOWN.md#3-arm-only-after-physical-gates-and-explicit-approval)
without scope migration or credential projection. Confirm both alert
endpoints and live host capability in `status --json`. Perform only the
supervised, approved utility-transfer event. Timestamp commitment,
last workload exit and verified OS halt, and check that UPS output
remains available. Restore utility and use the approved local or
downstream switch recovery only after confirming graceful halt.
If there is an unsafe result, restore utility, use the console, and
return to the validated observation profile after recovery. Do not
treat broker acceptance as evidence of actual host shutdown.

## 10. UPS output interruption and unattended restoration

**Separate deferred capability. This is not a gate for Obtuse manual
recovery.** Owner must approve a dedicated test load and the native
primary upsmon model, including who owns FSD and the late hook.
Validate `POWERDOWNFLAG` location and permissions, ensure exactly one
controller, and establish expected measuring points at the UPS output,
switch output, utility input and BIOS. Only a separately validated
native-controller procedure can arm the output path. Observe actual
output interruption, startup delay, return before/during shutdown,
and subsequent stable boot on a non-production load. Compare the
installed fallback semantics with measured results. There is no
qualified 0.3.2 power-control command to run on Obtuse.

[Additional Relic context](BEEPER.md) · [Independent acceptance review](../audit/acceptance-0.3.1/REPORT.md)
