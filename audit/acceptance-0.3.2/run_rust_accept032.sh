#!/usr/bin/env bash
# NUT Guardian 0.3.2 acceptance review, white-box tests. Exports committed HEAD into a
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
mkdir -p "$work/src/accept032"
cp -- "$here"/rust/*.rs "$work/src/accept032/"
inject() { printf '\n#[cfg(test)]\n#[path = "accept032/%s"]\nmod accept032_tests;\n' "$2" >> "$work/src/$1"; }
inject policy.rs policy_accept032.rs
echo "verified commit: $(git -C "$repo" rev-parse HEAD)"
cd "$work"
CARGO_TARGET_DIR="$work/target" cargo test --locked --offline "${@:-a032_}" -- --test-threads=1 --nocapture
