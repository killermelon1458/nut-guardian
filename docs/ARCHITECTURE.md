# Architecture and cross compilation

```mermaid
flowchart LR
    upsd[NUT upsd] --> client[Persistent bounded TCP client]
    client --> engine[Rule evaluation and durable state]
    engine --> shutdown[Dedicated shutdown dispatch]
    engine --> logs[Bounded audit and telemetry writer]
    engine --> workers[Bounded notification and hook workers]
    engine --> alarm[Separate scoped NUT command worker]
    state[(Atomic JSON state)] <--> engine
    status[(Runtime JSON snapshot)] <-- engine
```

The single-UPS runtime composes the transport, pure rule engine and effects.
The engine accepts a sample and a clock and returns decisions. The replay
command only invokes the engine. The main loop never spawns a telemetry
subprocess. Network exchange line size, response size, retries and deadline
are bounded. Endpoint parsing uses an IP socket address to avoid unbounded
DNS lookup in acquisition. Remote telemetry is cleartext NUT. Use a trusted
network or independently managed tunnel. Audible commands require localhost.

Serde, serde_json and TOML provide checked structured parsing and encoding.
Nix exposes safe Unix clock, process and file operations. The application
contains no unsafe blocks, uses no async runtime, and uses no database. The
Cargo.lock file captures transitive versions. Rust 1.85.1 is the tested minimum.
Worker and writer queues have fixed capacities. Dropped work generates audit
records where the logging queue has space. The worker timers and shutdown
dispatch are independent of alert-provider performance.

State writes use a mode-0600 temporary file and atomic rename, with data and
parent directory synchronization for durable changes. Runtime snapshots use
atomic replacement under systemd's runtime directory. Persistent JSON includes
power history, outage and shutdown deadlines, rule runs and latches,
shutdown commitment, workload ownership, attempts, lockouts and alarm state.
Only meaningful state changes write durable state. Linux boot time is used for
control, and wall time for timestamps. A same-boot service restart retains
deadlines and resets sample streaks. Across a host reboot, unresolved outage
deadlines are conservatively treated as due and recovery counters are
re-anchored. A corrupt state file creates an uncertain startup and supplies
no recovery ownership. Missing state provides no evidence of an earlier
outage. If a persistent write fails, the daemon continues observing and
protecting and inhibits new recovery execution until persistence is healthy.
An unavoidable ambiguity exists when a crash or filesystem failure occurs at
the boundary between recording commitment and submitting the OS command.
Use the audit to inspect such an incident. Syscalls blocked indefinitely by
the kernel or a stalled storage device are outside the qualified timing model.

## Build targets

```sh
rustup toolchain install 1.85.1 --profile minimal
rustup target add --toolchain 1.85.1 arm-unknown-linux-musleabihf aarch64-unknown-linux-musl
export RUSTUP_TOOLCHAIN=1.85.1
./deploy/build.sh
host=$(rustc -vV | sed -n 's/^host: //p')
rust_lld="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
export CARGO_TARGET_ARM_UNKNOWN_LINUX_MUSLEABIHF_LINKER="$rust_lld"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$rust_lld"
./deploy/build.sh arm-unknown-linux-musleabihf
./deploy/build.sh aarch64-unknown-linux-musl
readelf -h -A target/arm-unknown-linux-musleabihf/release/nut-guardian
```

Choose the native GNU build for Obtuse. Static musl artifacts avoid target
glibc version constraints. The `arm` hard-float target uses ARMv6 and is the
candidate for original Pi 1 and original Pi Zero. An ARMv7 target would be
incompatible. For a GNU ARM build, select an ARMv6-compatible hard-float
sysroot and linker and verify linked libc as well as the Rust target. Generic
Debian armhf libraries commonly require ARMv7. AArch64 Linux can use the
static musl release or a suitable GNU toolchain. Object inspection and
successful cross-compilation are build evidence. Kernel compatibility,
systemd and physical timing require tests on the eventual host.
[Rust ARM platform support](https://doc.rust-lang.org/rustc/platform-support/arm-linux.html)

Future dashboard integration can consume `status --json` under the monitoring
account or through a separately authorized exporter. The snapshot includes
boot identity, timestamp and age fields that can support external liveness
checks. The service itself listens on no network port.
