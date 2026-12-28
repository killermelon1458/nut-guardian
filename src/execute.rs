use crate::config::{
    Action, Command, Config, Execution, HookFailure, Mode, NotificationChannel, Severity,
};
use crate::nut::Client;
use crate::policy::{Effect, EffectKind, Outcome, Pick, Receipt};
use nix::fcntl::{fcntl, FcntlArg, OFlag};
use nix::sys::signal::{killpg, Signal};
use nix::unistd::{getegid, geteuid, Pid};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
#[cfg(test)]
#[allow(unused_imports)] // Preserved child audit modules import this through super.
use std::fs;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: usize = 128 * 1024;

pub struct Job {
    pub effect: Effect,
    pub context: Arc<Value>,
}

enum AlarmJob {
    Ordinary(Job),
    Shutdown(Instant, SyncSender<(&'static str, Outcome)>),
}

type HookLocks = BTreeMap<String, Mutex<()>>;

pub struct Workers {
    alert_lanes: [[Option<SyncSender<Job>>; 2]; 3],
    config: Arc<Config>,
    commands: SyncSender<Job>,
    hooks: HookPool,
    shutdown: SyncSender<Job>,
    pub shutdown_started: Receiver<(String, crate::policy::Clock)>,
    preparation: SyncSender<Job>,
    alarm: SyncSender<AlarmJob>,
    pub receipts: Receiver<Receipt>,
    pub inhibit_recovery: Arc<AtomicBool>,
    pub abort_preparation: Arc<AtomicBool>,
}

impl Workers {
    pub fn new(config: Arc<Config>) -> io::Result<Self> {
        let (result, receipts) = mpsc::sync_channel(128);
        let inhibit_recovery = Arc::new(AtomicBool::new(true));
        let abort_preparation = Arc::new(AtomicBool::new(true));
        let locks = Arc::new(
            config
                .hooks
                .values()
                .map(|hook| (hook.workload.clone(), Mutex::new(())))
                .collect(),
        );
        let make = |name, capacity, inhibit| {
            worker(
                name,
                capacity,
                config.clone(),
                result.clone(),
                Arc::clone(&locks),
                inhibit,
            )
        };
        let profile = config.effective_profile();
        let mut alert_lanes = std::array::from_fn(|_| [None, None]);
        for (index, (name, mode)) in [
            ("pushover", profile.pushover),
            ("email", profile.email),
            ("generic", profile.notifications),
        ]
        .into_iter()
        .enumerate()
        {
            if mode == Execution::Disabled {
                continue;
            }
            for (priority, queue) in alert_lanes[index].iter_mut().enumerate() {
                *queue = Some(worker_parallel(
                    &format!("{name}-alert-{priority}"),
                    if priority == 0 { 16 } else { 8 },
                    if index == 2 { 2 } else { 1 },
                    config.clone(),
                    result.clone(),
                    locks.clone(),
                    None,
                )?);
            }
        }
        let commands = make("commands", 8, None)?;
        let hooks = HookPool::new(
            config.clone(),
            result.clone(),
            locks.clone(),
            inhibit_recovery.clone(),
        )?;
        let (alarm, alarm_jobs) = mpsc::sync_channel(2);
        let alarm_config = config.clone();
        let alarm_results = result.clone();
        thread::Builder::new()
            .name("alarm".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while let Ok(job) = alarm_jobs.recv() {
                    match job {
                        AlarmJob::Ordinary(job) => {
                            for receipt in run(&alarm_config, job, None, &HookLocks::new()) {
                                if alarm_results.send(receipt).is_err() {
                                    return;
                                }
                            }
                        }
                        AlarmJob::Shutdown(deadline, response) => {
                            let outcome = beeper_command(
                                &alarm_config,
                                crate::nut::Beeper::Disable,
                                Some(deadline),
                            );
                            let _ = response.try_send(outcome);
                        }
                    }
                }
            })?;
        let shutdown_alarm = alarm.clone();
        let (shutdown, shutdown_jobs) = mpsc::sync_channel::<Job>(1);
        let (request_start, shutdown_started) = mpsc::sync_channel(4);
        let config_for_shutdown = config.clone();
        let shutdown_results = result.clone();
        thread::Builder::new()
            .name("shutdown-request".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while let Ok(job) = shutdown_jobs.recv() {
                    let effect = &job.effect;
                    let outcome = shutdown_with(
                        &config_for_shutdown,
                        effect.clone(),
                        validate_live_paths,
                        || {
                            if let Some(ms) =
                                config_for_shutdown.alarm.shutdown_disable_ms.filter(|_| {
                                    config_for_shutdown.effective_profile().beeper
                                        == Execution::Live
                                })
                            {
                                let (detail, outcome) = shutdown_alarm_attempt(
                                    &shutdown_alarm,
                                    Duration::from_millis(ms),
                                );
                                let mut report = receipt(
                                    effect,
                                    &format!("{}-beeper", effect.id),
                                    None,
                                    false,
                                    outcome,
                                    detail,
                                );
                                report.pick.action = "beeper.disable_before_shutdown".into();
                                let _ = shutdown_results.try_send(report);
                            }
                            let _ = request_start
                                .try_send((effect.id.clone(), crate::runtime::clock()));
                            broker_shutdown(&config_for_shutdown)
                        },
                    );
                    if shutdown_results.send(outcome).is_err() {
                        return;
                    }
                }
            })?;
        let preparation = make("preparation", 2, Some(abort_preparation.clone()))?;
        Ok(Self {
            alert_lanes,
            config,
            commands,
            hooks,
            shutdown,
            shutdown_started,
            preparation,
            alarm,
            receipts,
            inhibit_recovery,
            abort_preparation,
        })
    }

    pub fn dispatch(&self, job: Job) -> Result<(), Box<Job>> {
        let sender = match &job.effect.kind {
            EffectKind::Hook { .. } => return self.hooks.submit(job),
            EffectKind::Exec => &self.commands,
            EffectKind::Shutdown { .. } => &self.shutdown,
            EffectKind::Preparation { .. } => &self.preparation,
            EffectKind::Beeper(_) => {
                return self
                    .alarm
                    .try_send(AlarmJob::Ordinary(job))
                    .map_err(|error| {
                        let (mpsc::TrySendError::Full(AlarmJob::Ordinary(job))
                        | mpsc::TrySendError::Disconnected(AlarmJob::Ordinary(job))) = error
                        else {
                            unreachable!("ordinary alarm queue submission");
                        };
                        Box::new(job)
                    });
            }
            EffectKind::Notify => {
                let index = match self.config.notification_channel(&job.effect.pick.action) {
                    NotificationChannel::Pushover => 0,
                    NotificationChannel::Email => 1,
                    NotificationChannel::Generic => 2,
                };
                let priority = usize::from(job.effect.pick.severity == Severity::Critical);
                let Some(sender) = &self.alert_lanes[index][priority] else {
                    return Err(Box::new(job));
                };
                sender
            }
        };
        sender.try_send(job).map_err(|err| {
            Box::new(match err {
                mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job) => job,
            })
        })
    }
}

#[derive(Default)]
struct HookQueue {
    waiting: VecDeque<(String, Job)>,
    running: BTreeSet<String>,
    closed: bool,
}

struct HookPool {
    queue: Arc<(Mutex<HookQueue>, Condvar)>,
    config: Arc<Config>,
}

impl HookPool {
    fn new(
        config: Arc<Config>,
        results: SyncSender<Receipt>,
        locks: Arc<HookLocks>,
        inhibit: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        let queue = Arc::new((Mutex::new(HookQueue::default()), Condvar::new()));
        let pool = Self {
            queue: queue.clone(),
            config: config.clone(),
        };
        if config.hooks.is_empty() {
            return Ok(pool);
        }
        for index in 0..=config.hook_workers {
            let reserve = index == config.hook_workers;
            let queue = queue.clone();
            let config = config.clone();
            let results = results.clone();
            let locks = locks.clone();
            let inhibit = inhibit.clone();
            thread::Builder::new()
                .name(format!("workload-{index}"))
                .stack_size(256 * 1024)
                .spawn(move || {
                    let (state, ready) = &*queue;
                    let mut protective_streak = 0_u8;
                    loop {
                        let (name, job) = {
                            let mut state = state.lock().unwrap();
                            loop {
                                if state.closed {
                                    return;
                                }
                                let protective_job = |(name, job): &(String, Job)| {
                                    !state.running.contains(name)
                                        && matches!(
                                            job.effect.kind,
                                            EffectKind::Hook {
                                                recovery: false,
                                                ..
                                            }
                                        )
                                };
                                let next_protective = state.waiting.iter().position(protective_job);
                                let next_recovery = || {
                                    state.waiting.iter().position(|(name, job)| {
                                        matches!(
                                            job.effect.kind,
                                            EffectKind::Hook { recovery: true, .. }
                                        ) && !state.running.contains(name)
                                            && !state.waiting.iter().any(|(other, waiting)| {
                                                other == name
                                                    && matches!(
                                                        waiting.effect.kind,
                                                        EffectKind::Hook {
                                                            recovery: false,
                                                            ..
                                                        }
                                                    )
                                            })
                                    })
                                };
                                let selected = if reserve {
                                    next_protective
                                } else if protective_streak >= 4 {
                                    next_recovery().or(next_protective)
                                } else {
                                    next_protective.or_else(next_recovery)
                                };
                                if let Some(index) = selected {
                                    let pair = state.waiting.remove(index).unwrap();
                                    if matches!(
                                        pair.1.effect.kind,
                                        EffectKind::Hook { recovery: true, .. }
                                    ) {
                                        protective_streak = 0;
                                    } else {
                                        protective_streak = protective_streak.saturating_add(1_u8);
                                    }
                                    state.running.insert(pair.0.clone());
                                    break pair;
                                }
                                state = ready.wait(state).unwrap();
                            }
                        };
                        for receipt in run(&config, job, Some(&inhibit), &locks) {
                            if results.send(receipt).is_err() {
                                return;
                            }
                        }
                        state.lock().unwrap().running.remove(&name);
                        ready.notify_all();
                    }
                })?;
        }
        Ok(pool)
    }

    fn submit(&self, job: Job) -> Result<(), Box<Job>> {
        let EffectKind::Hook { hook, .. } = &job.effect.kind else {
            unreachable!()
        };
        let name = self.config.hooks[hook].workload.clone();
        let (state, ready) = &*self.queue;
        let mut state = state.lock().unwrap();
        let recovery = matches!(job.effect.kind, EffectKind::Hook { recovery: true, .. });
        let same_class = state
            .waiting
            .iter()
            .filter(|(_, waiting)| {
                matches!(waiting.effect.kind, EffectKind::Hook { recovery: true, .. }) == recovery
            })
            .count();
        if same_class >= 16
            || state.waiting.iter().any(|(queued, waiting)| {
                queued == &name
                    && matches!(waiting.effect.kind, EffectKind::Hook { recovery: true, .. })
                        == recovery
            })
        {
            return Err(Box::new(job));
        }
        state.waiting.push_back((name, job));
        ready.notify_all();
        Ok(())
    }
}

impl Drop for HookPool {
    fn drop(&mut self) {
        let (state, ready) = &*self.queue;
        state.lock().unwrap().closed = true;
        ready.notify_all();
    }
}

fn worker(
    name: &str,
    capacity: usize,
    config: Arc<Config>,
    results: SyncSender<Receipt>,
    locks: Arc<HookLocks>,
    inhibit: Option<Arc<AtomicBool>>,
) -> io::Result<SyncSender<Job>> {
    worker_parallel(name, capacity, 1, config, results, locks, inhibit)
}

fn worker_parallel(
    name: &str,
    capacity: usize,
    parallel: usize,
    config: Arc<Config>,
    results: SyncSender<Receipt>,
    locks: Arc<HookLocks>,
    inhibit: Option<Arc<AtomicBool>>,
) -> io::Result<SyncSender<Job>> {
    let (send, receive) = mpsc::sync_channel::<Job>(capacity);
    let receive = Arc::new(Mutex::new(receive));
    for index in 0..parallel {
        let (receive, config, results, locks, inhibit) = (
            receive.clone(),
            config.clone(),
            results.clone(),
            locks.clone(),
            inhibit.clone(),
        );
        thread::Builder::new()
            .name(format!("{name}-{index}"))
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut last_exec: Option<Instant> = None;
                loop {
                    let next = receive.lock().unwrap().recv();
                    let Ok(job) = next else {
                        return;
                    };
                    if config.effective_profile().exec == Execution::Live
                        && matches!(job.effect.kind, EffectKind::Exec)
                    {
                        if let Some(previous) = last_exec {
                            thread::sleep(
                                Duration::from_millis(config.exec_min_interval_ms)
                                    .saturating_sub(previous.elapsed()),
                            );
                        }
                        last_exec = Some(Instant::now());
                    }
                    if let EffectKind::Preparation { hooks, deadline_ms } = &job.effect.kind {
                        preparation(
                            &config,
                            &job,
                            hooks,
                            *deadline_ms,
                            inhibit.as_deref(),
                            &locks,
                            |receipt| {
                                let _ = results.send(receipt);
                            },
                        );
                    } else {
                        for receipt in run(&config, job, inhibit.as_deref(), &locks) {
                            if results.send(receipt).is_err() {
                                return;
                            }
                        }
                    }
                }
            })?;
    }
    Ok(send)
}

pub fn context(config: &Config, job: &Job, action_id: &str, deadline_ms: Option<u64>) -> Value {
    json!({"version":1,"event":job.effect.pick,"action_id":action_id,"host":config.host,
        "ups":config.ups,"mode":config.mode,"snapshot":*job.context,"execution_deadline_boot_ms":deadline_ms})
}

pub fn rejected(config: &Config, job: Job) -> Vec<Receipt> {
    match &job.effect.kind {
        EffectKind::Hook { hook, recovery } => vec![receipt(
            &job.effect,
            &job.effect.id,
            Some(config.hooks[hook].workload.clone()),
            *recovery,
            Outcome::Failed,
            "worker queue full",
        )],
        EffectKind::Preparation { hooks, .. } => hooks
            .iter()
            .map(|(hook, id)| {
                receipt(
                    &job.effect,
                    id,
                    Some(config.hooks[hook].workload.clone()),
                    false,
                    Outcome::Failed,
                    "worker queue full",
                )
            })
            .collect(),
        _ => vec![receipt(
            &job.effect,
            &job.effect.id,
            None,
            false,
            Outcome::Failed,
            "worker queue full",
        )],
    }
}

fn receipt(
    effect: &Effect,
    id: &str,
    workload: Option<String>,
    recovery: bool,
    outcome: Outcome,
    detail: &str,
) -> Receipt {
    Receipt {
        id: id.into(),
        pick: effect.pick.clone(),
        workload,
        recovery,
        outcome,
        alarm: matches!(effect.kind, EffectKind::Beeper(_)),
        detail: detail.into(),
    }
}

fn run(config: &Config, job: Job, inhibit: Option<&AtomicBool>, locks: &HookLocks) -> Vec<Receipt> {
    let effect = &job.effect;
    let single = |outcome, detail| vec![receipt(effect, &effect.id, None, false, outcome, detail)];
    match &effect.kind {
        EffectKind::Notify => {
            let (outcome, detail) = match config.notification_mode(&effect.pick.action) {
                Execution::Disabled => (Outcome::Failed, "notification channel disabled"),
                Execution::Simulated => (Outcome::Simulated, "notification simulated"),
                Execution::Live => notification(config, &job),
            };
            single(outcome, detail)
        }
        EffectKind::Exec => {
            match config.effective_profile().exec {
                Execution::Disabled => {
                    return single(Outcome::Failed, "external commands disabled")
                }
                Execution::Simulated => {
                    return single(Outcome::Simulated, "external command simulated")
                }
                Execution::Live => {}
            }
            if let Action::Exec { command } = &config.actions[&effect.pick.action] {
                let (outcome, detail) = execute(
                    command,
                    &context(config, &job, &effect.id, None),
                    false,
                    None,
                    None,
                );
                return single(outcome, detail);
            }
            single(Outcome::Failed, "invalid execution action")
        }
        EffectKind::Hook { hook, recovery } => vec![run_hook(
            config,
            &job,
            hook,
            &effect.id,
            *recovery,
            HookControl {
                deadline: None,
                inhibit: if *recovery { inhibit } else { None },
                locks,
            },
        )],
        EffectKind::Preparation { .. } => unreachable!("preparation is dispatched per hook group"),
        EffectKind::Beeper(action) => {
            match config.effective_profile().beeper {
                Execution::Disabled => {
                    return single(Outcome::Failed, "beeper management disabled")
                }
                Execution::Simulated => {
                    return single(Outcome::Simulated, "beeper command simulated")
                }
                Execution::Live => {}
            }
            if !config.alarm.enabled
                || (*action == crate::nut::Beeper::Disable && !config.alarm.allow_disable)
            {
                return single(Outcome::Failed, "beeper authorization is disabled");
            }
            let (detail, outcome) = beeper_command(config, *action, None);
            single(outcome, detail)
        }
        EffectKind::Shutdown { .. } => unreachable!("shutdown is in the dedicated dispatch path"),
    }
}

fn shutdown_alarm_attempt(
    alarm: &SyncSender<AlarmJob>,
    budget: Duration,
) -> (&'static str, Outcome) {
    let deadline = Instant::now() + budget;
    let (send, result) = mpsc::sync_channel(1);
    if alarm.try_send(AlarmJob::Shutdown(deadline, send)).is_err() {
        return (
            "beeper worker unavailable; proceeding with shutdown",
            Outcome::Failed,
        );
    }
    result
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or((
            "shutdown beeper deadline elapsed; proceeding with shutdown",
            Outcome::Uncertain,
        ))
}

fn beeper_command(
    config: &Config,
    request: crate::nut::Beeper,
    deadline: Option<Instant>,
) -> (&'static str, Outcome) {
    let attempt = (|| {
        let expired = || deadline.is_some_and(|end| Instant::now() >= end);
        if expired() {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        let (user, pass) = credentials(
            config
                .alarm
                .credentials
                .as_ref()
                .ok_or_else(|| io::Error::other("missing credential path"))?,
        )?;
        let mut timeout = Duration::from_millis(config.timeout_ms);
        if let Some(end) = deadline {
            timeout = timeout.min(end.saturating_duration_since(Instant::now()));
            if timeout.is_zero() {
                return Err(io::Error::from(io::ErrorKind::TimedOut));
            }
        }
        Client::new(config.server, config.ups.clone(), timeout).beeper(request, &user, &pass)
    })();
    match attempt {
        Ok(()) => (
            "NUT acknowledged request; hardware state verification pending",
            Outcome::Noop,
        ),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => (
            "NUT beeper credentials or authorization rejected",
            Outcome::Failed,
        ),
        Err(error) if error.kind() == io::ErrorKind::Unsupported => {
            ("NUT beeper command unsupported", Outcome::Failed)
        }
        Err(_) => (
            "beeper request failed or acknowledgement unavailable",
            Outcome::Uncertain,
        ),
    }
}

pub fn beeper_preflight(config: &Config) -> Result<(), String> {
    let file = config
        .alarm
        .credentials
        .as_ref()
        .ok_or("beeper credentials absent")?;
    credentials(file).map_err(|_| "beeper credentials unavailable or unsafe")?;
    let mut client = Client::new(
        config.server,
        config.ups.clone(),
        Duration::from_millis(config.timeout_ms),
    );
    let commands = client
        .capabilities()
        .map_err(|_| "cannot inspect NUT beeper commands")?;
    if ["beeper.enable", "beeper.mute", "beeper.disable"]
        .iter()
        .any(|command| commands.contains(*command))
    {
        Ok(())
    } else {
        Err("UPS reports no supported beeper capability".into())
    }
}

fn credentials(path: &std::path::Path) -> io::Result<(String, String)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if metadata.mode() & 0o077 != 0
        || !metadata.is_file()
        || metadata.len() > 512
        || metadata.uid() != geteuid().as_raw()
    {
        return Err(io::Error::other("unsafe credentials file"));
    }
    let mut raw = String::new();
    file.take(513).read_to_string(&mut raw)?;
    let mut lines = raw.lines();
    let (Some(user), Some(pass), None) = (lines.next(), lines.next(), lines.next()) else {
        return Err(io::Error::other("invalid credentials file"));
    };
    Ok((user.into(), pass.into()))
}

#[derive(Clone, Copy)]
struct HookControl<'a> {
    deadline: Option<u64>,
    inhibit: Option<&'a AtomicBool>,
    locks: &'a HookLocks,
}

impl HookControl<'_> {
    fn execute(
        &self,
        config: &Config,
        job: &Job,
        definition: &crate::config::Hook,
        id: &str,
    ) -> (Outcome, &'static str) {
        let now = crate::runtime::clock().boot_ms;
        let timeout = now.saturating_add(definition.command.timeout_ms);
        let deadline = self.deadline.map_or(timeout, |limit| limit.min(timeout));
        let lock = &self.locks[&definition.workload];
        let _guard = loop {
            if crate::runtime::clock().boot_ms >= deadline
                || self
                    .inhibit
                    .is_some_and(|flag| flag.load(Ordering::Acquire))
            {
                return (
                    Outcome::Failed,
                    "hook cancelled before taking workload lock",
                );
            }
            match lock.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(_)) => {
                    return (Outcome::Uncertain, "workload lock is poisoned")
                }
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(5)),
            }
        };
        let payload = context(config, job, id, Some(deadline));
        if cfg!(test) && config.capabilities.is_none() {
            return execute(
                &definition.command,
                &payload,
                true,
                Some(deadline),
                self.inhibit,
            );
        }
        contained(
            &definition.command,
            &definition.workload,
            &payload,
            true,
            deadline,
            self.inhibit,
        )
    }
}

pub fn containment_available() -> bool {
    let runtime = format!("/run/user/{}/bus", geteuid().as_raw());
    std::path::Path::new(&runtime).exists()
        && std::path::Path::new("/sys/fs/cgroup/cgroup.controllers").is_file()
        && std::path::Path::new("/usr/bin/systemd-run").is_file()
}

fn contained(
    command: &Command,
    name: &str,
    payload: &Value,
    hook: bool,
    deadline: u64,
    inhibit: Option<&AtomicBool>,
) -> (Outcome, &'static str) {
    if !containment_available() {
        return (
            Outcome::Failed,
            "systemd user cgroup containment unavailable",
        );
    }
    if command.uid.is_some_and(|uid| uid != geteuid().as_raw())
        || command.gid.is_some_and(|gid| gid != getegid().as_raw())
    {
        return (
            Outcome::Failed,
            "contained action identity differs from service identity",
        );
    }
    let runtime = format!("/run/user/{}", geteuid().as_raw());
    let unit = format!("nut-guardian-action-{name}.service");
    let remaining = deadline.saturating_sub(crate::runtime::clock().boot_ms);
    if remaining == 0 {
        return (Outcome::Failed, "contained action deadline reached");
    }
    let environment = BTreeMap::from([
        ("XDG_RUNTIME_DIR".into(), runtime.clone()),
        (
            "DBUS_SESSION_BUS_ADDRESS".into(),
            format!("unix:path={runtime}/bus"),
        ),
    ]);
    let mut launch=Command {argv:vec!["/usr/bin/systemd-run".into(),"--user".into(),"--quiet".into(),
            "--collect".into(),
        "--wait".into(),"--pipe".into(),format!("--unit={unit}"),
        "--property=KillMode=control-group".into(),"--property=TimeoutStopSec=200ms".into(),
        "--property=TasksMax=32".into(),"--property=MemoryMax=64M".into(),
        "--property=RestrictNamespaces=yes".into(),"--property=ProtectControlGroups=yes".into(),
        "--property=ProtectSystem=strict".into(),"--property=ProtectHome=read-only".into(),
        format!("--property=InaccessiblePaths=-{runtime}/bus -{runtime}/systemd/private -{runtime}/nut-guardian -/run/nut-guardian -/var/lib/nut-guardian -/run/nut-guardian-broker"),
        format!("--property=RuntimeMaxSec={remaining}ms")],
        timeout_ms:remaining,cwd:None,env:environment.clone(),uid:None,gid:None};
    if let Some(cwd) = &command.cwd {
        launch
            .argv
            .push(format!("--working-directory={}", cwd.display()));
    }
    for (key, value) in &command.env {
        launch.argv.push(format!("--setenv={key}={value}"));
    }
    launch.argv.push("--".into());
    launch.argv.extend(command.argv.iter().cloned());
    let result = execute(&launch, payload, hook, Some(deadline), inhibit);
    let stop = Command {
        argv: vec![
            "/usr/bin/systemctl".into(),
            "--user".into(),
            "stop".into(),
            unit,
        ],
        timeout_ms: 1000,
        cwd: None,
        env: environment,
        uid: None,
        gid: None,
    };
    let cleanup = execute(&stop, &Value::Null, false, None, None).0;
    if cleanup != Outcome::Changed {
        // A waited, successful transient unit may already have been collected.
        // On failure or cancellation, a missing stop acknowledgment is uncertain.
        if !matches!(result.0, Outcome::Changed | Outcome::Noop) {
            return (
                Outcome::Uncertain,
                "systemd may still own the workload unit; no concurrent start permitted",
            );
        }
    }
    result
}

fn run_hook(
    config: &Config,
    job: &Job,
    hook: &str,
    id: &str,
    recovery: bool,
    control: HookControl<'_>,
) -> Receipt {
    let definition = &config.hooks[hook];
    let profile = config.effective_profile();
    let mode = match job.effect.kind {
        EffectKind::Preparation { .. } => profile.preparation,
        _ if recovery => profile.recovery,
        _ => profile.mitigation,
    };
    let (outcome, detail) = match mode {
        Execution::Disabled => (
            Outcome::Failed,
            "hook capability disabled; production hooks require explicit contained opt-in",
        ),
        Execution::Simulated => (Outcome::Simulated, "hook simulated"),
        Execution::Live => control.execute(config, job, definition, id),
    };
    receipt(
        &job.effect,
        id,
        Some(definition.workload.clone()),
        recovery,
        outcome,
        detail,
    )
}

fn preparation(
    config: &Config,
    job: &Job,
    hooks: &[(String, String)],
    deadline: u64,
    inhibit: Option<&AtomicBool>,
    locks: &HookLocks,
    mut publish: impl FnMut(Receipt),
) {
    let mut hooks: Vec<_> = hooks.iter().collect();
    hooks.sort_by_key(|(hook, _)| {
        let setting = &config.hooks[hook];
        (
            !setting.critical,
            setting.order,
            setting.parallel_group.as_deref(),
            hook.as_str(),
        )
    });
    let mut stopped = false;
    while let Some(((hook, id), next)) = hooks.split_first() {
        let def = &config.hooks[hook];
        let parallel = def.parallel_group.as_ref().map_or(0, |group| {
            next.iter()
                .take(3)
                .take_while(|(other, _)| {
                    let other = &config.hooks[other];
                    other.order == def.order
                        && other.critical == def.critical
                        && other.parallel_group.as_ref() == Some(group)
                })
                .count()
        });
        let count = 1 + parallel;
        let mut results = Vec::with_capacity(count);
        if stopped {
            for (hook, id) in &hooks[..count] {
                results.push(receipt(
                    &job.effect,
                    id,
                    Some(config.hooks[hook].workload.clone()),
                    false,
                    Outcome::Failed,
                    "preparation group stopped",
                ));
            }
        } else {
            let limit = |hook: &str| {
                if config.hooks[hook].critical {
                    deadline
                } else {
                    let start = job.context["boot_ms"].as_u64().unwrap_or(0);
                    deadline.min(start.saturating_add(config.shutdown.preparation_secs * 1000))
                }
            };
            thread::scope(|scope| {
                let mut joins = vec![];
                for (hook, id) in &next[..parallel] {
                    let runner = thread::Builder::new().stack_size(256 * 1024).spawn_scoped(
                        scope,
                        move || {
                            run_hook(
                                config,
                                job,
                                hook,
                                id,
                                false,
                                HookControl {
                                    deadline: Some(limit(hook)),
                                    inhibit,
                                    locks,
                                },
                            )
                        },
                    );
                    match runner {
                        Ok(runner) => joins.push(runner),
                        Err(_) => results.push(receipt(
                            &job.effect,
                            id,
                            Some(config.hooks[hook].workload.clone()),
                            false,
                            Outcome::Failed,
                            "cannot start parallel worker",
                        )),
                    }
                }
                results.push(run_hook(
                    config,
                    job,
                    hook,
                    id,
                    false,
                    HookControl {
                        deadline: Some(limit(hook)),
                        inhibit,
                        locks,
                    },
                ));
                for runner in joins {
                    if let Ok(result) = runner.join() {
                        results.push(result);
                    }
                }
            });
            stopped = hooks[..count].iter().any(|(hook, id)| {
                matches!(config.hooks[hook].failure, HookFailure::StopGroup)
                    && results.iter().any(|result| {
                        &result.id == id
                            && matches!(result.outcome, Outcome::Failed | Outcome::Uncertain)
                    })
            });
        }
        for result in results {
            publish(result);
        }
        hooks.drain(..count);
    }
}

pub fn notification(config: &Config, job: &Job) -> (Outcome, &'static str) {
    let Some(Action::Notify {
        command,
        template,
        retries,
    }) = config.actions.get(&job.effect.pick.action)
    else {
        return (Outcome::Failed, "unknown notification action");
    };
    let pick = &job.effect.pick;
    let mut payload = context(config, job, &job.effect.id, None);
    let serialized = serde_json::to_string(&*job.context).unwrap_or_default();
    let severity = match pick.severity {
        Severity::Critical => "critical",
        Severity::Warning => "warning",
        Severity::Info => "info",
        Severity::Debug => "debug",
    };
    let default = "{host} UPS {ups}: {rule}, {action} ({severity})\n{snapshot}";
    let message = if template.is_empty() {
        default
    } else {
        template
    }
    .replace("{host}", &config.host)
    .replace("{ups}", &config.ups)
    .replace("{rule}", &pick.rule)
    .replace("{action}", &pick.action)
    .replace("{severity}", severity)
    .replace("{snapshot}", &serialized);
    let label = if pick.rule.starts_with("lifecycle:shutdown_committed:") {
        Some(if config.shutdown_mode() == Mode::DryRun {
            "Simulated shutdown committed. No host shutdown was requested."
        } else {
            "Graceful shutdown committed. Request acceptance and completion are not yet confirmed."
        })
    } else if pick.rule == "lifecycle:startup_after_commitment" {
        Some("Guardian started after a recorded commitment. The cause of the shutdown and unattended recovery are unconfirmed.")
    } else {
        None
    };
    let message = label.map_or(message.clone(), |label| format!("{label}\n{message}"));
    payload["message"] = json!(message.chars().take(8000).collect::<String>());
    for attempt in 0..=*retries {
        let result = if config.effective_profile().host_shutdown == Execution::Live
            && crate::broker::dedicated_uid() == Some(geteuid().as_raw())
        {
            let channel = config.notification_channel(&pick.action);
            match crate::notifier::submit(channel, Some(&payload), command.timeout_ms) {
                Ok(()) => (Outcome::Changed, "system notifier accepted message"),
                Err((detail, true)) => (Outcome::Uncertain, detail),
                Err((detail, false)) => (Outcome::Failed, detail),
            }
        } else {
            execute(command, &payload, false, None, None)
        };
        if result.0 == Outcome::Changed || attempt == *retries {
            return if result.0 == Outcome::Changed {
                (
                    Outcome::Changed,
                    "notification adapter acknowledged submission; downstream delivery unverified",
                )
            } else {
                result
            };
        }
        thread::sleep(Duration::from_secs(1 << attempt));
    }
    unreachable!()
}

pub fn shutdown(config: &Config, effect: Effect) -> Receipt {
    shutdown_with(config, effect, validate_live_paths, || {
        broker_shutdown(config)
    })
}

fn broker_shutdown(config: &Config) -> Outcome {
    match crate::broker::request(
        crate::broker::Operation::Request,
        config.shutdown.request_timeout_ms,
        false,
    ) {
        Ok(()) => Outcome::Changed,
        Err((_, true)) => Outcome::Uncertain,
        Err((_, false)) => Outcome::Failed,
    }
}

fn shutdown_with(
    config: &Config,
    effect: Effect,
    authorize: impl FnOnce(&Config) -> Result<(), &'static str>,
    submit: impl FnOnce() -> Outcome,
) -> Receipt {
    let emergency = matches!(effect.kind, EffectKind::Shutdown { emergency: true });
    if config.effective_profile().host_shutdown == Execution::Simulated {
        return receipt(
            &effect,
            &effect.id,
            None,
            false,
            Outcome::Simulated,
            if emergency {
                "emergency shutdown dry run"
            } else {
                "graceful shutdown dry run"
            },
        );
    }
    if config.effective_profile().host_shutdown != Execution::Live {
        return receipt(
            &effect,
            &effect.id,
            None,
            false,
            Outcome::Failed,
            "shutdown unarmed",
        );
    }
    if let Err(detail) = authorize(config) {
        return receipt(&effect, &effect.id, None, false, Outcome::Failed, detail);
    }
    let outcome = submit();
    let detail = match outcome {
        Outcome::Changed => "host shutdown broker accepted the request",
        Outcome::Uncertain => "host shutdown broker response was uncertain",
        _ => "host shutdown broker rejected the request or permission was denied",
    };
    receipt(&effect, &effect.id, None, false, outcome, detail)
}

fn set_nonblocking(handle: i32) -> io::Result<()> {
    fcntl(handle, FcntlArg::F_SETFL(OFlag::O_NONBLOCK))
        .map(|_| ())
        .map_err(io::Error::from)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HookOutput {
    version: u32,
    outcome: String,
}

fn execute(
    command: &Command,
    payload: &Value,
    hook: bool,
    deadline: Option<u64>,
    inhibit: Option<&AtomicBool>,
) -> (Outcome, &'static str) {
    const OUTPUT_LIMIT: usize = 4096;
    let Ok(input) = serde_json::to_vec(payload) else {
        return (Outcome::Failed, "context could not be encoded");
    };
    if input.len() > LIMIT {
        return (Outcome::Failed, "context exceeds execution limit");
    }
    let mut process = Process::new(&command.argv[0]);
    process
        .args(&command.argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .envs(&command.env)
        .process_group(0);
    if let Some(path) = &command.cwd {
        process.current_dir(path);
    }
    if let (Some(uid), Some(gid)) = (command.uid, command.gid) {
        if uid != geteuid().as_raw() || gid != getegid().as_raw() {
            return (
                Outcome::Failed,
                "configured hook identity differs from service identity",
            );
        }
    }
    let expired = || {
        deadline.is_some_and(|deadline| crate::runtime::clock().boot_ms >= deadline)
            || inhibit.is_some_and(|flag| flag.load(Ordering::Acquire))
    };
    if expired() {
        return (Outcome::Failed, "action cancelled before start");
    }
    let Ok(mut child) = process.spawn() else {
        return (Outcome::Failed, "cannot start command");
    };
    let pid = Pid::from_raw(child.id() as i32);
    let deadline = Instant::now() + Duration::from_millis(command.timeout_ms);
    let mut stdin = child.stdin.take();
    let mut stdout = child.stdout.take().unwrap();
    let initialized = stdin
        .as_ref()
        .is_some_and(|pipe| set_nonblocking(pipe.as_raw_fd()).is_ok())
        && set_nonblocking(stdout.as_raw_fd()).is_ok();
    let mut output = Vec::new();
    let mut remaining = input.as_slice();
    let mut buffer = [0; 1024];
    let mut result = (
        Outcome::Uncertain,
        "action timeout, cancellation or invalid pipe",
    );
    while initialized && !expired() && Instant::now() < deadline {
        if let Some(writer) = &mut stdin {
            match writer.write(remaining) {
                Ok(count) => {
                    remaining = &remaining[count..];
                    if remaining.is_empty() {
                        stdin = None;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => stdin = None,
            }
        }
        match stdout.read(&mut buffer) {
            Ok(n) => output.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => break,
        }
        if output.len() > OUTPUT_LIMIT {
            result = (Outcome::Uncertain, "command exceeded output limit");
            break;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if let Ok(n) = stdout.read(&mut buffer) {
                    output.extend_from_slice(&buffer[..n]);
                }
                result = if !status.success() {
                    (
                        if hook {
                            Outcome::Uncertain
                        } else {
                            Outcome::Failed
                        },
                        "command exited unsuccessfully",
                    )
                } else if !hook {
                    (Outcome::Changed, "command completed")
                } else if output.len() > OUTPUT_LIMIT {
                    (Outcome::Uncertain, "command exceeded output limit")
                } else {
                    match serde_json::from_slice::<HookOutput>(&output) {
                        Ok(response) if response.version == 1 => match response.outcome.as_str() {
                            "changed" => (Outcome::Changed, "hook reported state change"),
                            "noop" => (Outcome::Noop, "hook reported no change"),
                            "failed" => (
                                Outcome::Failed,
                                "hook reported failure without state change",
                            ),
                            _ => (Outcome::Uncertain, "hook outcome uncertain"),
                        },
                        _ => (Outcome::Uncertain, "invalid hook result"),
                    }
                };
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    // Kill the group even if the leader exited, to contain ordinary forked children.
    // A child that creates a different session, or a remote operation, needs its own cancellation.
    let _ = killpg(pid, Signal::SIGKILL);
    let _ = child.wait();
    result
}

pub fn test_notification(config: &Config, action: String) -> Result<(), String> {
    if config.notification_mode(&action) != Execution::Live {
        return Err("notification channel is disabled or simulated".into());
    }
    let pick = Pick {
        incident: "manual-test".into(),
        rule: "notification_test".into(),
        action,
        severity: Severity::Info,
    };
    let job = Job {
        effect: Effect {
            id: "manual-test".into(),
            pick,
            kind: EffectKind::Notify,
        },
        context: Arc::new(json!({"message":"Explicit NUT Guardian notification test"})),
    };
    let (outcome, detail) = notification(config, &job);
    if outcome == Outcome::Changed {
        Ok(())
    } else {
        Err(detail.into())
    }
}

pub fn validate_live_paths(config: &Config) -> Result<(), &'static str> {
    if config.mode == Mode::NutManaged && config.shutdown.arm {
        return Err("NUT-managed broker is unavailable");
    }
    if config.effective_profile().host_shutdown != Execution::Live {
        return Ok(());
    }
    crate::broker::authorization_present()
}

// Installer-side structural check. The daemon will verify through the real
// socket using its systemd main PID; a staged process cannot impersonate it.
pub fn validate_host_deployment(config: &Config) -> Result<(), String> {
    if config.effective_profile().host_shutdown != Execution::Live {
        return Err("host deployment requires explicitly armed host shutdown".into());
    }
    validate_live_paths(config)?;
    if crate::broker::user_service_identity() {
        return Ok(());
    }
    let profile = config.effective_profile();
    for (channel, mode) in [
        (NotificationChannel::Pushover, profile.pushover),
        (NotificationChannel::Email, profile.email),
        (NotificationChannel::Generic, profile.notifications),
    ] {
        if mode == Execution::Live {
            crate::notifier::submit(channel, None, 3000)
                .map_err(|(error, _)| format!("{} notifier preflight: {error}", channel.name()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str, timeout_ms: u64) -> Command {
        Command {
            argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
            timeout_ms,
            cwd: None,
            env: Default::default(),
            uid: None,
            gid: None,
        }
    }

    #[test]
    fn busy_shutdown_beeper_worker_cannot_delay_the_broker_indefinitely() {
        let (alarm, jobs) = mpsc::sync_channel(1);
        let start = Instant::now();
        let (_, outcome) = shutdown_alarm_attempt(&alarm, Duration::from_millis(50));
        assert_eq!(outcome, Outcome::Uncertain);
        assert!(start.elapsed() < Duration::from_millis(300));
        let AlarmJob::Shutdown(deadline, _) = jobs.recv().unwrap() else {
            panic!("expected pending shutdown beeper request");
        };
        assert!(deadline <= Instant::now());
        let mut cfg: Config =
            toml::from_str(include_str!("../tests/fixtures/armed-user.toml")).unwrap();
        cfg.alarm.credentials = Some("/does-not-exist".into());
        let (detail, outcome) = beeper_command(&cfg, crate::nut::Beeper::Disable, Some(deadline));
        assert_eq!(outcome, Outcome::Uncertain);
        assert!(detail.contains("acknowledgement unavailable"));
    }

    #[test]
    fn hooks_have_explicit_outcomes_and_input() {
        for (response, state) in [
            ("changed", Outcome::Changed),
            ("noop", Outcome::Noop),
            ("failed", Outcome::Failed),
            ("uncertain", Outcome::Uncertain),
        ] {
            let script = format!(
                "read -r value; printf '%s' '{{\"version\":1,\"outcome\":\"{response}\"}}'"
            );
            assert_eq!(
                execute(
                    &shell(&script, 1000),
                    &json!({"version":1}),
                    true,
                    None,
                    None
                )
                .0,
                state
            );
        }
        assert_eq!(
            execute(&shell("exit 5", 1000), &Value::Null, true, None, None).0,
            Outcome::Uncertain
        );
    }

    #[test]
    fn timeouts_kill_the_child_process_group() {
        let marker = std::env::temp_dir().join(format!("guardian-child-{}", std::process::id()));
        let script = format!("(sleep 0.5; touch '{}') & wait", marker.display());
        let start = Instant::now();
        assert_eq!(
            execute(&shell(&script, 120), &Value::Null, true, None, None).0,
            Outcome::Uncertain
        );
        assert!(start.elapsed() < Duration::from_millis(450));
        thread::sleep(Duration::from_millis(550));
        assert!(!marker.exists());
    }

    #[test]
    fn notification_failure_and_timeout_are_reported() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        let pick = Pick {
            incident: "test".into(),
            rule: "test".into(),
            action: "deliver".into(),
            severity: Severity::Warning,
        };
        for (script, want) in [
            ("exit 1", Outcome::Failed),
            ("sleep 3", Outcome::Uncertain),
            ("exit 0", Outcome::Changed),
        ] {
            config.actions.insert(
                "deliver".into(),
                Action::Notify {
                    command: shell(script, 100),
                    template: "{rule} {snapshot}".into(),
                    retries: 0,
                },
            );
            let job = Job {
                effect: Effect {
                    id: "id".into(),
                    kind: EffectKind::Notify,
                    pick: pick.clone(),
                },
                context: Arc::new(json!({"mode":"test"})),
            };
            assert_eq!(notification(&config, &job).0, want);
        }
    }

    #[test]
    fn dry_run_never_spawns_external_production_actions_or_beeper() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        config.actions.insert(
            "test".into(),
            Action::Exec {
                command: shell("exit 1", 100),
            },
        );
        config.alarm.enabled = true;
        for kind in [
            EffectKind::Exec,
            EffectKind::Beeper(crate::nut::Beeper::Mute),
        ] {
            let job = Job {
                effect: Effect {
                    id: "id".into(),
                    kind,
                    pick: Pick {
                        incident: "test".into(),
                        rule: "test".into(),
                        action: "test".into(),
                        severity: Severity::Warning,
                    },
                },
                context: Arc::new(Value::Null),
            };
            assert_eq!(
                run(&config, job, None, &HookLocks::new())[0].outcome,
                Outcome::Simulated
            );
        }
    }
}

#[cfg(test)]
mod remediation_tests {
    use super::*;

    fn shutdown_effect() -> Effect {
        Effect {
            id: "id".into(),
            kind: EffectKind::Shutdown { emergency: true },
            pick: Pick {
                incident: "fixture".into(),
                rule: "emergency".into(),
                action: "emergency".into(),
                severity: Severity::Critical,
            },
        }
    }

    #[test]
    fn broker_boundary_is_fixed_and_dry_run_or_denial_never_submits() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        assert_eq!(
            shutdown_with(
                &config,
                shutdown_effect(),
                |_| panic!("authorization in dry run"),
                || panic!("dispatch in dry run")
            )
            .outcome,
            Outcome::Simulated
        );
        config.mode = Mode::HostShutdown;
        config.shutdown.arm = true;
        let rejected = shutdown_with(
            &config,
            shutdown_effect(),
            |_| Err("mock permission denied"),
            || panic!("dispatch after denial"),
        );
        assert_eq!(rejected.outcome, Outcome::Failed);
        let accepted = shutdown_with(&config, shutdown_effect(), |_| Ok(()), || Outcome::Changed);
        assert_eq!(accepted.outcome, Outcome::Changed);
        assert!(accepted.detail.contains("accepted"));
    }

    #[test]
    fn failed_notifications_cannot_queue_a_generic_command() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        config.mode = Mode::HostShutdown;
        let command = |path: &str| Command {
            argv: vec![path.into()],
            timeout_ms: 100,
            cwd: None,
            env: Default::default(),
            uid: None,
            gid: None,
        };
        config.actions.insert(
            "fail".into(),
            Action::Notify {
                command: command("/usr/bin/false"),
                template: String::new(),
                retries: 3,
            },
        );
        config.actions.insert(
            "run".into(),
            Action::Exec {
                command: command("/usr/bin/true"),
            },
        );
        let workers = Workers::new(Arc::new(config)).unwrap();
        for (kind, label) in [(EffectKind::Notify, "fail"), (EffectKind::Exec, "run")] {
            let mut effect = shutdown_effect();
            effect.id = label.into();
            effect.pick.action = label.into();
            effect.kind = kind;
            workers
                .dispatch(Job {
                    effect,
                    context: Arc::new(Value::Null),
                })
                .map_err(|_| ())
                .unwrap();
        }
        assert_eq!(
            workers
                .receipts
                .recv_timeout(Duration::from_millis(500))
                .unwrap()
                .id,
            "run"
        );
    }
}

#[cfg(test)]
mod workload_tests {
    use super::*;
    use crate::config::Hook;

    #[test]
    fn typed_providers_are_independent_in_both_directions() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("guardian-provider-fixture-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let adapter = root.join("notify.py");
        fs::write(
            &adapter,
            "#!/bin/sh\nif [ \"$1\" = \"$2\" ]; then exec sleep 8; fi\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&adapter, fs::Permissions::from_mode(0o700)).unwrap();
        for (stalled, other) in [
            ("pushover", "email"),
            ("email", "pushover"),
            ("both", "none"),
        ] {
            let mut config: Config =
                toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
            for channel in ["pushover", "email"] {
                let stall_arg = if stalled == "both" { channel } else { stalled };
                config.actions.insert(
                    channel.into(),
                    Action::Notify {
                        command: Command {
                            argv: vec![
                                adapter.to_string_lossy().into_owned(),
                                channel.into(),
                                stall_arg.into(),
                            ],
                            timeout_ms: 500,
                            cwd: None,
                            env: Default::default(),
                            uid: None,
                            gid: None,
                        },
                        template: String::new(),
                        retries: 0,
                    },
                );
            }
            let workers = Workers::new(Arc::new(config)).unwrap();
            for channel in ["pushover", "email"] {
                let job = Job {
                    effect: Effect {
                        id: channel.into(),
                        pick: Pick {
                            incident: "fixture".into(),
                            rule: "fixture".into(),
                            action: channel.into(),
                            severity: Severity::Critical,
                        },
                        kind: EffectKind::Notify,
                    },
                    context: Arc::new(Value::Null),
                };
                assert!(workers.dispatch(job).is_ok());
            }
            if stalled == "both" {
                for _ in 0..2 {
                    let receipt = workers
                        .receipts
                        .recv_timeout(Duration::from_secs(2))
                        .unwrap();
                    assert!(matches!(
                        receipt.outcome,
                        Outcome::Failed | Outcome::Uncertain
                    ));
                }
            } else {
                let first = workers
                    .receipts
                    .recv_timeout(Duration::from_millis(400))
                    .unwrap();
                assert_eq!(first.id, other);
                assert_eq!(first.outcome, Outcome::Changed);
                let later = workers
                    .receipts
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap();
                assert!(matches!(
                    later.outcome,
                    Outcome::Failed | Outcome::Uncertain
                ));
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn critical_alert_uses_reserved_lane_when_routine_provider_is_stalled() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        for (name, command) in [("routine", "/usr/bin/sleep"), ("critical", "/usr/bin/true")] {
            config.actions.insert(
                name.into(),
                Action::Notify {
                    command: Command {
                        argv: if name == "routine" {
                            vec![command.into(), "8".into()]
                        } else {
                            vec![command.into()]
                        },
                        timeout_ms: 1500,
                        cwd: None,
                        env: Default::default(),
                        uid: None,
                        gid: None,
                    },
                    template: String::new(),
                    retries: 0,
                },
            );
        }
        let workers = Workers::new(Arc::new(config)).unwrap();
        let mut rejected = 0;
        for n in 0..25 {
            let name = if n == 24 { "critical" } else { "routine" };
            let job = Job {
                effect: Effect {
                    id: n.to_string(),
                    pick: Pick {
                        incident: "fixture".into(),
                        rule: "fixture".into(),
                        action: name.into(),
                        severity: if n == 24 {
                            Severity::Critical
                        } else {
                            Severity::Warning
                        },
                    },
                    kind: EffectKind::Notify,
                },
                context: Arc::new(Value::Null),
            };
            if workers.dispatch(job).is_err() {
                assert_ne!(n, 24);
                rejected += 1;
            }
        }
        assert!(rejected > 0);
        let first = workers
            .receipts
            .recv_timeout(Duration::from_millis(500))
            .unwrap();
        assert_eq!(first.id, "24");
        assert_eq!(first.outcome, Outcome::Changed);
    }

    #[test]
    fn stalled_workload_leaves_other_recovery_and_shutdown_dispatch_available() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        config.mode = Mode::HostShutdown;
        config.alarm.enabled = false;
        let command = |script: &str, timeout_ms| Command {
            argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
            timeout_ms,
            cwd: None,
            env: Default::default(),
            uid: None,
            gid: None,
        };
        let completed = r#"printf '{"version":1,"outcome":"changed"}'"#;
        for (name, workload, script, timeout) in [
            ("old", "a", "exec sleep 5", 650),
            ("same", "a", completed, 1000),
            ("other", "b", completed, 1000),
        ] {
            config.hooks.insert(
                name.into(),
                Hook {
                    command: command(script, timeout),
                    workload: workload.into(),
                    critical: false,
                    order: 0,
                    parallel_group: None,
                    failure: HookFailure::Continue,
                },
            );
        }
        let workers = Workers::new(Arc::new(config)).unwrap();
        workers.inhibit_recovery.store(false, Ordering::Release);
        for (name, recovery) in [
            ("old", false),
            ("same", true),
            ("other", true),
            ("shutdown", false),
        ] {
            let pick = Pick {
                incident: "fixture".into(),
                rule: "fixture".into(),
                action: name.into(),
                severity: Severity::Critical,
            };
            let kind = if name == "shutdown" {
                EffectKind::Shutdown { emergency: true }
            } else {
                EffectKind::Hook {
                    hook: name.into(),
                    recovery,
                }
            };
            workers
                .dispatch(Job {
                    effect: Effect {
                        id: name.into(),
                        pick,
                        kind,
                    },
                    context: Arc::new(Value::Null),
                })
                .map_err(|_| ())
                .unwrap();
        }
        let first = workers
            .receipts
            .recv_timeout(Duration::from_millis(400))
            .unwrap();
        let second = workers
            .receipts
            .recv_timeout(Duration::from_millis(400))
            .unwrap();
        assert!(["other", "shutdown"].contains(&first.id.as_str()));
        assert!(["other", "shutdown"].contains(&second.id.as_str()));
        let old = workers
            .receipts
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert_eq!(old.id, "old");
        assert_eq!(old.outcome, Outcome::Uncertain);
        assert_eq!(
            workers
                .receipts
                .recv_timeout(Duration::from_secs(1))
                .unwrap()
                .id,
            "same"
        );
    }
}
