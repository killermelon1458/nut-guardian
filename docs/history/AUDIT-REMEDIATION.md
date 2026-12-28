# Independent audit remediation

Original source revision `79aad648a4144eaf04ce7a4c7fce848ed856f24d`
(implementation `ddbb77d`), deployed version 0.1.0. The complete original
report, harnesses, fixtures and output are in [audit/](../../audit),
preserved by `8e30bc0`. Implementation, release and regression tests are
in `a09bb0f` (0.2.0). Each matrix entry below maps to that implementation
commit unless its disposition identifies future work. User-unit compatibility
and the F-18 deployment correction are in `58b1c8e`. The audit was rerun
from scratch checkouts. The original conclusions and tests are unchanged.

| Finding | Disposition | Implementation and qualification |
| --- | --- | --- |
| F-01 Critical, boot loop | Fixed | Clear current-boot authorization on boot-ID change and retain prior facts as history. Original C1 produced zero repeat commitments. A supplemental daemon fixture removes the runtime checkpoint, changes both disk-copy boot IDs and checks that historical commitment remains solely diagnostic. Rust covers prior committed and uncommitted outage with fresh OL, OB, OB LB, absent, WAIT and contradictory input. |
| F-02 High, failed/ambiguous request | Fixed | Per-boot attempt state, actual dispatch timestamp, accepted/rejected/uncertain results, bounded retry, sticky acceptance and terminal status/critical alert. Original same-boot and failed-helper guarantees held. Original black-box made five rejected unarmed requests and exposed terminal failure. New tests cover after-dispatch crash, deduplication of acceptance, and terminal notification. |
| F-03 High, live privilege boundary | Partially fixed | A dedicated account uses an exact systemd broker request under NoNewPrivileges, with separate authorization templates and preflight checks. The dry profile fallback keeps monitoring when live validation fails. Rust mock submission, JS policy tests and the fallback daemon fixture passed. Live host broker authorization and end-to-end poweroff remain approval gates. Native UPS-output authorization is withheld. |
| F-04 Medium, storage delays | Fixed | Independent durable writer, dedicated shutdown dispatch, monotonic actual request timestamps and loop-progress watchdog. Original 8-second fault injection repeated. Supplemental daemon fixtures held durable sync indefinitely or returned EIO, observed watchdog traffic and timely simulated dispatch. Installed runtime checkpoint is on tmpfs. |
| F-05 Medium, loss of state | Fixed | Redundant disk copies, same-boot runtime checkpoint, initialization marker, operational warnings and recovery quarantine. Original intact, corrupt and deleted cases held. Complete known loss is covered separately, with optional prolonged unknown-power policy. Simultaneous loss of all evidence remains an information limit. |
| F-06 Low, restart gates | Fixed | Activation duration start survives process restart subject to re-observed truth. Sample streaks require fresh observations. Original C8 fired across 16-second restart intervals. |
| F-07 Low, cancellation | Fixed | A valid cancellation rule can finish the minimum two-sample confirmation even with `samples=1`. Untimed preparation expires. Original accepted-cancel guarantee held. |
| F-08 Medium, hook isolation | Fixed | Bounded configurable workload lanes and locking, plus independent preparation and shutdown dispatch. Original independent mitigation held. Supplemental test checks a stalled workload, recovery in another lane, same-workload ordering and fast shutdown rejection. |
| F-09 Medium, advisory bypass | Fixed | Arbitrary executable and notification adapters are subject to trusted predicates through Boolean and recovery logic. Generic exec is one-shot per activation, deduplicated and rate limited. Nested condition and adapter bypass tests passed. Obtuse load and runtime remain advisory. |
| F-10 Low, blocked journal | Fixed | File and journal writers use separate bounded queues. The original blocked-stdout fixture continued to write file audit and timely commitment. |
| F-11 Low, stale buffered protocol reply | Fixed | Remove complete unsolicited lists already buffered before a fresh command, reconnect on partial data and reject unsolicited socket bytes. The original duplicate-response guarantee and normal fragmented, malformed and fault cases held. NUT remains a trusted-peer protocol without request IDs. |
| F-12 Low, notification backoff | Fixed | Command and notification lanes are separate. Supplemental test verifies command completion within 500 ms while notifications retry. |
| F-13 Info, dry-run notifications | Deferred with justification | Explicitly configured notification adapters remain permitted during ordinary dry runs for qualification and alerting. Obtuse has no active notification actions and profile fallback strips them. The original dry-run characterization still holds. |
| F-14 Low, uncertain ownership | Fixed | An audited operator command can reconcile idle uncertain ownership to unowned and discard the pending action. It grants no right to restart a workload. Automatic recovery still refuses uncertain ownership. A daemon fixture checked the administrative action kept the lockout and acquired no ownership. |
| F-15 Info, detached hook descendant | Deferred with justification | Per-action termination supervises a process group. A separate-session descendant still escapes per-action cancellation, as the original test confirms. Service shutdown cleans its cgroup on systemd. Qualify per-hook cgroup containment or prohibit daemonizing and remote hooks before activation. |
| F-16 Info, attribution | Fixed | Previous boot information is labeled history. Commit, actual dispatch and worker start have distinct timestamps and correlated action IDs. The real daemon fault fixtures expose the timing. |
| F-17 Info, FSD and other flags | Partially fixed | External FSD emits a critical diagnostic. Native operations remain with the NUT primary. BYPASS/OFF without an OL/OB determination remain unknown, intentionally. |
| F-18 Medium, hardening | Partially fixed | Root-controlled system profile and explicit broker design, hardened user and system unit templates and verified no capabilities/NNP on Obtuse. User scope intentionally shares the interactive identity for observation. System-scope deployment and live policy integrity remain to qualify. |
| F-19 Medium, boot startup and supervision | Requires hardware qualification | Enabled user target, linger, readiness/watchdog pings and bounded restart retry verified without reboot. Original restart storm held. Follow the controlled reboot procedure to qualify startup before login and real NUT boot ordering. |
| F-20 Low, temporary compiler | Fixed | Conventional user-local Rustup and Cargo locations, Rust 1.85.1 pin, cached offline release build, committed dependency lock and ARM build procedure. The original temporary environment was retained. |

## Interpretation of unchanged tests

The audit designated 24 Rust tests as guarantee checks and seven as
characterizations. The 16 daemon runs carry guarantee verdicts in their
JSON results. The original result was 28 of 40 guarantees held and 12
falsified. The remediated result and observed timings are in
[0.2.0 qualification](QUALIFICATION-0.2.0.md).

Four original characterizations intentionally fail on the remediated
behavior. They assert that the old defect still occurs.

- `audit_characterize_dry_run_reboot_after_unclosed_outage_simulates_commit`
  expects one commitment on restored power. The remediated count is zero.
- `audit_characterize_exec_bypasses_trust_and_once_per_activation`
  expects acceptance of the advisory-driven executable. Validation rejects it.
- `audit_characterize_notification_backoff_delays_exec_actions` expects
  at least seven seconds of delay. The separate execution lane returns
  promptly.
- `audit_characterize_corrupt_state_discards_protection_history` asserts a
  literal count of source occurrences of `uncertain_start`. This no longer
  reflects behavior. Redundant recovery and quarantine have behavioral tests.

The original black-box boot fixture changes only the primary state file.
The same-boot checkpoint and redundant snapshot remain intact in that
fixture, so the supplemental boot test changes both durable copies and
removes the volatile checkpoint. The original journal fixture's
`side_effect` string is hardcoded. Its observed file-audit record count
is the evidence for the fix. No original assertion or assertion threshold
was edited.
