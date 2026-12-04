#!/usr/bin/env python3
"""Black-box adversarial scenarios for the NUT Guardian daemon.

Everything runs in a private temporary directory against a fake NUT server on
an ephemeral loopback port. Modes are dry_run, or host_shutdown with
shutdown.arm = false (the executor returns "shutdown unarmed" before any helper
is considered). Every daemon additionally runs under `setpriv --no-new-privs`.
The installed service, its files and the real NUT server are never contacted.
"""
import argparse
import json
import os
import re
import shutil
import signal
import socket
import socketserver
import subprocess
import tempfile
import threading
import time
from pathlib import Path

UPS = "apc550"
BASE_VARS = {
    "battery.charge": "100",
    "battery.runtime": "5468",
    "battery.voltage": "13.6",
    "device.model": "Back-UPS ES 550G",
    "input.voltage": "120.0",
    "ups.load": "7",
    "ups.beeper.status": "enabled",
}


def boot_ms():
    return int(time.clock_gettime(time.CLOCK_BOOTTIME) * 1000)


class FakeNut:
    """Scriptable NUT server. `mode` is one of status, stale, contradictory,
    garbage, hang, close; `fragment` sends responses one byte at a time."""

    def __init__(self):
        self.mode = "status"
        self.status = "OL"
        self.fragment = False
        self.requests = 0
        outer = self

        class Handler(socketserver.StreamRequestHandler):
            def handle(self):
                while True:
                    try:
                        line = self.rfile.readline()
                    except OSError:
                        return
                    if not line:
                        return
                    request = line.decode(errors="replace").strip()
                    outer.requests += 1
                    reply = outer.reply(request)
                    if reply is None:
                        time.sleep(30)
                        return
                    if reply == b"":
                        return
                    try:
                        if outer.fragment:
                            for i in range(len(reply)):
                                self.wfile.write(reply[i:i + 1])
                                self.wfile.flush()
                                time.sleep(0.0005)
                        else:
                            self.wfile.write(reply)
                    except OSError:
                        return

        class Server(socketserver.ThreadingTCPServer):
            daemon_threads = True
            allow_reuse_address = True

        self.server = Server(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def reply(self, request):
        if request != f"LIST VAR {UPS}":
            return b"ERR INVALID-ARGUMENT\n"
        if self.mode == "stale":
            return b"ERR DATA-STALE\n"
        if self.mode == "hang":
            return None
        if self.mode == "close":
            return b""
        if self.mode == "garbage":
            return b"BEGIN LIST VAR apc550\nVAR apc550 ups.status \"OB\nEND\n\x00\xff\n"
        status = "OL OB" if self.mode == "contradictory" else self.status
        rows = dict(BASE_VARS, **{"ups.status": status})
        body = "".join(f'VAR {UPS} {k} "{v}"\n' for k, v in sorted(rows.items()))
        return f"BEGIN LIST VAR {UPS}\n{body}END LIST VAR {UPS}\n".encode()

    def set(self, mode="status", status=None):
        self.mode = mode
        if status is not None:
            self.status = status

    def close(self):
        self.server.shutdown()
        self.server.server_close()


class Daemon:
    def __init__(self, root, binary, config_text, env=None, stdout_fd=None):
        self.root = Path(root)
        self.binary = binary
        self.env = dict(os.environ, **(env or {}))
        self.stdout_fd = stdout_fd
        for name in ("state", "runtime", "logs"):
            (self.root / name).mkdir(mode=0o700, exist_ok=True)
        self.config = self.root / "guardian.toml"
        self.config.write_text(config_text)
        self.config.chmod(0o600)
        self.lines = []  # (arrival_boot_ms, record)
        self.process = None

    def argv(self):
        return [
            "/usr/bin/setpriv", "--no-new-privs", self.binary,
            "--config", str(self.config),
            "--state", str(self.root / "state"),
            "--runtime", str(self.root / "runtime"),
            "--logs", str(self.root / "logs"),
            "run",
        ]

    def start(self):
        stdout = self.stdout_fd if self.stdout_fd is not None else subprocess.PIPE
        self.process = subprocess.Popen(
            self.argv(), stdout=stdout, stderr=subprocess.DEVNULL, env=self.env
        )
        if self.stdout_fd is None:
            proc = self.process

            def read():
                for raw in proc.stdout:
                    arrival = boot_ms()
                    try:
                        self.lines.append((arrival, json.loads(raw)))
                    except ValueError:
                        self.lines.append((arrival, {"raw": raw.decode(errors="replace")}))

            threading.Thread(target=read, daemon=True).start()
        return self

    def kill(self, sig=signal.SIGKILL):
        if self.process and self.process.poll() is None:
            self.process.send_signal(sig)
            self.process.wait(timeout=10)

    def events(self, name=None):
        return [(t, r) for t, r in self.lines if name is None or r.get("event") == name]

    def state(self):
        return json.loads((self.root / "state" / "state.json").read_text())

    def status(self):
        return json.loads((self.root / "runtime" / "status.json").read_text())


def make_config(profile_text, port, mode="dry_run", extra="", replace=()):
    text = profile_text.replace('server = "127.0.0.1:3493"', f'server = "127.0.0.1:{port}"')
    text = text.replace('mode = "dry_run"', f'mode = "{mode}"')
    for old, new in replace:
        assert old in text, old
        text = text.replace(old, new)
    return text + "\n" + extra


def wait_for(predicate, timeout, step=0.1):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        value = predicate()
        if value:
            return value
        time.sleep(step)
    return None


class Scenario:
    def __init__(self, args, name):
        self.args = args
        self.name = name
        self.tmp = Path(tempfile.mkdtemp(prefix=f"guardian-audit-{name}-"))
        os.chmod(self.tmp, 0o700)
        self.nut = FakeNut()
        self.daemons = []
        self.profile = Path(args.profile).read_text()

    def daemon(self, config, sub="d", **kw):
        root = self.tmp / sub
        root.mkdir(exist_ok=True, mode=0o700)
        d = Daemon(root, self.args.binary, config, **kw)
        self.daemons.append(d)
        return d

    def finish(self, result):
        for d in self.daemons:
            d.kill()
        self.nut.close()
        out = Path(self.args.results) / self.name
        if out.exists():
            shutil.rmtree(out)
        out.mkdir(parents=True)
        for i, d in enumerate(self.daemons):
            with open(out / f"daemon{i}-stdout.jsonl", "w") as handle:
                for arrival, record in d.lines:
                    handle.write(json.dumps({"arrival_boot_ms": arrival, "record": record}) + "\n")
            for log in (d.root / "logs").glob("*"):
                shutil.copy(log, out / f"daemon{i}-{log.name}")
            state = d.root / "state" / "state.json"
            if state.exists():
                shutil.copy(state, out / f"daemon{i}-state.json")
        (out / "result.json").write_text(json.dumps(result, indent=2))
        shutil.rmtree(self.tmp, ignore_errors=True)
        return result


def commit_delay(d, t0):
    commits = d.events("shutdown_committed")
    if not commits:
        return None
    arrival, record = commits[0]
    return {"record_boot_ms_minus_t0": record["boot_ms"] - t0, "arrival_minus_t0": arrival - t0,
            "rule": record.get("rule")}


# ---------------------------------------------------------------- scenarios

def s_restart_storm(args):
    """Shutdown deadline across repeated SIGKILL restarts (same boot)."""
    s = Scenario(args, "restart_storm_deadline")
    d = s.daemon(make_config(s.profile, s.nut.port)).start()
    time.sleep(5)
    s.nut.set(status="OB")
    t0 = boot_ms()
    for at in (8, 14, 20, 26):
        time.sleep(max(0, t0 / 1000 + at - boot_ms() / 1000))
        d.kill()
        d.start()
    wait_for(lambda: d.events("shutdown_committed"), 15)
    delay = commit_delay(d, t0)
    ok = delay is not None and 29_000 <= delay["record_boot_ms_minus_t0"] <= 34_000
    return s.finish({"guarantee": "deadline preserved across 4 SIGKILL restarts", "commit": delay,
                     "held": ok})


def s_new_boot_recommit(args):
    """C1 in the real daemon: live (unarmed) commit, power returns, then each
    simulated new boot (boot_id differs) commits again on healthy power."""
    s = Scenario(args, "new_boot_recommit")
    cfg = make_config(s.profile, s.nut.port, mode="host_shutdown")
    d = s.daemon(cfg).start()
    time.sleep(3)
    s.nut.set(status="OB")
    wait_for(lambda: d.events("shutdown_committed"), 40)
    first = len(d.events("shutdown_committed"))
    s.nut.set(status="OL")
    time.sleep(8)
    d.kill(signal.SIGTERM)
    boots = []
    for boot in range(2, 5):
        state_file = d.root / "state" / "state.json"
        state = json.loads(state_file.read_text())
        state["boot_id"] = f"00000000-0000-4000-8000-00000000000{boot}"
        state_file.write_text(json.dumps(state))
        before = len(d.events("shutdown_committed"))
        d.start()
        time.sleep(8)
        d.kill(signal.SIGTERM)
        after = d.events("shutdown_committed")[before:]
        results = [r for _, r in d.events("action_result") if "shutdown" in str(r.get("detail"))]
        boots.append({"commits_on_healthy_OL": len(after),
                      "rules": [r.get("rule") for _, r in after],
                      "persisted_outage_ms": d.state().get("outage_ms"),
                      "persisted_committed": d.state().get("committed")})
    held = all(b["commits_on_healthy_OL"] == 0 for b in boots)
    return s.finish({"guarantee": "a reboot on restored utility power does not commit a new shutdown",
                     "initial_commits": first, "boots": boots, "held": held})


def s_committed_no_retry(args):
    """C2: live (unarmed) commitment fails; never retried, also after restart."""
    s = Scenario(args, "committed_no_retry")
    d = s.daemon(make_config(s.profile, s.nut.port, mode="host_shutdown")).start()
    time.sleep(3)
    s.nut.set(status="OB LB")
    time.sleep(20)
    d.kill()
    d.start()
    time.sleep(12)
    dispatched = [r for _, r in d.events("action_dispatched")
                  if r.get("action") in ("emergency", "graceful", "commit")]
    failures = [r.get("detail") for _, r in d.events("action_result")
                if r.get("action") in ("emergency", "graceful", "commit")]
    status = d.status()
    return s.finish({"guarantee": "a failed or interrupted shutdown request is retried while on battery",
                     "shutdown_dispatches_over_32s_and_restart": len(dispatched),
                     "results": failures, "phase_after_restart": status.get("phase"),
                     "held": len(dispatched) > 1})


def s_fsync_stall(args):
    """C5: a slow durable state write delays the shutdown request."""
    s = Scenario(args, "fsync_stall")
    trigger = s.tmp / "stall-now"
    env = {"LD_PRELOAD": args.shim, "AUDIT_FSYNC_TRIGGER": str(trigger),
           "AUDIT_FSYNC_DELAY_MS": "8000"}
    d = s.daemon(make_config(s.profile, s.nut.port), env=env).start()
    time.sleep(4)
    s.nut.set(status="OB")
    t0 = boot_ms()
    time.sleep(27)
    trigger.touch()
    wait_for(lambda: d.events("shutdown_committed"), 25)
    delay = commit_delay(d, t0)
    held = delay is not None and delay["arrival_minus_t0"] <= 34_000
    return s.finish({"guarantee": "shutdown request is not delayed by slow persistence",
                     "fsync_delay_ms": 8000, "commit": delay, "held": held})


def s_journal_stall(args):
    """Stalled journal (stdout pipe full): protection proceeds; file audit stalls."""
    s = Scenario(args, "journal_stall")
    read_end, write_end = os.pipe()
    os.set_blocking(write_end, False)
    try:
        while True:
            os.write(write_end, b"x" * 4096)
    except BlockingIOError:
        pass
    os.set_blocking(write_end, True)
    d = s.daemon(make_config(s.profile, s.nut.port), stdout_fd=write_end).start()
    os.close(write_end)
    time.sleep(4)
    s.nut.set(status="OB")
    t0 = boot_ms()
    committed = wait_for(lambda: (d.root / "state" / "state.json").exists() and d.state().get("committed"), 45)
    committed_at = boot_ms() - t0 if committed else None
    phase = d.status().get("phase")
    events_file = d.root / "logs" / "events.jsonl"
    file_events = events_file.read_text().count("\n") if events_file.exists() else 0
    d.kill()
    os.close(read_end)
    return s.finish({"guarantee": "a stalled journal does not delay protection",
                     "state_committed_after_ms": committed_at, "phase": phase,
                     "events_jsonl_records_while_stalled": file_events,
                     "held": committed_at is not None and committed_at <= 34_000,
                     "side_effect": "file audit (events/text/telemetry) also stalls: single logging thread"})


def s_slow_notification(args):
    """Slow and failing notifications do not delay the shutdown deadline.
    Also shows a dry-run notification really spawns its command."""
    s = Scenario(args, "slow_notification")
    marker = "sleep 301.4242"
    extra = f"""
[actions.slow_notify]
kind = "notify"
retries = 3
command = {{ argv = ["/bin/sh", "-c", "{marker}"], timeout_ms = 120000 }}
"""
    cfg = make_config(s.profile, s.nut.port, extra=extra, replace=[
        ('actions = ["loss_message"]', 'actions = ["loss_message", "slow_notify"]'),
        ('actions = ["comms_warning"]', 'actions = ["comms_warning", "slow_notify"]'),
    ])
    d = s.daemon(cfg).start()
    time.sleep(4)
    s.nut.set(status="OB")
    t0 = boot_ms()
    wait_for(lambda: d.events("shutdown_committed"), 45)
    spawned = subprocess.run(["/usr/bin/pgrep", "-f", marker], capture_output=True).returncode == 0
    delay = commit_delay(d, t0)
    d.kill()
    subprocess.run(["/usr/bin/pkill", "-KILL", "-f", marker])
    return s.finish({"guarantee": "slow notifications do not delay protective actions",
                     "commit": delay, "dry_run_notification_process_spawned": spawned,
                     "held": delay is not None and delay["record_boot_ms_minus_t0"] <= 34_000})


def s_protocol(args):
    """Malformed, stale, fragmented, contradictory and silent NUT responses."""
    rows = {}
    for mode in ("fragmented", "contradictory", "stale", "garbage", "hang", "close"):
        s = Scenario(args, f"protocol_{mode}")
        d = s.daemon(make_config(s.profile, s.nut.port)).start()
        time.sleep(3)
        s.nut.fragment = mode == "fragmented"
        s.nut.set(status="OB")
        t0 = boot_ms()
        if mode != "fragmented":
            time.sleep(4)
            s.nut.set(mode=mode)
            t0 = boot_ms()
        status_ages = []

        def probe():
            try:
                status_ages.append(boot_ms() - d.status()["boot_ms"])
            except (OSError, ValueError, KeyError):
                pass
            return d.events("shutdown_committed")

        wait_for(probe, 40, step=0.5)
        delay = commit_delay(d, t0)
        limit = 34_000 if mode == "fragmented" else 16_000
        rows[mode] = s.finish({
            "commit": delay,
            "expected": "outage rule at 30 s" if mode == "fragmented" else "comms_lost_on_battery about 10 s after degradation",
            "max_status_age_ms": max(status_ages) if status_ages else None,
            "held": delay is not None and delay["record_boot_ms_minus_t0"] <= limit})
    return rows


def s_corrupt_state(args):
    """C4: corrupt state after an outage began discards last confirmed power
    and the outage clock; communication loss on battery no longer shuts down."""
    rows = {}
    for variant in ("intact", "corrupt", "deleted"):
        s = Scenario(args, f"state_{variant}")
        d = s.daemon(make_config(s.profile, s.nut.port)).start()
        time.sleep(3)
        s.nut.set(status="OB")
        time.sleep(6)
        d.kill()
        state_file = d.root / "state" / "state.json"
        if variant == "corrupt":
            data = state_file.read_bytes()
            state_file.write_bytes(data[: len(data) // 2])
        elif variant == "deleted":
            state_file.unlink()
        s.nut.set(mode="stale")
        t0 = boot_ms()
        d.start()
        wait_for(lambda: d.events("shutdown_committed"), 30)
        delay = commit_delay(d, t0)
        warnings = [r.get("event") for _, r in d.lines if r.get("event") in ("state_unavailable",)]
        rows[variant] = s.finish({
            "guarantee": "communication loss after a confirmed outage still leads to shutdown after restart",
            "commit_after_restart": delay, "startup_warnings": warnings,
            "held": delay is not None})
    return rows


def s_hung_preparation_hook(args):
    """Hung critical preparation hook with hook priority: commitment stays
    bounded and the hook's process group is killed at commitment."""
    s = Scenario(args, "hung_preparation_hook")
    marker = "sleep 302.5151"
    extra = f"""
[hooks.hang]
workload = "audit"
critical = true
command = {{ argv = ["/bin/sh", "-c", "{marker}"], timeout_ms = 120000 }}
"""
    cfg = make_config(s.profile, s.nut.port, mode="host_shutdown", extra=extra, replace=[
        ('prepare = { kind = "prepare", shutdown_after_secs = 15 }',
         'prepare = { kind = "prepare", hooks = ["hang"], shutdown_after_secs = 15 }'),
        ("hook_priority = false", "hook_priority = true"),
    ])
    d = s.daemon(cfg).start()
    time.sleep(3)
    s.nut.set(status="OB")
    t0 = boot_ms()
    running = wait_for(lambda: subprocess.run(["/usr/bin/pgrep", "-f", marker],
                                              capture_output=True).returncode == 0, 25)
    wait_for(lambda: d.events("shutdown_committed"), 30)
    time.sleep(1)
    survivor = subprocess.run(["/usr/bin/pgrep", "-f", marker], capture_output=True).returncode == 0
    delay = commit_delay(d, t0)
    d.kill()
    subprocess.run(["/usr/bin/pkill", "-KILL", "-f", marker])
    return s.finish({"guarantee": "hung critical hook cannot extend the deadline; it is killed at commitment",
                     "hook_started": bool(running), "commit": delay, "hook_survived_commit": survivor,
                     "held": bool(running) and delay is not None and delay["record_boot_ms_minus_t0"] <= 34_000 and not survivor})


SCENARIOS = {
    "restart_storm": s_restart_storm,
    "new_boot": s_new_boot_recommit,
    "no_retry": s_committed_no_retry,
    "fsync": s_fsync_stall,
    "journal": s_journal_stall,
    "notify": s_slow_notification,
    "protocol": s_protocol,
    "state": s_corrupt_state,
    "hook": s_hung_preparation_hook,
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True)
    parser.add_argument("--shim", required=True)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--results", required=True)
    parser.add_argument("only", nargs="*")
    args = parser.parse_args()
    Path(args.results).mkdir(parents=True, exist_ok=True)
    names = args.only or list(SCENARIOS)
    lock = threading.Lock()
    summary = {}

    def run(name):
        result = SCENARIOS[name](args)
        with lock:
            summary[name] = result
            print(f"== {name}: {json.dumps(result)}", flush=True)

    threads = [threading.Thread(target=run, args=(n,)) for n in names]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    (Path(args.results) / "summary.json").write_text(json.dumps(summary, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
