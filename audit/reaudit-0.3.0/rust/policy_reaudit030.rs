// NUT Guardian 0.3.0 targeted independent verification: policy tests.
// Injected as a child module of `policy` by audit/reaudit-0.3.0/run_rust_reaudit030.sh.
//   r030_guarantee_*     tries to falsify a property the 0.3.0 remediation claims. FAILURE = finding.
//   r030_characterize_*  records behavior relied on by the report. Should pass.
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
            detail: "r030 mock broker".into(),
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

fn persist(state: &State) -> State {
    serde_json::from_slice(&serde_json::to_vec(state).unwrap()).unwrap()
}

/// Two different critical conditions routed to the same operator action must both be delivered.
/// Scenario: the broker probe fails at 20 s on battery (R-02 alert), then the committed shutdown
/// is rejected by every attempt and reaches terminal failure (F-02 alert) less than 60 s later.
#[test]
fn r030_guarantee_terminal_failure_alert_not_suppressed_by_earlier_critical_alert() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut capability_pages, mut terminal_pages, mut terminal_at, mut requests) = (0, 0, None, 0);
    for second in (0..=180).step_by(2) {
        let now = second * 1000;
        let mut decision = step(&mut engine, now, "OB");
        if second == 20 {
            engine.operational_alert("host_shutdown_unavailable", now, &mut decision);
            capability_pages += pages(&decision);
        }
        requests += answer(&mut engine, &decision, Outcome::Failed);
        if events(&decision, "shutdown_terminal_failure") > 0 {
            terminal_at = Some(now);
            terminal_pages += pages(&decision);
        }
    }
    println!("R030 critical cooldown: capability alert pages={capability_pages} at 20 s; requests={requests}; \
              terminal failure at {terminal_at:?} ms emitted pages={terminal_pages}");
    assert_eq!(capability_pages, 1);
    assert!(terminal_at.is_some());
    assert_eq!(terminal_pages, 1, "terminal shutdown failure alert suppressed by per-action cooldown");
}

/// Critical alerts in a new boot must not be throttled by alert history from a previous boot hours earlier.
#[test]
fn r030_guarantee_new_boot_critical_alert_not_suppressed_by_old_history() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut sent = 0;
    // Twelve critical alerts during an incident in the first boot, one every 61 s.
    for n in 0..12u64 {
        let mut decision = Decision::new();
        engine.operational_alert(&format!("reason-{n}"), 1_000 + n * 61_000, &mut decision);
        sent += pages(&decision);
    }
    // Five quiet hours later the host powers off; it boots again and 100 s after boot a new critical condition occurs.
    let _ = step(&mut engine, 5 * 3600 * 1000, "OL");
    let mut saved = persist(&engine.state);
    saved.restore("boot-2".into(), 20_000);
    let mut next = Engine::new(&config, saved);
    let mut decision = Decision::new();
    next.operational_alert("safety_state_uncertain", 100_000, &mut decision);
    let after_boot = pages(&decision);
    let mut decision = Decision::new();
    next.operational_alert("host_shutdown_unavailable", 30 * MIN, &mut decision);
    let after_30_min = pages(&decision);
    println!("R030 post-boot suppression: boot-1 pages sent={sent}; new boot +80 s pages={after_boot}; +30 min pages={after_30_min}");
    assert_eq!(sent, 12);
    assert_eq!(after_boot + after_30_min, 2, "five-hour-old alert history suppresses critical alerts after a new boot");
}

/// After a commitment triggered directly by an emergency (OB LB) reaches terminal failure,
/// continued emergency must cause at least one further bounded series (R-04 claim).
#[test]
fn r030_guarantee_emergency_initiated_terminal_failure_escalates() {
    let config = armed();
    for (label, initial) in [("duration-then-LB", "OB"), ("LB-initiated", "OB LB")] {
        let mut engine = Engine::new(&config, State::new("boot-1".into()));
        let (mut requests, mut escalations, mut terminal) = (0, 0, 0);
        for second in (0..=900).step_by(2) {
            let now = second * 1000;
            let status = if initial == "OB" && second < 60 { "OB" } else { "OB LB" };
            let decision = step(&mut engine, now, status);
            requests += answer(&mut engine, &decision, Outcome::Failed);
            escalations += events(&decision, "shutdown_escalation");
            terminal += events(&decision, "shutdown_terminal_failure");
        }
        let series = engine.state.shutdown_execution.as_ref().map(|item| item.series);
        println!("R030 escalation {label}: requests={requests} terminal_failures={terminal} escalations={escalations} series={series:?} over 15 min of continued LB");
        assert!(escalations >= 1, "{label}: no automatic escalation after terminal failure under continued emergency");
    }
}

/// An accepted request that never progresses is re-requested only by operator action or broker re-verification.
#[test]
fn r030_characterize_accepted_but_stalled_request_is_not_resubmitted_automatically() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut requests, mut unconfirmed, mut pages_seen) = (0, 0, 0);
    for second in (0..=1800).step_by(2) {
        let now = second * 1000;
        let decision = step(&mut engine, now, if second < 60 { "OB" } else { "OB LB" });
        requests += answer(&mut engine, &decision, Outcome::Changed);
        unconfirmed += events(&decision, "shutdown_progress_unconfirmed");
        pages_seen += pages(&decision);
    }
    println!("R030 accepted-stalled: requests={requests} unconfirmed_events={unconfirmed} pages={pages_seen} over 30 min");
    let mut decision = Decision::new();
    engine.request_shutdown_retry("operator retry", false);
    let mut after = 0;
    for second in (1802..=1900).step_by(2) {
        decision = step(&mut engine, second * 1000, "OB LB");
        after += answer(&mut engine, &decision, Outcome::Changed);
    }
    let _ = decision;
    println!("R030 accepted-stalled: requests after operator retry={after}");
    assert_eq!(requests, 1);
    assert_eq!(unconfirmed, 1);
    assert_eq!(after, 1);
}

/// R-03: a flapping trusted rule bounded across engine restarts, with critical lane separate.
#[test]
fn r030_characterize_budget_bounds_and_critical_lane_cap() {
    let config = armed();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let mut sent = 0;
    for n in 0..600u64 {
        let mut decision = Decision::new();
        engine.operational_alert(&format!("r{n}"), n * 6_000, &mut decision); // every 6 s for 1 h
        sent += pages(&decision);
    }
    println!("R030 critical alerts offered every 6 s for one hour: delivered={sent}");
    assert!(sent <= 12);
}

/// Realistic variant: the owner pages on "outage for 5 s" (critical) and on shutdown failure via the
/// same Pushover action. The committed shutdown (30 s) fails terminally less than 60 s after the outage page.
#[test]
fn r030_guarantee_terminal_failure_alert_survives_preceding_outage_page() {
    let mut config = armed();
    let rule: crate::config::Rule = toml::from_str(
        "id = \"outage_page\"\nwhen = \"outage_notice\"\nseverity = \"critical\"\nactions = [\"page\"]\n",
    )
    .unwrap();
    config.rules.push(rule);
    config.validate().unwrap();
    let mut engine = Engine::new(&config, State::new("boot-1".into()));
    let (mut outage_pages, mut terminal_pages, mut terminal_at) = (0, 0, None);
    for second in (0..=180).step_by(2) {
        let now = second * 1000;
        let decision = step(&mut engine, now, "OB");
        answer(&mut engine, &decision, Outcome::Failed);
        if events(&decision, "shutdown_terminal_failure") > 0 {
            terminal_at = Some(now);
            terminal_pages += pages(&decision);
        } else {
            outage_pages += pages(&decision);
        }
    }
    println!("R030 outage page then terminal failure: outage pages={outage_pages}; terminal at {terminal_at:?} ms pages={terminal_pages}");
    assert_eq!(terminal_pages, 1, "terminal shutdown failure alert suppressed by the outage page's cooldown");
}
