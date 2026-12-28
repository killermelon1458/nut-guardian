"""Exercise the adapter with a fictional Bash export file and mock mailer."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class ShellEmailAdapter(unittest.TestCase):
    def test_bash_exports_expansion_and_silent_python_email_notify(self):
        source = Path(__file__).resolve().parents[1] / "tools/notify.py"
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            adapter = root / "notify.py"
            shutil.copyfile(source, adapter)
            (root / "python_email_notify.py").write_text("""
import os
class EmailSender:
    def __init__(self, **options):
        self.default_recipient = options.pop("default_recipient")
        assert options == dict(smtp_server="mail.example.invalid", port=587,
            login="fixture@example.invalid", password="test password # only")
        assert "SITE_EMAIL_PASSWORD" not in os.environ
        assert "UNRELATED_VALUE" not in os.environ
        assert os.environ["PYTHON_EMAIL_NOTIFY_ENABLE_LOGGING"] == "0"
        print("fake provider output must not escape")
    def sendEmail(self, title, body, recipient=None):
        assert title == "NUT Guardian fixture notification_test"
        if body == "explicit recipient":
            return self.default_recipient is None and recipient == "direct@example.invalid"
        return (body == "test notification" and recipient is None
                and self.default_recipient == "owner@example.invalid")
""")
            environment = root / "exports"
            environment.write_text("""domain=example.invalid
export SITE_SMTP_SERVER="mail.$domain"
export SITE_SMTP_PORT=587
export SITE_EMAIL_USERNAME="fixture@$domain"
export SITE_EMAIL_PASSWORD='test password # only'
export SITE_EMAIL_DEFAULT_RECIPIENT="owner@$domain"
export SITE_OPERATOR_EMAIL_ADDRESS="direct@$domain"
export UNRELATED_VALUE="never forwarded"
echo 'fake loader output must not escape'
""")
            environment.chmod(0o600)
            payload = {"version": 1, "event": {"rule": "notification_test", "severity": "info"},
                       "host": "fixture", "message": "test notification"}
            for mode, expected in ((0o600, 0), (0o644, 1)):
                environment.chmod(mode)
                result = subprocess.run(
                    ["/usr/bin/python3", adapter, "email", "--env-prefix", "SITE", "--shell-env", environment],
                    input=json.dumps(payload), capture_output=True, text=True, timeout=5)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (expected, "", ""))
            environment.chmod(0o600)
            payload["message"] = "explicit recipient"
            for variable, expected in (("SITE_OPERATOR_EMAIL_ADDRESS", 0),
                                       ("SITE_MISSING_EMAIL_ADDRESS", 1),
                                       ("SITE_EMAIL_PASSWORD", 1)):
                result = subprocess.run(
                    ["/usr/bin/python3", adapter, "email", "--env-prefix", "SITE", "--shell-env", environment,
                     "--recipient-env", variable], input=json.dumps(payload),
                    capture_output=True, text=True, timeout=5)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (expected, "", ""))

            projected = subprocess.run(
                ["/usr/bin/python3", adapter, "email", "--env-prefix", "SITE", "--shell-env", environment,
                 "--recipient-env", "SITE_OPERATOR_EMAIL_ADDRESS", "--project-credentials"],
                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=5)
            self.assertEqual(json.loads(projected.stdout), {
                "NUT_GUARDIAN_SMTP_SERVER": "mail.example.invalid", "NUT_GUARDIAN_SMTP_PORT": "587",
                "NUT_GUARDIAN_EMAIL_USERNAME": "fixture@example.invalid",
                "NUT_GUARDIAN_EMAIL_PASSWORD": "test password # only",
                "NUT_GUARDIAN_EMAIL_RECIPIENT": "direct@example.invalid"})
            # Names under another prefix are never picked up implicitly.
            wrong = subprocess.run(["/usr/bin/python3", adapter, "email", "--shell-env", environment],
                                   input=json.dumps(payload), capture_output=True, text=True, timeout=5)
            self.assertEqual((wrong.returncode, wrong.stdout, wrong.stderr), (1, "", ""))


class SocketNotifier(unittest.TestCase):
    def test_fixed_system_provider_command_uses_only_configured_adapter(self):
        import sys
        import socket
        from concurrent.futures import ThreadPoolExecutor
        tools_dir = Path(__file__).resolve().parents[1] / "tools"
        sys.path.insert(0, str(tools_dir))
        try:
            from notify_socket import exchange
        finally:
            sys.path.remove(str(tools_dir))
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            credentials = root / "private"
            credentials.write_text(json.dumps({
                "NUT_GUARDIAN_PUSHOVER_APP_TOKEN": "fixture", "NUT_GUARDIAN_PUSHOVER_USER_KEY": "fixture"
            }))
            credentials.chmod(0o600)
            adapter = root / "mock.py"
            adapter.write_text("""
import json, sys
from pathlib import Path
message = json.load(sys.stdin)
assert message["command"] == "/malicious/path"
channel = sys.argv[1]
assert "--credential-bundle" in sys.argv
assert ("--recipient-env" in sys.argv) == (channel == "email")
sys.exit(0 if channel in ("pushover", "email") else 1)
""")
            for channel, request, expected in (
                ("pushover", b"P", True),
                ("pushover", b'S{"version":1,"command":"/malicious/path"}', True),
                ("email", b'S{"version":1,"command":"/malicious/path"}', True),
                ("email", b'X', False),
            ):
                client, server = socket.socketpair()
                with client, server, ThreadPoolExecutor(1) as pool:
                    client.sendall(request)
                    client.shutdown(socket.SHUT_WR)
                    result = pool.submit(exchange, server, channel, credentials, adapter, os.getuid())
                    self.assertEqual(result.result(timeout=3), expected)
