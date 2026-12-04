"""Isolated installer, monitor and adapter integration tests."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import socket
import socketserver
import subprocess
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(os.environ.get("NUT_GUARDIAN_TEST_BINARY", ROOT / "target/release/nut-guardian")).resolve()


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        while request := self.rfile.readline():
            if request != b"LIST VAR apc550\n":
                self.server.invalid_commands.append(request)
                return
            status = self.server.power
            self.wfile.write(f'BEGIN LIST VAR apc550\nVAR apc550 ups.status "{status}"\n'
                             'VAR apc550 battery.charge "90"\nVAR apc550 ups.load "7"\n'
                             'END LIST VAR apc550\n'.encode())


class Integration(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.directory = Path(self.scratch.name)
        self.profile = self.directory / "profile.toml"
        self.server = socketserver.ThreadingTCPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.server.power = "OL"
        self.server.invalid_commands = []
        thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.profile.write_text((ROOT / "config/obtuse.toml").read_text().replace(
            "127.0.0.1:3493", f"127.0.0.1:{self.server.server_address[1]}").replace(
                "poll_ms = 2000", "poll_ms = 100").replace(
                "normal_secs = 60", "normal_secs = 0").replace(
                "abnormal_secs = 5", "abnormal_secs = 0").replace("[logging]", "[logging]\nflush_secs = 0"),
            encoding="utf-8")

    def wait_status(self, condition):
        for _ in range(80):
            try:
                value = json.loads((self.directory / "run/status.json").read_text())
                if condition(value):
                    return value
            except FileNotFoundError:
                pass
            time.sleep(0.05)
        self.fail("expected service status did not arrive")

    def start_daemon(self, env=None):
        process = subprocess.Popen([BINARY, "--config", self.profile,
                                    "--state", self.directory / "state",
                                    "--runtime", self.directory / "run",
                                    "--logs", self.directory / "logs", "run"],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
        def stop():
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=5)
        self.addCleanup(stop)
        return process, stop

    def test_live_daemon_with_fake_nut_and_restart(self):
        first, stop = self.start_daemon()
        healthy = self.wait_status(lambda status: status["power"] == "online" and status["phase"] == "normal")
        self.assertTrue(healthy["communication_healthy"])
        self.server.power = "OB LB"
        committed = self.wait_status(lambda status: status["phase"] == "shutdown_committed")
        self.assertIsNotNone(committed["state"]["outage_ms"])
        stop()
        self.assertIsNotNone(first.returncode)
        self.start_daemon()
        self.wait_status(lambda status: status["boot_ms"] > committed["boot_ms"]
                         and status["state"]["committed"])
        self.server.power = "OL"
        self.wait_status(lambda status: status["phase"] == "normal" and not status["state"]["committed"])
        records = [json.loads(line) for line in (self.directory / "logs/events.jsonl").read_text().splitlines()]
        self.assertEqual(sum(r["event"] == "shutdown_committed" for r in records), 1)
        self.assertTrue(any(r.get("outcome") == "simulated" for r in records))
        self.assertFalse(self.server.invalid_commands)
        self.assertIn("shutdown_committed", (self.directory / "logs/guardian.log").read_text())
        self.assertGreater((self.directory / "logs/telemetry.jsonl").stat().st_size, 0)

    def test_daemon_rotates_telemetry_in_isolation(self):
        self.profile.write_text(self.profile.read_text().replace("rotate_bytes = 2000000", "rotate_bytes = 1800"))
        self.start_daemon()
        self.wait_status(lambda status: status["phase"] == "normal")
        directory = self.directory / "logs"
        cutoff = time.monotonic() + 3
        while not list(directory.glob("*-telemetry.jsonl")) and time.monotonic() < cutoff:
            time.sleep(0.05)
        archived = list(directory.glob("*-telemetry.jsonl"))
        self.assertTrue(archived)
        self.assertTrue((directory / "telemetry.jsonl").is_file())
        row = json.loads(archived[0].read_text().splitlines()[0])
        self.assertEqual(row["sample"]["raw"]["ups.status"], "OL")

    def test_blocked_or_failed_durable_sync_does_not_deliver_late_shutdown(self):
        shim = self.directory / "sync.so"
        subprocess.run(["cc", "-shared", "-fPIC", "-o", shim, ROOT / "tests/storage_fault.c", "-ldl"], check=True)
        for mode in ("block", "fail"):
            with self.subTest(mode=mode):
                trigger = self.directory / "trigger"
                trigger.touch()
                self.server.power = "OL"
                notify_path = self.directory / "notify.sock"
                notifier = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
                notifier.bind(str(notify_path))
                notifier.settimeout(2)
                process, _ = self.start_daemon(dict(os.environ, NOTIFY_SOCKET=str(notify_path),
                    WATCHDOG_USEC="1000000", LD_PRELOAD=str(shim),
                    GUARDIAN_TEST_STORAGE_TRIGGER=str(trigger), GUARDIAN_TEST_STORAGE_MODE=mode))
                healthy = self.wait_status(lambda status: status["power"] == "online")
                self.assertEqual(healthy["durability"]["durable_generation"], 0)
                self.assertEqual(notifier.recv(50), b"READY=1")
                self.assertEqual(notifier.recv(50), b"WATCHDOG=1")
                started = time.clock_gettime(time.CLOCK_BOOTTIME) * 1000
                self.server.power = "OB LB"
                committed = self.wait_status(lambda status: status["phase"] == "shutdown_committed")
                dispatch = committed["state"]["shutdown_execution"]["dispatch_ms"]
                self.assertLess(dispatch - started, 500)
                self.assertEqual(committed["state"]["shutdown_execution"]["stage"], "simulated")
                self.assertEqual(committed["durability"]["durable_generation"], 0)
                process.kill()
                process.wait(timeout=3)
                notifier.close()
                notify_path.unlink()
                for path in (self.directory / "run").glob("*.json"):
                    path.unlink()

    def test_new_boot_uses_disk_only_and_preserves_history_for_diagnostics(self):
        first, stop = self.start_daemon()
        self.wait_status(lambda status: status["power"] == "online")
        self.server.power = "OB LB"
        committed = self.wait_status(lambda status: status["phase"] == "shutdown_committed"
                                     and status["durability"]["durable_generation"] >= status["state"]["generation"])
        stop()
        self.assertIsNotNone(first.returncode)
        for name in ("state.json", "state.backup.json"):
            path = self.directory / "state" / name
            state = json.loads(path.read_text())
            state["boot_id"] = "synthetic-older-boot"
            state["shutdown_execution"]["boot_id"] = "synthetic-older-boot"
            path.write_text(json.dumps(state))
        (self.directory / "run/safety.json").unlink()
        self.server.power = "OL"
        self.start_daemon()
        observed = self.wait_status(lambda status: status["boot_ms"] > committed["boot_ms"] and status["power"] == "online")
        self.assertFalse(observed["state"]["committed"])
        self.assertTrue(observed["state"]["previous_boot"]["committed"])
        self.assertIsNone(observed["state"]["outage_ms"])

    def test_operator_reconciles_uncertainty_without_granting_recovery_ownership(self):
        _, stop = self.start_daemon()
        initial = self.wait_status(lambda status: status["power"] == "online"
                                   and status["durability"]["durable_generation"] >= status["state"]["generation"])
        stop()
        files = [self.directory / "state" / name for name in ("state.json", "state.backup.json")]
        clock = initial["boot_ms"]
        for file in files:
            state = json.loads(file.read_text())
            state["workloads"]["fixture"] = {"ownership": "uncertain", "attempts_ms": [clock],
                "locked_ms": clock, "observing_until_ms": None, "pending": None, "running": None,
                "attempt_total": 1}
            file.write_text(json.dumps(state))
        safety = self.directory / "run/safety.json"
        safety.unlink()
        _, stop = self.start_daemon()
        self.wait_status(lambda status: status["state"]["workloads"].get("fixture", {}).get("ownership") == "uncertain")
        cli = [BINARY, "--config", self.profile, "--runtime", self.directory / "run"]
        subprocess.run([*cli, "reconcile-ownership", "fixture"], check=True)
        resolved = self.wait_status(lambda status: status["state"]["workloads"]["fixture"]["ownership"] == "unowned")
        self.assertIsNotNone(resolved["state"]["workloads"]["fixture"]["locked_ms"])
        stop()
        for path in [*files, safety]:
            path.unlink()
        self.start_daemon()
        lost = self.wait_status(lambda status: status["state"]["uncertain_start"])
        self.assertEqual(lost["mode"], "dry_run")
        self.assertFalse(lost["state"]["workloads"])
        subprocess.run([*cli, "acknowledge-state-loss"], check=True)
        acknowledged = self.wait_status(lambda status: not status["state"]["uncertain_start"])
        self.assertFalse(acknowledged["state"]["workloads"])

    def test_rejected_service_profile_falls_back_without_using_its_actions(self):
        safe = self.directory / "safe.toml"
        safe.write_text(self.profile.read_text())
        self.profile.write_text('mode = "invalid"\n')
        proc=subprocess.Popen([BINARY, "--config", self.profile, "--fallback-config", safe,
            "--state", self.directory / "state", "--runtime", self.directory / "run",
            "--logs", self.directory / "logs", "run-service", "user"],stdout=subprocess.DEVNULL)
        def stop():
            proc.terminate()
            proc.wait(timeout=5)
        self.addCleanup(stop)
        status=self.wait_status(lambda status: status["communication_healthy"])
        self.assertTrue(status["profile_fallback"])
        self.assertEqual(status["mode"],"dry_run")

    def test_installer_top_level_paths_idempotency_and_upgrade_rollback(self):
        placeholder = self.directory / "bin"
        placeholder.mkdir()
        command = placeholder / "systemctl"
        runtime = self.directory / "run"
        runtime.mkdir()
        home = self.directory / "home"
        home.mkdir()
        command.write_text(
            '#!/bin/sh\nshift\n'
            'if [ "$1" = restart ]; then\n'
            ' if [ -e "$HOME/fail" ]; then exit 1; fi\n'
            ' mkdir -p "$XDG_RUNTIME_DIR/nut-guardian"\n'
            ' printf \'{"communication_healthy":true,"boot_ms":0,"mode":"dry_run","profile_fallback":false}\' > "$XDG_RUNTIME_DIR/nut-guardian/status.json"\n'
            'fi\n'
            '[ "$1" != is-active ] || test -e "$XDG_RUNTIME_DIR/nut-guardian/status.json"\n',
            encoding="utf-8")
        command.chmod(0o755)
        env = {"HOME": str(home), "XDG_RUNTIME_DIR": str(runtime),
               "PATH": f"{placeholder}:/usr/sbin:/usr/bin:/bin"}
        args = [ROOT / "deploy/install.sh", "--user", "--binary", BINARY, "--profile", self.profile]
        for _ in range(2):
            result = subprocess.run(args, capture_output=True, text=True, env=env)
            self.assertEqual(result.returncode, 0, result.stderr)
            operator_config = home / ".config/nut-guardian/guardian.toml"
            if "# kept" not in operator_config.read_text():
                with operator_config.open("a") as stream:
                    stream.write("# kept\n")
        self.assertTrue(operator_config.read_text().endswith("# kept\n"))
        binary = home / ".local/libexec/nut-guardian/nut-guardian"
        before = binary.read_bytes()
        state_dir = home / ".local/state/nut-guardian"
        state_dir.mkdir(parents=True, exist_ok=True)
        (state_dir / "state.json").write_text('{"legacy":"state copy fixture"}')
        (home / "fail").touch()
        result = subprocess.run(args, capture_output=True, text=True, env=env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Restoring binary and unit", result.stderr)
        self.assertEqual(binary.read_bytes(), before)
        backups = list((home / ".local/state/nut-guardian-installer").glob("backup.*/state.json"))
        self.assertTrue(any(path.read_text() == '{"legacy":"state copy fixture"}' for path in backups))
        self.assertTrue(operator_config.read_text().endswith("# kept\n"))


class Adapters(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "Node is optional for evaluating the polkit fixture")
    def test_polkit_policy_only_accepts_one_identity_operation_and_unit(self):
        expected = ROOT / "deploy/49-nut-guardian-poweroff.rules.example"
        script = """
const fs = require("fs");
const assert = require("assert");
let handler;
global.polkit = { addRule: (rule) => handler = rule, Result: { YES: "permit" } };
eval(fs.readFileSync(process.argv[1], "utf8"));
for (const user of ["nut-guardian", "obtuse", "root"]) {
    for (const id of ["org.freedesktop.systemd1.manage-units", "org.freedesktop.login1.power-off"]) {
        for (const unit of ["nut-guardian-host-poweroff.service", "other.service"]) {
            for (const verb of ["start", "stop", "restart", "enable", null]) {
                const result = handler({id, lookup: (key) => ({unit, verb})[key]}, {user});
                const allowed = user === "nut-guardian" && id.endsWith("manage-units")
                    && unit === "nut-guardian-host-poweroff.service" && verb === "start";
                assert.strictEqual(result, allowed ? "permit" : undefined);
            }
        }
    }
}
"""
        subprocess.run(["node", "-e", script, expected], check=True)

    def test_email_and_push_use_mock_providers(self):
        spec = importlib.util.spec_from_file_location("nut_guardian_notify", ROOT / "tools/notify.py")
        adapter = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(adapter)
        payload = {"event": {"rule": "test", "severity": "critical"}, "host": "mock", "message": "mock"}
        fake_email = type("TestMailer", (), {"EmailSender": lambda **_: type("Sender", (), {
            "sendEmail": lambda *args: True})()})
        with patch.dict("sys.modules", {"python_email_notify": fake_email}):
            self.assertTrue(adapter.deliver("email", dict(zip(adapter.EMAIL_KEYS, ("server", 25, "user", "pass", "recipient"))), payload))
        with patch.object(adapter, "urlopen") as urlopen:
            urlopen.return_value.__enter__.return_value.read.return_value = b'{"status":1}'
            self.assertTrue(adapter.deliver("pushover", dict.fromkeys(adapter.PUSH_KEYS, "fake"), payload))
            self.assertIn(b"priority=1", urlopen.call_args.args[0].data)


if __name__ == "__main__":
    unittest.main()
