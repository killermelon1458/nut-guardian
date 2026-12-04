#!/usr/bin/env bash
# NUT Guardian 0.3.0 targeted verification, white-box tests. Exports committed HEAD into a
# scratch directory, injects the modules below as child test modules, runs only them.
set -euo pipefail
unset CDPATH
here=$(builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && builtin pwd -P)
repo=$(builtin cd -- "$here/../.." && builtin pwd -P)
work=${REAUDIT_WORK:-$(mktemp -d)}
mkdir -p "$work"
export PATH="$HOME/.cargo/bin:$PATH"
rm -rf -- "$work/src" "$work/config"
git -C "$repo" archive HEAD src config Cargo.toml Cargo.lock rust-toolchain.toml | tar -x -C "$work"
mkdir -p "$work/src/reaudit030"
cp -- "$here"/rust/*.rs "$work/src/reaudit030/"
inject() { printf '\n#[cfg(test)]\n#[path = "reaudit030/%s"]\nmod reaudit030_tests;\n' "$2" >> "$work/src/$1"; }
inject policy.rs policy_reaudit030.rs
[[ -f $here/rust/execute_reaudit030.rs ]] && inject execute.rs execute_reaudit030.rs
echo "verified commit: $(git -C "$repo" rev-parse HEAD)"
cd "$work"
CARGO_TARGET_DIR="$work/target" cargo test --locked --offline "${@:-r030_}" -- --test-threads=1 --nocapture
