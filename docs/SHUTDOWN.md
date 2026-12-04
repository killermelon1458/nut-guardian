# Shutdown policy

## Obtuse dry-run thresholds

| Observation | Eligibility and action |
| --- | --- |
| First fresh `OB` | Save the first observed outage time using Linux boot time |
| Continuous outage reaches 5 s | Utility-loss audit and notification event |
| Outage reaches 15 s | Prepare and schedule a request. The direct 30 s rule can advance this deadline |
| Outage reaches 30 s | Commit a simulated graceful host shutdown |
| Fresh `OB LB` | Commit a simulated emergency graceful shutdown immediately |
| Charge <50% with `OB` | Commit after two consecutive valid low-charge samples |
| Communication loss for 10 s after last confirmed `OB` | Commit at this time or honor the earlier saved deadline |
| Communication degradation for 15 s | Warning event |
| Communication loss for 60 s | Critical event |
| Communication lost after confirmed `OL` | Notify and record status. Communication loss alone issues no shutdown request |
| Two consecutive, fresh `OL` observations | Cancel an eligible uncommitted preparation and close the outage. Issue a utility-restoration event if the loss rule activated |
| Fresh `RB` | Battery maintenance event |
| Fresh `OVER` | High-severity overload event |
| UPS-reported load and estimated runtime | Advisory readings excluded from protection |
| Hooks, beep controls and external alert delivery | Disabled in the installed initial profile |

Polling is every 2 s with up to two 400 ms acquisitions per cycle. Durations
start at observation, so eligibility is evaluated at polling resolution.
Communication timers and pending deadlines survive same-boot restarts. A
single online reading never clears an outage or cancels a queued request.

## Arbitration

Rules are ordered by descending priority and then ascending rule identifier.
Within each category the first eligible rule wins. An emergency commits before
preparation, cancellation or recovery. A freshly eligible graceful request
also overrides simultaneous cancellation. Existing preparation is cancellable
only on a fresh positive online streak and an eligible cancellation rule.
Repeated shutdown events in the same incident share one commitment. Dry-run
commitment clears after verified restoration so future outages can be observed.
Live commitment persists through service restart on the same boot.

System priority grants best-effort preparations the configured preparation
window. Hook priority permits outstanding designated critical hooks to extend
the window up to the configured absolute maximum measured from preparation
start. Hooks can finish early. A new emergency bypasses both windows. Known
deadlines limit acquisition work in the loop. Linux scheduling and storage
latency still apply. A canceled preparation terminates remaining hook
process groups. An already completed side effect retains its state.

## Modes and native NUT

- `dry_run` records simulated commitment and effects. The repository installer
  and installed initial units enforce dry run and keep beeper management unmanaged.
- `host_shutdown` with `shutdown.arm = true` uses the fixed host helper through
  noninteractive sudo. The helper requests a normal systemd poweroff. The fixed
  helper must be installed in a root-owned location and separately authorized.
- `nut_managed` with `shutdown.arm = true` uses a separately provisioned fixed
  helper to request NUT FSD at commitment. Treat this integration as deferred
  until a dedicated test confirms shutdown ordering, UPS behavior and startup.

Ubuntu package NUT 2.8.1 supplies `upsmon` and `upssched`. A primary `upsmon`
can publish FSD, coordinate its clients, set `POWERDOWNFLAG` and invoke its
configured shutdown command. FSD starts the native shutdown flow and has no
place in the cancellable phase. `upssched` is an optional timer helper called
from `upsmon` notifications. Using it as a second timer controller would create
competing policy. Obtuse's installed `nutshutdown` systemd shutdown hook invokes
`upsmon -K` to check the flag, then `upsdrvctl shutdown` late in system shutdown
when the flag is valid. NUT versions, driver configuration, operating mode and
UPS capability affect actual behavior. The installed system has the native
monitor masked, so Guardian leaves FSD and POWERDOWNFLAG untouched.
[NUT v2.8.1 upsmon source](https://github.com/networkupstools/nut/blob/v2.8.1/clients/upsmon.c) ·
[NUT upssched](https://networkupstools.org/docs/man/upssched.html) ·
[NUT UPSMON manual](https://networkupstools.org/docs/man/upsmon.html)

Host shutdown stops Linux. UPS output shutdown removes power from the outlets
and depends on hardware support. Utility restoration energizes the UPS input.
UPS output restart behavior and the computer's BIOS AC recovery setting
independently determine whether a host powers on. The driver advertises
power-affecting commands, with `driver.flag.allow_killpower=0` during inspection.
No output interruption, power-return behavior or BIOS setting was qualified.

Before a separately authorized live test, review the policy and outage budget.
Use a fresh state directory for the live unit. Ensure the root-controlled
helper is fixed, owned by root, immutable to the service account and authorized
with an exact argumentless sudoers entry (sudoers argument specifier `""`).
Confirm the noninteractive privilege path in an isolated test harness. The
initial system units set `NoNewPrivileges=yes`. Any live privilege mechanism
needs a separately reviewed unit. For native NUT qualification, use dummy NUT
hardware and a stand-in shutdown command first, then plan hardware
qualification with the owner. The sample helpers are source artifacts.
