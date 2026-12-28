# Audible alarm management

Alarm management is off by default (`[alarm] enabled = false`). Some UPS models
advertise `beeper.enable`, `beeper.disable` and `beeper.mute` through NUT. Support
and behavior vary, so check each device. `config/example-monitoring-only.toml`
includes a conditional mute rule, a critical warning override and a restoration rule.

A rule may select `enable`, `disable`, `mute` or `restore` with a
`beeper` action. Activate after a delay using the rule duration. Persistent
disable additionally requires `allow_disable = true`. Restoration uses the
recorded enabled or disabled state when the policy began. A previously
disabled state can be restored only if disable is allowed. A fresh `LB`,
`RB` or `OVER` suppresses mute and disable attempts, and an enabled override
is requested when Guardian had tracked a suppressing intent.

The daemon discovers commands on each control attempt using `LIST CMD` on
a separate connection. It only permits the three canonical beeper commands,
avoids duplicate acknowledged mutes, verifies `ups.beeper.status` where
available, and retries transient failures with bounded backoff. Acknowledged,
requested, desired, reported and verified states are distinct. The firmware
can ignore a command or use a global beeper policy that cannot preserve all
critical alarms while selectively muting routine beeps.

Status inspection and simulation:

```sh
nut-guardian --config PROFILE capabilities
nut-guardian --config PROFILE validate
nut-guardian --config /path/to/alarm-simulation.toml simulate samples.jsonl
```

For the simulation copy, use dry run and set `alarm.enabled = true`. The CLI
uses only a local decision engine. No live command test is available in the
initial installer. For a subsequent authorized hardware trial, first observe
the device's capabilities and reported state, then provision narrowly scoped
localhost credentials in the server's `upsd.users`. Example authorization:

```ini
[guardian-beeper]
    password = <private value>
    instcmds = beeper.mute
    instcmds = beeper.enable
```

Use only the necessary named commands. Omit `actions = SET`,
`actions = FSD`, `instcmds = ALL` and unrelated instant commands. Keep the
credential file private, mode 0600, owned by the account running Guardian. Put
the username and password on separate lines, using ASCII alphanumeric,
period, underscore or hyphen. NUT authentication for this operation is
restricted to a loopback address. The service reads credentials without
passing them as process arguments.

Test a distinct, reviewed configuration under an unprivileged account with
unarmed host mode, no production hooks and isolated state. That arrangement
can qualify beeper controls independently of shutdown authorization. Start
with an explicitly authorized enable test and check the reported status.
Confirm the effect of any subsequent mute test against device documentation
and observed hardware behavior under approved electrical conditions. Stop
after unexpected results. Keep auto-disable inactive until the operator
qualifies that behavior.

For hardware qualification, explicitly set `beeper = "live"` under
`[capabilities]`, with `host_shutdown = "disabled"` and
`ups_output = "disabled"` for the isolated trial. Use
`beeper = "simulated"` for approved test fixtures. Shipped production
profiles do not acquire new live alarm privileges on upgrade. See the
[qualification guide](QUALIFICATION.md).

## Temporary mute, release and shutdown

A routine mute rule can mute the alarm after a period of sustained battery
operation. The `release` action clears the temporary request after confirmed
restoration and lets the firmware restore its own beeper state. It sends no NUT
command. Outside shutdown Guardian protects reported LB, RB and OVER alarms and
requests enable if needed.

```toml
[alarm]
enabled = true
credentials = "/path/to/private/beeper.credentials"
enable_on_startup = true
shutdown_disable_ms = 300
```

`shutdown_disable_ms` is a separate, explicit authorization for `beeper.disable`
during a committed live host shutdown dispatch. It does not require or enable
`allow_disable`, which remains the permission for general policy rules. The
shutdown-specific attempt may override LB, RB and OVER. It has a single total
budget including queue wait and credential loading, and an expired job is skipped
before NUT I/O. The broker request follows even if the alarm lane is busy, NUT is
unreachable or authorization is rejected. A retry can make another bounded attempt.
Simulated host shutdown never sends this command.

On the next boot Guardian checks fresh reported state, requests enable if needed
and verifies the result on later telemetry. A model that cannot report the setting
remains unverifiable even if NUT acknowledges the command. A timeout can leave the
outcome uncertain. Shutdown-time disable, audibility after halt and startup
re-enable require an attended qualification.

## Owner-only credential rotation and authorization

Use a trusted interactive terminal. Disable shell tracing. Choose a
new unique password of 24–128 characters from ASCII letters, digits,
period, underscore and hyphen. Enter it in the existing
`[guardian-beeper]` stanza using `sudoedit /etc/nut/upsd.users`.
Maintain one stanza for this account. Grant only mute and enable
until persistent disable is separately approved. At that later
qualification, add the explicit `instcmds = beeper.disable` entry.
The file should contain the following non-secret fields in that stanza:

```ini
[guardian-beeper]
    password = <enter the new private value in the editor>
    instcmds = beeper.mute
    instcmds = beeper.enable
```

Verify in the editor that the stanza has exactly those grants for the
selected stage, with no `actions`, `upsmon` role, wildcard, or other
instant-command entry. Verify there is no second stanza for the account.
Save using the original NUT file permissions. Separately, while logged
in as the account that runs Guardian, enter the same password twice at
the private prompts to write the Guardian file:

```bash
(
  set +x
  set -eu
  umask 077
  dir="$HOME/.config/nut-guardian"
  install -d -m 0700 "$dir"
  IFS= read -rs -p "New guardian-beeper password: " secret
  printf '\n'
  IFS= read -rs -p "Repeat password: " confirm
  printf '\n'
  [[ "$secret" == "$confirm" && "$secret" =~ ^[A-Za-z0-9._-]{24,128}$ ]]
  temp=$(mktemp "$dir/.beeper.credentials.XXXXXXXX")
  trap 'rm -f -- "$temp"' EXIT
  printf '%s\n' guardian-beeper "$secret" > "$temp"
  unset secret confirm
  mv -fT -- "$temp" "$dir/beeper.credentials"
  stat -c '%a %U %n' "$dir/beeper.credentials"
)
sudo systemctl reload nut-server.service
systemctl is-active nut-server.service
upsc UPS@127.0.0.1 ups.beeper.status
upscmd -l UPS@127.0.0.1
```

Expect mode 600 and the Guardian account as owner, active NUT service and valid
telemetry. The command listing verifies what the UPS advertises. The
account's effective grants come from the reloaded stanza. During a
separately approved test, verify the allowed commands through Guardian
and inspect the acknowledgment and reported state. Never probe for
denied privileges by issuing FSD, SET or output-control commands on
the real UPS. If reload fails, keep Guardian beeper management disabled
and correct the stanza before retrying. [NUT 2.8.1 user authorization](https://networkupstools.org/historic/v2.8.1/docs/man/upsd.users.html)

## Persistent silence option

In a local copy of `config/example-monitoring-only.toml`, uncomment `disable_routine`,
set `alarm.enabled` and `alarm.allow_disable` true, provide the private
two-line credentials, and select `beeper = "live"`. Change only the
`routine_alarm` rule's `when` to `no_critical_alarm` and set
`actions = ["disable_routine"]`. Remove that rule's online recovery
fields so the suppression is maintained online and after a cold boot.
Keep the high-priority critical alarm rule and the existing verification
of reported state. Start with simulated beeper capability. Host
shutdown and UPS output control remain disabled.

Grant the NUT account only the commands the UPS supports. In an owner-supervised
trial, confirm reported disabled state and actual silence, then verify
whether the configuration survives utility return and full UPS output
loss/restoration. If it resets, Guardian reapplies the persistent desire
after boot if fresh telemetry permits. Hardware faults without usable
status indicators cannot be restored by software. Some models have a
single global audible control and may suppress critical signals too.
If critical warnings cannot be independently preserved, choose temporary
mute, unmanaged audible alarms, or accept that loss of audible protection
explicitly.
