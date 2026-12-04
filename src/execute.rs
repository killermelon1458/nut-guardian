use crate::config::{Action, Command, Config, HookFailure, Mode, Severity};
use crate::nut::Client;
use crate::policy::{Effect, EffectKind, Outcome, Pick, Receipt};
use nix::fcntl::{fcntl, FcntlArg, OFlag};
use nix::sys::signal::{killpg, Signal};
use nix::unistd::{getegid, geteuid, Pid};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: usize = 128 * 1024;

pub struct Job {
    pub effect: Effect,
    pub context: Arc<Value>,
}

type HookLocks = BTreeMap<String, Mutex<()>>;

pub struct Workers {
    side: SyncSender<Job>,
    protection: SyncSender<Job>,
    recovery: SyncSender<Job>,
    preparation: SyncSender<Job>,
    alarm: SyncSender<Job>,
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
        let side = make("notifications", 16, None)?;
        let protection = make("mitigation", 8, None)?;
        let recovery = make("recovery", 8, Some(inhibit_recovery.clone()))?;
        let preparation = make("preparation", 2, Some(abort_preparation.clone()))?;
        let alarm = make("alarm", 2, None)?;
        Ok(Self {
            side,
            protection,
            recovery,
            preparation,
            alarm,
            receipts,
            inhibit_recovery,
            abort_preparation,
        })
    }

    pub fn dispatch(&self, job: Job) -> Result<(), Box<Job>> {
        let sender = match &job.effect.kind {
            EffectKind::Hook { recovery: true, .. } => &self.recovery,
            EffectKind::Hook { .. } => &self.protection,
            EffectKind::Preparation { .. } => &self.preparation,
            EffectKind::Beeper(_) => &self.alarm,
            _ => &self.side,
        };
        sender.try_send(job).map_err(|err| {
            Box::new(match err {
                mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job) => job,
            })
        })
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
    let (send, receive) = mpsc::sync_channel::<Job>(capacity);
    thread::Builder::new()
        .name(name.into())
        .stack_size(256 * 1024)
        .spawn(move || {
            while let Ok(job) = receive.recv() {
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
            let (outcome, detail) = notification(config, &job);
            single(outcome, detail)
        }
        EffectKind::Exec => {
            if config.mode == Mode::DryRun {
                return single(Outcome::Simulated, "external command dry run");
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
            if config.mode == Mode::DryRun {
                return single(Outcome::Simulated, "beeper command dry run");
            }
            if !config.alarm.enabled
                || (*action == crate::nut::Beeper::Disable && !config.alarm.allow_disable)
            {
                return single(Outcome::Failed, "beeper authorization is disabled");
            }
            let result = (|| {
                let (user, pass) = credentials(
                    config
                        .alarm
                        .credentials
                        .as_ref()
                        .ok_or_else(|| io::Error::other("missing credential path"))?,
                )?;
                let mut client = Client::new(
                    config.server,
                    config.ups.clone(),
                    Duration::from_millis(config.timeout_ms),
                );
                client.beeper(*action, &user, &pass)
            })();
            match result {
                Ok(()) => single(
                    Outcome::Noop,
                    "NUT acknowledged request; hardware state verification pending",
                ),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => single(
                    Outcome::Failed,
                    "NUT beeper credentials or authorization rejected",
                ),
                Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                    single(Outcome::Failed, "NUT beeper command unsupported")
                }
                Err(_) => single(
                    Outcome::Uncertain,
                    "beeper request failed or acknowledgement unavailable",
                ),
            }
        }
        EffectKind::Shutdown { .. } => unreachable!("shutdown is in the dedicated dispatch path"),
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
        execute(
            &definition.command,
            &context(config, job, id, Some(deadline)),
            true,
            Some(deadline),
            self.inhibit,
        )
    }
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
    let (outcome, detail) = if config.mode == Mode::DryRun {
        (Outcome::Simulated, "hook dry run")
    } else {
        control.execute(config, job, definition, id)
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
    payload["message"] = json!(message.chars().take(8000).collect::<String>());
    for attempt in 0..=*retries {
        let result = execute(command, &payload, false, None, None);
        if result.0 == Outcome::Changed || attempt == *retries {
            return result;
        }
        thread::sleep(Duration::from_secs(1 << attempt));
    }
    unreachable!()
}

pub fn shutdown(config: &Config, effect: Effect) -> Receipt {
    let emergency = matches!(effect.kind, EffectKind::Shutdown { emergency: true });
    if config.mode == Mode::DryRun {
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
    if !config.shutdown.arm {
        return receipt(
            &effect,
            &effect.id,
            None,
            false,
            Outcome::Failed,
            "shutdown unarmed",
        );
    }
    let helper = match config.mode {
        Mode::HostShutdown => "/usr/local/libexec/nut-guardian/host-poweroff",
        Mode::NutManaged => "/usr/local/libexec/nut-guardian/nut-fsd",
        Mode::DryRun => unreachable!(),
    };
    let command = Command {
        argv: vec!["/usr/bin/sudo".into(), "-n".into(), helper.into()],
        timeout_ms: 5000,
        cwd: None,
        env: Default::default(),
        uid: None,
        gid: None,
    };
    let (outcome, detail) = execute(&command, &Value::Null, false, None, None);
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

pub fn validate_live_paths(config: &Config) -> Result<(), String> {
    if config.mode == Mode::DryRun || !config.shutdown.arm {
        return Ok(());
    }
    let helper = match config.mode {
        Mode::HostShutdown => "/usr/local/libexec/nut-guardian/host-poweroff",
        Mode::NutManaged => "/usr/local/libexec/nut-guardian/nut-fsd",
        Mode::DryRun => unreachable!(),
    };
    let meta = fs::symlink_metadata(helper)
        .map_err(|_| "required root-controlled shutdown helper is absent")?;
    if !meta.is_file() || meta.uid() != 0 || meta.mode() & 0o022 != 0 {
        return Err("unsafe shutdown helper ownership or mode".into());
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
        let mut config: Config = toml::from_str(include_str!("../config/obtuse.toml")).unwrap();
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
        let mut config: Config = toml::from_str(include_str!("../config/obtuse.toml")).unwrap();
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
