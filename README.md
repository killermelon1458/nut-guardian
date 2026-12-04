# NUT Guardian

A Linux UPS monitor that reads one UPS from NUT and applies operator-defined
protection, recovery and audible-alarm policies. The Rust executable includes
the daemon, replay simulator and administrative CLI. It uses one persistent NUT
TCP connection for monitoring and has no listening socket.

Dry run is the default installer mode. An explicit capabilities table lets
operators independently disable, simulate or enable effects. Host shutdown
requires a separately authorized system broker. The supplied Obtuse profile
simulates shutdown and has no outbound adapters, managed beeper or production
hooks.

## Build and install

Rust 1.85.1 is the tested minimum toolchain. The daemon requires Linux and no
Python installation. Python 3 is optional for the example notification and
passive diagnostic tools.

```sh
cargo test --locked
./deploy/build.sh
./deploy/install.sh --user --profile config/obtuse.toml
```

Choose `config/example.toml` for other Linux hosts, then supply your UPS name,
server address and policy. Choose `--system` to use a dedicated service account
and the system systemd manager. The installer invokes sudo for system changes
and preserves the existing operator configuration. Both modes use the
repository-owned unit and release executable. Use one installation scope.

## Operation

- [Operations, install, upgrade, rollback and troubleshooting](docs/OPERATIONS.md)
- [Configuration reference](docs/CONFIGURATION.md)
- [Architecture and platform builds](docs/ARCHITECTURE.md)
- [Shutdown and initial Obtuse policy](docs/SHUTDOWN.md)
- [Security and privilege separation](docs/SECURITY.md)
- [Hook outcomes and recovery behavior](docs/RECOVERY.md)
- [Audible alarm qualification](docs/BEEPER.md)
- [Obtuse UPS load investigation](docs/LOAD-INVESTIGATION.md)
- [Owner qualification procedures](docs/OWNER-QUALIFICATION.md)
- [0.3.0 readiness verification](docs/QUALIFICATION-0.3.0.md)
- [0.3.0 audit disposition](docs/AUDIT-REMEDIATION-0.3.0.md)
- [Obtuse 0.2.0 qualification](docs/QUALIFICATION-0.2.0.md)
- [Independent audit remediation matrix](docs/AUDIT-REMEDIATION.md)
- [Historical 0.1.0 qualification](docs/QUALIFICATION.md)
