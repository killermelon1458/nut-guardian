#!/usr/bin/env bash
# Builds the unmodified audited source in an isolated directory and runs the
# black-box daemon scenarios against a fake NUT server on loopback.
# Never touches the installed service, its config, state, logs or the real NUT server.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/.." && pwd -P)
work=${AUDIT_WORK:-$(mktemp -d)}/blackbox-build
export CARGO_HOME=${CARGO_HOME:-/tmp/nut-guardian-rust/cargo}
export RUSTUP_HOME=${RUSTUP_HOME:-/tmp/nut-guardian-rust/toolchains}
export PATH="$RUSTUP_HOME/toolchains/1.85.1-x86_64-unknown-linux-gnu/bin:$PATH"
rm -rf -- "$work"; mkdir -p "$work"
cp -r -- "$repo/src" "$repo/config" "$repo/Cargo.toml" "$repo/Cargo.lock" "$work/"
(cd "$work" && CARGO_TARGET_DIR="$work/target" cargo build --release --locked --offline 2>&1 | tail -1)
sha256sum "$work/target/release/nut-guardian" ~/.local/libexec/nut-guardian/nut-guardian 2>/dev/null || true
cc -shared -fPIC -O2 -o "$work/slow_fsync.so" "$here/shims/slow_fsync.c" -ldl
python3 -I "$here/blackbox/harness.py" --binary "$work/target/release/nut-guardian" \
    --shim "$work/slow_fsync.so" --profile "$repo/config/obtuse.toml" \
    --results "$here/results/blackbox" "$@"
