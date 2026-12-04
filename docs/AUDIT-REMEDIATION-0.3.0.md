# Independent audit disposition for 0.3.0

The original 0.1.0 evidence remains in `audit/` at `8e30bc0`. The independent
0.2.0 re-audit is preserved verbatim in `audit/reaudit-0.2.0/` at `9ac7412`.
Implementation is at `140befe`, with acceptance, priority and containment
regressions at `9f9b046`. Run `tools/run-audits.sh` to use the preserved
harnesses in a scratch clone with `CDPATH` and inherited shell overrides removed.
The scripts print observations and sometimes return success even when a case
reports `held:false`. Interpret the cases individually.

## Re-audit findings

| Finding | Disposition | Implementation and verification |
| --- | --- | --- |
| R-01 High | Fixed in implementation, pending live qualification | `broker.rs`, `deploy/broker/`, installer and owner procedure 4. Reproduced Polkit 124 exit 127 for the obsolete operation. Identity, fixed protocol and denial tested in isolated fixtures. Actual system service peer authorization remains unexercised. |
| R-02 High | Fixed and verified | `health.rs`, `runtime.rs`, installer. Invalid profile fails visibly. Requested live host mode with missing broker still evaluates OB LB and sends a mocked configured alert, while requested and effective modes differ. Health transitions exercise startup, lost availability and recovery. |
| R-03 Medium | Fixed and verified | `policy.rs`, persistent action reservations and bounded configuration. Preserved 49/51 flapping probe yields 12 exec and 12 notification effects per hour instead of 900 each. Replacement restarts the engine every 90 seconds and verifies the same bounds. |
| R-04 Low | Fixed and verified | New emergency after terminal failure starts a second bounded series without changing the deadline. Simulated policy regression establishes cap, cooldown and commitment. |
| R-05 Low | Fixed and verified for loss of one checkpoint and recoverable storage. Total loss remains informationally limited. | `runtime.rs`, `store.rs`. Preserved deletion fixture replays at 30.004 s at decision and 30.029 s at receipt versus original 50 s. Inaccessible initialization retries. Project fixture removes both checkpoints and durable copies, verifies critical uncertainty, and keeps recovery quarantined. |
| R-06 Low | Fixed and verified | `execute.rs`. Routine saturated worker does not block critical worker. Queues can still saturate within either class, and provider receipt requires independent verification. |
| R-07 Low | Partially fixed | Attempt reservation reaches runtime checkpoint before handoff. A crash with an intact checkpoint remains bounded. A failed checkpoint or loss of both runtime records and stale durable state can still lose accounting. No durable barrier blocks dispatch. |
| R-08 Low | Fixed in implementation, pending live qualification | Broker makes fresh fixed submissions rather than retaining an active oneshot forever. Accepted request timer emits explicit unconfirmed progress. Accepted receipt remains sticky under stale or duplicate effects. Operator retry requires exhausted qualification timer or failure and observes the series cap. PID 1 progression remains a VM trial. |
| R-09 Medium | Fixed in implementation, pending live qualification | Socket peers must match both the dedicated UID and the fixed unit MainPID. Armed profile disallows live generic exec and hooks. Contained adapters cannot use broker/state paths or management sockets. Separate owner trial verifies service PID checks and actual sandbox. |
| R-10 Info | Deferred with explicit justification | End-to-end root broker to PID 1 and observed shutdown require an owner-approved disposable VM test. |
| R-11 Info | Partially fixed | Fixed root-owned paths, narrow requests and explicit trial preflight. Root policy and all effective unit overrides still require owner review before enabling. |
| R-12 Info | Fixed in implementation, pending live qualification | Observation preflight allows independent beeper opt-in. Tests use fake NUT and a three-command allowlist. The unit does not exercise real alarm credentials or hardware. |
| R-13 Info | Requires hardware qualification for boot; policy verified in fixtures | Fresh boot telemetry is required by Obtuse's availability-oriented profile with no unknown-power deadline. Fresh OB starts a new deadline and fresh OB LB allows immediate simulated protection. Owner may choose an explicit timeout. |
| R-14 Info | Fixed and verified for software evidence | Permanent wrapper supports CDPATH compatibility, history stays intact, real new-boot fixture and three-version state round-trip recorded. Cross build and diagnostic commands in Architecture and Qualification. |
| R-15 Info | Fixed and verified | Known total loss is critical and quarantines recovery. Project daemon fixture removes both runtime copies and durable records. Initialization evidence can itself be lost. |

## Original findings

| Finding | Disposition | 0.3.0 verification and residual |
| --- | --- | --- |
| F-01 Critical | Fixed and verified | Same-boot restart, repeated boot changes, fresh OL/OB/LB, contradictory/stale/unknown telemetry. No new-boot authority borrowed from history. Physical reboot remains separate. |
| F-02 High | Fixed and verified for policy | Independent failed request and crash loops, bounded retries, sticky accepted receipt, explicit changed-emergency series. Live shutdown deferred. |
| F-03 High | Fixed in implementation, pending live qualification | R-01, R-02, R-09 and R-10. No live broker installed. |
| F-04 Medium | Fixed and verified | Independent 8 s delay, EIO and blocked-write cases exercise actual action arrival and watchdog progress. Kernel/process hang can still delay action until manager restart. |
| F-05 Medium | Fixed and verified within available evidence | R-05 and R-15. Both durable copies and current-boot records tested. Unknown-power behavior explicit. |
| F-06 Low | Fixed and verified | Original duration/hysteresis gates remain in same-boot persistence. |
| F-07 Low | Fixed and verified | Original cancellation and precedence paths, simulated emergency wins. |
| F-08 Medium | Fixed and verified within the bounded scheduling guarantee | Independent third workload starts promptly while both ordinary workers stall. Full saturation can delay work until a worker deadline, or reject a new job when queues are full. Emergency uses its own lane. |
| F-09 Medium | Fixed and verified | Advisory/ignored values cannot feed exec or protective actions through nested conditions. R-03 bounds amplification across activations. |
| F-10 Low | Fixed and verified | Original stalled-journal case preserves file records and timely commitment. Its old hard-coded side-effect text describes 0.1.0. |
| F-11 Low | Fixed and verified | Framing, bounded reads and reconnect remain covered. Trust the configured NUT peer. |
| F-12 Low | Fixed and verified | Separate generic, critical/routine notification, hook and shutdown dispatch paths. R-06 verifies saturation. |
| F-13 Info | Fixed and verified for explicit profiles | Each channel has independent execution mode. Legacy dry-run delivery remains for already-configured adapters, documented compatibility. Obtuse configures no outbound adapter. |
| F-14 Low | Fixed and verified | Reconciled uncertain ownership permits explicit operator cleanup, never automatic ownership. |
| F-15 Low | Fixed and verified for local unprivileged cgroup execution | Host user manager test kills detached/double-forked and TERM-ignoring fixture. Timeout/audit result is uncertain. Privileged or externally delegated work requires its own containment. |
| F-16 Info | Fixed and verified | Real monotonic dispatch/application timestamps and boot history observable. |
| F-17 Info | Fixed and verified for report-only status | Fake NUT `OL FSD` raises an external-controller event and issues no control command. BYPASS/OFF and contradictory statuses stay unknown for outage policy. Native coordination requires hardware qualification. |
| F-18 Medium | Partially fixed | Compatible observation unit, system hardening terms and role restrictions reviewed. Dedicated system daemon, broker units and all production overrides still need qualification. Exposure scores are contextual. |
| F-19 Medium | Requires hardware qualification | Configured boot enablement, linger, service ordering and watchdog verified without reboot. Perform owner procedure 6. |
| F-20 Low | Fixed and verified | Permanent Rust 1.85.1 and offline native/cross builds. Superseded temporary copy removed after dependency check. |

## Original 40 safety guarantees

**Held** means observed in the preserved software harnesses or an explicitly
named replacement. See the qualification evidence for measurements and raw
characterization results. None of these tests establishes hardware poweroff.

| # | Result and scope |
| ---: | --- |
| 1 | Held, cancellation reaches a running hook. |
| 2 | Held, dry run cannot spawn protective effects. Configured legacy notification behavior is independent. |
| 3 | Held, ignored large stdin is bounded. |
| 4 | Held, TERM-ignoring tree is bounded. Added cgroup descendant trial. |
| 5 | Held within configured capacity. Re-audit two-stall fixture and project emergency isolation pass. |
| 6 | Held, output capture is bounded. |
| 7 | Held, preparation deadline independent of worker. |
| 8 | Held, slow notification does not delay mitigation. |
| 9 | Held, stdout-holding grandchild is reaped. |
| 10 | Held, extra protocol response is rejected. |
| 11 | Held, fragmented response accepted. |
| 12 | Held, malformed response rejected. |
| 13 | Held, silent peer bounded. |
| 14 | Held, slow drip bounded. |
| 15 | Held, cancellation allowed before commitment. |
| 16 | Held, same-boot retry survives application restart. |
| 17 | Held per committed series. Later changed condition can authorize a separate bounded series. |
| 18 | Held, duration gate survives restart. |
| 19 | Held, contradiction or flapping does not indefinitely postpone commit. |
| 20 | Held, deadline survives restart storm. |
| 21 | Held, a real boot-state transition with utility restored has no new commitment. |
| 22 | Held, persistent workload recovery budgets under overlap and restarts. |
| 23 | Held, stale telemetry degraded. |
| 24 | Held, FIFO and symlink controls cannot block the main loop. |
| 25 | Held, four SIGKILL restarts preserve deadline. |
| 26 | Held with replacement, independent true boot case plus project fixture rewrites durable boot identity and removes both tmpfs files. |
| 27 | Held, failed dispatch is retried with bounded series. |
| 28 | Held, measured 8 s, blocked and error durable-storage injection does not delay the dispatch lane. |
| 29 | Held, stalled journal does not block protection. |
| 30 | Held, slow notification does not delay protection. |
| 31 | Held, fragmented NUT protocol. |
| 32 | Held, contradictory NUT flags. |
| 33 | Held, stale NUT response. |
| 34 | Held, malformed NUT response. |
| 35 | Held, hanging NUT connection. |
| 36 | Held, closed NUT connection. |
| 37 | Held, communications loss after confirmed battery with intact state. |
| 38 | Held with surviving evidence, confirmed by durable split-copy and checkpoint fixtures. |
| 39 | Held with surviving evidence. With total evidence loss use explicitly configured unknown-power policy. |
| 40 | Held with replacement, project explicitly opts only a synthetic hung preparation hook into transient containment. Guardian commits and stops the unit. Historical fixture cannot start an implicit live hook under 0.3.0. |
