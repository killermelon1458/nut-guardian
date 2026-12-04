# Hooks and recovery

A hook is an executable argument array with a workload identity, local working
directory, explicit environment and deadline. Hook inputs are a single JSON
object on standard input. Capture credentials using a separate private file
and keep sensitive data out of arguments and results. Hook identity defaults
to the service account. Configured UID/GID must match that account. Distinct
privileged work requires an independently reviewed authorization path.

## Version 1 contract

```json
{
  "version": 1,
  "host": "example",
  "ups": "ups",
  "mode": "dry_run",
  "event": {
    "incident": "boot-40000-4",
    "rule": "scheduled_maintenance",
    "action": "stop_workload",
    "severity": "warning"
  },
  "action_id": "boot-40000-5",
  "execution_deadline_boot_ms": 45000,
  "snapshot": {
    "flags": ["OL"],
    "readings": {"ups.load": {"value": 7, "trust": "advisory"}}
  }
}
```

The snapshot includes observed power, last confirmed power, communication
health, phase and the planned deadline when present. The individual hook
timeout always applies and an explicit preparation deadline can shorten it.
Successful exit emits one JSON result on standard output:

| JSON outcome | Meaning and policy |
| --- | --- |
| `{"version":1,"outcome":"changed"}` | Mitigation acquired recovery ownership. A successful recovery clears it |
| `{"version":1,"outcome":"noop"}` | Mitigation has no recovery ownership. A recovery confirms there is nothing to restore |
| `{"version":1,"outcome":"failed"}` | Hook confirms no change occurred. Mitigation gains no ownership, and recovery may retry under its budget |
| `{"version":1,"outcome":"uncertain"}` | Hold automated recovery until state is independently verified |

Nonzero hook exit, timeout, process interruption and invalid/oversize replies
produce an uncertain outcome where the command could already have acted.
The executor bounds output and terminates the process group on timeouts and
cancellation. A remote operation or a descendant in another session can
survive that termination. Hook authors should use operation-specific
cancellation and idempotency and check their workload's state before changing
it. Never return `changed` when the workload was stopped before mitigation.

Critical hooks run first, ordered by `order` and identifier. Equal order,
priority and `parallel_group` can run in groups of up to four. `stop_group`
ends remaining preparation after a failure in the group. Protection continues.
Mitigation and recovery can call the same executable with different arguments.
The bundled demo hook emits a no-op and leaves system state unchanged.

## Recovery state and cycles

Define independent recovery conditions with fresh online status, charge
hysteresis and other workload prerequisites. Example: activate below 50%,
allow recovery only with healthy online power, at least 65% charge, no overload
and no pending or committed shutdown. Attach a `recover` action to the rule's
`recovery_actions`, or attach an independently conditioned recovery rule.
Only a completed changed mitigation or preparation grants recovery ownership.

The workload key is shared across every correlated hook and rule. This
coordinates ownership, one pending recovery, persistent attempts, minimum
retry interval, post-recovery observation and lockout. Attempts count at
dispatch, including failures and queue rejection. Configure shared budgets
globally or as complete named workload overrides. Rule recovery thresholds,
sample count and duration allow additional stability requirements. A failed
recovery that explicitly confirms no change can retry. An interrupted or
uncertain operation leaves ownership uncertain. Lockouts restrict recovery
only and can be reset manually or released by an optional timer.

Defaults are 120 s stable, 300 s minimum interval, three attempts in 3,600 s,
120 s post-recovery observation, and 3,600 s stable operation before clearing
unlocked counters. Lockout is enabled and always audited. Add notification
action IDs under `recovery.notify` to alert the owner. Attempt times use a
boot-relative clock and are conservatively re-anchored after reboot. Manual
reset clears the lockout and the current window, keeping lifetime attempts
and ownership evidence. For uncertain ownership, inspect the workload and use
an authorized, workload-specific remediation. A fresh successful changed hook
can establish subsequent ownership.

Normal monitoring, abnormal detection, mitigation, preparation, pending,
deferral, cancellation, commitment and recovery phases appear in status and
the audit. External actions use bounded queues. After a crash between executing
a command and recording its result, Guardian cannot determine the external
outcome. Idempotent hook behavior and the action and incident IDs are essential.

## Recovery during faults and operator reconciliation

Independent workload identities use bounded execution lanes. A shared identity
keeps execution mutually exclusive while other lanes can run mitigation and
recovery. The queue is bounded, and the installer does not enable hooks on
Obtuse. The process-group limit still applies to hooks that create a separate
session or perform remote work.

Each recovery attempt must be recorded by the durable writer before execution.
While storage blocks, the pending attempt can wait. It is dropped when its
condition, approval stamp or current shutdown state ceases to permit it.
Recovery holds its conservative ownership and lockout restrictions across
restarts. Loss of all known state quarantines automated recovery.
`acknowledge-state-loss` releases the global quarantine only after the
operator reconciles external workloads and attempt limits. It does not grant
ownership. `reconcile-ownership WORKLOAD` changes an idle uncertain workload
to unowned and discards an obsolete recovery action. A future successful
mitigation can then acquire ownership. Both administrative requests are
asynchronous and audited.

## 0.3.0 scheduling and containment

`hook_workers` configures one to eight ordinary workers plus one reserved
protective worker. Mitigation is preferred to recovery. The ordinary
workers let an eligible recovery run after a bounded protective burst.
Per-class queues hold 16 jobs, coalesce same-workload duplicates and
serialize each workload. Queue overflow is reported and does not claim
ownership. If every eligible lane is busy, an accepted queued job must
wait for a worker boundary. Each job has at most 120 seconds of configured
hook runtime plus bounded cancellation cleanup. With multiple queued jobs
the delay can span multiple timeout windows. Shutdown has its own dispatch
lane and never waits for a free hook worker.

Live execution uses a transient service with process-group cleanup supplied
by the cgroup, fixed workload identity and bounded output. A unit may be
stopped on commitment or timeout. A failed, timed out, cancelled or
unconfirmed result conservatively leaves external state uncertain. A
terminated local process tree cannot roll back external operations it
already delegated. Recovery requires ownership and a durably reserved
attempt. Missing state evidence or pending commitment inhibits recovery.
The application can acknowledge known state loss only after the operator
reconciles workload ownership.
