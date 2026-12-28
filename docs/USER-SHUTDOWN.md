# Host shutdown from a user service

This role lets a Guardian user service request a graceful host poweroff through a
small root-owned broker. The [system role](SECURITY.md) isolates Guardian in its own
account and is stricter. In the user role, a compromised operator account can change
the profile or trigger the authorized poweroff.

The service keeps `NoNewPrivileges=yes` and gets no sudo access. The broker accepts
only a probe and one fixed poweroff request. For each request it checks:

- the peer's UID against the one operator account named in the root-owned unit;
- the exact user-service cgroup and the user manager's MainPID;
- that the process runs the root-owned installed executable;
- that the process is still alive.

A unit without an operator name refuses to start. The application contains no
default account.

## 1. Render the broker units

```sh
./deploy/build.sh
./deploy/render-user-broker.sh OPERATOR "$HOME/guardian-broker-units"
```

Review the four files. `OPERATOR` must be an existing unprivileged account.

## 2. Harmless authorization trial

The trial socket can acknowledge requests but cannot power off the host. As the
operator, with approval for the root steps:

```sh
sudo install -d -o root -g root -m 0755 /usr/local/libexec/nut-guardian
sudo install -o root -g root -m 0755 target/release/nut-guardian /usr/local/libexec/nut-guardian/nut-guardian
sudo install -o root -g root -m 0644 "$HOME"/guardian-broker-units/nut-guardian-broker-user-trial.socket "$HOME"/guardian-broker-units/nut-guardian-broker-user-trial@.service /etc/systemd/system/
install -m 0644 deploy/broker/nut-guardian-user-broker-trial-client.service "$HOME/.config/systemd/user/"
sudo systemctl daemon-reload
sudo systemctl start nut-guardian-broker-user-trial.socket
systemctl --user daemon-reload
systemctl --user start nut-guardian-user-broker-trial-client.service
journalctl --user -b -u nut-guardian-user-broker-trial-client.service --no-pager
/usr/local/libexec/nut-guardian/nut-guardian broker-trial
sudo systemctl stop nut-guardian-broker-user-trial.socket
```

The trial unit must be acknowledged. The last command runs outside the unit and must
be rejected. Stop if either result differs.

On a host that already has the role, replacing the root-owned executable also affects
its live broker. Follow the [upgrade procedure](OPERATIONS.md#upgrading-an-armed-user-service).

## 3. Arm

Complete the relevant [qualification](QUALIFICATION.md) first. Prepare a reviewed
profile outside this repository with `mode = "host_shutdown"`, `shutdown.arm = true`
and `host_shutdown = "live"`. Then, on stable utility power:

```sh
sudo install -o root -g root -m 0644 "$HOME"/guardian-broker-units/nut-guardian-broker-user.socket "$HOME"/guardian-broker-units/nut-guardian-broker-user@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now nut-guardian-broker-user.socket
./deploy/install.sh --user --mode host_shutdown --replace-profile --profile /path/to/host-profile.toml
"$HOME/.local/libexec/nut-guardian/nut-guardian" --runtime "$XDG_RUNTIME_DIR/nut-guardian" status --json
```

The status must show host shutdown requested and effective `live`. The installer
backs up the previous files and rolls back if the service or broker check fails.

## 4. Return to observation

Disable the broker first so that no request can be authorized:

```sh
sudo systemctl disable --now nut-guardian-broker-user.socket
./deploy/install.sh --user --mode observation --replace-profile --profile /path/to/observation-profile.toml
```

Keep the runtime and durable state. A shutdown that PID 1 has already accepted may
be irreversible.
