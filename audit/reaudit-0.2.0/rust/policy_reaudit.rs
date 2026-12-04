// NUT Guardian 0.2.0 independent re-audit: policy engine regression tests.
// Injected as a child module of `policy` by audit/reaudit-0.2.0/run_rust_reaudit.sh.
// Written independently of the remediation's own tests.
//
// Naming:
//   reaudit_guarantee_*     tries to falsify a safety property. A FAILURE is a finding.
//   reaudit_characterize_*  records observed behavior the report relies on. Should pass.
//   reaudit_replacement_*   behavioral replacement for an obsolete original characterization.
use super::*;
use crate::config::{Action, Command, Config, Hook, HookFailure, Mode};

const PROFILE: &str = include_str!("../../config/obtuse.toml");
const V010_STATE: &str = include_str!("fixtures/v0.1.0-new_boot_recommit-state.json");

fn profile(mode: Mode) -> Config {
    let mut config: Config = toml::from_str(PROFILE).unwrap();
    config.mode = mode;
    config.validate().unwrap();
    config
}

fn notify_action() -> Action {
    Action::Notify {
        command: Command {
            argv: vec!["/bin/false".into()],
            timeout_ms: 100,
            cwd: None,
            env: Default::default(),
            uid: None,
            gid: None,
        },
        template: String::new(),
        retries: 0,
    }
}

fn sample(status: Option<&str>, at_ms: u64) -> Sample {
    let mut sample = Sample {
        wall_ms: 1_700_000_000_000 + at_ms,
        acquired_boot_ms: Some(at_ms),
        ..Sample::default()
    };
    match status {
        Some(status) => {
            sample.raw.insert("ups.status".into(), status.into());
            sample.raw.insert("battery.charge".into(), "100".into());
        }
        None => sample.error = Some("reaudit: NUT unavailable".into()),
    }
    sample
}

fn step(engine: &mut Engine<'_>, ms: u64, status: Option<&str>) -> Decision {
    engine.step(sample(status, ms), Clock { boot_ms: ms, wall_ms: 1_700_000_000_000 + ms })
}

fn shutdown_effects(decision: &Decision) -> Vec<Effect> {
    decision
        .effects
        .iter()
        .filter(|effect| matches!(effect.kind, EffectKind::Shutdown { .. }))
        .cloned()
        .collect()
}

fn answer(engine: &mut Engine<'_>, decision: &Decision, outcome: Option<Outcome>) -> usize {
    let effects = shutdown_effects(decision);
    if let Some(outcome) = outcome {
        for effect in &effects {
            engine.receipt(Receipt {
                id: effect.id.clone(),
                pick: effect.pick.clone(),
                workload: None,
                recovery: false,
                outcome,
                alarm: false,
                detail: "reaudit mock broker".into(),
            });
        }
    }
    effects.len()
}

fn events(decision: &Decision, name: &str) -> usize {
    decision.audit.iter().filter(|row| row["event"] == name).count()
}

fn persist(state: &State) -> State {
    serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
}

/// Drive a fresh boot-1 outage on battery until the first shutdown request, answering it with `first`.
fn committed_engine<'a>(config: &'a Config, first: Option<Outcome>) -> (Engine<'a>, u64) {
    let mut engine = Engine::new(config, State::new("boot-1".into()));
    for second in (0..=40).step_by(2) {
        let decision = step(&mut engine, second * 1000, Some("OB"));
        if answer(&mut engine, &decision, first) > 0 {
            return (engine, second * 1000);
        }
    }
    panic!("profile never committed");
}

// ------------------------------------------------------------------ F-01

/// A new boot after an accepted, failed or in-flight live shutdown must not commit on restored power.
#[test]
fn reaudit_guarantee_new_boot_after_any_shutdown_stage_does_not_commit_on_utility() {
    let config = profile(Mode::HostShutdown);
    for (label, outcome) in [
        ("accepted", Some(Outcome::Changed)),
        ("rejected", Some(Outcome::Failed)),
        ("uncertain", Some(Outcome::Uncertain)),
        ("in-flight", None),
    ] {
        let (mut engine, at) = committed_engine(&config, outcome);
        // Several more battery samples so failed/uncertain retries progress to terminal.
        for second in (at / 1000 + 2..=at / 1000 + 60).step_by(2) {
            let decision = step(&mut engine, second * 1000, Some("OB"));
            answer(&mut engine, &decision, outcome);
        }
        let mut saved = persist(&engine.state);
        let stage = saved.shutdown_execution.as_ref().map(|item| item.stage);
        saved.restore("boot-2".into(), 12_000);
        assert!(saved.previous_boot.is_some(), "history retained");
        let mut next = Engine::new(&config, saved);
        let mut requests = 0;
        for second in (13..=613).step_by(2) {
            let decision = step(&mut next, second * 1000, Some("OL"));
            requests += answer(&mut next, &decision, Some(Outcome::Changed));
        }
        println!("REAUDIT F-01 prior stage {label} ({stage:?}) -> requests on new boot with utility power over 600 s: {requests}");
        assert_eq!(requests, 0, "{label}");
        assert!(!next.state.committed && next.state.outage_ms.is_none());
    }
}

/// The preserved 0.1.0 state file written by the original boot-loop fixture is upgraded safely.
#[test]
fn reaudit_guarantee_original_v010_boot_loop_state_is_inert_on_new_boot() {
    let config = profile(Mode::HostShutdown);
    let mut saved: State = serde_json::from_str(V010_STATE).expect("0.1.0 state remains readable");
    assert!(saved.outage_ms.is_some(), "fixture contains the unclosed outage that caused F-01");
    saved.restore("boot-reaudit".into(), 5_000);
    let mut engine = Engine::new(&config, saved);
    let mut requests = 0;
    for second in (6..=306).step_by(2) {
        requests += shutdown_effects(&step(&mut engine, second * 1000, Some("OL"))).len();
    }
    println!("REAUDIT F-01 original 0.1.0 fixture on new boot with utility: {requests} requests");
    assert_eq!(requests, 0);
}

/// A same-boot restart with a legacy (0.1.0) commitment and no execution record
/// must not request shutdown on utility power, but must on battery.
#[test]
fn reaudit_characterize_legacy_same_boot_commitment_needs_current_battery_evidence() {
    let config = profile(Mode::HostShutdown);
    let mut legacy = State::new("boot-1".into());
    legacy.committed = true;
    legacy.outage_ms = Some(1_000);
    legacy.last_power = Some(crate::nut::Power::Battery);
    let mut online = Engine::new(&config, persist(&legacy));
    let mut requests_online = 0;
    for second in (40..=100).step_by(2) {
        requests_online += shutdown_effects(&step(&mut online, second * 1000, Some("OL"))).len();
    }
    let mut battery = Engine::new(&config, persist(&legacy));
    let requests_battery = shutdown_effects(&step(&mut battery, 40_000, Some("OB"))).len();
    println!("REAUDIT legacy commitment: online requests {requests_online}, battery requests {requests_battery}");
    assert_eq!(requests_online, 0);
    assert_eq!(requests_battery, 1);
}

/// A genuine outage that continues after the reboot still produces protection,
/// timed from the new boot's first battery evidence.
#[test]
fn reaudit_guarantee_new_boot_on_continued_battery_still_commits() {
    let config = profile(Mode::HostShutdown);
    let (mut engine, _) = committed_engine(&config, Some(Outcome::Changed));
    let mut saved = persist(&engine.state);
    saved.restore("boot-2".into(), 20_000);
    engine = Engine::new(&config, saved);
    let mut first = None;
    for second in (21..=120).step_by(2) {
        if !shutdown_effects(&step(&mut engine, second * 1000, Some("OB"))).is_empty() && first.is_none() {
            first = Some(second - 21);
        }
    }
    println!("REAUDIT F-01 continued battery after boot: first request {first:?} s after first post-boot sample");
    assert!(first.is_some_and(|delay| (28..=34).contains(&delay)));
    // Low battery on the new boot is immediate.
    let (engine, _) = committed_engine(&config, Some(Outcome::Changed));
    let mut saved = persist(&engine.state);
    saved.restore("boot-3".into(), 20_000);
    let mut engine = Engine::new(&config, saved);
    let decision = step(&mut engine, 21_000, Some("OB LB"));
    assert_eq!(shutdown_effects(&decision).len(), 1, "LB on first post-boot sample is immediate");
}

/// A reboot in the middle of an outage restarts the outage clock (the prior boot's elapsed
/// outage time is history only). Characterizes the extension a crash-reboot grants.
#[test]
fn reaudit_characterize_unexpected_reboot_mid_outage_restarts_outage_clock() {
    let config = profile(Mode::HostShutdown);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    for second in (0..=24).step_by(2) {
        assert!(shutdown_effects(&step(&mut engine, second * 1000, Some("OB"))).is_empty());
    }
    let mut saved = persist(&engine.state);
    saved.restore("boot-2".into(), 40_000);
    let mut engine = Engine::new(&config, saved);
    let mut first = None;
    for second in (41..=120).step_by(2) {
        if !shutdown_effects(&step(&mut engine, second * 1000, Some("OB"))).is_empty() && first.is_none() {
            first = Some(second);
        }
    }
    println!("REAUDIT reboot 24 s into outage: request at boot-2 t={first:?} s (prior boot elapsed outage not credited)");
    assert!(first.is_some_and(|t| t >= 41 + 28));
}

/// With UPS communication unavailable after the reboot, history never authorizes shutdown.
/// The Obtuse profile sets no unknown-power policy, so a genuine outage with absent telemetry
/// is not protected on the new boot; with the policy configured, it is.
#[test]
fn reaudit_characterize_new_boot_without_telemetry_uses_only_explicit_unknown_power_policy() {
    let mut results = vec![];
    for policy in [None, Some(60)] {
        let mut config = profile(Mode::HostShutdown);
        config.shutdown.unknown_power_shutdown_secs = policy;
        config.validate().unwrap();
        let (engine, _) = committed_engine(&config, Some(Outcome::Changed));
        let mut saved = persist(&engine.state);
        saved.restore("boot-2".into(), 20_000);
        let mut engine = Engine::new(&config, saved);
        let mut first = None;
        for second in (21..=621).step_by(2) {
            if !shutdown_effects(&step(&mut engine, second * 1000, None)).is_empty() && first.is_none() {
                first = Some(second - 21);
            }
        }
        results.push((policy, first));
    }
    println!("REAUDIT F-01 unavailable telemetry after boot: (unknown_power_shutdown_secs, first request s) = {results:?}");
    assert_eq!(results[0].1, None);
    assert!(results[1].1.is_some_and(|delay| (58..=64).contains(&delay)));
}

/// Contradictory, stale, garbage and missing initial telemetry on a new boot cannot revive history.
#[test]
fn reaudit_guarantee_contradictory_or_stale_initial_telemetry_cannot_revive_history() {
    let config = profile(Mode::HostShutdown);
    let (engine, _) = committed_engine(&config, Some(Outcome::Changed));
    let base = persist(&engine.state);
    for (label, status, stale) in [
        ("contradictory OL OB", Some("OL OB"), false),
        ("empty status", Some(""), false),
        ("unknown token", Some("BOGUS"), false),
        ("stale OB", Some("OB"), true),
        ("absent", None, false),
    ] {
        let mut saved = persist(&base);
        saved.restore("boot-2".into(), 20_000);
        let mut engine = Engine::new(&config, saved);
        let mut requests = 0;
        for second in (21..=141).step_by(2) {
            let ms = second * 1000;
            let mut s = sample(status, ms);
            if stale {
                s.acquired_boot_ms = Some(ms.saturating_sub(60_000));
            }
            let decision = engine.step(s, Clock { boot_ms: ms, wall_ms: 1_700_000_000_000 + ms });
            requests += shutdown_effects(&decision).len();
        }
        println!("REAUDIT F-01 initial telemetry '{label}' for 120 s after boot: {requests} requests");
        assert_eq!(requests, 0, "{label}");
    }
}

/// Repeated boot changes retain only the newest history and never accumulate authority.
#[test]
fn reaudit_guarantee_repeated_boot_changes_do_not_accumulate_authority() {
    let config = profile(Mode::HostShutdown);
    let (engine, _) = committed_engine(&config, Some(Outcome::Changed));
    let mut saved = persist(&engine.state);
    let mut requests = 0;
    for boot in 2..=12 {
        saved.restore(format!("boot-{boot}"), 10_000);
        let mut engine = Engine::new(&config, saved);
        // Each boot sees one OB sample then reboots (e.g. a crash loop) before any deadline.
        requests += shutdown_effects(&step(&mut engine, 11_000, Some("OB"))).len();
        requests += shutdown_effects(&step(&mut engine, 13_000, Some("OL"))).len();
        saved = persist(&engine.state);
    }
    let history = saved.previous_boot.as_ref().map(|h| h.boot_id.clone());
    println!("REAUDIT F-01 11 boot changes: {requests} requests; last history boot {history:?}");
    assert_eq!(requests, 0);
    assert_eq!(history.as_deref(), Some("boot-11"));
}

/// Same-boot application restart keeps the protective deadline and does not duplicate accepted requests.
#[test]
fn reaudit_guarantee_same_boot_restart_preserves_deadline_and_acceptance() {
    let config = profile(Mode::HostShutdown);
    // Restart every 4 s through an outage; first request must still be near 30 s.
    let mut state = State::new("boot-1".into());
    let mut first = None;
    let mut ms = 0;
    while ms <= 60_000 && first.is_none() {
        let mut engine = Engine::new(&config, state);
        for _ in 0..2 {
            let decision = step(&mut engine, ms, Some("OB"));
            if answer(&mut engine, &decision, Some(Outcome::Changed)) > 0 && first.is_none() {
                first = Some(ms);
            }
            ms += 2000;
        }
        state = persist(&engine.state);
        state.restore("boot-1".into(), ms);
    }
    let mut engine = Engine::new(&config, state);
    let mut duplicates = 0;
    for second in (ms / 1000..ms / 1000 + 300).step_by(2) {
        duplicates += shutdown_effects(&step(&mut engine, second * 1000, Some("OB LB"))).len();
    }
    println!("REAUDIT restart storm: first request {first:?} ms; requests after acceptance + restart: {duplicates}");
    assert!(first.is_some_and(|t| t <= 32_000));
    assert_eq!(duplicates, 0);
}

// ------------------------------------------------------------------ F-02

/// Rejected requests are retried, bounded by shutdown.attempts, then reported once as terminal.
#[test]
fn reaudit_guarantee_rejections_retry_boundedly_then_terminal_alert_once() {
    for outcome in [Outcome::Failed, Outcome::Uncertain] {
        let mut config = profile(Mode::HostShutdown);
        config.actions.insert("page".into(), notify_action());
        config.shutdown.failure_notify = vec!["page".into()];
        config.validate().unwrap();
        let (mut engine, at) = committed_engine(&config, Some(outcome));
        let mut times = vec![at];
        let mut terminal = 0;
        let mut alerts = 0;
        for ms in (at + 500..at + 3_600_000).step_by(500) {
            let decision = step(&mut engine, ms, Some(if ms > at + 600_000 { "OB LB" } else { "OB" }));
            if answer(&mut engine, &decision, Some(outcome)) > 0 {
                times.push(ms);
            }
            terminal += events(&decision, "shutdown_terminal_failure");
            alerts += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify)).count();
        }
        let gaps: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
        println!("REAUDIT F-02 {outcome:?}: {} requests, gaps {gaps:?} ms, terminal events {terminal}, failure alerts {alerts}, phase {:?}",
            times.len(), engine.state.phase);
        assert_eq!(times.len(), usize::from(config.shutdown.attempts));
        assert!(gaps.iter().all(|gap| *gap >= config.shutdown.retry_secs * 1000));
        assert_eq!((terminal, alerts), (1, 1));
        assert_eq!(engine.state.phase, Phase::ShutdownFailed);
    }
}

/// Acceptance is sticky: no duplicates, even after rejection history and duplicate receipts.
#[test]
fn reaudit_guarantee_acceptance_after_rejections_stops_requests_and_duplicates_are_inert() {
    let config = profile(Mode::HostShutdown);
    let (mut engine, at) = committed_engine(&config, Some(Outcome::Failed));
    let mut requests = 1;
    let mut accepted_id = None;
    for ms in (at + 1000..at + 600_000).step_by(1000) {
        let decision = step(&mut engine, ms, Some("OB"));
        let effects = shutdown_effects(&decision);
        if !effects.is_empty() {
            requests += 1;
            let outcome = if requests == 3 { Outcome::Changed } else { Outcome::Failed };
            answer(&mut engine, &decision, Some(outcome));
            if outcome == Outcome::Changed {
                accepted_id = Some(effects[0].clone());
            }
        }
    }
    // Replay a duplicate acceptance and a late failure for the accepted id.
    let effect = accepted_id.unwrap();
    for outcome in [Outcome::Changed, Outcome::Failed, Outcome::Uncertain] {
        engine.receipt(Receipt { id: effect.id.clone(), pick: effect.pick.clone(), workload: None, recovery: false, outcome, alarm: false, detail: "late".into() });
    }
    let mut later = 0;
    for ms in (at + 600_000..at + 900_000).step_by(1000) {
        later += shutdown_effects(&step(&mut engine, ms, Some("OB LB"))).len();
    }
    let stage = engine.state.shutdown_execution.as_ref().unwrap().stage;
    println!("REAUDIT F-02 accepted on attempt 3: total requests {requests}, later {later}, stage {stage:?}");
    assert_eq!(requests, 3);
    assert_eq!(later, 0);
    assert_eq!(stage, ShutdownStage::RequestAccepted);
}

/// Process termination at each boundary of one attempt. The total number of requests
/// across a crash loop must stay bounded and protection must not be lost.
#[test]
fn reaudit_guarantee_crash_loop_after_dispatch_is_bounded_and_keeps_requesting() {
    let config = profile(Mode::HostShutdown);
    let (engine, at) = committed_engine(&config, None);
    let mut saved = persist(&engine.state); // checkpoint written after dispatch, before any receipt
    let mut requests = 1;
    let mut ms = at;
    for _crash in 0..20 {
        ms += 3_000; // systemd RestartSec
        saved.restore("boot-1".into(), ms);
        let mut engine = Engine::new(&config, saved);
        let decision = step(&mut engine, ms, Some("OB"));
        requests += shutdown_effects(&decision).len();
        saved = persist(&engine.state); // crash again before the broker answers
    }
    let stage = saved.shutdown_execution.as_ref().unwrap().stage;
    println!("REAUDIT F-02 20 crashes after dispatch: {requests} requests, final stage {stage:?}");
    assert_eq!(requests, usize::from(config.shutdown.attempts));
    assert_eq!(stage, ShutdownStage::TerminalFailure);
}

/// The runtime dispatches the shutdown request before it writes the tmpfs checkpoint.
/// A crash in that window replays from the pre-commit state. Characterize the attempt
/// accounting when every attempt crashes in that window.
#[test]
fn reaudit_characterize_crash_before_checkpoint_resets_attempt_accounting() {
    let config = profile(Mode::HostShutdown);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut ms = 0;
    loop {
        let before = persist(&engine.state);
        let decision = step(&mut engine, ms, Some("OB"));
        if !shutdown_effects(&decision).is_empty() {
            // Crash after hand-off, before checkpoint: restart from `before`.
            let mut requests = 1;
            let mut deadline = vec![];
            let mut saved = before;
            for _ in 0..12 {
                ms += 3_000;
                saved.restore("boot-1".into(), ms);
                let mut engine = Engine::new(&config, persist(&saved));
                let decision = step(&mut engine, ms, Some("OB"));
                requests += shutdown_effects(&decision).len();
                deadline.push(engine.state.shutdown_execution.as_ref().map(|e| (e.deadline_ms, e.attempts)));
            }
            println!("REAUDIT crash-before-checkpoint x12: {requests} requests; (deadline_ms, attempts) per restart {deadline:?}");
            assert_eq!(requests, 13, "each restart re-commits and re-requests with attempts=1");
            return;
        }
        ms += 2000;
    }
}

/// Retries that come due after confirmed utility return are still issued (commit is irrevocable).
#[test]
fn reaudit_characterize_commit_is_irrevocable_after_power_returns() {
    let config = profile(Mode::HostShutdown);
    let (mut engine, at) = committed_engine(&config, Some(Outcome::Failed));
    let mut requests = 0;
    let mut recoveries = 0;
    for ms in (at + 1000..at + 120_000).step_by(1000) {
        let decision = step(&mut engine, ms, Some("OL"));
        requests += answer(&mut engine, &decision, Some(Outcome::Failed));
        recoveries += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Hook { recovery: true, .. })).count();
    }
    println!("REAUDIT commit after power return: {requests} retries issued on OL, committed={}", engine.state.committed);
    assert_eq!(requests, usize::from(config.shutdown.attempts) - 1);
    assert!(engine.state.committed);
    assert_eq!(recoveries, 0);
}

/// After terminal failure, later emergency evidence (OB LB) produces no further request in this boot.
#[test]
fn reaudit_characterize_terminal_failure_is_final_for_the_boot_even_at_low_battery() {
    let config = profile(Mode::HostShutdown);
    let (mut engine, at) = committed_engine(&config, Some(Outcome::Failed));
    let mut ms = at;
    while engine.state.shutdown_execution.as_ref().unwrap().stage != ShutdownStage::TerminalFailure {
        ms += 1000;
        let decision = step(&mut engine, ms, Some("OB"));
        answer(&mut engine, &decision, Some(Outcome::Failed));
    }
    let terminal_after = ms - at;
    let mut later = 0;
    for second in 0..3600 {
        later += shutdown_effects(&step(&mut engine, ms + second * 1000, Some("OB LB"))).len();
    }
    println!("REAUDIT terminal failure reached {terminal_after} ms after first request; requests in following hour incl. OB LB: {later}");
    assert_eq!(later, 0);
}

/// Recovery never resumes after a commitment in the same boot, whatever the outcome.
#[test]
fn reaudit_guarantee_no_recovery_after_commitment() {
    let mut config = profile(Mode::HostShutdown);
    config.hooks.insert("stop".into(), hook("svc"));
    config.hooks.insert("start".into(), hook("svc"));
    config.actions.insert("stop".into(), Action::Mitigate { hook: "stop".into() });
    config.actions.insert("start".into(), Action::Recover { hook: "start".into() });
    config.rules.push(toml::from_str("id = \"shed\"\nwhen = \"battery\"\nrecover_when = \"online\"\nactions = [\"stop\"]\nrecovery_actions = [\"start\"]\npriority = 10\n").unwrap());
    config.validate().unwrap();
    for outcome in [Outcome::Changed, Outcome::Failed] {
        let mut engine = Engine::new(&config, State::new("boot-1".into()));
        let mut recoveries = 0;
        for second in (0..=40).step_by(2) {
            let decision = step(&mut engine, second * 1000, Some("OB"));
            for effect in &decision.effects {
                if let EffectKind::Hook { recovery: false, .. } = effect.kind {
                    engine.receipt(Receipt { id: effect.id.clone(), pick: effect.pick.clone(), workload: Some("svc".into()), recovery: false, outcome: Outcome::Changed, alarm: false, detail: String::new() });
                }
            }
            answer(&mut engine, &decision, Some(outcome));
        }
        assert!(engine.state.committed);
        for second in (42..=7200).step_by(2) {
            let decision = step(&mut engine, second * 1000, Some("OL"));
            answer(&mut engine, &decision, Some(outcome));
            recoveries += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Hook { recovery: true, .. })).count();
        }
        println!("REAUDIT F-02 recovery after commitment ({outcome:?}): {recoveries} recovery hooks over 2 h of utility");
        assert_eq!(recoveries, 0);
    }
}

/// Dry run: commitments are simulated, never DispatchAttempted, and a later incident can simulate again.
#[test]
fn reaudit_characterize_dry_run_execution_never_reaches_dispatch_attempted() {
    let config = profile(Mode::DryRun);
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut simulated = 0;
    let mut stages = BTreeSet::new();
    for cycle in 0..3u64 {
        let base = cycle * 200_000;
        for second in (0..=40).step_by(2) {
            simulated += shutdown_effects(&step(&mut engine, base + second * 1000, Some("OB"))).len();
            if let Some(item) = &engine.state.shutdown_execution {
                stages.insert(format!("{:?}", item.stage));
            }
        }
        for second in (42..=100).step_by(2) {
            simulated += shutdown_effects(&step(&mut engine, base + second * 1000, Some("OL"))).len();
        }
    }
    println!("REAUDIT dry-run: {simulated} simulated requests over 3 incidents; stages seen {stages:?}");
    assert_eq!(simulated, 3);
    assert!(!stages.contains("DispatchAttempted"));
}

/// A same-boot restart under a different mode drops the live execution (fallback-profile relevance).
#[test]
fn reaudit_characterize_mode_change_drops_commitment() {
    let live = profile(Mode::HostShutdown);
    let (engine, _) = committed_engine(&live, Some(Outcome::Failed));
    let dry = profile(Mode::DryRun);
    let engine = Engine::new(&dry, persist(&engine.state));
    println!("REAUDIT mode change host_shutdown->dry_run: committed={} execution={}", engine.state.committed, engine.state.shutdown_execution.is_some());
    assert!(!engine.state.committed && engine.state.shutdown_execution.is_none());
}

// ------------------------------------------------------------------ advisory / amplification

fn hook(workload: &str) -> Hook {
    Hook {
        command: Command { argv: vec!["/bin/true".into()], timeout_ms: 100, cwd: None, env: Default::default(), uid: None, gid: None },
        workload: workload.into(),
        critical: false,
        order: 0,
        parallel_group: None,
        failure: HookFailure::Continue,
    }
}

/// Replacement for audit_characterize_exec_bypasses_trust_and_once_per_activation.
/// Advisory metrics cannot reach exec/notify through any composition, and exec runs once per activation.
#[test]
fn reaudit_replacement_advisory_metrics_cannot_reach_external_actions() {
    let exec = Action::Exec { command: Command { argv: vec!["/bin/true".into()], timeout_ms: 100, cwd: None, env: Default::default(), uid: None, gid: None } };
    let mut rejected = vec![];
    for (label, conditions, rule) in [
        ("direct", "load_high = { kind = \"numeric\", metric = \"ups.load\", op = \"gt\", value = 5 }", "id = \"r\"\nwhen = \"load_high\"\nactions = [\"x\"]\n"),
        ("not", "load_high = { kind = \"numeric\", metric = \"ups.load\", op = \"gt\", value = 5 }\nc = { kind = \"not\", of = \"load_high\" }", "id = \"r\"\nwhen = \"c\"\nactions = [\"x\"]\n"),
        ("any-nested", "load_high = { kind = \"numeric\", metric = \"ups.load\", op = \"gt\", value = 5 }\na = { kind = \"all\", of = [\"battery\", \"load_high\"] }\nc = { kind = \"any\", of = [\"online\", \"a\"] }", "id = \"r\"\nwhen = \"c\"\nactions = [\"x\"]\n"),
        ("recover_when", "load_high = { kind = \"numeric\", metric = \"ups.load\", op = \"gt\", value = 5 }", "id = \"r\"\nwhen = \"battery\"\nrecover_when = \"load_high\"\nactions = [\"log_only\"]\nrecovery_actions = [\"x\"]\n"),
        ("unlisted metric", "u = { kind = \"numeric\", metric = \"ups.realpower.nominal\", op = \"gt\", value = 5 }", "id = \"r\"\nwhen = \"u\"\nactions = [\"x\"]\n"),
        ("exec max_runs", "", "id = \"r\"\nwhen = \"battery\"\nmax_runs = 2\ncooldown_secs = 60\nactions = [\"x\"]\n"),
    ] {
        for action in [exec.clone(), notify_action()] {
            let mut config = profile(Mode::HostShutdown);
            let extra: toml::Table = toml::from_str(conditions).unwrap();
            for (key, value) in extra {
                config.conditions.insert(key, value.try_into().unwrap());
            }
            config.actions.insert("x".into(), action.clone());
            config.actions.insert("log_only".into(), Action::Log { message: "m".into() });
            config.rules.push(toml::from_str(rule).unwrap());
            let ok = config.validate().is_ok();
            let kind = if matches!(action, Action::Exec { .. }) { "exec" } else { "notify" };
            if label == "exec max_runs" && kind == "notify" {
                // Notifications may repeat (max 10, cooldown >= 30 s); this is the reminder path.
                assert!(ok, "bounded notification reminder accepted");
                continue;
            }
            rejected.push((label, kind, !ok));
        }
    }
    println!("REAUDIT advisory/external validation (label, action, rejected): {rejected:?}");
    assert!(rejected.iter().all(|(_, _, r)| *r));
}

/// Activation flapping on a trusted predicate re-arms exec/notify on every activation.
/// Characterize the per-hour amplification bound actually enforced.
#[test]
fn reaudit_characterize_flapping_trusted_predicate_amplifies_external_actions() {
    let mut config = profile(Mode::HostShutdown);
    config.actions.insert("x".into(), Action::Exec { command: Command { argv: vec!["/bin/true".into()], timeout_ms: 100, cwd: None, env: Default::default(), uid: None, gid: None } });
    config.actions.insert("page".into(), notify_action());
    config.conditions.insert("charge_low".into(), toml::from_str::<toml::Table>("c = { kind = \"numeric\", metric = \"battery.charge\", op = \"lt\", value = 50 }").unwrap()["c"].clone().try_into().unwrap());
    config.rules.push(toml::from_str("id = \"flap_exec\"\nwhen = \"charge_low\"\nactions = [\"x\"]\npriority = 1\n").unwrap());
    config.rules.push(toml::from_str("id = \"flap_page\"\nwhen = \"charge_low\"\nactions = [\"page\"]\npriority = 2\n").unwrap());
    config.validate().unwrap();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut execs, mut pages) = (0, 0);
    for i in 0..1800u64 {
        let ms = i * 2000;
        let mut s = sample(Some("OL"), ms);
        s.raw.insert("battery.charge".into(), if i % 2 == 0 { "49" } else { "51" }.into());
        let decision = engine.step(s, Clock { boot_ms: ms, wall_ms: 1_700_000_000_000 + ms });
        execs += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Exec)).count();
        pages += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify)).count();
    }
    println!("REAUDIT flapping battery.charge 49/51 every 2 s for 1 h: {execs} exec effects, {pages} notification effects");
    assert!(execs > 100 && pages > 100, "documents unbounded re-activation amplification");
}

/// Recovery lockout persists across same-boot restart and across a new boot.
#[test]
fn reaudit_guarantee_recovery_lockout_persists_across_restart_and_boot() {
    let config = profile(Mode::HostShutdown);
    let mut state = State::new("boot-1".into());
    state.workloads.insert("svc".into(), Workload { ownership: Ownership::Owned, locked_ms: Some(1000), attempts_ms: vec![500, 900], ..Default::default() });
    let mut same = persist(&state);
    same.restore("boot-1".into(), 5000);
    let mut boot = persist(&state);
    boot.restore("boot-2".into(), 5000);
    for (label, restored) in [("restart", same), ("new boot", boot)] {
        let engine = Engine::new(&config, restored);
        let work = &engine.state.workloads["svc"];
        println!("REAUDIT lockout after {label}: locked_ms={:?} ownership={:?} attempts={:?}", work.locked_ms, work.ownership, work.attempts_ms);
        assert!(work.locked_ms.is_some());
    }
}

/// Replacement for audit_characterize_corrupt_state_discards_protection_history (which counted
/// source occurrences). Behavior: after total state loss the engine starts with uncertain_start,
/// which quarantines automatic recovery until an operator acknowledges; mitigation stays available.
/// Outage history is not reconstructed (information limit): loss of telemetry after such a restart
/// is treated like a first start.
#[test]
fn reaudit_replacement_total_state_loss_quarantines_recovery_until_acknowledged() {
    let mut config = profile(Mode::HostShutdown);
    config.hooks.insert("stop".into(), hook("svc"));
    config.hooks.insert("start".into(), hook("svc"));
    config.actions.insert("stop".into(), Action::Mitigate { hook: "stop".into() });
    config.actions.insert("start".into(), Action::Recover { hook: "start".into() });
    config.rules.push(toml::from_str("id = \"shed\"\nwhen = \"charge_low_on_battery\"\nrecover_when = \"online\"\nactions = [\"stop\"]\nrecovery_actions = [\"start\"]\npriority = 10\n").unwrap());
    config.validate().unwrap();
    let mut lost = State::new("boot-1".into());
    lost.uncertain_start = true; // what runtime does when the initialization marker exists but no copy is usable
    let mut engine = Engine::new(&config, lost);
    let mut mitigations = 0;
    let mut recoveries_quarantined = 0;
    let mut ms = 0;
    for _ in 0..4 {
        let mut s = sample(Some("OB"), ms);
        s.raw.insert("battery.charge".into(), "40".into());
        let decision = engine.step(s, Clock { boot_ms: ms, wall_ms: ms });
        for effect in &decision.effects {
            if let EffectKind::Hook { recovery: false, .. } = effect.kind {
                mitigations += 1;
                engine.receipt(Receipt { id: effect.id.clone(), pick: effect.pick.clone(), workload: Some("svc".into()), recovery: false, outcome: Outcome::Changed, alarm: false, detail: String::new() });
            }
        }
        ms += 2000;
    }
    // Abandon the shutdown path for this check: dry incident on a fresh engine copy without commitment.
    engine.state.committed = false;
    engine.state.shutdown_execution = None;
    engine.state.preparation = None;
    for _ in 0..600 {
        recoveries_quarantined += step(&mut engine, ms, Some("OL")).effects.iter().filter(|e| matches!(e.kind, EffectKind::Hook { recovery: true, .. })).count();
        ms += 2000;
    }
    engine.state.uncertain_start = false; // acknowledge-state-loss
    let mut after_ack = 0;
    for _ in 0..600 {
        after_ack += step(&mut engine, ms, Some("OL")).effects.iter().filter(|e| matches!(e.kind, EffectKind::Hook { recovery: true, .. })).count();
        ms += 2000;
    }
    println!("REAUDIT state-loss quarantine: mitigations={mitigations}, recoveries while uncertain={recoveries_quarantined}, after acknowledgement={after_ack}");
    assert!(mitigations >= 1);
    assert_eq!(recoveries_quarantined, 0);
    assert!(after_ack >= 1);
}
