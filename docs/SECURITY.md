# Execution and privilege boundaries

## Observation on Obtuse

The installed user unit runs under the interactive owner account. Its
operator configuration, binary, state and command interface share that
account. This is a dry-run observation boundary. A compromised owner
session can change the observation service. Use a system unit with a
dedicated account and root-controlled configuration for any future
protective role.

Both units keep `NoNewPrivileges=yes`, a private runtime directory,
address-family restriction and control-group cleanup. The system unit has
an empty capability bounding set. Obtuse's non-privileged user manager
rejected that directive at the capability-drop step. The installer
automatically rolled back that trial. The user unit relies on its
unprivileged identity and NoNewPrivileges, with zero effective capabilities
verified from the running process. Personality and realtime restrictions prevent unnecessary
execution privileges. The system unit also uses private devices and
temporary files, read-only system and home protection, and restrictions
on namespaces, kernel tunables, kernel logs, modules, clock and cgroups.
It needs normal POSIX process and file operations for safe hook cleanup,
local Unix sockets for systemd, and IP sockets for NUT and optional
notification delivery. A generic syscall filter, W^X rules or an IP
allowlist require a separate capability-specific qualification because
optional adapters can use runtimes and remote endpoints. The user unit
avoids mount-namespace hardening that can fail on hosts that restrict
unprivileged namespaces. The observed security boundaries matter
independently of the systemd exposure score.

The unit reports readiness and checks in with a 20-second watchdog after
successful loop progress. Sinks and durable writes do not provide its
heartbeat. The user manager cannot depend on the system NUT units.
Connection faults at boot are reported and retried. Start attempts are
spaced by 3 seconds and have no permanent systemd start-limit cutoff.
The same-boot checkpoint survives service restarts.

## Host shutdown broker, future activation

The unprivileged daemon submits one fixed command to the system manager:

```text
/usr/bin/systemctl --system --no-ask-password start nut-guardian-host-poweroff.service
```

The reviewed example polkit rule grants the dedicated `nut-guardian`
principal only the exact `manage-units`/unit/`start` tuple. The root-managed
oneshot unit has a fixed poweroff request and remains active after a
successful submission, making starts idempotent at the system manager.
The daemon has no sudo path, cannot supply executable arguments or unit
names, and does not acquire capabilities. Acknowledgment means the
broker's command succeeded. It cannot prove the operating system later
completed shutdown.

The policy and service files ship as **examples** and the installer never
provisions them. A future owner-approved deployment would put the
reviewed files in root-controlled systemd and polkit directories. It must
review effective unit overrides and group permissions, use root-controlled
policy and adapter code, and verify live authorization using a harmless
substitute unit first. `validate --host-deployment` checks the dedicated
identity, ownership and noninteractive policy authorization before
installation. Keep production hooks and externally sourced executables
out of the authorized service identity unless separately reviewed. Any
process running as that identity has the same narrowly scoped broker
authorization. Notification service credentials and beeper credentials
carry no broker authorization. No NUT-managed broker is provided.
[systemd D-Bus interface](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html) · [polkit rules](https://polkit.pages.freedesktop.org/polkit/polkit.8.html)

Rejected or broken operator configuration starts the validated observation
profile and emits a critical journal event and a status flag. The fallback
uses separate safety state and strips notification effects. Its telemetry
endpoint comes from the installation's known-good dry-run profile. A
missing or invalid fallback makes startup fail visibly. Deployment
qualification for Obtuse includes dry-run use and harmless policy,
configuration and request fixtures. End-to-end live authorization and OS
poweroff remain separate approvals.
