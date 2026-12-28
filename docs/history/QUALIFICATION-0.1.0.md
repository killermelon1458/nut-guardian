# Obtuse qualification, 2026-12-04 CST

Implementation commit `ddbb77d` on local branch `master`. The release
was built with Rust 1.85.1 from the committed Cargo.lock and deployed using
`deploy/install.sh --user --profile config/obtuse.toml`. The systemd user
manager runs with linger enabled. The system-wide installer path is available
for a separately requested deployment and requires the owner's sudo password.
No owner command is needed for the installed dry-run user service.

## Live evidence

- The service is enabled and active as `obtuse`, UID/GID 1000, with zero
  effective capabilities and `NoNewPrivs=1`. One established local connection
  terminates at `127.0.0.1:3493`. Guardian opens no listener.
- Repeat installation verified the existing configuration checksum.
  Restart moved from PID 1479041 to 1479404, retained the state checksum and
  returned healthy online telemetry in dry-run mode. The profile and durable
  state are mode 0600. The installed executable is mode 0755, with unprivileged
  ownership suitable for the user-manager deployment.
- `nut-server` and `nut-driver@apc550` remained active with their earlier
  2026-12-03 22:46:17 CST start timestamp. `nut-monitor` remained masked and
  inactive. Capability discovery reported enable, disable and mute. Live
  beeper status was enabled. Guardian issued no hardware write.
- Journal, chronological text audit, JSONL audit and JSONL telemetry were
  observed. The three final telemetry records were 60.002 and 60.003 seconds
  apart, all healthy. The state file's modification timestamp remained at
  restart throughout the quiet sample. Size-triggered rotation and retention were exercised using isolated
  files. The production profile rotates by size or UTC day and delegates
  deletion. The existing Retention Engine successfully parsed the example
  job and selected a fixture archive while excluding the active log and an
  unrelated file. The canonical job table was left as found.
- Resource measurement over 125 seconds, 26 observations, 7 threads:
  **0.016% of one core, 4,036 KiB median RSS and 4,052 KiB peak RSS**. Runtime status snapshots use the systemd runtime directory.
  Long-term resource behavior and physical Raspberry Pi performance are
  outside this sample.

## Automated coverage

- 25 Rust tests passed. They cover protocol deadlines, missing and stale
  data, contradictory flags, disconnect/reconnect, rule gates, hysteresis,
  online and battery communication loss, same-boot restart timing and wall
  adjustments, protection arbitration, emergency bypass, hook timeouts,
  workload ownership, recovery attempts/lockout, notification failures,
  beeper capabilities/authorization/retry/reconciliation, full disk and
  corrupt state, rotation/retention and dry-run execution.
- Four Python integration tests passed. They cover mock providers, the
  installer and configuration preservation with automatic rollback, isolated
  daemon rotation, and a persistent NUT read-only simulation with restart and
  dry-run commitment/restoration.
- Clippy with warnings denied, rustfmt check, and installer shell syntax checks
  passed. Simulated decisions used separate state/logs and no live protection
  or instant-command credentials.

## Release binaries

| Build | Bytes | Verification |
| --- | ---: | --- |
| x86_64 GNU | 2,062,856 | Installed on Obtuse |
| x86_64 musl | 2,158,536 | Native configuration smoke test |
| ARMv6 hard-float musl | 1,790,528 | EABI hard-float and v6 attributes, QEMU ARM1176 configuration and emergency replay |
| AArch64 musl | 1,723,656 | QEMU Cortex-A53 configuration smoke test |

```text
b91619cc6ebaaf4b99b29172c5e3975a58e0d5c10072674f88a78f321f4b64c3  target/release/nut-guardian
d2f34ef6800b4258b1d7aa8a32d5d71cf4f7c776c70277c099358003227f1554  target/x86_64-unknown-linux-musl/release/nut-guardian
7a33390b4e9220b8b73e12e9192c8503024185a3ecdfa6c2aa5fa13312b6a85c  target/arm-unknown-linux-musleabihf/release/nut-guardian
268d6e15110e2d7599566ccf1ca337ff95a650e1488e83a1c55a715b7d65b7f6  target/aarch64-unknown-linux-musl/release/nut-guardian
```

## Deferred qualification

The installed profile has no production hooks, native NUT shutdown, real
host poweroff, beeper command, UPS output action or external notification
delivery enabled. PythonEmailNotify imported successfully on Obtuse.
Provider delivery tests used mocks. Test live delivery only by an explicit
notification test after configuring the desired channels. The system-unit
administrator path remains uninstalled. Native NUT integration is a scaffold
that needs a dedicated laboratory qualification before use.

No trusted read-only SSH route to Relic was available. The exact OS, kernel,
systemd compatibility and UPS capabilities there remain unknown. The static
ARMv6 build is available for a subsequent authorized physical test.
The minimal profile disables routine telemetry files and journal output and
keeps warning events and durable state. See [architecture](../ARCHITECTURE.md)
and [beeper qualification](../BEEPER.md).

The load issue is documented in the independent
[load investigation](https://github.com/killermelon1458/nut-guardian/blob/923e2b6162f421ec6f11b8d88e5401682b5734b5/docs/LOAD-INVESTIGATION.md). The known grounding fault and
unexplained alarm require qualified electrical review and owner approval
before active testing.
