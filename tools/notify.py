#!/usr/bin/env python3
"""Optional JSON stdin notification adapter for Pushover and PythonEmailNotify."""
import argparse
import json
import os
from pathlib import Path
import re
import stat
import sys
from urllib.parse import urlencode
from urllib.request import Request, urlopen

MAX_CONTEXT = 128 * 1024
EMAIL_KEYS = ("OBTUSE_SMTP_SERVER", "OBTUSE_SMTP_PORT", "OBTUSE_EMAIL_USERNAME",
              "OBTUSE_EMAIL_PASSWORD", "OBTUSE_EMAIL_DEFAULT_RECIPIENT")
PUSH_KEYS = ("NOTIFY_PUSHOVER_APP_TOKEN", "NOTIFY_PUSHOVER_MALACHI_USER_KEY")
LINE = re.compile(r"""(?:export\s+)?([A-Z][A-Z_0-9]*)\s*=\s*(?:"([^"\r\n]*)"|'([^'\r\n]*)'|([^\s#]+))\s*(?:\#.*)?""")


def private_file(path):
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(descriptor, "r", encoding="utf-8") as stream:
        meta = os.fstat(stream.fileno())
        if not stat.S_ISREG(meta.st_mode) or meta.st_uid != os.geteuid() or meta.st_mode & 0o077:
            raise ValueError("credential file is not private")
        data = stream.read(32769)
    if len(data) > 32768:
        raise ValueError("credential file is too large")
    return data


def credentials(path, keys):
    data = private_file(path)
    if data.lstrip().startswith("{"):
        decoded = json.loads(data)
        if keys == PUSH_KEYS and "pushover" in decoded:
            return dict(zip(keys, (decoded["pushover"]["token"], decoded["pushover"]["user"])))
        return {key: decoded[key] for key in keys}
    result = {}
    for line in data.splitlines():
        match = LINE.fullmatch(line.strip())
        if match and match.group(1) in keys:
            result[match.group(1)] = next(value for value in match.groups()[1:] if value is not None)
    if set(result) != set(keys):
        raise ValueError("credential file lacks required literal keys")
    return result


def message(payload):
    event = payload["event"]
    title = f'NUT Guardian {payload["host"]} {event["rule"]}'
    body = payload["message"]
    if not isinstance(body, str):
        raise ValueError("invalid message")
    return title, body, event["severity"]


def deliver(channel, values, payload):
    title, body, severity = message(payload)
    if channel == "email":
        from python_email_notify import EmailSender
        sender = EmailSender(smtp_server=values[EMAIL_KEYS[0]], port=int(values[EMAIL_KEYS[1]]),
                             login=values[EMAIL_KEYS[2]], password=values[EMAIL_KEYS[3]],
                             default_recipient=values[EMAIL_KEYS[4]])
        return bool(sender.sendEmail(title, body))
    priority = 1 if severity == "critical" else 0
    data = urlencode({"token": values[PUSH_KEYS[0]], "user": values[PUSH_KEYS[1]],
                      "title": title[:250], "message": body[:1024], "priority": priority}).encode()
    with urlopen(Request("https://api.pushover.net/1/messages.json", data=data), timeout=6) as response:
        return json.loads(response.read(8192))["status"] == 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("channel", choices=("email", "pushover"))
    parser.add_argument("--credentials", type=Path, required=True)
    args = parser.parse_args()
    try:
        raw = sys.stdin.buffer.read(MAX_CONTEXT + 1)
        if len(raw) > MAX_CONTEXT:
            return 1
        payload = json.loads(raw)
        if payload["version"] != 1:
            return 1
        values = credentials(args.credentials, EMAIL_KEYS if args.channel == "email" else PUSH_KEYS)
        return 0 if deliver(args.channel, values, payload) else 1
    except Exception:
        # A provider response can contain request details. Emit no credentials or transport payload.
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
