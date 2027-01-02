# Configuration reference

Use a complete TOML file. Unknown fields, invalid references, cycles,
unsupported modes, unsafe command arguments and conflicting controls within a
single action sequence fail validation. Configuration files contain paths and
policy. Store credentials separately.

| Scope | Fields |
| --- | --- |
| Top level | `server` numeric socket address including port, `ups`, `host`, `poll_ms`, `timeout_ms`, `retries` (0–2), `mode`, `hook_workers` (1–8, default 2), `exec_min_interval_ms` (100–60,000, default 250) |
| `shutdown` | `arm`, `hook_priority`, `preparation_secs`, `max_deferral_secs` (≤120 s), `attempts` (1–10), `retry_secs` (1–60), `request_timeout_ms` (100–5,000, default 3,000), `probe_timeout_ms` (`request_timeout_ms`–15,000, default 10,000), optional `unknown_power_shutdown_secs` (5–3,600), `failure_notify` |
| `protection_alerts` | `confirm_secs`, `restore_secs`, `min_interval_secs`, `reminder_secs`, `recurring_failures`, `recurring_window_secs`. See [protection alerts](#protection-alerts) |
| `trust` | Per NUT metric `trusted`, `advisory` or `ignored`. Unlisted metrics are advisory |
| `alarm` | `enabled`, `credentials`, `allow_disable`, `attempts`, `backoff_secs`, `reconcile_secs`, `notify` |
| `recovery` | `stability_secs`, `interval_secs`, `attempts`, `window_secs`, `observe_secs`, `reset_secs`, `lockout`, `release_secs`, `notify` |
| `workloads.NAME` | Complete recovery override for a shared workload key |
| `logging` | `telemetry`, `events`, `text`, `journal`, `severity`, `sampling`, `change_thresholds`, `normal_secs`, `abnormal_secs`, `rotate_bytes`, `rotate_secs`, `calendar_secs`, `external_rotation`, `retention`, `max_age_secs`, `max_files`, `max_bytes`, `buffer_bytes`, `flush_secs` |

Named conditions in `[conditions]`:

| Kind | Fields |
| --- | --- |
| `all`, `any`, `not` | `of` name list for the first two, one name for `not` |
| `numeric` | `metric`, `op` (`lt`, `le`, `gt`, `ge`, `eq`, `ne`), `value` |
| `flag` | `flag`, `present` (default true) |
| `power`, `previous_power` | `is` (`online` or `battery`) |
| `communication` | `healthy` boolean |
| `communication_elapsed`, `outage_elapsed` | `seconds` from the first detected observation |
| `shutdown_clear` | No additional fields |

Comparisons with missing, malformed or stale numeric readings return unknown.
Known decisive branches can resolve a composite condition. Otherwise unknown
propagates. Unknown resets consecutive samples and continuous rule gates and
cannot trigger recovery. Only explicitly trusted numeric conditions may drive protective, beeper,
generic executable or external notification adapter actions. This applies
through nested Boolean expressions and independent recovery conditions.
Advisory values may drive internal log rules and appear in notification
payloads. External reminders have at least 30 seconds of cooldown and at
most 10 runs. A generic command also has a per-action deduplication floor
of one second and a single bounded, rate-limited dispatch queue. Fresh NUT replies with missing or contradictory
power status are classified as degraded. The collector timestamps transport
snapshots. NUT does not expose a per-variable USB sampling timestamp.

A `[[rules]]` entry uses `id`, `when`, an optional `recover_when`,
`duration_secs`, `samples`, `recovery_secs`, `recovery_samples`,
`priority`, `severity`, `latch`, `cooldown_secs`, `max_runs`, `actions`
and `recovery_actions`. Activation and recovery have separate gates. A
separate recovery threshold implements hysteresis. The default recovery
condition is the logical inverse of activation, with unknown preserved.
Cancellation always requires at least two fresh online samples. An earlier
one-sample rule remains eligible as confirmation completes. Untimed
preparation expires at the maximum deferral window. Latched rules require manual release before normal recovery qualification.
Notifications can repeat per active rule with cooldown and a finite run
count. Rules containing protective actions execute once per activation.

| Action kind | Fields |
| --- | --- |
| `log` | `message` written to enabled audit outputs |
| `notify` | `command`, `retries`, `template` |
| `exec` | `command` |
| `mitigate`, `recover` | `hook` |
| `prepare` | optional `hooks` list and `shutdown_after_secs` |
| `shutdown`, `emergency`, `cancel` | no additional fields |
| `beeper` | `request` of `enable`, `disable`, `mute` or `restore` |

Commands use `argv` (absolute executable plus arguments), `timeout_ms`,
optional `cwd`, literal `env` map and optional matching `uid` and `gid`.
Hook definitions additionally use `workload`, `critical`, `order`,
`parallel_group` and `failure` (`continue` or `stop_group`).
The executor uses an explicit environment and receives context via stdin.

Logging sampling policies are `interval`, `change` (changes in raw
telemetry, rate limited), `abnormal`, `event_only` and `disabled`.
`calendar_secs = 86400` uses UTC day boundaries. Elapsed rotation uses time
since the active file was opened. External rotation reopens replaced inodes.
In `change` mode, a nonempty `change_thresholds` map selects metric-specific
minimum absolute deltas. Status, availability and selected metric validity
changes also count. Internal retention limits each archive stream by
age, count or bytes at rotation.
Active files remain outside the archive budget. Disable telemetry entirely
using `telemetry = false`. Routine telemetry is buffered and uses no fsync.

`shutdown.failure_notify` takes configured notification action IDs. A missing
unknown-power timeout selects availability when no fresh or retained
confirmed power evidence exists. An explicit timeout selects protection
after that many seconds of prolonged unknown power.

`logging.retention = "external"` delegates archival deletion.
`logging.retention = "none"` leaves archive deletion manual. Both settings
leave Guardian's rotation policy independently configurable.

## Capability selection in 0.3.0

The optional section below is a complete observation profile. Its entries
default to these values, even when only one entry is present in the table.

```toml
[capabilities]
telemetry = true
logging = true
notifications = "disabled"
pushover = "disabled"
email = "disabled"
exec = "disabled"
mitigation = "disabled"
recovery = "disabled"
preparation = "disabled"
beeper = "disabled"
host_shutdown = "simulated"
ups_output = "disabled"
```

The modes for effects are `disabled`, `simulated` and `live`. The packaged
`notify.py` selects `pushover` or `email` from its first argument. Other
notification adapters use `notifications`. No notification mode enables
host shutdown. `host_shutdown = "live"` requires `shutdown.arm = true` and
a verified broker. `ups_output = "live"` is rejected in this release.
`beeper = "live"` requires `alarm.enabled`, private credentials and a
loopback NUT endpoint. Live hooks and exec require the contained systemd
mode. A host-authorized configuration cannot also enable live hooks or
generic exec.

An existing profile without this table keeps its legacy dry-run behavior,
including its explicitly configured notification adapters. Older live
generic actions, hooks and alarm commands require explicit opt-in. The
installer verifies the existing
operator configuration before replacing the unit or executable.

Routine notify and generic exec use `[action_budget]` defaults of
`cooldown_secs = 60`, `window_secs = 3600`, `max_runs = 12` per action ID
and `global_max_runs = 60`. Critical notices have a separate global budget
and worker. The engine persists execution reservations. Budget validation
also caps supported rates when operators override defaults. Rule duration,
consecutive samples, hysteresis, recovery stability, repeats and cooldown
still apply. Suppressed routine dispatches are summarized in audit logs.
Emergency shutdown and necessary mitigation have separate capacity and do
not spend routine action tokens.

`status --json` exposes each requested, available and effective capability,
a prerequisite reason, the last successful verification time and outstanding
action failures. The daemon rechecks transient prerequisites using bounded
backoff up to 30 seconds. It retains the requested profile and rule decisions
while a prerequisite fails. Set `shutdown.failure_notify` to the owner alert
action IDs to enable critical failure alerts. Without a live channel,
failures remain visible in status and logs. Invalid profiles fail startup
visibly. A disabled telemetry path does not fabricate successful samples.

## Protection alerts

Guardian checks every live capability about once a minute, and more often while one
fails. Status, logs and shutdown retries use each result at once. Notifications go
through an incident first, so one slow check does not page anyone.

```toml
[protection_alerts]            # These are the defaults.
confirm_secs = 60              # 0–600
restore_secs = 300             # 0–86,400
min_interval_secs = 3600       # 0–86,400
reminder_secs = 21600          # 0 (off) or 3,600–604,800
recurring_failures = 5         # 0 (off)–64
recurring_window_secs = 3600   # 60–86,400
```

| Situation | Notification |
| --- | --- |
| Failure on utility power | One, after at least two failed checks over `confirm_secs` |
| Failure on battery, last seen on battery, or during preparation or commitment | Immediate, once per outage, at most every 5 minutes |
| Incident still open | A reminder every `reminder_secs` |
| `recurring_failures` short failures within `recurring_window_secs` | One "unreliable" alert |
| Healthy again for `restore_secs` | One restoration, only if the failure was announced. A recurring incident needs a quiet `recurring_window_secs` |
| New failure after a closed incident | At most one alert per `min_interval_secs` and capability, except on battery |

`confirm_secs = 0` alerts on the first failed check. Failed, stuck and committed
shutdowns have their own alerts, which these settings never delay.

`probe_timeout_ms` limits only the periodic check. `request_timeout_ms` still limits
each real shutdown attempt. The broker keeps working on a request after that limit, so
a slow host can still shut down while Guardian prepares the next attempt.

## 0.3.1 alert budgets and persistent emergency retry

Critical notification cooldowns distinguish the action and event rule.
Shutdown failure, unconfirmed progression and series number are explicit
event identities. Pending deliveries also coalesce by incident, rule,
action and severity. The configured action determines the provider.
Routine and ordinary critical hourly limits remain bounded. Reserved
protection-failure capacity is independent of telemetry-driven critical
alerts. Historical monotonic attempts remain active on same-boot process
restart. A new boot clears those timers and keeps diagnostic counts for
the previous boot. Wall-clock corrections have no effect on eligibility.

Live alerts defer for up to five minutes when a worker queue is full.
Each provider outbox reserves 16 critical and 32 routine entries.
Guardian records a delivery as handed off before entering the worker
lane. On same-boot restart it resumes pending deliveries, and reports
handed-off deliveries without a receipt as uncertain. No automatic
duplicate follows an uncertain in-flight receipt. Delivery failure and
expiry have explicit audit records. The existing per-action transport
retry setting still applies.

`shutdown.persistent_emergency_retry_secs` defaults to 300 and accepts
300–3600 seconds. A terminally rejected shutdown can start another bounded
series after this interval when fresh UPS evidence still shows `OB LB`.
Retries use the original commitment, retain recovery inhibition and never
extend the protective deadline. Accepted requests are monitored for
unconfirmed progress and are not automatically repeated just because
low battery persists.

## 0.3.2 recovery, emergency retry and notifications

`host_recovery` defaults to `"manual"`. Use `"external"` to describe
an independent recovery mechanism. Neither mode implements remote
power control. `"ups_managed"` is a deferred strategy and cannot be
armed. See [qualification](QUALIFICATION.md).

`[shutdown]` now treats fresh emergency evidence separately.
`emergency_retry_secs = 2` is the interval inside a series with
`emergency_attempts = 5`. After terminal failure, fresh low battery can
open another series after `emergency_cooldown_secs = 10`, with doubling
backoff capped by `emergency_max_backoff_secs = 30`. Ordinary terminal
failure requires ongoing battery operation and
`ordinary_terminal_retry_secs = 300`. The 0.3.1
`persistent_emergency_retry_secs` key is accepted as a compatibility
alias for the ordinary interval and no longer controls emergencies.
`retry_on_authorization_recovery` defaults to true. The incident,
current series timing, original commitment and recovery inhibition
persist across a process restart. An accepted request is not
automatically repeated. Terminal failure remains logged each series,
while repeated pages for the same commitment are limited to one
per five minutes.

Enable optional lifecycle alerts by explicitly listing existing
notification action IDs. They are not activated by package upgrade.
For example, in a reviewed profile with event-specific push and email
actions:

```toml
[lifecycle_notifications]
startup = ["push_startup", "email_startup"]
previous_commitment = ["push_previous_commitment", "email_previous_commitment"]
preparation = ["push_preparation", "email_preparation"]
commitment = ["push_commitment", "email_commitment"]
utility_restored = ["push_utility_restored", "email_utility_restored"]
protection_restored = ["push_protection_restored", "email_protection_restored"]
```

Use normal `kind = "notify"` definitions with per-provider arguments
and the template `{summary}`. Failure notification
IDs remain in `shutdown.failure_notify`. For an existing profile, avoid
adding duplicate policy-level and lifecycle notices for the same event.
Startup pages occur once per boot once fresh observations are available
or the initial 10-second wait expires. They carry current UPS evidence,
capability state and previous boot context. Historical commitment is not
proof of the shutdown cause or unattended recovery. Commitment pages
label simulated versus real effect, and receipt does not attest that
poweroff completed. All deliveries use the non-blocking provider path.
