# Operations and troubleshooting

## Deployment paths

| Item | User manager on Obtuse | System manager |
| --- | --- | --- |
| Executable and optional tools | `~/.local/libexec/nut-guardian/` | `/usr/local/libexec/nut-guardian/` |
| Unit | `~/.config/systemd/user/nut-guardian.service` | `/etc/systemd/system/nut-guardian.service` |
| Config | `~/.config/nut-guardian/guardian.toml` | `/etc/nut-guardian/guardian.toml` |
| Persistent state | `~/.local/state/nut-guardian/state.json` | `/var/lib/nut-guardian/state.json` |
| Runtime | `$XDG_RUNTIME_DIR/nut-guardian/` | `/run/nut-guardian/` |
| Logs | `~/logs/nut_guardian/` | `/var/log/nut-guardian/` |

The user service runs as the owning account and needs a systemd user session.
Obtuse already has linger enabled, allowing the service to start even when
the owner is logged out. The system scope uses a dedicated unprivileged system
user. Both have `NoNewPrivileges=yes` and a 20-second systemd watchdog. Check for an existing instance before
installing with a different scope. The dry-run system-wide install (owner password)
uses the same repository installer:

```sh
./deploy/install.sh --system --profile config/obtuse.toml
```

## Live commands on Obtuse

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

For the active Obtuse setup, credential reuse, event policy and exact test
commands, see [Obtuse live notifications](OBTUSE-NOTIFICATIONS.md).

The default profiles emit notification events to configured audit outputs.
To add delivery, define one `notify` action per channel, append either or
both to each applicable rule, and use separate alert-only rules for bounded
reminders. This keeps protective actions one-shot. Configure recovery
messages by listing actions in `recovery_actions`. Rule run counts and
last-dispatch evidence persist for restart deduplication. Delivery is
best-effort. A provider timeout may occur after delivery, so retries can
occasionally duplicate an alert.

Example Obtuse email action (create or edit as part of a full TOML file):

```toml
[actions.email_owner]
kind = "notify"
retries = 1
template = "{host} / {ups} / {rule} / {severity}\n{snapshot}"
command = { argv = ["/home/obtuse/.local/libexec/nut-guardian/notify.py", "email", "--shell-env", "/home/obtuse/.config/obtuse/env", "--recipient-env", "NOTIFY_GUARDIAN_EMAIL_ADDRESS"], timeout_ms = 10000 }
```

PythonEmailNotify is optional. Generic profiles may use literal assignments.
The active Obtuse profile instead sources the shared Bash export file at
runtime via `--shell-env`. The adapter supports the existing Pushover private
JSON with `pushover.token` and `pushover.user`, or the documented legacy
`NOTIFY_PUSHOVER_APP_TOKEN` and `NOTIFY_PUSHOVER_MALACHI_USER_KEY` in a
private file. Select `pushover` in argv and supply the credential path.
Credentials stay outside the repo and process arguments carry paths only.
The adapter requires an owner-readable mode-0600 file. A system service
account needs its own credentials and optional Python dependency.

After the operator approves a delivery test, run
`"$app" --config "$cfg" notify-test email_owner` or use the configured Pushover
action ID. Tests use mocked providers during automated qualification. The
initial deployment made no outbound deliveries.

## Storage and lifecycle

Obtuse writes `telemetry.jsonl`, `events.jsonl` and `guardian.log` with journal
events. Rotation occurs at 2,000,000 bytes or a UTC day boundary. Normal
telemetry is sampled every 60 seconds and abnormal at 5 seconds. Audit
warnings flush immediately. Buffered data flushes every 15 seconds.
The external-retention profile delegates deletion. A Retention Engine
template is in `deploy/retention-job.conf`. Review it with `--show-plan`
before enabling removal in the owner's canonical retention configuration.
No other repository or retention schedule was modified for this install.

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

## Troubleshooting

| Symptom | Check |
| --- | --- |
| No connection | Check `systemctl status nut-server nut-driver@NAME` and `upsc NAME@127.0.0.1` |
| NUT responds but data is invalid | Check missing or conflicting `ups.status`, and the NUT driver journal for USB disconnects |
| Profile rejects startup | Verify the absolute paths and run `validate --initial` and inspect the reported TOML line or policy error |
| Text/event files missing | Check log settings, directory owner, free space and journal error reports |
| Recovery inhibited | Check phase, workload ownership, stability requirements, attempts, lockout and state persistence |
| Beeper advertised but unverifiable | Check read-only capability and reported state and see beeper qualification |
| Runtime output stale | Check service PID, journal, snapshot age and current boot identity |

## Controlled reboot qualification, owner approval required

Capture current service and NUT state, verify the active dry-run profile,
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

See [owner qualification](OWNER-QUALIFICATION.md) for scoped activation,
exact trial unit commands and rollback. An installer rollback restores
previous installed assets. Keep its private state and operator config
snapshots when evaluating a downgrade.
