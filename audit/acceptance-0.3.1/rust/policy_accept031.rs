// NUT Guardian 0.3.1 acceptance review: policy tests.
// Injected as a child module of `policy` by audit/acceptance-0.3.1/run_rust_accept031.sh.
//   a031_guarantee_*     tries to falsify a property the 0.3.0 remediation claims. FAILURE = finding.
//   a031_characterize_*  records behavior relied on by the report. Should pass.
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
            detail: "a031 mock broker".into(),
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

/// V-04 residual. LB-initiated commitment, broker reachable (no health transition) but every request
/// rejected. On the Obtuse APC (battery.runtime.low = 120 s) a useful automatic retry must come
/// before the LB runtime is exhausted.
#[test]
fn a031_guarantee_lb_initiated_rejection_retried_within_lb_runtime() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut log, mut escalated_at) = (Vec::new(), Vec::new());
    let onset = 10;
    for second in (0..=900).step_by(2) {
        let now = second * 1000;
        let decision = step(&mut engine, now, if second < onset { "OL" } else { "OB LB" });
        if events(&decision, "shutdown_escalation") > 0 { escalated_at.push(second); }
        requests_at(&mut engine, &decision, Outcome::Failed, now, &mut log);
    }
    let first_series_end = log.get(4).copied();
    let retry = log.get(5).copied();
    println!("A031 LB-initiated rejection: LB onset={onset}s requests_at={log:?} escalations_at={escalated_at:?} first_series_end={first_series_end:?} first_retry={retry:?}");
    assert!(retry.is_some_and(|at| at <= onset + 120), "first automatic retry after terminal failure later than LB runtime (120 s): {retry:?}");
}

/// Duration-initiated commitment that fails, then LB arrives: timing of the emergency re-series.
#[test]
fn a031_characterize_duration_commit_then_lb_retry_timing() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut log, mut escalated_at) = (Vec::new(), Vec::new());
    for second in (0..=900).step_by(2) {
        let now = second * 1000;
        let decision = step(&mut engine, now, if second < 120 { "OB" } else { "OB LB" });
        if events(&decision, "shutdown_escalation") > 0 { escalated_at.push(second); }
        requests_at(&mut engine, &decision, Outcome::Failed, now, &mut log);
    }
    println!("A031 duration-then-LB(at 120 s) rejection: requests_at={log:?} escalations_at={escalated_at:?}");
    assert!(log.iter().any(|at| (120..=160).contains(at)), "no request shortly after LB onset");
}

/// One hour of LB with permanent rejection: persistent series stay bounded and each series alerts.
#[test]
fn a031_characterize_persistent_series_bounded_over_one_hour() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut log, mut terminal, mut paged) = (Vec::new(), 0, 0);
    for second in (0..=3600).step_by(2) {
        let now = second * 1000;
        let decision = step(&mut engine, now, "OB LB");
        terminal += events(&decision, "shutdown_terminal_failure");
        paged += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify) && e.pick.action == "page" && e.pick.rule.starts_with("shutdown_terminal_failure:")).count();
        requests_at(&mut engine, &decision, Outcome::Failed, now, &mut log);
    }
    println!("A031 1 h LB permanent rejection: requests={} terminal_failures={terminal} terminal_pages={paged} series={:?}", log.len(), engine.state.shutdown_execution.as_ref().map(|i| i.series));
    assert!(log.len() <= 5 * 15);
    assert_eq!(terminal, paged);
}

/// V-01 residual. The "reserved" protection-failure budget is shared by every `*_unavailable`
/// capability alert. Flapping capability probes during the hour can exhaust it before a
/// shutdown terminal failure needs to page.
#[test]
fn a031_guarantee_terminal_failure_page_survives_capability_flapping() {
    let mut config = armed();
    // Owner configuration as shipped: two failure_notify actions (one per provider).
    config.actions.insert("page2".into(), config.actions["page"].clone());
    config.shutdown.failure_notify = vec!["page".into(), "page2".into()];
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut capability_pages = 0;
    // Three capabilities flap unavailable every 4 minutes for the first 50 minutes on utility power.
    for second in (0..3000).step_by(2) {
        let now = second * 1000;
        let mut decision = step(&mut engine, now, "OL");
        if second % 240 == 0 {
            for name in ["host_shutdown", "pushover", "email"] {
                engine.operational_alert(&format!("{name}_unavailable"), now, &mut decision);
            }
            capability_pages += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify)).count();
        }
    }
    let (mut terminal_pages, mut limited) = (0, 0);
    for second in (3000..=3300).step_by(2) {
        let now = second * 1000;
        let decision = step(&mut engine, now, "OB LB");
        terminal_pages += decision.effects.iter().filter(|e| matches!(e.kind, EffectKind::Notify) && e.pick.rule.starts_with("shutdown_terminal_failure:")).count();
        limited += events(&decision, "critical_notification_rate_limited");
        answer(&mut engine, &decision, Outcome::Failed);
    }
    println!("A031 capability flapping: capability_pages={capability_pages} then terminal_failure_pages={terminal_pages} rate_limited_events={limited}");
    assert_eq!(terminal_pages, 2, "terminal failure page suppressed by shared protection budget");
}
