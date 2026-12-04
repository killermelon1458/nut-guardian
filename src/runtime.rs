use crate::config::{Config, Mode, Severity, Trust};
use crate::execute::{self, Job, Workers};
use crate::logging::{self, Logger};
use crate::nut::{self, Client, Sample};
use crate::policy::{Clock, EffectKind, Engine, Phase, State};
use crate::store::{self, Store};
use nix::fcntl::{Flock, FlockArg};
use nix::libc::{O_NOFOLLOW, O_NONBLOCK};
use nix::time::{clock_gettime, ClockId};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_FILE: u64 = 2 * 1024 * 1024;

pub fn clock() -> Clock {
    let boot_ms = clock_gettime(ClockId::CLOCK_BOOTTIME).expect("Linux CLOCK_BOOTTIME required");
    let boot_ms =
        (boot_ms.tv_sec() as u64).saturating_mul(1000) + boot_ms.tv_nsec() as u64 / 1_000_000;
    let wall_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    Clock { boot_ms, wall_ms }
}

#[derive(Clone)]
pub struct Paths {
    pub state: PathBuf,
    pub runtime: PathBuf,
    pub logs: PathBuf,
}

pub(crate) fn create_private(path: &Path) -> io::Result<()> {
    let mut make = fs::DirBuilder::new();
    make.recursive(true).mode(0o700).create(path)?;
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.uid() != nix::unistd::geteuid().as_raw() || meta.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "directory must be owned by service user and protected from other writers",
        ));
    }
    Ok(())
}

fn open(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(io::Error::other("invalid state or status file"));
    }
    Ok(file)
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let mut data = Vec::new();
    open(path)?.take(MAX_FILE + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_FILE {
        return Err(io::Error::other("data exceeds file size limit"));
    }
    serde_json::from_slice(&data).map_err(io::Error::other)
}

pub(crate) fn atomic(path: &Path, bytes: &[u8], durable: bool) -> io::Result<()> {
    let temp = path.with_extension("pending");
    match fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(&temp)?;
    file.write_all(bytes)?;
    if durable {
        file.sync_data()?;
    }
    fs::rename(temp, path)?;
    if durable {
        File::open(path.parent().unwrap())?.sync_all()?;
    }
    Ok(())
}

fn publish(path: &Path, value: &impl Serialize) -> io::Result<()> {
    atomic(path, &serde_json::to_vec(value)?, false)
}

pub(crate) fn lock(path: &Path) -> io::Result<Flock<File>> {
    let options = |write| {
        let mut flags = OpenOptions::new();
        flags
            .read(true)
            .write(write)
            .create(write)
            .mode(0o600)
            .custom_flags(O_NOFOLLOW | O_NONBLOCK);
        flags.open(path)
    };
    let file = options(true).or_else(|_| options(false))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("invalid process lock"));
    }
    Flock::lock(file, FlockArg::LockExclusiveNonblock).map_err(|(_, error)| io::Error::from(error))
}

pub fn sample(client: &mut Client, retries: u8) -> Sample {
    acquire(client, retries, None)
}

fn acquire(client: &mut Client, retries: u8, budget: Option<(u64, u64)>) -> Sample {
    let mut result = Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "protective deadline reached",
    ));
    for _ in 0..=retries {
        if let Some((deadline, timeout_ms)) = budget {
            let remaining = deadline.saturating_sub(clock().boot_ms);
            if remaining == 0 {
                break;
            }
            client.set_timeout(Duration::from_millis(remaining.min(timeout_ms)));
        }
        result = client.variables();
        if result.is_ok() {
            break;
        }
    }
    if let Some((_, timeout_ms)) = budget {
        client.set_timeout(Duration::from_millis(timeout_ms));
    }
    let acquired = clock();
    match result {
        Ok(raw) => Sample {
            raw,
            wall_ms: acquired.wall_ms,
            acquired_boot_ms: Some(acquired.boot_ms),
            error: None,
        },
        Err(error) => Sample {
            raw: BTreeMap::new(),
            wall_ms: acquired.wall_ms,
            acquired_boot_ms: Some(acquired.boot_ms),
            error: Some(error.to_string()),
        },
    }
}

pub fn telemetry(config: &Config, sample: &Sample) -> Value {
    let trust: BTreeMap<_, _> = sample
        .raw
        .keys()
        .map(|id| (id, config.trust.get(id).copied().unwrap_or_default()))
        .collect();
    let metrics: BTreeMap<_,_> = ["battery.charge","battery.voltage","battery.runtime","input.voltage","output.voltage",
        "ups.load","ups.realpower","output.realpower","ups.temperature","ambient.temperature"]
        .into_iter().filter(|key| config.trust.get(*key) != Some(&Trust::Ignored))
        .map(|key| (key,json!({"value":sample.numeric(key),"trust":config.trust.get(key).copied().unwrap_or_default()}))).collect();
    let mut public = sample.clone();
    public.raw.retain(|key, _| {
        config.trust.get(key) != Some(&Trust::Ignored)
            && !key.contains("password")
            && !key.contains("secret")
            && !key.contains("token")
    });
    json!({"wall_ms":sample.wall_ms,"host":config.host,"ups":config.ups,"communication_healthy":sample.power().is_some(),
        "power":sample.power(),"flags":sample.flags(),"sample":public,"metric_trust":trust,"metrics":metrics})
}

pub fn client(config: &Config) -> Client {
    Client::new(
        config.server,
        config.ups.clone(),
        Duration::from_millis(config.timeout_ms),
    )
}

fn audit(logger: &mut Logger, mut record: Value, now: Clock) {
    record["wall_ms"] = json!(now.wall_ms);
    record["boot_ms"] = json!(now.boot_ms);
    logger.event(record);
}

pub fn run(config: Arc<Config>, paths: &Paths) -> Result<(), String> {
    run_with_warning(config, paths, None)
}

pub fn service_config(
    primary: &Path,
    fallback: &Path,
    scope: &str,
) -> Result<(Config, Option<String>), String> {
    if !matches!(scope, "user" | "system") {
        return Err("invalid service scope".into());
    }
    let checked = crate::config::load(primary).and_then(|config| {
        if scope == "user" || config.mode == Mode::DryRun {
            dry_only(&config)?;
        } else {
            crate::execute::validate_host_deployment(&config)?;
        }
        Ok(config)
    });
    match checked {
        Ok(config) => Ok((config, None)),
        Err(error) => {
            let mut fallback=crate::config::load(fallback).map_err(|other|
                format!("operator profile rejected ({error}); observation fallback unavailable ({other})"))?;
            dry_only(&fallback)?;
            for rule in &mut fallback.rules {
                rule.actions.retain(|id| {
                    !matches!(fallback.actions[id], crate::config::Action::Notify { .. })
                });
                rule.recovery_actions.retain(|id| {
                    !matches!(fallback.actions[id], crate::config::Action::Notify { .. })
                });
            }
            fallback.rules.retain(|rule| !rule.actions.is_empty());
            fallback.alarm.notify.clear();
            fallback.recovery.notify.clear();
            for policy in fallback.workloads.values_mut() {
                policy.notify.clear();
            }
            fallback.shutdown.failure_notify.clear();
            fallback.logging.journal = true;
            fallback.logging.severity = Severity::Warning.min(fallback.logging.severity);
            Ok((fallback, Some(error)))
        }
    }
}

pub fn run_with_warning(
    config: Arc<Config>,
    paths: &Paths,
    profile_problem: Option<String>,
) -> Result<(), String> {
    if nix::unistd::geteuid().is_root() {
        return Err("daemon must run unprivileged".into());
    }
    create_private(&paths.runtime).map_err(|e| format!("runtime directory: {e}"))?;
    let _running = lock(&paths.runtime.join("daemon.lock"))
        .map_err(|e| format!("another daemon or invalid runtime lock: {e}"))?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned();
    let checkpoint = paths.runtime.join(if profile_problem.is_some() {
        "observation-safety.json"
    } else {
        "safety.json"
    });
    let state_root = if profile_problem.is_some() {
        paths.state.join("observation")
    } else {
        paths.state.clone()
    };
    let runtime_copy = store::checked(&checkpoint)
        .ok()
        .filter(|item| item.boot_id == boot);
    let (store, initial) = Store::start(state_root).map_err(|error| error.to_string())?;
    let timestamp = clock();
    let same_boot_checkpoint = runtime_copy.is_some();
    let selected = runtime_copy
        .into_iter()
        .chain(initial.state)
        .max_by_key(|item| item.generation);
    let mut state = selected.unwrap_or_else(|| {
        let mut state = State::new(boot.clone());
        state.uncertain_start = initial.established;
        state
    });
    let error = initial.problem.or_else(|| {
        if !initial.established && !same_boot_checkpoint {
            Some("no previous safety state was found".into())
        } else {
            None
        }
    });
    state.restore(boot, timestamp.boot_ms);
    let mut engine = Engine::new(&config, state);
    let log_settings = config.logging.clone();
    let mut logger =
        Logger::new(&paths.logs, log_settings.clone()).map_err(|error| error.to_string())?;
    if let Some(error) = error {
        audit(
            &mut logger,
            json!({"event":"state_unavailable","detail":error,"severity":"warning"}),
            timestamp,
        );
    }
    let profile_fallback = profile_problem.is_some();
    if let Some(problem) = profile_problem {
        audit(
            &mut logger,
            json!({"event":"profile_fallback","severity":"critical","detail":problem}),
            timestamp,
        );
    }
    let workers = Workers::new(config.clone()).map_err(|e| e.to_string())?;
    audit(
        &mut logger,
        json!({"event":"started","severity":"info","detail":{"mode":config.mode,"version":env!("CARGO_PKG_VERSION")}}),
        timestamp,
    );
    let mut client = client(&config);
    let mut last_state = Vec::new();
    let mut held_recovery: BTreeMap<String, (u64, Job)> = BTreeMap::new();
    let watchdog = Watchdog::new();
    let mut last_error = None;
    let mut last_sample = None;
    let mut last_logged = None;
    let mut last_health = None;
    let mut external_fsd = false;
    let mut last_state_write_err = None;
    watchdog.send("READY=1");
    loop {
        let start = Instant::now();
        let sampled_at = clock().boot_ms;
        let retry = engine.advance_shutdown(sampled_at);
        let mut audit_records = retry.audit;
        for effect in retry.effects {
            dispatch(
                &config,
                &workers,
                &mut engine,
                Job {
                    effect,
                    context: Arc::new(Value::Null),
                },
                &mut audit_records,
            );
        }
        let boundary = engine
            .next_shutdown_boundary(sampled_at)
            .map(|deadline| (deadline, config.timeout_ms));
        let current = acquire(&mut client, config.retries, boundary);
        let now = clock();
        engine.set_receipt_time(now.boot_ms);
        if let Some(store) = &store {
            while let Ok(error) = store.errors.try_recv() {
                if last_state_write_err
                    .is_none_or(|time: u64| now.boot_ms.saturating_sub(time) >= 60_000)
                {
                    last_state_write_err = Some(now.boot_ms);
                    audit_records.push(
                        json!({"event":"state_write_failed","detail":error,"severity":"critical"}),
                    );
                }
            }
        }
        while let Ok((id, time)) = workers.shutdown_started.try_recv() {
            engine.shutdown_dispatched(&id, time.boot_ms);
            audit_records.push(json!({"event":"shutdown_request_started","action_id":id,
                "request_start_boot_ms":time.boot_ms,"request_start_wall_ms":time.wall_ms,"severity":"critical"}));
        }
        while let Ok(receipt) = workers.receipts.try_recv() {
            let report = receipt.alarm
                && matches!(
                    receipt.outcome,
                    crate::policy::Outcome::Failed | crate::policy::Outcome::Uncertain
                )
                && engine.state.alarm.attempts >= config.alarm.attempts;
            let failed_id = receipt.id.clone();
            let failed_pick = receipt.pick.clone();
            audit_records.push(engine.receipt(receipt));
            if report {
                let context = Arc::new(effect_context(&config, &engine.state, &current, now));
                for action in &config.alarm.notify {
                    let mut pick = failed_pick.clone();
                    pick.action.clone_from(action);
                    let effect = crate::policy::Effect {
                        id: format!("{failed_id}-{action}"),
                        pick,
                        kind: EffectKind::Notify,
                    };
                    if let Err(job) = workers.dispatch(Job {
                        effect,
                        context: context.clone(),
                    }) {
                        for receipt in execute::rejected(&config, *job) {
                            audit_records.push(engine.receipt(receipt));
                        }
                    }
                }
            }
        }
        if let Ok(reset) = read_json::<Value>(&paths.runtime.join("reset.json")) {
            let request = paths.runtime.join("reset.json");
            if fs::remove_file(request).is_ok() {
                if let Some(name) = reset["workload"].as_str() {
                    if let Some(work) = engine.state.workloads.get_mut(name) {
                        work.locked_ms = None;
                        work.attempts_ms.clear();
                        audit_records.push(json!({"event":"recovery_lockout_reset","detail":name,"severity":"warning"}));
                    }
                }
                if let Some(name) = reset["ownership"].as_str() {
                    if let Some(work) = engine.state.workloads.get_mut(name).filter(|work| {
                        work.running.is_none()
                            && work.ownership == crate::policy::Ownership::Uncertain
                    }) {
                        work.ownership = crate::policy::Ownership::Unowned;
                        work.pending = None;
                        audit_records.push(json!({"event":"recovery_ownership_reconciled","detail":name,"severity":"warning"}));
                    }
                }
                if reset["state_uncertainty"] == "confirmed" && engine.state.uncertain_start {
                    engine.state.uncertain_start = false;
                    audit_records.push(
                        json!({"event":"state_uncertainty_acknowledged","severity":"warning"}),
                    );
                }
                if let Some(id) = reset["rule"].as_str() {
                    if let Some(rule) = engine.state.rules.get_mut(id) {
                        rule.latched = false;
                        audit_records.push(
                            json!({"event":"rule_latch_reset","detail":id,"severity":"warning"}),
                        );
                    }
                }
            }
        }
        let mut decision = engine.step(current.clone(), now);
        audit_records.append(&mut decision.audit);
        let fsd = current.flags().is_some_and(|flags| flags.contains("FSD"));
        if fsd && !external_fsd {
            audit_records.push(json!({"event":"external_nut_fsd","severity":"critical",
                "detail":"external NUT controller announced FSD; it owns the native operation"}));
        }
        external_fsd = fsd;
        let healthy = current.power().is_some();
        if last_health != Some(healthy) {
            audit_records.push(json!({"event":if healthy {"communication_healthy"} else {"communication_degraded"},
                "severity":if healthy {Severity::Info} else {Severity::Warning},"detail":current.error}));
            last_health = Some(healthy);
        }
        workers.inhibit_recovery.store(
            engine.state.preparation.is_some()
                || engine.state.committed
                || engine.state.online_samples < 2,
            Ordering::Release,
        );
        workers.abort_preparation.store(
            engine.state.preparation.is_none() || engine.state.committed,
            Ordering::Release,
        );
        let context = if decision.effects.is_empty() {
            Arc::new(Value::Null)
        } else {
            Arc::new(effect_context(&config, &engine.state, &current, now))
        };
        // Hand off the highest-priority request before any filesystem operation.
        decision.effects.retain(|effect| {
            if !matches!(effect.kind, EffectKind::Shutdown { .. }) {
                return true;
            }
            dispatch(
                &config,
                &workers,
                &mut engine,
                Job {
                    effect: effect.clone(),
                    context: context.clone(),
                },
                &mut audit_records,
            );
            false
        });
        let encoded = serde_json::to_vec(&engine.state).map_err(|e| e.to_string())?;
        if encoded != last_state {
            engine.state.generation = engine.state.generation.saturating_add(1);
            let data: Vec<u8> = serde_json::to_vec(&engine.state).map_err(|e| e.to_string())?;
            // Service runtime directories are on tmpfs and preserved across service restarts.
            // This copy provides same-boot crash continuity without a durable sync.
            if let Err(error) = atomic(&checkpoint, &data, false) {
                audit_records.push(json!({"event":"checkpoint_write_failed","detail":error.to_string(),"severity":"critical"}));
            }
            if let Some(store) = &store {
                store.submit(engine.state.generation, Arc::from(data.as_slice()));
            }
            last_state = data;
        }
        for effect in decision.effects {
            let job = Job {
                effect,
                context: context.clone(),
            };
            if let EffectKind::Hook { recovery: true, .. } = &job.effect.kind {
                held_recovery.insert(job.effect.id.clone(), (engine.state.generation, job));
            } else {
                dispatch(&config, &workers, &mut engine, job, &mut audit_records);
            }
        }
        held_recovery.retain(|_, (generation, job)| {
            if workers.inhibit_recovery.load(Ordering::Acquire)
                || !engine.recovery_job_valid(&job.effect, &current, now.boot_ms)
            {
                for mut receipt in execute::rejected(
                    &config,
                    Job {
                        effect: job.effect.clone(),
                        context: job.context.clone(),
                    },
                ) {
                    receipt.detail = "recovery cancelled while awaiting durable reservation".into();
                    audit_records.push(engine.receipt(receipt));
                }
                return false;
            }
            if store
                .as_ref()
                .is_some_and(|store| store.acknowledged(*generation))
            {
                dispatch(
                    &config,
                    &workers,
                    &mut engine,
                    Job {
                        effect: job.effect.clone(),
                        context: job.context.clone(),
                    },
                    &mut audit_records,
                );
                return false;
            }
            true
        });
        let has_event = !audit_records.is_empty();
        for record in audit_records {
            audit(&mut logger, record, now);
        }

        let abnormal = engine.state.phase != Phase::Normal;
        let changed = last_logged
            .as_ref()
            .is_none_or(|previous| logging::significant_change(&log_settings, &current, previous));
        if logging::telemetry_due(
            &log_settings,
            now.boot_ms,
            last_sample,
            abnormal,
            changed,
            has_event,
        ) {
            logger.telemetry(telemetry(&config, &current));
            last_sample = Some(now.boot_ms);
            last_logged = Some(current.clone());
        }
        let mut status = snapshot(&config, &engine.state, &current, now);
        status["profile_fallback"] = json!(profile_fallback);
        status["durability"] = json!({"current_generation":engine.state.generation,
            "durable_generation":store.as_ref().map(Store::generation),
            "recovery_reservations_waiting":held_recovery.len()});
        if let Err(error) = publish(&paths.runtime.join("status.json"), &status) {
            if last_error.is_none_or(|time: u64| now.boot_ms.saturating_sub(time) >= 60_000) {
                last_error = Some(now.boot_ms);
                audit(
                    &mut logger,
                    json!({"event":"status_write_failed","detail":error.to_string(),"severity":"warning"}),
                    now,
                );
            }
        }
        let mut wait = Duration::from_millis(config.poll_ms).saturating_sub(start.elapsed());
        let now = clock().boot_ms;
        if let Some(deadline) = engine.next_shutdown_boundary(now) {
            wait = wait.min(Duration::from_millis(deadline.saturating_sub(now)));
        }
        watchdog.send("WATCHDOG=1");
        thread::sleep(wait.min(watchdog.interval));
    }
}

fn dispatch(
    config: &Config,
    workers: &Workers,
    engine: &mut Engine<'_>,
    job: Job,
    records: &mut Vec<Value>,
) {
    let actual = clock();
    let effect = &job.effect;
    records.push(
        json!({"event":"action_dispatched","action_id":effect.id,"incident":effect.pick.incident,
        "rule":effect.pick.rule,"action":effect.pick.action,"severity":effect.pick.severity,
        "dispatch_boot_ms":actual.boot_ms,"dispatch_wall_ms":actual.wall_ms}),
    );
    if config.mode == Mode::DryRun && matches!(job.effect.kind, EffectKind::Shutdown { .. }) {
        engine.shutdown_dispatched(&job.effect.id, actual.boot_ms);
        records.push(engine.receipt(execute::shutdown(config, job.effect)));
        return;
    }
    if let Err(job) = workers.dispatch(job) {
        for receipt in execute::rejected(config, *job) {
            records.push(engine.receipt(receipt));
        }
    }
}

struct Watchdog {
    socket: Option<std::os::unix::net::UnixDatagram>,
    interval: Duration,
}
impl Watchdog {
    fn new() -> Self {
        use std::os::linux::net::SocketAddrExt;
        let advertised = std::env::var("WATCHDOG_USEC")
            .ok()
            .and_then(|value| value.parse::<u64>().ok());
        let interval = advertised.map_or(Duration::MAX, |micros| {
            Duration::from_micros((micros / 3).max(1000))
        });
        let socket = (|| {
            let target = std::env::var("NOTIFY_SOCKET").ok()?;
            let address = if let Some(name) = target.strip_prefix('@') {
                std::os::unix::net::SocketAddr::from_abstract_name(name).ok()?
            } else {
                std::os::unix::net::SocketAddr::from_pathname(target).ok()?
            };
            let fd = std::os::unix::net::UnixDatagram::unbound().ok()?;
            fd.set_nonblocking(true).ok()?;
            fd.connect_addr(&address).ok()?;
            Some(fd)
        })();
        Self { socket, interval }
    }

    fn send(&self, message: &str) {
        if let Some(socket) = &self.socket {
            let _ = socket.send(message.as_bytes());
        }
    }
}

fn effect_context(config: &Config, state: &State, current: &Sample, now: Clock) -> Value {
    let reading = telemetry(config, current);
    json!({"boot_ms":now.boot_ms,"wall_ms":now.wall_ms,"phase":state.phase,
        "flags":reading["flags"],"readings":reading["metrics"],"communication_healthy":reading["communication_healthy"],
        "power":current.power(),"shutdown_deadline_boot_ms":state.preparation.as_ref().and_then(|prep|prep.due_ms),
        "last_confirmed_power":state.last_power})
}

pub fn snapshot(config: &Config, state: &State, current: &Sample, now: Clock) -> Value {
    json!({"version":env!("CARGO_PKG_VERSION"),"host":config.host,"ups":config.ups,"mode":config.mode,
        "boot_ms":now.boot_ms,"wall_ms":now.wall_ms,"sample":telemetry(config,current),
        "power":current.power(),"communication_healthy":current.power().is_some(),
        "phase":state.phase,"state":state,"recovery_countdowns":state.recovery_countdowns(config,now.boot_ms),
        "shutdown_countdown_ms":state.preparation.as_ref().and_then(|p|p.due_ms).map(|due|due.saturating_sub(now.boot_ms))})
}

pub fn reset(paths: &Paths, kind: &str, id: &str) -> Result<(), String> {
    if !nut::token(id)
        || !matches!(
            kind,
            "rule" | "workload" | "ownership" | "state_uncertainty"
        )
    {
        return Err("invalid reset identifier".into());
    }
    let status: Value = read_json(&paths.runtime.join("status.json")).map_err(|e| e.to_string())?;
    let key = if kind == "rule" { "rules" } else { "workloads" };
    if kind != "state_uncertainty" && status["state"][key].get(id).is_none() {
        return Err("identifier is absent from current state".into());
    }
    let _lock = lock(&paths.runtime.join("admin.lock")).map_err(|e| e.to_string())?;
    if paths.runtime.join("reset.json").exists() {
        return Err("another reset is pending".into());
    }
    let mut request = serde_json::Map::new();
    request.insert(kind.into(), json!(id));
    publish(&paths.runtime.join("reset.json"), &request).map_err(|e| e.to_string())
}

pub fn replay(config: &Config, input: impl io::BufRead) -> Result<(), String> {
    let mut engine = Engine::new(config, State::new("simulation".into()));
    let mut last = None;
    for line in input.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.len() > 256 * 1024 {
            return Err("replay line exceeds maximum size".into());
        }
        let value: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        let mut sample: Sample = serde_json::from_value(
            value
                .get("sample")
                .cloned()
                .unwrap_or_else(|| value.clone()),
        )
        .map_err(|e| e.to_string())?;
        let time = value["boot_ms"]
            .as_u64()
            .or(sample.acquired_boot_ms)
            .unwrap_or(sample.wall_ms);
        sample.acquired_boot_ms = None;
        if last.is_some_and(|previous| time <= previous) {
            return Err("replay samples must be in strictly ascending time order".into());
        }
        last = Some(time);
        if sample.wall_ms == 0 {
            sample.wall_ms = time;
        }
        let current = Clock {
            boot_ms: time,
            wall_ms: sample.wall_ms,
        };
        let decision = engine.step(sample, current);
        for record in decision.audit {
            println!(
                "{}",
                json!({"simulation":true,"time_ms":time,"record":record})
            );
        }
        for effect in decision.effects {
            println!(
                "{}",
                json!({"simulation":true,"time_ms":time,"event":effect.pick,
            "action_id":effect.id,"effect":format!("{:?}",effect.kind)})
            );
        }
    }
    Ok(())
}

pub fn dry_only(config: &Config) -> Result<(), String> {
    if config.mode != Mode::DryRun || config.shutdown.arm || config.alarm.enabled {
        return Err("initial installer accepts dry_run, unarmed shutdown and unmanaged beeper settings only".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_atomic_replacement_rejects_corrupt_content() {
        let directory = std::env::temp_dir().join(format!("guardian-state-{}", std::process::id()));
        create_private(&directory).unwrap();
        let file = directory.join("state.json");
        assert_eq!(
            read_json::<State>(&file).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        fs::write(&file, "truncated state").unwrap();
        assert!(read_json::<State>(&file).is_err());
        let state = State::new("test-boot".into());
        atomic(&file, &serde_json::to_vec(&state).unwrap(), true).unwrap();
        assert_eq!(read_json::<State>(&file).unwrap().boot_id, "test-boot");
        assert_eq!(fs::metadata(&file).unwrap().mode() & 0o777, 0o600);
        fs::remove_dir_all(directory).unwrap();
    }
}
