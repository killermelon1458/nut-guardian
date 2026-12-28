#!/usr/bin/env bash
# Render the user-service broker units for one operator account. Writes only to
# OUTPUT_DIR. Review the result, then install it as root (docs/USER-SHUTDOWN.md).
set -euo pipefail
repo=$(builtin cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." >/dev/null && builtin pwd -P)
[[ $# == 2 ]] || { echo "Usage: $0 OPERATOR OUTPUT_DIR" >&2; exit 2; }
operator=$1 output=$2
[[ $operator =~ ^[a-z_][a-z0-9_-]{0,31}$ && $operator != nut-guardian ]] ||
    { echo "Unsupported operator account name" >&2; exit 2; }
uid=$(id -u -- "$operator") || { echo "Operator account does not exist" >&2; exit 1; }
((uid != 0)) || { echo "The operator account must be unprivileged" >&2; exit 1; }
group=$(id -gn -- "$operator")
[[ $group =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || { echo "Unsupported operator group name" >&2; exit 1; }
mkdir -p -- "$output"
for unit in nut-guardian-broker-user{,-trial}{.socket,@.service}; do
    sed -e "s/@OPERATOR_GROUP@/$group/" -e "s/@OPERATOR@/$operator/" \
        "$repo/deploy/broker/$unit" > "$output/$unit"
done
echo "Rendered user broker units for $operator in $output"
