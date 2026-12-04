#!/usr/bin/env bash
# NUT Guardian 0.3.1 acceptance review, white-box tests. Exports committed HEAD into a
# scratch directory, injects the modules below as child test modules, runs only them.
set -euo pipefail
unset CDPATH
here=$(builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && builtin pwd -P)
repo=$(builtin cd -- "$here/../.." && builtin pwd -P)
work=${ACCEPT_WORK:-$(mktemp -d)}
mkdir -p "$work"
export PATH="$HOME/.cargo/bin:$PATH"
rm -rf -- "$work/src" "$work/config"
git -C "$repo" archive HEAD src config Cargo.toml Cargo.lock rust-toolchain.toml | tar -x -C "$work"
mkdir -p "$work/src/accept031"
cp -- "$here"/rust/*.rs "$work/src/accept031/"
inject() { printf '\n#[cfg(test)]\n#[path = "accept031/%s"]\nmod accept031_tests;\n' "$2" >> "$work/src/$1"; }
inject policy.rs policy_accept031.rs
echo "verified commit: $(git -C "$repo" rev-parse HEAD)"
cd "$work"
CARGO_TARGET_DIR="$work/target" cargo test --locked --offline "${@:-a031_}" -- --test-threads=1 --nocapture
