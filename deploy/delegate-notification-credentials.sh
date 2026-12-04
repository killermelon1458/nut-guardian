#!/usr/bin/env bash
# Run as the source-file owner after separate approval. stdout from the
# projection process connects only to a privileged mode-0600 temporary file.
set -euo pipefail
umask 077
[[ $EUID != 0 ]]
adapter=/usr/local/libexec/nut-guardian/notify.py
[[ $(stat -c '%u' "$adapter") == 0 && ! -L $adapter ]]
if ! sudo -n true; then sudo -v; fi
sudo install -d -o root -g root -m0700 /run/nut-guardian-delegation
project() {
    local channel=$1
    shift
    # Failure cannot overwrite a previously qualified projection.
    if ! /usr/bin/python3 "$adapter" "$channel" "$@" --project-credentials |
        sudo /bin/bash -c '
            set -euo pipefail
            umask 077
            path="/run/nut-guardian-delegation/$1.json"
            stage=$(mktemp "${path}.XXXXXXXX")
            trap '\''rm -f -- "$stage"'\'' EXIT
            /usr/bin/python3 -c '\''
import json, sys
d = json.loads(sys.stdin.buffer.read(16385))
keys = ({"NOTIFY_PUSHOVER_APP_TOKEN", "NOTIFY_PUSHOVER_MALACHI_USER_KEY"} if sys.argv[1] == "pushover" else
        {"OBTUSE_SMTP_SERVER", "OBTUSE_SMTP_PORT", "OBTUSE_EMAIL_USERNAME",
         "OBTUSE_EMAIL_PASSWORD", "NOTIFY_GUARDIAN_EMAIL_ADDRESS"})
if not isinstance(d, dict) or set(d) != keys or any(not isinstance(x, str) or not x for x in d.values()):
    raise SystemExit("credential projection rejected")
json.dump(d, sys.stdout)
'\'' "$1" > "$stage"
            mv -T "$stage" "$path"
        ' projection "$channel"; then
        echo "$channel credential provisioning failed" >&2
        exit 1
    fi
}
project pushover --credentials "$HOME/.config/agent-notify/config.json"
project email --shell-env "$HOME/.config/obtuse/env" --recipient-env NOTIFY_GUARDIAN_EMAIL_ADDRESS
printf '%s\n' 'Scoped provider credentials are installed in root-only runtime storage until reboot.'
