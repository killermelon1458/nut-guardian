#!/bin/sh
# Non-modifying example. Read one structured context from stdin, then report a no-op.
set -eu
case "${1:-}" in
    mitigate|prepare|recover)
        /usr/bin/cat >/dev/null
        printf '%s\n' '{"version":1,"outcome":"noop"}'
        ;;
    *) exit 2 ;;
esac
