# NUT Guardian 0.2.0 qualification, 2026-12-04 CST

Source release `a09bb0f` and user-unit correction `58b1c8e`. The original independent audit is preserved
at `8e30bc0`, for audited source `79aad64` and deployed 0.1.0.
This report covers software, emulation, and live read-only monitoring.

| Evidence | Original | 0.2.0 |
| --- | --- | --- |
| Independent guarantees | 28 held, 12 falsified out of 40 | 40 held, zero falsified |
| Independent Rust harness | 24 passed, 7 failed | 27 passed, four assertions of known old defects failed |
| Independent daemon harness | 16 runs, five falsified guarantees | 16 of 16 guarantees held |
| Project regression gates | 25 Rust tests, four integration tests | 34 Rust tests and nine integration tests, all passed. Formatting, Clippy and locked offline release build passed. |

Both preserved scripts ran unchanged in a disposable checkout on the
0.2.0 source. The independently rebuilt executable matched the deployed
release. Original characterization failures and known fixture limits are
explained in the [finding matrix](AUDIT-REMEDIATION.md).

## Reproduced timing and request results

- Original source rerun produced commitments on restored power in three of
  three synthetic reboots. The preserved fixture reported zero new 0.2.0
  commitments. A separate fixture that changes both disks and elides the
  runtime copy verified actual boot-identity transition behavior.
- The original 8-second storage-delay run recorded a decision at 30.004 s
  but observed it at 46.044 s. On 0.2.0 commitment was observed at
  30.036 s and the independently recorded actual dispatch was
  30.003 s from the simulated outage stimulus. A second fixture kept
  sync blocked indefinitely or returned EIO. The daemon continued updating
  telemetry and watchdog heartbeats, and dispatched simulated low-battery
  protection within 500 ms while durable acknowledgment remained at zero.
- The unarmed shutdown test issued five rejected attempts and reached
  `shutdown_failed`. The before-result process restart regression reissued
  the request. A recorded broker acceptance suppressed duplicate requests
  under the same boot identity. No test requested actual host poweroff.
- Intact, truncated and deleted primary-state fixtures retained same-boot
  protection deadlines. The isolated total-loss test verifies initialization
  evidence and recovery quarantine. The blocked-stdout fixture wrote
  16 audit lines to disk while protection progressed.
- The original recovery fuzzer preserved a maximum of two dispatches per
  600-second window. Independent workload hooks completed without waiting
  behind an unrelated stalled hook. Narrow broker policy and submission
  were evaluated using harmless mocks.

Reproduced summaries and the unchanged-harness rerun output are in
[evidence/](evidence/). The committed Rust log trims trailing whitespace.
The exact rerun and the full daemon records are in the local development
area under `.work/0.2.0-audit-raw/`. The original reports remain in [audit/](../../audit).

## Obtuse deployment

The repository installer activated only the 0.2.0 `nut-guardian.service`
in the lingering systemd user manager. It used the same profile contents
and backed up its operator configuration, installed executable and durable
state before replacement. The working 0.1.0 binary was separately saved with
its original checksum. A two-way dry-run migration through the actual old
and new binaries demonstrated v1 state readability and the same current
outage start on isolated fixtures. The installation failure/restore suite
checked binary and configuration restoration separately.

- The first upgrade attempt exposed systemd user-manager rejection of
  the capability bounding directive. The real installer restored the
  earlier binary and healthy 0.1.0 service, then accepted the compatible
  0.2.0 unit on retry. The system-wide unit retains the bounding set.
- Installation backup: `/home/obtuse/.local/state/nut-guardian-installer/backup.2LDlYJZl`.
- Runtime directories and service paths follow [Operations](../OPERATIONS.md).
  The running binary matches the independently built x86_64 GNU release.
- Live qualification found healthy OL telemetry, zero effective capabilities,
  a localhost outbound NUT connection, no Guardian listener and advancing
  watchdog timestamps. See [Security](../SECURITY.md) for the actual boundary.
- Over 125 seconds and 26 readings, the daemon used **0.024% of one core** and **4,248 KiB peak RSS** (4,236 KiB median, 9 threads). All three post-upgrade records were healthy. The volatile and durable generations converged at 1.
- NUT server and driver stayed active. The native monitor is masked and
  inactive. Shutdown authorization is absent. Production hooks, live
  notification delivery and beeper management are disabled. The reported
  beeper setting was verified through read-only telemetry.

## Reproducible tools and release artifacts

Rustup 1.85.1, rustfmt, Clippy and the cached dependencies were verified
from `~/.rustup` and `~/.cargo`, using `rust-toolchain.toml`.
The Cargo dependency lock is unchanged apart from the package version.
The temporary Rustup copy was retained. See the [build guide](../ARCHITECTURE.md)
for offline and linker prerequisites.

| Binary | Size in bytes | Tested |
| --- | ---: | --- |
| x86_64 GNU | 2,247,176 | Obtuse, installed and independently rebuilt |
| x86_64 musl | 2,345,384 | Native config smoke |
| ARMv6 hard-float musl | 1,968,848 | ELF v6 EABI hard-float, QEMU ARM1176 config and emergency replay |
| AArch64 musl | 1,886,536 | QEMU Cortex-A53 config smoke |

Binaries and hashes are available locally under
`target/release-artifacts/0.2.0/`. QEMU exercises the userspace instruction
set. Physical Relic operation, exact Relic OS/kernel compatibility and
resource use require later qualification.

## Activation gates

A separate independent re-audit is required before enabling live
protection. Obtain specific owner approval for the harmless systemd broker
preflight in an isolated system deployment, a controlled reboot to verify
boot-start behavior, and subsequent real host shutdown and UPS output
qualification. Treat electrical review, physical power interruption,
battery behavior, audible alarm response, and unattended recovery as
separate hardware gates. No reboot or Relic deployment occurred in
this qualification.
