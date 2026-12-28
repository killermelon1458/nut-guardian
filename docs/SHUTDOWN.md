# Shutdown policy

## Example thresholds

These are the values in `config/example.toml`. They illustrate the timing model and
are not recommendations. Set thresholds in the host profile and
[qualify](QUALIFICATION.md) them against the real UPS and load.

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
| Hooks, beep controls and external alert delivery | Disabled in the example |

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
deadlines limit acquisition work in the loop. Linux scheduling still applies. Durable storage runs independently. A canceled preparation terminates remaining hook
process groups. An already completed side effect retains its state.

## Boot and request state

| Fresh observations after a host boot | Behavior |
| --- | --- |
| Valid online | Confirm online over two samples for cancellation or recovery. Never reissue a previous boot's commitment. |
| Battery | Start a new outage with the first valid sample. Apply normal thresholds from that time. |
| Battery with low-battery flag | Qualify the emergency rule immediately. |
| Unavailable, stale, malformed or contradictory | Report degraded communication with unknown power. The default waits for trustworthy evidence. An explicit bounded unknown-power timeout can instead commit. |
| Unexpected reboot during an outage, including a previous commitment | Preserve previous boot facts for diagnostics and apply the same fresh-observation rules. |

Within a boot, a process restart preserves the outage, preparation deadline
and committed incident. A historical commitment, rule activation, or boot
clock value cannot authorize a new boot's request. The only policy for
acting without any established power state is the opt-in
`shutdown.unknown_power_shutdown_secs`, bounded to 5–3,600 seconds.

A decision commits one boot-scoped incident and records the protective
deadline. The dispatcher marks an attempt and records both queue submission
and broker-worker start on the monotonic boot clock. A request can be
accepted, rejected, or uncertain. Rejection and uncertainty schedule retry
after `retry_secs` (default 3 s), within `attempts` (default 5) including
the initial attempt. `request_timeout_ms` defaults to 3,000 ms. A process
restart converts an in-flight attempt into an uncertain result. An accepted
request is sticky for the boot. Retries skip acquisition when already due
and do not repeat hook preparation or change the original deadline.
Failed or uncertain requests remain visible through `last_result`.
Exhaustion sets `shutdown_failed`, emits a critical event, and dispatches
configured `failure_notify` actions using the same bounded alert path.
Recovery remains inhibited after commitment, including terminal failure.

Dispatch precedes filesystem writes. A process can die after enqueue but
before the runtime checkpoint or after broker acceptance but before the
result is recorded. The root broker is designed to coalesce duplicate
starts in the same boot, and an unobserved acceptance can be retried.
The daemon cannot distinguish a kernel hang from a completed poweroff
after it stops executing. Dry-run incidents record `simulated` and reset
only after confirmed restoration.

## Modes and native NUT

- `dry_run` records simulated host and beeper effects. External
  notifications, hooks and beeper control have their own capability settings.
- `host_shutdown` can submit a real request only when explicitly armed,
  through the separately installed fixed systemd broker, in the
  [system role](SECURITY.md) or the [user-service role](USER-SHUTDOWN.md). The repository never grants that
  authorization as part of a dry-run install.
- `nut_managed` represents future native coordination. Armed mode is
  rejected until a distinct UPS-output broker and full shutdown sequence
  have been qualified.

NUT 2.8.1 primary `upsmon` may publish FSD, coordinate clients, set
`POWERDOWNFLAG`, and run its shutdown command. The installed late shutdown
hook checks that flag with `upsmon -K` before commanding UPSes off.
`upssched` can run timers within that native flow. Guardian records an
external FSD as a critical event and leaves native control with its owner.
FSD has no place in cancellable Guardian preparation. Do not run a
native `upsmon` shutdown policy for the same host alongside Guardian. Host poweroff, UPS output shutdown,
utility restoration and BIOS AC recovery are distinct events that need
their own qualification.
[NUT 2.8.1 upsmon](https://github.com/networkupstools/nut/blob/v2.8.1/clients/upsmon.c) · [NUT upssched](https://networkupstools.org/docs/man/upssched.html)

## Shutdown progression in 0.3.0

Decision, commitment, dispatch, acceptance, rejection, ambiguity, retry and
terminal failure are separate states. Each series has at most
`shutdown.attempts` dispatches spaced by `retry_secs`. A positive receipt is
acceptance of a request to PID 1. If Guardian is still running after
`accepted_watch_secs` (default 600), the daemon reports unconfirmed
progress. Only a subsequently approved administrative retry or applicable
broker recovery can reopen an accepted sequence. A material emergency can
reopen a failed sequence. The defaults allow three total series per boot
with at least 30 seconds from the previous series start. Duplicate or late
receipts remain inert. Administrative `retry-shutdown` requests are written
to the private runtime path and are still subject to commitment and budget.

Once committed, a failed or uncertain dispatch never reopens recovery or
preparation, and escalation retains the original deadline. The pre-dispatch
critical checkpoint reserves the attempt in two files on runtime tmpfs.
Durable storage never gates dispatch. After loss of all state copies, exact
attempt history and prior power evidence are unknowable. Broker requests
target an idempotent systemd unit transaction and acknowledgments cannot
prove final host poweroff. No check of completed poweroff can run on that
powered-off host.

## 0.3.1 broker transaction and low-battery escalation

The broker submits a fixed `systemctl --system --no-block
--no-ask-password --job-mode=replace-irreversibly start poweroff.target`
request. Ordinary conflicting starts cannot replace the queued
irreversible job. A privileged operator can still explicitly cancel jobs.
Acceptance remains distinct from observed operating-system shutdown.
The effect on the installed system manager must be verified in the
approved disposable VM before activation.

Previously exhausted low-battery commitments can try subsequent bounded
series. Each periodic series requires fresh current low-battery evidence
and the configured interval since the previous series began. Restored
authorization and administrative retry remain bounded by the policy.
The original commitment inhibits recovery throughout.
