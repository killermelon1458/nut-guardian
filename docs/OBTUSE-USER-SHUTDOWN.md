# Obtuse user-service shutdown qualification

The owner selected the existing lingering `obtuse` user service. It
loads Agent Notify's private configuration and the established Bash
export environment directly, with `NOTIFY_GUARDIAN_EMAIL_ADDRESS` for
Gmail. Keep both provider adapters and their rate limits. The account's
existing groups and the adapters' access to that account's files and
network are accepted risks. A compromise of the operator account could
change its Guardian profile or trigger its authorized poweroff policy.
The opt-in isolated system role remains available for stricter isolation.

Use the root-owned socket broker. `NoNewPrivileges=yes` remains on
Guardian. The root socket accepts only the fixed probe and shutdown
operations. It checks kernel peer credentials, the exact user-service
cgroup, the corresponding user manager's MainPID, the installed root
binary's executable identity, and a live process handle. The broker
alone retains `CAP_SYS_PTRACE` to inspect the protected process's
executable. It has no writable home and issues only the fixed
irreversible graceful poweroff transaction. No sudo access is granted
to Guardian. The separate harmless socket can acknowledge requests
without ever starting a poweroff transaction.

## 1. Confirm the existing observation service boots

Use physical qualification steps 1–2 with console access and approval
for the reboot. Before reboot, record:

```sh
systemctl --user is-enabled nut-guardian.service
loginctl show-user obtuse -p Linger -p RuntimePath
cat /proc/sys/kernel/random/boot_id
```

After reboot, use a separate administrator or console account and compare
Guardian's start time to the first `obtuse` interactive login. Inspect the
user manager from that administrator shell with
`sudo systemctl --user --machine=obtuse@.host show nut-guardian.service -p ActiveEnterTimestamp -p MainPID -p NoNewPrivileges`.
Confirm current OL telemetry and existing live notification capability
status. No credential provisioning is needed.

## 2. Harmless production authorization trial

Only after separate approval, build the reviewed revision, verify its
checksum, and install the fixed trial artifacts. The running observation
unit, native NUT monitor, and broker for real poweroff stay as they were.

```sh
cd /home/obtuse/git/nut-guardian
cargo build --release --locked --offline
sha256sum target/release/nut-guardian
sudo install -d -o root -g root -m 0755 /usr/local/libexec/nut-guardian
sudo install -o root -g root -m 0755 target/release/nut-guardian /usr/local/libexec/nut-guardian/nut-guardian
sudo install -m 0644 deploy/broker/nut-guardian-broker-user-trial.socket deploy/broker/nut-guardian-broker-user-trial@.service /etc/systemd/system/
install -m 0644 deploy/broker/nut-guardian-user-broker-trial-client.service "$HOME/.config/systemd/user/"
sudo systemctl daemon-reload
sudo systemctl start nut-guardian-broker-user-trial.socket
systemctl --user daemon-reload
systemctl --user start nut-guardian-user-broker-trial-client.service
journalctl --user -b -u nut-guardian-user-broker-trial-client.service --no-pager
/usr/local/libexec/nut-guardian/nut-guardian broker-trial
sudo systemctl stop nut-guardian-broker-user-trial.socket
```

Expect the harmless trial unit to acknowledge its requests and the
interactive same-UID invocation to be rejected. If either differs,
stop there and inspect both managers' journals. The trial socket is
never enabled. Removing the trial units afterward is safe and does not
change the prerequisites for installing the separate real socket.

## 3. Arm only after physical gates and explicit approval

Complete electrical repair, observation of utility transfer, measured
battery and workload shutdown timing, and smart-switch/BIOS restart
qualification. Include at least 30 seconds of reserve for a watchdog
recovery. Review `config/obtuse-armed-user.toml` against the installed
operator profile. Its 30-second threshold remains provisional. For independent audible
alarm opt-in and the December 5 transfer evidence, see [beeper policy](BEEPER.md).
Its startup, shutdown commitment, terminal failure, utility restoration
and protection restoration alerts use the existing delivery routes and
distinct action IDs. Both UPS output and hooks are disabled.

Keep the monitor online on utility power and back up the operator
profile and state as described in the physical guide. Confirm that no
same-scope overrides change Guardian's executable or cgroup, and that no
system-scope Guardian is running. With explicit approval for real
authorization and arming:

```sh
sudo install -m 0644 deploy/broker/nut-guardian-broker-user.socket deploy/broker/nut-guardian-broker-user@.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now nut-guardian-broker-user.socket
deploy/install.sh --user --mode host_shutdown --replace-profile --profile config/obtuse-armed-user.toml
systemctl --user show nut-guardian.service -p ActiveState -p MainPID -p NoNewPrivileges
"$HOME/.local/libexec/nut-guardian/nut-guardian" --runtime "$XDG_RUNTIME_DIR/nut-guardian" status --json
```

The installer backs up the previous profile, refuses a profile change
without normal online monitoring, and rolls back if startup or the real
daemon's broker probe fails. Check that host shutdown is requested and
effective live before an attended physical trial. Current provider
capability status covers execution eligibility. Provider acceptance
and delivered messages remain separate evidence.

For a planned return to observation during normal online operation,
stop and disable the user broker socket, then use the saved observation
profile with the same installer and
`--user --mode observation --replace-profile --profile /path/to/saved/guardian.toml`.
If the running service cannot start, first disable the broker socket to
revoke authorization, restore the backup profile and unit with mode 0600
and 0644 respectively, then reload and restart only the user Guardian
unit. Retain runtime and durable safety records. A broker already
accepted by PID 1 may be executing an irreversible poweroff transaction.

Obtuse intentionally leaves UPS output available. If needed, the owner
remotely cycles the downstream smart switch to invoke BIOS AC recovery.
Physical UPS output control, smart-switch automation, and unattended
power restoration are outside this deployment.

## Qualification on 2026-12-04 CST

The locked candidate from `c3348cb` has SHA-256
`31fd7faa380e666274f5b3c7b9f031c933d7a9790e12a2b6fc3c206ebe4fff2b`.
All 49 project Rust tests, 15 integrations including both containment
opt-ins, and four independent 0.3.2 acceptance tests passed. Formatting,
Clippy with warnings denied, and the locked offline release build passed.
Existing system-role evidence remains applicable to that optional role.

The disposable guest used the [verified Noble cloud image and private
QCOW2 recipe](VM-QUALIFICATION-0.3.1.md#recreate-the-qualification-guest-used-for-this-release).
After transferring the repository assets and locked binary, run
`tools/qualification-vm-user-arm.sh` **inside the marked guest**. It
prepares the two synthetic credential sources without a projector,
exercises the harmless trial, and starts the observation baseline.
Use procedure 3 inside the marked guest with
`~/guardian-test-profiles/armed.toml` instead of the production profile.
The fake NUT server accepts a battery status in
`/run/nut-guardian-vm-power`. Only in this guest, set it to `OB LB` to
exercise protective poweroff, preserve serial evidence, then boot from
the same overlay with no SSH session for at least 35 seconds.

The harmless broker denied an interactive process with the same UID
and denied Python substituted as MainPID in the correct unit. The
qualified user unit retained `NoNewPrivileges=yes`. Each mock
provider acknowledged delivery while the other was stalled. These
tests exercised the actual Agent Notify JSON reader and Bash recipient
loader with synthetic values and mock delivery. The real broker powered
off the guest at about 20:30 CST. On cold boot Guardian became active at
7.589 seconds, before the first SSH session at 33.771 seconds. Guardian
retained the previous commitment as history, stayed online with no
new commitment, and both mock providers acknowledged the boot-history
notice. No projection was present. A deliberately wrong cgroup caused
activation to fail and the installer restored the observation profile
and online service.

The off-root mount had 2,147,489,517,568 bytes available before
creation, peaked at 705,613,824 bytes of VM allocation and had
2,147,489,517,568 bytes available after cleanup. The private base,
overlay, seed ISO and generated keys were removed after verifying
the backing chain and existing domain disks. No snapshots existed.
Approximately 163 KiB of local transcripts and the
[filtered evidence](evidence/obtuse-user-shutdown-vm.log) were retained.

At 20:31 CST the original Obtuse process and binary were still active
with fresh online telemetry, original profile and simulated shutdown.
The native monitor remained masked. Both broker sockets were absent.
The guest result qualifies the systemd path. It provides no physical
UPS, real provider-delivery or Obtuse reboot result.
