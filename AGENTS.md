# NUT Guardian

Keep UPS transport, policy, and effects separate. Run tests using simulated telemetry
and isolated state. Live qualification uses dry_run and read-only NUT queries.
Real host shutdown, UPS writes, production hooks, load tests and remote deployment
require separate owner authorization. Keep secrets out of Git and diagnostics.
Run cargo test --locked and cargo clippy --locked --all-targets before release.
Use repository installers for deployments. Keep work-state documents local.
