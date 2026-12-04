#!/usr/bin/env bash
# NUT Guardian 0.2.0 re-audit, black-box daemon scenarios. Builds the committed HEAD
# source in an isolated directory (locked, offline), compares it with the installed
# binary, compiles the storage fault shim and runs the scenarios against a loopback
# fake NUT server. Never touches the installed service, its files or the real NUT server.
set -euo pipefail
unset CDPATH
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/../.." && pwd -P)
work=${REAUDIT_WORK:-$(mktemp -d)}/blackbox-build
results=${REAUDIT_RESULTS:-$here/results/blackbox}
export PATH="$HOME/.cargo/bin:$PATH"
rm -rf -- "$work"; mkdir -p "$work"
git -C "$repo" archive HEAD src config Cargo.toml Cargo.lock rust-toolchain.toml | tar -x -C "$work"
(cd "$work" && CARGO_TARGET_DIR="$work/target" cargo build --release --locked --offline 2>&1 | tail -1)
sha256sum "$work/target/release/nut-guardian" "$HOME/.local/libexec/nut-guardian/nut-guardian" 2>/dev/null || true
cc -shared -fPIC -O2 -o "$work/fault_fsync.so" "$here/shims/fault_fsync.c" -ldl
python3 -I "$here/blackbox/reaudit_harness.py" --binary "$work/target/release/nut-guardian" \
    --fault-shim "$work/fault_fsync.so" --profile "$repo/config/obtuse.toml" --results "$results" "$@"
