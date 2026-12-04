#!/usr/bin/env bash
set -euo pipefail
case "${1:---user}" in
    --user)
        systemctl --user disable --now nut-guardian.service
        rm -f -- "$HOME/.config/systemd/user/nut-guardian.service" "$HOME/.local/libexec/nut-guardian/nut-guardian"
        systemctl --user daemon-reload
        ;;
    --system)
        [[ $EUID -ne 0 ]] || { echo "Run as the operator, not root" >&2; exit 1; }
        sudo systemctl disable --now nut-guardian.service
        sudo rm -f -- /etc/systemd/system/nut-guardian.service /usr/local/libexec/nut-guardian/nut-guardian
        sudo systemctl daemon-reload
        ;;
    *) echo "Usage: $0 [--user|--system]" >&2; exit 2 ;;
esac
echo "Configuration, credentials, persistent state, and logs retained."
