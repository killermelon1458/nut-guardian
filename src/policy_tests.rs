use crate::config::{self, Action, Command, Config, Hook, HookFailure, Mode, Severity};
use crate::nut::{Beeper, Sample};
use crate::policy::{
    Clock, Decision, EffectKind, Engine, Outcome, Ownership, Phase, Receipt, State,
};

const PROFILE: &str = include_str!("../config/obtuse.toml");

fn profile() -> Config {
    let config: Config = toml::from_str(PROFILE).unwrap();
    config.validate().unwrap();
    config
}
fn state() -> State {
    State::new("synthetic-boot".into())
}

fn observe(
    engine: &mut Engine<'_>,
    seconds: u64,
    status: Option<&str>,
    charge: Option<&str>,
) -> Decision {
    let now = seconds * 1000;
    let mut sample = Sample {
        wall_ms: now,
        ..Sample::default()
    };
    if let Some(status) = status {
        sample.raw.insert("ups.status".into(), status.into());
    } else {
        sample.error = Some("simulated NUT disconnect".into());
    }
    if let Some(charge) = charge {
        sample.raw.insert("battery.charge".into(), charge.into());
    }
    engine.step(
        sample,
        Clock {
            boot_ms: now,
            wall_ms: now,
        },
    )
}

fn shutdown(decision: &Decision) -> Option<bool> {
    decision.effects.iter().find_map(|fx| match fx.kind {
        EffectKind::Shutdown { emergency } => Some(emergency),
        _ => None,
    })
}
fn event(decision: &Decision, name: &str) -> bool {
    decision.audit.iter().any(|row| row["event"] == name)
}

#[test]
fn raw_telemetry_rejects_unknown_or_invalid_values() {
    let mut sample = Sample::default();
    assert_eq!(sample.numeric("battery.charge"), None);
    for reading in ["NaN", "inf", "-1", "absent", "200"] {
        sample.raw.insert("battery.charge".into(), reading.into());
        assert_eq!(sample.numeric("battery.charge"), None);
    }
    for flags in ["OL OB", "OL WAIT", "", "OL malformed"] {
        sample.raw.insert("ups.status".into(), flags.into());
        assert!(sample.flags().is_none());
    }
    sample.raw.insert("ups.status".into(), "OB LB".into());
    sample.raw.insert("battery.charge".into(), "0".into());
    assert_eq!(sample.numeric("battery.charge"), Some(0.0));
    sample.error = Some("stale".into());
    assert_eq!(sample.numeric("battery.charge"), None);
}

#[test]
fn short_outage_then_confirmed_cancellation() {
    let config = profile();
    let mut engine = Engine::new(&config, state());
    observe(&mut engine, 0, Some("OL"), None);
    observe(&mut engine, 2, Some("OL"), None);
    assert!(observe(&mut engine, 4, Some("OB"), None).effects.is_empty());
    observe(&mut engine, 9, Some("OB"), None);
    let result = observe(&mut engine, 19, Some("OB"), None);
    assert!(event(&result, "preparation_started"));
    assert_eq!(engine.state.phase, Phase::ShutdownPending);
    assert!(!event(
        &observe(&mut engine, 21, Some("OL"), None),
        "shutdown_cancelled"
    ));
    assert!(event(
        &observe(&mut engine, 23, Some("OL"), None),
        "shutdown_cancelled"
    ));
    assert_eq!(shutdown(&observe(&mut engine, 35, Some("OL"), None)), None);
    assert!(engine.state.outage_ms.is_none());
}

#[test]
fn outage_and_commitment_survive_restart_and_wall_clock_changes() {
    let config = profile();
    let mut engine = Engine::new(&config, state());
    observe(&mut engine, 10, Some("OB"), None);
    observe(&mut engine, 25, Some("OB"), None);
    let mut saved: State =
        serde_json::from_slice(&serde_json::to_vec(&engine.state).unwrap()).unwrap();
    saved.restore("synthetic-boot".into(), 38000);
    let mut engine = Engine::new(&config, saved);
    assert_eq!(
        engine.state.preparation.as_ref().unwrap().due_ms,
        Some(40000)
    );
    let sample = Sample {
        wall_ms: 1000,
        raw: [("ups.status".into(), "OB".into())].into(),
        error: None,
        acquired_boot_ms: None,
    };
    let result = engine.step(
        sample,
        Clock {
            boot_ms: 40000,
            wall_ms: 1000,
        },
    );
    assert_eq!(shutdown(&result), Some(false));
    assert_eq!(engine.state.phase, Phase::ShutdownCommitted);
    let mut saved = engine.state.clone();
    saved.restore("synthetic-boot".into(), 41000);
    let mut engine = Engine::new(&config, saved);
    assert_eq!(shutdown(&observe(&mut engine, 41, Some("OB"), None)), None);
}

#[test]
fn low_battery_immediate_and_low_charge_requires_consecutive_valid_readings() {
    let config = profile();
    let mut engine = Engine::new(&config, state());
    assert_eq!(
        shutdown(&observe(&mut engine, 0, Some("OB"), Some("49"))),
        None
    );
    assert_eq!(
        shutdown(&observe(&mut engine, 2, Some("OB"), Some("bad"))),
        None
    );
    assert_eq!(
        shutdown(&observe(&mut engine, 4, Some("OB"), Some("49"))),
        None
    );
    assert_eq!(
        shutdown(&observe(&mut engine, 6, Some("OB"), Some("49"))),
        Some(false)
    );
    let mut engine = Engine::new(&config, state());
    assert_eq!(
        shutdown(&observe(&mut engine, 0, Some("OL OB LB"), None)),
        None
    );
    assert_eq!(
        shutdown(&observe(&mut engine, 2, Some("OB LB"), None)),
        Some(true)
    );
    assert_eq!(
        shutdown(&observe(&mut engine, 4, Some("OB LB"), None)),
        None
    );
}

#[test]
fn stale_data_cannot_cancel_or_trigger_status_rules() {
    let config = profile();
    let mut engine = Engine::new(&config, state());
    observe(&mut engine, 0, Some("OB"), None);
    observe(&mut engine, 15, Some("OB"), None);
    let stale = Sample {
        wall_ms: 0,
        raw: [("ups.status".into(), "OL".into())].into(),
        error: None,
        acquired_boot_ms: None,
    };
    engine.step(
        stale.clone(),
        Clock {
            boot_ms: 16000,
            wall_ms: 16000,
        },
    );
    engine.step(
        stale,
        Clock {
            boot_ms: 18000,
            wall_ms: 18000,
        },
    );
    assert_eq!(engine.state.phase, Phase::ShutdownPending);
    assert_eq!(engine.state.online_samples, 0);
}

#[test]
fn loss_while_online_and_battery_loss_use_different_policy() {
    let config = profile();
    let mut engine = Engine::new(&config, state());
    observe(&mut engine, 0, Some("OL"), None);
    observe(&mut engine, 2, None, None);
    assert_eq!(shutdown(&observe(&mut engine, 62, None, None)), None);
    assert!(engine.state.rules["communication_failed"].active);
    let mut engine = Engine::new(&config, state());
    observe(&mut engine, 0, Some("OB"), None);
    observe(&mut engine, 2, None, None);
    let mut saved = engine.state.clone();
    saved.restore("synthetic-boot".into(), 11000);
    let mut engine = Engine::new(&config, saved);
    assert_eq!(shutdown(&observe(&mut engine, 11, None, None)), None);
    assert_eq!(shutdown(&observe(&mut engine, 12, None, None)), Some(false));
    let mut engine = Engine::new(&config, state());
    observe(&mut engine, 0, Some("OB"), None);
    observe(&mut engine, 15, Some("OB"), None);
    observe(&mut engine, 25, None, None);
    assert_eq!(shutdown(&observe(&mut engine, 30, None, None)), Some(false));
}

fn hook_def(critical: bool) -> Hook {
    Hook {
        command: Command {
            argv: vec!["/usr/bin/false".into()],
            timeout_ms: 50,
            cwd: None,
            env: Default::default(),
            uid: None,
            gid: None,
        },
        workload: "shared".into(),
        critical,
        order: 0,
        parallel_group: None,
        failure: HookFailure::Continue,
    }
}

#[test]
fn system_priority_critical_priority_and_emergency_have_bounded_deadlines() {
    for (hook_priority, emergency, expected) in
        [(false, false, 30), (true, false, 40), (true, true, 20)]
    {
        let mut config = profile();
        config.shutdown.hook_priority = hook_priority;
        config.shutdown.max_deferral_secs = 25;
        config.hooks.insert("demo".into(), hook_def(true));
        config.actions.insert(
            "prepare".into(),
            Action::Prepare {
                hooks: vec!["demo".into()],
                shutdown_after_secs: Some(15),
            },
        );
        let mut engine = Engine::new(&config, state());
        observe(&mut engine, 0, Some("OB"), None);
        let prep = observe(&mut engine, 15, Some("OB"), None);
        assert!(prep
            .effects
            .iter()
            .any(|effect| matches!(effect.kind, EffectKind::Preparation { .. })));
        if emergency {
            assert_eq!(
                shutdown(&observe(&mut engine, expected, Some("OB LB"), None)),
                Some(true)
            );
        } else {
            let result = observe(&mut engine, 30, Some("OB"), None);
            if hook_priority {
                assert_eq!(engine.state.phase, Phase::ShutdownDeferred);
                assert_eq!(shutdown(&result), None);
                assert_eq!(shutdown(&observe(&mut engine, 39, Some("OB"), None)), None);
                assert_eq!(
                    shutdown(&observe(&mut engine, expected, Some("OB"), None)),
                    Some(false)
                );
            } else {
                assert_eq!(shutdown(&result), Some(false));
            }
        }
    }
}

#[test]
fn protection_wins_over_eligible_cancellation_and_duplicate_commits() {
    let mut config = profile();
    config
        .rules
        .iter_mut()
        .find(|rule| rule.id == "low_battery")
        .unwrap()
        .when = "online".into();
    config
        .rules
        .iter_mut()
        .find(|rule| rule.id == "low_battery")
        .unwrap()
        .samples = 2;
    config
        .rules
        .iter_mut()
        .find(|rule| rule.id == "low_battery")
        .unwrap()
        .recover_when = None;
    let mut engine = Engine::new(&config, state());
    observe(&mut engine, 0, Some("OB"), None);
    observe(&mut engine, 15, Some("OB"), None);
    observe(&mut engine, 17, Some("OL"), None);
    let result = observe(&mut engine, 19, Some("OL"), None);
    assert_eq!(shutdown(&result), Some(true));
    assert!(!event(&result, "shutdown_cancelled"));
}

fn recovery_config() -> Config {
    let mut config = profile();
    config.rules.clear();
    config.hooks.insert("demo".into(), hook_def(false));
    config.actions.insert(
        "stop".into(),
        Action::Mitigate {
            hook: "demo".into(),
        },
    );
    config.actions.insert(
        "start".into(),
        Action::Recover {
            hook: "demo".into(),
        },
    );
    config.conditions.insert(
        "charge_high".into(),
        config::Condition::Numeric {
            metric: "battery.charge".into(),
            op: config::Compare::Ge,
            value: 65.0,
        },
    );
    config.conditions.insert(
        "recover_ready".into(),
        config::Condition::All {
            of: vec!["online".into(), "charge_high".into()],
        },
    );
    config.rules.push(
        toml::from_str(
            r#"
id = "workload_protection"
when = "charge_under_50"
recover_when = "recover_ready"
recovery_samples = 2
actions = ["stop"]
recovery_actions = ["start"]
"#,
        )
        .unwrap(),
    );
    config.recovery.stability_secs = 4;
    config.recovery.interval_secs = 1;
    config.recovery.attempts = 2;
    config.recovery.observe_secs = 3;
    config.validate().unwrap();
    config
}

fn hook_result(engine: &mut Engine<'_>, decision: Decision, recovery: bool, outcome: Outcome) {
    let effect = decision
        .effects
        .into_iter()
        .find(
            |effect| matches!(effect.kind,EffectKind::Hook {recovery:found,..} if found==recovery),
        )
        .unwrap();
    engine.receipt(Receipt {
        id: effect.id,
        pick: effect.pick,
        workload: Some("shared".into()),
        recovery,
        outcome,
        alarm: false,
        detail: "mock".into(),
    });
}
fn run_cycle(
    engine: &mut Engine<'_>,
    start: u64,
    mitigation: Outcome,
    recovery: Option<Outcome>,
) -> Decision {
    let stopped = observe(engine, start, Some("OL"), Some("48"));
    hook_result(engine, stopped, false, mitigation);
    let deadband = observe(engine, start + 1, Some("OL"), Some("52"));
    assert!(deadband.effects.is_empty());
    assert!(engine.state.rules["workload_protection"].active);
    observe(engine, start + 2, Some("OL"), Some("70"));
    observe(engine, start + 3, Some("OL"), Some("70"));
    assert!(observe(engine, start + 6, Some("OL"), Some("70"))
        .effects
        .is_empty());
    let decision = observe(engine, start + 7, Some("OL"), Some("70"));
    if let Some(recovery) = recovery {
        hook_result(engine, decision, true, recovery);
        observe(engine, start + 8, Some("OL"), Some("70"))
    } else {
        decision
    }
}

#[test]
fn recovery_tracks_changes_and_protects_against_repeat_cycles_across_restart() {
    let config = recovery_config();
    let mut engine = Engine::new(&config, state());
    run_cycle(&mut engine, 0, Outcome::Changed, Some(Outcome::Changed));
    run_cycle(&mut engine, 10, Outcome::Changed, Some(Outcome::Changed));
    let locked = run_cycle(&mut engine, 20, Outcome::Changed, None);
    assert!(event(&locked, "recovery_locked_out"));
    assert_eq!(engine.state.workloads["shared"].attempt_total, 2);
    assert!(engine.state.workloads["shared"].locked_ms.is_some());
    let mut saved: State =
        serde_json::from_slice(&serde_json::to_vec(&engine.state).unwrap()).unwrap();
    saved.restore("different-boot".into(), 10);
    let mut engine = Engine::new(&config, saved);
    observe(&mut engine, 0, Some("OL"), Some("70"));
    assert!(observe(&mut engine, 5, Some("OL"), Some("70"))
        .effects
        .is_empty());
    assert_eq!(engine.state.phase, Phase::RecoveryLockedOut);
}

#[test]
fn no_recovery_for_unowned_or_uncertain_workload_and_failed_attempts_count() {
    let config = recovery_config();
    for outcome in [Outcome::Noop, Outcome::Uncertain, Outcome::Failed] {
        let mut engine = Engine::new(&config, state());
        assert!(run_cycle(&mut engine, 0, outcome, None).effects.is_empty());
        assert_ne!(engine.state.workloads["shared"].ownership, Ownership::Owned);
        assert_eq!(engine.state.workloads["shared"].attempt_total, 0);
    }
    let mut engine = Engine::new(&config, state());
    run_cycle(&mut engine, 0, Outcome::Changed, Some(Outcome::Failed));
    let decision = observe(&mut engine, 11, Some("OL"), Some("75"));
    hook_result(&mut engine, decision, true, Outcome::Failed);
    assert!(event(
        &observe(&mut engine, 15, Some("OL"), Some("70")),
        "recovery_locked_out"
    ));
    assert_eq!(engine.state.workloads["shared"].attempt_total, 2);
}

fn alarm_sample(engine: &mut Engine<'_>, secs: u64, flags: &str, reported: &str) -> Decision {
    let now = secs * 1000;
    let sample = Sample {
        wall_ms: now,
        raw: [
            ("ups.status".into(), flags.into()),
            ("ups.beeper.status".into(), reported.into()),
        ]
        .into(),
        error: None,
        acquired_boot_ms: None,
    };
    engine.step(
        sample,
        Clock {
            boot_ms: now,
            wall_ms: now,
        },
    )
}
fn alarm_result(engine: &mut Engine<'_>, decision: Decision, request: Beeper, outcome: Outcome) {
    let effect = decision
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind,EffectKind::Beeper(found) if found==request))
        .unwrap();
    engine.receipt(Receipt {
        id: effect.id,
        pick: effect.pick,
        alarm: true,
        workload: None,
        recovery: false,
        outcome,
        detail: "simulated transport".into(),
    });
}

#[test]
fn beeper_intents_deduplicate_retry_and_restore_critical_warnings() {
    let mut config: Config = toml::from_str(include_str!("../config/relic.toml")).unwrap();
    config.alarm.enabled = true;
    config.alarm.backoff_secs = 2;
    config.alarm.reconcile_secs = 1;
    let mut engine = Engine::new(&config, state());
    alarm_sample(&mut engine, 0, "OB", "enabled");
    let mute = alarm_sample(&mut engine, 5, "OB", "enabled");
    alarm_result(&mut engine, mute, Beeper::Mute, Outcome::Failed);
    assert!(alarm_sample(&mut engine, 6, "OB", "enabled")
        .effects
        .is_empty());
    let mute = alarm_sample(&mut engine, 7, "OB", "enabled");
    alarm_result(&mut engine, mute, Beeper::Mute, Outcome::Uncertain);
    assert!(alarm_sample(&mut engine, 12, "OB", "enabled")
        .effects
        .is_empty());
    let critical = alarm_sample(&mut engine, 13, "OB LB", "muted");
    alarm_result(&mut engine, critical, Beeper::Enable, Outcome::Noop);
    alarm_sample(&mut engine, 14, "OB LB", "enabled");
    assert!(engine.state.alarm.verified);
    assert_eq!(engine.state.alarm.desired, Some(Beeper::Enable));
}

#[test]
fn config_rejects_unsafe_or_ambiguous_actions() {
    let mut config = profile();
    config.rules[0].when = "ups_watts_not_present".into();
    assert!(config.validate().is_err());
    let mut config = profile();
    config.conditions.insert(
        "untrusted".into(),
        config::Condition::Numeric {
            metric: "ups.load".into(),
            op: config::Compare::Gt,
            value: 1.0,
        },
    );
    config.rules[0].when = "untrusted".into();
    assert!(config.validate().is_err());
    let mut config = profile();
    config.rules[0].actions.push("cancel".into());
    assert!(config.validate().is_err());
    let mut config = profile();
    config
        .conditions
        .insert("loop".into(), config::Condition::Not { of: "loop".into() });
    assert!(config.validate().is_err());
    let mut config = profile();
    config.actions.insert(
        "unsafe_beeper".into(),
        Action::Beeper {
            request: Beeper::Disable,
        },
    );
    assert!(config.validate().is_err());
    let mut config = profile();
    config.shutdown.arm = true;
    assert!(config.validate().is_err());
}

#[test]
fn dry_run_shutdown_uses_no_host_or_nut_helper() {
    let config = profile();
    assert_eq!(config.mode, Mode::DryRun);
    let mut engine = Engine::new(&config, state());
    let decision = observe(&mut engine, 0, Some("OB LB"), None);
    let effect = decision.effects.into_iter().next().unwrap();
    let result = crate::execute::shutdown(&config, effect);
    assert_eq!(result.outcome, Outcome::Simulated);
    assert_eq!(result.pick.severity, Severity::Critical);
}

#[test]
fn verified_mute_is_reconciled_after_device_communication_recovers() {
    let mut config: Config = toml::from_str(include_str!("../config/relic.toml")).unwrap();
    config.alarm.enabled = true;
    config.alarm.backoff_secs = 1;
    config.alarm.reconcile_secs = 1;
    let mut engine = Engine::new(&config, state());
    alarm_sample(&mut engine, 0, "OB", "enabled");
    let mute = alarm_sample(&mut engine, 5, "OB", "enabled");
    alarm_result(&mut engine, mute, Beeper::Mute, Outcome::Noop);
    assert!(alarm_sample(&mut engine, 6, "OB", "muted")
        .effects
        .is_empty());
    assert!(engine.state.alarm.verified);
    observe(&mut engine, 7, None, None);
    let reconciled = alarm_sample(&mut engine, 8, "OB", "enabled");
    assert!(reconciled
        .effects
        .iter()
        .any(|effect| matches!(effect.kind, EffectKind::Beeper(Beeper::Mute))));
}
