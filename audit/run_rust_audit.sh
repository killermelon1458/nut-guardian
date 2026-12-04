#!/usr/bin/env bash
# Builds an isolated copy of the audited source with the audit test modules
# injected as child modules (so they can reach private items), then runs them.
# The repository source tree is never modified.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/.." && pwd -P)
work=${AUDIT_WORK:-$(mktemp -d)}
export CARGO_HOME=${CARGO_HOME:-/tmp/nut-guardian-rust/cargo}
export RUSTUP_HOME=${RUSTUP_HOME:-/tmp/nut-guardian-rust/toolchains}
export PATH="$RUSTUP_HOME/toolchains/1.85.1-x86_64-unknown-linux-gnu/bin:$PATH"
rm -rf -- "$work/src" "$work/config"
cp -r -- "$repo/src" "$repo/config" "$repo/Cargo.toml" "$repo/Cargo.lock" "$work/"
mkdir -p "$work/src/audit"
cp -- "$here"/rust/*.rs "$work/src/audit/"
inject() { printf '\n#[cfg(test)]\n#[path = "audit/%s"]\nmod audit_tests;\n' "$2" >> "$work/src/$1"; }
inject policy.rs policy_audit.rs
inject execute.rs execute_audit.rs
inject nut.rs nut_audit.rs
inject runtime.rs runtime_audit.rs
echo "audited commit: $(git -C "$repo" rev-parse HEAD) (worktree clean: $(git -C "$repo" status --porcelain -- src config Cargo.toml Cargo.lock | wc -l | sed 's/^0$/yes/'))"
cd "$work"
CARGO_TARGET_DIR="$work/target" cargo test --locked --offline "${@:-audit}" -- --test-threads=1 --nocapture
