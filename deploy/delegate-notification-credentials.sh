#!/usr/bin/env bash
# Run as the source-file owner after separate approval. stdout from the
# projection process connects only to a privileged mode-0600 temporary file.
set -euo pipefail
umask 077
usage() { echo "Usage: $0 --pushover-credentials FILE --email-env FILE --recipient-env NAME [--env-prefix PREFIX]" >&2; exit 2; }
push_source='' email_source='' recipient='' prefix=NUT_GUARDIAN
while (($#)); do
    [[ $# -ge 2 ]] || usage
    case "$1" in
        --pushover-credentials) push_source=$2 ;;
        --email-env) email_source=$2 ;;
        --recipient-env) recipient=$2 ;;
        --env-prefix) prefix=$2 ;;
        *) usage ;;
    esac
    shift 2
done
[[ -n $push_source && -n $email_source && -n $recipient ]] || usage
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
keys = ({"NUT_GUARDIAN_PUSHOVER_APP_TOKEN", "NUT_GUARDIAN_PUSHOVER_USER_KEY"} if sys.argv[1] == "pushover" else
        {"NUT_GUARDIAN_SMTP_SERVER", "NUT_GUARDIAN_SMTP_PORT", "NUT_GUARDIAN_EMAIL_USERNAME",
         "NUT_GUARDIAN_EMAIL_PASSWORD", "NUT_GUARDIAN_EMAIL_RECIPIENT"})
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
project pushover --credentials "$push_source" --env-prefix "$prefix"
project email --shell-env "$email_source" --env-prefix "$prefix" --recipient-env "$recipient"
printf '%s\n' 'Scoped provider credentials are installed in root-only runtime storage until reboot.'
