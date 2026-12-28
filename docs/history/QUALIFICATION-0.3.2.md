# NUT Guardian 0.3.2 readiness report

The independent 0.3.1 acceptance report and supporting evidence are
preserved verbatim at `9cf14fd`. Earlier audit records are unchanged.
Obtuse remains in the user observation scope and its operator profile,
including the dedicated direct-email recipient, stays byte-identical.

## Finding dispositions

| Finding | Disposition |
| --- | --- |
| A-01 | Owner-accepted manual availability trade-off. The downstream smart switch and BIOS behavior require the attended physical check. UPS-managed output interruption and unattended restoration are deferred. The 30-second provisional qualification threshold remains. |
| A-02 | Distinct DynamicUser workers use systemd `LoadCredential` with root-only volatile field projections, no group inheritance or shared credential mounts. Synthetic guest tests exercised actual sandbox credential ownership and local-network exclusion. Live provider egress with production credentials still requires approval and qualification. |
| A-03 | Reachable rejections use independent 2-second/five-attempt emergency series, followed by 10, 20 and at most 30 seconds of backoff. Ordinary rejection uses 300 seconds. The acceptance test retry occurs at 30 s from test start, 20 s after LB onset, compared with 300 s after onset in 0.3.1. The commitment and restart protections remain. |
| A-04 | Normal installs refuse an active/enabled opposite scope, and 0.3.2 uses a shared kernel lease per UPS endpoint. The scoped migration tool requires fresh safe state, copies durable and runtime safety records, and restores the original service if activation fails. Reproduced in both directions in the actual guest, including injected startup failure and refusal on battery. |
| A-05 | Authorization, other capability failures, low-battery, transition and terminal notices have distinct reserved budgets and per-provider reservations. The preserved three-capability fixture emits two terminal alerts. The new one-token-per-provider fixture verifies that a commitment and terminal failure remain separately eligible alongside a saturated capability class. |
| A-06 | Optional preparation, actual/simulated commitment, startup, previous commitment, restored utility and restored capability alerts. Existing failure alerts are preserved. Boot notices explicitly treat historical commitment as context and do not claim unattended recovery. Obtuse's existing live operator alert policy was preserved. |
| A-07 | Complete guest, independent harness and architecture verification is documented below. Physical wiring, battery runtime, workload shutdown time, real provider delivery under the system sandbox and manual restart remain separate gates. |

A-08 is addressed by using `mode = "host_shutdown"` in the armed guest
profile and reporting actual `shutdown_mode` independently of the
legacy configuration mode. A-09 retains a dedicated Guardian UID as
the notifier socket boundary. The harmless broker still requires UID
and MainPID, and healthy endpoint polling remains bounded at 60
seconds. A-10 reported a historic scheduling outlier rather than a
repeatable correctness defect. Run both explicit containment tests
and inspect their result. A-11 is addressed by assigning reserved
policy budgets from internal event sources instead of wildcard user
rule IDs.

See [ten owner procedures](https://github.com/killermelon1458/nut-guardian/blob/923e2b6162f421ec6f11b8d88e5401682b5734b5/docs/PHYSICAL-QUALIFICATION-0.3.2.md) for sequence,
read-only checks and distinct approvals. The selected manual strategy
does not depend on automated UPS output restoration or smart-switch code
in Guardian.

## Regression design

The original, 0.2.0, 0.3.0 and 0.3.1 acceptance tests are retained without
changes. The old one-hour acceptance characterization assumes five
minutes between emergency series and a page after each series. That
expectation is superseded by the dedicated emergency retry policy and
independently rate-limited notices. Its replacement checks an upper
attempt bound, a minimum interval and at most one terminal page per
commitment per five minutes. The old `pkcheck` characterization still
uses the removed mechanism. Legacy implicit live-hook fixtures are
covered by the current explicit containment tests.

## Disposable guest recipe

Use the guarded `tools/qualification-vm.sh` boot, ssh, stop and cleanup
commands and the Noble image procedure in
[the previous VM guide](https://github.com/killermelon1458/nut-guardian/blob/923e2b6162f421ec6f11b8d88e5401682b5734b5/docs/VM-QUALIFICATION-0.3.1.md). Transfer only a public
archive and the compiled artifact into the isolated guest. Run
`tools/qualification-vm-provision-032.sh` there to install synthetic
fixtures, the limited provider sockets, the harmless broker trial and
the user baseline. The guest's `vm-fake-nut.py` consumes a status string at
`/run/nut-guardian-vm-power`. Absence means OL. The system test profile
is `~/guardian-test-profiles/system.toml`. The localhost 2375 fixture
has no Docker access and proves isolation from an otherwise reachable
service. Source credential material remains entirely synthetic.
For reachable rejection, use the guest-only
`tools/qualification-vm-broker-reject.py` in the broker instance unit's
root-controlled test override. It preserves peer identity checks,
acknowledges probes, and rejects every dispatch. Remove the override
only when ready for the real broker to power off the authorized guest.

## Software and production verification

The locked offline release, formatting and Clippy with warnings denied
passed. All 49 Rust and 15 integration tests passed, including the opt-in
detached/double-fork and emergency-preparation containment tests. The
x86-64 GNU release is 2,607,624 bytes. The ARMv6 hard-float and AArch64
musl releases are 2,247,528 and 2,172,288 bytes respectively. Both
validated the default dry-run profile under QEMU user emulation. ELF
attributes report ARMv6 and VFP register arguments. Physical Pi execution
remains unverified.

| Preserved replay | Result |
| --- | --- |
| Original Rust | 27 passed, four assertions characterize pre-fix reboot, trust, corrupt-state and notification behavior. |
| Original daemon | The implicit live-hook fixture did not start its hook under the current opt-in configuration. The current explicit opt-in integration started and killed the hung hook at commitment. Other original checks held. |
| 0.2.0 Rust | 28 passed, seven older assertions failed. The failures concern legacy queue saturation and flapping, the removed Polkit probe, the expectation that a slow provider delays a healthy one, and assumptions of one terminal series per boot. |
| 0.2.0 daemon | All explicit guarantees held. The tmpfs-loss characterization measured 5 ms of deadline extension. Stopping policy progress across a protective deadline delayed dispatch by 18.004 s in the watchdog fixture. A watchdog cannot dispatch while the process is stopped. |
| 0.3.0 Rust | Nine passed, one characterization still expects the previously shared critical limit. Current control maintains safety-event budgets while ordinary rule dispatch is independently bounded. |
| 0.3.1 acceptance | Three passed, including both new target guarantees. The obsolete one-hour cadence assertion recorded 455 requests, 91 terminal series and 12 terminal notifications. The revised controlled-clock test passed. |

Obtuse activated the final binary at 17:10:58 CST on December 4, 2026.
The installer verified live NUT telemetry and preserved the existing
operator profile byte for byte. Its final rollback directory is
`~/.local/state/nut-guardian-installer/backup.dwV1wZQY`. No migration was
performed on Obtuse. Confirmed online power, progressing watchdog,
healthy logging and separate live provider capabilities. No additional
real test message was sent. Host shutdown remains simulated. The native
monitor is masked and inactive, the broker and system notifier sockets
are absent, and UPS output, beeper and production hooks remain disabled.

Over 125 seconds, 26 samples recorded a 4,776 KiB median and 4,792 KiB
peak RSS, 0.024% average use of one CPU core, and 13 threads. This is
an Obtuse idle observation measurement. It does not represent ARMv6
resource usage or performance while actions execute.

## Disposable guest results

The isolated Noble guest used systemd 255.4 and Polkit 124, two vCPUs,
1,536 MiB RAM and no production sockets, credentials or physical USB
passthrough. The harmless broker accepted the real service's MainPID and
rejected a caller outside it with the same UID. During a simulated UPS
emergency the reachable rejecting broker exercised five requests at
0, 4, 8, 12 and 16 seconds (including the configured two-second poll
and receipt processing cadence). Both mock providers independently
acknowledged commitment and then terminal failure with a one-token
per-event cap. The real broker was then restored and the next emergency
series ended in an actual, observed guest kernel poweroff. It used the
systemd irreversible poweroff transaction. No real provider egress,
physical UPS output interruption or host shutdown was exercised.

In both tested directions a healthy mock provider completed ten seconds
before the stalled peer failed. The real notifier worker identities
contained no supplementary privileged groups and received only the
provider's scoped settings. Their sandbox blocked the test port 2375 on
loopback. Public destinations remain governed by the TLS provider client
and the documented sandbox limitations.

Stopping the guest broker socket degraded host capability while telemetry
continued. Restarting the socket restored observed authorization. The
one-token stress profile is intentionally too small for two routine
restoration messages from a single event. The per-provider allowance is
reserved only for safety events. At the following cold start the prior
commitment was visible, present power was OL, and no new shutdown was
committed. The two startup-history notices were acknowledged after mock
secrets were freshly projected into the volatile directory. The
projection must be repeated after reboot until an owner-approved
boot-time provisioning workflow is installed and qualified.

For recreation, follow the exact off-root Noble image and transfer
commands in the [VM guide](https://github.com/killermelon1458/nut-guardian/blob/923e2b6162f421ec6f11b8d88e5401682b5734b5/docs/VM-QUALIFICATION-0.3.1.md). Substitute
`./tools/qualification-vm-provision-032.sh` for the final provisioning
command. Use the resulting guest profile for the migration commands in
[procedure 7](https://github.com/killermelon1458/nut-guardian/blob/923e2b6162f421ec6f11b8d88e5401682b5734b5/docs/PHYSICAL-QUALIFICATION-0.3.2.md#7-user-to-system-migration-and-rollback).
Test a target startup failure with a guest-only `ExecStart=/bin/false`
override before the working forward and reverse migrations. Use the
guarded cleanup command from the same guide. Keep the serial log outside
the run directory before removing it.

The qualification mount had **2,147,489,513,472 bytes** available before
creation, with a **774,955,008-byte maximum observed allocation** against
a 4.3 GiB design bound including its independent base and overlay.
After cleanup it reported **2,147,489,517,568 bytes** available. Both
QCOW2 images, the seed ISO, temporary SSH key and downloaded checksum
file were removed. No snapshots existed. The production domains used
separate disks and were unchanged. The retained evidence consists of
about 173 KiB of small local guest transcripts and the tracked filtered
transcript. No guest disk or VM definition remains.
