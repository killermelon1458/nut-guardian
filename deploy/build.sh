#!/usr/bin/env bash
set -euo pipefail
builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." >/dev/null
target=${1:-}
cargo_cmd=$(command -v cargo || true)
if [[ -z $cargo_cmd && -x "$HOME/.cargo/bin/cargo" ]]; then cargo_cmd="$HOME/.cargo/bin/cargo"; fi
[[ -n $cargo_cmd ]] || { echo "Install the Rustup toolchain specified in rust-toolchain.toml" >&2; exit 1; }
if [[ -n $target ]]; then
    case "$target" in
        x86_64-unknown-linux-gnu|x86_64-unknown-linux-musl|aarch64-unknown-linux-gnu|aarch64-unknown-linux-musl|arm-unknown-linux-gnueabihf|arm-unknown-linux-musleabihf) ;;
        *) echo "Unsupported target: $target" >&2; exit 2 ;;
    esac
    "$cargo_cmd" build --release --locked --target "$target"
    sha256sum "target/$target/release/nut-guardian"
else
    "$cargo_cmd" build --release --locked
    sha256sum target/release/nut-guardian
fi
