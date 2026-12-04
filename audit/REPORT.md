# NUT Guardian 0.1.0: independent implementation and safety audit

- **Audited commit:** `79aad64` (implementation `ddbb77d`), clean `master`.
- **Date:** 2026-12-04.
- **Method:** independent source review of all of `src/`, `deploy/`, `config/` and `docs/`, followed by new adversarial tests. Two kinds of test were written for this audit: white-box Rust tests and black-box tests of the real daemon. The existing test suite was not used as evidence.
- **Limits of the audit:**
  - No defect was fixed.
  - No production file, service, NUT server or UPS was written to.
  - No sudo was used.
  - The toolchain was not moved.

## 1. Summary

The audit made 40 falsification checks: 24 white-box and 16 black-box. 28 held. **12 were falsified.** F-01 and F-02 were each falsified in both suites. Two of the falsified properties are release blockers for any live mode:

1. **A reboot after a live shutdown re-commits a shutdown on the first sample, whatever the power state.** This produces a shutdown boot loop (F-01).
2. **A committed shutdown is never retried.** This applies whether the helper failed or the process died after the commitment was saved (F-02).

Under the shipped units, live shutdown cannot work in any case:

- `NoNewPrivileges` blocks the sudo helper.
- `ExecStartPre=… validate --initial` refuses every live configuration, so the unit will not even start (F-03).

The current deployment is **dry-run only, unprivileged and observational**, and is acceptable as such (gate G0). The core protective timing held under adversarial NUT traffic, `SIGKILL` restart storms, flapping power status, hung hooks, output floods and slow notifications.

| Severity | Count | IDs |
| --- | ---: | --- |
| Critical | 1 | F-01 |
| High | 2 | F-02, F-03 |
| Medium | 6 | F-04, F-05, F-08, F-09, F-18, F-19 |
| Low | 7 | F-06, F-07, F-10, F-11, F-12, F-14, F-20 |
| Info | 4 | F-13, F-15, F-16, F-17 |

## 2. Reproducing

```sh
cd /home/obtuse/git/nut-guardian
# White-box: copies src/ to a scratch directory, injects the audit modules as
# child modules (so private items are reachable) and runs them. The repo source is not modified.
./audit/run_rust_audit.sh            # expected: 24 passed, 7 failed
# Black-box: builds the unmodified source in isolation and runs 9 scenario
# groups (16 daemon scenarios) against a fake NUT server on an ephemeral loopback
# port. Each daemon runs under `setpriv --no-new-privs`, in dry_run or in
# host_shutdown with shutdown.arm=false. The executor returns "shutdown
# unarmed" before any helper is considered.
./audit/run_blackbox_audit.sh        # about 2.5 min; writes audit/results/blackbox/
./audit/run_blackbox_audit.sh fsync  # a single scenario
```

**Toolchain.** Both scripts default to `CARGO_HOME`/`RUSTUP_HOME` under `/tmp/nut-guardian-rust`, offline (see F-20).

**Test naming.**

- An `audit_guarantee_*` test attempts falsification. **A failing test means the guarantee was falsified.**
- An `audit_characterize_*` test pins down a behaviour the report relies on.

**Recorded outputs:**

- `audit/results/rust_audit.log`
- `audit/results/blackbox/` (per-scenario daemon stdout with arrival times, the `events`/`telemetry`/`text` logs, `state.json` and `result.json`, plus `summary.json`)
- `audit/results/host_probes.txt` (read-only host checks)
- `audit/results/{user,system}_unit_security.txt`

**Build provenance.** An isolated rebuild of `79aad64` is byte-identical to the installed binary: SHA-256 `b91619cc…f4b64c3` (`host_probes.txt`).

## 3. Execution paths traced

### 3.1 Shutdown

The main loop is `runtime::run`. In order, each iteration does the following:

1. Acquires a sample through `acquire`, bounded by `next_shutdown_boundary`.
2. Drains receipts.
3. Applies `reset.json`.
4. Calls `Engine::step`, which:
   - classifies power (`Sample::power`);
   - updates `outage_ms` and `loss_ms`;
   - evaluates rules in priority order;
   - arbitrates emergency → cancel → prepare → shutdown → deadline (`policy.rs:560-643`);
   - calls `commit` (`policy.rs:800`), which sets `committed`, clears the preparation and emits `EffectKind::Shutdown`.
5. Writes durable state with `atomic(..., durable=true)`: `fdatasync` on the file and `fsync` on the directory (`runtime.rs:374-394`).
6. Sorts the shutdown effect first and runs `execute::shutdown` synchronously (`runtime.rs:403-404`):
   - `DryRun` is simulated;
   - an unarmed shutdown fails;
   - otherwise `sudo -n <fixed helper>` runs with a 5 s timeout.
7. Ignores the result: `Engine::receipt` never reads `committed`.

**Restart.** `State::restore` (`policy.rs:162-218`) keeps boot-clock deadlines within the same boot. On a new boot it re-anchors every timer to "now". If `outage_ms` is set, it forces a preparation that is due immediately.

### 3.2 Mitigation

A rule pick leads to `Action::Mitigate`, which is suppressed while `committed`.

1. `Engine::mitigate` (`policy.rs:877`) marks the workload `running` and `Uncertain`.
2. The effect is dispatched with `try_send` to the single `mitigation` worker thread (queue of 8).
3. `run_hook` simulates it in dry run. Otherwise it waits for the workload lock (bounded by the deadline) and calls `execute`:
   - process group, cleared environment, nonblocking pipes, 4 KiB output cap;
   - `SIGKILL` to the group on exit, timeout or cancel.
4. The receipt sets ownership: `changed` → `Owned`; `noop`/`failed` → `Unowned`; anything else → `Uncertain`.

**Preparation hooks** take the separate `preparation` worker:

- Groups run in parallel, at most 4 at a time.
- Non-critical hooks are bounded by `preparation_secs`.
- Critical hooks are bounded by `max_deferral_secs`.
- Execution is cancelled through `abort_preparation` when the preparation clears or commits.

### 3.3 Recovery

A `Recover` pick occupies the workload's single `pending` slot. `Engine::recovery` (`policy.rs:913`) allows a recovery only when all of the following hold:

- confirmed online power, with no preparation and no commitment;
- no mitigating rule active or unknown;
- the stability gate has elapsed;
- ownership is `Owned`, the workload is not running, not locked, and not observing;
- the `attempts` budget within `window_secs` and the `interval_secs` minimum are respected.

Attempts are recorded at emission. The durable state is written **before** dispatch. If persistence is unhealthy, the recovery is rejected (`runtime.rs:405-418`). The `recovery` worker is inhibited by `inhibit_recovery`, which the main loop stores before dispatching.

## 4. Findings

### F-01 · Critical (live modes): a reboot after a live commitment commits again, producing a shutdown boot loop

**Cause.**

- `outage_ms` is cleared only when `confirmed_online && preparation.is_none() && !committed` (`policy.rs:644`).
- In live modes `committed` is never cleared within a boot. Only dry run clears it (`policy.rs:574`).
- After any live commitment, the persisted state therefore keeps `outage_ms`.
- On the next boot, `restore` (`policy.rs:186-196`) creates a preparation that is due immediately.
- The first `step`, on any sample including healthy `OL` or comm loss, commits before two online samples can confirm restoration.
- The new commitment persists `outage_ms` again, so the cycle repeats.
- The same happens after any reboot that occurs while an outage is still unclosed.

**Evidence.**

- `audit_guarantee_reboot_on_restored_power_does_not_recommit_shutdown`: commits per subsequent boot were `[1, 1, 1]` over 10 min of healthy `OL` each.
- Black-box `new_boot_recommit`, real daemon in `host_shutdown` unarmed, `boot_id` changed between runs: 3 of 3 boots committed on healthy `OL` with rule `shutdown_deadline`. `outage_ms` and `committed=true` were re-persisted each time.

**Dry-run impact.** The first sample after a reboot produces a simulated commitment attributed to the previous incident's trigger. `audit_characterize_dry_run_…` shows it attributed to `prepare_on_battery`.

**Current exposure.** None to the host. F-03 currently prevents any live helper from running.

### F-02 · High (live modes): a committed shutdown is never retried

**Cause.**

- `commit` returns early when `committed` is already set.
- A `Failed` or `Uncertain` shutdown receipt changes nothing.
- The commitment is persisted (fsynced) before `execute::shutdown` runs. A crash, OOM kill or `SIGKILL` in that window, or a helper failure or timeout, therefore leaves the host committed and unprotected for the rest of the boot.
- While committed, mitigations (`policy.rs:657`) and recovery are also suppressed.
- The status shows `shutdown_committed`, which reads as protected.

**Evidence.**

- `audit_guarantee_committed_shutdown_is_retried_after_failure`: 0 requests in 300 s, including `OB LB`.
- `…_reissued_after_same_boot_restart`: 0.
- Black-box `committed_no_retry`: exactly 1 dispatch (`shutdown unarmed`) over 32 s of `OB LB` and a `SIGKILL` restart; the phase stayed `shutdown_committed`.

**Documentation.** `ARCHITECTURE.md` acknowledges the crash-boundary ambiguity but not the absence of a retry after an explicit failure.

### F-03 · High (deployment): the live shutdown path cannot work under the shipped units

- **The units refuse live configurations.** Both units run `ExecStartPre=… validate --initial`, which rejects every non-dry-run configuration. A `host_shutdown` configuration with `arm=true` passes plain `validate` but fails `--initial` (`host_probes.txt`). Switching the configuration to live therefore leaves the host **without any monitoring**. The unit fails, retries under `Restart=on-failure`, and stops after the start limit (5 in 10 s). Nothing raises an alert.
- **`NoNewPrivileges` blocks sudo.** Both units set `NoNewPrivileges=yes`. The live service has `NoNewPrivs: 1`. `setpriv --no-new-privs sudo -n -l` returns *"The 'no new privileges' flag is set, which prevents sudo from running as root."* Because of F-02, the resulting failed helper would never be retried.
- **The `nut_managed` helper cannot work either.** Its helper is `upsmon -c fsd`, which needs a running `upsmon`, and `nut-monitor` is masked.

`SHUTDOWN.md` notes that a reviewed unit is needed. This finding records it as a hard release gate.

### F-04 · Medium: slow storage directly delays the shutdown request, and the audit hides the delay

**Cause.** The durable state write (`fdatasync` plus directory `fsync`) runs on the main loop **before** the shutdown is dispatched. There is no watchdog: no `WatchdogSec`/`sd_notify`.

**Evidence.** Black-box `fsync_stall` used an `LD_PRELOAD` shim adding 8 s to each fsync from t=27 s:

| | Time after outage start |
| --- | ---: |
| Recorded `shutdown_committed` timestamp (`boot_ms`) | 30.0 s |
| Actual dispatch (record arrival) | 46.0 s |
| Baseline actual dispatch, no stall | 31.0 s |

Audit timestamps are taken at the start of the loop, so the record understates the real dispatch time.

`ARCHITECTURE.md` excludes kernel-stalled syscalls from the timing model, but the persist-then-act order makes merely *slow* storage add directly to the delay.

### F-05 · Medium: corrupt or missing state silently discards protection history

**Cause.** A rejected `state.json` starts from `State::new`. This loses:

- the outage clock;
- the last confirmed power state;
- the preparation deadline;
- the commitment;
- recovery attempts and lockout.

`uncertain_start` is written but never read (`audit_characterize_corrupt_state_…`). The "uncertain startup" described in `ARCHITECTURE.md` therefore has no behavioural effect.

**Evidence.** Black-box `state_*`: the daemon was killed 6 s into an outage and restarted with NUT returning `DATA-STALE`.

| State file at restart | Commitment after restart | Startup warning |
| --- | --- | --- |
| Intact | 10.0 s (`comms_lost_on_battery`) | none |
| Corrupt | none in 30 s | `state_unavailable` |
| Deleted | none in 30 s | **none** |

### F-06 · Low (configuration-dependent): duration and sample gates reset on every restart

Activation gates are `#[serde(skip)]`. A rule using `duration_secs` or `samples > 1` restarts its count after each restart and after any unknown sample.

**Evidence.**

- `audit_guarantee_duration_gate_survives_restart`: a `battery` rule with `duration_secs = 20` never fired in 120 s with a restart every 16 s.
- The Obtuse profile is unaffected because it uses `outage_elapsed`, which survives restarts. `…obtuse_deadline_survives_restart_storm` committed at 30.0 s with a restart every 3 s.

`charge_below_50` (`samples = 2`) needs two fresh samples after a restart.

### F-07 · Low (configuration-dependent): validation accepts cancellation rules that can never cancel

**Cause.**

- A cancel pick is honoured only when the engine's own online streak is at least 2.
- A cancel rule with `samples = 1` fires on the first `OL` sample.
- Its pick is discarded there, and with `max_runs = 1` it is never issued again.
- The preparation then commits on restored power.

**Evidence.** `audit_guarantee_accepted_cancel_rule_can_cancel_preparation`: `cancelled=false`, `committed_on_restored_power=true`. The Obtuse profile's `samples = 2` is consistent.

**Related hazard.** A `prepare` action without `shutdown_after_secs` and with no effective cancel never clears. This blocks recovery permanently.

### F-08 · Medium (hook deployments): one hung hook stalls every other workload's mitigation or recovery

There is one `mitigation` thread and one `recovery` thread for all workloads.

**Evidence.** `audit_guarantee_independent_mitigations_are_not_serialized`: an unrelated workload waited 2.01 s behind a 2 s hook.

**Worst case.** Hook timeouts allow up to 120 s, and the queue holds 8 jobs, so the wait can reach minutes. No hooks are configured on Obtuse.

### F-09 · Medium: `exec` actions bypass trust gating and the once-per-activation rule

`Action::protective()` excludes `Exec`. An arbitrary command can therefore be driven by an **advisory** metric and repeat up to 1000 times per activation.

**Evidence.** `audit_characterize_exec_bypasses_trust_…`: a rule running `systemctl stop` on `ups.load > 5` validates, while the identical policy using `mitigate` is rejected. This matters on Obtuse, whose UPS load reading is known to be unreliable. It contradicts `CONFIGURATION.md` ("Only explicitly trusted numeric conditions may drive protective … actions").

### F-10 · Low: a stalled journal stalls all file audit; protection is unaffected

A single logging thread writes stdout before the files.

**Evidence.** Black-box `journal_stall` held stdout as a full pipe:

- The commitment still persisted at 30.07 s, and the status was `shutdown_committed`.
- `events.jsonl` received **0** records during the stall.
- Overflowed events are dropped, and the overflow notice cannot be written either.

### F-11 · Low: the persistent NUT connection can reuse a buffered extra response as fresh data

**Evidence.** `audit_guarantee_buffered_extra_response_…`: after a duplicated response, the next poll returned `OB` while the server state was `OL`. This needs a misbehaving peer or proxy. A real `upsd` sends one response per request, and transaction errors already drop the connection.

### F-12 · Low: notification back-off occupies the shared side worker

**Evidence.** A `retries = 3` failing notification delayed an `exec` action by 7.05 s.

**Worst case.** One notification can hold the worker for 4 × 120 s plus 7 s. Notifications and hooks are on separate queues: notifications delayed neither mitigation (verified) nor shutdown (black-box `slow_notification`: commitment at 32.0 s with 300 s notifications pending).

### F-13 · Info: dry run does not suppress notifications

This is documented in the README.

**Evidence.**

- `audit_guarantee_dry_run_spawns_no_effect_command`: only `notify` ran. Mitigate, recover, prepare, exec, beeper and shutdown were all `Simulated`.
- Black-box `slow_notification` confirmed that the notification process was really spawned.

The only NUT write path in the source is `Client::beeper` (`USERNAME`/`PASSWORD`/`INSTCMD`). The executor reaches it only after its `DryRun` check.

### F-14 · Low: uncertain ownership has no operator release

`reset-lockout` clears only the lockout and the attempts. An `Uncertain` workload never recovers automatically (`audit_characterize_uncertain_ownership_…`, 3,600 s eligible with no recovery). The only exit is a fresh mitigation reporting `changed`. This is documented in intent, but no CLI release exists.

### F-15 · Info: descendants in another session escape cancellation

This is documented. `audit_characterize_new_session_descendant_…` confirmed that a `setsid` child survives.

### F-16 · Info: audit attribution after a restart or reboot

After a reboot, the deadline commitment is attributed to the previous boot's trigger incident or to the synthetic `shutdown_deadline` rule. Audit times reflect the loop start, not the dispatch time (see F-04).

### F-17 · Info: some status flags are not used

- `OL FSD` classifies as online: an FSD raised by another NUT primary is not acted on.
- `BYPASS` and `OFF` alone classify as degraded communication.

### F-18 · Medium (deployment security): no privilege separation in the user deployment

The daemon, configuration (which defines hook and notify argv), binary (`~/.local/libexec`, writable by the user), state and reset channel all belong to the interactive desktop account. Hooks run with the full privileges of that account.

| Unit | `systemd-analyze security` exposure |
| --- | --- |
| User unit | **9.1 UNSAFE** |
| System unit (offline analysis) | 7.2 MEDIUM |

The system unit lacks `CapabilityBoundingSet=`, `PrivateDevices`, `ProtectClock`, `ProtectKernelLogs`, `RestrictNamespaces`, `SystemCallFilter`, `MemoryDenyWriteExecute`, `LockPersonality`, `RestrictRealtime` and `IPAddressAllow=localhost`.

This is acceptable for dry-run observation. It is a blocker for any live protective role, where policy integrity matters.

**Positives:**

- no listener;
- zero effective capabilities;
- 0600 configuration, state and logs;
- `O_NOFOLLOW`/`O_NONBLOCK` control files (FIFO and symlink were verified harmless);
- cleared hook environment;
- secrets filtered from telemetry;
- credentials file mode and owner enforced.

### F-19 · Medium (deployment): startup at boot is not demonstrated, and there is no supervision

**Verified:**

- `Linger=yes` (`/var/lib/systemd/linger/obtuse`);
- the unit is enabled under `default.target`;
- `user@1000` started 17 s after the last boot;
- `nut-server`, `nut-driver@apc550` and the driver target are enabled.

**Not demonstrated:**

- Guardian was installed, and NUT configured (22:45), **after** the last boot. No reboot has started this stack.
- The user unit's `After=network.target` names a unit that does not exist in the user manager, so it has no effect.
- The user manager cannot order the service after `nut-server`. An early start is handled as communication loss, which is safe.
- There is no `WatchdogSec`, so a hung loop (F-04) goes undetected.
- After the start limit, the unit remains failed with no alert.

### F-20 · Low (reproducibility): the toolchain is in `/tmp`

`CARGO_HOME` and `RUSTUP_HOME`, including the offline crate cache, are in `/tmp/nut-guardian-rust` (1,005 MiB). `/usr/lib/tmpfiles.d/tmp.conf` (`D /tmp … 30d`) empties `/tmp` at boot and ages it out after 30 days. After that:

- the required release checks (`cargo test --locked`, `cargo clippy --locked`) cannot run;
- an offline rebuild is impossible without network access.

The toolchain was not relocated, as instructed. The reproducible-build check passed while the toolchain still exists.

## 5. Areas with no defect found, and the evidence

| Area | Independent evidence |
| --- | --- |
| Malformed NUT responses | 14 malformed cases rejected: header, other UPS, unquoted, unterminated, escapes, invalid UTF-8, duplicate or bad key, `ERR` mid-list, `UNKNOWN-UPS`, EOF, 9 KB line, 600 rows |
| Fragmentation and timing | Byte-wise responses, including split UTF-8, accepted. A slow drip was cut at 401 ms against a 400 ms budget. A silent peer was bounded |
| Daemon under bad NUT traffic | Contradictory, stale, garbage, hang and close each classified as degraded, then `comms_lost_on_battery` committed at 11.0–11.8 s. The status loop never stalled (maximum status age 2.0–2.5 s). Fragmented `OB` committed at 31.2 s |
| Deadline across crashes (same boot) | White-box storm: 30.0 s. Black-box with 4 `SIGKILL` restarts: 31.0 s |
| Flapping and contradictory status | `OB`/`OL`, `OB`/`OL OB`, `OB`/loss/`WAIT` and mixed garbage patterns all committed at 30–32 s |
| Recovery budget | 40 seeds × 6 h with overlapping rules on one workload, random outcomes, random same-boot restarts and lockout release: 2,513 dispatches, worst 2 in any 600 s window, equal to the budget |
| Hook termination | A TERM-ignoring tree was killed at 202 ms. An output flood was stopped at 51 ms. A stdout-holding grandchild was reaped. A hook ignoring a 120 KiB stdin was bounded. The cancellation flag stops a running hook |
| Preparation bounds | A hung non-critical hook was cut at 1.0 s. At daemon level, a hung critical hook did not delay the commitment (31.0 s) and was killed at commitment |
| Dry-run enforcement | Every effect kind was simulated except `notify` (F-13). No other NUT write path exists |

## 6. Configuration options documented but not fully implemented

- **`uncertain_start` / "uncertain startup"**: recorded, never read (F-05).
- **`host_shutdown` and `nut_managed` modes**: documented, but they cannot run under the shipped units (F-03). The `nut_managed` helper also needs `upsmon`, which is masked.
- **Live commitment persistence**: `SHUTDOWN.md` states that live commitment persists through restart. It persists, but it is not effective (F-02).
- **Trusted-metric rule for protective actions**: does not cover `exec` (F-09).
- **Command `uid`/`gid`**: only checked against the service identity; no identity switch is performed. This matches the documentation, but the field names suggest more.
- **`logging.retention = "none"`**: an undocumented value that behaves like `external`.

## 7. Deployment readiness gates

| Gate | Scope | Status | Conditions |
| --- | --- | --- | --- |
| G0 | Current dry-run, user-scope observation on Obtuse | **Pass with conditions** | No delivery adapters configured (F-13). Expect a simulated commitment after a reboot that follows an unclosed outage (F-01). Complete a reboot test (F-19). Move the toolchain (F-20) |
| G1 | Hooks (mitigation, recovery, preparation) | Blocked | Owner approval. Address F-08 and F-14. Idempotent hooks. Write hooks without other-session descendants (F-15) |
| G2 | Live `host_shutdown` | **Blocked** | Fix F-01, F-02, F-03 and F-05. Address F-04 (order and watchdog) and F-19. Reviewed unit with a privilege path and separated service account (F-18). Lab test with a stand-in helper. Owner authorization |
| G3 | `nut_managed` | Blocked | G2 plus `upsmon` primary integration and qualification of the FSD ordering |
| G4 | Live beeper commands | Not audited beyond the dry-run path | Separate audit of `alarm()` and reconciliation, plus owner authorization |
| G5 | Outbound notifications | Owner approval | F-12 review, plus a tested delivery path |
| G6 | Relic | Blocked | OS, UPS capabilities and physical timing unverified |
| G7 | Release process | Blocked | Persistent toolchain (F-20). The audit tests in `audit/` must pass or be formally accepted |

## 8. Notes and limits

- **Boot handling** was exercised by changing `boot_id` in an isolated `state.json`. No reboot was performed.
- **Storage stalls** were modelled with an `LD_PRELOAD` delay, not with a real device fault.
- **Daemon runs** used dry run or unarmed `host_shutdown`. Real `sudo`, poweroff and FSD were not exercised. The only `sudo` invocation was the harmless `-n -l` probe under no-new-privs.
- **Not covered:** beeper reconciliation logic (except dry run), alarm state persistence, log rotation and retention, and the Python adapters. All were out of the adversarial scope and are covered only by the existing suite.
