#!/usr/bin/env bash
# NUT Guardian 0.2.0 re-audit, white-box tests. Copies the committed source of the
# repository's HEAD into an isolated directory, injects the re-audit modules as
# child test modules and runs only them. The repository tree is never modified.
set -euo pipefail
unset CDPATH
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$here/../.." && pwd -P)
work=${REAUDIT_WORK:-$(mktemp -d)}
mkdir -p "$work"
export PATH="$HOME/.cargo/bin:$PATH"
rm -rf -- "$work/src" "$work/config"
git -C "$repo" archive HEAD src config Cargo.toml Cargo.lock rust-toolchain.toml | tar -x -C "$work"
mkdir -p "$work/src/reaudit/fixtures"
cp -- "$here"/rust/*.rs "$work/src/reaudit/"
cp -- "$here"/rust/fixtures/* "$work/src/reaudit/fixtures/"
inject() { printf '\n#[cfg(test)]\n#[path = "reaudit/%s"]\nmod reaudit_tests;\n' "$2" >> "$work/src/$1"; }
inject policy.rs policy_reaudit.rs
inject execute.rs execute_reaudit.rs
inject store.rs store_reaudit.rs
echo "re-audited commit: $(git -C "$repo" rev-parse HEAD)"
cd "$work"
CARGO_TARGET_DIR="$work/target" cargo test --locked --offline "${@:-reaudit}" -- --test-threads=1 --nocapture
