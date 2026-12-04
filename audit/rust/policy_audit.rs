// Independent adversarial audit tests for the policy engine.
// Injected as a child module of `policy` (see audit/run_rust_audit.sh).
//
// Naming:
//   audit_guarantee_*   attempts to falsify a stated safety guarantee.
//                       A FAILING test is a finding (the guarantee was falsified).
//   audit_characterize_* records observed behaviour the report relies on.
//                       These are expected to pass.
use super::*;
use crate::config::{self, Action, Command, Config, Hook, HookFailure, Mode};

const PROFILE: &str = include_str!("../../config/obtuse.toml");

fn profile(mode: Mode) -> Config {
    let mut config: Config = toml::from_str(PROFILE).unwrap();
    config.mode = mode;
    config.validate().unwrap();
    config
}

fn sample(status: Option<&str>, charge: Option<&str>, at_ms: u64) -> Sample {
    let mut sample = Sample {
        wall_ms: 1_700_000_000_000 + at_ms,
        acquired_boot_ms: Some(at_ms),
        ..Sample::default()
    };
    match status {
        Some(status) => {
            sample.raw.insert("ups.status".into(), status.into());
        }
        None => sample.error = Some("audit: NUT unavailable".into()),
    }
    if let Some(charge) = charge {
        sample.raw.insert("battery.charge".into(), charge.into());
    }
    sample
}

fn at(engine: &mut Engine<'_>, ms: u64, status: Option<&str>) -> Decision {
    at_charge(engine, ms, status, None)
}

fn at_charge(engine: &mut Engine<'_>, ms: u64, status: Option<&str>, charge: Option<&str>) -> Decision {
    engine.step(
        sample(status, charge, ms),
        Clock {
            boot_ms: ms,
            wall_ms: 1_700_000_000_000 + ms,
        },
    )
}

fn shutdowns(decision: &Decision) -> usize {
    decision
        .effects
        .iter()
        .filter(|effect| matches!(effect.kind, EffectKind::Shutdown { .. }))
        .count()
}

fn has_event(decision: &Decision, name: &str) -> bool {
    decision.audit.iter().any(|row| row["event"] == name)
}

fn persist(state: &State) -> State {
    serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
}

fn fail_shutdown_receipts(engine: &mut Engine<'_>, decision: Decision) {
    for effect in decision.effects {
        if matches!(effect.kind, EffectKind::Shutdown { .. }) {
            engine.receipt(Receipt {
                id: effect.id,
                pick: effect.pick,
                workload: None,
                recovery: false,
                outcome: Outcome::Failed,
                alarm: false,
                detail: "audit: helper failed".into(),
            });
        }
    }
}

/// C1. A live shutdown commits during an outage. Utility power returns before the
/// host halts (or the host halts and later boots on restored power). On every
/// subsequent boot the restored state forces an immediately due preparation and
/// commits a new shutdown on the first sample, whatever the power state.
#[test]
fn audit_guarantee_reboot_on_restored_power_does_not_recommit_shutdown() {
    let config = profile(Mode::HostShutdown);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut first_commit = None;
    for second in (0..=40).step_by(2) {
        let decision = at(&mut engine, second * 1000, Some("OB"));
        if shutdowns(&decision) > 0 && first_commit.is_none() {
            first_commit = Some(second);
        }
    }
    assert_eq!(first_commit, Some(30), "baseline: live commit at 30 s of outage");
    // Power returns; the host has not finished halting yet.
    for second in (42..=60).step_by(2) {
        at(&mut engine, second * 1000, Some("OL"));
    }
    let mut saved = persist(&engine.state);
    let mut commits_per_boot = vec![];
    for boot in 2..=4 {
        saved.restore(format!("boot-{boot}"), 15_000);
        let mut next = Engine::new(&config, saved);
        let mut commits = 0;
        // Ten minutes of healthy, confirmed utility power after boot.
        for second in (16..=616).step_by(2) {
            commits += shutdowns(&at(&mut next, second * 1000, Some("OL")));
        }
        commits_per_boot.push(commits);
        saved = persist(&next.state);
    }
    println!("AUDIT C1 live commits per subsequent boot on restored power: {commits_per_boot:?}; outage_ms persisted={:?} committed={}", saved.outage_ms, saved.committed);
    assert_eq!(
        commits_per_boot,
        vec![0, 0, 0],
        "each boot on healthy power commits a new host shutdown (boot loop)"
    );
}

/// C1 (dry run variant): the same restored state produces a simulated
/// commitment on the first sample after any reboot, polluting the audit.
#[test]
fn audit_characterize_dry_run_reboot_after_unclosed_outage_simulates_commit() {
    let config = profile(Mode::DryRun);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    for second in (0..=20).step_by(2) {
        at(&mut engine, second * 1000, Some("OB"));
    }
    let mut saved = persist(&engine.state);
    saved.restore("boot-2".into(), 15_000);
    let mut next = Engine::new(&config, saved);
    let decision = at(&mut next, 16_000, Some("OL"));
    let committed: Vec<_> = decision.audit.iter().filter(|row| row["event"] == "shutdown_committed").collect();
    println!("AUDIT C1 dry-run first sample after reboot on OL: {committed:?}");
    assert_eq!(shutdowns(&decision), 1);
    assert_eq!(committed.len(), 1);
}

/// C2. A committed shutdown whose helper fails, or whose process dies between
/// persisting the commitment and invoking the helper, is never issued again.
#[test]
fn audit_guarantee_committed_shutdown_is_retried_after_failure() {
    let config = profile(Mode::HostShutdown);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut issued = 0;
    for second in (0..=30).step_by(2) {
        let decision = at(&mut engine, second * 1000, Some("OB"));
        issued += shutdowns(&decision);
        fail_shutdown_receipts(&mut engine, decision);
    }
    assert_eq!(issued, 1);
    let mut later = 0;
    // Five more minutes on battery, ending in low battery.
    for second in (32..=330).step_by(2) {
        let status = if second > 300 { "OB LB" } else { "OB" };
        let decision = at(&mut engine, second * 1000, Some(status));
        later += shutdowns(&decision);
        fail_shutdown_receipts(&mut engine, decision);
    }
    println!("AUDIT C2 shutdown requests after a failed helper over 300 s incl. OB LB: {later}; phase={:?}", engine.state.phase);
    assert!(later > 0, "failed shutdown is never retried, even at low battery");
}

#[test]
fn audit_guarantee_committed_shutdown_is_reissued_after_same_boot_restart() {
    let config = profile(Mode::HostShutdown);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    for second in (0..=30).step_by(2) {
        at(&mut engine, second * 1000, Some("OB"));
    }
    assert!(engine.state.committed);
    // Process killed after the durable write and before execute::shutdown ran.
    let mut saved = persist(&engine.state);
    saved.restore("boot-1".into(), 31_000);
    let mut restarted = Engine::new(&config, saved);
    let mut issued = 0;
    for second in (32..=330).step_by(2) {
        let status = if second > 300 { "OB LB" } else { "OB" };
        issued += shutdowns(&at(&mut restarted, second * 1000, Some(status)));
    }
    println!("AUDIT C2 shutdown requests after same-boot restart with persisted commitment: {issued}");
    assert!(issued > 0, "persisted commitment suppresses every later shutdown request");
}

/// Obtuse profile: the shutdown deadline must survive repeated same-boot restarts.
#[test]
fn audit_guarantee_obtuse_deadline_survives_restart_storm() {
    let config = profile(Mode::DryRun);
    let mut state = State::new("boot-1".into());
    let mut committed_at = None;
    let mut ms = 0;
    while ms <= 60_000 && committed_at.is_none() {
        let mut engine = Engine::new(&config, state);
        // Each process instance lives for two samples (about 3 s) before being killed.
        for _ in 0..2 {
            if shutdowns(&at(&mut engine, ms, Some("OB"))) > 0 && committed_at.is_none() {
                committed_at = Some(ms);
            }
            ms += 1500;
        }
        state = persist(&engine.state);
        state.restore("boot-1".into(), ms);
    }
    println!("AUDIT obtuse commit under restart storm at {committed_at:?} ms");
    assert!(committed_at.is_some_and(|t| (30_000..=31_500).contains(&t)));
}

/// C8. Rules built on `duration_secs` (rather than outage_elapsed) lose their
/// continuous timer on every restart. A crash loop can postpone them forever.
#[test]
fn audit_guarantee_duration_gate_survives_restart() {
    let mut config = profile(Mode::DryRun);
    config.rules.retain(|rule| rule.id == "confirm_online");
    config.rules.push(
        toml::from_str(
            r#"
id = "battery_for_20"
when = "battery"
duration_secs = 20
recover_when = "online"
severity = "critical"
actions = ["graceful"]
"#,
        )
        .unwrap(),
    );
    config.validate().unwrap();
    let mut state = State::new("boot-1".into());
    let mut committed = false;
    let mut ms = 0;
    while ms <= 120_000 && !committed {
        let mut engine = Engine::new(&config, state);
        for _ in 0..8 {
            committed |= shutdowns(&at(&mut engine, ms, Some("OB"))) > 0;
            ms += 2000;
        }
        state = persist(&engine.state);
        state.restore("boot-1".into(), ms);
    }
    println!("AUDIT C8 duration_secs=20 rule committed within 120 s with restarts every 16 s: {committed}");
    assert!(committed, "duration-gated protective rule never fires under periodic restarts");
}

/// Flapping and contradictory status must not reset the outage clock.
#[test]
fn audit_guarantee_flapping_and_contradictory_status_cannot_postpone_commit() {
    let config = profile(Mode::DryRun);
    let patterns: [&[Option<&str>]; 4] = [
        &[Some("OB"), Some("OL")],
        &[Some("OB"), Some("OL OB")],
        &[Some("OB"), None, Some("WAIT")],
        &[Some("OB"), Some("OL"), Some(""), Some("ol"), Some("OB OL LB")],
    ];
    for pattern in patterns {
        let mut engine = Engine::new(&config, State::new("boot-1".into()));
        let mut committed = None;
        for step in 0..60u64 {
            let status = pattern[step as usize % pattern.len()];
            if shutdowns(&at(&mut engine, step * 2000, status)) > 0 {
                committed = Some(step * 2000);
                break;
            }
        }
        println!("AUDIT flapping pattern {pattern:?} committed at {committed:?} ms");
        assert!(committed.is_some_and(|t| t <= 32_000), "{pattern:?}");
    }
}

/// C-cancel. Validation accepts a cancellation rule whose sample gate can
/// complete before the engine's own two-sample online confirmation. The cancel
/// pick is then discarded and, with max_runs = 1, never re-issued.
#[test]
fn audit_guarantee_accepted_cancel_rule_can_cancel_preparation() {
    let mut config = profile(Mode::HostShutdown);
    config
        .rules
        .iter_mut()
        .find(|rule| rule.id == "confirm_online")
        .unwrap()
        .samples = 1;
    config.validate().unwrap();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    for second in (0..=20).step_by(2) {
        at(&mut engine, second * 1000, Some("OB"));
    }
    assert!(engine.state.preparation.is_some());
    let mut cancelled = false;
    let mut committed = false;
    for second in (22..=60).step_by(2) {
        let decision = at(&mut engine, second * 1000, Some("OL"));
        cancelled |= has_event(&decision, "shutdown_cancelled");
        committed |= shutdowns(&decision) > 0;
    }
    println!("AUDIT cancel(samples=1): cancelled={cancelled} committed_on_restored_power={committed}");
    assert!(cancelled && !committed);
}

fn hook(workload: &str) -> Hook {
    Hook {
        command: Command {
            argv: vec!["/bin/true".into()],
            timeout_ms: 100,
            cwd: None,
            env: Default::default(),
            uid: None,
            gid: None,
        },
        workload: workload.into(),
        critical: false,
        order: 0,
        parallel_group: None,
        failure: HookFailure::Continue,
    }
}

fn overlapping_recovery_config() -> Config {
    let mut config = profile(Mode::HostShutdown);
    config.rules.clear();
    for name in ["stop_a", "start_a", "stop_b", "start_b"] {
        config.hooks.insert(name.into(), hook("shared"));
    }
    for (action, kind) in [
        ("stop_a", Action::Mitigate { hook: "stop_a".into() }),
        ("start_a", Action::Recover { hook: "start_a".into() }),
        ("stop_b", Action::Mitigate { hook: "stop_b".into() }),
        ("start_b", Action::Recover { hook: "start_b".into() }),
    ] {
        config.actions.insert(action.into(), kind);
    }
    config.conditions.insert(
        "charge_high".into(),
        config::Condition::Numeric {
            metric: "battery.charge".into(),
            op: config::Compare::Ge,
            value: 65.0,
        },
    );
    config.conditions.insert(
        "ready".into(),
        config::Condition::All {
            of: vec!["online".into(), "charge_high".into()],
        },
    );
    for (id, when, stop, start) in [
        ("rule_a", "charge_under_50", "stop_a", "start_a"),
        ("rule_b", "overload", "stop_b", "start_b"),
    ] {
        config.rules.push(
            toml::from_str(&format!(
                "id = \"{id}\"\nwhen = \"{when}\"\nrecover_when = \"ready\"\nactions = [\"{stop}\"]\nrecovery_actions = [\"{start}\"]\n"
            ))
            .unwrap(),
        );
    }
    config.recovery.stability_secs = 1;
    config.recovery.interval_secs = 1;
    config.recovery.observe_secs = 1;
    config.recovery.attempts = 2;
    config.recovery.window_secs = 600;
    config.recovery.reset_secs = 31_536_000;
    config.recovery.lockout = true;
    config.recovery.release_secs = Some(600);
    config.validate().unwrap();
    config
}

/// Recovery budget under overlapping rules, random hook outcomes and random
/// same-boot restarts: never more than `attempts` recovery dispatches in any window.
#[test]
fn audit_guarantee_recovery_budget_holds_across_overlap_and_restarts() {
    let config = overlapping_recovery_config();
    let mut worst = 0;
    let mut total_dispatches = 0;
    for seed in 1..=40u64 {
        let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut state = State::new("boot-1".into());
        let mut engine = Engine::new(&config, state.clone());
        let mut dispatches: Vec<u64> = vec![];
        let mut ms = 0u64;
        while ms < 6 * 3_600_000 {
            ms += 1000 + next() % 3000;
            let charge = ["30", "48", "70", "90", "90", "90"][(next() % 6) as usize];
            let status = ["OL", "OL", "OL", "OL OVER", "OB"][(next() % 5) as usize];
            let decision = at_charge(&mut engine, ms, Some(status), Some(charge));
            for effect in decision.effects {
                if let EffectKind::Hook { recovery, .. } = effect.kind {
                    if recovery {
                        dispatches.push(ms);
                    }
                    let outcome = [Outcome::Changed, Outcome::Noop, Outcome::Failed, Outcome::Changed]
                        [(next() % 4) as usize];
                    engine.receipt(Receipt {
                        id: effect.id,
                        pick: effect.pick,
                        workload: Some("shared".into()),
                        recovery,
                        outcome,
                        alarm: false,
                        detail: "audit".into(),
                    });
                }
            }
            if next() % 50 == 0 {
                state = persist(&engine.state);
                state.restore("boot-1".into(), ms);
                engine = Engine::new(&config, state.clone());
            }
        }
        total_dispatches += dispatches.len();
        for (i, start) in dispatches.iter().enumerate() {
            let in_window = dispatches[i..]
                .iter()
                .take_while(|t| **t < start + 600_000)
                .count();
            worst = worst.max(in_window);
        }
    }
    println!("AUDIT recovery fuzz: 40 seeds x 6 h, {total_dispatches} recovery dispatches, worst count in any 600 s window = {worst} (budget 2)");
    assert!(total_dispatches > 0, "fuzz must exercise recovery");
    assert!(worst <= 2);
}

/// C6. After an uncertain mitigation the documented operator reset
/// (reset-lockout) clears attempts and lockout only. Recovery stays blocked.
#[test]
fn audit_characterize_uncertain_ownership_has_no_cli_release() {
    let config = overlapping_recovery_config();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let decision = at_charge(&mut engine, 1000, Some("OL"), Some("30"));
    for effect in decision.effects {
        engine.receipt(Receipt {
            id: effect.id,
            pick: effect.pick,
            workload: Some("shared".into()),
            recovery: false,
            outcome: Outcome::Uncertain,
            alarm: false,
            detail: "audit timeout".into(),
        });
    }
    // Equivalent of `reset-lockout shared` (runtime.rs reset.json handling).
    let work = engine.state.workloads.get_mut("shared").unwrap();
    work.locked_ms = None;
    work.attempts_ms.clear();
    let mut recoveries = 0;
    for second in 2..3600u64 {
        let decision = at_charge(&mut engine, second * 1000, Some("OL"), Some("90"));
        recoveries += decision
            .effects
            .iter()
            .filter(|e| matches!(e.kind, EffectKind::Hook { recovery: true, .. }))
            .count();
    }
    assert_eq!(recoveries, 0);
    assert_eq!(engine.state.workloads["shared"].ownership, Ownership::Uncertain);
}

/// `exec` actions are not classified as protective: an arbitrary command may be
/// driven by an advisory metric and repeated up to 1000 times per activation.
#[test]
fn audit_characterize_exec_bypasses_trust_and_once_per_activation() {
    let mut config = profile(Mode::HostShutdown);
    config.conditions.insert(
        "load_high".into(),
        config::Condition::Numeric {
            metric: "ups.load".into(),
            op: config::Compare::Gt,
            value: 5.0,
        },
    );
    config.actions.insert(
        "stop_service".into(),
        Action::Exec {
            command: Command {
                argv: vec!["/usr/bin/systemctl".into(), "stop".into(), "example".into()],
                timeout_ms: 5000,
                cwd: None,
                env: Default::default(),
                uid: None,
                gid: None,
            },
        },
    );
    config.rules.push(
        toml::from_str("id = \"advisory_exec\"\nwhen = \"load_high\"\nmax_runs = 1000\nactions = [\"stop_service\"]\n").unwrap(),
    );
    assert!(config.validate().is_ok(), "advisory metric drives exec");
    config.actions.insert(
        "stop_service".into(),
        Action::Mitigate { hook: "x".into() },
    );
    config.hooks.insert("x".into(), hook("w"));
    assert!(config.validate().is_err(), "same policy rejected for a protective action");
}

/// The engine must reject stale snapshots.
#[test]
fn audit_guarantee_stale_snapshot_is_degraded() {
    let config = profile(Mode::DryRun);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    at(&mut engine, 0, Some("OB"));
    let mut old = sample(Some("OL"), None, 1_000);
    old.acquired_boot_ms = Some(1_000);
    let decision = engine.step(old.clone(), Clock { boot_ms: 20_000, wall_ms: 0 });
    assert!(engine.state.loss_ms.is_some());
    assert!(!has_event(&decision, "shutdown_cancelled"));
}
