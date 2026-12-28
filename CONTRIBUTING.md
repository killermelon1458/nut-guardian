# Contributing

## Host independence

NUT Guardian is a general-purpose application. The hosts that run it are consumers.

- **No host is special.** Source, units, scripts and tools contain no host name,
  account, UPS name, credential name, path or notification destination of a real
  deployment. Anything that differs between hosts is configuration or an argument.
- **Host policy lives with the host.** Deployed profiles, thresholds, qualification
  results and site procedures belong in the host's own configuration repository or
  documentation. Changing them needs no commit here.
- **Examples are examples.** Files in `config/` are unarmed starting points and are
  labeled as such. Their values are not recommendations for a particular UPS.
- **Tests check the engine, not a site.** Use the synthetic profiles in
  `tests/fixtures/`. Test behavior across different thresholds. A test must not fail
  because a deployment changed its policy.
- **History stays history.** `docs/history/` and `audit/` describe machines used to
  test earlier releases. Do not treat them as current guidance or add to them for a
  single host.

## Development rules

- Keep UPS transport, policy and effects separate.
- Use simulated telemetry and isolated state in tests. Tests send no real
  notification, UPS command or shutdown request.
- Tests never contact a real broker socket. A test daemon that requests live host
  shutdown must preload `tests/broker_isolation.c`.
- Keep secrets out of Git, arguments, logs and diagnostics.
- Before a release, run:

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
NUT_GUARDIAN_TEST_SYSTEMD=1 python3 -m unittest discover -s tests
```

## Profile checks

| Check | What it proves |
| --- | --- |
| `validate` | The file parses, has only known fields, and its references and safety rules are consistent |
| `validate --initial`, `--observation`, `--host-deployment` | The profile also fits that installation mode |
| `simulate samples.jsonl` | Which decisions a given sequence of readings produces, without running effects |
| Host qualification | Whether the thresholds suit the real UPS and load. See [QUALIFICATION.md](docs/QUALIFICATION.md) |
