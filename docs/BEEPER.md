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
