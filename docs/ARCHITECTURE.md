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
Nix exposes safe Unix clock, process and file operations. The application uses no async runtime or database. Narrow libc calls
read Unix peer credentials, open a bounded nonblocking broker socket and
set kernel process protections. The surrounding Rust owns descriptors and
checks syscall results. The
Cargo.lock file captures transitive versions. Rust 1.85.1 is the tested minimum.
Worker and writer queues have fixed capacities. Dropped work generates audit
records where the logging queue has space. The worker timers and shutdown
dispatch are independent of alert-provider performance.

State writes use one worker and generation-ordered snapshots. The worker
writes and syncs two independently replaceable mode-0600 files in the state
directory. A one-slot mailbox keeps the latest snapshot while disk is slow
and prevents an older generation from overwriting a newer one. Two same-boot checkpoints use atomic replacement in the systemd runtime
tmpfs. Either can survive process restart and loss of the other. Loss of
both with same-boot durable state is an explicit degradation. The runtime
preserves recoverable battery evidence and deadline, invalidates stale
online evidence, and quarantines recovery until administrative review. It avoids synchronous durable
storage. Status, audit, and the broker lifecycle expose actual dispatch,
decision and worker-start timestamps individually. Continued observation
and protection are possible when the durable writer is failed or blocked.
The lock and runtime paths are expected to be reliable local filesystems.
The installed service uses tmpfs for its runtime path.

An initialization marker distinguishes a fresh state directory from
known loss, when evidence exists. Startup selects the newest valid disk
or current-boot runtime generation. Invalid, missing, inaccessible or
incompatible state is reported. If all recoverable state is lost after
establishment, the daemon quarantines recovery. Admin acknowledgment
releases the quarantine after review. A deleted directory and missing
runtime copy can be indistinguishable from a first install. Neither the
last power state, a lockout nor an outage deadline can be reconstructed
from lost data while the UPS is unavailable. No filesystem redundancy
guarantees recovery if both copies are lost together. Recovery effects
require acknowledgment of their reserved attempt generation from the
durable writer. A held attempt is revalidated against current conditions.

Linux boot time governs protection and wall time labels audit. A same-boot
restart preserves rule duration starts, current outage history, and pending
deadlines. Fresh samples are required for sample-count gates. On host reboot
historical power, outage, and commitment are diagnostics only. The new boot
establishes fresh protective authorization, and lockout budgets are
conservatively re-anchored. The service sends readiness and loop-progress
watchdog checks to systemd, with bounded acquisition. A stuck kernel,
blocked runtime filesystem, or a process stopped by the scheduler is
outside a userspace hard realtime guarantee.

## Build targets

```sh
# Rustup reads rust-toolchain.toml and installs the pinned components.
export PATH="$HOME/.cargo/bin:$PATH"
rustup show active-toolchain
cargo fetch --locked
cargo build --release --locked --offline
./deploy/build.sh
host=$(rustc -vV | sed -n 's/^host: //p')
rust_lld="$(rustc --print sysroot)/lib/rustlib/$host/bin/rust-lld"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="$rust_lld"
export CARGO_TARGET_ARM_UNKNOWN_LINUX_MUSLEABIHF_LINKER="$rust_lld"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$rust_lld"
cargo build --locked --offline --release --target x86_64-unknown-linux-musl
cargo build --locked --offline --release --target arm-unknown-linux-musleabihf
cargo build --locked --offline --release --target aarch64-unknown-linux-musl
readelf -h -A target/arm-unknown-linux-musleabihf/release/nut-guardian
```

Obtuse uses permanent user-local `~/.rustup` and `~/.cargo`. An offline
build needs the pinned compiler, target standard libraries, cached registry
entries and crate sources, and the C/linker tools on the build machine.
Cargo.lock retains the dependency versions. A fresh host without the
Rustup and Cargo caches needs network access or separately supplied artifacts.
No Python is required for the executable.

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
