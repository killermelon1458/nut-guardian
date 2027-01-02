use crate::config::{self, Action, Command, Config, Hook, HookFailure, Mode, Severity};
use crate::nut::{Beeper, Sample};
use crate::policy::{
    Clock, Decision, EffectKind, Engine, Outcome, Ownership, Phase, Receipt, State,
};

const PROFILE: &str = include_str!("../tests/fixtures/policy.toml");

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
fn boot_enables_then_temporary_mute_releases_to_firmware() {
    let mut config: Config =
        toml::from_str(include_str!("../tests/fixtures/armed-user.toml")).unwrap();
    config.alarm.enabled = true;
    config.alarm.enable_on_startup = true;
    let mut engine = Engine::new(&config, State::new("boot-2".into()));
    let startup = alarm_sample(&mut engine, 1, "OL", "disabled");
    alarm_result(&mut engine, startup, Beeper::Enable, Outcome::Noop);
    alarm_sample(&mut engine, 2, "OL", "enabled");
    assert!(engine.state.alarm.verified);
    alarm_sample(&mut engine, 3, "OB", "enabled");
    let mute = alarm_sample(&mut engine, 8, "OB", "enabled");
    alarm_result(&mut engine, mute, Beeper::Mute, Outcome::Noop);
    alarm_sample(&mut engine, 9, "OB", "muted");
    alarm_sample(&mut engine, 10, "OL", "enabled");
    let restored = alarm_sample(&mut engine, 11, "OL", "enabled");
    assert!(!restored
        .effects
        .iter()
        .any(|effect| matches!(effect.kind, EffectKind::Beeper(_))));
    assert_eq!(engine.state.alarm.desired, None);
    assert_eq!(engine.state.alarm.reported.as_deref(), Some("enabled"));
}

#[test]
fn beeper_intents_deduplicate_retry_and_restore_critical_warnings() {
    let mut config: Config =
        toml::from_str(include_str!("../config/example-monitoring-only.toml")).unwrap();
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
    let mut config: Config =
        toml::from_str(include_str!("../config/example-monitoring-only.toml")).unwrap();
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

#[test]
fn host_boot_needs_fresh_power_evidence_even_with_previous_commitment() {
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    for previous_committed in [false, true] {
        for (fresh, immediate) in [
            (Some("OL"), false),
            (None, false),
            (Some("OL OB"), false),
            (Some("WAIT"), false),
            (Some("OB"), false),
            (Some("OB LB"), true),
        ] {
            let mut old = Engine::new(&config, state());
            observe(&mut old, 0, Some("OB"), None);
            observe(&mut old, 15, Some("OB"), None);
            if previous_committed {
                observe(&mut old, 30, Some("OB LB"), None);
            }
            let mut saved: State =
                serde_json::from_slice(&serde_json::to_vec(&old.state).unwrap()).unwrap();
            saved.restore("another-boot".into(), 1000);
            assert!(saved.previous_boot.is_some());
            assert!(
                saved.outage_ms.is_none()
                    && saved.preparation.is_none()
                    && saved.shutdown_execution.is_none()
            );
            let mut new = Engine::new(&config, saved);
            assert_eq!(
                shutdown(&observe(&mut new, 1, fresh, None)),
                immediate.then_some(true)
            );
            match fresh {
                Some("OB") => {
                    assert_eq!(shutdown(&observe(&mut new, 16, fresh, None)), None);
                    assert_eq!(shutdown(&observe(&mut new, 31, fresh, None)), Some(false));
                }
                Some("OB LB") => assert_eq!(shutdown(&observe(&mut new, 35, fresh, None)), None),
                _ => assert_eq!(shutdown(&observe(&mut new, 70, fresh, None)), None),
            }
        }
    }
}

#[test]
fn shutdown_dispatch_failures_retry_with_original_deadline_and_finish_explicitly() {
    use crate::policy::ShutdownStage;
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    config.shutdown.emergency_attempts = 3;
    config.shutdown.retry_secs = 2;
    config.actions.insert(
        "alert".into(),
        Action::Notify {
            command: hook_def(false).command,
            template: String::new(),
            retries: 0,
        },
    );
    config.shutdown.failure_notify = vec!["alert".into()];
    let mut engine = Engine::new(&config, state());
    for (at, outcome) in [
        (1, Outcome::Failed),
        (3, Outcome::Uncertain),
        (5, Outcome::Failed),
    ] {
        let mut d = observe(&mut engine, at, Some("OB LB"), None);
        let effect = d.effects.remove(0);
        assert!(matches!(effect.kind, EffectKind::Shutdown { .. }));
        assert_eq!(
            engine
                .state
                .shutdown_execution
                .as_ref()
                .unwrap()
                .deadline_ms,
            1000
        );
        engine.shutdown_dispatched(&effect.id, at * 1000 + 8);
        engine.receipt(Receipt {
            id: effect.id,
            pick: effect.pick,
            workload: None,
            alarm: false,
            recovery: false,
            outcome,
            detail: "mock".into(),
        });
    }
    let terminal = observe(&mut engine, 6, Some("OB"), None);
    assert!(event(&terminal, "shutdown_terminal_failure"));
    assert_eq!(engine.state.phase, Phase::ShutdownFailed);
    assert_eq!(
        engine.state.shutdown_execution.as_ref().unwrap().stage,
        ShutdownStage::TerminalFailure
    );
    assert_eq!(
        terminal
            .effects
            .iter()
            .filter(|e| matches!(e.kind, EffectKind::Notify))
            .count(),
        1
    );
    assert!(observe(&mut engine, 8, Some("OB LB"), None)
        .effects
        .is_empty());
}

#[test]
fn same_boot_crash_after_dispatch_retries_but_accepted_request_stays_accepted() {
    use crate::policy::ShutdownStage;
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    let mut engine = Engine::new(&config, state());
    let first = observe(&mut engine, 1, Some("OB LB"), None)
        .effects
        .remove(0);
    engine.shutdown_dispatched(&first.id, 1001);
    let mut saved = engine.state.clone();
    saved.restore("synthetic-boot".into(), 2000);
    let mut engine = Engine::new(&config, saved);
    let second = observe(&mut engine, 2, Some("OB"), None).effects.remove(0);
    assert_ne!(first.id, second.id);
    engine.receipt(Receipt {
        id: second.id,
        pick: second.pick,
        workload: None,
        alarm: false,
        recovery: false,
        outcome: Outcome::Changed,
        detail: "mock accepted".into(),
    });
    assert_eq!(
        engine.state.shutdown_execution.as_ref().unwrap().stage,
        ShutdownStage::RequestAccepted
    );
    let mut saved = engine.state.clone();
    saved.restore("synthetic-boot".into(), 3000);
    assert!(
        observe(&mut Engine::new(&config, saved), 60, Some("OB LB"), None)
            .effects
            .is_empty()
    );
}

#[test]
fn unavailable_power_requires_an_explicit_uncertainty_policy() {
    let mut config = profile();
    let mut lost = state();
    lost.uncertain_start = true;
    let mut engine = Engine::new(&config, lost.clone());
    observe(&mut engine, 0, None, None);
    assert_eq!(shutdown(&observe(&mut engine, 120, None, None)), None);
    config.shutdown.unknown_power_shutdown_secs = Some(10);
    let mut engine = Engine::new(&config, lost);
    observe(&mut engine, 0, None, None);
    assert_eq!(
        shutdown(&observe(&mut engine, 9, Some("OL OB"), None)),
        None
    );
    assert_eq!(shutdown(&observe(&mut engine, 10, None, None)), Some(false));
}

#[test]
fn advisory_predicates_cannot_reach_external_actions_through_nested_conditions() {
    let mut config = profile();
    config.conditions.insert(
        "suspect".into(),
        config::Condition::Numeric {
            metric: "ups.load".into(),
            op: config::Compare::Gt,
            value: 5.0,
        },
    );
    config.conditions.insert(
        "indirect".into(),
        config::Condition::All {
            of: vec!["battery".into(), "suspect".into()],
        },
    );
    for effect in [
        Action::Exec {
            command: hook_def(false).command,
        },
        Action::Notify {
            command: hook_def(false).command,
            template: String::new(),
            retries: 0,
        },
        Action::Beeper {
            request: Beeper::Mute,
        },
        Action::Prepare {
            hooks: vec![],
            shutdown_after_secs: Some(10),
        },
        Action::Shutdown,
        Action::Emergency,
    ] {
        config.actions.insert("candidate".into(), effect);
        let checked = config.rules.first_mut().unwrap();
        checked.when = "indirect".into();
        checked.actions = vec!["candidate".into()];
        assert!(config.validate().is_err());
        let checked = config.rules.first_mut().unwrap();
        checked.when = "online".into();
        checked.recover_when = Some("indirect".into());
        assert!(config.validate().is_err());
    }
}

#[test]
fn flapping_external_actions_remain_bounded_across_process_restarts() {
    let mut config = profile();
    config.conditions.insert(
        "above".into(),
        config::Condition::Numeric {
            metric: "battery.charge".into(),
            op: config::Compare::Gt,
            value: 50.0,
        },
    );
    config.actions.insert(
        "flap_exec".into(),
        Action::Exec {
            command: hook_def(false).command,
        },
    );
    config.actions.insert(
        "flap_alert".into(),
        Action::Notify {
            command: hook_def(false).command,
            template: String::new(),
            retries: 0,
        },
    );
    config.rules.push(
        toml::from_str("id='flap'\nwhen='above'\nactions=['flap_exec','flap_alert']").unwrap(),
    );
    let mut eng = Engine::new(&config, state());
    let mut emitted = 0;
    let mut summaries = 0;
    for seconds in (0..3600).step_by(2) {
        if seconds % 90 == 0 {
            let mut state: State =
                serde_json::from_slice(&serde_json::to_vec(&eng.state).unwrap()).unwrap();
            state.restore("synthetic-boot".into(), seconds * 1000);
            eng = Engine::new(&config, state);
        }
        let d = observe(
            &mut eng,
            seconds,
            Some("OL"),
            Some(if seconds % 4 == 0 { "49" } else { "51" }),
        );
        emitted += d
            .effects
            .iter()
            .filter(|effect| matches!(effect.kind, EffectKind::Exec | EffectKind::Notify))
            .count();
        summaries += usize::from(event(&d, "action_suppression_summary"));
    }
    assert_eq!(emitted, 24);
    assert!(summaries > 0);
}

#[test]
fn emergency_after_terminal_failure_gets_one_bounded_new_series() {
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    config.shutdown.attempts = 1;
    config.shutdown.emergency_attempts = 1;
    config.shutdown.escalation_series = 2;
    let mut eng = Engine::new(&config, state());
    for seconds in [0, 15, 30] {
        let _ = observe(&mut eng, seconds, Some("OB"), None);
    }
    let first = eng.state.shutdown_execution.as_ref().unwrap().clone();
    let deny = |engine: &mut Engine<'_>, id: String| {
        engine.receipt(Receipt {
            id,
            pick: crate::policy::Pick {
                incident: "fixture".into(),
                rule: "fixture".into(),
                action: "graceful".into(),
                severity: Severity::Critical,
            },
            workload: None,
            recovery: false,
            alarm: false,
            outcome: Outcome::Failed,
            detail: "mock".into(),
        })
    };
    deny(&mut eng, first.action_id.unwrap());
    assert!(event(
        &observe(&mut eng, 33, Some("OB"), None),
        "shutdown_terminal_failure"
    ));
    assert!(observe(&mut eng, 40, Some("OB LB"), None)
        .effects
        .is_empty());
    let later = observe(&mut eng, 60, Some("OB LB"), None);
    assert_eq!(shutdown(&later), Some(true));
    let second = eng.state.shutdown_execution.as_ref().unwrap();
    assert_eq!(second.deadline_ms, first.deadline_ms);
    assert_eq!(second.series, 2);
    let action_id = second.action_id.clone().unwrap();
    deny(&mut eng, action_id);
    observe(&mut eng, 63, Some("OB LB"), None);
    assert!(observe(&mut eng, 66, Some("OB LB"), None)
        .effects
        .is_empty());
    assert!(eng.state.committed);
}

#[test]
fn independent_delivery_and_beeper_do_not_arm_host_shutdown() {
    use crate::config::{Capabilities, Execution};
    let mut config = profile();
    config.capabilities = Some(Capabilities {
        pushover: Execution::Live,
        email: Execution::Simulated,
        beeper: Execution::Simulated,
        host_shutdown: Execution::Disabled,
        ..Capabilities::default()
    });
    config.validate().unwrap();
    let mut eng = Engine::new(&config, state());
    let result = observe(&mut eng, 0, Some("OB LB"), None);
    assert!(event(&result, "shutdown_capability_disabled"));
    assert!(!eng.state.committed && shutdown(&result).is_none());
}

#[test]
fn persistent_low_battery_survives_restart_and_can_retry_after_the_initial_series_cap() {
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    config.shutdown.emergency_attempts = 1;
    config.shutdown.escalation_series = 1;
    let mut engine = Engine::new(&config, state());
    let mut attempts = Vec::new();
    for sec in [1, 4, 8, 13, 14, 17, 20, 32, 36, 37] {
        if [8, 20].contains(&sec) {
            let mut saved: State =
                serde_json::from_value(serde_json::to_value(&engine.state).unwrap()).unwrap();
            saved.restore(engine.state.boot_id.clone(), sec * 1000);
            engine = Engine::new(&config, saved);
        }
        let decision = observe(&mut engine, sec, Some("OB LB"), Some("10"));
        for effect in decision
            .effects
            .iter()
            .filter(|effect| matches!(effect.kind, EffectKind::Shutdown { .. }))
        {
            attempts.push(sec);
            engine.receipt(Receipt {
                id: effect.id.clone(),
                pick: effect.pick.clone(),
                workload: None,
                recovery: false,
                outcome: if sec >= 37 {
                    Outcome::Changed
                } else {
                    Outcome::Failed
                },
                alarm: false,
                detail: "mock".into(),
            });
        }
    }
    assert_eq!(attempts, [1, 14, 37]);
    for sec in [610, 1220, 2500] {
        assert!(shutdown(&observe(&mut engine, sec, Some("OB LB"), Some("10"))).is_none());
    }
    assert!(engine.state.committed);
}

#[test]
fn critical_notifications_share_an_action_but_not_event_cooldowns() {
    let mut config = profile();
    config.actions.insert(
        "page".into(),
        Action::Notify {
            command: Command {
                argv: vec!["/usr/bin/true".into()],
                timeout_ms: 200,
                cwd: None,
                env: Default::default(),
                uid: None,
                gid: None,
            },
            template: String::new(),
            retries: 0,
        },
    );
    config.shutdown.failure_notify = vec!["page".into()];
    let mut engine = Engine::new(&config, state());
    let mut decision = observe(&mut engine, 1, Some("OL"), None);
    engine.operational_alert("host_shutdown_unavailable", 1000, &mut decision);
    engine.operational_alert("host_shutdown_unavailable", 2000, &mut decision);
    engine.operational_alert("safety_state_uncertain", 3000, &mut decision);
    assert_eq!(
        decision
            .effects
            .iter()
            .filter(|effect| matches!(effect.kind, EffectKind::Notify))
            .count(),
        2
    );
    let mut saved: State =
        serde_json::from_value(serde_json::to_value(&engine.state).unwrap()).unwrap();
    saved.restore("new-boot".into(), 5);
    let mut next = Engine::new(&config, saved);
    let mut decision = observe(&mut next, 1, Some("OL"), None);
    next.operational_alert("host_shutdown_unavailable", 1000, &mut decision);
    assert_eq!(
        decision
            .effects
            .iter()
            .filter(|effect| matches!(effect.kind, EffectKind::Notify))
            .count(),
        1
    );
}

#[test]
fn hourly_emergency_rejections_remain_bounded_with_separate_notice_cadence() {
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    config.shutdown.failure_notify = vec!["page".into()];
    config.actions.insert(
        "page".into(),
        Action::Notify {
            command: hook_def(false).command,
            template: String::new(),
            retries: 0,
        },
    );
    let mut eng = Engine::new(&config, state());
    let mut series = Vec::new();
    let mut sent = Vec::new();
    let mut pages = Vec::new();
    for sec in 0..=3600 {
        let decision = observe(&mut eng, sec, Some("OB LB"), Some("10"));
        if event(&decision, "shutdown_escalation") {
            series.push(sec);
        }
        for effect in decision.effects {
            if matches!(effect.kind, EffectKind::Shutdown { .. }) {
                sent.push(sec);
                eng.receipt(Receipt {
                    id: effect.id,
                    pick: effect.pick,
                    workload: None,
                    recovery: false,
                    outcome: Outcome::Failed,
                    alarm: false,
                    detail: "mock reachable rejection".into(),
                });
            } else if matches!(effect.kind, EffectKind::Notify) {
                pages.push(sec);
            }
        }
    }
    assert!(series[0] < 30 && series.len() > 20);
    assert!(sent.len() <= 475 && sent.windows(2).all(|w| w[1] - w[0] >= 2));
    assert!(pages.len() <= 12 && pages.windows(2).all(|w| w[1] - w[0] >= 300));
}

#[test]
fn per_provider_safety_capacity_keeps_commitment_and_terminal_notices_distinct() {
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    config.shutdown.emergency_attempts = 1;
    config.action_budget.global_max_runs = 1;
    for channel in ["pushover", "email"] {
        let mut command = hook_def(false).command;
        command.argv = vec!["/fixture/notify.py".into(), channel.into()];
        config.actions.insert(
            channel.into(),
            Action::Notify {
                command,
                template: String::new(),
                retries: 0,
            },
        );
        config.shutdown.failure_notify.push(channel.into());
        config
            .lifecycle_notifications
            .commitment
            .push(channel.into());
    }
    let mut eng = Engine::new(&config, state());
    let notice_count = |d: &Decision| -> (usize, Vec<String>) {
        let names: Vec<_> = d
            .effects
            .iter()
            .filter(|e| matches!(e.kind, EffectKind::Notify))
            .map(|effect| effect.pick.action.clone())
            .collect();
        (names.len(), names)
    };
    let mut notices = observe(&mut eng, 1, Some("OL"), None);
    eng.operational_alert("pushover_unavailable", 1000, &mut notices);
    eng.operational_alert("email_unavailable", 2000, &mut notices);
    assert_eq!(notice_count(&notices).0, 2);
    let mut decision = observe(&mut eng, 3, Some("OB LB"), None);
    let first = decision
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, EffectKind::Shutdown { .. }))
        .unwrap();
    eng.receipt(Receipt {
        id: first.id.clone(),
        pick: first.pick.clone(),
        workload: None,
        recovery: false,
        outcome: Outcome::Failed,
        alarm: false,
        detail: "mock".into(),
    });
    eng.lifecycle_alert(
        "shutdown_committed",
        Some("low_battery"),
        3000,
        &mut decision,
    );
    assert_eq!(notice_count(&decision).0, 2);
    let terminal = observe(&mut eng, 4, Some("OB LB"), None);
    assert_eq!(notice_count(&terminal).1, ["pushover", "email"]);
}

/// Thresholds are configuration. The engine must honor whatever a profile sets.
#[test]
fn configured_outage_timing_and_overrides_hold_for_arbitrary_thresholds() {
    for (notice, prepare, commit) in [(5, 15, 30), (5, 30, 45), (3, 40, 100), (10, 60, 600)] {
        let mut config = profile();
        for (name, value) in [
            ("outage_notice", notice),
            ("outage_prep", prepare),
            ("outage_shutdown", commit),
        ] {
            config.conditions.insert(
                name.into(),
                crate::config::Condition::OutageElapsed { seconds: value },
            );
        }
        config.actions.insert(
            "prepare".into(),
            Action::Prepare {
                hooks: vec![],
                shutdown_after_secs: Some(commit - prepare),
            },
        );
        config.validate().unwrap();

        // Nothing fires one second early, and each step fires at its boundary.
        let mut engine = Engine::new(&config, state());
        observe(&mut engine, 0, Some("OB"), None);
        observe(&mut engine, notice - 1, Some("OB"), None);
        assert!(!engine.state.rules["utility_lost"].active);
        observe(&mut engine, notice, Some("OB"), None);
        assert!(engine.state.rules["utility_lost"].active);
        let early = observe(&mut engine, prepare - 1, Some("OB"), None);
        assert!(!event(&early, "preparation_started"));
        let started = observe(&mut engine, prepare, Some("OB"), None);
        assert!(event(&started, "preparation_started"));
        let early = observe(&mut engine, commit - 1, Some("OB"), None);
        assert_eq!(shutdown(&early), None);
        let done = observe(&mut engine, commit, Some("OB"), None);
        assert_eq!(shutdown(&done), Some(false));

        // Confirmed restoration just before the boundary cancels.
        let mut engine = Engine::new(&config, state());
        observe(&mut engine, 0, Some("OB"), None);
        observe(&mut engine, prepare, Some("OB"), None);
        observe(&mut engine, commit - 2, Some("OL"), None);
        let cancelled = observe(&mut engine, commit - 1, Some("OL"), None);
        assert!(event(&cancelled, "shutdown_cancelled"));
        let after = observe(&mut engine, commit + 1, Some("OL"), None);
        assert_eq!(shutdown(&after), None);

        // Low battery overrides every threshold, before and during preparation.
        for second in [1, prepare + 1] {
            let mut engine = Engine::new(&config, state());
            observe(&mut engine, 0, Some("OB"), None);
            if second > prepare {
                observe(&mut engine, prepare, Some("OB"), None);
            }
            let urgent = observe(&mut engine, second, Some("OB LB"), None);
            assert_eq!(shutdown(&urgent), Some(true));
        }

        // Low charge commits on its second sample without waiting for the outage timer.
        let mut engine = Engine::new(&config, state());
        observe(&mut engine, 0, Some("OB"), Some("49"));
        let low = observe(&mut engine, 2, Some("OB"), Some("49"));
        assert_eq!(shutdown(&low), Some(false));

        // Lost communication on battery commits after its own ten seconds.
        let mut engine = Engine::new(&config, state());
        observe(&mut engine, 0, Some("OB"), None);
        observe(&mut engine, 1, None, None);
        assert_eq!(shutdown(&observe(&mut engine, 10, None, None)), None);
        assert_eq!(shutdown(&observe(&mut engine, 11, None, None)), Some(false));
    }
}

/// A broken broker check may delay a notification. It must never delay the
/// shutdown, and its recovery must restart a failed shutdown at once.
#[test]
fn degraded_protection_does_not_delay_shutdown_or_its_failure_alerts() {
    let mut config = profile();
    config.mode = Mode::HostShutdown;
    config.shutdown.attempts = 2;
    config.shutdown.emergency_attempts = 2;
    config.shutdown.failure_notify = vec!["page".into()];
    config.actions.insert(
        "page".into(),
        Action::Notify {
            command: hook_def(false).command,
            template: String::new(),
            retries: 0,
        },
    );
    let run = |broken: bool| {
        let mut engine = Engine::new(&config, state());
        let mut shutdowns = Vec::new();
        let mut pages = Vec::new();
        for sec in 1..=60 {
            let status = if sec < 20 { "OL" } else { "OB LB" };
            let mut decision = observe(&mut engine, sec, Some(status), Some("90"));
            if broken && sec >= 15 {
                let incidents = &mut engine.state.protection_incidents;
                crate::incidents::observe(
                    incidents,
                    "host_shutdown",
                    Some("no answer"),
                    sec * 1000,
                );
            }
            let outage = engine.state.last_power == Some(crate::nut::Power::Battery);
            for notice in crate::incidents::advance(
                &mut engine.state.protection_incidents,
                &config.protection_alerts,
                sec * 1000,
                outage,
            ) {
                assert_eq!(notice.kind, crate::incidents::Kind::Outage);
                let rule = "host_shutdown_unavailable:outage";
                engine.operational_alert(rule, sec * 1000, &mut decision);
            }
            for effect in decision.effects {
                match effect.kind {
                    EffectKind::Shutdown { .. } => {
                        shutdowns.push(sec);
                        engine.receipt(Receipt {
                            id: effect.id,
                            pick: effect.pick,
                            workload: None,
                            recovery: false,
                            outcome: Outcome::Failed,
                            alarm: false,
                            detail: "refused".into(),
                        });
                    }
                    EffectKind::Notify => pages.push((sec, effect.pick.rule)),
                    _ => {}
                }
            }
        }
        (shutdowns, pages)
    };
    let (healthy, _) = run(false);
    let (degraded, pages) = run(true);
    assert!(!healthy.is_empty());
    assert_eq!(healthy, degraded);
    let first = |prefix: &str| {
        pages
            .iter()
            .find(|(_, rule)| rule.starts_with(prefix))
            .map(|(sec, _)| *sec)
            .unwrap()
    };
    assert_eq!(first("host_shutdown_unavailable"), 20);
    assert!(first("shutdown_terminal_failure") <= degraded[0] + 6);
}

#[test]
fn a_new_boot_starts_without_old_protection_incidents() {
    let mut saved = state();
    crate::incidents::observe(&mut saved.protection_incidents, "email", Some("down"), 5);
    let mut same = saved.clone();
    same.restore(saved.boot_id.clone(), 10);
    assert_eq!(same.protection_incidents.len(), 1);
    saved.restore("another-boot".into(), 10);
    assert!(saved.protection_incidents.is_empty());
}
