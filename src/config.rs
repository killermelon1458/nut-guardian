use crate::nut::{token, Beeper, Power};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    DryRun,
    HostShutdown,
    NutManaged,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    Trusted,
    #[default]
    Advisory,
    Ignored,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compare {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Compare {
    pub fn test(self, actual: f64, cutoff: f64) -> bool {
        match self {
            Self::Lt => actual < cutoff,
            Self::Le => actual <= cutoff,
            Self::Gt => actual > cutoff,
            Self::Ge => actual >= cutoff,
            Self::Eq => actual == cutoff,
            Self::Ne => actual != cutoff,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Condition {
    All {
        of: Vec<String>,
    },
    Any {
        of: Vec<String>,
    },
    Not {
        of: String,
    },
    Numeric {
        metric: String,
        op: Compare,
        value: f64,
    },
    Flag {
        flag: String,
        #[serde(default = "yes")]
        present: bool,
    },
    Power {
        is: Power,
    },
    PreviousPower {
        is: Power,
    },
    Communication {
        healthy: bool,
    },
    ShutdownClear,
    OutageElapsed {
        seconds: u64,
    },
    CommunicationElapsed {
        seconds: u64,
    },
}

fn yes() -> bool {
    true
}
fn one() -> u32 {
    1
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub when: String,
    pub recover_when: Option<String>,
    #[serde(default)]
    pub duration_secs: u64,
    #[serde(default = "one")]
    pub samples: u32,
    #[serde(default)]
    pub recovery_secs: u64,
    #[serde(default = "one")]
    pub recovery_samples: u32,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub latch: bool,
    #[serde(default)]
    pub cooldown_secs: u64,
    #[serde(default = "one")]
    pub max_runs: u32,
    #[serde(default)]
    pub severity: Severity,
    pub actions: Vec<String>,
    #[serde(default)]
    pub recovery_actions: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Debug,
    #[default]
    Info,
    Warning,
    Critical,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Log {
        message: String,
    },
    Notify {
        command: Command,
        #[serde(default)]
        template: String,
        #[serde(default)]
        retries: u8,
    },
    Exec {
        command: Command,
    },
    Mitigate {
        hook: String,
    },
    Recover {
        hook: String,
    },
    Prepare {
        #[serde(default)]
        hooks: Vec<String>,
        #[serde(default)]
        shutdown_after_secs: Option<u64>,
    },
    Shutdown,
    Emergency,
    Cancel,
    Beeper {
        request: Beeper,
    },
}

impl Action {
    pub fn protective(&self) -> bool {
        matches!(
            self,
            Self::Exec { .. }
                | Self::Mitigate { .. }
                | Self::Recover { .. }
                | Self::Prepare { .. }
                | Self::Shutdown
                | Self::Emergency
                | Self::Cancel
                | Self::Beeper { .. }
        )
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub command: Command,
    pub workload: String,
    #[serde(default)]
    pub critical: bool,
    #[serde(default)]
    pub order: i32,
    #[serde(default)]
    pub parallel_group: Option<String>,
    #[serde(default)]
    pub failure: HookFailure,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookFailure {
    #[default]
    Continue,
    StopGroup,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub argv: Vec<String>,
    #[serde(default = "command_timeout")]
    pub timeout_ms: u64,
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
}

fn command_timeout() -> u64 {
    5000
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recovery {
    pub stability_secs: u64,
    pub interval_secs: u64,
    pub attempts: usize,
    pub window_secs: u64,
    pub observe_secs: u64,
    pub reset_secs: u64,
    pub lockout: bool,
    pub release_secs: Option<u64>,
    pub notify: Vec<String>,
}
impl Default for Recovery {
    fn default() -> Self {
        Self {
            stability_secs: 120,
            interval_secs: 300,
            attempts: 3,
            window_secs: 3600,
            observe_secs: 120,
            reset_secs: 3600,
            lockout: true,
            release_secs: None,
            notify: vec![],
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shutdown {
    pub hook_priority: bool,
    pub preparation_secs: u64,
    pub max_deferral_secs: u64,
    pub arm: bool,
    pub attempts: u8,
    pub retry_secs: u64,
    pub request_timeout_ms: u64,
    pub probe_timeout_ms: u64,
    pub unknown_power_shutdown_secs: Option<u64>,
    pub failure_notify: Vec<String>,
    pub escalation_series: u8,
    pub escalation_backoff_secs: u64,
    pub accepted_watch_secs: u64,
    #[serde(alias = "persistent_emergency_retry_secs")]
    pub ordinary_terminal_retry_secs: u64,
    pub emergency_retry_secs: u64,
    pub emergency_attempts: u8,
    pub emergency_cooldown_secs: u64,
    pub emergency_max_backoff_secs: u64,
    pub retry_on_authorization_recovery: bool,
}
impl Default for Shutdown {
    fn default() -> Self {
        Self {
            hook_priority: false,
            preparation_secs: 5,
            max_deferral_secs: 10,
            arm: false,
            attempts: 5,
            retry_secs: 3,
            request_timeout_ms: 3000,
            probe_timeout_ms: 10_000,
            unknown_power_shutdown_secs: None,
            failure_notify: vec![],
            escalation_series: 3,
            escalation_backoff_secs: 30,
            accepted_watch_secs: 600,
            ordinary_terminal_retry_secs: 300,
            emergency_retry_secs: 2,
            emergency_attempts: 5,
            emergency_cooldown_secs: 10,
            emergency_max_backoff_secs: 30,
            retry_on_authorization_recovery: true,
        }
    }
}

/// When a failed protection check becomes a notification.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProtectionAlerts {
    pub confirm_secs: u64,
    pub restore_secs: u64,
    pub min_interval_secs: u64,
    pub reminder_secs: u64,
    pub recurring_failures: usize,
    pub recurring_window_secs: u64,
}
impl Default for ProtectionAlerts {
    fn default() -> Self {
        Self {
            confirm_secs: 60,
            restore_secs: 300,
            min_interval_secs: 3600,
            reminder_secs: 21_600,
            recurring_failures: 5,
            recurring_window_secs: 3600,
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Alarm {
    pub enabled: bool,
    pub credentials: Option<PathBuf>,
    pub allow_disable: bool,
    pub shutdown_disable_ms: Option<u64>,
    pub enable_on_startup: bool,
    pub attempts: u8,
    pub backoff_secs: u64,
    pub reconcile_secs: u64,
    pub notify: Vec<String>,
}
impl Default for Alarm {
    fn default() -> Self {
        Self {
            enabled: false,
            credentials: None,
            allow_disable: false,
            shutdown_disable_ms: None,
            enable_on_startup: false,
            attempts: 2,
            backoff_secs: 10,
            reconcile_secs: 30,
            notify: vec![],
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sampling {
    #[default]
    Interval,
    Change,
    Abnormal,
    EventOnly,
    Disabled,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Retention {
    #[default]
    External,
    Internal,
    None,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    pub telemetry: bool,
    pub events: bool,
    pub text: bool,
    pub journal: bool,
    pub severity: Severity,
    pub sampling: Sampling,
    pub change_thresholds: BTreeMap<String, f64>,
    pub normal_secs: u64,
    pub abnormal_secs: u64,
    pub rotate_bytes: u64,
    pub rotate_secs: u64,
    pub calendar_secs: u64,
    pub external_rotation: bool,
    pub retention: Retention,
    pub max_age_secs: u64,
    pub max_files: usize,
    pub max_bytes: u64,
    pub buffer_bytes: usize,
    pub flush_secs: u64,
}
impl Default for Logging {
    fn default() -> Self {
        Self {
            telemetry: false,
            events: false,
            text: false,
            journal: true,
            severity: Severity::Info,
            sampling: Sampling::Interval,
            change_thresholds: BTreeMap::new(),
            normal_secs: 60,
            abnormal_secs: 5,
            rotate_bytes: 2_000_000,
            rotate_secs: 86400,
            calendar_secs: 0,
            external_rotation: false,
            retention: Retention::External,
            max_age_secs: 0,
            max_files: 0,
            max_bytes: 0,
            buffer_bytes: 8192,
            flush_secs: 15,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Execution {
    #[default]
    Disabled,
    Simulated,
    Live,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Capabilities {
    pub telemetry: bool,
    pub logging: bool,
    pub pushover: Execution,
    pub email: Execution,
    pub notifications: Execution,
    pub exec: Execution,
    pub mitigation: Execution,
    pub recovery: Execution,
    pub preparation: Execution,
    pub beeper: Execution,
    pub host_shutdown: Execution,
    pub ups_output: Execution,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            telemetry: true,
            logging: true,
            pushover: Execution::Disabled,
            email: Execution::Disabled,
            notifications: Execution::Disabled,
            exec: Execution::Disabled,
            mitigation: Execution::Disabled,
            recovery: Execution::Disabled,
            preparation: Execution::Disabled,
            beeper: Execution::Disabled,
            host_shutdown: Execution::Simulated,
            ups_output: Execution::Disabled,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActionBudget {
    pub cooldown_secs: u64,
    pub window_secs: u64,
    pub max_runs: usize,
    pub global_max_runs: usize,
}

impl Default for ActionBudget {
    fn default() -> Self {
        Self {
            cooldown_secs: 60,
            window_secs: 3600,
            max_runs: 12,
            global_max_runs: 60,
        }
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LifecycleNotifications {
    pub startup: Vec<String>,
    pub previous_commitment: Vec<String>,
    pub preparation: Vec<String>,
    pub commitment: Vec<String>,
    pub utility_restored: Vec<String>,
    pub protection_restored: Vec<String>,
}

impl LifecycleNotifications {
    pub fn actions(&self, event: &str) -> &[String] {
        match event {
            "guardian_startup" => &self.startup,
            "startup_after_commitment" => &self.previous_commitment,
            "preparation_started" => &self.preparation,
            "shutdown_committed" => &self.commitment,
            "utility_restored" => &self.utility_restored,
            "protection_restored" => &self.protection_restored,
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HostRecovery {
    #[default]
    Manual,
    UpsManaged,
    External,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub server: SocketAddr,
    pub ups: String,
    pub host: String,
    pub poll_ms: u64,
    pub timeout_ms: u64,
    #[serde(default)]
    pub retries: u8,
    #[serde(default = "default_hook_workers")]
    pub hook_workers: usize,
    #[serde(default = "default_exec_interval")]
    pub exec_min_interval_ms: u64,
    #[serde(default)]
    pub mode: Mode,
    pub capabilities: Option<Capabilities>,
    #[serde(default)]
    pub action_budget: ActionBudget,
    #[serde(default)]
    pub shutdown: Shutdown,
    #[serde(default)]
    pub protection_alerts: ProtectionAlerts,
    #[serde(default)]
    pub alarm: Alarm,
    #[serde(default)]
    pub lifecycle_notifications: LifecycleNotifications,
    #[serde(default)]
    pub host_recovery: HostRecovery,
    #[serde(default)]
    pub recovery: Recovery,
    #[serde(default)]
    pub workloads: BTreeMap<String, Recovery>,
    #[serde(default)]
    pub logging: Logging,
    #[serde(default)]
    pub trust: BTreeMap<String, Trust>,
    pub conditions: BTreeMap<String, Condition>,
    pub actions: BTreeMap<String, Action>,
    #[serde(default)]
    pub hooks: BTreeMap<String, Hook>,
    pub rules: Vec<Rule>,
}

fn default_exec_interval() -> u64 {
    250
}

fn default_hook_workers() -> usize {
    2
}

pub fn load(path: &Path) -> Result<Config, String> {
    let file = fs::read(path).map_err(|e| format!("configuration: {e}"))?;
    if file.len() > 256 * 1024 {
        return Err("configuration too large".into());
    }
    // Avoid emitting user-provided command arguments or accidental secrets in parse errors.
    let text = std::str::from_utf8(&file).map_err(|_| "configuration must be UTF-8")?;
    let config: Config = toml::from_str(text).map_err(|e| {
        let line = e.span().map(|span| {
            text.as_bytes()[..span.start]
                .iter()
                .filter(|b| **b == b'\n')
                .count()
                + 1
        });
        format!(
            "invalid TOML or configuration field near line {}",
            line.unwrap_or(1)
        )
    })?;
    config.validate()?;
    Ok(config)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotificationChannel {
    Pushover,
    Email,
    Generic,
}

impl NotificationChannel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pushover => "pushover",
            Self::Email => "email",
            Self::Generic => "notifications",
        }
    }
}

impl Config {
    pub fn effective_profile(&self) -> Capabilities {
        use Execution::{Disabled, Live, Simulated};
        if let Some(explicit) = &self.capabilities {
            return explicit.clone();
        }
        // Legacy profiles preserve ordinary dry-run notification behavior only
        // where a rule actually configured a delivery. Old live hooks require migration.
        let mut profile = Capabilities {
            host_shutdown: match self.mode {
                Mode::DryRun => Simulated,
                _ if self.shutdown.arm => Live,
                _ => Disabled,
            },
            ..Capabilities::default()
        };
        if self
            .actions
            .values()
            .any(|action| matches!(action, Action::Notify { .. }))
        {
            profile.notifications = Live;
            profile.pushover = Live;
            profile.email = Live;
        }
        let legacy = if self.mode == Mode::DryRun {
            Simulated
        } else if cfg!(test) {
            Live
        } else {
            Disabled
        };
        profile.exec = legacy;
        profile.mitigation = legacy;
        profile.recovery = legacy;
        profile.preparation = legacy;
        profile.beeper = if !self.alarm.enabled {
            Disabled
        } else {
            legacy
        };
        profile
    }

    pub fn shutdown_mode(&self) -> Mode {
        if let Some(profile) = &self.capabilities {
            if profile.host_shutdown == Execution::Simulated {
                Mode::DryRun
            } else {
                Mode::HostShutdown
            }
        } else {
            self.mode
        }
    }

    pub fn notification_channel(&self, id: &str) -> NotificationChannel {
        if let Some(Action::Notify { command, .. }) = self.actions.get(id) {
            let is_adapter = |arg: &str| {
                Path::new(arg)
                    .file_name()
                    .is_some_and(|name| name == "notify.py")
            };
            let channel = if command.argv.first().is_some_and(|arg| is_adapter(arg)) {
                command.argv.get(1)
            } else if command.argv.first().is_some_and(|arg| {
                Path::new(arg)
                    .file_name()
                    .is_some_and(|name| name == "python3")
            }) && command.argv.get(1).is_some_and(|arg| is_adapter(arg))
            {
                command.argv.get(2)
            } else {
                None
            };
            match channel.map(String::as_str) {
                Some("pushover") => return NotificationChannel::Pushover,
                Some("email") => return NotificationChannel::Email,
                _ => {}
            }
        }
        NotificationChannel::Generic
    }

    pub fn notification_mode(&self, id: &str) -> Execution {
        let profile = self.effective_profile();
        match self.notification_channel(id) {
            NotificationChannel::Pushover => profile.pushover,
            NotificationChannel::Email => profile.email,
            NotificationChannel::Generic => profile.notifications,
        }
    }

    pub fn recovery_for(&self, workload: &str) -> &Recovery {
        self.workloads.get(workload).unwrap_or(&self.recovery)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !token(&self.ups)
            || !token(&self.host)
            || !(100..=60000).contains(&self.poll_ms)
            || !(50..=5000).contains(&self.timeout_ms)
            || self.retries > 2
            || self.timeout_ms * (1 + u64::from(self.retries)) > 5000
        {
            return Err("invalid NUT settings or acquisition exceeds 5s budget".into());
        }
        if !(1..=3600).contains(&self.action_budget.cooldown_secs)
            || !(60..=86400).contains(&self.action_budget.window_secs)
            || !(1..=60).contains(&self.action_budget.max_runs)
            || !(1..=240).contains(&self.action_budget.global_max_runs)
        {
            return Err("invalid bounded action budget".into());
        }
        if let Some(capabilities) = &self.capabilities {
            use Execution::Live;
            if capabilities.ups_output == Live {
                return Err("UPS output control has no authorized implementation".into());
            }
            if capabilities.host_shutdown == Live && !capabilities.telemetry {
                return Err("automatic host shutdown requires telemetry".into());
            }
            if capabilities.host_shutdown == Live && !self.shutdown.arm {
                return Err("live host shutdown requires explicit shutdown.arm".into());
            }
            if capabilities.host_shutdown == Live
                && [
                    capabilities.exec,
                    capabilities.mitigation,
                    capabilities.recovery,
                    capabilities.preparation,
                ]
                .contains(&Live)
            {
                return Err("live host shutdown cannot share the Guardian identity with live generic commands or hooks".into());
            }
            if capabilities.beeper == Live
                && (!self.alarm.enabled
                    || !self.server.ip().is_loopback()
                    || !self
                        .alarm
                        .credentials
                        .as_ref()
                        .is_some_and(|path| path.is_absolute()))
            {
                return Err(
                    "live beeper requires enabled alarm policy and private credentials on loopback"
                        .into(),
                );
            }
        }
        if self.host_recovery == HostRecovery::UpsManaged
            && self.effective_profile().host_shutdown == Execution::Live
        {
            return Err("UPS-managed recovery is not available for an armed host profile".into());
        }
        if self.mode == Mode::NutManaged && self.shutdown.arm {
            return Err("NUT-managed output control has no authorized broker".into());
        }
        if self.mode == Mode::DryRun && self.shutdown.arm && self.capabilities.is_none() {
            return Err("shutdown.arm must be false in dry_run".into());
        }
        if !(1..=8).contains(&self.hook_workers)
            || !(100..=60000).contains(&self.exec_min_interval_ms)
            || !(1..=4).contains(&self.shutdown.escalation_series)
            || !(10..=3600).contains(&self.shutdown.escalation_backoff_secs)
            || !(30..=3600).contains(&self.shutdown.accepted_watch_secs)
            || !(60..=3600).contains(&self.shutdown.ordinary_terminal_retry_secs)
            || !(1..=10).contains(&self.shutdown.emergency_retry_secs)
            || !(1..=10).contains(&self.shutdown.emergency_attempts)
            || !(5..=60).contains(&self.shutdown.emergency_cooldown_secs)
            || !(self.shutdown.emergency_cooldown_secs..=120)
                .contains(&self.shutdown.emergency_max_backoff_secs)
            || !(1..=10).contains(&self.shutdown.attempts)
            || !(1..=60).contains(&self.shutdown.retry_secs)
            || !(100..=5000).contains(&self.shutdown.request_timeout_ms)
            || !(self.shutdown.request_timeout_ms..=15_000)
                .contains(&self.shutdown.probe_timeout_ms)
            || self
                .shutdown
                .unknown_power_shutdown_secs
                .is_some_and(|value| !(5..=3600).contains(&value))
            || self
                .shutdown
                .failure_notify
                .iter()
                .any(|id| !matches!(self.actions.get(id), Some(Action::Notify { .. })))
        {
            return Err("invalid hook concurrency, shutdown retries, uncertainty policy or failure notification".into());
        }
        let alerts = &self.protection_alerts;
        if alerts.confirm_secs > 600
            || alerts.restore_secs > 86_400
            || alerts.min_interval_secs > 86_400
            || (alerts.reminder_secs != 0 && !(3600..=604_800).contains(&alerts.reminder_secs))
            || alerts.recurring_failures > 64
            || !(60..=86_400).contains(&alerts.recurring_window_secs)
        {
            return Err("invalid protection alert timing".into());
        }
        for event in [
            "guardian_startup",
            "startup_after_commitment",
            "preparation_started",
            "shutdown_committed",
            "utility_restored",
            "protection_restored",
        ] {
            let actions = self.lifecycle_notifications.actions(event);
            if actions.len() > 8
                || actions.iter().collect::<BTreeSet<_>>().len() != actions.len()
                || actions
                    .iter()
                    .any(|id| !matches!(self.actions.get(id), Some(Action::Notify { .. })))
            {
                return Err(format!("invalid lifecycle action for {event}"));
            }
        }
        if self.shutdown.max_deferral_secs > 120
            || self.shutdown.preparation_secs > self.shutdown.max_deferral_secs
        {
            return Err("invalid shutdown preparation or maximum deferral".into());
        }
        if self.alarm.shutdown_disable_ms.is_some_and(|ms| {
            !(50..=500).contains(&ms)
                || !self.alarm.enabled
                || !self.alarm.enable_on_startup
                || self.effective_profile().host_shutdown == Execution::Disabled
                || self.effective_profile().beeper == Execution::Disabled
        }) {
            return Err("shutdown beeper disable requires 50–500 ms, active alarm and shutdown policies, and startup enable".into());
        }
        if !(1..=5).contains(&self.alarm.attempts)
            || !(1..=3600).contains(&self.alarm.backoff_secs)
            || !(1..=86400).contains(&self.alarm.reconcile_secs)
            || self
                .alarm
                .notify
                .iter()
                .any(|id| !matches!(self.actions.get(id), Some(Action::Notify { .. })))
            || (self.alarm.enabled
                && self.mode != Mode::DryRun
                && (!self.server.ip().is_loopback()
                    || !self
                        .alarm
                        .credentials
                        .as_ref()
                        .is_some_and(|p| p.is_absolute())))
        {
            return Err("live alarms require localhost and an absolute credentials file, with bounded retry settings".into());
        }
        if self.rules.len() > 128
            || self.conditions.len() > 256
            || self.actions.len() > 128
            || self.hooks.len() > 64
            || self
                .logging
                .change_thresholds
                .iter()
                .any(|(metric, delta)| !token(metric) || !delta.is_finite() || *delta <= 0.0)
            || self.logging.buffer_bytes > 65536
            || self.logging.flush_secs > 3600
            || (self.logging.retention == Retention::Internal
                && self.logging.max_age_secs == 0
                && self.logging.max_files == 0
                && self.logging.max_bytes == 0)
            || (self.logging.external_rotation && self.logging.retention == Retention::Internal)
        {
            return Err("unsupported configuration size or logging settings".into());
        }
        for policy in std::iter::once(&self.recovery).chain(self.workloads.values()) {
            if !(1..=100).contains(&policy.attempts)
                || policy.window_secs == 0
                || policy.window_secs > 31_536_000
                || [
                    policy.interval_secs,
                    policy.stability_secs,
                    policy.observe_secs,
                    policy.reset_secs,
                    policy.release_secs.unwrap_or(0),
                ]
                .iter()
                .any(|&v| v > 31_536_000)
                || policy.release_secs == Some(0)
                || policy
                    .notify
                    .iter()
                    .any(|id| !matches!(self.actions.get(id), Some(Action::Notify { .. })))
            {
                return Err("invalid recovery policy or lockout notification".into());
            }
        }
        for id in self.conditions.keys() {
            self.check_condition(id, false, 0, &mut BTreeSet::new(), &mut BTreeSet::new())?;
        }
        for (id, hook) in &self.hooks {
            if !token(id)
                || !token(&hook.workload)
                || hook
                    .parallel_group
                    .as_ref()
                    .is_some_and(|group| !token(group))
            {
                return Err(format!("invalid hook identity {id}"));
            }
            validate_command(&hook.command)?;
        }
        for (id, action) in &self.actions {
            if !token(id) {
                return Err("invalid action identifier".into());
            }
            match action {
                Action::Notify {
                    command,
                    retries,
                    template,
                } => {
                    validate_command(command)?;
                    if *retries > 3 || template.len() > 16384 {
                        return Err("invalid notification settings".into());
                    }
                }
                Action::Exec { command } => validate_command(command)?,
                Action::Mitigate { hook } | Action::Recover { hook } => {
                    if !self.hooks.contains_key(hook) {
                        return Err(format!("unknown hook {hook}"));
                    }
                }
                Action::Prepare {
                    hooks,
                    shutdown_after_secs,
                } => {
                    let mut workloads = BTreeSet::new();
                    for hook in hooks {
                        let hook = self
                            .hooks
                            .get(hook)
                            .ok_or_else(|| format!("unknown preparation hook {hook}"))?;
                        if !workloads.insert(&hook.workload) {
                            return Err("preparation hooks must use distinct workloads".into());
                        }
                    }
                    if shutdown_after_secs.is_some_and(|v| v > 3600) {
                        return Err("preparation scheduling exceeds one hour".into());
                    }
                }
                Action::Beeper {
                    request: Beeper::Disable,
                } if !self.alarm.allow_disable => {
                    return Err("beeper disable requires allow_disable".into());
                }
                _ => {}
            }
        }
        let mut rules = BTreeSet::new();
        for rule in &self.rules {
            if !token(&rule.id)
                || !rules.insert(&rule.id)
                || rule.samples == 0
                || rule.recovery_samples == 0
                || rule.actions.is_empty()
                || !(1..=1000).contains(&rule.max_runs)
                || [rule.duration_secs, rule.recovery_secs, rule.cooldown_secs]
                    .iter()
                    .any(|&v| v > 31_536_000)
            {
                return Err(format!("invalid rule {}", rule.id));
            }
            for ids in [&rule.actions, &rule.recovery_actions] {
                let mut seen = BTreeSet::new();
                let mut shutdown_controls = 0;
                let mut beeper_controls = 0;
                for id in ids {
                    let action = self
                        .actions
                        .get(id)
                        .ok_or_else(|| format!("unknown action {id}"))?;
                    if !seen.insert(id) {
                        return Err(format!("duplicate action {id}"));
                    }
                    if matches!(
                        action,
                        Action::Cancel | Action::Shutdown | Action::Emergency
                    ) {
                        shutdown_controls += 1;
                    }
                    if matches!(action, Action::Beeper { .. }) {
                        beeper_controls += 1;
                    }
                }
                if shutdown_controls > 1 || beeper_controls > 1 {
                    return Err(format!("conflicting actions in {}", rule.id));
                }
            }
            let protective = rule
                .actions
                .iter()
                .chain(&rule.recovery_actions)
                .any(|id| self.actions[id].protective());
            if protective && rule.max_runs > 1 {
                return Err(format!(
                    "protective rule {} must execute once per activation",
                    rule.id
                ));
            }
            let external = protective
                || rule
                    .actions
                    .iter()
                    .chain(&rule.recovery_actions)
                    .any(|id| matches!(self.actions[id], Action::Notify { .. }));
            if external && rule.max_runs > 1 && (rule.max_runs > 10 || rule.cooldown_secs < 30) {
                return Err(
                    "external reminders require at least 30s cooldown and at most 10 runs".into(),
                );
            }
            self.check_condition(
                &rule.when,
                external,
                0,
                &mut BTreeSet::new(),
                &mut BTreeSet::new(),
            )?;
            if let Some(inverse) = &rule.recover_when {
                self.check_condition(
                    inverse,
                    external,
                    0,
                    &mut BTreeSet::new(),
                    &mut BTreeSet::new(),
                )?;
            }
        }
        Ok(())
    }

    fn check_condition<'a>(
        &'a self,
        id: &'a str,
        trusted: bool,
        depth: usize,
        visiting: &mut BTreeSet<&'a str>,
        done: &mut BTreeSet<&'a str>,
    ) -> Result<(), String> {
        if done.contains(id) {
            return Ok(());
        }
        if !token(id) || depth > 24 || !visiting.insert(id) {
            return Err(format!(
                "invalid, cyclic or excessively nested condition {id}"
            ));
        }
        match self
            .conditions
            .get(id)
            .ok_or_else(|| format!("unknown condition {id}"))?
        {
            Condition::All { of } | Condition::Any { of } => {
                if of.is_empty() || of.len() > 64 {
                    return Err(format!("invalid operands for {id}"));
                }
                for child in of {
                    self.check_condition(child, trusted, depth + 1, visiting, done)?;
                }
            }
            Condition::Not { of } => {
                self.check_condition(of, trusted, depth + 1, visiting, done)?
            }
            Condition::Numeric { metric, value, .. } => {
                let trust = self.trust.get(metric).copied().unwrap_or_default();
                if !token(metric)
                    || !value.is_finite()
                    || trust == Trust::Ignored
                    || (trusted && trust != Trust::Trusted)
                {
                    return Err(format!(
                        "rule cannot use metric {metric} at its configured trust level"
                    ));
                }
            }
            Condition::Flag { flag, .. } if !token(flag) || flag.to_uppercase() != *flag => {
                return Err(format!("invalid status flag {flag}"));
            }
            Condition::OutageElapsed { seconds } | Condition::CommunicationElapsed { seconds }
                if *seconds > 31_536_000 =>
            {
                return Err("outage duration exceeds one year".into())
            }
            _ => {}
        }
        visiting.remove(id);
        done.insert(id);
        Ok(())
    }
}

fn validate_command(command: &Command) -> Result<(), String> {
    if !command
        .argv
        .first()
        .is_some_and(|p| Path::new(p).is_absolute())
        || command.argv.len() > 64
        || command
            .argv
            .iter()
            .any(|s| s.contains('\0') || s.len() > 4096)
        || !(50..=120000).contains(&command.timeout_ms)
        || command.cwd.as_ref().is_some_and(|p| !p.is_absolute())
        || command.uid.is_some() != command.gid.is_some()
        || command.uid == Some(0)
        || command.gid == Some(0)
        || command
            .env
            .iter()
            .any(|(k, v)| !token(k) || k.contains('=') || v.contains('\0') || v.len() > 4096)
    {
        return Err("invalid command, timeout, environment or execution identity".into());
    }
    Ok(())
}
