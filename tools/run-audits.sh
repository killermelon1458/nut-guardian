#!/usr/bin/env bash
# Run immutable historical harnesses in a disposable clone. Outputs stay local
# and the originals' stdout, source and fixtures are preserved.
set -euo pipefail
unset CDPATH
unset -f cd 2>/dev/null || true
root=$(builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." >/dev/null && builtin pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/nut-guardian-audits.XXXXXXXX")
git clone --quiet --local --no-hardlinks -- "$root" "$work/repo"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export PATH="$CARGO_HOME/bin:$PATH"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
printf 'Audit scratch checkout: %s\n' "$work"
run() {
    local name=$1
    shift
    local result=0
    env -u CDPATH -u BASH_ENV "$@" > "$work/$name.log" 2>&1 || result=$?
    printf '%s\n' "$result" > "$work/$name.exit"
}
mkdir -p "$work"/{original-rust,original-daemon,reaudit-rust,reaudit-daemon}
run original-rust env AUDIT_WORK="$work/original-rust" "$work/repo/audit/run_rust_audit.sh" &
first=$!
run original-daemon env AUDIT_WORK="$work/original-daemon" "$work/repo/audit/run_blackbox_audit.sh" &
second=$!
run reaudit-rust env REAUDIT_WORK="$work/reaudit-rust" "$work/repo/audit/reaudit-0.2.0/run_rust_reaudit.sh" &
third=$!
run reaudit-daemon env REAUDIT_WORK="$work/reaudit-daemon" REAUDIT_RESULTS="$work/results-reaudit" "$work/repo/audit/reaudit-0.2.0/run_blackbox_reaudit.sh" &
fourth=$!
run reaudit-030-rust env REAUDIT_WORK="$work/reaudit-030-rust" "$work/repo/audit/reaudit-0.3.0/run_rust_reaudit030.sh" &
fifth=$!
if [[ -x $work/repo/audit/acceptance-0.3.1/run_rust_accept031.sh ]]; then
    run accept-031-rust env ACCEPT_WORK="$work/accept-031-rust" "$work/repo/audit/acceptance-0.3.1/run_rust_accept031.sh" &
    sixth=$!
fi
wait "$first" "$second" "$third" "$fourth" "$fifth" ${sixth:+"$sixth"}
for name in original-rust original-daemon reaudit-rust reaudit-daemon reaudit-030-rust accept-031-rust; do
    [[ -f $work/$name.exit ]] || continue
    printf '%s exit %s (%s/%s.log)\n' "$name" "$(<"$work/$name.exit")" "$work" "$name"
done
