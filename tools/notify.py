#!/usr/bin/env python3
"""Optional JSON stdin notification adapter for Pushover and PythonEmailNotify."""
import argparse
from contextlib import redirect_stderr, redirect_stdout
import json
import os
from pathlib import Path
import re
import stat
import sys
from urllib.parse import urlencode
from urllib.request import Request, urlopen

MAX_CONTEXT = 128 * 1024
DEFAULT_PREFIX = "NUT_GUARDIAN"
EMAIL_FIELDS = ("SMTP_SERVER", "SMTP_PORT", "EMAIL_USERNAME", "EMAIL_PASSWORD", "EMAIL_DEFAULT_RECIPIENT")
PUSH_FIELDS = ("PUSHOVER_APP_TOKEN", "PUSHOVER_USER_KEY")


def prefixed(prefix, fields):
    return tuple(f"{prefix}_{field}" for field in fields)


# Canonical names. Source files may use another prefix through --env-prefix.
EMAIL_KEYS = prefixed(DEFAULT_PREFIX, EMAIL_FIELDS)
PUSH_KEYS = prefixed(DEFAULT_PREFIX, PUSH_FIELDS)
PROJECTED_RECIPIENT = f"{DEFAULT_PREFIX}_EMAIL_RECIPIENT"
ENV_PREFIX = re.compile(r"[A-Z][A-Z0-9_]{0,63}")
RECIPIENT_ENV = re.compile(r"[A-Z][A-Z0-9_]*_(?:EMAIL_ADDRESS|RECIPIENT)")
LINE = re.compile(r"""(?:export\s+)?([A-Z][A-Z_0-9]*)\s*=\s*(?:"([^"\r\n]*)"|'([^'\r\n]*)'|([^\s#]+))\s*(?:\#.*)?""")


def open_private(path):
    descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    meta = os.fstat(descriptor)
    if not stat.S_ISREG(meta.st_mode) or meta.st_uid != os.geteuid() or meta.st_mode & 0o077:
        os.close(descriptor)
        raise ValueError("credential file is not private")
    return descriptor


def private_file(path):
    with os.fdopen(open_private(path), "r", encoding="utf-8") as stream:
        data = stream.read(32769)
    if len(data) > 32768:
        raise ValueError("credential file is too large")
    return data


def credential_bundle(path, channel, recipient_env=None):
    directory = os.environ.get("CREDENTIALS_DIRECTORY")
    if directory and path == Path(directory) / "provider":
        descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        with os.fdopen(descriptor, "r", encoding="utf-8") as stream:
            metadata = os.fstat(stream.fileno())
            # PID 1 mounts a root-owned copy, granting its service identity
            # read access through the service credential group.
            if (not stat.S_ISREG(metadata.st_mode) or metadata.st_uid != 0
                    or stat.S_IMODE(metadata.st_mode) not in (0o400, 0o440)):
                raise ValueError("unsafe systemd credential projection")
            data = stream.read(32769)
    else:
        data = private_file(path)
    if len(data) > 32768:
        raise ValueError("credential bundle too large")
    values = json.loads(data)
    required = set(email_keys(recipient_env) if channel == "email" else PUSH_KEYS)
    if not isinstance(values, dict) or set(values) != required or any(
        not isinstance(value, str) or not value for value in values.values()
    ):
        raise ValueError("invalid credential bundle")
    return values


def credentials(path, channel, prefix=DEFAULT_PREFIX):
    """Read one private file and return its values under the canonical names."""
    canonical = EMAIL_KEYS if channel == "email" else PUSH_KEYS
    keys = prefixed(prefix, EMAIL_FIELDS if channel == "email" else PUSH_FIELDS)
    data = private_file(path)
    if data.lstrip().startswith("{"):
        decoded = json.loads(data)
        if channel == "pushover" and "pushover" in decoded:
            return dict(zip(canonical, (decoded["pushover"]["token"], decoded["pushover"]["user"])))
        return {name: decoded[key] for name, key in zip(canonical, keys)}
    result = {}
    for line in data.splitlines():
        match = LINE.fullmatch(line.strip())
        if match and match.group(1) in keys:
            result[match.group(1)] = next(value for value in match.groups()[1:] if value is not None)
    if set(result) != set(keys):
        raise ValueError("credential file lacks required literal keys")
    return {name: result[key] for name, key in zip(canonical, keys)}


def source_email_environment(path, simulated_decision, recipient_env, prefix, project=False):
    # Bash reads the already validated file descriptor. Standard input still
    # carries Guardian's event. Shell and library output must stay private.
    descriptor = open_private(path)
    os.set_inheritable(descriptor, True)
    fields = " ".join(f'"${{{key}:?}}"' for key in (*prefixed(prefix, EMAIL_FIELDS[:-1]),
                                                      recipient_env or f"{prefix}_{EMAIL_FIELDS[-1]}"))
    os.execve("/bin/bash", [
        "/bin/bash", "--noprofile", "--norc", "-c",
        'exec 2>/dev/null; source "$1" >/dev/null || exit 1; '
        'credential_fd=${1##*/}; exec {credential_fd}<&-; '
        f'''exec 3< <(printf '%s\\0' {fields}); '''
        'shift; adapter=$1; shift; exec -c /usr/bin/python3 "$adapter" email --email-descriptor 3 "$@"',
        "guardian-email", f"/dev/fd/{descriptor}", str(Path(__file__).resolve()),
        *(["--simulated-decision"] if simulated_decision else []),
        *(["--recipient-env", recipient_env] if recipient_env else []),
        *(["--project-credentials"] if project else []),
    ], {"PATH": "/usr/bin:/bin", "HOME": str(Path.home())})


def message(payload):
    event = payload["event"]
    title = payload.get("title") or f'NUT Guardian {payload["host"]} {event["rule"]}'
    body = payload["message"]
    if not isinstance(body, str) or not isinstance(title, str):
        raise ValueError("invalid message")
    return title, body, event["severity"]


def email_keys(recipient_env):
    return (*EMAIL_KEYS[:-1], recipient_env or EMAIL_KEYS[-1])


def deliver(channel, values, payload, recipient_env=None, *, priority=None, sound=None,
            provider_failure_sound=None):
    title, body, severity = message(payload)
    if channel == "email":
        os.environ["PYTHON_EMAIL_NOTIFY_ENABLE_LOGGING"] = "0"
        os.environ.pop("PYTHON_EMAIL_NOTIFY_LOG_DIR", None)
        with open(os.devnull, "w") as sink, redirect_stdout(sink), redirect_stderr(sink):
            from python_email_notify import EmailSender
            sender = EmailSender(smtp_server=values[EMAIL_KEYS[0]], port=int(values[EMAIL_KEYS[1]]),
                                 login=values[EMAIL_KEYS[2]], password=values[EMAIL_KEYS[3]],
                                 default_recipient=values.get(EMAIL_KEYS[4]))
            if recipient_env:
                return bool(sender.sendEmail(title, body, recipient=values[recipient_env]))
            return bool(sender.sendEmail(title, body))
    if priority is None:
        priority = 1 if severity == "critical" else 0
    if priority not in (0, 1):
        raise ValueError("unsupported Pushover priority")
    if provider_failure_sound and payload["event"]["rule"].split(":")[0] in (
            "pushover_unavailable", "email_unavailable", "notifications_unavailable"):
        sound = provider_failure_sound
    fields = {"token": values[PUSH_KEYS[0]], "user": values[PUSH_KEYS[1]],
              "title": title[:250], "message": body[:1024], "priority": priority}
    if sound:
        fields["sound"] = sound
    data = urlencode(fields).encode()
    with urlopen(Request("https://api.pushover.net/1/messages.json", data=data), timeout=6) as response:
        return json.loads(response.read(8192))["status"] == 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("channel", choices=("email", "pushover"))
    sources = parser.add_mutually_exclusive_group(required=True)
    sources.add_argument("--credentials", type=Path)
    sources.add_argument("--credential-bundle", type=Path, help="private JSON projected by the source owner")
    sources.add_argument("--shell-env", type=Path, help="source the trusted email export file")
    sources.add_argument("--email-descriptor", type=int, help=argparse.SUPPRESS)
    parser.add_argument("--recipient-env", help="email recipient variable in the trusted Bash export file")
    parser.add_argument("--env-prefix", default=DEFAULT_PREFIX,
                        help="prefix of the credential names in the source file (default: %(default)s)")
    parser.add_argument("--priority", type=int, choices=(0, 1), help="override Pushover priority")
    parser.add_argument("--sound", help="Pushover sound ID")
    parser.add_argument("--provider-failure-sound", help="override sound for provider availability faults")
    parser.add_argument("--simulated-decision", action="store_true",
                        help="label the current simulated shutdown decision")
    parser.add_argument("--project-credentials", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.channel != "pushover" and any(value is not None for value in
                                          (args.priority, args.sound, args.provider_failure_sound)):
        parser.error("priority and sound options require pushover")
    try:
        if not ENV_PREFIX.fullmatch(args.env_prefix):
            return 1
        if args.recipient_env and (args.channel != "email" or args.credentials
                                   or not RECIPIENT_ENV.fullmatch(args.recipient_env)):
            return 1
        if args.shell_env or args.email_descriptor is not None:
            if args.channel != "email":
                return 1
            if args.shell_env:
                source_email_environment(args.shell_env, args.simulated_decision, args.recipient_env,
                                         args.env_prefix, args.project_credentials)
        if args.email_descriptor is not None:
            with os.fdopen(args.email_descriptor, "rb") as stream:
                fields = stream.read(32769).split(b"\0")
            if (len(fields) != len(EMAIL_KEYS) + 1 or fields[-1]
                    or any(not value for value in fields[:-1])):
                return 1
            values = dict(zip(email_keys(args.recipient_env), (field.decode() for field in fields[:-1])))
        elif args.credential_bundle:
            values = credential_bundle(args.credential_bundle, args.channel, args.recipient_env)
        else:
            values = credentials(args.credentials, args.channel, args.env_prefix)
        if args.project_credentials:
            if not stat.S_ISFIFO(os.fstat(sys.stdout.fileno()).st_mode):
                return 1
            # This mode is used exclusively as the producer of a root-owned
            # runtime credential transfer. Never run it in a diagnostic shell.
            if args.recipient_env:
                values[PROJECTED_RECIPIENT] = values.pop(args.recipient_env)
            json.dump(values, sys.stdout)
            return 0
        raw = sys.stdin.buffer.read(MAX_CONTEXT + 1)
        if len(raw) > MAX_CONTEXT:
            return 1
        payload = json.loads(raw)
        if payload["version"] != 1:
            return 1
        if args.simulated_decision:
            phase = (payload.get("snapshot") or {}).get("phase")
            label = ("Simulated shutdown committed." if phase == "shutdown_committed" else
                     "Simulated shutdown policy triggered. Commitment has not been confirmed.")
            payload["message"] = f"{label} No actual host shutdown requested.\n{payload['message']}"
        accepted = deliver(args.channel, values, payload, args.recipient_env,
                           priority=args.priority, sound=args.sound,
                           provider_failure_sound=args.provider_failure_sound)
        return 0 if accepted else 1
    except Exception:
        # A provider response can contain request details. Emit no credentials or transport payload.
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
