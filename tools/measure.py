#!/usr/bin/env python3
"""Sample the named daemon's RSS and CPU without altering its workload."""
import argparse
import json
import os
from pathlib import Path
import statistics
import time


def read_process(root):
    fields = (root / "stat").read_text().rsplit(")", 1)[1].split()
    memory = dict(line.split(":", 1) for line in (root / "status").read_text().splitlines())
    return int(fields[11]) + int(fields[12]), fields[19], int(memory["VmRSS"].split()[0]), int(memory["Threads"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pid", type=int)
    parser.add_argument("--seconds", type=int, default=120)
    args = parser.parse_args()
    if args.pid <= 0 or args.seconds < 10:
        parser.error("positive PID and at least ten seconds required")
    root = Path(f"/proc/{args.pid}")
    started = time.monotonic()
    initial = read_process(root)
    readings = [initial]
    for second in range(5, args.seconds, 5):
        time.sleep(max(0.0, started + second - time.monotonic()))
        readings.append(read_process(root))
    time.sleep(max(0.0, started + args.seconds - time.monotonic()))
    readings.append(read_process(root))
    elapsed = time.monotonic() - started
    if any(reading[1] != initial[1] for reading in readings):
        raise SystemExit("PID identity changed during measurement")
    ticks = readings[-1][0] - initial[0]
    print(json.dumps({"pid": args.pid, "samples": len(readings), "elapsed_secs": round(elapsed, 3),
                      "cpu_ticks": ticks, "clock_ticks_per_sec": os.sysconf("SC_CLK_TCK"),
                      "one_core_percent": round(100 * ticks / os.sysconf("SC_CLK_TCK") / elapsed, 4),
                      "rss_kib_median": statistics.median(r[2] for r in readings),
                      "rss_kib_max": max(r[2] for r in readings),
                      "threads": sorted({r[3] for r in readings})}, sort_keys=True))


if __name__ == "__main__":
    main()
