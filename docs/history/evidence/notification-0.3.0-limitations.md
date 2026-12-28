# Reproduction of 0.3.0 notification event gaps

Use the unchanged release executable and a simulated sample stream. The
simulation cannot dispatch notifications from configured actions.

```sh
work=$(mktemp -d)
tools/obtuse-notification-profile.py config/obtuse.toml --enable pushover --enable email > "$work/profile.toml"
python3 - <<'PY' | target/release/nut-guardian --config "$work/profile.toml" simulate -
import json
for second, status in [(t, "OB") for t in range(1, 30, 2)] + [(32, "OL"), (34, "OL")]:
    print(json.dumps({"wall_ms": second * 1000,
                      "raw": {"ups.status": status, "battery.charge": "100"},
                      "error": None}))
PY
```

Observed at 32,000 ms: `shutdown_committed` for `prepare_on_battery`,
phase `shutdown_committed`, and one simulated Shutdown effect. No
`*_simulated_shutdown` Notify effect occurs. One online reading at the
preparation deadline does not satisfy the two-reading cancellation rule
and the battery-specific notification rules do not fire on that reading.
The supported default outage, low-battery, low-charge and communications
loss decision paths have configured notifications.

For capability restoration, inspect the branch handling
`health.changes(now.boot_ms)` in `src/runtime.rs`. On error it adds
`capability_unavailable` and calls `engine.operational_alert`. On recovery
it adds `capability_available` and requests a bounded retry only for the
host broker. There is no restored-capability notification or configuration
condition for it. At notification-service startup the installed binary
recorded `capability_available` for Pushover and email without emitting
routine outbound test traffic. The host broker remained absent.
