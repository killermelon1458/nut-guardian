# NUT Guardian 0.3.0: targeted independent verification

Date: 2026-12-04. Verifier: independent auditor of 0.1.0 (`audit/`) and 0.2.0 (`audit/reaudit-0.2.0/`).
Scope: `140befe`, `9f9b046` and `9e2e472`, plus `docs/AUDIT-REMEDIATION-0.3.0.md`,
`docs/QUALIFICATION-0.3.0.md` and `docs/OWNER-QUALIFICATION.md`. Commit `bfedf25` (notification
tooling and docs, 11:14 CST) landed during this verification. Its owner-procedure changes are reviewed in §6.
Nothing was remediated, installed, restarted, sent, or committed by this verification. No UPS command
or production-configuration change was made. All tests ran in scratch directories, with fake NUT
servers and transient *user* units that I named myself.

## 1. Identity

| Item | Value |
| --- | --- |
| Verified source | `9e2e472` (clone). `src/`, `config/` and `Cargo.*` are identical at `bfedf25` (`results/source_identity.txt`). |
| Release build (locked, offline, Rust 1.85.1 at `~/.rustup`) | SHA-256 `9d6b5bf4…967ee0`, byte-identical to the installed Obtuse executable. |
| Obtuse service at start of verification | PID 3231120, active since 10:39:44, dry run, no outbound channels. |
| Obtuse service at end | **PID 3547485, active since 11:12:19, config `4a2589f3…`, Pushover and email *live*, host shutdown simulated.** Another session restarted it through the installer, as recorded in `docs/OBTUSE-NOTIFICATIONS.md`. This verification did not. |
| Host | systemd 255.4, polkit 124. No `nut-guardian` account, no broker or trial units. `nut-monitor.service` masked/inactive. |

**Operational warning for the grounding-fault repair:** Obtuse currently has **no automatic host
protection**. Guardian simulates shutdown and the native NUT monitor is masked. During hardware
qualification, an outage will produce live alerts but no shutdown. Plan for console presence or a
manual shutdown.

## 2. Preserved evidence and replays

- `audit/` is unchanged since `8e30bc0`, and `audit/reaudit-0.2.0/` since `9ac7412` (`git diff` empty).
- The original 0.1.0 Rust harness gives 27 passed and 4 failed. All 24 guarantee tests pass. The 4 failures are the same
  characterizations explained in the 0.2.0 report: the dry-run reboot recommit, exec bypassing trust,
  notification back-off delaying exec, and a source count of `uncertain_start`. These failures now demonstrate the fixes.
- In the original 0.1.0 daemon harness, 15 of 16 cases hold. `hook` reports `held:false` because, under 0.3.0, a legacy profile can no longer start an
  implicit live hook (`hook_started:false`), not because of a deadline breach. The commit arrived at 31.04 s.
  Guarantee #40 was independently re-established through the production path (see §4).
- In the 0.2.0 re-audit Rust harness, 30 pass and 5 fail (dispositions in §3). The 0.2.0 re-audit daemon harness held in all scenarios with a
  `held` flag (details in §4).
- Project checks: `cargo test` 41/41 and `clippy -D warnings` are clean, and `fmt` is clean. Integration ran 13 tests, of which
  **2 were skipped by default**. The two containment tests are opt-in (`NUT_GUARDIAN_TEST_SYSTEMD=1`), but the qualification
  document reports all 13 as passed. I ran both opt-in tests separately, and both pass.
- Harness portability: the original scripts still default to the deleted `/tmp/nut-guardian-rust`
  toolchain, so they need `CARGO_HOME`/`RUSTUP_HOME` (which `tools/run-audits.sh` sets).

Evidence: `results/replays/` (logs plus 24 original and 8 re-audit daemon `result.json` files),
`results/project_*.log`, `results/r030_rust.log` and `results/deployment_evidence_before.txt`.

## 3. Disposition of the five 0.2.0 re-audit failures

| Test | Observed on 0.3.0 | Disposition |
| --- | --- | --- |
| `characterize_flapping_trusted_predicate_amplifies_external_actions` (expected 900/900) | 12 exec and 12 notify per hour | **Obsolete expectation.** It demonstrates the R-03 fix. |
| `characterize_hook_queue_saturation_rejects_other_workloads` (expected 4) | 3 rejected, distinct workloads `[17,18,19]` | **Obsolete count, residual behavior.** The reserve protective worker takes one job. A full shared queue still rejects other workloads' hooks. |
| `guarantee_host_deployment_preflight_can_succeed_for_unprivileged_caller` | pkcheck exit 127 | **Obsolete.** It tests the removed pkcheck mechanism. The replacement broker is **unqualified** (incomplete qualification), not falsified. |
| `characterize_terminal_failure_is_final_for_the_boot_even_at_low_battery` | 1 further request | **Obsolete for duration-initiated commitments only.** For commitments initiated directly by LB, terminal failure is still final (V-04, **remaining defect**). |
| `guarantee_rejections_retry_boundedly_then_terminal_alert_once` | 10 requests in 2 series, 2 alerts | **Obsolete count.** A second bounded series is a deliberate design (at most 3×5 = 15). The once-per-series alert passes here only because no earlier critical alert shares the action. V-01 shows it is suppressed otherwise (**remaining defect**). |

I agree with the implementing agent on three of the five. I disagree on items 4 and 5, which each mask a remaining defect.

## 4. Verification of priority areas

| Area | Result | Evidence |
| --- | --- | --- |
| **F-01 boot loop** | **Holds.** Real boot changes on OL give 0 commits. A genuine OB on a new boot commits at 30.0 s. 0.1.0 history is inert. | Re-audit `true_new_boot`, F-01 Rust guarantees |
| **F-02 retry** | **Holds** for acceptance, rejection, uncertainty, crash loops (5 requests in 20 crashes) and no recovery after commitment. See V-04 for LB-initiated escalation. | Re-audit Rust |
| **R-01 privilege architecture** | **Sound in design, unqualified.** Kernel `SO_PEERCRED` checks UID plus PID against the unit's `MainPID`. Fixed one-byte protocol. The client is non-dumpable. The trial path statically cannot reach poweroff (`(b'S') if trial => true`). Not exercised under a system manager. V-05 affects the host request. | `src/broker.rs`, `deploy/broker/` |
| **R-02 requested vs effective** | **Fixed in user/observation scope, broken in armed system scope.** There is no profile substitution. Requested and effective modes are reported, and re-probes back off from 1 to 30 s. Restoration triggers a bounded retry. A mocked alert was sent (`profile_fallback` scenario). That scenario ran under a non-dedicated UID. With the shipped system unit and dedicated account, no alert can be delivered (V-02) and alerts can be suppressed (V-01). | `src/health.rs`, `src/runtime.rs`, re-audit daemon |
| **R-03 rate limits** | **Fixed.** 12/12 per hour on the preserved flapping probe. A critical alert offered every 6 s was delivered 12 times per hour. The budget design introduces V-01 and V-03. | Re-audit Rust, `r030_characterize_budget…` |
| **Critical prioritization** | **Partial.** The routine lane no longer blocks critical alerts (implementer test). The critical lane is one worker with a queue of 8, so a second critical channel waited 8.02 s behind a hung first provider, and 3 of 12 critical alerts were rejected (V-06). | `r030_guarantee_critical_channels…` |
| **Hook saturation and containment** | **Fixed within capacity.** With 2 hung workloads at `hook_workers=2`, the third ran in 10.5 ms (it took 2.92 s on 0.2.0). In production containment, a setsid-detached, TERM-ignoring descendant was killed at the deadline (result `Uncertain`). The 2 opt-in systemd tests pass. A full queue still rejects. | `r030_guarantee_contained_hook…`, opt-in integration |
| **Shutdown retry escalation** | **Partial.** A duration commit followed by LB escalates to series 2 (10 requests). An LB-initiated commit gets 5 requests and then none for 15 min of continued LB (V-04). An accepted but stalled request gets one unconfirmed alert at 600 s, and only operator `retry-shutdown` re-submits it (by design). | `r030_*escalat*`, `r030_characterize_accepted…` |
| **Primary checkpoint loss** | **Fixed.** Deleting the primary checkpoint with stale durable state gives a commit at 30.004 s (50 s on 0.2.0), using the tmpfs journal mirror. Durable EIO gives 30.003 s. Indefinitely blocked durable writes give 31.0 s with a watchdog gap of 2.0 s or less. Kill during persistence gives 30.004 s. A whole-process hang still costs 18 s (by design; the watchdog restarts the process). | Re-audit daemon |
| **Independent notification and alarm activation** | **Holds in user scope.** `observation_only` allows live notifications and beeper with host simulated. Capability modes are per channel. A live beeper requires `alarm.enabled`, loopback NUT and absolute private credentials, and the preflight checks advertised `beeper.*`. Hardware is unqualified. | `src/config.rs`, `src/health.rs`, `src/execute.rs` |

## 5. New findings (V-series)

### High

**V-01: Critical alerts are suppressed by an unrelated preceding critical alert on the same action.**
`Engine::emit` applies the per-action budget to critical notifications: a 60 s cooldown, 12 per hour, and 60 per hour per class.
The key is `critical:<action>`, regardless of reason. Suppression only increments a counter. In the
terminal-failure path, `item.notified = true` is set anyway, so the alert is never retried.
- Reproduced with a critical page after 5 s on battery, followed by terminal shutdown failure at 48 s. Result: **0 terminal-failure alerts.**
- Reproduced with an R-02 `host_shutdown_unavailable` alert at 20 s followed by terminal failure at 48 s. Result: **0 alerts.**

These correlated sequences are the normal shape of a real failure. The same suppression applies to the unconfirmed-progress, state-loss and alarm-failure alerts.
Tests: `r030_guarantee_terminal_failure_alert_survives_preceding_outage_page` and
`r030_guarantee_terminal_failure_alert_not_suppressed_by_earlier_critical_alert`.

**V-02: In the shipped armed system configuration, no notification can be delivered.**
When `host_shutdown = live` and the process runs as `nut-guardian`, `notification()` sends every
adapter through `contained()`. The health check marks every notification channel unavailable unless
`containment_available()` holds, and that requires `/run/user/<uid>/bus`.
- `deploy/nut-guardian.service` sets `ProtectHome=yes`. According to `systemd.exec`, that makes `/run/user` inaccessible.
- The procedure creates the account with no user manager or linger.

As a result, the R-02 broker-loss alert, the terminal-failure alert, and every outage alert fail with
"systemd user cgroup containment unavailable". The installer's host readiness check only checks
`host_shutdown_unavailable:false`, so installation reports success.
Evidence: static analysis (`src/execute.rs` `notification`/`contained`/`containment_available`,
`src/health.rs` around line 150, and the unit file) plus the cited systemd documentation. It was not executed under the system manager, because installation is prohibited.
The implementer's `profile_fallback` evidence ran under a non-dedicated UID, so it does not cover this case.

### Medium

**V-03: History from a previous boot suppresses critical alerts after the new boot starts.**
On a new boot, `State::restore` sets every stored action timestamp (`action_runs`, `critical_runs`, `ordinary_runs`) to the
new boot's start time. Old timestamps are pruned only when that action next fires.
- Every action used in an earlier boot is therefore in cooldown for 60 s after startup.
- Any action with 12 historical entries is blocked for a full hour.

Reproduced: 12 alerts sent, then 5 quiet hours, then a reboot. Critical alerts 80 s and 30 min after boot: **0 sent.** This is directly relevant to
repeated power cycles during hardware qualification, and it affects the live Obtuse profile.
Test: `r030_guarantee_new_boot_critical_alert_not_suppressed_by_old_history`.

**V-04: A commitment initiated directly by low battery never escalates after terminal failure (R-04 only partially fixed).**
`request_shutdown_retry(.., emergency=true)` acts only when `!item.emergency`. An OB LB commitment gives 5
requests, then nothing for 15 min of continued LB. The only remaining triggers are a capability transition
of the broker probe or operator `retry-shutdown`. A transient PID 1 or broker rejection at LB can therefore
leave several minutes of battery unused.
Test: `r030_guarantee_emergency_initiated_terminal_failure_escalates`.

**V-05: The broker submits a cancellable poweroff job.**
`broker::serve` runs `systemctl --system --no-block start poweroff.target` with the default job
mode `replace`. `systemctl(1)` defines `poweroff` as `start poweroff.target --job-mode=replace-irreversibly`,
and states that this mode "should be used on any transaction which pulls in shutdown.target", because otherwise
later conflicting transactions can replace the job. Examples include timer- or socket-activated starts and `Restart=` restarts.
The broker has already replied `Y`, so the request stays `RequestAccepted`. Only the 600 s
unconfirmed alert follows, and V-01 can suppress it. Static analysis plus documentation. VM qualification would not reliably expose this.

### Low

**V-06: The critical lane is a single worker shared by all channels.**
The second channel's alert waited 8.02 s behind an 8 s provider stall. With 12 alerts offered, 3 were rejected. The configuration allows
a timeout of up to 120 s and up to 3 retries, so one hung channel can delay another by minutes. In the live Obtuse profile, one LB
event queues 4 critical notices (Pushover and email, `low_battery` plus `simulated_shutdown`, each with a 12 s timeout) on this single worker.

**V-07: The installer's host gate contradicts owner procedures 4 and 7.**
`install.sh --mode host_shutdown` requires the trial client unit file to *still be installed* and to have
`ExecMainExitTimestampMonotonic > 0`, meaning it completed in the current boot.
- Procedure 4's rollback removes the trial units.
- Any reboot resets the timestamp.
- Procedure 7 does not re-run the trial.
- Under `set -e`, a failing `sudo test -f` aborts without the explanatory message.

### Info

- **V-08:** While host shutdown is live, the health probe calls the root broker every 5 s. Each call is a socket-activated root unit instance plus a
  `systemctl show`, about 17,000 per day, which adds journal noise and PID 1 churn.
- **V-09:** `notify-test` calls `notification()` directly. It bypasses capability modes, the lanes, budgets and the
  argv-based channel classification. Channel classification relies on `argv[0]` being named `notify.py`, so
  `python3 …/notify.py pushover` would be classified as generic `notifications`. The one-shot procedures prove the adapter and credentials only.
- **V-10 (latent):** Contained notification units are named per action ID. A routine job and a critical job for the same action
  running at the same time would collide, and the failed launch's cleanup `systemctl --user stop` would stop the other job's unit. This is unreachable today because of V-02.
- **V-11:** A lease conflict that arrives after the 300 ms startup probe is logged as `durable_state_writer_recovered`, even though no writer runs.
- **V-12:** The implementer's 10:30 containment test left a failed transient unit
  (`nut-guardian-action-test-containment-3126469.service`, Result=timeout) in the user manager. It was not removed by this verification.

**Severity counts (new):** Critical 0, High 2, Medium 3, Low 2, Info 5.

## 6. Disposition of 0.2.0 findings and the owner procedures

| Finding | Independent disposition |
| --- | --- |
| R-01 High | Fixed in design. **Unqualified** (procedure 4 pending). V-05 applies to the host request. |
| R-02 High | **Partially fixed.** Correct in user scope. In armed system scope, alerts cannot be delivered (V-02) and can be suppressed (V-01). |
| R-03 Medium | Fixed. Side effects are V-01 and V-03. |
| R-04 Low | **Partially fixed** (V-04). |
| R-05 Low | Fixed for primary-checkpoint loss (30.004 s). Total loss is quarantined (implementer test, passed in my rerun). |
| R-06 Low | Partially fixed. Critical is separated from routine, but the critical lane serializes channels (V-06). |
| R-07 Low | Partially fixed, as the implementer states. The artificial pre-dispatch reload still gives 13 requests over 12 restarts. |
| R-08 Low | Fixed in policy (unconfirmed alert, operator retry). Weakened by V-01 and V-05. PID 1 progression is unqualified. |
| R-09 Medium | Fixed as a security boundary (UID+PID, armed mode excludes hooks and exec). It removes all notifications in armed mode (V-02). |
| R-10, R-11, R-12, R-13 | Open, pending VM or hardware qualification, as stated by the implementer. |
| R-14, R-15 | Fixed. The original harness scripts still need the toolchain environment variables. |
| Original 40 guarantees | 24/24 Rust and 15/16 daemon hold directly. #40 holds through the production contained path (my descendant test plus the opt-in prep-hook test). F-03 is still not live-qualified. |

Owner procedures:

- **Procedures 1 and 2 (as revised in `bfedf25`):** The one-shot `notify-test` sends exactly one message and changes nothing. Note V-09. The other
  session reports provider acceptance, and device and inbox receipt await the owner.
- **Procedure 3:** Already effectively applied on Obtuse at 11:12. The residual risks are V-03 and V-06.
- **Procedure 4:** Harmless as written. The trial broker only answers and runs `systemctl show`. It does not exercise the `start`
  transaction under an empty capability set (R-10), the real `Type=notify` unit, or V-02/V-05. **Do not roll back the trial
  units before procedure 7** (V-07).
- **Procedure 5:** It runs a second live Guardian instance that can send `beeper.*` instcmds to the real UPS. It needs scoped NUT
  credentials, which do not exist yet, and a hardware observation method. Alarm-failure alerts are subject to V-01.
- **Procedure 7:** Blocked as an operational configuration by V-02 (no alerts), and weakened by V-01, V-04 and V-05. A
  mechanics-only VM poweroff test is possible after procedure 4, provided the trial units are kept.

## 7. Readiness for separately approved live trials

| Trial | Verdict | Prerequisites |
| --- | --- | --- |
| 1. Pushover | **READY** for the one-shot `notify-test`, which is already accepted by the provider. **CONDITIONAL** for service alerting, which is already live on Obtuse. | Owner confirms device receipt. Accept or fix V-03 and V-06. Use distinct action IDs for alerts that must not suppress each other (V-01). |
| 2. PythonEmailNotify | Same as Pushover. | Inbox receipt confirmed. Email shares the single critical worker with Pushover (V-06). |
| 3. Harmless broker | **READY for a disposable-VM trial** (procedure 4). | Root review of the 3 trial units and the binary checksum. Keep the units installed for procedure 7 (V-07). The trial does not qualify poweroff. |
| 4. Audible alarm | **NOT READY** | Scoped NUT `beeper.*` credentials and grants, owner observation method, `alarm.enabled` in an isolated profile, and an acceptable V-01 impact. |
| 5. Graceful host shutdown | **NOT READY** for production. **VM mechanics only** after trial 3. | Fix V-02 (or adopt a separate unprivileged notifier service), V-01, V-05 and V-04. Requalify, then run procedure 7 on a VM, then do owner and workload review. |

## 8. Prioritized recommendations (for the implementing agent; not applied here)

1. **V-01:** Exempt protection alerts (terminal failure, unconfirmed progress, capability or state loss) from
   per-action cooldown, or key the budget by (action, reason). Never set `notified` when an alert is suppressed. Add a test with
   a preceding outage page.
2. **V-02:** Separate alert delivery from shutdown authority, for example with a dedicated unprivileged notifier system unit or user
   service fed from the status file, or a reviewed system-level containment mechanism. Make installer readiness require
   effective == requested for every live capability.
3. **V-05:** Use `--job-mode=replace-irreversibly` (or `systemctl poweroff --no-block`) in the broker.
4. **V-04:** Allow a bounded re-series for LB-initiated commitments while LB persists after terminal failure.
5. **V-03:** Prune budget history by wall clock or drop it on a new boot. Never refresh old timestamps to "now".
6. **V-06:** Use one critical worker per channel, or parallel critical workers with per-channel deadlines.
7. **V-07:** Align the installer gate with procedures 4 and 7, and print an explicit message.
8. Run the opt-in containment tests in the release checklist, and report them as skipped when they are skipped.
9. **Before the grounding-fault work:** Treat Obtuse as unprotected. Expect live Pushover and email alerts from real
   outages. Remember that alerts after a reboot can be suppressed (V-03).

## 9. Reproduction

- `audit/reaudit-0.3.0/run_rust_reaudit030.sh` exports HEAD to scratch, injects
  `rust/policy_reaudit030.rs` and `rust/execute_reaudit030.rs`, and runs the `r030_*` tests. 10 tests: 5 pass, and the 5 failures are
  V-01 (2 tests), V-03, V-04 and V-06. The containment test creates one transient user unit named `nut-guardian-action-r030-<pid>`.
- `audit/reaudit-0.3.0/collect_evidence030.sh` collects deployment evidence read-only.
- Preserved harnesses: clone the repository to scratch, then run `audit/run_rust_audit.sh` and `audit/run_blackbox_audit.sh` with
  `CARGO_HOME=~/.cargo RUSTUP_HOME=~/.rustup AUDIT_WORK=…`. Then run `audit/reaudit-0.2.0/run_*_reaudit.sh` with
  `REAUDIT_WORK`/`REAUDIT_RESULTS` set.
