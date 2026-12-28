# NUT Guardian 0.3.1 targeted qualification

Source: `a6738ff` and `46b5318`. The original independent 0.3.0 re-audit
is preserved at `fb73c2d` in `audit/reaudit-0.3.0/`. Earlier audit artifacts
remain unchanged. The independent Gmail recipient integration at
`361ba3e` is retained.

## Finding dispositions

| Finding | Disposition and evidence |
| --- | --- |
| V-01, High | Fixed. Shared-action paging independently emits the earlier outage or authorization alert and the later terminal failure. In the re-audit fixtures, terminal pages changed from zero to one. Protection events have a reserved bounded budget. The outbox records rejection, deferral, uncertain handoff, expiry and result. The actual guest reported terminal failure to both mock providers after the broker was unavailable. |
| V-02, High | Fixed and guest-verified. System Guardian with dedicated UID, `ProtectHome=yes` and `NoNewPrivileges=yes` used fixed socket-activated provider services under systemd 255.4. No interactive user manager is required. Requests carry message data only. The workers run independently with bounded cgroups and narrowly scoped read-only source mounts. Guest test validated synthetic mounts, broker-loss alert delivery and recovery without granting the workers shutdown authority. Production credential delegation still needs authorization. |
| V-03, Medium | Fixed. Boot-relative cooldown, rate and outbox timings are scoped by boot ID. The previous boot retains diagnostic counts. Old state decodes with defaults and fresh alerts are eligible independently of wall-clock correction. The preserved post-boot fixture emits both new alerts. |
| V-04, Medium | Fixed. Initial attempts stay bounded. Continued fresh `OB LB` can start additional bounded series at the configured interval, including after process restart and series exhaustion. An accepted request is not automatically duplicated. Continued operation past the observation timer remains visible. The old audit now escalates LB-initiated failure. The guest retained commitment after five rejections and used restored authorization to retry. |
| V-05, Medium | Fixed. The broker asks PID 1 to start only `poweroff.target` with `replace-irreversibly`. The installed systemd 255.4 rejected an ordinary destructive replacement of a harmless queued irreversible job. The disposable guest separately exercised actual broker-triggered poweroff. |
| V-06, Low | Fixed. Pushover and email have independent routine/critical lanes and bounded per-provider outboxes. The re-audit's second critical adapter completed in about 10 ms behind a hung first adapter. The actual guest verified both directions against mock providers. New unit tests verify timeouts of both providers, queue rejection without evicting the other provider, and restart handling. |
| V-07, Low | Fixed. Trial evidence is retained separately from current authorization. The installer checks active fixed notifier endpoints and requested live capabilities in the real system service. The guest's armed installation succeeded after removing trial units. The non-service process sharing the Guardian UID was rejected by the trial. |

Additional audit observations were handled within scope. The healthy
armed broker and notifier reachability check now uses a 60-second
interval. Channel classification also recognizes the packaged adapter
invoked with `python3`, and the manual test rejects disabled or simulated
channels. Manual test remains operator-triggered and bypasses normal
event budgets. Socket activation assigns independent system worker
instances. The stale late durable lease diagnostic (V-11) remains
outside the seven findings. The exact previously failed test unit was
confirmed inactive with no remaining PIDs before reset and then reported
`LoadState=not-found`.

## Regression verification

Formatting, Clippy with denied warnings, locked offline release, 47 Rust
unit tests and 15 integration tests passed. Both containment tests ran
explicitly under `NUT_GUARDIAN_TEST_SYSTEMD=1`. During parallel builds,
the preparation fixture recorded 804.8 ms dispatch against its 800 ms test
threshold. The unchanged fixture passed on rerun after those builds.
This is an observed host-scheduling sensitivity, distinct from missing
deadline arbitration. ARMv6 hard-float (ARM1176) and AArch64 (Cortex-A53)
release builds passed QEMU user-mode configuration smoke tests.

| Independent harness | Final outcome |
| --- | --- |
| Original 0.1.0 Rust | 27 passed, four historical characterizations fail as expected. All original white-box guarantees still hold. |
| Original 0.1.0 daemon | 15 of 16 as written. The old implicit live preparation hook is rejected by design. The current opt-in containment test separately verifies the original cancellation/commitment guarantee (#40). |
| 0.2.0 Rust re-audit | 28 passed, seven obsolete expectations. Four legacy counts or behaviors (hook queue capacity, flap counts, final-for-boot failure, total rejection count) and the removed pkcheck preflight persist. Two more assertions require generic notification serialization or its previous queue count. Current evidence shows progress instead of delay. |
| 0.2.0 daemon re-audit | All cases with a `held` assertion held. A whole-process hang still relies on the watchdog. |
| 0.3.0 Rust re-audit | 9 passed, one obsolete expectation. The five previously failed guarantee tests now pass. The old bound expected only 12 deliveries/hour across distinct critical event types using one action. The revised bound is 12 per event/action within a 60/hour ordinary critical class, with separate protection failure headroom. |

The existing outage, monotonic retry, busy and failed storage, advisory
trust, dry-run, hook isolation, workload recovery and capability-failure
fixtures remain in use. Full logs are retained in `docs/evidence/0.3.1-*`.
The preserved 40 original guarantees still include a production-path
replacement for the unsupported legacy implicit hook fixture.

## Obtuse

Only Guardian restarted at 12:05:42 CST. It is 0.3.1, enabled under the existing user
manager, with healthy OL telemetry, advancing watchdog and live Pushover
plus independent Gmail delivery configuration. The operator profile was
byte-identical. No real notification qualification messages, UPS commands
or power actions were sent on Obtuse. The native NUT monitor remains
masked and inactive. Host shutdown remains simulated, UPS output, beeper
and production hooks remain disabled, and no broker or system notifier is
installed on Obtuse.

Installer rollback backup:
`/home/obtuse/.local/state/nut-guardian-installer/backup.HnUjiGap`.
The previously installed binary matches the independent 0.3.0 baseline.
Over 125 seconds, 0.3.1 averaged **0.024% of one core**, peaked at
**4,624 KiB RSS** and used 13 threads.

## Disposable VM and next activation gates

See [VM evidence and reproduction](https://github.com/killermelon1458/nut-guardian/blob/923e2b6162f421ec6f11b8d88e5401682b5734b5/docs/VM-QUALIFICATION-0.3.1.md).
The VM used a clean Ubuntu Noble appliance at the same systemd 255.4
build and Polkit 124 as Obtuse. The broker itself authenticates with Linux
peer credentials and MainPID, with no custom Polkit policy. The VM had no
host devices, credentials, state or control sockets. The real armed
system service delivered mock outage and failure alerts, recovered
authorization and powered off the guest. Two subsequent boots reacquired
OL with the previous commitment only diagnostic. Both VM images and the
seed were removed. Physical Obtuse qualification remains separate.

Before an Obtuse activation, the owner must approve the system role and
its two narrowly mounted credential files, review the installed root
broker/worker overrides, approve host shutdown policy and grounding-work
precautions, and qualify a physical controlled re-boot and shutdown with
console access. NUT-managed UPS output and unattended restoration remain
unqualified. No production authorization was installed.
