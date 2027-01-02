use crate::config::{Action, Condition, Config, Execution, Rule, Severity};
use crate::nut::{Beeper, Power, Sample};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub boot_ms: u64,
    pub wall_ms: u64,
}

fn after(now: u64, secs: u64) -> u64 {
    now.saturating_add(secs.saturating_mul(1000))
}
fn elapsed(now: u64, since: Option<u64>, secs: u64) -> bool {
    since.is_some_and(|time| now >= after(time, secs))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Normal,
    Abnormal,
    MitigationActive,
    PreShutdownPreparation,
    ShutdownPending,
    ShutdownDeferred,
    ShutdownCancelled,
    ShutdownCommitted,
    ShutdownFailed,
    RecoveryPending,
    RecoveryActive,
    RecoveryLockedOut,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Gate {
    since: Option<u64>,
    #[serde(skip)]
    samples: u32,
}
impl Gate {
    fn update(&mut self, value: Option<bool>, now: u64, seconds: u64, count: u32) -> bool {
        if value != Some(true) {
            *self = Self::default();
            return false;
        }
        self.since.get_or_insert(now);
        self.samples = self.samples.saturating_add(1);
        self.samples >= count && elapsed(now, self.since, seconds)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RuleState {
    pub active: bool,
    pub latched: bool,
    #[serde(default)]
    activation: Gate,
    #[serde(skip)]
    recovery: Gate,
    runs: u32,
    last_run: Option<u64>,
    pub incident: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preparation {
    pub start_ms: u64,
    pub due_ms: Option<u64>,
    pub priority_until_ms: u64,
    pub maximum_ms: u64,
    pub critical_pending: BTreeSet<String>,
    #[serde(default)]
    pub trigger: Option<Pick>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Workload {
    pub ownership: Ownership,
    pub attempts_ms: Vec<u64>,
    pub locked_ms: Option<u64>,
    pub observing_until_ms: Option<u64>,
    #[serde(skip)]
    stable_since_ms: Option<u64>,
    pub pending: Option<RecoveryRequest>,
    pub running: Option<String>,
    pub attempt_total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ownership {
    #[default]
    Unowned,
    Owned,
    Uncertain,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecoveryRequest {
    pick: Pick,
    #[serde(skip)]
    gate: Gate,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AlarmState {
    pub desired: Option<Beeper>,
    pub requested: Option<Beeper>,
    pub acknowledged: bool,
    pub reported: Option<String>,
    pub verified: bool,
    #[serde(default)]
    verified_before_disconnect: bool,
    pub original: Option<Beeper>,
    #[serde(default)]
    startup_enable_complete: bool,
    pub attempts: u8,
    pub pending: Option<String>,
    pub next_ms: u64,
    pub incident: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    pub boot_id: String,
    pub phase: Phase,
    pub last_power: Option<Power>,
    pub outage_ms: Option<u64>,
    pub loss_ms: Option<u64>,
    #[serde(skip)]
    pub online_samples: u32,
    pub preparation: Option<Preparation>,
    pub committed: bool,
    pub uncertain_start: bool,
    pub rules: BTreeMap<String, RuleState>,
    pub workloads: BTreeMap<String, Workload>,
    pub alarm: AlarmState,
    pub serial: u64,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub previous_boot: Option<BootHistory>,
    #[serde(default)]
    pub shutdown_execution: Option<ShutdownExecution>,
    #[serde(default)]
    pub exec_last_ms: BTreeMap<String, u64>,
    #[serde(default)]
    configured_shutdown_mode: Option<crate::config::Mode>,
    #[serde(default)]
    action_runs: BTreeMap<String, Vec<u64>>,
    #[serde(default)]
    ordinary_runs: Vec<u64>,
    #[serde(default)]
    critical_runs: Vec<u64>,
    #[serde(default)]
    protection_alert_runs: Vec<u64>,
    #[serde(default)]
    shutdown_alert_runs: Vec<u64>,
    #[serde(default)]
    reserved_alert_runs: BTreeMap<String, Vec<u64>>,
    #[serde(default)]
    authorization_alert_runs: Vec<u64>,
    #[serde(default)]
    low_battery_alert_runs: Vec<u64>,
    #[serde(default)]
    pub notifications: BTreeMap<String, PendingNotification>,
    #[serde(default)]
    pub startup_notified: bool,
    #[serde(default)]
    pub startup_after_commitment: bool,
    #[serde(default)]
    previous_notification_budget: Option<NotificationBudgetHistory>,
    #[serde(default)]
    pub protection_incidents: BTreeMap<String, crate::incidents::History>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingNotification {
    pub pick: Pick,
    pub context: Value,
    pub expires_ms: u64,
    #[serde(default)]
    pub retry_after_ms: u64,
    pub in_flight: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct NotificationBudgetHistory {
    boot_id: String,
    routine_attempts: usize,
    critical_attempts: usize,
    pending: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BootHistory {
    boot_id: String,
    outage_ms: Option<u64>,
    last_power: Option<Power>,
    committed: bool,
    execution: Option<ShutdownExecution>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShutdownStage {
    Committed,
    DispatchAttempted,
    RequestAccepted,
    RequestRejected,
    OutcomeUncertain,
    RetryPending,
    TerminalFailure,
    Simulated,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShutdownExecution {
    pub boot_id: String,
    mode: crate::config::Mode,
    pick: Pick,
    emergency: bool,
    pub deadline_ms: u64,
    pub committed_ms: u64,
    pub stage: ShutdownStage,
    pub last_result: Option<ShutdownStage>,
    pub attempts: u8,
    pub next_ms: Option<u64>,
    pub action_id: Option<String>,
    pub dispatch_ms: Option<u64>,
    pub notified: bool,
    #[serde(default = "first_series")]
    pub series: u8,
    #[serde(default)]
    series_started_ms: u64,
    #[serde(default)]
    pub pending_escalation: Option<String>,
    #[serde(default)]
    pub accepted_ms: Option<u64>,
    #[serde(default)]
    pub progress_unconfirmed: bool,
    #[serde(default)]
    terminal_ms: Option<u64>,
    #[serde(default)]
    last_failure_notice_ms: Option<u64>,
    #[serde(default)]
    emergency_backoff_step: u8,
}

fn first_series() -> u8 {
    1
}

impl ShutdownExecution {
    pub fn belongs_to(&self, mode: crate::config::Mode) -> bool {
        self.mode == mode
    }
}

impl State {
    pub fn new(boot_id: String) -> Self {
        Self {
            version: 1,
            boot_id,
            phase: Phase::Normal,
            last_power: None,
            outage_ms: None,
            loss_ms: None,
            online_samples: 0,
            preparation: None,
            committed: false,
            uncertain_start: false,
            rules: BTreeMap::new(),
            workloads: BTreeMap::new(),
            alarm: AlarmState::default(),
            serial: 0,
            generation: 0,
            previous_boot: None,
            shutdown_execution: None,
            exec_last_ms: BTreeMap::new(),
            configured_shutdown_mode: None,
            action_runs: BTreeMap::new(),
            ordinary_runs: vec![],
            critical_runs: vec![],
            protection_alert_runs: vec![],
            shutdown_alert_runs: vec![],
            reserved_alert_runs: BTreeMap::new(),
            authorization_alert_runs: vec![],
            low_battery_alert_runs: vec![],
            notifications: BTreeMap::new(),
            startup_notified: false,
            startup_after_commitment: false,
            previous_notification_budget: None,
            protection_incidents: BTreeMap::new(),
        }
    }

    pub fn restore(&mut self, boot_id: String, now: u64) {
        let new_boot = self.boot_id != boot_id;
        // A restart invalidates sample streaks. Boot-clock outage deadlines survive service restarts.
        self.online_samples = 0;
        if new_boot {
            self.startup_notified = false;
            self.startup_after_commitment = self.committed;
            if self.outage_ms.is_some() || self.committed || self.preparation.is_some() {
                self.previous_boot = Some(BootHistory {
                    boot_id: self.boot_id.clone(),
                    outage_ms: self.outage_ms,
                    last_power: self.last_power,
                    committed: self.committed,
                    execution: self.shutdown_execution.take(),
                });
            }
            self.previous_notification_budget = Some(NotificationBudgetHistory {
                boot_id: self.boot_id.clone(),
                routine_attempts: self.ordinary_runs.len(),
                critical_attempts: self.critical_runs.len()
                    + self.protection_alert_runs.len()
                    + self.shutdown_alert_runs.len()
                    + self
                        .reserved_alert_runs
                        .values()
                        .map(Vec::len)
                        .sum::<usize>(),
                pending: self.notifications.len(),
            });
            self.boot_id = boot_id;
            self.committed = false;
            self.shutdown_execution = None;
            self.last_power = None;
            self.outage_ms = None;
            self.loss_ms = None;
            self.preparation = None;
            self.phase = Phase::Normal;
            self.rules.clear();
            self.exec_last_ms.clear();
            self.action_runs.clear();
            self.ordinary_runs.clear();
            self.critical_runs.clear();
            self.protection_alert_runs.clear();
            self.shutdown_alert_runs.clear();
            self.reserved_alert_runs.clear();
            self.authorization_alert_runs.clear();
            self.low_battery_alert_runs.clear();
            self.notifications.clear();
            self.protection_incidents.clear();
            self.alarm = AlarmState::default();
        } else {
            for rule in self.rules.values_mut() {
                rule.activation.samples = 0;
                rule.recovery = Gate::default();
            }
            if let Some(prep) = &mut self.preparation {
                prep.critical_pending.clear();
            }
            if let Some(execution) = &mut self.shutdown_execution {
                if execution.stage == ShutdownStage::DispatchAttempted {
                    execution.stage = ShutdownStage::OutcomeUncertain;
                    execution.last_result = Some(ShutdownStage::OutcomeUncertain);
                    execution.next_ms = Some(now);
                }
            }
        }
        for workload in self.workloads.values_mut() {
            if workload.running.take().is_some() {
                workload.ownership = Ownership::Uncertain;
            }
            if let Some(pending) = &mut workload.pending {
                pending.gate = Gate::default();
            }
            workload.stable_since_ms = None;
            if new_boot {
                workload.attempts_ms.fill(now);
                workload.locked_ms = workload.locked_ms.map(|_| now);
                workload.observing_until_ms = None;
            }
        }
        if self.alarm.pending.take().is_some() {
            self.alarm.acknowledged = false;
        }
        if new_boot {
            self.alarm.next_ms = now;
        }
    }

    pub fn recovery_countdowns(&self, config: &Config, now: u64) -> BTreeMap<&str, Value> {
        self.workloads.iter().map(|(name, workload)| {
            let settings = config.recovery_for(name);
            let minimum = workload.attempts_ms.last().map(|stamp| after(*stamp, settings.interval_secs));
            let release = workload.locked_ms.zip(settings.release_secs).map(|(stamp,secs)| after(stamp,secs));
            let stable = workload.pending.as_ref().and_then(|request| {
                let threshold = config.rules.iter().find(|rule|rule.id == request.pick.rule)
                    .map_or(settings.stability_secs,|rule|settings.stability_secs.max(rule.recovery_secs));
                request.gate.since.map(|since|after(since,threshold))
            });
            let remaining = |deadline: Option<u64>| deadline.map(|stamp|stamp.saturating_sub(now));
            (name.as_str(),json!({"stable_ms":remaining(stable),"retry_interval_ms":remaining(minimum),
                "observation_ms":remaining(workload.observing_until_ms),"lockout_release_ms":remaining(release),
                "shutdown_inhibited":self.preparation.is_some() || self.committed }))
        }).collect()
    }

    fn id(&mut self, now: u64) -> String {
        self.serial = self.serial.saturating_add(1);
        format!("{}-{now}-{}", self.boot_id, self.serial)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pick {
    pub incident: String,
    pub rule: String,
    pub action: String,
    pub severity: Severity,
}

#[derive(Clone, Debug)]
pub enum EffectKind {
    Notify,
    Exec,
    Hook {
        hook: String,
        recovery: bool,
    },
    Preparation {
        hooks: Vec<(String, String)>,
        deadline_ms: u64,
    },
    Shutdown {
        emergency: bool,
    },
    Beeper(Beeper),
}

#[derive(Clone, Debug)]
pub struct Effect {
    pub id: String,
    pub pick: Pick,
    pub kind: EffectKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Changed,
    Noop,
    Failed,
    Uncertain,
    Simulated,
}

pub struct Receipt {
    pub id: String,
    pub pick: Pick,
    pub workload: Option<String>,
    pub recovery: bool,
    pub outcome: Outcome,
    pub alarm: bool,
    pub detail: String,
}

pub struct Decision {
    pub effects: Vec<Effect>,
    pub audit: Vec<Value>,
}

impl Decision {
    fn new() -> Self {
        Self {
            effects: vec![],
            audit: vec![],
        }
    }
    fn record(&mut self, event: &str, pick: &Pick, detail: Value) {
        self.audit.push(
            json!({"event":event,"incident":pick.incident,"rule":pick.rule,
            "action":pick.action,"severity":pick.severity,"detail":detail}),
        );
    }
}

struct Evaluation<'a> {
    config: &'a Config,
    sample: &'a Sample,
    healthy: bool,
    state: &'a State,
    now: u64,
    memo: BTreeMap<&'a str, Option<bool>>,
}

impl<'a> Evaluation<'a> {
    fn condition(&mut self, id: &'a str) -> Option<bool> {
        if let Some(result) = self.memo.get(id) {
            return *result;
        }
        let condition = self.config.conditions.get(id)?;
        let result = match condition {
            Condition::All { of } => combine(of.iter().map(|child| self.condition(child)), true),
            Condition::Any { of } => combine(of.iter().map(|child| self.condition(child)), false),
            Condition::Not { of } => self.condition(of).map(|value| !value),
            Condition::Numeric { metric, op, value } => self
                .healthy
                .then(|| self.sample.numeric(metric))
                .flatten()
                .map(|actual| op.test(actual, *value)),
            Condition::Flag { flag, present } => self
                .sample
                .flags()
                .map(|flags| flags.contains(flag.as_str()) == *present),
            Condition::Power { is } => self.sample.power().map(|power| power == *is),
            Condition::PreviousPower { is } => self.state.last_power.map(|power| power == *is),
            Condition::Communication { healthy } => Some(self.healthy == *healthy),
            Condition::ShutdownClear => {
                Some(self.state.preparation.is_none() && !self.state.committed)
            }
            Condition::CommunicationElapsed { seconds } => {
                Some(elapsed(self.now, self.state.loss_ms, *seconds))
            }
            Condition::OutageElapsed { seconds } => match self.sample.power() {
                Some(Power::Online) => Some(false),
                Some(Power::Battery) => Some(elapsed(self.now, self.state.outage_ms, *seconds)),
                None => None,
            },
        };
        self.memo.insert(id, result);
        result
    }
}

fn combine(values: impl Iterator<Item = Option<bool>>, all: bool) -> Option<bool> {
    let mut unknown = false;
    for value in values {
        match value {
            Some(v) if v != all => return Some(v),
            None => unknown = true,
            _ => {}
        }
    }
    (!unknown).then_some(all)
}

pub struct Engine<'a> {
    pub config: &'a Config,
    pub state: State,
    rules: Vec<&'a Rule>,
    last_boot_ms: u64,
    suppressed: (u64, u64),
}

impl<'a> Engine<'a> {
    pub fn new(config: &'a Config, mut state: State) -> Self {
        let mut rules: Vec<_> = config.rules.iter().collect();
        rules.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.id.cmp(&b.id)));
        state
            .rules
            .retain(|id, _| rules.iter().any(|rule| &rule.id == id));
        // Configuration changes must not resurrect queued actions whose identity changed.
        for workload in state.workloads.values_mut() {
            if workload.pending.as_ref().is_some_and(|request| {
                !rules.iter().any(|rule| {
                    rule.id == request.pick.rule
                        && (rule.actions.contains(&request.pick.action)
                            || rule.recovery_actions.contains(&request.pick.action))
                })
            }) {
                workload.pending = None;
            }
        }
        let mode = config.shutdown_mode();
        if state
            .configured_shutdown_mode
            .is_some_and(|previous| previous != mode)
            || state
                .shutdown_execution
                .as_ref()
                .is_some_and(|item| item.boot_id != state.boot_id || item.mode != mode)
        {
            state.committed = false;
            state.shutdown_execution = None;
            state.preparation = None;
            state.last_power = None;
            state.outage_ms = None;
            state.loss_ms = None;
            state.rules.clear();
        }
        state.configured_shutdown_mode = Some(mode);
        Self {
            config,
            state,
            rules,
            last_boot_ms: 0,
            suppressed: (0, 0),
        }
    }

    fn evaluate<'b>(&'b self, sample: &'b Sample, now: u64) -> Evaluation<'b> {
        Evaluation {
            config: self.config,
            sample,
            healthy: sample.power().is_some(),
            state: &self.state,
            now,
            memo: BTreeMap::new(),
        }
    }

    pub fn next_shutdown_boundary(&self, now: u64) -> Option<u64> {
        if let Some(retry) = self
            .state
            .shutdown_execution
            .as_ref()
            .and_then(|item| item.next_ms)
        {
            // Retry eligibility should wake the loop without pretending acquisition failed.
            return (retry > now).then_some(retry);
        }
        let prep = self.state.preparation.as_ref()?;
        let due = prep.due_ms?;
        if now < due {
            return Some(due);
        }
        let critical = self.config.shutdown.hook_priority && !prep.critical_pending.is_empty();
        let beyond_due = if critical {
            prep.maximum_ms
                .min(after(due, self.config.shutdown.max_deferral_secs))
        } else {
            due
        };
        Some(prep.priority_until_ms.max(beyond_due))
    }

    pub fn step(&mut self, mut sample: Sample, clock: Clock) -> Decision {
        let now = clock.boot_ms;
        self.last_boot_ms = now;
        let mut decision = Decision::new();
        let old_phase = self.state.phase;
        let previous_power = self.state.last_power;
        let age = sample.acquired_boot_ms.map_or_else(
            || clock.wall_ms.saturating_sub(sample.wall_ms),
            |stamp| clock.boot_ms.saturating_sub(stamp),
        );
        if age > 5000 + self.config.poll_ms {
            sample.error = Some("sample is stale".into());
        }
        match sample.power() {
            Some(Power::Battery) => {
                self.state.online_samples = 0;
                self.state.last_power = Some(Power::Battery);
                self.state.outage_ms.get_or_insert(now);
            }
            Some(Power::Online) => {
                self.state.online_samples = self.state.online_samples.saturating_add(1).min(2);
                if self.state.outage_ms.is_none() || self.state.online_samples >= 2 {
                    self.state.last_power = Some(Power::Online);
                }
            }
            None => self.state.online_samples = 0,
        }
        if sample.power().is_some() {
            self.state.loss_ms = None;
        } else {
            self.state.loss_ms.get_or_insert(now);
        }

        if previous_power == Some(Power::Battery)
            && self.state.last_power == Some(Power::Online)
            && self.state.online_samples >= 2
        {
            self.lifecycle_alert("utility_restored", None, now, &mut decision);
        }
        let mut evaluator = self.evaluate(&sample, now);
        let conditions: Vec<_> = self
            .rules
            .iter()
            .map(|rule| {
                let active = evaluator.condition(&rule.when);
                let recovered = rule
                    .recover_when
                    .as_ref()
                    .map_or_else(|| active.map(|value| !value), |id| evaluator.condition(id));
                (active, recovered)
            })
            .collect();
        let confirmed_online = self.state.online_samples >= 2;
        let mut picks = Vec::new();
        for (rule, (active, recovered)) in
            self.rules.iter().copied().zip(conditions.iter().copied())
        {
            let state = self.state.rules.entry(rule.id.clone()).or_default();
            if state.active {
                if active == Some(true) {
                    state.recovery = Gate::default();
                }
                if !state.latched
                    && active != Some(true)
                    && (confirmed_online
                        || !rule
                            .recovery_actions
                            .iter()
                            .any(|id| matches!(self.config.actions[id], Action::Cancel)))
                    && state.recovery.update(
                        recovered,
                        now,
                        rule.recovery_secs,
                        rule.recovery_samples,
                    )
                {
                    if let Some(incident) = state.incident.clone() {
                        picks.extend(rule.recovery_actions.iter().map(|id| Pick {
                            incident: incident.clone(),
                            rule: rule.id.clone(),
                            action: id.clone(),
                            severity: rule.severity,
                        }));
                        decision.record(
                            "rule_recovered",
                            &Pick {
                                incident,
                                rule: rule.id.clone(),
                                action: String::new(),
                                severity: rule.severity,
                            },
                            Value::Null,
                        );
                    }
                    *state = RuleState::default();
                } else if active == Some(true)
                    && state.runs < rule.max_runs
                    && elapsed(now, state.last_run, rule.cooldown_secs)
                {
                    state.runs += 1;
                    state.last_run = Some(now);
                    picks.extend(rule.actions.iter().map(|id| Pick {
                        incident: state.incident.clone().unwrap_or_default(),
                        rule: rule.id.clone(),
                        action: id.clone(),
                        severity: rule.severity,
                    }));
                }
                continue;
            }
            let samples = if rule
                .actions
                .iter()
                .any(|id| matches!(self.config.actions[id], Action::Cancel))
            {
                rule.samples.max(2)
            } else {
                rule.samples
            };
            if state
                .activation
                .update(active, now, rule.duration_secs, samples)
                && (confirmed_online
                    || !rule
                        .actions
                        .iter()
                        .any(|id| matches!(self.config.actions[id], Action::Cancel)))
            {
                let incident = self.state.id(now);
                let state = self.state.rules.get_mut(&rule.id).unwrap();
                state.active = true;
                state.latched = rule.latch;
                state.runs = 1;
                state.last_run = Some(now);
                state.incident = Some(incident.clone());
                decision.record(
                    "rule_activated",
                    &Pick {
                        incident: incident.clone(),
                        rule: rule.id.clone(),
                        action: String::new(),
                        severity: rule.severity,
                    },
                    Value::Null,
                );
                picks.extend(rule.actions.iter().map(|id| Pick {
                    incident: incident.clone(),
                    rule: rule.id.clone(),
                    action: id.clone(),
                    severity: rule.severity,
                }));
            }
        }

        let emergency = picks
            .iter()
            .find(|pick| matches!(self.config.actions[&pick.action], Action::Emergency))
            .cloned();
        let shutdown = picks
            .iter()
            .find(|pick| matches!(self.config.actions[&pick.action], Action::Shutdown))
            .cloned();
        let cancel = picks
            .iter()
            .find(|pick| matches!(self.config.actions[&pick.action], Action::Cancel))
            .cloned();
        let battery_history = self.state.outage_ms.is_some();
        if self.state.committed
            && self.state.shutdown_execution.is_none()
            && self.config.shutdown_mode() != crate::config::Mode::DryRun
        {
            // Legacy commitments have no execution evidence or mode. Require current battery evidence.
            if sample.power() == Some(Power::Battery) {
                self.state.committed = false;
                let pick = Pick {
                    incident: self.state.id(now),
                    rule: "legacy_commitment".into(),
                    action: "commit".into(),
                    severity: Severity::Critical,
                };
                self.commit(pick, false, now, &mut decision);
            } else if confirmed_online {
                self.state.committed = false;
            }
        }
        if confirmed_online
            && self.state.committed
            && self.config.shutdown_mode() == crate::config::Mode::DryRun
            && emergency.is_none()
            && shutdown.is_none()
        {
            self.state.committed = false;
            self.state.shutdown_execution = None;
            decision
                .audit
                .push(json!({"event":"dry_run_incident_closed","severity":"info"}));
        }
        if self.state.committed && emergency.is_some() {
            self.request_shutdown_retry("new emergency", true);
        }
        if let Some(pick) = emergency {
            self.commit(pick, true, now, &mut decision);
        } else if !self.state.committed {
            if shutdown.is_none()
                && confirmed_online
                && cancel.is_some()
                && self.state.preparation.take().is_some()
            {
                decision.record("shutdown_cancelled", cancel.as_ref().unwrap(), Value::Null);
                self.state.phase = Phase::ShutdownCancelled;
            }
            if !confirmed_online {
                for pick in &picks {
                    if let Action::Prepare {
                        hooks,
                        shutdown_after_secs,
                    } = &self.config.actions[&pick.action]
                    {
                        self.prepare(
                            pick.clone(),
                            hooks,
                            *shutdown_after_secs,
                            now,
                            &mut decision,
                        );
                    }
                }
            }
            if let Some(pick) = shutdown {
                if let Some(prep) = &mut self.state.preparation {
                    prep.due_ms = Some(prep.due_ms.map_or(now, |due| due.min(now)));
                    prep.trigger = Some(pick);
                } else {
                    self.commit(pick, false, now, &mut decision);
                }
            }
            if self
                .state
                .preparation
                .as_ref()
                .is_some_and(|prep| prep.due_ms.is_none() && now >= prep.maximum_ms)
            {
                self.state.preparation = None;
                self.state.phase = Phase::ShutdownCancelled;
                decision
                    .audit
                    .push(json!({"event":"preparation_expired","severity":"warning"}));
            }
            if let Some(prep) = &self.state.preparation {
                if let Some(due) = prep.due_ms.filter(|due| now >= *due) {
                    // One fresh online sample may have arrived just before the deadline.
                    // It does not cancel protection and cannot postpone the deadline.
                    let critical = self.config.shutdown.hook_priority
                        && !prep.critical_pending.is_empty()
                        && now < prep.maximum_ms
                        && now < after(due, self.config.shutdown.max_deferral_secs);
                    let base = now < prep.priority_until_ms;
                    if critical || base {
                        self.state.phase = Phase::ShutdownDeferred;
                    } else {
                        let pick = prep.trigger.clone().unwrap_or_else(|| Pick {
                            incident: self.state.id(now),
                            rule: "shutdown_deadline".into(),
                            action: "commit".into(),
                            severity: Severity::Critical,
                        });
                        self.commit(pick, false, now, &mut decision);
                    }
                }
            }
        }
        if !self.state.committed
            && self.state.last_power.is_none()
            && self
                .config
                .shutdown
                .unknown_power_shutdown_secs
                .is_some_and(|seconds| elapsed(now, self.state.loss_ms, seconds))
        {
            let pick = Pick {
                incident: self.state.id(now),
                rule: "unknown_power_timeout".into(),
                action: "commit".into(),
                severity: Severity::Critical,
            };
            self.commit(pick, false, now, &mut decision);
        }
        let fresh_emergency = sample.power() == Some(Power::Battery)
            && sample.flags().is_some_and(|flags| flags.contains("LB"));
        if let Some(item) = self
            .state
            .shutdown_execution
            .as_mut()
            .filter(|item| item.stage == ShutdownStage::TerminalFailure)
        {
            let seconds = if item.emergency {
                (self
                    .config
                    .shutdown
                    .emergency_cooldown_secs
                    .saturating_mul(1 << item.emergency_backoff_step.min(8)))
                .min(self.config.shutdown.emergency_max_backoff_secs)
            } else {
                self.config.shutdown.ordinary_terminal_retry_secs
            };
            if item.pending_escalation.is_none()
                && (fresh_emergency || (!item.emergency && sample.power() == Some(Power::Battery)))
                && elapsed(
                    now,
                    item.terminal_ms.or(Some(item.series_started_ms)),
                    seconds,
                )
            {
                item.pending_escalation = Some(
                    if item.emergency {
                        "persistent fresh low battery"
                    } else {
                        "persistent battery operation"
                    }
                    .into(),
                );
            }
        }
        self.shutdown_progress(now, &mut decision);
        if confirmed_online && self.state.preparation.is_none() && !self.state.committed {
            self.state.outage_ms = None;
        }
        let mut beeper = None;
        for pick in picks {
            match &self.config.actions[&pick.action] {
                Action::Log { message } => decision.record("message", &pick, json!(message)),
                Action::Notify { .. } => {
                    let low_battery = fresh_emergency
                        && pick.severity == Severity::Critical
                        && self.rules.iter().any(|rule| {
                            rule.id == pick.rule
                                && rule
                                    .actions
                                    .iter()
                                    .any(|id| matches!(self.config.actions[id], Action::Emergency))
                        });
                    if low_battery {
                        let mut notice = pick;
                        notice.rule = format!("lifecycle:low_battery:{}", notice.rule);
                        self.emit_with_budget(
                            notice,
                            EffectKind::Notify,
                            now,
                            &mut decision,
                            Some("low_battery"),
                        );
                    } else {
                        self.emit(pick, EffectKind::Notify, now, &mut decision);
                    }
                }
                Action::Exec { .. } => {
                    let ready = self
                        .state
                        .exec_last_ms
                        .get(&pick.action)
                        .is_none_or(|previous| now.saturating_sub(*previous) >= 1000);
                    if ready {
                        self.state.exec_last_ms.insert(pick.action.clone(), now);
                        self.emit(pick, EffectKind::Exec, now, &mut decision);
                    } else {
                        decision.record("exec_rate_limited", &pick, Value::Null);
                    }
                }
                Action::Mitigate { hook } if !self.state.committed => {
                    self.mitigate(pick, hook, now, &mut decision)
                }
                Action::Recover { hook } => {
                    let workload = self
                        .state
                        .workloads
                        .entry(self.config.hooks[hook].workload.clone())
                        .or_default();
                    // The single slot prevents another rule for this workload from bypassing its budget.
                    if workload.pending.is_none() {
                        workload.pending = Some(RecoveryRequest {
                            pick,
                            gate: Gate::default(),
                        });
                    }
                }
                Action::Beeper { request } if beeper.is_none() => beeper = Some((pick, *request)),
                _ => {}
            }
        }
        let active_beeper =
            self.rules
                .iter()
                .copied()
                .zip(conditions.iter())
                .find_map(|(rule, (condition, _))| {
                    let state = &self.state.rules[&rule.id];
                    if !state.active || *condition != Some(true) {
                        return None;
                    }
                    rule.actions.iter().find_map(|id| {
                        if let Action::Beeper { request } = self.config.actions[id] {
                            Some((
                                Pick {
                                    incident: state.incident.clone().unwrap_or_default(),
                                    rule: rule.id.clone(),
                                    action: id.clone(),
                                    severity: rule.severity,
                                },
                                request,
                            ))
                        } else {
                            None
                        }
                    })
                });
        let beeper = match (beeper, active_beeper) {
            (Some(new), Some(active)) => {
                let index = |id: &str| {
                    self.rules
                        .iter()
                        .position(|rule| rule.id == id)
                        .unwrap_or(usize::MAX)
                };
                Some(if index(&new.0.rule) < index(&active.0.rule) {
                    new
                } else {
                    active
                })
            }
            (new, active) => new.or(active),
        };
        let shutdown_beeper_window = self.config.alarm.shutdown_disable_ms.is_some()
            && self.config.effective_profile().host_shutdown == Execution::Live
            && self
                .state
                .shutdown_execution
                .as_ref()
                .is_some_and(|execution| {
                    matches!(
                        execution.stage,
                        ShutdownStage::DispatchAttempted | ShutdownStage::RequestAccepted
                    )
                });
        let restoring_startup =
            self.config.alarm.enable_on_startup && !self.state.alarm.startup_enable_complete;
        if !shutdown_beeper_window {
            let critical_enable = self.config.alarm.enabled
                && sample.flags().is_some_and(|flags| {
                    ["LB", "RB", "OVER"].iter().any(|flag| flags.contains(flag))
                })
                && (self
                    .state
                    .alarm
                    .desired
                    .is_some_and(|desired| desired != Beeper::Enable)
                    || self.state.alarm.reported.as_deref() == Some("disabled")
                    || sample
                        .raw
                        .get("ups.beeper.status")
                        .is_some_and(|status| status == "disabled"))
                && beeper
                    .as_ref()
                    .is_none_or(|(_, request)| *request != Beeper::Enable);
            let request = if restoring_startup || critical_enable {
                let rule = if restoring_startup {
                    "startup_beeper_enable"
                } else {
                    "critical_alarm_override"
                };
                Some((
                    Pick {
                        incident: rule.into(),
                        rule: rule.into(),
                        action: "beeper.enable".into(),
                        severity: Severity::Critical,
                    },
                    Beeper::Enable,
                ))
            } else {
                beeper
            };
            self.alarm(request, &sample, clock, &mut decision);
            if restoring_startup
                && (self.state.alarm.verified
                    || (self.state.alarm.pending.is_none()
                        && (self.state.alarm.attempts >= self.config.alarm.attempts
                            || (self.state.alarm.acknowledged
                                && self.state.alarm.reported.is_none()))))
            {
                self.state.alarm.startup_enable_complete = true;
            }
        }
        self.recovery(&sample, now, &mut decision);
        if self.state.committed {
            self.state.phase = if self
                .state
                .shutdown_execution
                .as_ref()
                .is_some_and(|item| item.stage == ShutdownStage::TerminalFailure)
            {
                Phase::ShutdownFailed
            } else {
                Phase::ShutdownCommitted
            };
        } else if let Some(prep) = &self.state.preparation {
            if self.state.phase != Phase::ShutdownDeferred {
                self.state.phase = if prep.due_ms.is_some() {
                    Phase::ShutdownPending
                } else {
                    Phase::PreShutdownPreparation
                };
            }
        } else if self.state.phase != Phase::ShutdownCancelled
            || old_phase == Phase::ShutdownCancelled
        {
            self.state.phase = self.idle_phase(&sample, battery_history);
        }
        if self.state.phase != old_phase {
            decision.audit.push(
                json!({"event":"phase","from":old_phase,"to":self.state.phase,"severity":"info"}),
            );
        }
        if self.suppressed.0 > 0 && now.saturating_sub(self.suppressed.1) >= 60_000 {
            decision.audit.push(json!({"event":"action_suppression_summary","count":self.suppressed.0,"severity":"warning"}));
            self.suppressed = (0, now);
        }
        decision
    }

    fn idle_phase(&self, sample: &Sample, battery_history: bool) -> Phase {
        let workloads = || self.state.workloads.values();
        if workloads().any(|work| work.running.is_some() && work.ownership == Ownership::Owned) {
            Phase::RecoveryActive
        } else if workloads().any(|work| work.running.is_some()) {
            Phase::MitigationActive
        } else if workloads().any(|work| work.locked_ms.is_some()) {
            Phase::RecoveryLockedOut
        } else if workloads()
            .any(|work| work.pending.is_some() && work.ownership == Ownership::Owned)
        {
            Phase::RecoveryPending
        } else if workloads().any(|work| work.ownership == Ownership::Owned) {
            Phase::MitigationActive
        } else if sample.power() != Some(Power::Online)
            || (battery_history && self.state.online_samples < 2)
            || self.rules.iter().any(|rule| {
                self.state
                    .rules
                    .get(&rule.id)
                    .is_some_and(|state| state.active)
                    && rule
                        .actions
                        .iter()
                        .any(|id| !matches!(self.config.actions[id], Action::Cancel))
            })
        {
            Phase::Abnormal
        } else {
            Phase::Normal
        }
    }

    fn commit(&mut self, pick: Pick, emergency: bool, now: u64, decision: &mut Decision) {
        if self.state.committed {
            return;
        }
        if self.config.capabilities.is_some()
            && self.config.effective_profile().host_shutdown == Execution::Disabled
        {
            decision.record("shutdown_capability_disabled", &pick, Value::Null);
            self.state.preparation = None;
            return;
        }
        self.state.committed = true;
        let deadline = if emergency {
            now
        } else {
            self.state
                .preparation
                .as_ref()
                .and_then(|prep| prep.due_ms)
                .unwrap_or(now)
        };
        self.state.preparation = None;
        decision.record("shutdown_committed",&pick,
            json!({"emergency":emergency,"mode":self.config.mode,"protective_deadline_boot_ms":deadline}));
        self.state.shutdown_execution = Some(ShutdownExecution {
            boot_id: self.state.boot_id.clone(),
            mode: self.config.shutdown_mode(),
            pick: pick.clone(),
            emergency,
            deadline_ms: deadline,
            committed_ms: now,
            stage: ShutdownStage::Committed,
            last_result: None,
            attempts: 0,
            next_ms: Some(now),
            action_id: None,
            dispatch_ms: None,
            notified: false,
            series: 1,
            series_started_ms: now,
            pending_escalation: None,
            accepted_ms: None,
            progress_unconfirmed: false,
            terminal_ms: None,
            last_failure_notice_ms: None,
            emergency_backoff_step: 0,
        });
    }

    pub fn notify_actions(
        &mut self,
        actions: &[String],
        pick: &Pick,
        now: u64,
        decision: &mut Decision,
    ) {
        for id in actions {
            let mut notice = pick.clone();
            notice.action = id.clone();
            notice.severity = Severity::Critical;
            self.emit(notice, EffectKind::Notify, now, decision);
        }
    }

    pub fn lifecycle_alert(
        &mut self,
        event: &str,
        reason: Option<&str>,
        now: u64,
        decision: &mut Decision,
    ) {
        let critical = matches!(event, "shutdown_committed" | "startup_after_commitment");
        let incident = self.state.shutdown_execution.as_ref().map_or_else(
            || self.state.boot_id.clone(),
            |item| item.pick.incident.clone(),
        );
        let rule = reason.map_or_else(
            || format!("lifecycle:{event}"),
            |reason| format!("lifecycle:{event}:{reason}"),
        );
        for action in self.config.lifecycle_notifications.actions(event) {
            self.emit_with_budget(
                Pick {
                    incident: incident.clone(),
                    rule: rule.clone(),
                    action: action.clone(),
                    severity: if critical {
                        Severity::Critical
                    } else {
                        Severity::Info
                    },
                },
                EffectKind::Notify,
                now,
                decision,
                if critical { Some(event) } else { None },
            );
        }
    }

    pub fn operational_alert(&mut self, reason: &str, now: u64, decision: &mut Decision) {
        for id in &self.config.shutdown.failure_notify {
            let pick = Pick {
                incident: self.state.boot_id.clone(),
                rule: reason.into(),
                action: id.clone(),
                severity: Severity::Critical,
            };
            let class = if reason.starts_with("host_shutdown_unavailable") {
                "authorization"
            } else {
                "capability"
            };
            self.emit_with_budget(pick, EffectKind::Notify, now, decision, Some(class));
        }
    }

    pub fn advance_shutdown(&mut self, now: u64) -> Decision {
        self.last_boot_ms = now;
        let mut decision = Decision::new();
        self.shutdown_progress(now, &mut decision);
        decision
    }

    pub fn set_receipt_time(&mut self, now: u64) {
        self.last_boot_ms = now;
    }

    pub fn request_shutdown_retry(&mut self, reason: &str, emergency: bool) {
        if reason == "broker authorization restored"
            && !self.config.shutdown.retry_on_authorization_recovery
        {
            return;
        }
        if let Some(item) = self.state.shutdown_execution.as_mut() {
            if item.stage == ShutdownStage::Simulated {
                return;
            }
            if emergency {
                if !item.emergency && item.stage != ShutdownStage::RequestAccepted {
                    item.emergency = true;
                    item.pending_escalation = Some(reason.into());
                }
            } else if item.stage == ShutdownStage::TerminalFailure || item.progress_unconfirmed {
                item.pending_escalation = Some(reason.into());
            }
        }
    }

    fn shutdown_progress(&mut self, now: u64, decision: &mut Decision) {
        let Some(item) = self.state.shutdown_execution.as_mut() else {
            return;
        };
        if matches!(
            item.stage,
            ShutdownStage::RequestRejected | ShutdownStage::OutcomeUncertain
        ) {
            item.stage = if item.attempts
                < if item.emergency {
                    self.config.shutdown.emergency_attempts
                } else {
                    self.config.shutdown.attempts
                } {
                ShutdownStage::RetryPending
            } else {
                item.terminal_ms = Some(now);
                ShutdownStage::TerminalFailure
            };
        }
        if item.stage == ShutdownStage::RequestAccepted
            && !item.progress_unconfirmed
            && elapsed(
                now,
                item.accepted_ms,
                self.config.shutdown.accepted_watch_secs,
            )
        {
            item.progress_unconfirmed = true;
            let pick = item.pick.clone();
            let series = item.series;
            decision.record(
                "shutdown_progress_unconfirmed",
                &pick,
                json!("host still running after accepted request"),
            );
            for action in &self.config.shutdown.failure_notify {
                let mut notice = pick.clone();
                notice.rule = format!(
                    "shutdown_progress_unconfirmed:{}:series-{series}",
                    pick.rule
                );
                notice.action = action.clone();
                notice.severity = Severity::Critical;
                self.emit_with_budget(
                    notice,
                    EffectKind::Notify,
                    now,
                    decision,
                    Some("unconfirmed"),
                );
            }
            return;
        }
        if (item.stage == ShutdownStage::TerminalFailure || item.progress_unconfirmed)
            && item.pending_escalation.as_ref().is_some_and(|reason| {
                let delay = if reason == "new emergency" {
                    self.config.shutdown.escalation_backoff_secs
                } else if item.emergency {
                    self.config.shutdown.emergency_retry_secs
                } else {
                    self.config.shutdown.retry_secs
                };
                elapsed(now, Some(item.series_started_ms), delay)
            })
        {
            if item.pending_escalation.as_deref() == Some("persistent fresh low battery") {
                item.emergency_backoff_step = item.emergency_backoff_step.saturating_add(1);
            }
            item.terminal_ms = None;
            item.series = item.series.saturating_add(1);
            item.series_started_ms = now;
            item.attempts = 0;
            item.stage = ShutdownStage::RetryPending;
            item.next_ms = Some(now);
            item.notified = false;
            item.progress_unconfirmed = false;
            decision.record(
                "shutdown_escalation",
                &item.pick,
                json!({"series":item.series,"reason":item.pending_escalation.take()}),
            );
        }
        if item.stage == ShutdownStage::TerminalFailure && !item.notified {
            item.next_ms = None;
            item.notified = true;
            let pick = item.pick.clone();
            let series = item.series;
            let page = item
                .last_failure_notice_ms
                .is_none_or(|last| now.saturating_sub(last) >= 300_000);
            if page {
                item.last_failure_notice_ms = Some(now);
            }
            decision.record(
                "shutdown_terminal_failure",
                &pick,
                json!({"attempts":item.attempts,"last_result":item.last_result}),
            );
            for action in self.config.shutdown.failure_notify.iter().filter(|_| page) {
                let mut notice = pick.clone();
                notice.rule = format!("shutdown_terminal_failure:{}:series-{series}", pick.rule);
                notice.action = action.clone();
                notice.severity = Severity::Critical;
                self.emit_with_budget(notice, EffectKind::Notify, now, decision, Some("shutdown"));
            }
            return;
        }
        if !matches!(
            item.stage,
            ShutdownStage::Committed | ShutdownStage::RetryPending
        ) || item.next_ms.is_none_or(|when| now < when)
        {
            return;
        }
        item.attempts += 1;
        item.next_ms = None;
        item.stage = if self.config.shutdown_mode() == crate::config::Mode::DryRun {
            ShutdownStage::Simulated
        } else {
            ShutdownStage::DispatchAttempted
        };
        let (pick, emergency) = (item.pick.clone(), item.emergency);
        let id = self.emit(pick, EffectKind::Shutdown { emergency }, now, decision);
        self.state.shutdown_execution.as_mut().unwrap().action_id = Some(id);
    }

    pub fn shutdown_dispatched(&mut self, id: &str, now: u64) {
        if let Some(item) = self
            .state
            .shutdown_execution
            .as_mut()
            .filter(|item| item.action_id.as_deref() == Some(id))
        {
            item.dispatch_ms = Some(now);
        }
    }

    fn prepare(
        &mut self,
        pick: Pick,
        hooks: &[String],
        delay: Option<u64>,
        now: u64,
        decision: &mut Decision,
    ) {
        if self.state.preparation.is_some() {
            return;
        }
        let base = after(now, self.config.shutdown.preparation_secs);
        let max = after(now, self.config.shutdown.max_deferral_secs);
        let mut jobs = vec![];
        let mut critical = BTreeSet::new();
        for hook in hooks {
            let settings = &self.config.hooks[hook];
            let job = self.state.id(now);
            let workload = self
                .state
                .workloads
                .entry(settings.workload.clone())
                .or_default();
            if workload.running.is_some() || workload.ownership == Ownership::Owned {
                continue;
            }
            workload.running = Some(job.clone());
            if settings.critical {
                critical.insert(job.clone());
            }
            jobs.push((hook.clone(), job));
        }
        self.state.preparation = Some(Preparation {
            start_ms: now,
            due_ms: delay.map(|delay| after(now, delay)),
            priority_until_ms: base,
            maximum_ms: max,
            critical_pending: critical,
            trigger: Some(pick.clone()),
        });
        decision.record(
            "preparation_started",
            &pick,
            json!({"deadline_ms":delay.map(|delay| after(now,delay)),"hook_deadline_ms":max}),
        );
        if !jobs.is_empty() {
            let deadline_ms = if self.config.shutdown.hook_priority {
                max
            } else {
                base
            };
            self.emit(
                pick,
                EffectKind::Preparation {
                    hooks: jobs,
                    deadline_ms,
                },
                now,
                decision,
            );
        }
    }

    fn mitigate(&mut self, pick: Pick, hook: &str, now: u64, decision: &mut Decision) {
        let id = self.state.id(now);
        let workload = self
            .state
            .workloads
            .entry(self.config.hooks[hook].workload.clone())
            .or_default();
        if (workload.running.is_some() && workload.ownership != Ownership::Owned)
            || (workload.running.is_none() && workload.ownership == Ownership::Owned)
        {
            return;
        }
        // If recovery is running, the executor cancels it before starting new protection.
        workload.running = Some(id.clone());
        workload.ownership = Ownership::Uncertain;
        workload.stable_since_ms = None;
        decision.effects.push(Effect {
            id,
            pick,
            kind: EffectKind::Hook {
                hook: hook.into(),
                recovery: false,
            },
        });
    }

    fn emit(&mut self, pick: Pick, kind: EffectKind, now: u64, decision: &mut Decision) -> String {
        self.emit_with_budget(pick, kind, now, decision, None)
    }

    fn emit_with_budget(
        &mut self,
        pick: Pick,
        kind: EffectKind,
        now: u64,
        decision: &mut Decision,
        reserved: Option<&str>,
    ) -> String {
        if matches!(kind, EffectKind::Notify | EffectKind::Exec) {
            let critical =
                matches!(kind, EffectKind::Notify) && pick.severity == Severity::Critical;
            let lane = if critical {
                "critical"
            } else if matches!(kind, EffectKind::Exec) {
                "exec"
            } else {
                "notify"
            };
            let budget = &self.config.action_budget;
            let key = if critical {
                format!("{lane}:{}:{}", pick.action, pick.rule)
            } else {
                format!("{lane}:{}", pick.action)
            };
            let cutoff = budget.window_secs * 1000;
            self.state.action_runs.retain(|_, stamps| {
                stamps.retain(|stamp| now.saturating_sub(*stamp) < cutoff);
                !stamps.is_empty()
            });
            let stamps = self.state.action_runs.entry(key).or_default();
            let total = if let Some(class) = reserved {
                let channel = self.config.notification_channel(&pick.action).name();
                self.state
                    .reserved_alert_runs
                    .entry(format!("{class}:{channel}"))
                    .or_default()
            } else if critical {
                &mut self.state.critical_runs
            } else {
                &mut self.state.ordinary_runs
            };
            let cutoff = budget.window_secs * 1000;
            stamps.retain(|stamp| now.saturating_sub(*stamp) < cutoff);
            total.retain(|stamp| now.saturating_sub(*stamp) < cutoff);
            if stamps.len() >= budget.max_runs
                || total.len() >= budget.global_max_runs
                || stamps
                    .last()
                    .is_some_and(|stamp| now.saturating_sub(*stamp) < budget.cooldown_secs * 1000)
                || (matches!(kind, EffectKind::Exec) && self.state.uncertain_start)
            {
                self.suppressed.0 = self.suppressed.0.saturating_add(1);
                if critical {
                    decision.record("critical_notification_rate_limited", &pick, Value::Null);
                }
                return String::new();
            }
            stamps.push(now);
            total.push(now);
        }
        let id = self.state.id(now);
        decision.effects.push(Effect {
            id: id.clone(),
            pick,
            kind,
        });
        id
    }

    pub fn recovery_job_valid(&self, effect: &Effect, sample: &Sample, now: u64) -> bool {
        let EffectKind::Hook {
            hook,
            recovery: true,
        } = &effect.kind
        else {
            return false;
        };
        let name = &self.config.hooks[hook].workload;
        if self.state.uncertain_start
            || self.state.committed
            || self.state.preparation.is_some()
            || self.state.online_samples < 2
            || sample.power() != Some(Power::Online)
            || !self.state.workloads.get(name).is_some_and(|work| {
                work.running.as_ref() == Some(&effect.id)
                    && work.ownership == Ownership::Owned
                    && work.locked_ms.is_none()
            })
        {
            return false;
        }
        let Some(rule) = self.rules.iter().find(|rule| rule.id == effect.pick.rule) else {
            return false;
        };
        let mut eval = self.evaluate(sample, now);
        let eligible = if rule.recovery_actions.contains(&effect.pick.action) {
            rule.recover_when
                .as_ref()
                .map_or_else(|| rule.when.as_str(), String::as_str)
        } else {
            &rule.when
        };
        let expect =
            !(rule.recovery_actions.contains(&effect.pick.action) && rule.recover_when.is_none());
        if eval.condition(eligible) != Some(expect) {
            return false;
        }
        !self.rules.iter().any(|rule| rule.actions.iter().any(|action|
            matches!(&self.config.actions[action],Action::Mitigate {hook} if self.config.hooks[hook].workload==*name))
            && eval.condition(&rule.when)!=Some(false))
    }

    fn recovery(&mut self, sample: &Sample, now: u64, decision: &mut Decision) {
        let allowed = sample.power() == Some(Power::Online)
            && self.state.online_samples >= 2
            && self.state.preparation.is_none()
            && !self.state.committed
            && !self.state.uncertain_start;
        let (readiness, mitigation_blockers) = {
            let mut eval = self.evaluate(sample, now);
            let mut readiness = BTreeMap::new();
            let mut mitigation_blockers = BTreeSet::new();
            for rule in self.rules.iter().copied() {
                let active = eval.condition(&rule.when);
                let recovered = if let Some(id) = &rule.recover_when {
                    eval.condition(id)
                } else {
                    active.map(|value| !value)
                };
                if active != Some(false) {
                    for action in &rule.actions {
                        if let Action::Mitigate { hook } = &self.config.actions[action] {
                            mitigation_blockers.insert(self.config.hooks[hook].workload.clone());
                        }
                    }
                }
                readiness.insert(
                    rule.id.clone(),
                    (active == Some(true), recovered == Some(true), rule),
                );
            }
            (readiness, mitigation_blockers)
        };
        let names: Vec<_> = self.state.workloads.keys().cloned().collect();
        for name in names {
            let settings = self.config.recovery_for(&name);
            let id = format!("{}-{now}-recovery-{name}", self.state.boot_id);
            let workload = self.state.workloads.get_mut(&name).unwrap();
            if settings
                .release_secs
                .is_some_and(|release| elapsed(now, workload.locked_ms, release))
            {
                workload.locked_ms = None;
                workload.attempts_ms.clear();
                decision.audit.push(json!({"event":"recovery_lockout_released","workload":name,"severity":"warning"}));
            }
            let stable = allowed
                && workload.running.is_none()
                && workload.ownership == Ownership::Unowned
                && !mitigation_blockers.contains(&name);
            if stable {
                workload.stable_since_ms.get_or_insert(now);
                if elapsed(now, workload.stable_since_ms, settings.reset_secs)
                    && workload.locked_ms.is_none()
                {
                    workload.attempts_ms.clear();
                }
            } else {
                workload.stable_since_ms = None;
            }
            workload
                .attempts_ms
                .retain(|stamp| !elapsed(now, Some(*stamp), settings.window_secs));
            let Some(request) = &mut workload.pending else {
                continue;
            };
            let eligibility = readiness.get(&request.pick.rule);
            let eligible = allowed
                && !mitigation_blockers.contains(&name)
                && eligibility.is_some_and(|(active, recovered, rule)| {
                    if rule.recovery_actions.contains(&request.pick.action) {
                        *recovered
                    } else {
                        *active
                    }
                });
            let seconds = eligibility.map_or(settings.stability_secs, |(_, _, rule)| {
                settings.stability_secs.max(rule.recovery_secs)
            });
            if !request.gate.update(Some(eligible), now, seconds, 1)
                || workload.running.is_some()
                || workload.locked_ms.is_some()
                || workload.ownership != Ownership::Owned
                || workload.observing_until_ms.is_some_and(|until| until > now)
            {
                continue;
            }
            if workload.attempts_ms.len() >= settings.attempts {
                if settings.lockout {
                    workload.locked_ms = Some(now);
                    let pick = request.pick.clone();
                    decision.record(
                        "recovery_locked_out",
                        &pick,
                        json!({"workload":name,"attempts":workload.attempts_ms.len()}),
                    );
                    for action in &settings.notify {
                        let mut notice = pick.clone();
                        notice.action.clone_from(action);
                        notice.severity = Severity::Warning;
                        self.emit(notice, EffectKind::Notify, now, decision);
                    }
                }
                continue;
            }
            if workload
                .attempts_ms
                .last()
                .is_some_and(|stamp| !elapsed(now, Some(*stamp), settings.interval_secs))
            {
                continue;
            }
            let pick = request.pick.clone();
            if let Some(Action::Recover { hook }) = self.config.actions.get(&pick.action) {
                if self.config.hooks[hook].workload != name {
                    continue;
                }
                workload.attempts_ms.push(now);
                workload.attempt_total = workload.attempt_total.saturating_add(1);
                workload.observing_until_ms = Some(after(now, settings.observe_secs));
                workload.running = Some(id.clone());
                decision.effects.push(Effect {
                    id,
                    pick,
                    kind: EffectKind::Hook {
                        hook: hook.clone(),
                        recovery: true,
                    },
                });
            }
        }
    }

    fn alarm(
        &mut self,
        beeper: Option<(Pick, Beeper)>,
        sample: &Sample,
        clock: Clock,
        decision: &mut Decision,
    ) {
        if !self.config.alarm.enabled {
            return;
        }
        let now = clock.boot_ms;
        let alarm = &mut self.state.alarm;
        let previous_reported = alarm.reported.clone();
        let previously_verified = alarm.verified;
        if sample.flags().is_some() {
            alarm.reported = sample.raw.get("ups.beeper.status").cloned();
        } else {
            alarm.verified_before_disconnect |= previously_verified;
            alarm.reported = None;
        }
        if alarm.original.is_none() {
            alarm.original = match alarm.reported.as_deref() {
                Some("enabled") => Some(Beeper::Enable),
                Some("disabled") => Some(Beeper::Disable),
                _ => None,
            };
        }
        if let Some((pick, requested)) = beeper {
            if requested == Beeper::Release {
                alarm.desired = None;
                alarm.requested = None;
                alarm.acknowledged = false;
                alarm.verified = false;
                alarm.verified_before_disconnect = false;
                alarm.attempts = 0;
                alarm.incident = None;
                decision.record(
                    "beeper_released",
                    &pick,
                    json!({"reported": alarm.reported}),
                );
                return;
            }
            let desired = if requested == Beeper::Restore {
                alarm.original
            } else {
                Some(requested)
            };
            if desired == Some(Beeper::Disable) && !self.config.alarm.allow_disable {
                decision.record(
                    "beeper_restore_blocked",
                    &pick,
                    json!("disable is disallowed"),
                );
                return;
            }
            if desired.is_none() {
                decision.record(
                    "beeper_restore_unverifiable",
                    &pick,
                    json!("original state unavailable"),
                );
                return;
            }
            if alarm.desired != desired || alarm.incident.as_ref() != Some(&pick.incident) {
                alarm.desired = desired;
                alarm.requested = None;
                alarm.verified_before_disconnect = false;
                alarm.acknowledged = false;
                alarm.attempts = 0;
                alarm.next_ms = now;
                alarm.incident = Some(pick.incident);
            }
        }
        let Some(desired) = alarm.desired else {
            return;
        };
        alarm.verified =
            alarm.reported.as_deref().is_some() && alarm.reported.as_deref() == desired.reported();
        if alarm.verified_before_disconnect && alarm.reported.is_some() && sample.flags().is_some()
        {
            alarm.verified_before_disconnect = false;
            if !alarm.verified {
                alarm.acknowledged = false;
            }
        }
        if alarm.verified != previously_verified || alarm.reported != previous_reported {
            decision.audit.push(
                json!({"event":"beeper_report","severity":"info","incident":alarm.incident,
                "detail":{"reported":alarm.reported,"verified":alarm.verified,"desired":desired}}),
            );
        }
        if alarm.verified {
            if alarm.attempts > 0 || alarm.next_ms == 0 {
                alarm.attempts = 0;
                alarm.next_ms = after(now, self.config.alarm.reconcile_secs);
            }
            return;
        }
        if sample.flags().is_none()
            || alarm.pending.is_some()
            || now < alarm.next_ms
            || alarm.attempts >= self.config.alarm.attempts
            || (alarm.acknowledged && (alarm.reported.is_none() || desired == Beeper::Mute))
        {
            return;
        }
        let critical = sample
            .flags()
            .is_some_and(|flags| ["LB", "RB", "OVER"].iter().any(|flag| flags.contains(flag)));
        if critical && desired != Beeper::Enable {
            return;
        }
        alarm.requested = Some(desired);
        alarm.acknowledged = false;
        alarm.attempts += 1;
        alarm.next_ms = after(
            now,
            self.config
                .alarm
                .backoff_secs
                .saturating_mul(u64::from(alarm.attempts)),
        );
        let pick = Pick {
            incident: alarm.incident.clone().unwrap_or_default(),
            rule: "beeper_reconciliation".into(),
            action: desired.command().unwrap_or_default().into(),
            severity: Severity::Warning,
        };
        let id = self.emit(pick, EffectKind::Beeper(desired), now, decision);
        self.state.alarm.pending = Some(id);
    }

    pub fn receipt(&mut self, receipt: Receipt) -> Value {
        if let Some(item) = self.state.shutdown_execution.as_mut().filter(|item| {
            item.stage == ShutdownStage::DispatchAttempted
                && item.action_id.as_deref() == Some(&receipt.id)
        }) {
            let result = match receipt.outcome {
                Outcome::Changed | Outcome::Noop => ShutdownStage::RequestAccepted,
                Outcome::Failed => ShutdownStage::RequestRejected,
                Outcome::Uncertain => ShutdownStage::OutcomeUncertain,
                Outcome::Simulated => ShutdownStage::Simulated,
            };
            item.stage = result;
            item.last_result = Some(result);
            if result == ShutdownStage::RequestAccepted {
                item.accepted_ms = Some(self.last_boot_ms);
            }
            if matches!(
                result,
                ShutdownStage::RequestRejected | ShutdownStage::OutcomeUncertain
            ) {
                item.next_ms = Some(after(
                    self.last_boot_ms,
                    if item.emergency {
                        self.config.shutdown.emergency_retry_secs
                    } else {
                        self.config.shutdown.retry_secs
                    },
                ));
            }
        }
        if receipt.alarm && self.state.alarm.pending.as_ref() == Some(&receipt.id) {
            self.state.alarm.pending = None;
            self.state.alarm.acknowledged =
                matches!(receipt.outcome, Outcome::Noop | Outcome::Changed);
            if receipt.outcome == Outcome::Simulated {
                self.state.alarm.attempts = self.config.alarm.attempts;
            }
        }
        if let Some(prep) = &mut self.state.preparation {
            prep.critical_pending.remove(&receipt.id);
        }
        if let Some(workload) = receipt
            .workload
            .as_ref()
            .and_then(|name| self.state.workloads.get_mut(name))
        {
            if workload.running.as_ref() == Some(&receipt.id) {
                workload.running = None;
                match (receipt.recovery, receipt.outcome) {
                    (false, Outcome::Changed) => workload.ownership = Ownership::Owned,
                    (false, Outcome::Uncertain) | (true, Outcome::Uncertain) => {
                        workload.ownership = Ownership::Uncertain
                    }
                    (false, Outcome::Noop | Outcome::Failed | Outcome::Simulated) => {
                        workload.ownership = Ownership::Unowned
                    }
                    (true, Outcome::Noop | Outcome::Changed | Outcome::Simulated) => {
                        workload.ownership = Ownership::Unowned;
                        workload.pending = None;
                    }
                    (true, Outcome::Failed) => {}
                }
            }
        }
        json!({"event":"action_result","incident":receipt.pick.incident,"rule":receipt.pick.rule,
            "action":receipt.pick.action,"action_id":receipt.id,"outcome":format!("{:?}",receipt.outcome).to_lowercase(),
            "detail":receipt.detail,"severity":if matches!(receipt.outcome, Outcome::Failed | Outcome::Uncertain) {
                Severity::Warning
            } else { receipt.pick.severity }})
    }
}
