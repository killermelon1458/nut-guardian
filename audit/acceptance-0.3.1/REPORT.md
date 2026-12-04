# NUT Guardian 0.3.1 — independent acceptance review

Date: 2026-12-04. Reviewed HEAD `02d7f6d` (commits `fb73c2d`, `a6738ff`, `46b5318`, `02d7f6d`).
The reviewer did not remediate, install, restart, notify, issue UPS commands, reboot or create a VM.
Production evidence before and after the review is identical (`results/deployment_evidence_*.txt`).

## Verdict

* **No Critical defect. No remaining High software defect.**
* **One High activation blocker remains.** It is a policy and physical issue (A-01), not a code issue.
* **Three Medium items** must be resolved or explicitly accepted before Obtuse's host shutdown is armed (A-02, A-03, A-04).
* **The V-series remediations:**
  * V-01, V-02, V-03, V-05, V-06 and V-07 are fixed. Evidence is listed per finding below.
  * V-04 is only partially effective on this UPS (A-03).
* **The original safety guarantees still hold.** These are the boot-loop fix, bounded shutdown retry, deadline preservation and storage faults.
* **Recommendation:** proceed to physical qualification in stages.
  * Controlled reboot (owner procedure 6) can start now.
  * Attended physical graceful-shutdown qualification can follow once A-01, A-02 and A-04 are closed.
  * Do not leave Obtuse armed unattended until A-03 is closed or accepted.

## Evidence classes

| Class | Meaning |
| --- | --- |
| **SW** | Independently verified software behavior. Covers code review, my own white-box tests, replay of all historical harnesses, and the project's tests, Clippy, fmt and the reproducible build. |
| **VM** | Implementer's disposable-VM evidence (`docs/evidence/0.3.1-vm.log`). I reviewed it; I did not reproduce it. |
| **HW** | Not yet qualified on Obtuse hardware. |

## Replays and builds (SW)

* **fmt / Clippy / tests:** clean, with `-D warnings`. 47/47 unit tests passed. All 15 integration tests passed, including both systemd containment opt-ins.
* **Reproducible build:** a locked release rebuild has SHA-256 `e6c6cc97…`. This equals the recorded artifact and the running Obtuse binary.
* **Historical Rust harnesses:** failure sets are identical to the implementer's evidence, test by test.
  * Original 0.1.0: 27 passed, 4 historical characterizations failed.
  * 0.2.0 re-audit: 28 passed, 7 failed.
  * 0.3.0 re-audit: 9 passed, 1 failed.
* **Dispositions of those failures:** I agree they are obsolete.
  * The two newly failing 0.2.0 tests assert the old defects: a ≥7 s exec delay and ≥3 queue rejections. Both conditions have improved.
  * `r030_characterize_budget_bounds…` used distinct rule IDs, which are now separately keyed under the 60/h class cap.
* **Daemon harnesses (original):** 15/16 held. `hook` is the legacy implicit hook; I accept it as covered by the contained-hook replacement.
* **Daemon harnesses (0.2.0 re-audit):**
  * Every guarantee scenario held.
  * Commits happened at 30.0 s, and none occurred on new OL boots.
  * Primary loss, EIO and kill-during-persistence all committed at about 30.0 s.
  * Under a blocked sync the watchdog gap was 2.3 s at most.
  * `profile_fallback` initially crashed with a harness artifact ("AF_UNIX path too long", caused by my scratch path). I reran it from a short path: no fallback, and the alert was sent.

## V-series verification

| ID | Status | Evidence |
| --- | --- | --- |
| V-01 | Fixed (SW) | Critical cooldown keys now include the rule, and terminal and unconfirmed alerts carry a series. My r030 guarantee tests now emit one terminal page after an earlier outage or capability page. Residual: A-05. |
| V-02 | Fixed by design (SW, VM) | In system mode Guardian makes no user-manager call: `notifier::submit` goes to root-owned, socket-activated workers, and the peer must be UID 0 and inside a root-owned path. The VM ran this with **mock** adapters. Real provider egress was not tested in the sandbox. I verified DNS resolution and the email library import under the same AF/NNP/ProtectHome restrictions. Credential scope: A-02. |
| V-03 | Fixed (SW) | A new boot clears action, class and protection budgets and the outbox, and keeps counts for diagnostics. My r030 test emits one page at +80 s and one at +30 min. |
| V-04 | Partial (SW, VM) | Two cases:<br>1. **Broker loss:** recovery after restoration is immediate. VM-verified at 12:09:29.<br>2. **Reachable broker that rejects:** the first retry after LB onset comes at **+300 s** (`a031_guarantee_lb_initiated…` fails). That exceeds this UPS's `battery.runtime.low` = 120 s. See A-03. |
| V-05 | Fixed (SW, VM) | The broker argv is `--job-mode=replace-irreversibly start poweroff.target`. systemd 255's man page documents exactly this as `systemctl poweroff` without the wall message. A real guest poweroff was observed (VM). |
| V-06 | Fixed (SW) | Separate pushover/email/generic × routine/critical lanes. With the first provider hung, the second critical receipt arrives after 10.5 ms. Each provider outbox is bounded (16 critical, 32 routine) and does not evict the other provider's entries. |
| V-07 | Fixed (SW, VM) | The installer no longer checks trial units. Host mode requires effective `host_shutdown = live` and every requested live capability to be effective. |

### Broker authorization boundary (SW, VM)

* **Authorization check:** `SO_PEERCRED` UID must equal `nut-guardian`, and the PID must equal `MainPID` of `nut-guardian.service`, looked up through `systemctl show`.
* **Protocol:** one byte, with a constant argv; the socket is `0660 root:nut-guardian` in a root-owned directory.
* **Broker hardening:** the broker runs as root with an empty capability bounding set, NNP and `ProtectSystem=strict`.
* **Other processes under the service UID:** the notifier workers run as `obtuse`, which is not in the `nut-guardian` group. Hooks and exec are forbidden in host profiles, so Guardian has no same-UID children.
* **VM evidence:** a non-MainPID process with the same UID was denied, and the instance names show `PID 2325/UID 999`.
* **Polkit plays no part in this path.** No custom policy exists, so pkcheck/Polkit 124 is irrelevant to authorization.

### Containment timing failure

* **Implementer's result:** 804.8 ms against an 800 ms threshold, recorded during parallel builds; the test passed on rerun.
* **My reruns:** I instrumented the same test and ran it 32 times. Results:
  * idle: 46.7–47.8 ms
  * under 32 CPU spinners: 15–58 ms
  * during a concurrent `-j16` release build: 45.6–47.2 ms
* **Reproduction:** none; the 804.8 ms outlier is unexplained.
* **Guarantee:** it still held, because an 8 s hung hook did not delay the commit.
* **Classification:** Info (A-10).

## Remaining findings

| ID | Sev | Finding | Evidence |
| --- | --- | --- | --- |
| A-01 | **High (activation blocker; policy/HW)** | The armed profile powers Obtuse off after a **30 s** outage (`sustained_outage`). UPS output control is not implemented (killpower). If utility returns before the battery is exhausted, the UPS output never cycles and Obtuse **stays off** until someone powers it on (BIOS AC-recovery is never triggered). The UPS currently reports 5,468 s runtime at 7% load, so almost every outage longer than 30 s would become an indefinite outage of the host and its ~30 containers. | `config/obtuse.toml` (seconds = 30, charge < 50); `upsc` read-only values; owner procedure 8 |
| A-02 | Medium | **Notifier credential scope.**<br>• The email worker bind-mounts and *Bash-sources* the whole `~/.config/obtuse/env`. Besides SMTP, that file holds DuckDNS, Plex and Pushover app/user secrets (names only were inspected).<br>• Both workers run as `User=obtuse`, so they inherit `docker sudo libvirt adm kvm`. NNP and the AF_INET-only filter mitigate this, but the workers can still reach every LAN/localhost TCP service. That includes the docker-socket-proxy on 192.168.1.189:2375 and loopback services.<br>• The Pushover mount (`agent-notify/config.json`: token/user plus boolean flags) is appropriately scoped. | `deploy/notifier/*@.service`, `tools/notify_socket.py`, `docs/OBTUSE-NOTIFICATIONS.md` |
| A-03 | Medium | **Persistent LB retry is too late for this UPS.** After an LB-initiated series is rejected while the broker stays reachable, the next series starts 300 s later. Config validation rejects anything below 300 s. A duration-initiated failure re-series immediately when LB arrives (verified), and broker restoration retries immediately. Only the rejecting-but-reachable case is left without an effective retry. | `a031_guarantee_lb_initiated_rejection_retried_within_lb_runtime`: retry at 310 s against LB onset at 10 s |
| A-04 | Medium | **No production migration path or guard.** `install.sh --system` neither stops nor disables the enabled, lingering user-scope Guardian. The two scopes also use different lock files. A naive activation would run two Guardians against one UPS, with duplicate live notifications. No Obtuse system-role activation and rollback procedure exists, because owner procedure 7 points only to the VM document. | `deploy/install.sh` lines 39–75; `docs/OWNER-QUALIFICATION.md` §7 |
| A-05 | Low | **Protection-alert headroom is shared.** All `*_unavailable`, `safety_state_uncertain`, terminal and unconfirmed alerts share one 60/h budget, and every failure_notify action counts. Three capabilities flapping every 4 min exhausted it, and the terminal-failure page was then suppressed. This is recorded as `critical_notification_rate_limited`. | `a031_guarantee_terminal_failure_page_survives_capability_flapping`: 0 of 2 pages |
| A-06 | Low | **No "host is shutting down" alert in the armed profile.** Arming removes the `*_simulated_shutdown` actions and adds no replacement. Only the low-battery rule pages, so a 30 s or 50%-charge commitment is silent apart from the 5 s utility-lost warning. Pending outbox entries are dropped at the next boot, and nothing pages that the host recovered from a protective shutdown. | armed sed in `docs/VM-QUALIFICATION-0.3.1.md`; `State::restore` |
| A-07 | Low | **The VM does not fully represent Obtuse.** It lacked:<br>• the real `notify.py` (a mock was used), the real PythonEmailNotify (a stub was used) and network egress<br>• a real nut-server/usbhid-ups (a fixture was used, with charge fixed at 90, so the 50% rule never ran)<br>• the real workload set (the guest had none; Obtuse has ~30 containers and a 90 s default stop timeout)<br>• the broker-reachable-but-rejecting case<br>Authorization, sandbox, irreversible poweroff and boot non-recommitment are adequately represented. | `tools/qualification-vm-provision.sh` |
| A-08 | Info | The armed profile still says `mode = "dry_run"` and "This profile performs no live protective writes." `[capabilities]` overrides both, which misleads a reviewer. | generated `armed.toml` |
| A-09 | Info | The notifier socket authorizes by UID only, while the broker uses UID plus MainPID. This is acceptable while only Guardian uses that UID, provided the trial client unit is not left installed. The 60 s health probe starts two system worker instances per minute, which adds journal volume. | `notify_socket.py`, `health.rs` |
| A-10 | Info | Containment timing outlier (see above). Widen the margin, or log the measured delta. | `results/containment_timing_repeats.log` |
| A-11 | Info | Any user rule ID ending in `_unavailable` is classified as a protection alert. | `policy.rs` emit |

## Activation prerequisites for Obtuse graceful shutdown

1. **Owner decision on A-01.** Set a production outage threshold suited to the measured runtime. A runtime/charge policy is a better fit than 30 s. Also choose a power-return strategy: BIOS "power on AC restore" only helps if the output drops, so the options are qualified UPS killpower (procedure 8), WoL/remote power-on, or accepting manual restart.
2. **Re-scope notifier credentials (A-02).**
   * Use a dedicated email file holding only the four SMTP values and the recipient.
   * Run the workers under a dedicated worker UID or `DynamicUser`, with `LoadCredential=`, `SupplementaryGroups=` empty, and `IPAddressDeny=` for LAN ranges.
   * Keep the DNS stub reachable.
3. **Close or accept A-03.** For example, retry LB-initiated rejections after `escalation_backoff_secs`, or allow an interval of ≤60 s.
4. **Write an Obtuse system-role activation and rollback procedure (A-04).** It must:
   * stop and disable the user unit before starting the system unit, then verify that only one Guardian is running
   * install the broker and notifier units from reviewed files, using the reviewed effective overrides (`systemctl cat`)
   * provide a rollback back to the user unit
5. **Add a commitment notification to the armed profile (A-06).**
6. **Run controlled physical tests with console access, after the grounding repair:**
   * a reboot (procedure 6)
   * one real provider delivery from the system sandbox
   * a pulled-utility test on the real driver with the final thresholds, observing poweroff duration with the real workloads
   * the power-return behavior chosen in step 1

## Reproduction

* `audit/acceptance-0.3.1/run_rust_accept031.sh` runs the four new white-box tests (`rust/policy_accept031.rs`). Two pass and two fail, the failures being findings A-03 and A-05.
* `TMPDIR=<short path> tools/run-audits.sh` replays every historical harness. Use a short path for the `profile_fallback` socket.
* `collect_evidence031.sh` collects production evidence read-only.
* `results/` holds:
  * the replay logs
  * the project test, Clippy and fmt logs
  * the logs from all 15 integration tests, including the opt-ins
  * the timing repeats
  * the source identity
  * the before/after deployment evidence
