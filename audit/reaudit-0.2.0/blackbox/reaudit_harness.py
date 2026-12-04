#!/usr/bin/env python3
"""NUT Guardian 0.2.0 re-audit: black-box daemon scenarios.

Reuses the preserved original harness (audit/blackbox/harness.py) for the fake NUT
server and daemon wrapper, unmodified. Every daemon runs from a private temporary
directory against a loopback fake NUT server under `setpriv --no-new-privs`, in
dry_run or in host_shutdown with shutdown.arm = false (the executor refuses before
any broker command). The installed service, its files and the real NUT server are
never contacted. A synthetic sd_notify socket captures READY/WATCHDOG datagrams.
"""
import argparse
import importlib.util
import json
import os
import signal
import socket
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ORIGINAL = HERE.parent.parent / "blackbox" / "harness.py"
spec = importlib.util.spec_from_file_location("original_harness", ORIGINAL)
H = importlib.util.module_from_spec(spec)
spec.loader.exec_module(H)
boot_ms, make_config, wait_for, commit_delay = H.boot_ms, H.make_config, H.wait_for, H.commit_delay

SHUTDOWN_ACTIONS = ("emergency", "graceful", "commit")


class Notify:
    """Synthetic systemd notify socket."""

    def __init__(self, path):
        self.path = str(path)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM)
        self.sock.bind(self.path)
        self.sock.settimeout(0.2)
        self.messages = []
        self.running = True
        threading.Thread(target=self.loop, daemon=True).start()

    def loop(self):
        while self.running:
            try:
                data = self.sock.recv(4096)
            except socket.timeout:
                continue
            except OSError:
                return
            self.messages.append((boot_ms(), data.decode(errors="replace")))

    def gaps(self, kind="WATCHDOG=1", since=0, until=None):
        times = [t for t, m in self.messages if kind in m and t >= since and (until is None or t <= until)]
        return max((b - a for a, b in zip(times, times[1:])), default=None), len(times)

    def close(self):
        self.running = False
        self.sock.close()


class ServiceDaemon(H.Daemon):
    """Runs `run-service SCOPE` with an explicit fallback profile."""

    def __init__(self, root, binary, config_text, fallback_text, scope="system", **kw):
        super().__init__(root, binary, config_text, **kw)
        self.fallback = self.root / "observation.toml"
        self.fallback.write_text(fallback_text)
        self.fallback.chmod(0o600)
        self.scope = scope

    def argv(self):
        argv = super().argv()
        argv = argv[:-1]
        index = argv.index("--config")
        argv[index + 2:index + 2] = ["--fallback-config", str(self.fallback)]
        return argv + ["run-service", self.scope]


def shutdown_dispatches(d, since_index=0):
    return [r for _, r in d.lines[since_index:] if r.get("event") == "action_dispatched"
            and r.get("action") in SHUTDOWN_ACTIONS]


def rewrite_boot(d, boot_id, drop_checkpoint=True):
    changed = []
    for name in ("state.json", "state.backup.json"):
        path = d.root / "state" / name
        if path.exists():
            state = json.loads(path.read_text())
            state["boot_id"] = boot_id
            path.write_text(json.dumps(state))
            changed.append(name)
    if drop_checkpoint:
        for name in ("safety.json", "status.json"):
            path = d.root / "runtime" / name
            if path.exists():
                path.unlink()
                changed.append("runtime/" + name)
    return changed


def fault_env(args, trigger, mode, delay_ms=None):
    env = {"LD_PRELOAD": args.fault_shim, "REAUDIT_FSYNC_TRIGGER": str(trigger), "REAUDIT_FSYNC_MODE": mode}
    if delay_ms:
        env["REAUDIT_FSYNC_DELAY_MS"] = str(delay_ms)
    return env


def durability(d):
    try:
        return d.status().get("durability")
    except (OSError, ValueError):
        return None


# ---------------------------------------------------------------- F-01

def s_true_new_boot(args):
    """F-01 with a real boot transition: both durable copies carry the other boot id and
    the tmpfs checkpoint is gone (what a reboot does). Utility, battery and no-telemetry
    continuations after the reboot."""
    s = H.Scenario(args, "reaudit_true_new_boot")
    cfg = make_config(s.profile, s.nut.port, mode="host_shutdown")
    d = s.daemon(cfg).start()
    time.sleep(3)
    s.nut.set(status="OB")
    wait_for(lambda: d.events("shutdown_committed"), 40)
    time.sleep(16)  # retries progress to terminal failure (unarmed)
    d.kill(signal.SIGTERM)
    boots = []
    for boot, status, mode, window in ((2, "OL", "status", 40), (3, "OL", "status", 40),
                                       (4, "OB", "status", 45), (5, None, "close", 40)):
        changed = rewrite_boot(d, f"00000000-0000-4000-8000-00000000000{boot}")
        s.nut.set(mode=mode, status=status or "OL")
        mark = len(d.lines)
        t0 = boot_ms()
        d.start()
        wait_for(lambda: shutdown_dispatches(d, mark), window)
        time.sleep(1)
        d.kill(signal.SIGTERM)
        commits = [(t, r) for t, r in d.lines[mark:] if r.get("event") == "shutdown_committed"]
        boots.append({"boot": boot, "telemetry": status or "unavailable", "files_changed": changed,
                      "commits": len(commits), "first_commit_s": round((commits[0][0] - t0) / 1000, 1) if commits else None,
                      "rule": commits[0][1].get("rule") if commits else None,
                      "previous_boot_recorded": bool(d.state().get("previous_boot")),
                      "warnings": sorted({r.get("event") for _, r in d.lines[mark:] if r.get("severity") in ("warning", "critical")})})
    held = (boots[0]["commits"] == 0 and boots[1]["commits"] == 0 and boots[2]["commits"] >= 1
            and 28 <= (boots[2]["first_commit_s"] or 0) <= 36 and boots[3]["commits"] == 0)
    return s.finish({"guarantee": "history never authorizes shutdown on a new boot; genuine outage on the new boot still does",
                     "boots": boots, "note": "boot 5 (no telemetry) shows no protection without unknown_power_shutdown_secs",
                     "held": held})


# ---------------------------------------------------------------- persistence

def s_durable_blocked(args):
    """Durable fsync blocked indefinitely from before the outage. Protection, telemetry and
    watchdog heartbeats must continue; durable generation must stay put."""
    s = H.Scenario(args, "reaudit_durable_blocked")
    trigger = s.tmp / "block"
    notify = Notify(s.tmp / "notify.sock")
    env = fault_env(args, trigger, "block")
    env.update({"NOTIFY_SOCKET": notify.path, "WATCHDOG_USEC": "20000000"})
    d = s.daemon(make_config(s.profile, s.nut.port, mode="host_shutdown"), env=env).start()
    time.sleep(4)
    before = durability(d)
    trigger.touch()
    time.sleep(1)
    s.nut.set(status="OB")
    t0 = boot_ms()
    wait_for(lambda: d.events("shutdown_committed"), 40)
    time.sleep(10)
    during = durability(d)
    gap, count = notify.gaps(since=t0)
    delay = commit_delay(d, t0)
    trigger.unlink()
    time.sleep(3)
    after = durability(d)
    notify.close()
    held = (delay is not None and delay["arrival_minus_t0"] <= 34_000 and gap is not None and gap <= 8_000
            and during and during["durable_generation"] < during["current_generation"])
    return s.finish({"guarantee": "indefinitely blocked durable sync delays neither protection nor watchdog",
                     "commit": delay, "watchdog_max_gap_ms": gap, "watchdog_pings": count,
                     "durability_before": before, "durability_blocked": during, "durability_after_release": after,
                     "ready_sent": any("READY=1" in m for _, m in notify.messages),
                     "held": bool(held)})


def s_durable_eio(args):
    """Durable writes fail with EIO: critical state_write_failed, protection continues."""
    s = H.Scenario(args, "reaudit_durable_eio")
    trigger = s.tmp / "eio"
    d = s.daemon(make_config(s.profile, s.nut.port, mode="host_shutdown"), env=fault_env(args, trigger, "eio")).start()
    time.sleep(4)
    trigger.touch()
    s.nut.set(status="OB")
    t0 = boot_ms()
    wait_for(lambda: d.events("shutdown_committed"), 40)
    time.sleep(3)
    failures = d.events("state_write_failed")
    delay = commit_delay(d, t0)
    held = delay is not None and delay["arrival_minus_t0"] <= 34_000 and failures and failures[0][1].get("severity") == "critical"
    return s.finish({"guarantee": "failing durable writes are reported and do not delay protection",
                     "commit": delay, "state_write_failed_events": len(failures),
                     "first_failure": failures[0][1] if failures else None, "durability": durability(d), "held": bool(held)})


def s_kill_during_async_persistence(args):
    """SIGKILL while durable writes are blocked; restart (still blocked) must resume from the
    newer tmpfs checkpoint and keep the original deadline."""
    s = H.Scenario(args, "reaudit_kill_during_persistence")
    trigger = s.tmp / "block"
    d = s.daemon(make_config(s.profile, s.nut.port, mode="host_shutdown"), env=fault_env(args, trigger, "block")).start()
    time.sleep(4)
    trigger.touch()
    s.nut.set(status="OB")
    t0 = boot_ms()
    time.sleep(20)
    gen_before_kill = durability(d)
    d.kill()
    d.start()
    wait_for(lambda: d.events("shutdown_committed"), 25)
    delay = commit_delay(d, t0)
    status = durability(d)
    trigger.unlink()
    held = delay is not None and 29_000 <= delay["record_boot_ms_minus_t0"] <= 34_000
    return s.finish({"guarantee": "deadline survives kill during asynchronous persistence (tmpfs checkpoint)",
                     "durability_at_kill": gen_before_kill, "durability_after_restart": status,
                     "commit": delay, "held": held})


def s_tmpfs_loss_with_stale_durable(args):
    """Two faults: durable sync blocked since before the outage AND the tmpfs checkpoint is lost
    with the process (e.g. runtime directory removed). Characterizes state rollback."""
    s = H.Scenario(args, "reaudit_tmpfs_loss_stale_durable")
    trigger = s.tmp / "block"
    d = s.daemon(make_config(s.profile, s.nut.port, mode="host_shutdown"), env=fault_env(args, trigger, "block")).start()
    time.sleep(4)
    trigger.touch()
    s.nut.set(status="OB")
    t0 = boot_ms()
    time.sleep(20)
    d.kill()
    (d.root / "runtime" / "safety.json").unlink()
    durable_outage = json.loads((d.root / "state" / "state.json").read_text()).get("outage_ms")
    d.start()
    wait_for(lambda: d.events("shutdown_committed"), 45)
    delay = commit_delay(d, t0)
    trigger.unlink()
    warnings = sorted({r.get("event") for _, r in d.events() if r.get("severity") in ("warning", "critical")})
    rolled_back = durable_outage is None
    return s.finish({"characterization": "stale durable state after tmpfs loss", "durable_outage_ms_at_restart": durable_outage,
                     "state_rolled_back": rolled_back, "commit": delay, "startup_warnings": warnings,
                     "deadline_extension_ms": (delay["record_boot_ms_minus_t0"] - 30_000) if delay else None,
                     "held": None})


def s_total_loss(args):
    """All durable copies and the checkpoint are lost mid-outage (marker kept), then telemetry
    disappears. Information limit: outage history cannot be reconstructed."""
    s = H.Scenario(args, "reaudit_total_loss")
    d = s.daemon(make_config(s.profile, s.nut.port, mode="host_shutdown")).start()
    time.sleep(4)
    s.nut.set(status="OB")
    t0 = boot_ms()
    time.sleep(12)
    d.kill()
    for name in ("state/state.json", "state/state.backup.json", "runtime/safety.json"):
        path = d.root / name
        if path.exists():
            path.unlink()
    marker = (d.root / "state" / "initialized").exists()
    s.nut.set(mode="close")
    mark = len(d.lines)
    d.start()
    time.sleep(40)
    commits = [r for _, r in d.lines[mark:] if r.get("event") == "shutdown_committed"]
    warnings = [(r.get("event"), r.get("severity"), r.get("detail")) for _, r in d.lines[mark:]
                if r.get("event") in ("state_unavailable",)]
    status = d.status()
    return s.finish({"characterization": "total safety-state loss followed by telemetry loss",
                     "initialized_marker_present": marker, "commits_within_40s": len(commits),
                     "warnings": warnings, "uncertain_start": status["state"].get("uncertain_start"),
                     "held": None})


def s_watchdog_hang(args):
    """A hung main loop (SIGSTOP) shortly before the deadline. Emulates systemd: after WatchdogSec
    (20 s) the process is killed and restarted after RestartSec (3 s). Measures the delay that a
    watchdog-detected hang adds, and that the restart does not lose protection."""
    s = H.Scenario(args, "reaudit_watchdog_hang")
    notify = Notify(s.tmp / "notify.sock")
    env = {"NOTIFY_SOCKET": notify.path, "WATCHDOG_USEC": "20000000"}
    d = s.daemon(make_config(s.profile, s.nut.port, mode="host_shutdown"), env=env).start()
    time.sleep(4)
    s.nut.set(status="OB")
    t0 = boot_ms()
    time.sleep(25)
    d.process.send_signal(signal.SIGSTOP)
    stopped = boot_ms()
    last_ping = max((t for t, m in notify.messages if "WATCHDOG=1" in m), default=None)
    time.sleep(20)  # WatchdogSec
    d.process.send_signal(signal.SIGKILL)
    d.process.wait()
    time.sleep(3)  # RestartSec
    d.start()
    wait_for(lambda: d.events("shutdown_committed"), 20)
    delay = commit_delay(d, t0)
    notify.close()
    return s.finish({"characterization": "watchdog-detected hang 5 s before deadline",
                     "hang_started_s": round((stopped - t0) / 1000, 1),
                     "last_ping_before_hang_s": round((last_ping - t0) / 1000, 1) if last_ping else None,
                     "commit": delay, "delay_beyond_deadline_ms": (delay["record_boot_ms_minus_t0"] - 30_000) if delay else None,
                     "held": None})


# ---------------------------------------------------------------- service profile fallback

def s_profile_fallback(args):
    """`run-service system` with an armed host_shutdown profile on a host without the broker
    (this host). The daemon must fall back to observation, visibly. Records what protection
    and alerting remain during an outage in fallback."""
    s = H.Scenario(args, "reaudit_profile_fallback")
    notify = Notify(s.tmp / "notify.sock")
    marker = s.tmp / "notified"
    live = make_config(s.profile, s.nut.port, mode="host_shutdown",
                       replace=(("arm = false", "arm = true"),))
    live = live.replace("[actions]\n", "[actions]\npage = { kind = \"notify\", command = { argv = [\"/usr/bin/touch\", \"%s\"], timeout_ms = 1000 } }\n" % marker)
    live = live.replace('actions = ["emergency"]', 'actions = ["emergency", "page"]')
    fallback = make_config(s.profile, s.nut.port)
    fallback = fallback.replace("[actions]\n", "[actions]\npage = { kind = \"notify\", command = { argv = [\"/usr/bin/touch\", \"%s\"], timeout_ms = 1000 } }\n" % marker)
    fallback = fallback.replace('actions = ["emergency"]', 'actions = ["emergency", "page"]')
    root = s.tmp / "svc"
    root.mkdir(mode=0o700)
    env = {"NOTIFY_SOCKET": notify.path, "WATCHDOG_USEC": "20000000"}
    d = ServiceDaemon(root, args.binary, live, fallback, scope="system", env=env)
    s.daemons.append(d)
    d.start()
    time.sleep(4)
    s.nut.set(status="OB LB")
    time.sleep(6)
    status = d.status()
    fallback_events = [(r.get("severity"), r.get("detail")) for _, r in d.events("profile_fallback")]
    simulated = [r.get("detail") for _, r in d.events("action_result") if r.get("action") in SHUTDOWN_ACTIONS]
    notify.close()
    return s.finish({"characterization": "live system profile rejected at service start",
                     "mode": status.get("mode"), "profile_fallback": status.get("profile_fallback"),
                     "fallback_events": fallback_events, "shutdown_results_during_OB_LB": simulated,
                     "operator_notification_sent": marker.exists(),
                     "ready_sent": any("READY=1" in m for _, m in notify.messages),
                     "state_root_used": sorted(str(p.relative_to(root)) for p in (root / "state").rglob("*.json")),
                     "held": None})


SCENARIOS = {
    "true_new_boot": s_true_new_boot,
    "durable_blocked": s_durable_blocked,
    "durable_eio": s_durable_eio,
    "kill_during_persistence": s_kill_during_async_persistence,
    "tmpfs_loss_stale_durable": s_tmpfs_loss_with_stale_durable,
    "total_loss": s_total_loss,
    "watchdog_hang": s_watchdog_hang,
    "profile_fallback": s_profile_fallback,
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True)
    parser.add_argument("--fault-shim", required=True)
    parser.add_argument("--profile", required=True)
    parser.add_argument("--results", required=True)
    parser.add_argument("only", nargs="*")
    args = parser.parse_args()
    args.shim = args.fault_shim
    Path(args.results).mkdir(parents=True, exist_ok=True)
    summary = {}
    names = args.only or list(SCENARIOS)
    lock = threading.Lock()

    def one(name):
        result = SCENARIOS[name](args)
        with lock:
            summary[name] = result
            print(f"== {name}: {json.dumps(result)}", flush=True)

    threads = [threading.Thread(target=one, args=(name,)) for name in names]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    (Path(args.results) / "summary.json").write_text(json.dumps(summary, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
