// NUT Guardian 0.3.2 acceptance review: policy tests.
// Injected as a child module of `policy` by audit/acceptance-0.3.2/run_rust_accept032.sh.
//   a032_guarantee_*     tries to falsify a property the 0.3.0 remediation claims. FAILURE = finding.
//   a032_characterize_*  records behavior relied on by the report. Should pass.
use super::*;
use crate::config::{Action, Capabilities, Command, Config, Execution, Mode};

const PROFILE: &str = include_str!("../../config/obtuse.toml");
const MIN: u64 = 60_000;

/// Explicit armed host profile with one critical failure-notification action, as an owner would configure.
fn armed() -> Config {
    let mut config: Config = toml::from_str(PROFILE).unwrap();
    config.mode = Mode::HostShutdown;
    config.shutdown.arm = true;
    config.actions.insert(
        "page".into(),
        Action::Notify {
            command: Command {
                argv: vec!["/home/x/.local/libexec/nut-guardian/notify.py".into(), "pushover".into()],
                timeout_ms: 10_000,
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
    config.capabilities = Some(Capabilities {
        pushover: Execution::Live,
        host_shutdown: Execution::Live,
        ..Capabilities::default()
    });
    config.validate().unwrap();
    config
}

fn sample(status: &str, at_ms: u64) -> Sample {
    let mut sample = Sample {
        wall_ms: 1_700_000_000_000 + at_ms,
        acquired_boot_ms: Some(at_ms),
        ..Sample::default()
    };
    sample.raw.insert("ups.status".into(), status.into());
    sample.raw.insert("battery.charge".into(), if status.contains("LB") { "9" } else { "100" }.into());
    sample
}

fn step(engine: &mut Engine<'_>, ms: u64, status: &str) -> Decision {
    engine.step(sample(status, ms), Clock { boot_ms: ms, wall_ms: 1_700_000_000_000 + ms })
}

fn answer(engine: &mut Engine<'_>, decision: &Decision, outcome: Outcome) -> usize {
    let mut n = 0;
    for effect in decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Shutdown { .. })) {
        n += 1;
        engine.receipt(Receipt {
            id: effect.id.clone(),
            pick: effect.pick.clone(),
            workload: None,
            recovery: false,
            outcome,
            alarm: false,
            detail: "a032 mock broker".into(),
        });
    }
    n
}

fn pages(decision: &Decision) -> usize {
    decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify) && e.pick.action == "page").count()
}

fn events(decision: &Decision, name: &str) -> usize {
    decision.audit.iter().filter(|row| row["event"] == name).count()
}

fn requests_at(engine: &mut Engine<'_>, decision: &Decision, outcome: Outcome, now: u64, log: &mut Vec<u64>) {
    for _ in 0..answer(engine, decision, outcome) {
        log.push(now / 1000);
    }
}


fn persist(state: &State) -> State {
    serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
}

fn rule_pages(decision: &Decision, prefix: &str) -> usize {
    decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify) && e.pick.rule.starts_with(prefix)).count()
}

/// A-03. LB-initiated commitment; broker reachable but rejecting every request. Retries must
/// continue inside the 120 s LB runtime, stay rate-bounded, and terminal pages stay sparse.
#[test]
fn a032_guarantee_lb_rejection_retry_cadence_and_bounds() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut log, mut terminal_pages) = (Vec::new(), 0);
    let onset = 10;
    for second in (0..=3600).step_by(2) {
        let now = second * 1000;
        let decision = step(&mut engine, now, if second < onset { "OL" } else { "OB LB" });
        terminal_pages += rule_pages(&decision, "shutdown_terminal_failure:");
        requests_at(&mut engine, &decision, Outcome::Failed, now, &mut log);
    }
    let within_lb: Vec<_> = log.iter().filter(|at| **at <= onset + 120).collect();
    let max_gap = log.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
    println!("A032 LB reachable-rejection: first 12 requests at {:?}; requests within LB runtime={} total/h={} max_gap={}s terminal_pages/h={}",
        &log[..log.len().min(12)], within_lb.len(), log.len(), max_gap, terminal_pages);
    assert!(log.iter().filter(|at| **at > onset + 20 && **at <= onset + 120).count() >= 5, "no further series inside LB runtime");
    assert!(max_gap <= 40, "gap between emergency series exceeds cap");
    assert!(log.len() <= 600, "unbounded request rate");
    assert!(terminal_pages <= 13, "terminal pages not limited to one per 5 min");
}

/// A-03 with a crash-looping process: restart every 4 s must not reset backoff into a request storm
/// nor lose the commitment.
#[test]
fn a032_guarantee_restart_loop_keeps_emergency_bounded() {
    let config = armed();
    let mut state = State::new("boot-1".into());
    let mut log = Vec::new();
    for second in (0..=600).step_by(2) {
        let now = second * 1000;
        let mut engine = Engine::new(&config, persist(&state));
        if second % 4 == 0 { engine.state.restore("boot-1".into(), now); }
        let decision = step(&mut engine, now, "OB LB");
        requests_at(&mut engine, &decision, Outcome::Failed, now, &mut log);
        state = engine.state.clone();
    }
    println!("A032 restart loop: requests over 10 min={} committed={} first={:?}", log.len(), state.committed, &log[..log.len().min(8)]);
    assert!(state.committed);
    assert!(log.len() <= 150);
}

/// A-05/A-06. Commitment and terminal-failure pages must be delivered for each provider even
/// when capability, authorization and ordinary critical classes are saturated.
#[test]
fn a032_guarantee_commitment_and_terminal_pages_survive_saturated_classes() {
    let mut config = armed();
    let email = match config.actions["page"].clone() {
        Action::Notify { mut command, template, retries } => { command.argv[1] = "email".into(); Action::Notify { command, template, retries } }
        _ => unreachable!(),
    };
    config.actions.insert("mail".into(), email);
    config.capabilities.as_mut().unwrap().email = Execution::Live;
    config.shutdown.failure_notify = vec!["page".into(), "mail".into()];
    config.lifecycle_notifications.commitment = vec!["page".into(), "mail".into()];
    config.validate().unwrap();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut noise = 0;
    for second in (0..3000).step_by(2) {
        let now = second * 1000;
        let mut decision = step(&mut engine, now, "OL");
        if second % 62 == 0 {
            for name in ["host_shutdown_unavailable", "pushover_unavailable", "email_unavailable", "safety_state_uncertain"] {
                engine.operational_alert(name, now, &mut decision);
            }
            for n in 0..4 { engine.operational_alert(&format!("rule{second}_{n}"), now, &mut decision); }
        }
        noise += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify)).count();
    }
    let (mut commit_pages, mut terminal_pages) = (0, 0);
    for second in (3000..=3120).step_by(2) {
        let now = second * 1000;
        let mut decision = step(&mut engine, now, "OB LB");
        if events(&decision, "shutdown_committed") > 0 {
            engine.lifecycle_alert("shutdown_committed", Some("low_battery"), now, &mut decision);
        }
        commit_pages += rule_pages(&decision, "lifecycle:shutdown_committed:");
        terminal_pages += rule_pages(&decision, "shutdown_terminal_failure:");
        answer(&mut engine, &decision, Outcome::Failed);
    }
    println!("A032 saturated classes: background pages={noise}; commitment pages={commit_pages}; terminal pages={terminal_pages}");
    assert_eq!(commit_pages, 2);
    assert_eq!(terminal_pages, 2);
}

/// A-06. New boot after a commitment: no new commitment on OL, and the restored state flags the
/// previous commitment for exactly one startup notice; same-boot restart does not repeat it.
#[test]
fn a032_characterize_startup_after_commitment_semantics() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    for second in (0..=40).step_by(2) {
        let d = step(&mut engine, second * 1000, "OB LB");
        answer(&mut engine, &d, Outcome::Changed);
    }
    assert!(engine.state.committed);
    let mut state = persist(&engine.state);
    state.restore("boot-2".into(), 5_000);
    let flagged = state.startup_after_commitment;
    let mut engine = Engine::new(&config, state);
    let mut commits = 0;
    for second in (6..=120).step_by(2) {
        let d = step(&mut engine, second * 1000, "OL");
        commits += events(&d, "shutdown_committed");
    }
    engine.state.startup_notified = true;
    let mut same = persist(&engine.state);
    same.restore("boot-2".into(), 130_000);
    println!("A032 boot-2: startup_after_commitment={flagged} commits_on_OL={commits}; same-boot restart startup_notified={} ", same.startup_notified);
    assert!(flagged);
    assert_eq!(commits, 0);
    assert!(same.startup_notified);
}
