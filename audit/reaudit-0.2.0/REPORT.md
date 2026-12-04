# NUT Guardian 0.2.0: independent remediation re-audit

| Item | Value |
| --- | --- |
| Date | 2026-12-04 |
| Re-audited commit | `8c6aef8c16f07f9e75bd8cbd47519f1594b8577f` (source release `a09bb0f`, user-unit fix `58b1c8e`, qualification records `8c6aef8`) |
| Original audit | `audit/REPORT.md`, preserved by `8e30bc0` (audited source `79aad64`, deployed 0.1.0 `b91619cc…`) |
| Installed executable | `~/.local/libexec/nut-guardian/nut-guardian`, version 0.2.0, SHA-256 `efb08a205f63d704a997216c9c70aad0b787f74a5e827350e94c8ef3771bde40`. A locked, offline rebuild of the commit gives the same bytes. |
| Running service | user unit, PID 514705, started 05:59:37 CST, `Type=notify`, `WatchdogUSec=20s`, `NRestarts=0`, `dry_run`, `profile_fallback=false`, communication healthy |
| Toolchain | `~/.rustup` 1.85.1 pinned by `rust-toolchain.toml`. Offline builds were run. |

## 1. Summary

The remediation fixes both release blockers in the policy engine:

- **F-01 (boot loop): fixed.** History from a previous boot no longer authorizes shutdown. This was verified with a real boot-transition fixture: both durable copies were rewritten and the tmpfs checkpoint removed. The preserved 0.1.0 state file is inert. A genuine outage on the new boot still commits at 30.0 s.
- **F-02 (no retry): fixed in policy.** Rejected and uncertain requests retry boundedly. Acceptance is sticky. A crash after dispatch reissues the request. Recovery never resumes after commitment.
- **Storage stalls (F-04, F-05):** stalled, blocked or failing storage no longer delays protection. Same-boot crash continuity holds.

The claim that **live protection is now deployable pending approval is not justified.** Two new High defects come from the F-03 remediation:

1. **R-01.** The live host-deployment preflight passes `--detail` to `pkcheck` as the unprivileged service account. polkit refuses details from non-root callers whatever the rules say. I reproduced this on this host with polkit 124. So the installer's `--mode host_shutdown` always aborts, and `run-service system` always rejects an armed profile. The remediation's "qualification" of the broker used a Node evaluation of the JavaScript rule and a mocked authorizer, so it could not see this.
2. **R-02.** Live prerequisites are checked once, at service start. Any failure silently swaps in a dry-run observation profile for the life of the process. Failures include R-01, a slow polkit at boot or an operator mistake. The swap also strips every notification action, including `failure_notify`. In the daemon test, `OB LB` produced only "emergency shutdown dry run", and no operator notification was sent.

**Bottom line:**

- Dry-run monitoring may continue, with conditions.
- **Every live protective gate fails or is not verified.** This covers broker qualification, automatic host shutdown, NUT output control, beeper management and production hooks.
- Live notification delivery can pass with conditions after an owner-approved delivery test.

| Evidence | Result |
| --- | --- |
| Original guarantees (24 white-box + 16 black-box) | **40 of 40 held** on 0.2.0. Three black-box passes are weak evidence (§4). |
| Original Rust harness, unchanged | 27 passed, 4 characterizations failed. The four failures are explained in §3. |
| Re-audit Rust tests (new) | 35 tests: 19 guarantees (**17 held, 2 falsified**), 13 characterizations, 3 replacements |
| Re-audit daemon scenarios (new) | 8 scenarios: 4 guarantees (4 held), 4 characterizations |
| Project gates | `cargo test --locked` 34/34, Clippy clean, rustfmt clean, integration 9/9 |

**Remaining findings:**

| Severity | Count | IDs |
| --- | ---: | --- |
| Critical | 0 | |
| High | 2 | R-01, R-02 (F-03 superseded by them) |
| Medium | 5 | F-08 (residual), F-18 (residual), F-19, R-03, R-09 |
| Low | 6 | F-15, R-04, R-05, R-06, R-07, R-08 |
| Info | 8 | F-13, F-17, R-10, R-11, R-12, R-13, R-14, R-15 |

## 2. Method and reproduction

No source was modified. Nothing was installed or authorized. No service was restarted. No notification, shutdown request, UPS command or hook ran against production. All daemon runs used private temporary directories and a loopback fake NUT server under `setpriv --no-new-privs`. They ran in `dry_run`, or in `host_shutdown` with `arm=false` (the executor refuses before building any command). The live-shutdown unit tests rely on `validate_live_paths` refusing first: this host has no `nut-guardian` account and no broker files. The only host query was a read-only `pkcheck` authorization check of my own process (no prompt, no unit started).

```sh
# Original harnesses, unchanged (results must go outside audit/results to keep them pristine).
env -u CDPATH AUDIT_WORK=$(mktemp -d) audit/run_rust_audit.sh
env -u CDPATH python3 -I audit/blackbox/harness.py --binary BUILD --shim SHIM \
    --profile config/obtuse.toml --results /some/scratch/dir
# Re-audit (copies `git archive HEAD` to a scratch directory; injects test modules there).
audit/reaudit-0.2.0/run_rust_reaudit.sh
REAUDIT_RESULTS=/some/dir audit/reaudit-0.2.0/run_blackbox_reaudit.sh
audit/reaudit-0.2.0/collect_deployment_evidence.sh      # read-only
```

**Artifacts in `audit/reaudit-0.2.0/`:**

- `rust/policy_reaudit.rs`, `rust/execute_reaudit.rs`, `rust/store_reaudit.rs`: the white-box tests.
- `rust/fixtures/`: the preserved 0.1.0 boot-loop state.
- `blackbox/reaudit_harness.py`: imports the preserved original harness without modifying it.
- `shims/fault_fsync.c`: block, EIO or delay faults for fsync/fdatasync.
- `results/`: raw logs and per-scenario daemon records, including the original harnesses' output on 0.2.0 under `results/original_harness_on_0.2.0/`.

Naming follows the original audit:

- A failing `reaudit_guarantee_*` is a finding.
- `reaudit_characterize_*` tests record behavior and should pass.
- `reaudit_replacement_*` tests replace obsolete original characterizations.

## 3. Original audit preservation and the four characterization failures

`git diff 8e30bc0 HEAD -- audit` is empty, so the report, harnesses, fixtures and results are byte-identical to the preserved audit. The harness hashes are in `results/original_harness_hashes.txt`. No original assertion, threshold or test was removed or changed. The remediation commits did not touch `audit/`.

One portability defect is in the original harness, which is my own: `run_rust_audit.sh` and `run_blackbox_audit.sh` fail if `CDPATH` is set, because `cd` prints the directory. They pass with `env -u CDPATH`. The run script also writes black-box output into `audit/results/blackbox`. To keep the preserved results intact, I ran the harness directly with `--results` pointing elsewhere.

| Original test (line) | What it asserted / was meant to establish | 0.2.0 observation | Disposition | Replacement |
| --- | --- | --- | --- | --- |
| `audit_characterize_dry_run_reboot_after_unclosed_outage_simulates_commit` (policy_audit.rs:141) | `assert_eq!(shutdowns, 1)`: the F-01 defect in dry run, where the first `OL` sample after a reboot simulates a commit | 0 commits | **Demonstrates remediation.** It agrees with the guarantee test, whose output was `[0, 0, 0]`. | `reaudit_guarantee_new_boot_after_any_shutdown_stage_does_not_commit_on_utility`, `…original_v010_boot_loop_state_is_inert_on_new_boot`, `…new_boot_on_continued_battery_still_commits` (all pass) |
| `audit_characterize_exec_bypasses_trust_and_once_per_activation` (policy_audit.rs:499) | `assert!(config.validate().is_ok(), "advisory metric drives exec")`: the F-09 defect, where `exec` was not protective and an advisory metric could drive it 1000 times | Validation rejects the configuration | **Demonstrates remediation** of the trust and per-activation rules | `reaudit_replacement_advisory_metrics_cannot_reach_external_actions`: 11 compositions (direct, `not`, nested `any`/`all`, `recover_when`/recovery action, unlisted metric, `exec max_runs`) are all rejected for exec and notify. Repetition **across** activations remains (R-03). |
| `audit_characterize_notification_backoff_delays_exec_actions` (execute_audit.rs:233) | `exec_latency >= 7 s`: the F-12 defect, where exec queued behind notification back-off | 10.4 ms | **Demonstrates remediation** (separate command lane) | `reaudit_replacement_exec_lane_independent_of_notification_backoff`: exec ran at 10 ms. Also records that a healthy notification still waits 7.05 s behind a failing one (R-06). |
| `audit_characterize_corrupt_state_discards_protection_history` (runtime_audit.rs:46) | `assert_eq!(reads, 3)`: a literal count of `uncertain_start` occurrences in source, used as a proxy for "the marker is never read" (F-05) | Count is now 7 | **Incompatible test assumption.** A source-text proxy cannot fail or pass on behavior. The rest of that test, that corrupt state is rejected, still passes. | `reaudit_replacement_total_state_loss_quarantines_recovery_until_acknowledged` (no recoveries while uncertain, recovery after acknowledgement), plus the store tests and the `reaudit_total_loss` daemon scenario |

## 4. Disposition of the 40 original guarantees

The white-box guarantees ran through the unchanged harness on HEAD, and all 24 passed. The black-box guarantees ran through the unchanged harness on the release build of HEAD, which is byte-identical to the installed binary, and all 16 held. "Weak" means the original fixture passes, but for a reason other than the remediation it was meant to test. Independent evidence then decides.

| # | Guarantee | 0.1.0 | 0.2.0 | Disposition |
| ---: | --- | --- | --- | --- |
| 1 | cancellation flag stops running hook | held | held | Held |
| 2 | dry run spawns no effect command | held | held | Held; notify still runs by design (F-13) |
| 3 | hook ignoring large stdin is bounded | held | held | Held |
| 4 | hook timeout kills TERM-ignoring tree (202 ms) | held | held | Held |
| 5 | independent mitigations not serialized (C7) | **falsified** (2.01 s) | held (10.5 ms) | Fixed for one stalled workload. **Falsified again** when stalled workloads reach `hook_workers` (2.92 s, F-08 residual). |
| 6 | output flood bounded | held | held | Held |
| 7 | preparation hooks respect deadline | held | held | Held (1.009 s) |
| 8 | slow notification does not delay mitigation | held | held | Held |
| 9 | stdout-holding grandchild reaped | held | held | Held |
| 10 | buffered extra response not reused (C9) | **falsified** | held | Fixed |
| 11 | byte-wise fragmented response accepted | held | held | Held |
| 12 | malformed responses rejected | held | held | Held |
| 13 | silent peer bounded | held | held | Held |
| 14 | slow drip bounded (400 ms) | held | held | Held |
| 15 | accepted cancel rule can cancel preparation | **falsified** | held | Fixed |
| 16 | commitment reissued after same-boot restart (C2) | **falsified** | held | Fixed. Crash-loop bound verified (5 requests in 20 crashes). |
| 17 | committed shutdown retried after failure (C2) | **falsified** | held (4 retries) | Fixed. Bounded at `attempts`, then terminal (R-04). |
| 18 | duration gate survives restart (C8) | **falsified** | held | Fixed |
| 19 | flapping/contradictory status cannot postpone commit | held | held | Held (32 s) |
| 20 | deadline survives restart storm | held | held | Held (30.0 s) |
| 21 | reboot on restored power does not recommit (C1) | **falsified** `[1,1,1]` | held `[0,0,0]` | Fixed; confirmed by the true-boot daemon fixture |
| 22 | recovery budget across overlap and restarts | held | held | Held (2,513 dispatches, worst 2 per 600 s) |
| 23 | stale snapshot degraded | held | held | Held |
| 24 | FIFO/symlink control files cannot block loop | held | held | Held |
| 25 | daemon restart storm (4× `SIGKILL`) | held | held (31.0 s) | Held |
| 26 | daemon new boot does not recommit | **falsified** (3/3) | held | **Weak:** the fixture edits only `state.json`, and the same-boot tmpfs checkpoint wins, so no boot transition happens. Independently fixed: `reaudit_true_new_boot` gave 0, 0 commits on `OL`, commit at 30.0 s on `OB`, and 0 with no telemetry. |
| 27 | daemon retries a failed request | **falsified** (1) | held (5) | Fixed |
| 28 | storage delay does not delay request (8 s) | **falsified** (46.0 s) | held (30.003 s) | Fixed. Also held with sync blocked indefinitely (31.0 s) and with EIO (30.0 s). |
| 29 | stalled journal does not delay protection | held | held (30.07 s; 16 file records) | Held. The result's `side_effect` text is hard-coded and now stale; the 16 records are the evidence for the F-10 fix. |
| 30 | slow notification does not delay protection | held | held | Held |
| 31–36 | protocol: fragmented, contradictory, stale, garbage, hang, close | held | held (31.2 / 11.0–11.8 s) | Held |
| 37 | state intact: comms loss after outage still protects | held | held | Held |
| 38 | state corrupt: comms loss after outage still protects | **falsified** | held | **Weak:** the tmpfs checkpoint, not the redundant copy, carries the state. Redundancy was verified independently (`split_copies`, `failed_writes`, remediation integration). The residual is in R-05. |
| 39 | state deleted | **falsified** | held | **Weak** (same reason). Total loss is now logged (`state_unavailable`, warning) and quarantines recovery. Protection history is not reconstructed (information limit, R-15). |
| 40 | hung critical hook killed at commit | held | held (31.0 s) | Held |

All 12 previously falsified guarantees now hold. Guarantee 5 is falsified again under a stronger, equally reasonable load.

## 5. Disposition of the original findings

| ID | Original | Remediation claim | Independent disposition |
| --- | --- | --- | --- |
| F-01 | Critical | Fixed | **Fixed (verified).** The new-boot `restore` clears outage, commitment, preparation, rules and alarm, and keeps `previous_boot` as history only. Verified for prior stages accepted, rejected, uncertain and in-flight; for 11 repeated boot changes; for contradictory, empty, unknown, stale or absent initial telemetry; and for the 0.1.0 state fixture. The legacy same-boot commitment needs current `OB` evidence. Residual trade-offs are in R-13. |
| F-02 | High | Fixed | **Fixed in policy (verified); end-to-end not verifiable.** Five requests at 3.0 s spacing, then a single `shutdown_terminal_failure` and a single failure alert. Accepted on attempt 3, no more requests, and late or duplicate receipts are inert. A crash loop after dispatch makes 5 requests in total. No recovery in 2 h after commitment. Dry run never reaches `DispatchAttempted`. Residuals are R-04, R-07 and R-08. Real broker acceptance is untestable until R-01 is fixed. |
| F-03 | High | Partially fixed | **Not fixed; superseded by R-01 and R-02.** The original causes are gone: there is no sudo helper, and `ExecStartPre --initial` is removed. The design is compatible with NoNewPrivileges. But the new live path cannot pass its own preflight, and a failed preflight disables protection silently. |
| F-04 | Medium | Fixed | **Fixed (verified).** 8 s delay: 30.003 s. Blocked indefinitely: commit at 31.0 s, watchdog gap at most 2.0 s (22 pings), durable generation stuck at 2 while the current one was 9, and convergence after release. EIO: 30.0 s, one critical `state_write_failed`. A watchdog-detected hang adds up to about 23 s (§7.4). |
| F-05 | Medium | Fixed | **Fixed, with residuals.** Redundant copies, newest-generation selection and the initialization marker were verified. A kill during asynchronous persistence still committed at 30.0 s, using the tmpfs checkpoint. Total loss gives `state_unavailable` and `uncertain_start`, which quarantines recovery. Residuals: silent rollback after checkpoint loss (R-05); total loss logged only as a warning and no reconstruction of history (R-15). |
| F-06 | Low | Fixed | Fixed (C8 passes) |
| F-07 | Low | Fixed | Fixed (cancel guarantee passes) |
| F-08 | Medium | Fixed | **Partially fixed.** Per-workload locking and separate lanes work for one stall. With hung hooks equal to `hook_workers` (default 2; Relic profile 1), an unrelated workload waited 2.92 s for a 3 s hook timeout, bounded only by the hung hook's timeout. The shared queue holds 16 jobs across all workloads; further jobs are rejected as Failed. Remains Medium for hook deployments. |
| F-09 | Medium | Fixed | **Fixed for trust and per-activation.** Repetition across activations is unbounded (R-03). |
| F-10 | Low | Fixed | Fixed (16 file records while stdout was blocked) |
| F-11 | Low | Fixed | Fixed (C9 passes). NUT remains a trusted-peer protocol. |
| F-12 | Low | Fixed | Fixed for exec. Notifications still queue behind each other, and critical alerts share that lane (R-06). |
| F-13 | Info | Deferred | **Deferred (confirmed).** A real notification process ran in dry run. It is acceptable only because Obtuse configures no notification actions. |
| F-14 | Low | Fixed | Fixed (code review and passing remediation integration test). `reconcile-ownership` only moves idle uncertain to unowned and drops the pending action. |
| F-15 | Info | Deferred | **Open; raised to Low for hook deployments.** A `setsid` descendant survived cancellation and was still running after the same workload's next hook (recovery) completed. That is an ordering hazard. §7.5 covers the containment required. |
| F-16 | Info | Fixed | Fixed (`shutdown_request_started` with its own timestamps; `previous_boot` history) |
| F-17 | Info | Partially fixed | Partially fixed by code review: `external_nut_fsd` is critical; BYPASS/OFF stay unknown, deliberately. Not exercised. |
| F-18 | Medium | Partially fixed | **Partially fixed.** User unit exposure 9.0 UNSAFE, which is accepted for observation only. The system template scores 3.2 OK in offline analysis and was never deployed. R-09 adds an identity limitation. |
| F-19 | Medium | Requires hardware qualification | **Open.** Supervision fixed and live-verified: `Type=notify`, `WatchdogUSec=20s`, an advancing watchdog timestamp, `StartLimitIntervalSec=0`, `RestartSec=3s`. Boot-time start through linger has still never happened: the host booted 2026-12-03 22:02, before every install. |
| F-20 | Low | Fixed | **Fixed.** `~/.rustup` 1.85.1 is pinned, and locked offline builds reproduce x86_64-gnu, ARMv6 and AArch64 bit for bit. The x86_64-musl artifact does not reproduce with the documented procedure (R-14). The temporary `/tmp/nut-guardian-rust` copy is still present and can be deleted once no longer needed. |

## 6. New findings

### R-01 · High: the host-deployment authorization preflight can never succeed

`execute::validate_host_deployment` (`src/execute.rs:925`) runs `/usr/bin/pkcheck --action-id org.freedesktop.systemd1.manage-units --process PID,START,UID --detail unit nut-guardian-host-poweroff.service --detail verb start`. It runs as the service account: in the daemon at `run-service system`, and through `sudo -u nut-guardian` in `install.sh:121`.

polkit only accepts `details` from trusted callers. On this host (polkit 124), as uid 1000, the query returns:

```text
GDBus.Error:org.freedesktop.PolicyKit1.Error.NotAuthorized: Only trusted callers (e.g. uid 0 or an action owner) can use CheckAuthorization() and pass details
exit=127
```

The same query without details is evaluated normally. This holds whatever rule is installed, so the dedicated `nut-guardian` account can never pass.

**Consequences:**

- `install.sh --system --mode host_shutdown` aborts. That is fail-closed.
- `run-service system` rejects every armed live profile and falls back to observation (R-02).
- The remediation's F-03 evidence could not detect this. It consisted of a Node evaluation of the JavaScript rule (`tests/test_deploy.py:260`) and a Rust test whose authorizer is a closure.

**Evidence:**

- `reaudit_guarantee_host_deployment_preflight_can_succeed_for_unprivileged_caller` is falsified.
- Raw probe: `results/pkcheck_probe.txt`.

### R-02 · High: startup-only validation silently replaces a live profile with an alert-less observation profile

`runtime::service_config` checks live prerequisites once (`src/runtime.rs:202`). On any error it loads the fallback, forces it to dry run and removes every `notify` action (rules, recovery, alarm, workload and `failure_notify`). It then runs that profile for the life of the process. The only signals are a journal `profile_fallback` critical event and `profile_fallback:true` in status.

There is no periodic re-validation or return to the live profile. The system unit is ordered only `After=network.target nut-server.service`: nothing orders it after D-Bus or polkit. The `pkcheck` call has a 1.5 s budget. So a polkitd that is slow at boot (polkit is D-Bus-activated, and Relic is an ARMv6 board) is enough, even after R-01 is fixed. So is a typo, or any future tightening of validation.

**Daemon evidence (`reaudit_profile_fallback`):**

- An armed `host_shutdown` profile gave `mode: dry_run, profile_fallback: true`.
- `OB LB` produced `"emergency shutdown dry run"`.
- The configured operator notification was not sent.
- READY was still signalled, so systemd reports a healthy service.

For a protective deployment this is a silent fail-open of protection.

### R-03 · Medium: external actions repeat without bound across re-activations

Validation limits external actions per activation: exec runs once, and notifications run at most 10 times at 30 s or longer. Activation itself is not limited. A trusted predicate flapping every 2 s (`battery.charge` 49/51 on `OL`) produced **900 exec effects and 900 notification effects in one hour** (`reaudit_characterize_flapping_trusted_predicate_amplifies_external_actions`).

The only brakes are the 1 s per-action policy limit and `exec_min_interval_ms`. Nothing requires `duration_secs`, `samples` or recovery hysteresis on rules with external actions. This is a prerequisite for the notification gates: provider quotas and alert fatigue. It also matters for any exec action.

### R-04 · Low: terminal shutdown failure is final for the boot

The default is 5 attempts at 3 s. Terminal failure was reached 13 s after the first request. After that, an hour of `OB LB` produced no request (`reaudit_characterize_terminal_failure_is_final_for_the_boot_even_at_low_battery`). A transient broker outage of about 15 s (a polkitd or D-Bus restart) therefore leaves the host unprotected until the battery is exhausted. The one failure alert is subject to R-06.

### R-05 · Low: silent state rollback after checkpoint loss, and lifetime loss of the durable writer

**Rollback.** Durable sync was blocked from before the outage. The process was killed at 20 s and `runtime/safety.json` removed. The restart selected the stale durable generation, which had no outage, and logged no warning. Commit came at 50.0 s instead of 30 s (`reaudit_tmpfs_loss_stale_durable`). This takes two faults. The runtime could detect it: same-boot durable state with no checkpoint.

**No durable writer.** By code review: if the store's 300 ms startup probe times out (`src/store.rs:136`), the process runs its whole life with `store = None`. There are no durable writes, and recovery reservations are never acknowledged. There is only the startup warning.

### R-06 · Low: critical alerts share the ordinary notification lane

All notifications, including `shutdown_terminal_failure` and lockout alerts, go through one worker with a 16-job queue. A healthy notification waited 7.05 s behind one failing notification with `retries=3`. With 20 queued, 3 were rejected immediately as "worker queue full", which is recorded only as an `action_result` warning.

### R-07 · Low: a crash in the dispatch-to-checkpoint window resets attempt accounting

The runtime hands the shutdown request to the worker before writing the tmpfs checkpoint (`src/runtime.rs:466-492`), which is deliberate, for latency. A crash in that window restarts from the pre-commit state. Twelve such crashes produced 13 requests, each with `attempts=1` and the original deadline (`reaudit_characterize_crash_before_checkpoint_resets_attempt_accounting`). This is safe while the broker is idempotent. It is unbounded only under a deterministic crash at exactly that point, and systemd's 3 s restart pacing limits it.

### R-08 · Low: broker acceptance is sticky at two layers without supervision

The example broker runs `systemctl --no-block poweroff` with `RemainAfterExit=yes`. Acceptance therefore means "poweroff job enqueued". The daemon then stays at `RequestAccepted` for the rest of the boot. If the shutdown job is later cancelled, or replaced and fails, the daemon does not retry and the broker unit stays `active`, so later starts are no-ops. No timer escalates or alerts when the host is still running N minutes after acceptance.

### R-09 · Medium (live roles): broker authorization extends to every spawned hook and adapter

The polkit rule authorizes the user `nut-guardian`. The executor cannot switch identity: a configured `uid`/`gid` must equal the service identity. So every hook, exec action and notification adapter, such as `notify.py` and its imported PythonEmailNotify module, runs with host-poweroff authorization.

This does not give arbitrary root execution: the rule allows only `start` of one fixed unit. But a compromise of any adapter or hook becomes a host-poweroff capability. `SECURITY.md` advises keeping hooks out of the identity, but the code offers no way to do that.

### R-10 · Info: the broker's own poweroff authority is unqualified

The example broker runs as root with `CapabilityBoundingSet=` (empty), `ProtectSystem=strict` and `PrivateDevices`. With systemd 255, `systemctl poweroff` goes through logind first. Whether logind or PID 1 accept a root caller without `CAP_SYS_BOOT` and `CAP_SYS_ADMIN` cannot be shown without running it.

A harmless substitute unit, which the docs propose, qualifies only the daemon-to-broker leg. It cannot qualify this broker-to-poweroff leg, which needs a disposable VM.

### R-11 · Info: live-path validation checks file ownership, not content or overrides

`validate_live_paths` checks that the two broker files are root-owned and not group- or other-writable. It does not check their content, drop-ins (`*.service.d/`, `/run/systemd/system`) or that the rule is the reviewed one. Root controls all of these, so this is a review prerequisite (`systemctl cat`, rule checksum), not a privilege escalation.

### R-12 · Info: audible-alarm management cannot be activated through any supported entry point

Both `dry_only` (user scope, and system dry run) and `validate_host_deployment` reject `alarm.enabled = true`. A beeper-managing profile under `run-service` therefore always falls back to observation. Relic's beeper actions are inert. The gate needs a code change and its own audit.

### R-13 · Info: F-01 trade-offs to decide explicitly

- **No telemetry after a reboot:** neither Obtuse nor Relic sets `unknown_power_shutdown_secs`. With telemetry unavailable on a new boot there is no protection: 0 commits in 600 s. With 60 s configured, the commit came at 60 s.
- **Reboot during an outage:** the outage clock restarts on the new boot. A reboot 24 s into an outage led to a request 71 s after the new boot began, instead of 30 s from the outage start.

LB still commits immediately on the first sample. These are reasonable trade-offs, but neither profile documents a decision about them.

### R-14 · Info: evidence-quality gaps in the remediation record

- The F-03 "qualification" relies on mocks (R-01).
- The original black-box new-boot and state fixtures pass through the same-boot checkpoint, not the paths they were meant to test. The remediation notes this for new-boot only.
- The journal fixture's `side_effect` string is stale.
- `docs/evidence/0.2.0-migration.json` is a summary of assertions with no transcript. The 0.1.0 binary and state backups and the installer backups do exist and match.
- The x86_64-musl artifact (`7ea562dd…`) did not reproduce with the documented procedure (`5cd4694f…`).
- QEMU is not installed now, so the ARM smoke runs cannot be re-executed.

### R-15 · Info: total safety-state loss is reported at warning severity

With the marker present and every copy and the checkpoint lost, the daemon logs `state_unavailable` at **warning**. It sets `uncertain_start`, which correctly quarantines recovery. During an ongoing outage followed by loss of telemetry, it does not commit: 0 in 40 s, because `previous_power` is unknown. That is an information limit, but it deserves a critical alert.

## 7. Verification detail

### 7.1 F-01

The new-boot results are listed in §5. Both the white-box (`Engine::restore`) and black-box (all durable copies plus checkpoint removal) transitions were exercised. A same-boot restart kept the 30.0 s deadline under 4 s restarts, with no duplicate after acceptance. No history record authorized shutdown in any test. Genuine new-boot outages: `OB` committed at 30 s and `OB LB` immediately.

### 7.2 F-02

Commitment, dispatch, acceptance, rejection, uncertainty, retry, terminal failure, crash after dispatch, crash before checkpoint, duplicate and late receipts, power return after commitment, and recovery after commitment were all exercised (§5, R-04, R-07, R-08). A committed decision is never shown as success: `phase` is `shutdown_committed` until acceptance and `shutdown_failed` after a terminal failure. The protective deadline in the execution record is the original due time. Only simulated or unarmed targets were used. Retries continue after power returns, which is by design: commitment is irrevocable.

### 7.3 Privilege architecture review (broker not installed)

| Question | Assessment |
| --- | --- |
| Preserves the unprivileged daemon | Yes. There is no sudo or setuid; the daemon refuses root; zero effective capabilities were verified live. |
| Authorization limited to the intended operation | Mostly. The rule matches user, action, unit and verb `start`. Per-uid scope extends it to all hooks and adapters (R-09). |
| Prevents arbitrary privileged execution | Yes, by design. The argv is fixed, the unit name is constant and `ExecStart` is fixed, so there is no caller-supplied input. |
| Compatible with NoNewPrivileges and the systemd restrictions | Yes in principle: a polkit-mediated D-Bus call needs no privilege gain, and `AF_UNIX` is allowed. **The preflight is incompatible** (R-01). |
| User-writable files cannot become privileged code | Yes, provided the unit, drop-ins and rule are root-controlled (R-11). The daemon cannot write them. The broker runs no daemon-supplied code. |
| Host shutdown separated from UPS output control | Yes. `nut_managed` with `arm=true` is rejected, and no NUT broker exists. |
| Defects | R-01, R-02, R-08, R-09, R-10, R-11 |

**Prerequisites for a harmless live broker qualification**, all owner-approved and on an isolated system or disposable VM, never Obtuse's production identity:

1. Fix R-01. For example, run the preflight as root at install time against the service's process, or qualify through the real `start` of a harmless substitute unit.
2. Fix R-02. Re-validate periodically. Alert through a channel that survives the fallback. Order the system unit after `dbus.service` and `polkit.service`. Fail visibly instead of reporting READY when an armed profile is rejected.
3. Create the `nut-guardian` system account with no login shell. Install with the repository installer, system scope, using a dry-run fallback.
4. Install root-owned copies of the reviewed rule and a broker unit of the **same name** whose `ExecStart` is harmless (for example, writing a marker under `/run`). Record `systemctl cat` and rule checksums.
5. From the running service, under NoNewPrivileges, verify:
   - `start` is granted;
   - `stop`, `restart` and other units are denied;
   - other users are denied;
   - a hook child is granted, which documents R-09;
   - the receipt maps to `RequestAccepted`;
   - a repeat is idempotent;
   - a denial or a stopped polkitd maps to rejected or uncertain, then retry, then terminal plus alert.
6. Then, as a separate approval in a disposable VM, run the real broker body (`systemctl --no-block poweroff`) to settle R-10.

### 7.4 Persistence and timing

| Case | Result |
| --- | --- |
| Slow durable storage (8 s) | 30.003 s (original fixture) |
| Durable sync blocked indefinitely | Commit 31.0 s; watchdog gap ≤ 2.0 s; durable generation 2 vs current 9; converged to 10 after release |
| Failed writes (EIO) | 30.0 s; one critical `state_write_failed` (rate-limited to 60 s) |
| Full or read-only filesystem | Writer test with a read-only directory: error reported, no acknowledgement during the fault, newest snapshot (5) written after recovery |
| Out-of-order updates | 2,000 rapid submissions; neither copy ever went backwards; converged on the newest |
| Process kill during asynchronous persistence | 30.004 s from the tmpfs checkpoint while sync stayed blocked |
| Split copies (crash between renames) | Newest generation selected |
| Loss of tmpfs state | Fine when durable is current; silent rollback when durable lags (R-05) |
| Corrupt durable state | Redundant copy used (white-box) |
| Simultaneous durable and tmpfs loss | Recovery quarantined; outage history lost (R-15) |
| Second writer on the same directory | Refused |
| Restart and host reboot | §7.1 |
| Watchdog-detected hang 5 s before the deadline (emulated 20 s plus 3 s restart) | Restart resumed from the checkpoint and committed at 48.0 s, 18 s late. Watchdog restarts cannot defeat protection unless the hang recurs before every dispatch. Maximum added delay is about `WatchdogSec` + `RestartSec`. |

### 7.5 Hooks, telemetry trust and recovery

- **Lanes:** shutdown hand-off with every other lane saturated: receipt in 0.46 ms.
- **Hung hooks and queue saturation:** F-08 residual and queue limit as in §5.
- **Competing recovery and mitigation:** covered by the unchanged recovery fuzzer, with worst 2 per 600 s.
- **Recovery ownership and lockouts:** lockout persists across restart and a new boot (released timers restart on a new boot). Uncertain ownership is never recovered automatically.
- **Advisory telemetry:** cannot reach exec or notify (§3).
- **Repetition:** R-03.

**F-15 conclusion:** process-group termination is not containment. Documentation and trust in hook authors are not enough for production hooks, for three reasons:

- A detached descendant outlives cancellation and can overlap the workload's next action.
- In the system unit, every hook shares the service cgroup, which is cleaned only at service stop.
- Remote side effects (SSH, Docker API) cannot be cancelled locally at all.

Before production hooks, choose one of these, without implementing it here:

- run each hook as a transient unit or scope (`systemd-run --scope`/`--unit` with `KillMode=control-group` and a `RuntimeMaxSec`), so that cancellation is `systemctl kill`/`stop` of that unit;
- or give the service `Delegate=yes` and put each hook in a child cgroup terminated with `cgroup.kill`.

For the system unit, transient system units need their own narrowly scoped authorization, which interacts with R-09. Also forbid daemonizing hooks and require remote operations to be idempotent and to carry their own deadlines.

### 7.6 Deployment and reproducibility (read-only; `results/deployment_evidence.txt`)

| Item | Verified |
| --- | --- |
| Binary identity | Installed = rebuilt = recorded `efb08a20…`; version 0.2.0 |
| Service health | active/running, PID 514705, NRestarts 0, watchdog timestamp advancing, journal quiet since start, linger yes |
| Dry-run configuration | Operator config `mode=dry_run`, `arm=false`, `alarm.enabled=false`; mtime 00:17 (unchanged by upgrade). Fallback profile equals `config/obtuse.toml`. |
| No privileged broker authorization | No broker unit, polkit rule, sudoers entry, system unit, `/etc/nut-guardian`, or `nut-guardian` account |
| Native NUT shutdown monitor | `nut-monitor` masked and inactive; `nut-server` and `nut-driver@apc550` active. **Obtuse therefore has no automatic UPS protection today.** This is an owner-accepted state, not a Guardian defect. |
| Production hooks | None configured |
| Outbound notifications | No notify actions configured. `PythonEmailNotify` is importable and the credential file is mode 0600. No delivery was attempted. |
| Audible alarm | Unmanaged (`alarm.enabled=false`); UPS reports `ups.beeper.status=enabled` (read-only) |
| Toolchain | Permanent `~/.rustup` 1.85.1 with musl, ARM and AArch64 targets; temporary copy still in `/tmp` |
| Locked offline build | x86_64-gnu, ARMv6 (`Tag_CPU_arch: v6`, VFPv2, hard-float) and AArch64 reproduce bit for bit; x86_64-musl does not (R-14) |
| Configuration compatibility | `example`, `obtuse` and `relic` profiles validate, including `--initial`. Relic sets `hook_workers=1`. |
| State migration | The 0.1.0 state fixture deserializes, and is inert on a new boot (white-box). The remediation's two-way binary migration is recorded as a summary only. The 0.1.0 binary (`b91619cc…`) and state backups exist in `.work/obtuse-before-020` and the installer backups. |
| Installer rollback | Journal confirms the first attempt: `218/CAPABILITIES` at 05:58:07, 0.1.0 restarted at 05:58:08, successful 0.2.0 start at 05:59:37. Backup `backup.FBc7sIxK` holds the 0.1.0 binary. |
| Corrected user unit | Identical to `deploy/nut-guardian-user.service`. It drops `CapabilityBoundingSet=` (rejected by the user manager) and `After=network.target` (ineffective), and adds notify, watchdog and start-limit settings. Exposure 9.0. The system template keeps the bounding set (3.2 offline). |

### 7.7 New regression risks (changes since `79aad64`)

| Risk area | Result |
| --- | --- |
| Asynchronous persistence | Correct ordering and convergence; R-05 |
| Temporary checkpoints | Same-boot only, boot-ID filtered, newest generation wins; R-05 |
| Shutdown retry state | Bounded and sticky; R-04, R-07, R-08 |
| Boot-scoped authorization | Sound (§7.1); R-13 |
| Watchdog | Heartbeat from loop progress only; not fed by sinks or durable writes (verified while blocked); §7.4 |
| Worker concurrency | Lanes independent; F-08 residual; R-06 |
| Installer migration | Rollback verified; host mode cannot pass (R-01) |
| Configuration compatibility | Stricter external-action validation can push an existing profile into fallback without remote notice (R-02) |
| Privileged broker integration | R-01, R-02, R-08 to R-11 |

## 8. Readiness gates

| # | Gate | Assessment | Prerequisites |
| ---: | --- | --- | --- |
| 1 | Continued dry-run monitoring | **CONDITIONAL PASS** | Owner accepts that Obtuse currently has no automatic UPS protection (native monitor masked, Guardian dry run). Controlled reboot to prove linger start (F-19, gate 10). Keep notifications unconfigured or accept F-13. |
| 2 | Live Pushover notifications | **CONDITIONAL PASS** | Owner approval. One owner-approved `notify-test` to a known device. Hysteresis (`duration_secs`/`samples`) on every notifying rule (R-03). Accept or fix R-06 for critical alerts. Understand that notifications also fire in dry run (F-13) and are stripped in fallback (R-02). Credential file stays 0600 and out of Git. |
| 3 | Live PythonEmailNotify delivery | **CONDITIONAL PASS** | Same as gate 2, with an owner-approved test email through the configured SMTP account |
| 4 | Live audible alarm management | **FAIL** | Not activatable through `run-service` (R-12). Needs a code change, a separate audit of `alarm()` reconciliation and persistence (never audited), and owner authorization for UPS writes with dedicated `upsd` credentials. |
| 5 | Harmless privileged broker qualification | **FAIL** | R-01 makes it impossible; R-02 hides the failure. Then the §7.3 procedure on an isolated system. |
| 6 | Production mitigation and recovery hooks | **FAIL** | F-15 containment (§7.5); size `hook_workers` to at least the number of workloads that can hang, or fix F-08; R-09 identity separation if combined with live shutdown; idempotent hooks with bounded timeouts; R-03 hysteresis; owner authorization |
| 7 | Automatic graceful host shutdown | **FAIL** | Gate 5 passed; R-02 fixed; F-19 and gate 10; R-04 retry policy; R-08 supervision; R-10 qualified in a VM; dedicated system deployment (F-18); decide `unknown_power_shutdown_secs` (R-13); owner authorization for a real shutdown test |
| 8 | NUT-managed UPS output control | **FAIL** | Not implemented: validation rejects `nut_managed`+`arm`, and there is no broker. Needs design, `upsmon` primary/FSD ordering, a separate audit, and electrical review |
| 9 | Unattended automatic power restoration | **NOT VERIFIED** | Depends on gates 7 and 8, the UPS return-from-off behavior, firmware or BIOS power-restore settings, and NUT driver start at boot. Hardware test with owner approval |
| 10 | Controlled host reboot qualification | **NOT VERIFIED** | Owner-approved reboot of Obtuse. Verify: user manager starts before login through linger; Guardian starts and handles NUT absence until `nut-server` is up; `previous_boot` is empty; no commit; status healthy; watchdog active; `NRestarts` sane |
| 11 | Physical ARMv6 deployment on Relic | **NOT VERIFIED** | ARMv6 artifact reproduces (`cafdbdd1…`, v6/VFPv2). Still needed: host key and access, OS, kernel, systemd and linger check, NUT capabilities, resources on real hardware, profile review (`hook_workers=1`, R-12), approval |

## 9. Outstanding activation prerequisites, in order

1. **Code:** R-01 and R-02. Without them, no live gate can pass.
2. **Decisions:** the `unknown_power_shutdown_secs` policy (R-13); the post-failure retry and escalation policy (R-04); the alert-lane design (R-06); hysteresis requirements for external actions (R-03).
3. **Qualification:** controlled reboot (gate 10); harmless broker on an isolated system (§7.3); real broker body in a VM (R-10); a real shutdown test on owner approval; Relic hardware.
4. **For hooks:** cgroup or transient-unit containment (F-15); pool sizing or a fix (F-08); identity separation (R-09).

## 10. Prioritized recommendations

1. **R-01:** replace the `--detail` preflight with a check that can succeed. Add a test against a real polkitd, not a JavaScript evaluator.
2. **R-02:** for armed profiles, do not report READY under a fallback. Re-validate periodically. Keep a critical alert path that survives fallback. Add `After=`/`Wants=` for `dbus.service` and `polkit.service`.
3. Run the controlled reboot (F-19) while still in dry run.
4. **R-03:** require `duration_secs` or `samples ≥ 2` plus recovery hysteresis for rules with external actions, or add a per-rule activation budget.
5. **R-06:** give critical alerts (`failure_notify`, lockout) a dedicated lane.
6. **R-04 and R-08:** re-arm a bounded retry series on escalation (LB, emergency). Alert when the host is still running some minutes after acceptance.
7. **R-05:** warn when same-boot durable state exists without a checkpoint. Retry the store startup probe instead of disabling the writer for the process lifetime.
8. **F-08, F-15, R-09:** do these before any production hook.
9. **R-07:** write the checkpoint before hand-off, or persist an attempt counter that a crash cannot roll back. Keep the latency benefit with an `O_APPEND` tmpfs journal.
10. **R-14:** make the x86_64-musl build reproducible, or drop it. Keep raw migration transcripts.
11. Fix the original harness's `CDPATH` sensitivity in a future harness revision, without rewriting the preserved copy.

## 11. Limits

- No real polkit rule, broker, reboot, poweroff, UPS command, notification, hook or hardware fault was exercised. Storage faults were emulated with `LD_PRELOAD`.
- The watchdog restart was emulated outside systemd.
- Beeper reconciliation logic and the Python adapters' network behavior were not audited beyond code reading.
- FSD, BYPASS and OFF handling was assessed by code review only.
- QEMU was not available, so ARM binaries were checked by reproducible build and ELF attributes only.
