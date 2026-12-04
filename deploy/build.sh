#!/usr/bin/env bash
set -euo pipefail
builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." >/dev/null
target=${1:-}
if [[ -n $target ]]; then
    case "$target" in
        x86_64-unknown-linux-gnu|x86_64-unknown-linux-musl|aarch64-unknown-linux-gnu|aarch64-unknown-linux-musl|arm-unknown-linux-gnueabihf|arm-unknown-linux-musleabihf) ;;
        *) echo "Unsupported target: $target" >&2; exit 2 ;;
    esac
    cargo build --release --locked --target "$target"
    sha256sum "target/$target/release/nut-guardian"
else
    cargo build --release --locked
    sha256sum target/release/nut-guardian
fi
