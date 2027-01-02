//! Groups failed capability checks into incidents and decides when to alert.
//! It never changes a capability or delays a shutdown. Those use the raw result.
use crate::config::ProtectionAlerts;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Shortest time between two alerts about one capability during power outages.
const OUTAGE_ALERT_FLOOR_MS: u64 = 300_000;
const MAX_EPISODES: usize = 64;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Incident {
    opened_ms: u64,
    failing_since_ms: Option<u64>,
    healthy_since_ms: u64,
    consecutive: u32,
    failed_checks: u32,
    detail: String,
    alerted_ms: Option<u64>,
    recurring: bool,
}

/// Alert history of one capability. Times use the boot clock.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    incident: Option<Incident>,
    episodes_ms: Vec<u64>,
    last_alert_ms: Option<u64>,
    last_outage_alert_ms: Option<u64>,
    alerted_this_outage: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Checks have kept failing for the confirmation time.
    Sustained,
    /// Short failures keep coming back.
    Recurring,
    /// Protection is missing while the host runs on battery.
    Outage,
    Reminder,
    Restored,
}

#[derive(Clone, Debug, Serialize)]
pub struct Notice {
    pub capability: String,
    pub kind: Kind,
    pub duration_ms: u64,
    pub failed_checks: u32,
    pub detail: String,
}

/// Record the result of one completed check.
pub fn observe(
    histories: &mut BTreeMap<String, History>,
    capability: &str,
    problem: Option<&str>,
    now: u64,
) {
    let Some(problem) = problem else {
        if let Some(incident) = histories
            .get_mut(capability)
            .and_then(|history| history.incident.as_mut())
        {
            if incident.failing_since_ms.take().is_some() {
                incident.healthy_since_ms = now;
                incident.consecutive = 0;
            }
        }
        return;
    };
    let history = histories.entry(capability.to_owned()).or_default();
    let incident = history.incident.get_or_insert_with(|| Incident {
        opened_ms: now,
        ..Incident::default()
    });
    if incident.failing_since_ms.is_none() {
        incident.failing_since_ms = Some(now);
        if history.episodes_ms.len() == MAX_EPISODES {
            history.episodes_ms.remove(0);
        }
        history.episodes_ms.push(now);
    }
    incident.consecutive = incident.consecutive.saturating_add(1);
    incident.failed_checks = incident.failed_checks.saturating_add(1);
    problem.clone_into(&mut incident.detail);
}

/// Return the notices that are due. `outage` means the host is on battery, was
/// last seen on battery, or is already preparing or committed to shut down.
pub fn advance(
    histories: &mut BTreeMap<String, History>,
    settings: &ProtectionAlerts,
    now: u64,
    outage: bool,
) -> Vec<Notice> {
    let since = |time: u64| now.saturating_sub(time);
    let mut notices = Vec::new();
    for (capability, history) in histories.iter_mut() {
        if !outage {
            history.alerted_this_outage = false;
        }
        history
            .episodes_ms
            .retain(|time| since(*time) < settings.recurring_window_secs * 1000);
        let Some(incident) = history.incident.as_mut() else {
            continue;
        };
        let failing = incident.failing_since_ms;
        let notice = |incident: &Incident, kind| Notice {
            capability: capability.clone(),
            kind,
            duration_ms: failing
                .unwrap_or(incident.healthy_since_ms)
                .max(if kind == Kind::Restored { 0 } else { now })
                .saturating_sub(incident.opened_ms),
            failed_checks: incident.failed_checks,
            detail: incident.detail.clone(),
        };
        if failing.is_none() {
            let quiet = if incident.recurring {
                settings.recurring_window_secs.max(settings.restore_secs)
            } else {
                settings.restore_secs
            };
            if since(incident.healthy_since_ms) >= quiet * 1000 {
                if incident.alerted_ms.is_some() {
                    notices.push(notice(incident, Kind::Restored));
                }
                history.incident = None;
                continue;
            }
        }
        // Power is the one condition that never waits for confirmation.
        let kind = if outage
            && failing.is_some()
            && !history.alerted_this_outage
            && history
                .last_outage_alert_ms
                .is_none_or(|last| since(last) >= OUTAGE_ALERT_FLOOR_MS)
        {
            history.alerted_this_outage = true;
            history.last_outage_alert_ms = Some(now);
            Kind::Outage
        } else if let Some(last) = incident.alerted_ms {
            if settings.reminder_secs == 0 || since(last) < settings.reminder_secs * 1000 {
                continue;
            }
            Kind::Reminder
        } else if history
            .last_alert_ms
            .is_some_and(|last| since(last) < settings.min_interval_secs * 1000)
        {
            continue;
        } else if failing.is_some_and(|start| since(start) >= settings.confirm_secs * 1000)
            && (incident.consecutive >= 2 || settings.confirm_secs == 0)
        {
            Kind::Sustained
        } else if settings.recurring_failures > 0
            && history.episodes_ms.len() >= settings.recurring_failures
        {
            incident.recurring = true;
            Kind::Recurring
        } else {
            continue;
        };
        incident.alerted_ms = Some(now);
        history.last_alert_ms = Some(now);
        notices.push(notice(incident, kind));
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sim {
        histories: BTreeMap<String, History>,
        settings: ProtectionAlerts,
        sent: Vec<(u64, Kind)>,
    }
    impl Sim {
        fn new() -> Self {
            Self {
                histories: BTreeMap::new(),
                settings: ProtectionAlerts::default(),
                sent: vec![],
            }
        }
        /// Advance one second. `check` is the result completing in that second.
        fn tick(&mut self, sec: u64, check: Option<bool>, outage: bool) {
            if let Some(ok) = check {
                let problem = (!ok).then_some("no answer");
                observe(&mut self.histories, "host_shutdown", problem, sec * 1000);
            }
            for notice in advance(&mut self.histories, &self.settings, sec * 1000, outage) {
                self.sent.push((sec, notice.kind));
            }
        }
        /// Healthy checks each minute, except where `failing` says otherwise.
        fn run(&mut self, secs: std::ops::Range<u64>, failing: impl Fn(u64) -> bool, outage: bool) {
            for sec in secs {
                let bad = failing(sec);
                let due = if bad { sec % 10 == 0 } else { sec % 60 == 0 };
                let recovered = sec > 0 && !bad && failing(sec - 1);
                self.tick(sec, (due || recovered).then_some(!bad), outage);
            }
        }
        fn kinds(&self) -> Vec<Kind> {
            self.sent.iter().map(|(_, kind)| *kind).collect()
        }
    }

    #[test]
    fn isolated_transient_failures_send_nothing() {
        let mut sim = Sim::new();
        // Three two-second failures within 45 minutes, then one the next day.
        sim.run(
            0..90_000,
            |s| {
                [1200, 2710, 3860, 85_000]
                    .iter()
                    .any(|t| (*t..t + 2).contains(&s))
            },
            false,
        );
        assert_eq!(sim.sent, vec![]);
        assert!(sim.histories["host_shutdown"].incident.is_none());
    }

    #[test]
    fn sustained_failure_sends_one_alert_reminders_and_one_restoration() {
        let mut sim = Sim::new();
        sim.run(0..50_000, |s| (600..45_000).contains(&s), false);
        assert_eq!(
            sim.sent,
            vec![
                (660, Kind::Sustained),
                (22_260, Kind::Reminder),
                (43_860, Kind::Reminder),
                (45_300, Kind::Restored)
            ]
        );
    }

    #[test]
    fn recurring_failures_become_one_incident() {
        let mut sim = Sim::new();
        // A two-second failure every five minutes for five hours.
        sim.run(
            0..30_000,
            |s| (300..18_000).contains(&s) && s % 300 < 2,
            false,
        );
        assert_eq!(sim.kinds(), vec![Kind::Recurring, Kind::Restored]);
        assert_eq!(sim.sent[0].0, 1500);
        assert!(sim.sent[1].0 >= 17_700 + 3600);
    }

    #[test]
    fn alert_rate_is_bounded_for_every_failure_pattern() {
        for (period, down) in [
            (7, 3),
            (65, 2),
            (200, 90),
            (400, 61),
            (700, 300),
            (1900, 900),
        ] {
            let mut sim = Sim::new();
            let hours = 24;
            sim.run(0..hours * 3600, |s| s % period < down, false);
            let alerts: Vec<u64> = sim
                .sent
                .iter()
                .filter(|(_, kind)| *kind != Kind::Restored)
                .map(|(sec, _)| *sec)
                .collect();
            assert!(!alerts.is_empty(), "{period}/{down} was hidden");
            assert!(
                alerts.windows(2).all(|pair| pair[1] - pair[0] >= 3600),
                "{period}/{down}: {alerts:?}"
            );
            assert!(sim.sent.len() - alerts.len() <= alerts.len());
        }
    }

    #[test]
    fn outage_escalates_the_first_failure_and_an_unconfirmed_one() {
        let mut sim = Sim::new();
        sim.tick(10, Some(false), true);
        assert_eq!(sim.sent, vec![(10, Kind::Outage)]);
        // A failure that began on utility power escalates when power is lost.
        let mut sim = Sim::new();
        sim.tick(10, Some(false), false);
        assert_eq!(sim.sent, vec![]);
        sim.tick(12, None, true);
        assert_eq!(sim.sent, vec![(12, Kind::Outage)]);
    }

    #[test]
    fn outage_escalates_after_an_earlier_alert_but_only_once() {
        let mut sim = Sim::new();
        sim.run(0..100, |_| true, false);
        assert_eq!(sim.kinds(), vec![Kind::Sustained]);
        sim.run(100..4000, |s| s % 20 < 15, true);
        assert_eq!(sim.kinds(), vec![Kind::Sustained, Kind::Outage]);
        // Brief power flicker cannot turn that into a stream of alerts.
        for sec in 4000..4600 {
            sim.tick(sec, Some(false), sec % 4 < 2);
        }
        assert!(sim.sent.len() <= 5, "{:?}", sim.sent);
    }

    #[test]
    fn immediate_confirmation_remains_configurable() {
        let mut sim = Sim::new();
        sim.settings.confirm_secs = 0;
        sim.tick(5, Some(false), false);
        assert_eq!(sim.sent, vec![(5, Kind::Sustained)]);
    }

    #[test]
    fn incident_survives_a_process_restart_without_repeating_its_alert() {
        let mut sim = Sim::new();
        sim.run(0..120, |_| true, false);
        sim.histories =
            serde_json::from_str(&serde_json::to_string(&sim.histories).unwrap()).unwrap();
        sim.run(120..900, |s| s < 300, false);
        assert_eq!(sim.kinds(), vec![Kind::Sustained, Kind::Restored]);
    }
}
