# NUT Guardian 0.3.2 — independent operational acceptance review

**Date:** 2026-12-04.
**HEAD:** `3749ea7`, reviewing `9cf14fd`, `0ebe31d`, `8c598ee`, `5315a35`, `a081852` and `3749ea7`.

**Restrictions observed:**
- I made no changes to the production implementation or configuration.
- I restarted no services, sent no notifications, read no secret values, issued no UPS commands, installed no authorization and did not reboot.
- I created no VM; the existing VM evidence was sufficient.
- Production evidence before and after the review is identical (`results/deployment_evidence_*.txt`).
- The running binary `7c6992e9…` equals a locked rebuild of HEAD.

## Verdict

**Ready for owner-supervised physical qualification, in the documented order.**

- **No Critical or High software defects remain.**
- **A-02 through A-07 are remediated.**
- **Leaving Obtuse armed and unattended still needs:** the hardware gates in procedures 3, 4, 6, 8 and 9, plus two configuration items (C-1 and C-2).
- **The watchdog limitation is a documented residual risk, not an activation blocker.**

## Evidence classes

| Class | Meaning |
| --- | --- |
| **SW** | I verified it independently through code review, my new tests, replays of all historical harnesses, project tests, Clippy, fmt and a reproducible build. |
| **VM** | The implementer's disposable-guest evidence (`docs/evidence/0.3.2-vm.log`, `tools/qualification-vm-provision-032.sh`). I reviewed it; I did not rerun it. |
| **HW** | Physical qualification on Obtuse that is still outstanding. |

## Regression and preservation (SW)

- **Project checks:**
  - fmt and Clippy (`-D warnings`) are clean.
  - All 49 unit tests pass.
  - All 15 integration tests pass, including both systemd containment opt-ins.
- **Original Rust harness:** 27 pass and 4 fail.
  - The failures are the same 4 historical characterizations as before.
  - All original white-box guarantees hold.
- **Original daemon harness:** 15 of 16 held.
  - The 16th is the legacy implicit hook, which is covered by the contained-hook opt-in test.
- **0.2.0 daemon harness:** every guarantee held.
  - Commits occur at 30.0 s, and no commitment occurs on new OL boots.
  - Primary loss, EIO and blocked sync delay protection by about 1 s at most.
  - Watchdog hang: 18.004 s.
- **0.2.0 Rust harness:** 29 passed and 6 failed.
  - The implementer saw 7 failures. The extra one, the notification-queue rejection count, is timing-dependent: 3 rejected in my run, 2 in theirs.
  - All failures are obsolete expectations.
- **0.3.0 Rust harness:** 9 passed, 1 obsolete.
- **0.3.1 acceptance harness:** 3 passed, 1 obsolete.
  - The obsolete test is the one-hour cadence characterization, which assumed the old 300 s series spacing.
  - The two guarantees that previously failed now pass:
    - LB retry at 30 s, which is 20 s after LB onset.
    - Terminal pages after capability flapping: 2 of 2.
- **Boot-loop fix:** preserved. No commitment occurs on a new boot with OL; the true-new-boot fixture, my `a032` startup test and two VM boots all confirm it.
- **Shutdown commitment:** preserved. Commitment holds through rejection, restart loops and LB persistence.

## New tests (`rust/policy_accept032.rs`, all pass)

| Test | Result |
| --- | --- |
| `lb_rejection_retry_cadence_and_bounds` | Reachable broker that rejects every request:<br>• 20 requests inside the 120 s LB runtime, in series at 10, 30 and 60 s, and so on<br>• largest gap between requests: 32 s<br>• 455 requests per hour<br>• 12 terminal pages per hour (at most one per 5 min) |
| `restart_loop_keeps_emergency_bounded` | Process restarted every 4 s under LB: 80 requests in 10 min, commitment kept |
| `commitment_and_terminal_pages_survive_saturated_classes` | Saturated capability, authorization and ordinary critical classes (144 background pages): commitment pages 2 of 2, terminal pages 2 of 2 |
| `startup_after_commitment_semantics` | New boot after a commitment: the flag is set and no commit happens on OL. A same-boot restart does not repeat the startup notice. |

## Finding-by-finding disposition

| ID | Category | Disposition |
| --- | --- | --- |
| A-01 | Accepted operational limitation | **Consistent with owner policy (SW).** `host_recovery` defaults to `manual`. `ups_managed` is rejected for an armed profile. Guardian has no output-control or switch code. The 30 s threshold is explicitly provisional pending procedure 4. |
| A-02 | Remediated (SW, VM), with C-1 open | **Credential projection:** the operator-side projector passes only the provider keys: 2 for Pushover, and the 4 SMTP values plus the Guardian recipient for email. The DuckDNS, Plex and relay values are excluded. The receiving side is root-only (0700), and a root validator rejects any key-set mismatch.<br>**Worker identity:** each worker is a distinct `DynamicUser` with empty `SupplementaryGroups=` and `ProtectHome=yes`, and gets only its own `LoadCredential`. Nothing from home is mounted. The VM mock asserted the dynamic UID, no extra groups, no home access and the exact key set.<br>**Network:** `IPAddressDeny` covers loopback, link-local, RFC1918, CGNAT and ULA, with only the DNS stub allowed. Every address Obtuse has falls inside a denied range (checked read-only), including the LAN 2375 proxy and the Tailscale addresses. The VM verified loopback 2375 blocked inside the sandbox. This is private-range exclusion, not a provider allowlist (documented, accepted).<br>**Provider independence:** in both directions the healthy provider delivered about 10 s before the stalled one failed (VM). |
| A-03 | Remediated (SW, VM) | **Emergency retry:** emergency series retry every 2 s, 5 attempts, with a 10→30 s cooldown capped at 30 s. Ordinary rejection waits 300 s. The VM showed a real rejecting broker giving 5 requests, then a real poweroff once the broker was restored. |
| A-04 | Remediated (SW, VM) | **Scope guard:** the installer refuses when the opposite scope is active or enabled, and both scopes share one lock.<br>**Instance lease:** a kernel abstract-socket lease per `server:ups`; both units share the host network namespace.<br>**Migration:** `migrate.sh` refuses an outage, a commitment, a pending notification, a different UPS or an existing target. It backs up both state layers and rolls back on failure. The VM exercised refusal, injected-failure rollback and both directions. **Not run on Obtuse** (out of scope). |
| A-05 | Remediated (SW) | Per-class, per-provider reserved budgets keyed by internal event source, not by rule-name pattern (A-11 closed). The 0.3.1 flapping test and the new saturation test pass. |
| A-06 | Remediated (SW, VM), opt-in | Commitment, preparation, startup, startup-after-commitment, utility-restored and protection-restored notices exist. Commitment is labelled real or simulated. Lifecycle notices are opt-in: Obtuse's armed profile must list them (C-2). The VM delivered both boot-history notices, but only after manual re-projection (C-1). |
| A-07 | Remaining work is hardware qualification | The software and VM coverage gaps are closed. The real provider egress, real NUT driver, battery runtime, workload stop time, switch and BIOS behavior are listed as HW gates in procedures 3, 4, 6 and 9. |
| A-08 to A-11 | Closed or accepted | The guest armed profile uses `mode = "host_shutdown"`. A-09 is acceptable. A-10 was not reproducible. A-11 was fixed by the budget classes. |

## Remaining items

| ID | Category | Severity | Item |
| --- | --- | --- | --- |
| C-1 | Configuration requirement; activation prerequisite for unattended use | Medium | **Credentials are lost at every reboot.**<br>• Projections live in `/run` and disappear on reboot. After any reboot (graceful-shutdown recovery, crash or power loss) both providers stay unavailable until the operator reruns `delegate-notification-credentials.sh`.<br>• Startup and boot-history notices expire after 5 min, and later alerts cannot be delivered.<br>• Protection itself is unaffected.<br>• Either approve a boot-time projection (for example, a root-only `/etc/credstore` copy or a reviewed projection unit), or explicitly accept manual re-projection and add it to the recovery runbook. Obtuse does not reboot automatically (`Automatic-Reboot "false"`), so manual re-projection is workable. |
| C-2 | Configuration requirement | Medium | **No reviewed Obtuse armed system profile exists.** Procedure 7 says to copy the operator profile, but the only recipe is the guest `sed` in `qualification-vm-provision-032.sh`. The reviewed profile must:<br>• drop the `*_simulated_shutdown` actions<br>• set `mode = "host_shutdown"` and `arm = true`<br>• list `[lifecycle_notifications]`, at least `commitment` and `previous_commitment`<br>• take its thresholds from procedure 4 |
| L-1 | Software (minor) | Low | **Info-level lifecycle notices can suppress each other.** Preparation, startup, utility-restored and protection-restored use the routine per-action cooldown (60 s). When they share an action ID (as in the guest profile) a second notice within 60 s is suppressed. Use distinct action IDs per event. |
| L-2 | Software (minor) | Info | **The lease key is the literal `server:ups` string.** Two profiles that name the same UPS differently (for example `[::1]` and `127.0.0.1`) would not collide. The migration tool compares the strings, so this only matters for hand-installed profiles. |
| L-3 | Documentation | Info | **A superseded procedure will now fail.** `OWNER-QUALIFICATION.md` §5 still runs a second Guardian against the production UPS, which the lease now refuses while production is running. It is marked superseded by `PHYSICAL-QUALIFICATION-0.3.2.md` §5. |

## Watchdog limitation — residual risk, not a blocker

**Behavior:** if the policy loop itself stops, nothing can dispatch until systemd's watchdog (20 s) kills the process and restarts it (`Restart=on-failure`, 3 s, unlimited). The restarted process recovers the commitment from the checkpoint. The fixture measures 18 s past the protective deadline, and the guarantee still held.

**Why it is not a blocker:**
- It needs a policy-thread stall. Storage stalls are isolated on a separate thread, and fixtures show at most ~1 s of impact.
- The cost is bounded at about 20–25 s.
- No single userspace controller can do better. The native monitor is masked deliberately to keep one controller.

**Practical implication:** procedure 4 thresholds must keep at least ~30 s of reserve in addition to the measured workload shutdown time. On LB that means 120 s minus 30 s, minus the workload stop time.

**Not covered:** a kernel or D-state hang that blocks restart. This is accepted as part of the general abrupt-loss risk.

## Physical qualification procedures

The procedures are complete, coherent and correctly staged.

- **Ready to run now:** 1 (reboot) and 2 (post-boot checks). Neither is armed.
- **Electrical:** 3 (an electrician repairs and checks the wiring, then a supervised transfer) gates 4, 9 and 10.
- **Independent:** 5 (beeper), 6 (delegation and live egress) and 8 (harmless broker).
- **Final:** 9 (graceful shutdown), only after 1–4 and 6–8. Procedure 10 is correctly deferred and does not gate Obtuse.

**Small additions needed before procedure 9:**
- (a) Produce and review the armed profile (C-2).
- (b) After the recovery boot, re-run the credential projection within 5 min, then verify the `startup_after_commitment` page (C-1).
- (c) Record a ≥30 s reserve in the threshold derivation (watchdog residual).

## Residual risks (owner-accepted or documented)

- **Manual availability (A-01):** after a graceful shutdown with utility restored, Obtuse stays off until the switch or the owner acts.
- **Relic:** `host_shutdown = "disabled"`, with abrupt power-loss risk at battery exhaustion. This is consistent with the owner's policy, and the profile validates.
- **Provider acceptance is not delivery:** an acknowledgement is not device or inbox receipt. Public destinations are not allowlisted.
- **Watchdog residual:** as above.

## Reproduction

| Artifact | Purpose |
| --- | --- |
| `run_rust_accept032.sh` | Runs the 4 new white-box tests |
| `TMPDIR=/tmp/<short> tools/run-audits.sh` | Replays every historical harness. The short path is needed for the AF_UNIX path limit. |
| `collect_evidence032.sh` | Collects read-only production evidence |
| `results/` | Replay logs, project test, Clippy and fmt logs, integration logs, source identity, and before/after deployment evidence |
