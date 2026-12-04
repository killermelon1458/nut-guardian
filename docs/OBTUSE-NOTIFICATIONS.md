# Obtuse live notifications for Guardian 0.3.0

Obtuse uses the existing unprivileged Guardian user service. Pushover
and email are live independently. Guardian keeps telemetry and logging live,
simulates host shutdown, and leaves UPS output, beeper changes, generic
commands, and production hooks disabled. The native NUT monitor remains
masked and the shutdown broker is absent.

## Credential sources

| Channel | Existing file | Runtime loading |
| --- | --- | --- |
| Pushover | `/home/obtuse/.config/agent-notify/config.json` | Guardian's `notify.py` reads the `pushover.token` and `pushover.user` JSON keys and submits Guardian's own title, message and priority. Agent Notify's hooks, watcher and deduplication are independent. |
| PythonEmailNotify | `/home/obtuse/.config/obtuse/env` | Guardian's `notify.py email --shell-env` validates a private regular file owned by its runtime UID and sources it with noninteractive Bash. Only the five SMTP values pass to the notification process through an anonymous pipe. The system-installed PythonEmailNotify uses the established default recipient. |

The authoritative Obtuse conventions specify Bash `export` syntax with LF
line endings. The file is a trusted Bash input and remains in its original
location. A systemd `EnvironmentFile=` or generic dotenv parser is a
different loading mechanism. Example syntax with fictional values:

```bash
export OBTUSE_SMTP_SERVER="smtp.example.invalid"
export OBTUSE_SMTP_PORT=587
export OBTUSE_EMAIL_USERNAME="alerts@example.invalid"
export OBTUSE_EMAIL_PASSWORD='fictional password'
export OBTUSE_EMAIL_DEFAULT_RECIPIENT="operator@example.invalid"
```

The adapter suppresses loader and library output. It does not put secrets
in argv, Guardian's configuration, logs, or Git. It uses the SMTP library's
STARTTLS and the Pushover HTTPS API. The shared files were left in place
with their original ownership, permissions and contents.

## Events and limits

| Alert | Trigger and severity |
| --- | --- |
| Utility lost/restored | Sustained battery operation for five seconds, warning. Restoration requires two consecutive online samples after an active outage notice. |
| Low battery | Fresh on-battery low-battery flag, critical. The charge-under-50% shutdown decision requires two valid samples. |
| Critical simulated shutdown decision | The existing low-battery, low-charge, lost-communication-on-battery and sustained-outage rules share one notification action ID per channel for deduplication. The adapter labels commitment only when the event snapshot confirms it. These actions belong to the dry-run profile and must be removed when changing to an armed profile. |
| Communication lost/restored | Communication unavailable for 60 seconds, critical. Two healthy readings clear the alert. The 15-second degradation still goes to the local logs. |
| Battery replacement and overload | Reported RB or OVER flags, warning and critical respectively. |
| Protection unavailable or failed | Registered through `shutdown.failure_notify` for failed prerequisites, terminal shutdown dispatch failure, unconfirmed progress and known state loss. Live shutdown is unarmed. |
| Recovery lockout | Configured for future workloads. The current profile has no production hooks or workloads. |

Every action sends once per activation, with no transport-level retry.
Guardian's default persistent budgets apply a 60-second per-action
cooldown, 12 attempts per action per hour and 60 attempts per hour in each
of the routine and critical classes. Critical delivery uses reserved
worker capacity. The recovery message uses the severity of its owning
rule. Metric snapshots retain trust labels for advisory load and runtime.
Provider acceptance cannot establish device or inbox receipt. Queue
saturation, provider failures and ambiguous timeouts can drop a notice.

0.3.0 records `capability_available` after a prerequisite recovers, but
does not dispatch a notification for that event. It also has no direct
notification subscription to the `shutdown_committed` audit event. The
dry-run actions above cover the existing protective decision rules. A
commit reached on a later sample solely by the preparation deadline can
appear only in the audit log. Both gaps are kept for follow-up without
changing the audited binary. [Reproduction and observed output](evidence/notification-0.3.0-limitations.md).

## Qualification and future test commands

On 2026-12-04, one designated `notification_test` was accepted by each
provider through the installed Guardian CLI in transient user units
running as `obtuse` with NoNewPrivileges. Device and inbox receipt
await operator confirmation. No actual UPS fault or power action was
induced. Guardian restarted at 11:12:19 CST through the repository
installer with the original release binary preserved. The before profile
is `~/.config/nut-guardian/guardian.toml.pre-live-notifications.20261204T111218`.
The installer asset backup is
`~/.local/state/nut-guardian-installer/backup.fpkazUzZ`.

Run one selected test only when delivery is intended:

```sh
app="$HOME/.local/libexec/nut-guardian/nut-guardian"
cfg="$HOME/.config/nut-guardian/guardian.toml"
"$app" --config "$cfg" notify-test pushover_test
"$app" --config "$cfg" notify-test email_test
"$app" --runtime "$XDG_RUNTIME_DIR/nut-guardian" status --json
```

The executable returns success when the selected adapter confirms provider
submission. Verify device or inbox receipt independently. Capability health
in 0.3.0 describes whether the worker is allowed to run. Check
`action_failures` and audit receipts for delivery errors.

To reproduce the private profile from the original Obtuse baseline, run
`tools/obtuse-notification-profile.py PATH_TO_BASELINE --enable pushover --enable email`
and redirect output to a private staged file. Validate with
`--config PATH_TO_STAGED_PROFILE validate --observation`. Use
`--enable` once per channel that should be live. The script writes no
runtime files itself and refuses a profile with pre-existing notification
or hook configuration. The installer preserves the currently installed
operator configuration. For rollback, copy the above operator backup into
place with mode 0600 and restart only the Guardian user service.
