# Execution and privilege boundaries

## Observation on Obtuse

The user unit runs under the owner account. That account controls its
configuration, executable, runtime controls and state. Use a dedicated
unprivileged system unit and root-controlled files for any future host
protection role. Guardian needs a local Unix socket for systemd integration,
IP sockets for NUT and optional providers, and normal process and file
operations for the configured effects.

Both services use NoNewPrivileges, a private runtime directory, a limited
address-family set and control-group cleanup. The system unit also sets an
empty capability bounding set, private devices and temporary files,
read-only home access and protections for namespaces, cgroups and kernel
interfaces. Obtuse's user manager rejected the capability bounding set in the
0.2 deployment trial and the installer rolled back. The user unit relies on
its ordinary UID and NoNewPrivileges, with zero effective capabilities.
Generic syscall, W^X and outbound-IP filters need a role-specific review
because adapters may need runtimes and remote endpoints. The numeric
systemd exposure score is contextual evidence.

## Fixed-operation host broker

Obtuse has Polkit 124 and systemd 255.4. The old non-root
`pkcheck --detail` request was rejected with exit 127, even before a policy
rule could handle the unit name and verb. The new interface uses a systemd
socket-activated, root-controlled broker. It uses the kernel's
`SO_PEERCRED` identity and compares both the dedicated account UID and the
peer PID with the fixed system unit's MainPID. The service makes itself
non-dumpable. The root-controlled socket is group-accessible and its
directory is root-controlled. An external process running under the same
account cannot use the broker merely by sharing the UID.

The socket protocol accepts one fixed, one-byte query or dispatch request.
The query reports that the broker accepted the service identity.
The dispatch can submit only a fixed `systemctl --system --no-block --no-ask-password
--job-mode=replace-irreversibly start poweroff.target` to PID 1. The daemon never controls a root path, unit name
or argument. The broker and units must be reviewed and installed as root
from a verified artifact. Leave the executable and parent directories
root-controlled. Review effective unit overrides and membership of the
service group. NoNewPrivileges stays enabled in both processes. Neither
NUT nor notification credentials authorize the socket. UPS output control
has no implemented live broker. Systemd acceptance is distinct from
poweroff progressing.

An explicit host profile disallows live generic actions and live hooks under
the host-authorized account. Optional notification adapters in that profile
use separate root-controlled systemd socket services with fixed provider
commands. Worker cgroups, stripped capabilities, NoNewPrivileges and
narrow read-only credential mounts replace the user-manager dependency.
Root-review adapter code, worker UID, effective unit overrides and the
contained credential paths. Configure the system notifier only after
an approved VM exercise. See [VM procedure](VM-QUALIFICATION-0.3.1.md). The root and kernel trust
boundary includes PID 1 and systemd. Inspect all overrides, environment
files and writable dependencies before activation.

The separate trial socket authorizes the fixed trial service's MainPID and
replies to a readiness probe. It has no shutdown operation. It exercises
the real Unix socket, UID/PID check and system-manager lookup under a
hardened system unit. The actual trial and PID 1 poweroff authorization
still require separate approvals. See [owner procedures](OWNER-QUALIFICATION.md).

## Obtuse user role

The approved Obtuse role uses existing user-owned persistent provider
sources and inherited account groups. The separately authorized user
socket checks UID, cgroup v2 unit path, user manager MainPID, pinned
root-installed executable inode and live pidfd. It needs a local user
manager supporting the systemd machine bridge and Linux pidfds. Its
root worker retains only CAP_SYS_PTRACE for the executable metadata
check of the non-dumpable peer. The operator remains trusted to control
the user unit, environment and profile. These checks do not establish
a security boundary against a deliberately compromised operator account.
See [Obtuse procedures](OBTUSE-USER-SHUTDOWN.md).

## Status and containment

The daemon keeps the requested profile when a runtime prerequisite fails.
It explicitly reports requested, available and effective capabilities,
failure reasons, last verification and action failures. Its routine
telemetry continues, and configured critical notifications can report the
fault. An invalid profile causes visible startup failure. The installer
validates a replacement before switching a working deployment.

Live hooks use one transient systemd user service per workload identity.
The cgroup covers detached and double-forked descendants. The worker
enforces a deadline and requests unit stop on cancellation. No weaker
production fallback is permitted. Hooks are trusted operator code. The
unprivileged transient mechanism uses the manager's identity, rejects
mismatched uid/gid and cannot undo an operation already delegated to
another service or host. Privileged hooks and externally delegated work
need their own independently reviewed containment.

## 0.3.2 system notifier isolation

The two armed-system notifier workers use distinct PID 1 DynamicUser
identities and empty supplementary-group directives. The source owner
projects four SMTP settings and Guardian's selected email recipient,
or the two Pushover API settings, to a root-only volatile directory.
`LoadCredential=` presents only the corresponding bundle to each worker
as a private systemd-managed projection. The worker does not mount or
shell-source the owner's shared files. The installed 255.4 guest
presented root-owned mode-0440 credentials readable to the service
identity; the adapter permits this only for the exact provider file
inside `CREDENTIALS_DIRECTORY`. Ordinary user runtime loading and
credential ownership checks are unchanged.

No worker joins docker, sudo, libvirt, adm or other owner groups.
RestrictAddressFamilies and cgroup IP ACLs remove Unix socket creation
and block private address ranges, with explicit DNS stub exceptions.
This is neither a provider-specific public IP allowlist nor a firewall
substitute on kernels that lack the required cgroup BPF support.
Production provisioning requires separate authorization. See
[physical procedure 6](PHYSICAL-QUALIFICATION-0.3.2.md).
