#!/usr/bin/env python3
"""Render the 0.3.0 Obtuse notification overlay without editing the input."""
import argparse
import json
from pathlib import Path
import re
import tomllib

CHANNELS = {
    "pushover": ("--credentials", "/home/obtuse/.config/agent-notify/config.json"),
    "email": ("--shell-env", "/home/obtuse/.config/obtuse/env",
              "--recipient-env", "NOTIFY_GUARDIAN_EMAIL_ADDRESS"),
}
TARGETS = {
    "utility_lost": ("utility_lost", "utility_restored"),
    "low_battery": ("low_battery", None),
    "communication_failed": ("communication_lost", "communication_restored"),
    "replace_battery": ("battery_replacement", None),
    "overload": ("overload", None),
}
DECISION_RULES = {"low_battery", "charge_below_50", "comms_lost_on_battery", "sustained_outage"}
TEXT = {
    "utility_lost": "Sustained utility power loss.",
    "utility_restored": "Utility power restored and confirmed.",
    "low_battery": "The UPS confirms low battery while on battery.",
    "communication_lost": "UPS telemetry has been unavailable for 60 seconds.",
    "communication_restored": "Fresh UPS telemetry has recovered.",
    "battery_replacement": "The UPS reports that the battery needs replacement.",
    "overload": "The UPS reports overload.",
    "simulated_shutdown": "Check Guardian status for the policy phase and current UPS readings.",
    "protection_failure": "Guardian reported a protection failure or uncertainty. Check the rule and Guardian status.",
    "recovery_lockout": "Automatic workload recovery is locked out.",
    "test": "Owner-authorized notification test. No UPS fault or shutdown action.",
}


def action_ids(event):
    return [f"{channel}_{event}" for channel in CHANNELS]


def pushover_options(event):
    if event in {"utility_lost", "battery_replacement", "communication_lost", "recovery_lockout"}:
        return ["--priority", "1", "--sound", "warning"]
    if event in {"low_battery", "overload", "simulated_shutdown", "commitment"}:
        return ["--priority", "1", "--sound", "emergency"]
    if event == "protection_failure":
        return ["--priority", "1", "--sound", "emergency", "--provider-failure-sound", "warning"]
    return ["--priority", "0"]


def array(items):
    return json.dumps(items)


LIFECYCLE = {
    "startup": "Guardian started. Check current UPS readings and protection availability.",
    "previous_commitment": "Guardian recorded a shutdown commitment on an earlier boot.",
    "commitment": "Guardian committed a protective host shutdown.",
    "protection_restored": "A requested Guardian protection capability is available again.",
}


def render(source, enabled, adapter, armed_user=False):
    profile = tomllib.loads(source)
    if (profile.get("host"), profile.get("mode")) != ("obtuse", "dry_run"):
        raise ValueError("expected the original Obtuse dry-run profile")
    if (profile.get("capabilities") or profile.get("shutdown", {}).get("arm")
            or profile.get("alarm", {}).get("enabled") or profile.get("hooks")):
        raise ValueError("expected the unarmed, unmanaged baseline without hook configuration")
    if (profile["shutdown"].get("failure_notify") or profile.get("recovery", {}).get("notify")
            or profile.get("workloads") or any(action["kind"] == "notify"
                                              for action in profile["actions"].values())):
        raise ValueError("existing notification or workload policy needs manual integration")
    trust = profile.get("trust", {})
    if any(trust.get(key) != "advisory" for key in ("ups.load", "battery.runtime")):
        raise ValueError("expected advisory load and runtime")
    seen = set()
    sections = source.rstrip().split("\n[[rules]]")
    for index, section in enumerate(sections[1:], 1):
        rule = tomllib.loads("[[rules]]" + section)["rules"][0]
        name = rule["id"]
        if name not in TARGETS and name not in DECISION_RULES:
            continue
        seen.add(name)
        actions = list(rule["actions"])
        if name in TARGETS:
            event, recovery = TARGETS[name]
            actions.extend(action_ids(event))
            if recovery:
                recovered = rule.get("recovery_actions", []) + action_ids(recovery)
                if "recovery_actions" in rule:
                    section = replace_field(section, "recovery_actions", array(recovered))
                else:
                    section = section.rstrip() + "\nrecovery_actions = " + array(recovered) + "\n"
        if name == "communication_failed":
            section = section.rstrip() + "\nrecovery_samples = 2\n"
        if name in DECISION_RULES:
            if not armed_user:
                actions.extend(action_ids("simulated_shutdown"))
        sections[index] = replace_field(section, "actions", array(actions))
    if (set(TARGETS) | DECISION_RULES) != seen:
        raise ValueError("original Obtuse rules not found")
    head, count = re.subn(r"(?m)^\[shutdown\]$", "[shutdown]\nfailure_notify = " +
                          array(action_ids("protection_failure")), sections[0])
    if count != 1:
        raise ValueError("expected one [shutdown] section")
    if armed_user:
        head = head.replace(
            "# Initial qualification policy. This profile performs no live protective writes.",
            "# Reviewed Obtuse user-role profile. Use only after physical and broker qualification.",
            1,
        )
        head = replace_field(head, "mode", '"host_shutdown"')
        head = replace_field(head, "arm", "true")
        head = head.replace(
            "[alarm]\nenabled = false",
            "[alarm]\n# Enable this and the beeper capability only after owner qualification.\n"
            "enabled = false\n"
            '# credentials = "/home/obtuse/.config/nut-guardian/beeper.credentials"\n'
            "# enable_on_startup = true\n"
            "# shutdown_disable_ms = 300",
            1,
        )
        head = head.replace(
            "[conditions]\n",
            '[conditions]\n'
            'critical_battery_alarm = { kind = "any", of = ["low_flag", "maintenance", "overload"] }\n'
            'no_critical_battery_alarm = { kind = "not", of = "critical_battery_alarm" }\n'
            'routine_battery_alarm = { kind = "all", of = ["battery", "outage_notice", "no_critical_battery_alarm"] }\n',
            1,
        )
        head = head.replace(
            "[actions]\n",
            '[actions]\nmute_battery_alarm = { kind = "beeper", request = "mute" }\n'
            'release_battery_alarm = { kind = "beeper", request = "release" }\n',
            1,
        )
        head = head.replace("[shutdown]\n", 'host_recovery = "manual"\n\n[shutdown]\n', 1)
    sections[0] = head
    result = "\n[[rules]]".join(sections).rstrip()
    if armed_user:
        result += """

[[rules]]
id = "routine_battery_alarm"
when = "routine_battery_alarm"
recover_when = "online"
recovery_samples = 2
priority = 5
actions = ["mute_battery_alarm"]
recovery_actions = ["release_battery_alarm"]
"""
    result += "\n\n[capabilities]\n"
    result += 'host_shutdown = "live"\n' if armed_user else 'host_shutdown = "simulated"\n'
    if armed_user:
        for capability in ("ups_output", "beeper", "exec", "mitigation", "recovery", "preparation"):
            result += f'{capability} = "disabled"\n'
    for channel in CHANNELS:
        mode = "live" if channel in enabled else "disabled"
        result += f'{channel} = "{mode}"\n'
    lockout = "notify = " + array(action_ids("recovery_lockout"))
    if "recovery" in profile:
        result, count = re.subn(r"(?m)^\[recovery\]$", "[recovery]\n" + lockout, result)
        if count != 1:
            raise ValueError("expected one [recovery] section")
    else:
        result += "\n[recovery]\n" + lockout + "\n"
    events = TEXT
    if armed_user:
        result += "\n[lifecycle_notifications]\n"
        for event in LIFECYCLE:
            result += f"{event} = {array(action_ids(event))}\n"
        events = {name: description for name, description in TEXT.items()
                  if name != "simulated_shutdown"} | LIFECYCLE
    for event, description in events.items():
        for channel, source_args in CHANNELS.items():
            argv = [str(adapter), channel, *source_args]
            if event == "simulated_shutdown":
                argv.append("--simulated-decision")
            if channel == "pushover":
                argv.extend(pushover_options(event))
            message = f"{description}\n{{host}} / UPS {{ups}} / {{rule}} ({{severity}})"
            if event != "test":
                message += "\n{snapshot}"
            result += (f"\n[actions.{channel}_{event}]\nkind = \"notify\"\n"
                       f"template = {json.dumps(message)}\nretries = 0\n"
                       f"command = {{ argv = {array(argv)}, timeout_ms = 12000 }}\n")
    tomllib.loads(result)
    return result


def replace_field(section, field, value):
    result, count = re.subn(rf"(?m)^{field}\s*=.*$", f"{field} = {value}", section)
    if count != 1:
        raise ValueError(f"expected one {field} field")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("--adapter", type=Path, default=Path("/home/obtuse/.local/libexec/nut-guardian/notify.py"))
    parser.add_argument("--enable", choices=CHANNELS, action="append", default=[])
    parser.add_argument("--armed-user", action="store_true")
    args = parser.parse_args()
    print(render(args.baseline.read_text(), args.enable, args.adapter.resolve(), args.armed_user), end="")


if __name__ == "__main__":
    main()
