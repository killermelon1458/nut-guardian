# NUT Guardian

A Linux UPS monitor that reads one UPS from NUT and applies operator-defined
protection, recovery and audible-alarm policies. The Rust executable includes
the daemon, replay simulator and administrative CLI. It uses one persistent NUT
TCP connection for monitoring and has no listening socket.

Dry run is the default installer mode. An explicit capabilities table lets
operators independently disable, simulate or enable effects. Host shutdown
requires a separately authorized system broker.

## Build and install

Rust 1.85.1 is the tested minimum toolchain. The daemon requires Linux and no
Python installation. Python 3 is optional for the example notification and
passive diagnostic tools.

Copy `config/example.toml` outside this repository, set your UPS name, server
address and policy, then install it:

```sh
cargo test --locked
./deploy/build.sh
target/release/nut-guardian --config /path/to/host-profile.toml validate
./deploy/install.sh --user --profile /path/to/host-profile.toml
```

Choose `--system` to use a dedicated service account and the system systemd
manager. The installer invokes sudo for system changes. An upgrade keeps the
installed profile unless `--replace-profile` is given. Use one installation scope.

Host profiles, credentials and site procedures are kept outside this repository.
See [CONTRIBUTING.md](CONTRIBUTING.md).

## Documentation

- [Operations, install, upgrade, rollback and troubleshooting](docs/OPERATIONS.md)
- [Configuration reference](docs/CONFIGURATION.md)
- [Architecture and platform builds](docs/ARCHITECTURE.md)
- [Shutdown policy](docs/SHUTDOWN.md)
- [Host shutdown from a user service](docs/USER-SHUTDOWN.md)
- [Security and privilege separation](docs/SECURITY.md)
- [Notifications](docs/NOTIFICATIONS.md)
- [Hook outcomes and recovery behavior](docs/RECOVERY.md)
- [Audible alarm management](docs/BEEPER.md)
- [Qualifying a host](docs/QUALIFICATION.md)
- [Release history and earlier test reports](docs/history/README.md)
