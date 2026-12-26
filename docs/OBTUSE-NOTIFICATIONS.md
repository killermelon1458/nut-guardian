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
| PythonEmailNotify | `/home/obtuse/.config/obtuse/env` | Guardian's `notify.py email --shell-env` validates a private regular file owned by its runtime UID and sources it with noninteractive Bash. Only the four SMTP connection values and Guardian’s selected recipient pass through an anonymous pipe. The adapter passes that address to the system-installed PythonEmailNotify with the explicit `recipient=` argument. |

The authoritative Obtuse conventions specify Bash `export` syntax with LF
line endings. The file is a trusted Bash input and remains in its original
location. A systemd `EnvironmentFile=` or generic dotenv parser is a
different loading mechanism. Example syntax with fictional values:

```bash
export OBTUSE_SMTP_SERVER="smtp.example.invalid"
export OBTUSE_SMTP_PORT=587
export OBTUSE_EMAIL_USERNAME="alerts@example.invalid"
export OBTUSE_EMAIL_PASSWORD='fictional password'
export OBTUSE_EMAIL_DEFAULT_RECIPIENT="relay@example.invalid"
export NOTIFY_GUARDIAN_EMAIL_ADDRESS="operator@example.invalid"
```

Guardian's email actions specify `--recipient-env NOTIFY_GUARDIAN_EMAIL_ADDRESS`.
`NOTIFY_PUSHOVER_EMAIL_ADDRESS` is the existing email-to-Pushover relay
address. `NOTIFY_REGULAR_EMAIL_ADDRESS` is the existing general-purpose
mail recipient. `OBTUSE_EMAIL_DEFAULT_RECIPIENT` matches the relay and is
passed as the default by existing callers that use it. Guardian selects its
own recipient per message. An absent selected variable fails the adapter
without falling back to the relay.

The adapter suppresses loader and library output. It does not put secrets
in argv, Guardian's configuration, logs, or Git. It uses the SMTP library's
STARTTLS and the Pushover HTTPS API. The shared files stayed in place with their original ownership and permissions.
The only credential-file change was appending the dedicated recipient export.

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

## Pushover settings for the generated user profiles

The generator and future armed user profile choose delivery settings per
action. Existing operator files retain their settings until migrated.

| Events | Sound | Priority |
| --- | --- | --- |
| Utility loss, battery replacement, communication loss, recovery lockout | warning | 1 |
| Low battery, overload, simulated shutdown decision, armed commitment | emergency | 1 |
| Shutdown unavailable, terminal failure, unconfirmed progress, uncertain safety state | emergency | 1 |
| Provider availability fault | warning | 1 |
| Utility, communication or protection restored, startup, previous commitment, test | default (omitted) | 0 |

Priority 1 bypasses quiet hours without requesting repeated delivery or
acknowledgment. The shared protection failure action uses
`--provider-failure-sound` for the exact provider availability rules.
The ordinary `--priority` and `--sound` options apply to Pushover only.
Without them, critical severity selects priority 1 and all other severities
select 0, with the sound omitted. The fixed system notification worker
uses that legacy behavior. Email remains independent.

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

During initial activation on 2026-12-04, one designated `notification_test` was accepted by each
provider through the installed Guardian CLI in transient user units
running as `obtuse` with NoNewPrivileges. Device and inbox receipt
were independently reviewed by the owner, who found that the global email
default pointed to the Pushover relay. No actual UPS fault or power action was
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

On 2026-12-04 at 11:25:26 CST, Guardian restarted with the dedicated Gmail
recipient selected for all 11 email actions. SMTP accepted one email-only
test through the installed Guardian CLI. Inbox receipt remains for the
owner to confirm. This change sent no Pushover test and preserved existing
event rules and budgets. The operator rollback copy is
`~/.config/nut-guardian/guardian.toml.pre-independent-email.20261204T112524`.

In 0.3.1, Pushover and email have independent routine and critical workers.
The bounded outbox records deferral, expiration, rejection, handoff and
receipt. Critical cooldowns distinguish the event rule, so an outage
notification can no longer spend the shutdown-failure event's cooldown.
Previous-boot budget timestamps are discarded instead of re-anchored.
The installed Obtuse configuration retains the existing recipient export,
event definitions and send-retry setting.
