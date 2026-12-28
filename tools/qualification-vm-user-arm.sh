#!/usr/bin/env bash
# Guest-only fixture. Use synthetic credentials and a fake read-only NUT server.
set -euo pipefail
umask 077
name=nut-guardian-qualification-031
test "$(hostname)" = "$name"
grep -Fxq "$name" /etc/guardian-vm-marker
test "$(id -un)" = fixture
cd -- "$(dirname -- "$0")/.."
sudo -n true
test ! -e "$HOME/.config/guardian-fixture/email.env"
test ! -e "$HOME/.config/guardian-fixture/pushover.json"
test ! -e "$HOME/.config/nut-guardian/guardian.toml"
install -d -m0700 "$HOME/.config/guardian-fixture" "$PWD/mock"
printf '%s\n' '{"pushover":{"token":"fixture-token","user":"fixture-user"}}' > "$HOME/.config/guardian-fixture/pushover.json"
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
python3 - <<'PY'
from pathlib import Path
source = Path("tools/notify.py").read_text()
marker = 'if __name__ == "__main__":'
assert source.count(marker) == 1
mock = '''
def mock_deliver(channel, values, payload, recipient_env=None, **options):
    if channel == "email":
        assert recipient_env == "FIXTURE_EMAIL_ADDRESS"
        assert values[recipient_env] == "owner@example.invalid"
        assert values["NUT_GUARDIAN_EMAIL_PASSWORD"] == "fixture pass"
    else:
        assert tuple(values[key] for key in PUSH_KEYS) == ("fixture-token", "fixture-user")
    if Path(f"/run/nut-guardian-vm-{channel}-stall").exists():
        import time
        time.sleep(30)
    record = {"provider": channel, "rule": payload["event"]["rule"],
              "boot": Path("/proc/sys/kernel/random/boot_id").read_text().strip()}
    with (Path.home() / "guardian-mock-receipts.jsonl").open("a") as stream:
        stream.write(json.dumps(record) + "\\n")
    return True

deliver = mock_deliver
'''
target = Path("mock/notify.py")
target.write_text(source.replace(marker, mock + "\n" + marker))
target.chmod(0o700)
# Reuse the independently exercised NUT fixture without installing its system-role
# workers or its credential projector.
fixture = Path("tools/qualification-vm-provision-032.sh").read_text()
marker = "vm-fake-nut.py >/dev/null <<'PY'\n"
Path("mock/fake-nut.py").write_text(fixture.split(marker,1)[1].split("\nPY\n",1)[0] + "\n")
PY
sudo install -d -m0755 /usr/local/libexec/nut-guardian
sudo install -o root -g root -m0755 target/release/nut-guardian /usr/local/libexec/nut-guardian/
sudo install -m0644 mock/fake-nut.py /usr/local/libexec/nut-guardian/vm-fake-nut.py
sudo tee /etc/systemd/system/nut-guardian-vm-fake-nut.service >/dev/null <<'UNIT'
[Service]
User=fixture
ExecStart=/usr/bin/python3 /usr/local/libexec/nut-guardian/vm-fake-nut.py
Restart=on-failure
NoNewPrivileges=yes

[Install]
WantedBy=multi-user.target
UNIT
deploy/render-user-broker.sh fixture "$PWD/mock/broker"
sudo install -m0644 mock/broker/nut-guardian-broker-user-trial.socket mock/broker/nut-guardian-broker-user-trial@.service /etc/systemd/system/
sudo loginctl enable-linger fixture
sudo systemctl daemon-reload
sudo systemctl enable --now nut-guardian-vm-fake-nut.service
sudo systemctl start nut-guardian-broker-user-trial.socket
install -d -m0700 "$HOME/.config/systemd/user"
install -m0644 deploy/broker/nut-guardian-user-broker-trial-client.service "$HOME/.config/systemd/user/"
systemctl --user daemon-reload
systemctl --user start nut-guardian-user-broker-trial-client.service
journalctl --user -b -u nut-guardian-user-broker-trial-client.service --no-pager |
    grep -F 'Harmless broker authenticated the main process and acknowledged both requests.'
if /usr/local/libexec/nut-guardian/nut-guardian broker-trial; then
    echo 'Unexpected trial authorization for a same-UID process outside the intended unit.' >&2
    exit 1
fi
# Verify the approval remains tied to the installed executable even if
# the same UID substitutes another MainPID in the expected unit.
unit=nut-guardian-user-broker-trial-client.service
override="$HOME/.config/systemd/user/$unit.d"
mkdir "$override"
cat > "$override/untrusted.conf" <<UNIT
[Service]
ExecStart=
ExecStart=/usr/bin/python3 $PWD/mock/same-unit.py
UNIT
cat > mock/same-unit.py <<'PYTHON'
import socket
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
    connection.settimeout(5)
    connection.connect("/run/nut-guardian-broker/user-trial.sock")
    connection.sendall(b"S")
    connection.shutdown(socket.SHUT_WR)
    assert connection.recv(1) == b"N"
    print("Same UID and named unit, wrong executable: denied")
PYTHON
systemctl --user daemon-reload
systemctl --user start "$unit"
journalctl --user -b -u "$unit" --no-pager | grep -F 'wrong executable: denied'
rm -- "$override/untrusted.conf"
rmdir -- "$override"
systemctl --user daemon-reload
sudo systemctl stop nut-guardian-broker-user-trial.socket
mkdir -p "$HOME/guardian-test-profiles"
render() {
    tools/qualification-profile.py "$1" --adapter "$PWD/mock/notify.py" \
        --pushover "$HOME/.config/guardian-fixture/pushover.json" --email-env "$HOME/.config/guardian-fixture/email.env"
}
render observation > "$HOME/guardian-test-profiles/observation.toml"
render armed > "$HOME/guardian-test-profiles/armed.toml"
deploy/install.sh --user --mode observation --profile "$HOME/guardian-test-profiles/observation.toml"
