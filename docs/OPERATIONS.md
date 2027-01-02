# Operations and troubleshooting

## Deployment paths

| Item | User manager | System manager |
| --- | --- | --- |
| Executable and optional tools | `~/.local/libexec/nut-guardian/` | `/usr/local/libexec/nut-guardian/` |
| Unit | `~/.config/systemd/user/nut-guardian.service` | `/etc/systemd/system/nut-guardian.service` |
| Config | `~/.config/nut-guardian/guardian.toml` | `/etc/nut-guardian/guardian.toml` |
| Persistent state | `~/.local/state/nut-guardian/state.json` | `/var/lib/nut-guardian/state.json` |
| Runtime | `$XDG_RUNTIME_DIR/nut-guardian/` | `/run/nut-guardian/` |
| Logs | `~/logs/nut_guardian/` | `/var/log/nut-guardian/` |

The user service runs as the owning account and needs a systemd user session.
Enable linger with `loginctl enable-linger` so it starts at boot and keeps
running when the owner is logged out. The system scope uses a dedicated unprivileged system
user. Both have `NoNewPrivileges=yes` and a 20-second systemd watchdog. Check for an existing instance before
installing with a different scope. The dry-run system-wide install (owner password)
uses the same repository installer:

```sh
./deploy/install.sh --system --profile /path/to/host-profile.toml
```

## Live commands

```sh
app="$HOME/.local/libexec/nut-guardian/nut-guardian"
cfg="$HOME/.config/nut-guardian/guardian.toml"
runtime="$XDG_RUNTIME_DIR/nut-guardian"
systemctl --user status nut-guardian.service
journalctl --user -u nut-guardian.service -n 40
"$app" --config "$cfg" validate --initial
"$app" --runtime "$runtime" status --json
"$app" --config "$cfg" telemetry
"$app" --config "$cfg" capabilities
"$app" --config "$cfg" --runtime "$runtime" reset-lockout workload_name
"$app" --config "$cfg" --runtime "$runtime" reset-latch rule_id
"$app" version
```

Status exposes current telemetry and trust labels, active rules, attempted
workload recoveries and lockouts, the shutdown countdown and recovery stability,
retry, observation and timed-release countdowns. Use
`status_age_ms` and `status_boot_matches` to assess snapshot validity alongside
systemd's process state. The runtime file refreshes on every poll using the
runtime filesystem. Live telemetry and capability commands use read-only NUT
queries. A manual lockout reset requests an asynchronous state transition.

Replay JSON Lines in ascending time order. Each line uses `wall_ms`,
`raw` (a mapping of NUT names to string values), `error` (null or a
description), and an optional top-level `boot_ms`. Logged telemetry also
contains the compatible sample field. For example:

```sh
printf '%s\n' '{"wall_ms":1,"raw":{"ups.status":"OB LB"},"error":null}' |
  "$app" --config "$cfg" simulate -
```

## Notifications

See [Notifications](NOTIFICATIONS.md) for the adapter, credential formats and testing.

The default profiles emit notification events to configured audit outputs.
To add delivery, define one `notify` action per channel, append either or
both to each applicable rule, and use separate alert-only rules for bounded
reminders. This keeps protective actions one-shot. Configure recovery
messages by listing actions in `recovery_actions`. Rule run counts and
last-dispatch evidence persist for restart deduplication. Delivery is
best-effort. A provider timeout may occur after delivery, so retries can
occasionally duplicate an alert.

## Storage and lifecycle

With all outputs enabled Guardian writes `telemetry.jsonl`, `events.jsonl` and
`guardian.log` plus journal events. The profile sets rotation and sampling. Audit
warnings flush immediately. Buffered data flushes every 15 seconds.
With `retention = "external"` another tool must delete old archives. An example job
is in `deploy/retention-job.conf`.

A repeat installer run is the upgrade mechanism. Build the new release and
rerun the same install command. The installer stages artifacts, validates
the configuration, checks NUT communication, backs up existing files, starts
the unit and verifies the status. On startup failure it restores the prior
unit and artifacts and attempts to restore their prior service state.
Backup directories are printed after successful installation.

To manually roll back a user install, stop the service, restore the trusted
`binary` and `unit` backup to the table paths with modes 0755 and 0644,
respectively, and restore any corresponding optional adapter files. Run
`systemctl --user daemon-reload`, validate configuration compatibility and
start the service. The installer snapshots operator configuration, primary and redundant safety state and the initialization marker. Back up configuration and state before an approved
downgrade that changes their schemas. For system scope use root-owned
backups and perform the fixed-path copies with sudo. The uninstaller
`./deploy/uninstall.sh --user` (or `--system`) releases the service and
executable. It preserves configuration, credentials, state and logs.

## Upgrading an armed user service

The [user-service shutdown role](USER-SHUTDOWN.md) has root-owned parts that the user
installer cannot change: `/usr/local/libexec/nut-guardian/nut-guardian` and the four
`nut-guardian-broker-user*` units. Upgrade them together with the service. Between
steps 3 and 4 the broker rejects the still-running old process, so Guardian cannot
shut down the host. Do this only on stable utility power.

1. Build the release, render the units and validate the profile with the new binary.
2. Back up the root-owned binary and the installed broker units.
3. Install the new binary and rendered units as root, then run `sudo systemctl daemon-reload`.
4. Run `./deploy/install.sh --user --mode host_shutdown`, with `--replace-profile --profile FILE`
   if the profile changes.
5. Confirm in `status --json` that host shutdown is effective `live`.

To roll back, restore the root-owned binary and units, run `sudo systemctl daemon-reload`,
then restore the user files from the installer's backup and restart the user service.

### From 0.3.2 to 0.4.0

- The user broker units must name the operator account. The 0.4.0 executable rejects
  the 0.3.2 units, and the 0.3.2 executable rejects the 0.4.0 units.
- The notification adapter's default credential names use the prefix `NUT_GUARDIAN`.
  A profile that reads differently named variables must add `--env-prefix PREFIX`.
  The 0.3.2 adapter rejects that option, so change the profile in the same installation
  with `--replace-profile`.
- Pushover JSON files with a `pushover` object work unchanged.
- The credential delegation script takes its source files as arguments.
- State files need no migration.

### From 0.4.0 to 0.4.1

- Replace all four broker units with the executable. They now log to the journal and
  let a slow broker finish. Updating only the executable keeps the old 4-second limit.
- Existing profiles work unchanged. `{snapshot}` now produces a short summary. For the
  clearest messages, change templates to `{summary}` as in
  [notifications](NOTIFICATIONS.md#message-text).
- Protection alerts wait for confirmation on utility power. Review
  [`[protection_alerts]`](CONFIGURATION.md#protection-alerts). A 0.4.0 executable
  rejects a profile that has this section.
- State files need no migration in either direction.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| No connection | Check `systemctl status nut-server nut-driver@NAME` and `upsc NAME@127.0.0.1` |
| NUT responds but data is invalid | Check missing or conflicting `ups.status`, and the NUT driver journal for USB disconnects |
| Shutdown protection unavailable | `journalctl -u 'nut-guardian-broker*'` names the reason for each refusal. A `capability_check_slow` event means the host was too busy to start the broker promptly |
| Profile rejects startup | Verify the absolute paths and run `validate --initial` and inspect the reported TOML line or policy error |
| Text/event files missing | Check log settings, directory owner, free space and journal error reports |
| Recovery inhibited | Check phase, workload ownership, stability requirements, attempts, lockout and state persistence |
| Beeper advertised but unverifiable | Check read-only capability and reported state and see beeper qualification |
| Runtime output stale | Check service PID, journal, snapshot age and current boot identity |

## Controlled reboot qualification, owner approval required

Capture current service and NUT state, verify the active profile,
private state backup and access to the host console. Schedule a maintenance
window and obtain explicit owner approval. Check NUT server and driver boot
enablement, the Guardian user unit's default.target dependency, and user
linger. Leave `nut-monitor.service` masked. After a permitted reboot, compare
boot identifiers and inspect `journalctl --user -b -u nut-guardian`. Confirm
that Guardian starts before interactive login, tolerates either startup order,
acquires healthy telemetry and records no new commitment based on old state.
Compare watchdog timestamps, runtime and durable generation, and archive
paths. Reboot testing and physical outage testing are separate qualifications.

## Independent activation

The default installer mode validates dry run. Use `--mode observation` for
a reviewed profile with selected live notification, alarm or contained
external effects and with live host and UPS output control disabled.
The installer preserves the current operator TOML. Review and replace
an existing profile explicitly after validation. The approved host-mode
installer checks the dedicated identity, root paths, telemetry and recorded
harmless trial prerequisites before switching artifacts, then verifies
current host broker availability under the actual service.

See [qualification](QUALIFICATION.md) and [user-service shutdown](USER-SHUTDOWN.md)
for scoped activation, trial commands and rollback. An installer rollback restores
previous installed assets. Keep its private state and operator config
snapshots when evaluating a downgrade.
