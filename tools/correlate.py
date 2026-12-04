#!/usr/bin/env python3
"""Passive UPS/host correlation. Does not open a USB device or set a control."""
import argparse
import glob
import json
import os
import socket
import subprocess
import time


def gpu():
    try:
        result = subprocess.run(
            ["nvidia-smi", "--query-gpu=power.draw,utilization.gpu",
             "--format=csv,noheader,nounits"], capture_output=True, text=True,
            timeout=2, check=True)
        return [[float(field.strip()) if field.strip().replace(".", "", 1).isdigit()
                 else None for field in row.split(",")] for row in result.stdout.splitlines()]
    except (OSError, subprocess.SubprocessError):
        return None


def cpu():
    with open("/proc/stat", encoding="ascii") as stream:
        fields = list(map(int, stream.readline().split()[1:9]))
    return sum(fields), fields[3] + fields[4]


def energy():
    result = {}
    for path in glob.glob("/sys/class/powercap/*/energy_uj"):
        try:
            with open(path, encoding="ascii") as stream:
                result[os.path.basename(os.path.dirname(path))] = int(stream.read())
        except (OSError, ValueError):
            pass
    return result or None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=3493)
    parser.add_argument("--ups", required=True)
    parser.add_argument("--interval", type=float, default=10)
    parser.add_argument("--samples", type=int, default=60)
    args = parser.parse_args()
    if not args.ups.isascii() or not args.ups.replace("-", "").replace("_", "").isalnum():
        parser.error("invalid UPS name")
    if args.interval < 2 or args.samples < 1:
        parser.error("interval must be >= 2 seconds and samples >= 1")
    conn = stream = None
    previous = cpu()
    keys = ("ups.load", "battery.runtime", "ups.status", "battery.voltage",
            "battery.charge", "input.voltage", "output.voltage", "ups.realpower")
    for index in range(args.samples):
        started = time.monotonic()
        row = {"time": time.time(), "nut": {}, "gpu_watts_and_util_pct": gpu(),
               "cpu_energy_uj": energy(), "load_average": os.getloadavg()}
        current = cpu()
        ticks = current[0] - previous[0]
        row["cpu_util_pct"] = 100 * (1 - (current[1] - previous[1]) / ticks) if ticks else None
        previous = current
        try:
            if conn is None:
                conn = socket.create_connection((args.server, args.port), timeout=2)
                stream = conn.makefile("rb")
            conn.sendall(f"LIST VAR {args.ups}\n".encode())
            for _ in range(512):
                line = stream.readline(8193).decode()
                if line.strip() == f"END LIST VAR {args.ups}":
                    break
                if not line or line.startswith("ERR ") or len(line) > 8192 or time.monotonic() - started > 4:
                    raise ValueError("incomplete NUT snapshot")
                fields = line.split(maxsplit=3)
                if len(fields) == 4 and fields[0:2] == ["VAR", args.ups] and fields[2] in keys:
                    row["nut"][fields[2]] = fields[3].strip().strip('"')
            else:
                raise ValueError("oversized NUT snapshot")
        except (OSError, ValueError) as error:
            row["nut"] = None
            row["nut_error"] = str(error)
            if stream:
                stream.close()
            if conn:
                conn.close()
            stream = conn = None
        print(json.dumps(row), flush=True)
        if index + 1 < args.samples:
            time.sleep(max(0, args.interval - (time.monotonic() - started)))


if __name__ == "__main__":
    main()
