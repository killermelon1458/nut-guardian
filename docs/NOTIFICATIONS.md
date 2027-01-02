# Notifications

Guardian reports events to its logs by default. External delivery is opt-in through
`kind = "notify"` actions. The packaged adapter `tools/notify.py` supports Pushover
and email through the optional PythonEmailNotify library. Any executable that reads
the JSON payload on standard input can be used instead.

Destinations, credential paths and event mappings belong in the host's profile.
They are never part of this repository.

## Credentials

Every credential file must be a regular file with no group or other access, owned
by the account that runs the adapter. The profile holds only its path.

| Source | Option | Content |
| --- | --- | --- |
| Pushover JSON | `--credentials FILE` | `{"pushover": {"token": "...", "user": "..."}}` |
| Literal assignments or flat JSON | `--credentials FILE` | The names below |
| Trusted Bash exports, email only | `--shell-env FILE` | The names below, sourced by noninteractive Bash |

Default names use the prefix `NUT_GUARDIAN`. Select another with `--env-prefix PREFIX`.

| Channel | Names after the prefix |
| --- | --- |
| Pushover | `_PUSHOVER_APP_TOKEN`, `_PUSHOVER_USER_KEY` |
| Email | `_SMTP_SERVER`, `_SMTP_PORT`, `_EMAIL_USERNAME`, `_EMAIL_PASSWORD`, `_EMAIL_DEFAULT_RECIPIENT` |

`--recipient-env NAME` selects a different recipient variable from a `--shell-env`
file. The full name must end in `_EMAIL_ADDRESS` or `_RECIPIENT`. A missing
variable fails the delivery. It never falls back to the default recipient.

The adapter suppresses library output and puts no secret in arguments or logs.

## Example actions

```toml
[actions.push_owner]
kind = "notify"
retries = 0
template = "{summary}"
command = { argv = ["/usr/local/libexec/nut-guardian/notify.py", "pushover", "--credentials", "/etc/nut-guardian/pushover.json", "--priority", "1", "--sound", "siren"], timeout_ms = 12000 }

[actions.email_owner]
kind = "notify"
retries = 0
template = "{summary}"
command = { argv = ["/usr/local/libexec/nut-guardian/notify.py", "email", "--shell-env", "/etc/nut-guardian/email.env", "--env-prefix", "SITE", "--recipient-env", "SITE_OPERATOR_EMAIL_ADDRESS"], timeout_ms = 12000 }
```

Attach action IDs to rules, `shutdown.failure_notify`, `recovery.notify` or
`[lifecycle_notifications]`, then set the channel to `live` under `[capabilities]`.

## Message text

Guardian writes a short title and message. The title names the host and the event, for
example "site: shutdown protection unavailable".

| Placeholder | Content |
| --- | --- |
| `{summary}` | What happened, then one line with power state, charge, load and runtime |
| `{snapshot}` | Same as `{summary}`. It was raw JSON before 0.4.1 |
| `{host}`, `{ups}`, `{rule}`, `{action}`, `{severity}` | Plain values |

An empty template means `{summary}`. For a policy rule, the first line of a longer
message becomes its title:

```toml
template = "Utility power lost.\n{summary}"
```

The data behind each message, including readings and earlier boot evidence, is in the
`notification_evidence` record of the local event log. Adapters still receive it as
`snapshot` in the JSON payload, next to `title` and `message`. The packaged adapter
sends only the title and message.

Repeated protection failures are grouped. See
[protection alerts](CONFIGURATION.md#protection-alerts).

## Pushover delivery

`--priority` accepts 0 or 1 and `--sound` accepts a sound ID. Without them, critical
events use priority 1, other events use 0, and the sound is left to the account
default. `--provider-failure-sound` overrides the sound for faults that affect only
a notification provider. The email channel rejects these options.

`--simulated-decision` labels a message as simulated. Use it only in profiles with
simulated shutdown.

## Limits

Each action is sent once per activation unless the rule repeats. The default budgets
are a 60-second cooldown and 12 attempts per action per hour, with separate global
budgets for routine and critical notices. See the [configuration reference](CONFIGURATION.md).
Pushover and email have independent workers, so one stalled provider does not block
the other.

Provider acceptance does not prove receipt on a phone or in an inbox.

## Testing a channel

This sends one real message. Run it only when delivery is intended.

```sh
nut-guardian --config PROFILE notify-test ACTION_ID
```
