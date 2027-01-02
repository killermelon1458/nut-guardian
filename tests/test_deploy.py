"""Isolated installer, monitor and adapter integration tests."""
import importlib.util
import grp
import io
import json
import os
from pathlib import Path
import pwd
import re
import socket
import socketserver
import sys
import subprocess
import tempfile
import threading
import time
import tomllib
import unittest
from unittest.mock import patch
from urllib.parse import parse_qs

ROOT = Path(__file__).resolve().parents[1]
BINARY = Path(os.environ.get("NUT_GUARDIAN_TEST_BINARY", ROOT / "target/release/nut-guardian")).resolve()


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        while request := self.rfile.readline():
            if request != b"LIST VAR testups\n":
                self.server.invalid_commands.append(request)
                return
            status = self.server.power
            self.wfile.write(f'BEGIN LIST VAR testups\nVAR testups ups.status "{status}"\n'
                             'VAR testups battery.charge "90"\nVAR testups ups.load "7"\n'
                             'END LIST VAR testups\n'.encode())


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
        self.profile.write_text((ROOT / "tests/fixtures/policy.toml").read_text().replace(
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
                self.assertIn(b"WATCHDOG=1", [notifier.recv(128), notifier.recv(128)])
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
        (self.directory / "run/safety-journal.json").unlink()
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
        (self.directory / "run/safety-journal.json").unlink()
        _, stop = self.start_daemon()
        self.wait_status(lambda status: status["state"]["workloads"].get("fixture", {}).get("ownership") == "uncertain")
        cli = [BINARY, "--config", self.profile, "--runtime", self.directory / "run"]
        subprocess.run([*cli, "reconcile-ownership", "fixture"], check=True)
        resolved = self.wait_status(lambda status: status["state"]["workloads"]["fixture"]["ownership"] == "unowned")
        self.assertIsNotNone(resolved["state"]["workloads"]["fixture"]["locked_ms"])
        stop()
        for path in [*files, safety, self.directory / "run/safety-journal.json"]:
            path.unlink()
        self.start_daemon()
        lost = self.wait_status(lambda status: status["boot_ms"] > resolved["boot_ms"]
                                and status["state"]["uncertain_start"]
                                and not status["state"]["workloads"])
        self.assertEqual(lost["mode"], "dry_run")
        self.assertFalse(lost["state"]["workloads"])
        subprocess.run([*cli, "acknowledge-state-loss"], check=True)
        acknowledged = self.wait_status(lambda status: not status["state"]["uncertain_start"])
        self.assertFalse(acknowledged["state"]["workloads"])

    def test_invalid_service_profile_fails_visibly_even_with_old_fallback(self):
        safe = self.directory / "safe.toml"
        safe.write_text(self.profile.read_text())
        self.profile.write_text('mode = "invalid"\n')
        result=subprocess.run([BINARY, "--config", self.profile, "--fallback-config", safe,
            "--state", self.directory / "state", "--runtime", self.directory / "run",
            "--logs", self.directory / "logs", "run-service", "user"],capture_output=True,text=True,timeout=3)
        self.assertNotEqual(result.returncode,0)
        self.assertIn("operator profile rejected",result.stderr)
        self.assertFalse((self.directory / "run/status.json").exists())

    def test_unavailable_host_protection_keeps_requested_policy_and_notification(self):
        alarm=self.directory/"alert"
        self.profile.write_text(self.profile.read_text().replace("arm = false",
            'arm = true\nfailure_notify = ["mock_notice"]') +
            '\n[capabilities]\nhost_shutdown = "live"\nnotifications = "live"\n' +
            '\n[actions.mock_notice]\nkind = "notify"\nretries = 0\n' +
            f'command = {{argv = ["/usr/bin/touch","{alarm}"], timeout_ms = 500}}\n')
        # The host running the tests may itself have a live broker.
        shim = self.directory / "broker.so"
        subprocess.run(["cc", "-shared", "-fPIC", "-o", shim, ROOT / "tests/broker_isolation.c", "-ldl"], check=True)
        self.start_daemon(dict(os.environ, LD_PRELOAD=str(shim)))
        self.server.power = "OB LB"
        status=self.wait_status(lambda state: state["protection"]["host_shutdown_unavailable"]
            and state["state"]["committed"] and alarm.exists())
        self.assertTrue(status["communication_healthy"])
        self.assertFalse(status["profile_fallback"])
        host=status["capabilities"]["host_shutdown"]
        self.assertEqual((host["requested"],host["effective"]),("live","disabled"))
        self.assertEqual(status["capabilities"]["notifications"]["effective"],"live")
        self.assertFalse(self.server.invalid_commands)

    def degraded_daemon(self, confirm_secs):
        """Live host shutdown is requested, but no broker exists. Returns the received messages."""
        received = self.directory / "received"
        received.mkdir()
        script = self.directory / "receive.sh"
        script.write_text(f'#!/bin/sh\ncat > "$(mktemp {received}/XXXXXX)"\n')
        script.chmod(0o700)
        self.profile.write_text(self.profile.read_text().replace("arm = false",
            'arm = true\nfailure_notify = ["mock_notice"]') +
            f'\n[protection_alerts]\nconfirm_secs = {confirm_secs}\n' +
            '\n[capabilities]\nhost_shutdown = "live"\nnotifications = "live"\n' +
            '\n[actions.mock_notice]\nkind = "notify"\nretries = 0\ntemplate = "{snapshot}"\n' +
            f'command = {{argv = ["{script}"], timeout_ms = 500}}\n')
        shim = self.directory / "broker.so"
        subprocess.run(["cc", "-shared", "-fPIC", "-o", shim, ROOT / "tests/broker_isolation.c", "-ldl"], check=True)
        self.start_daemon(dict(os.environ, LD_PRELOAD=str(shim)))
        self.wait_status(lambda state: state["protection"]["host_shutdown_unavailable"]
                         and state["capabilities"]["notifications"]["effective"] == "live")

        def messages():
            files = [path for path in received.iterdir() if path.stat().st_size]
            return [json.loads(path.read_text()) for path in files]
        return messages

    def test_protection_failure_waits_on_utility_power_and_escalates_on_battery(self):
        messages = self.degraded_daemon(60)
        time.sleep(4)  # Several failed checks.
        self.assertEqual(messages(), [])
        self.server.power = "OB"
        for _ in range(60):
            if messages():
                break
            time.sleep(0.05)
        rules = [item["event"]["rule"] for item in messages()]
        self.assertEqual(rules, ["host_shutdown_unavailable:outage"])
        message = messages()[0]
        self.assertIn("shutdown protection UNAVAILABLE during outage", message["title"])
        self.assertIn("On battery", message["message"])
        self.assertLess(len(message["message"]), 320)
        self.assertNotIn("{", message["title"] + message["message"])
        # The evidence removed from the message is in the local log.
        records = [json.loads(line) for line in (self.directory / "logs/events.jsonl").read_text().splitlines()]
        evidence = [r["context"] for r in records if r["event"] == "notification_evidence"]
        self.assertTrue(any("previous_boot_evidence" in item and "readings" in item for item in evidence))
        self.assertFalse(self.server.invalid_commands)

    def test_sustained_protection_failure_sends_one_notification(self):
        messages = self.degraded_daemon(1)
        time.sleep(7)  # Failed checks continue at one, two and four second intervals.
        self.assertEqual([item["event"]["rule"] for item in messages()], ["host_shutdown_unavailable"])

    def test_external_nut_fsd_is_reported_without_a_control_command(self):
        self.profile.write_text(self.profile.read_text() +
                                '\n[capabilities]\nhost_shutdown="disabled"\n')
        self.server.power = "OL FSD"
        self.start_daemon()
        self.wait_status(lambda status: status["communication_healthy"])
        for _ in range(40):
            path = self.directory / "logs/events.jsonl"
            if path.exists() and "external_nut_fsd" in path.read_text():
                break
            time.sleep(0.05)
        else:
            self.fail("external FSD did not generate an audit record")
        self.assertFalse(self.server.invalid_commands)

    @unittest.skipUnless(os.environ.get("NUT_GUARDIAN_TEST_SYSTEMD")=="1", "isolated user systemd fixture opt-in")
    def test_hung_contained_preparation_hook_cannot_delay_emergency_commit(self):
        marker = self.directory / "started"
        self.profile.write_text(self.profile.read_text().replace(
            'kind = "outage_elapsed", seconds = 15',
            'kind = "outage_elapsed", seconds = 1').replace(
             'kind = "prepare", shutdown_after_secs = 15',
             'kind = "prepare", shutdown_after_secs = 15, hooks = ["fixture"]') +
            '\n[capabilities]\nhost_shutdown="simulated"\npreparation="live"\n'
            '\n[hooks.fixture]\ncritical=true\n' +
            f'workload="test-preparation-{os.getpid()}"\n' +
            f"command={{argv=['/bin/sh','-c','touch {marker}; exec sleep 8'],timeout_ms=8000}}\n")
        self.server.power = "OB"
        self.start_daemon()
        self.wait_status(lambda status: marker.is_file())
        started = time.clock_gettime(time.CLOCK_BOOTTIME) * 1000
        self.server.power = "OB LB"
        status = self.wait_status(lambda state: state["state"]["committed"])
        execution = status["state"]["shutdown_execution"]
        self.assertEqual(execution["stage"], "simulated")
        self.assertLess(execution["dispatch_ms"] - started, 800)
        unit = f"nut-guardian-action-test-preparation-{os.getpid()}.service"
        for _ in range(35):
            if subprocess.run(["/usr/bin/systemctl", "--user", "is-active", "--quiet", unit]).returncode:
                break
            time.sleep(0.05)
        else:
            self.fail("preparation unit survived emergency cancellation")

    @unittest.skipUnless(os.environ.get("NUT_GUARDIAN_TEST_SYSTEMD")=="1", "isolated user systemd fixture opt-in")
    def test_transient_unit_contains_detached_and_double_fork_descendants(self):
        marker = f"72.{os.getpid()}"
        script = self.directory / "hook.py"
        script.write_text("""
import json,os,signal,sys
if os.fork()==0:
    os.setsid()
    if os.fork()==0:
        signal.signal(signal.SIGTERM,signal.SIG_IGN)
        for fd in (0,1,2):
            with open('/dev/null','r+b') as target: os.dup2(target.fileno(),fd)
        os.execl('/usr/bin/sleep','sleep',sys.argv[1])
    os._exit(0)
os.wait()
print(json.dumps({'version':1,'outcome':'changed'}),flush=True)
""")
        text = self.profile.read_text().replace('actions = ["overloaded"]',
            'actions = ["overloaded", "test_mitigation"]')
        self.profile.write_text(text+
            '\n[capabilities]\nhost_shutdown="disabled"\nmitigation="live"\n' +
            '\n[actions.test_mitigation]\nkind="mitigate"\nhook="fixture"\n' +
            '\n[hooks.fixture]\n' + f'workload="test-containment-{os.getpid()}"\n' +
            f'command={{argv=["/usr/bin/python3","{script}","{marker}"],timeout_ms=1800}}\n')
        self.server.power="OL OVER"
        self.start_daemon()
        result=self.wait_status(lambda status: status["state"]["workloads"] and
            bool(status["action_failures"].get("test_mitigation")) and
            list(status["state"]["workloads"].values())[0]["running"] is None)
        self.assertTrue(result["communication_healthy"])
        self.assertEqual(list(result["state"]["workloads"].values())[0]["ownership"], "uncertain")
        unit=f"nut-guardian-action-test-containment-{os.getpid()}.service"
        journal=subprocess.run(["/usr/bin/journalctl","--user","-u",unit,"--no-pager"],
            capture_output=True,text=True,check=True).stdout
        self.assertIn("Killing process",journal)
        self.assertIn("SIGKILL",journal)
        self.assertNotEqual(subprocess.run(["/usr/bin/pgrep","-f",f"^sleep {marker}$"],
            capture_output=True).returncode,0)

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
        # An external profile replaces the installed one only on explicit request.
        (home / "fail").unlink()
        status = json.dumps({"communication_healthy": True, "boot_ms": 0, "mode": "dry_run",
                             "profile_fallback": False, "power": "online", "phase": "normal",
                             "state": {"committed": False, "uncertain_start": False}})
        (runtime / "nut-guardian/status.json").write_text(status)
        external = self.directory / "external-host.toml"
        external.write_text(self.profile.read_text().replace('host = "fixture"', 'host = "another-host"'))
        args[-1] = external
        result = subprocess.run(args, capture_output=True, text=True, env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Keeping the installed profile", result.stdout)
        self.assertNotIn("another-host", operator_config.read_text())
        (runtime / "nut-guardian/status.json").write_text(status)
        result = subprocess.run([*args, "--replace-profile"], capture_output=True, text=True, env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(operator_config.read_bytes(), external.read_bytes())
        # A profile that fails validation never reaches the installed path.
        external.write_text(external.read_text().replace("[shutdown]", "[shutdown]\nunknown_field = 1"))
        (runtime / "nut-guardian/status.json").write_text(status)
        before = operator_config.read_bytes()
        result = subprocess.run([*args, "--replace-profile"], capture_output=True, text=True, env=env)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(operator_config.read_bytes(), before)


class Adapters(unittest.TestCase):
    def test_profile_actions_select_pushover_sound_and_priority(self):
        spec = importlib.util.spec_from_file_location("notify", ROOT / "tools/notify.py")
        adapter = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(adapter)
        actions = tomllib.loads((ROOT / "tests/fixtures/armed-user.toml").read_text())["actions"]

        def send(action, rule, severity="critical", phase=None, fail=False):
            payload = {"version": 1, "host": "fixture", "message": "fixture",
                       "event": {"rule": rule, "severity": severity}, "snapshot": {"phase": phase}}
            with patch.object(sys, "argv", action["command"]["argv"]), \
                    patch.object(sys, "stdin", io.TextIOWrapper(io.BytesIO(json.dumps(payload).encode()))), \
                    patch.object(adapter, "credentials", return_value=dict.fromkeys(adapter.PUSH_KEYS, "fake")), \
                    patch.object(adapter, "urlopen") as request:
                request.return_value.__enter__.return_value.read.return_value = b'{"status":1}'
                if fail:
                    request.side_effect = OSError("private fixture value")
                    with patch.object(sys, "stderr", io.StringIO()) as errors:
                        self.assertEqual(adapter.main(), 1)
                        self.assertEqual(errors.getvalue(), "")
                    request.assert_called_once()
                    return
                self.assertEqual(adapter.main(), 0)
                request.assert_called_once()
                fields = parse_qs(request.call_args.args[0].data.decode())
                self.assertFalse(fields.keys() & {"retry", "expire", "callback"})
                return fields

        for name, action in actions.items():
            if name.startswith("email_"):
                self.assertFalse({"--priority", "--sound"} & set(action["command"]["argv"]))
            if not name.startswith("pushover_"):
                continue
            event = name.removeprefix("pushover_")
            rule = {"utility_restored": "utility_lost", "communication_restored": "communication_failed",
                    "previous_commitment": "lifecycle:startup_after_commitment",
                    "protection_failure": "host_shutdown_unavailable"}.get(event, event)
            severity = "warning" if event.startswith("utility_") else "critical"
            fields = send(action, rule, severity)
            if event in {"utility_lost", "battery_replacement", "communication_lost", "recovery_lockout"}:
                self.assertEqual(fields["sound"], ["warning"])
            elif event in {"low_battery", "overload", "commitment", "protection_failure"}:
                self.assertEqual(fields["sound"], ["emergency"])
            else:
                self.assertNotIn("sound", fields)
            self.assertEqual(fields["priority"], ["1" if "sound" in fields else "0"])
            self.assertEqual(action["retries"], 0)
        failure = actions["pushover_protection_failure"]
        for rule in ("email_unavailable", "pushover_unavailable:outage", "notifications_unavailable"):
            self.assertEqual(send(failure, rule)["sound"], ["warning"])
        for rule in ("safety_state_uncertain", "shutdown_terminal_failure:low_battery:series-1",
                     "shutdown_progress_unconfirmed:low_battery:series-1"):
            self.assertEqual(send(failure, rule)["sound"], ["emergency"])
        simulated = json.loads(json.dumps(actions["pushover_commitment"]))
        simulated["command"]["argv"].append("--simulated-decision")
        send(simulated, "low_battery", fail=True)
        for phase, label in (("shutdown_committed", "Simulated shutdown committed."),
                             ("abnormal", "Commitment has not been confirmed.")):
            message = send(simulated, "low_battery", phase=phase)["message"][0]
            self.assertIn(label, message)
            self.assertIn("No actual host shutdown requested.", message)

    def test_user_broker_units_render_for_any_unprivileged_operator(self):
        render = ROOT / "deploy/render-user-broker.sh"
        account = pwd.getpwuid(os.getuid())
        with tempfile.TemporaryDirectory() as name:
            subprocess.run([render, account.pw_name, name], check=True, capture_output=True)
            units = {path.name: path.read_text() for path in Path(name).iterdir()}
            self.assertEqual(len(units), 4)
            for text in units.values():
                self.assertNotIn("@OPERATOR", text)
            self.assertIn(f"broker-serve user-host {account.pw_name}\n", units["nut-guardian-broker-user@.service"])
            self.assertIn(f"broker-serve user-trial {account.pw_name}\n",
                          units["nut-guardian-broker-user-trial@.service"])
            self.assertIn(f"SocketGroup={grp.getgrgid(account.pw_gid).gr_name}\n",
                          units["nut-guardian-broker-user.socket"])
        for rejected in ("root", "nut-guardian", "bad name", "-x", "no-such-guardian-user"):
            with tempfile.TemporaryDirectory() as name:
                result = subprocess.run([render, rejected, Path(name) / "out"], capture_output=True)
                self.assertNotEqual(result.returncode, 0, rejected)
                self.assertFalse((Path(name) / "out").exists())

    def test_broker_units_log_to_the_journal_and_outlive_a_slow_start(self):
        config = (ROOT / "src/config.rs").read_text()
        probe = int(re.search(r"probe_timeout_ms: ([\d_]+),", config)[1].replace("_", "")) / 1000
        units = list((ROOT / "deploy/broker").glob("*@.service"))
        self.assertEqual(len(units), 4)
        for unit in units:
            text = unit.read_text()
            # Standard input is the caller's socket, which the other streams would inherit.
            self.assertIn("StandardInput=socket\nStandardOutput=journal\nStandardError=journal\n", text)
            runtime = int(text.split("RuntimeMaxSec=")[1].split("s")[0])
            self.assertGreaterEqual(runtime, 2 * probe)

    def test_adapter_prefers_the_readable_title(self):
        spec = importlib.util.spec_from_file_location("notify", ROOT / "tools/notify.py")
        adapter = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(adapter)
        payload = {"host": "site", "event": {"rule": "some_rule", "severity": "info"}, "message": "text"}
        self.assertEqual(adapter.message(payload)[0], "NUT Guardian site some_rule")
        self.assertEqual(adapter.message(dict(payload, title="site: Readable"))[0], "site: Readable")

    def test_qualification_profiles_render_and_validate(self):
        with tempfile.TemporaryDirectory() as name:
            for kind, mode, live in (("observation", "dry_run", "simulated"), ("armed", "host_shutdown", "live")):
                text = subprocess.check_output(
                    [ROOT / "tools/qualification-profile.py", kind, "--adapter", "/usr/bin/true",
                     "--pushover", "/a/pushover.json", "--email-env", "/a/email.env"], text=True)
                self.assertNotIn("/opt/fixture/notify.py", text)
                path = Path(name) / f"{kind}.toml"
                path.write_text(text)
                subprocess.run([BINARY, "--config", path, "validate"], check=True, capture_output=True)
                profile = tomllib.loads(text)
                self.assertEqual((profile["mode"], profile["capabilities"]["host_shutdown"]), (mode, live))

    def test_shipped_examples_are_valid_unarmed_profiles(self):
        for path in sorted((ROOT / "config").glob("*.toml")):
            with self.subTest(path=path.name):
                subprocess.run([BINARY, "--config", path, "validate", "--initial"], check=True, capture_output=True)

    def test_trial_uses_a_separate_fixed_socket_and_no_poweroff_executable(self):
        trial = (ROOT / "deploy/broker/nut-guardian-broker-trial@.service").read_text()
        socket = (ROOT / "deploy/broker/nut-guardian-broker-trial.socket").read_text()
        self.assertIn("broker-serve trial", trial)
        self.assertIn("StandardInput=socket", trial)
        self.assertNotIn("poweroff", trial)
        self.assertIn("ListenStream=/run/nut-guardian-broker/trial.sock", socket)
        self.assertIn("SocketMode=0660", socket)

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
            self.assertNotIn(b"sound=", urlopen.call_args.args[0].data)
            payload["event"]["severity"] = "warning"
            self.assertTrue(adapter.deliver("pushover", dict.fromkeys(adapter.PUSH_KEYS, "fake"), payload))
            self.assertIn(b"priority=0", urlopen.call_args.args[0].data)
            with self.assertRaises(ValueError):
                adapter.deliver("pushover", {}, payload, priority=2)


if __name__ == "__main__":
    unittest.main()
