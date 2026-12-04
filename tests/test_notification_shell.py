"""Exercise the adapter with a fictional Bash export file and mock mailer."""
import json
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
        assert "OBTUSE_EMAIL_PASSWORD" not in os.environ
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
export OBTUSE_SMTP_SERVER="mail.$domain"
export OBTUSE_SMTP_PORT=587
export OBTUSE_EMAIL_USERNAME="fixture@$domain"
export OBTUSE_EMAIL_PASSWORD='test password # only'
export OBTUSE_EMAIL_DEFAULT_RECIPIENT="owner@$domain"
export NOTIFY_GUARDIAN_EMAIL_ADDRESS="direct@$domain"
export UNRELATED_VALUE="never forwarded"
echo 'fake loader output must not escape'
""")
            environment.chmod(0o600)
            payload = {"version": 1, "event": {"rule": "notification_test", "severity": "info"},
                       "host": "fixture", "message": "test notification"}
            for mode, expected in ((0o600, 0), (0o644, 1)):
                environment.chmod(mode)
                result = subprocess.run(
                    ["/usr/bin/python3", adapter, "email", "--shell-env", environment],
                    input=json.dumps(payload), capture_output=True, text=True, timeout=5)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (expected, "", ""))
            environment.chmod(0o600)
            payload["message"] = "explicit recipient"
            for variable, expected in (("NOTIFY_GUARDIAN_EMAIL_ADDRESS", 0),
                                       ("NOTIFY_MISSING_EMAIL_ADDRESS", 1),
                                       ("OBTUSE_EMAIL_PASSWORD", 1)):
                result = subprocess.run(
                    ["/usr/bin/python3", adapter, "email", "--shell-env", environment,
                     "--recipient-env", variable], input=json.dumps(payload),
                    capture_output=True, text=True, timeout=5)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (expected, "", ""))
