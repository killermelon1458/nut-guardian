#!/usr/bin/env python3
"""Render the synthetic armed test profile for the disposable qualification guest."""
import argparse
from pathlib import Path

FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/armed-user.toml"


def render(kind, adapter, pushover, email_env):
    text = FIXTURE.read_text()
    changes = [("/opt/fixture/notify.py", adapter), ("/opt/fixture/pushover.json", pushover),
               ("/opt/fixture/email.env", email_env)]
    if kind == "observation":
        changes += [('mode = "host_shutdown"', 'mode = "dry_run"'), ("arm = true", "arm = false"),
                    ('host_shutdown = "live"', 'host_shutdown = "simulated"')]
    for old, new in changes:
        if old not in text:
            raise SystemExit(f"fixture no longer contains {old}")
        text = text.replace(old, new)
    return text


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("observation", "armed"))
    parser.add_argument("--adapter", required=True)
    parser.add_argument("--pushover", required=True)
    parser.add_argument("--email-env", required=True)
    args = parser.parse_args()
    print(render(args.kind, args.adapter, args.pushover, args.email_env), end="")
