#!/usr/bin/env bash
# Run as the fixture operator inside the disposable guest only.
set -euo pipefail
umask 077
name=nut-guardian-qualification-031
test "$(hostname)" = "$name"
grep -Fxq "$name" /etc/guardian-vm-marker
[[ $EUID -ne 0 && $(id -un) == fixture ]]
cd -- "$(dirname -- "$0")/.."
sudo -n true
systemctl --version | head -1
pkcheck --version || true
test -x target/release/nut-guardian
getent passwd nut-guardian || sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin nut-guardian
mkdir -p "$HOME/.config/guardian-fixture"
test ! -e "$HOME/.config/guardian-fixture/pushover.json"
test ! -e "$HOME/.config/guardian-fixture/email.env"
printf '%s\n' '{"pushover":{"token":"fictional","user":"fictional"}}' > "$HOME/.config/guardian-fixture/pushover.json"
cat > "$HOME/.config/guardian-fixture/email.env" <<'ENV'
export NUT_GUARDIAN_SMTP_SERVER="example.invalid"
export NUT_GUARDIAN_SMTP_PORT=587
export NUT_GUARDIAN_EMAIL_USERNAME=fixture
export NUT_GUARDIAN_EMAIL_PASSWORD="fixture pass"
export NUT_GUARDIAN_EMAIL_DEFAULT_RECIPIENT="default@example.invalid"
export GUARDIAN_TEST_ADDRESS="owner@example.invalid"
export FIXTURE_EMAIL_ADDRESS="$GUARDIAN_TEST_ADDRESS"
export UNRELATED_GUARDIAN_FIXTURE="projector-must-exclude-this"
ENV
sudo install -d -m 0755 /usr/local/libexec/nut-guardian /usr/local/lib/python3.12/dist-packages
sudo install -m 0755 target/release/nut-guardian tools/notify.py tools/notify_socket.py /usr/local/libexec/nut-guardian/
printf '%s\n' 'class EmailSender: pass' | sudo tee /usr/local/lib/python3.12/dist-packages/python_email_notify.py >/dev/null
sudo tee /usr/local/libexec/nut-guardian/vm-fake-nut.py >/dev/null <<'PY'
from pathlib import Path
from socket import socket
from threading import Thread
from socketserver import StreamRequestHandler, ThreadingTCPServer

class Handler(StreamRequestHandler):
    def handle(self):
        for line in self.rfile:
            if line != b"LIST VAR testups\n":
                raise RuntimeError("read-only VM fixture received a NUT control request")
            try:
                status = Path("/run/nut-guardian-vm-power").read_text().strip()
            except FileNotFoundError:
                status = "OL"
            assert status in ("OL", "OL OVER", "OL RB", "OB", "OB LB")
            try:
                charge = str(int(Path("/run/nut-guardian-vm-charge").read_text()))
            except FileNotFoundError:
                charge = "90"
            self.wfile.write(f'BEGIN LIST VAR testups\nVAR testups ups.status "{status}"\nVAR testups battery.charge "{charge}"\nEND LIST VAR testups\n'.encode())

def private_service_fixture():
    with socket() as peer:
        peer.bind(("127.0.0.1", 2375))
        peer.listen()
        while True:
            client, _ = peer.accept()
            client.close()

Thread(target=private_service_fixture, daemon=True).start()
ThreadingTCPServer.allow_reuse_address = True
with ThreadingTCPServer(("127.0.0.1", 3493), Handler) as instance:
    instance.serve_forever()
PY
sudo chmod 0644 /usr/local/libexec/nut-guardian/vm-fake-nut.py
sudo tee /etc/systemd/system/nut-guardian-vm-fake-nut.service >/dev/null <<'UNIT'
[Service]
User=fixture
ExecStart=/usr/bin/python3 /usr/local/libexec/nut-guardian/vm-fake-nut.py
NoNewPrivileges=yes
Restart=on-failure

[Install]
WantedBy=multi-user.target
UNIT
sudo tee /usr/local/libexec/nut-guardian/vm-mock-provider.py >/dev/null <<'PY'
import errno
import json
import os
import socket
from pathlib import Path
import sys
import time
channel, loader, credential_file = sys.argv[1:4]
assert channel in ("email", "pushover") and Path(credential_file).is_file()
assert loader == "--credential-bundle"
assert os.getuid() >= 61184 and set(os.getgroups()).issubset({os.getgid()})
assert not os.access("/home/fixture/.config/guardian-fixture/email.env", os.R_OK)
settings = json.loads(Path(credential_file).read_text())
keys = ({"NUT_GUARDIAN_PUSHOVER_APP_TOKEN", "NUT_GUARDIAN_PUSHOVER_USER_KEY"}
        if channel == "pushover" else {"NUT_GUARDIAN_SMTP_SERVER", "NUT_GUARDIAN_SMTP_PORT",
            "NUT_GUARDIAN_EMAIL_USERNAME", "NUT_GUARDIAN_EMAIL_PASSWORD", "NUT_GUARDIAN_EMAIL_RECIPIENT"})
assert set(settings)==keys
try:
    socket.create_connection(("127.0.0.1",2375), timeout=1)
except OSError as exc:
    assert isinstance(exc, TimeoutError) or exc.errno in (errno.EACCES, errno.EPERM), exc
else:
    raise AssertionError("private network access was not blocked")
try:
    Path("/run/nut-guardian-broker/poweroff.sock").stat()
except (FileNotFoundError, PermissionError):
    pass
else:
    raise AssertionError("poweroff broker visible")
message = json.load(sys.stdin)
assert message["version"] == 1 and message["host"] == "fixture" and message["message"]
if Path(f"/run/nut-guardian-vm-{channel}-stall").exists():
    time.sleep(30)
if Path(f"/run/nut-guardian-vm-{channel}-fail").exists():
    sys.exit(1)
PY
sudo chmod 0644 /usr/local/libexec/nut-guardian/vm-mock-provider.py
sudo install -m 0644 deploy/notifier/*.socket deploy/notifier/*@.service /etc/systemd/system/
for channel in email pushover; do
    dir="/etc/systemd/system/nut-guardian-notify-$channel@.service.d"
    sudo install -d "$dir"
    printf '[Service]\nExecStart=\nExecStart=/usr/bin/python3 /usr/local/libexec/nut-guardian/notify_socket.py %s --adapter /usr/local/libexec/nut-guardian/vm-mock-provider.py\n' "$channel" |
        sudo tee "$dir/mock.conf" >/dev/null
done
sudo install -m0644 deploy/broker/nut-guardian-broker-trial* /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now nut-guardian-vm-fake-nut.service nut-guardian-notify-email.socket nut-guardian-notify-pushover.socket
sudo systemctl start nut-guardian-broker-trial.socket nut-guardian-broker-trial-client.service
sudo systemctl show nut-guardian-broker-trial-client.service -p User -p NoNewPrivileges -p Result
sudo journalctl -b -u nut-guardian-broker-trial-client.service --no-pager | grep -F 'Harmless broker authenticated the main process and acknowledged both requests.'
if sudo -u nut-guardian /usr/local/libexec/nut-guardian/nut-guardian broker-trial; then
    echo "Unsafe: broker accepted a process outside the named service" >&2
    exit 1
fi
sudo systemctl stop nut-guardian-broker-trial.socket
sudo rm /etc/systemd/system/nut-guardian-broker-trial.socket /etc/systemd/system/nut-guardian-broker-trial@.service /etc/systemd/system/nut-guardian-broker-trial-client.service
sudo install -m0644 deploy/broker/nut-guardian-broker.socket deploy/broker/nut-guardian-broker@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now nut-guardian-broker.socket
printf '%s\n' "$PWD" > "$HOME/.guardian-qualification-repo"
./deploy/delegate-notification-credentials.sh --pushover-credentials "$HOME/.config/guardian-fixture/pushover.json" \
    --email-env "$HOME/.config/guardian-fixture/email.env" --recipient-env FIXTURE_EMAIL_ADDRESS
sudo loginctl enable-linger fixture
export XDG_RUNTIME_DIR="/run/user/$UID"
for i in $(seq 1 15); do [[ -S $XDG_RUNTIME_DIR/bus ]] && break; sleep 1; done
python3 -c 'import socket; socket.create_connection(("127.0.0.1",2375),timeout=2).close(); print("Private-network fixture accessible outside notifier")'
scratch="$HOME/guardian-test-profiles"
mkdir -p "$scratch"
cp tests/fixtures/policy.toml "$scratch/user.toml"
./deploy/install.sh --user --mode observation --profile "$scratch/user.toml"
render() {
    tools/qualification-profile.py "$1" --adapter "/usr/local/libexec/nut-guardian/notify.py" \
        --pushover "$HOME/.config/guardian-fixture/pushover.json" --email-env "$HOME/.config/guardian-fixture/email.env"
}
render observation > "$scratch/observation.toml"
render armed > "$scratch/system.toml"
printf '%s\n' "User baseline, both mock endpoint sockets and broker ready for migrations."
