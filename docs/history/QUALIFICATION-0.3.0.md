# Obtuse 0.3.0 operational readiness verification

The repository installer activated 0.3.0 at 2026-12-04 10:39:44 CST in the
existing lingering user manager. It preserved the operator TOML byte for
byte and only restarted Guardian. The service acquired healthy `OL`
telemetry from apc550@127.0.0.1, reported
`Monitoring active; host protection not armed` and refreshed its
20-second watchdog timestamp. Runtime and durable generation converged.
No Guardian network listener was observed. The unprivileged process had
zero effective capability bits and NoNewPrivileges enabled. Over 125
seconds and 26 samples, Guardian averaged **0.016% of one core** with
**4,504 KiB peak RSS** (4,494 KiB median). Ten threads were present. These
are Obtuse measurements. Relic measurements are pending.

| Item | Observed deployment |
| --- | --- |
| Installer | `./deploy/install.sh --user --profile config/obtuse.toml` |
| Executable | `~/.local/libexec/nut-guardian/nut-guardian`, SHA-256 `9d6b5bf44f4ea1483fb17ca8199585db0fad5cd192b3af1473d81126ea967ee0` |
| Operator config | `~/.config/nut-guardian/guardian.toml`, SHA-256 `db2abe8f7dbe803fb555aab9b0084e8d57207816148399b5ff12c29aea92f0e9` |
| Backup | `~/.local/state/nut-guardian-installer/backup.2K3lnQKp`, verified old executable `efb08a205f63d704a997216c9c70aad0b787f74a5e827350e94c8ef3771bde40` and separate state/config snapshots |
| Durable state | `~/.local/state/nut-guardian/`, including both mode-0600 state files and marker |
| Runtime | `/run/user/1000/nut-guardian/`, tmpfs, mode-0600 checkpoint and mirror |
| History | `~/logs/nut_guardian/` and user journal, same rotation and retention settings |
| Capabilities | Telemetry and historical logging live. Host shutdown requested/effective simulated. Generic and hook paths simulated with no production hooks configured. UPS output, beeper and outbound channels disabled. |
| Other services | NUT driver and server retain original start times. `nut-monitor.service` masked/inactive. Real broker absent. |

The existing config required no manual migration. An isolated run used the
exact saved 0.2.0 binary, new release, then the old binary again against the
same fake UPS and durable state directory. All read the same outage start
in generations 1, 2 and 3. The installer regression separately injects
a startup failure and verifies rollback plus operator-file preservation.
The legacy `observation.toml` may remain on disk for old-version rollback.
0.3.0 never substitutes it for the operator profile.

## Software verification

Formatting, Clippy with warnings denied, locked offline release and
41 Rust plus 13 integration tests passed. Integration ran real systemd user
transients with isolated synthetic hooks. A hung contained preparation hook
was stopped at simulated emergency commitment. A detached double-forked,
TERM-ignoring descendant was killed by systemd and left uncertain
ownership. Other fixtures exercise host-prerequisite failure without losing
alerts, explicit capability independence, priority isolation under queue
pressure, state loss and fake external FSD. No hardware effect or outbound
delivery was performed in these tests.

Both preserved independent harness generations were executed against the
release source using `tools/run-audits.sh`. Output and black-box summaries
are under `docs/evidence/0.3.0-*`. See the finding and
[40-guarantee matrix](AUDIT-REMEDIATION-0.3.0.md). Results require per-case
interpretation:

- Original Rust, 27 pass and four unchanged characterization failures.
  The failures expected notification backoff to stall exec, historical
  outage to recommit after reboot, exec to bypass telemetry trust, and
  `uncertain_start` to have only three source references. Current
  behavioral replacements exercise separate execution, fresh-boot
  authority, advisory trust and recovery quarantine.
- Original black box, one historical fixture reports false. Its implicit
  host-mode preparation hook cannot run under the new explicit live
  containment requirement. The corresponding project replacement launches
  a synthetic contained hook while shutdown is simulated, confirms prompt
  emergency dispatch and verifies unit cancellation.
- Re-audit Rust, 30 pass and five failures. Three characterization
  assertions describe former flapping, queue size and final-for-boot
  retry behavior. The hard-coded unprivileged `pkcheck --detail` fixture
  still fails on Polkit 124 while the new implementation uses a kernel
  peer boundary. The remaining rejection guarantee asserts one series
  even after it injects low battery at ten minutes. The bounded-series
  replacement establishes a second, separately triggered series with
  the original protective deadline. The unchanged acceptance and
  duplicate-receipt guarantee passes. The original artificial reload from
  a deliberately pre-dispatch state still reproduces lost accounting
  when no newer checkpoint exists. The daemon now checkpoints before the
  handoff. The direct process-group descendant characterization still uses
  the portable test fixture. The production transient-unit substitute
  is covered by the separate cgroup test.
- Re-audit daemon, preserved plain checkpoint deletion now uses its
  mirror. The historical total-loss characterization removes one runtime
  copy and therefore no longer models total loss. The project fixture
  removes both plus durable state and checks explicit quarantine.
  The re-audit also injects EIO, permanently blocked writes until release
  and actual restart. Final measured action arrival was 30.029 s for the
  EIO and primary-deletion cases and 31.004 s while durable writes were
  blocked. With the original 8-second sync delay the action arrived at
  30.003 s. A simulated whole-process hang still delays action until
  service restart, by 18.004 s in the preserved fixture. This is distinct from an independent disk stall.

## Build and platform verification

Rust 1.85.1 from the permanent user Rustup location built with the locked
offline cache. No references or active processes using the obsolete
temporary project toolchain were found outside historical evidence. The
temporary toolchain was removed. GNU is the deployed native artifact.

| Build | Bytes | Smoke |
| --- | ---: | --- |
| x86_64 GNU | 2,435,592 | Live dry-run Obtuse daemon |
| x86_64 musl | 2,535,016 | Native profile validation, second clean locked build byte identical |
| AArch64 musl | 2,038,024 | QEMU Cortex-A53 profile validation |
| ARMv6 musl hard-float | 2,129,528 | QEMU ARM1176 validation and OB LB replay, ELF v6 and VFPv2 |

Relic still needs kernel/userspace inspection and physical timing,
compatibility and storage measurements. No installation was performed.

## Outstanding activation gates

The owner can approve one-shot Pushover and PythonEmailNotify tests
independently. Confirm actual receipt for each. To qualify the proposed
broker, next run the separate harmless system-service trial on a disposable
VM with the target kernel and systemd. Only after that, test broker-to-PID-1
poweroff separately on a VM using a fake UPS. Physical host reboot, live
production hooks, alarm control and physical ARMv6 require their own
approved trials. NUT-managed output interruption and unattended restoration
still need a native controller design plus an approved electrical test plan.
See [exact owner procedures](https://github.com/killermelon1458/nut-guardian/blob/923e2b6162f421ec6f11b8d88e5401682b5734b5/docs/OWNER-QUALIFICATION.md).

| Readiness gate | Assessment | Prerequisite |
| --- | --- | --- |
| Continued dry-run monitoring | PASS | Current installed profile and NUT communication. |
| Pushover | CONDITIONAL PASS | Owner-authorized one-shot device receipt before live configuration. |
| PythonEmailNotify | CONDITIONAL PASS | Verify optional module, credentials, SMTP and inbox receipt. |
| Audible alarms | NOT VERIFIED | Scoped NUT grants, approved conditions and hardware-observed behavior. |
| Harmless broker | CONDITIONAL PASS | Root-reviewed artifacts, actual hardened system client and expected denial from same-UID non-service process. |
| Production hooks | CONDITIONAL PASS | Review trusted scripts, external ownership, target systemd cgroup support and compatibility. |
| Automatic host shutdown | NOT VERIFIED | Harmless broker qualification and separate observed VM poweroff before host approval. |
| NUT-managed UPS output | NOT VERIFIED | Supported native controller path and hardware qualification. |
| Automatic power restoration | NOT VERIFIED | Fixed outlet/driver behavior, utility cycle, BIOS settings and independent observation. |
| Controlled host reboot | NOT VERIFIED | Approved outage window and console access. Boot enablement and linger verified. |
| Physical Relic ARMv6 | NOT VERIFIED | Confirm kernel and systemd, test on device and measure resource use. |
