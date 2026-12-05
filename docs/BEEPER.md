# Audible alarm management

Obtuse's UPS advertised `beeper.enable`, `beeper.disable` and `beeper.mute`
and reported its beeper enabled in read-only qualification. The live service
leaves it unmanaged. The default is `[alarm] enabled = false`. The Relic
profile includes an example conditional mute rule, critical warning override
and restoration rule. Its hardware capabilities are unknown.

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
nut-guardian --config config/obtuse.toml capabilities
nut-guardian --config config/relic.toml validate
nut-guardian --config /path/to/relic-alarm-simulation.toml simulate samples.jsonl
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
qualifies that behavior. No utility disconnection, self-test or live alarm
command was performed during initial qualification.

For 0.3.0 hardware qualification, explicitly set `beeper = "live"` under
`[capabilities]`, with `host_shutdown = "disabled"` and
`ups_output = "disabled"` for the isolated trial. Use
`beeper = "simulated"` for approved test fixtures. Shipped production
profiles do not acquire new live alarm privileges on upgrade. See the
[owner qualification procedures](OWNER-QUALIFICATION.md).

## Relic availability policy (owner decision, 2026-12-04)

The 0.3.2 Relic example prioritizes Pi-hole while the shared router and
ONT remain powered. Host shutdown and UPS output control are disabled.
The owner accepts the possibility of abrupt battery exhaustion. Relic
should start normally when its power returns. The example includes
live monitoring, distinct notification actions and startup hooks,
minimal event storage, ordinary battery alarm conditioning and
critical warning restoration. Delivery and alarm modes default off
until local sources and hardware are qualified. If later switching to
graceful host shutdown apply a separately reviewed policy, leaving UPS
output control disabled until physically qualified.

The beeper trial and minimum NUT privileges are detailed in
[physical procedure 5](PHYSICAL-QUALIFICATION-0.3.2.md). No hardware alarm
commands were issued during 0.3.2 implementation.

## Obtuse physical observation — December 5, 2026

At 07:15 CST the owner interrupted utility power. The UPS transferred to
battery and kept its output available throughout about 33 seconds of
battery operation. Guardian first detected the outage at 07:15:19.455,
committed **simulated** shutdown at 07:15:49.457 (+30.002 s), and returned
to normal after confirming utility at 07:15:53.457. The owner confirmed
receipt of utility loss, simulated commitment and restoration through
both Pushover and Gmail. During the outage the owner manually sent
`beeper.mute`, which stopped the audible beeping. The UPS again reported
`enabled` after utility returned without a manual enable command.

| Telemetry | Before transfer | During battery operation | Following restoration |
| --- | ---: | ---: | ---: |
| Reported load | 7% | 80% | 55% |
| Estimated runtime | 5,468 s | 284 s | 356 s |
| Battery voltage | 13.6 V | 11.8 V | about 13.0 V (13.1 V at 07:16:49) |
| Reported charge | 100% | 71% near restoration | 68% shortly afterward |

Load and runtime remain advisory. This trial did not measure usable
capacity. Grounding remains unresolved. The observed temporary mute
and firmware restoration do not qualify persistent disable or prove
which warning tones the firmware preserves.

## Proposed Obtuse policy

The [reviewed armed profile](../config/obtuse-armed-user.toml) includes
routine mute after five seconds of sustained battery operation. The
`release` action clears the temporary request after confirmed utility
restoration and lets firmware restore its own beeper state. This is a
local policy action with no NUT command. Outside shutdown Guardian
protects reported LB, RB and OVER alarms and requests enable if needed.

The profile leaves beeper capability disabled. The owner can separately
opt in using `capabilities.beeper = "live"` and these alarm settings:

```toml
[alarm]
enabled = true
credentials = "/home/obtuse/.config/nut-guardian/beeper.credentials"
enable_on_startup = true
shutdown_disable_ms = 300
```

`shutdown_disable_ms` is a separate, explicit authorization for
`beeper.disable` during a committed live host shutdown dispatch.
It does not require or enable `allow_disable`, which remains the
separate permission for general policy rules. The shutdown-specific
attempt may override LB, RB and OVER. The worker gives the attempt a
single total budget including queue wait and credential loading. It
skips an expired job before beginning NUT I/O. The broker follows even
if the alarm lane is busy, NUT is unreachable, or authorization is
rejected. Acknowledgment is tracked independently of hardware status.
A retry can make another bounded attempt. Simulated host shutdown
never sends this disable command, even with routine beeper control live.

On the next boot Guardian checks fresh reported state and requests
enable if needed. It verifies the reported state on subsequent fresh
telemetry and uses the existing bounded reconciliation rules. A model
that cannot report the setting remains unverifiable even if NUT
acknowledges the command. The timeout can make a command outcome
uncertain if NUT received it before the deadline. Physical
shutdown-time disable, audibility after halt, and startup re-enable
require an attended qualification.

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
in as the Guardian operator `obtuse`, enter the same password twice at
the private prompts to write the Guardian file:

```bash
(
  set +x
  set -eu
  umask 077
  test "$(id -un)" = obtuse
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
upsc apc550@127.0.0.1 ups.beeper.status
upscmd -l apc550@127.0.0.1
```

Expect mode 600 and owner `obtuse`, active NUT service and valid
telemetry. The command listing verifies what the UPS advertises. The
account's effective grants come from the reloaded stanza. During a
separately approved test, verify the allowed commands through Guardian
and inspect the acknowledgment and reported state. Never probe for
denied privileges by issuing FSD, SET or output-control commands on
the real UPS. If reload fails, keep Guardian beeper management disabled
and correct the stanza before retrying. [NUT 2.8.1 user authorization](https://networkupstools.org/historic/v2.8.1/docs/man/upsd.users.html)

## Relic persistent silence option

Keep the default monitoring profile or qualify a persistent variant.
In a local copy of `config/relic.toml`, uncomment `disable_routine`,
set `alarm.enabled` and `alarm.allow_disable` true, provide the private
two-line credentials, and select `beeper = "live"`. Change only the
`routine_alarm` rule's `when` to `no_critical_alarm` and set
`actions = ["disable_routine"]`. Remove that rule's online recovery
fields so the suppression is maintained online and after a cold boot.
Keep the high-priority critical alarm rule and the existing verification
of reported state. Start with simulated beeper capability. Host
shutdown and UPS output control remain disabled.

Use only supported commands in the Relic account. In an owner-supervised
trial, confirm reported disabled state and actual silence, then verify
whether the configuration survives utility return and full UPS output
loss/restoration. If it resets, Guardian reapplies the persistent desire
after boot if fresh telemetry permits. Hardware faults without usable
status indicators cannot be restored by software. Some models have a
single global audible control and may suppress critical signals too.
If critical warnings cannot be independently preserved, choose temporary
mute, unmanaged audible alarms, or accept that loss of audible protection
explicitly. No Relic hardware behavior was verified.
