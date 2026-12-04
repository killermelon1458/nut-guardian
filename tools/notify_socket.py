#!/usr/bin/env python3
"""Socket-activated provider endpoint. Service configuration owns all argv."""
import argparse
import json
import os
from pathlib import Path
import pwd
import socket
import struct
import subprocess

from notify import credential_bundle

LIMIT = 128 * 1024


def exchange(stream, channel, credential_path, adapter, allowed_uid):
    peer = stream.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i"))
    _, uid, _ = struct.unpack("3i", peer)
    if uid != allowed_uid:
        return False
    stream.settimeout(2)
    with stream.makefile("rb") as request:
        data = request.read(LIMIT + 1)
    if data == b"P":
        credential_bundle(credential_path, channel, "NOTIFY_GUARDIAN_EMAIL_ADDRESS" if channel == "email" else None)
        if channel == "email":
            from python_email_notify import EmailSender
            return callable(EmailSender)
        return adapter.is_file()
    if len(data) > LIMIT or not data.startswith(b"S"):
        return False
    payload = json.loads(data[1:])
    if not isinstance(payload, dict) or payload.get("version") != 1:
        return False
    argv = ["/usr/bin/python3", str(adapter), channel]
    argv.extend(["--credential-bundle", str(credential_path)])
    if channel == "email":
        argv.extend(["--recipient-env", "NOTIFY_GUARDIAN_EMAIL_ADDRESS"])
    # Armed system notifications do not use the observation-profile
    # simulated-decision action. Their normal templates remain unchanged.
    return subprocess.run(argv, input=data[1:], stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL, timeout=10, check=False).returncode == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("channel", choices=("pushover", "email"))
    parser.add_argument("credentials", type=Path, nargs="?")
    parser.add_argument("--adapter", type=Path, default=Path(__file__).with_name("notify.py"))
    args = parser.parse_args()
    with socket.socket(fileno=os.dup(0)) as stream:
        try:
            credential_path = args.credentials or Path(os.environ["CREDENTIALS_DIRECTORY"]) / "provider"
            accepted = exchange(stream, args.channel, credential_path, args.adapter,
                                pwd.getpwnam("nut-guardian").pw_uid)
        except (OSError, ValueError, ImportError, KeyError, subprocess.TimeoutExpired):
            accepted = False
        try:
            stream.sendall(b"Y" if accepted else b"N")
        except OSError:
            pass


if __name__ == "__main__":
    main()
