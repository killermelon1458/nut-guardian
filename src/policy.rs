use crate::config::{Action, Condition, Config, Rule, Severity};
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
    RecoveryPending,
    RecoveryActive,
    RecoveryLockedOut,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Gate {
    since: Option<u64>,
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
    #[serde(skip)]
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
        }
    }

    pub fn restore(&mut self, boot_id: String, now: u64) {
        let new_boot = self.boot_id != boot_id;
        // A restart invalidates sample streaks. Boot-clock outage deadlines survive service restarts.
        self.online_samples = 0;
        for rule in self.rules.values_mut() {
            if new_boot {
                rule.last_run = rule.last_run.map(|_| now);
            }
            rule.activation = Gate::default();
            rule.recovery = Gate::default();
        }
        if let Some(prep) = &mut self.preparation {
            prep.critical_pending.clear(); // interrupted effects are uncertain
            if new_boot {
                prep.start_ms = now;
                prep.due_ms = Some(now);
                prep.priority_until_ms = now;
                prep.maximum_ms = now;
            }
        }
        if new_boot {
            self.boot_id = boot_id;
            self.committed = false;
            self.loss_ms = self.loss_ms.map(|_| now);
            if self.outage_ms.is_some() {
                self.outage_ms = Some(now);
                self.preparation.get_or_insert(Preparation {
                    start_ms: now,
                    due_ms: Some(now),
                    priority_until_ms: now,
                    maximum_ms: now,
                    critical_pending: BTreeSet::new(),
                    trigger: None,
                });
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

#[derive(Debug)]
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

#[derive(Debug)]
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
        Self {
            config,
            state,
            rules,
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
        let mut decision = Decision::new();
        let old_phase = self.state.phase;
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
            if state
                .activation
                .update(active, now, rule.duration_secs, rule.samples)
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
        let confirmed_online = self.state.online_samples >= 2;
        if confirmed_online
            && self.state.committed
            && self.config.mode == crate::config::Mode::DryRun
            && emergency.is_none()
            && shutdown.is_none()
        {
            self.state.committed = false;
            decision
                .audit
                .push(json!({"event":"dry_run_incident_closed","severity":"info"}));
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
        if confirmed_online && self.state.preparation.is_none() && !self.state.committed {
            self.state.outage_ms = None;
        }
        let mut beeper = None;
        for pick in picks {
            match &self.config.actions[&pick.action] {
                Action::Log { message } => decision.record("message", &pick, json!(message)),
                Action::Notify { .. } => {
                    self.emit(pick, EffectKind::Notify, now, &mut decision);
                }
                Action::Exec { .. } => {
                    self.emit(pick, EffectKind::Exec, now, &mut decision);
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
        if self.config.alarm.enabled
            && sample
                .flags()
                .is_some_and(|flags| ["LB", "RB", "OVER"].iter().any(|flag| flags.contains(flag)))
            && self
                .state
                .alarm
                .desired
                .is_some_and(|desired| desired != Beeper::Enable)
            && beeper
                .as_ref()
                .is_none_or(|(_, request)| *request != Beeper::Enable)
        {
            let pick = Pick {
                incident: "critical_alarm_override".into(),
                rule: "critical_alarm_override".into(),
                action: "beeper.enable".into(),
                severity: Severity::Critical,
            };
            self.alarm(Some((pick, Beeper::Enable)), &sample, clock, &mut decision);
        } else {
            self.alarm(beeper, &sample, clock, &mut decision);
        }
        self.recovery(&sample, now, &mut decision);
        if self.state.committed {
            self.state.phase = Phase::ShutdownCommitted;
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
        self.state.committed = true;
        self.state.preparation = None;
        decision.record(
            "shutdown_committed",
            &pick,
            json!({"emergency":emergency,"mode":self.config.mode}),
        );
        self.emit(pick, EffectKind::Shutdown { emergency }, now, decision);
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
        let id = self.state.id(now);
        decision.effects.push(Effect {
            id: id.clone(),
            pick,
            kind,
        });
        id
    }

    fn recovery(&mut self, sample: &Sample, now: u64, decision: &mut Decision) {
        let allowed = sample.power() == Some(Power::Online)
            && self.state.online_samples >= 2
            && self.state.preparation.is_none()
            && !self.state.committed;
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
