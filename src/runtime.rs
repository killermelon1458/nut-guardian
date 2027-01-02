use crate::config::{Config, Execution, Mode, Severity, Trust};
use crate::execute::{self, Job, Workers};
use crate::health::Health;
use crate::logging::{self, Logger};
use crate::nut::{self, Client, Sample};
use crate::policy::{Clock, Effect, EffectKind, Engine, PendingNotification, Phase, State};
use crate::store::{self, Store};
use nix::fcntl::{Flock, FlockArg};
use nix::libc::{O_NOFOLLOW, O_NONBLOCK};
use nix::time::{clock_gettime, ClockId};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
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
    _legacy_fallback: &Path,
    scope: &str,
) -> Result<(Config, Option<String>), String> {
    if !matches!(scope, "user" | "system") {
        return Err("invalid service scope".into());
    }
    let valid = crate::config::load(primary).map_err(|error| {
        format!("operator profile rejected; no automatic substitution: {error}")
    })?;
    Ok((valid, None))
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
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    // Both service managers share this kernel namespace. The address is
    // unique to the literal NUT endpoint and is released on process exit.
    // FNV-1a produces a stable compact kernel name across installations.
    let endpoint = format!("{}:{}", config.server, config.ups);
    let endpoint_hash = endpoint.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    let instance_address =
        SocketAddr::from_abstract_name(format!("nut-guardian:{endpoint_hash:016x}"))
            .map_err(|e| format!("instance endpoint identity: {e}"))?;
    let _endpoint = UnixDatagram::bind_addr(&instance_address)
        .map_err(|e| format!("another Guardian may own this UPS endpoint: {e}"))?;
    let _running = lock(&paths.runtime.join("daemon.lock"))
        .map_err(|e| format!("another daemon or invalid runtime lock: {e}"))?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned();
    let profile = config.effective_profile();
    if profile.host_shutdown == Execution::Live {
        crate::broker::protect_address_space().map_err(|e| e.to_string())?;
    }
    let checkpoint = paths.runtime.join("safety.json");
    let journal = paths.runtime.join("safety-journal.json");
    let primary = store::checked(&checkpoint)
        .ok()
        .filter(|value| value.boot_id == boot);
    let mirror = store::checked(&journal)
        .ok()
        .filter(|value| value.boot_id == boot);
    let (mut store, initial) = Store::start(paths.state.clone()).map_err(|e| e.to_string())?;
    let timestamp = clock();
    let same_boot_checkpoint = primary.is_some() || mirror.is_some();
    let same_boot_loss = !same_boot_checkpoint
        && initial
            .state
            .as_ref()
            .is_some_and(|state| state.boot_id == boot && state.generation > 0);
    let mirror_used = primary.is_none() && mirror.is_some();
    let selected = primary
        .into_iter()
        .chain(mirror)
        .chain(initial.state)
        .max_by_key(|state| state.generation);
    let unrecoverable = selected.is_none() && initial.established;
    let mut state = selected.unwrap_or_else(|| State::new(boot.clone()));
    if unrecoverable || same_boot_loss {
        state.uncertain_start = true;
        if state.last_power == Some(crate::nut::Power::Online) {
            state.last_power = None;
        }
    }
    let error = if same_boot_loss {
        Some("same-boot checkpoints absent; latest safety generation unknown".into())
    } else if mirror_used {
        Some("primary checkpoint missing; recovered the current boot journal".into())
    } else {
        initial.problem.or_else(|| {
            (!initial.established && !same_boot_checkpoint)
                .then(|| "no previous safety state was found".into())
        })
    };
    state.restore(boot, timestamp.boot_ms);
    let mut engine = Engine::new(&config, state);
    let mut log_settings = config.logging.clone();
    if !profile.logging {
        log_settings.telemetry = false;
        log_settings.text = false;
        log_settings.events = false;
    }
    let mut health = Health::start(config.clone()).map_err(|e| e.to_string())?;
    let mut logger =
        Logger::new(&paths.logs, log_settings.clone()).map_err(|error| error.to_string())?;
    if let Some(error) = error {
        audit(
            &mut logger,
            json!({"event":"state_unavailable","detail":error,"severity":if unrecoverable||same_boot_loss {"critical"} else {"warning"}}),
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
    let mut action_failures: BTreeMap<String, Value> = BTreeMap::new();
    engine.state.notifications.retain(|id, item| {
        if item.in_flight {
            audit(
                &mut logger,
                notification_record(
                    "notification_uncertain",
                    id,
                    &item.pick,
                    "service restarted before provider receipt; no automatic duplicate",
                ),
                timestamp,
            );
            false
        } else {
            true
        }
    });
    let mut held_recovery: BTreeMap<String, (u64, Job)> = BTreeMap::new();
    let watchdog = Watchdog::new();
    let mut last_error = None;
    let mut state_alert = unrecoverable || same_boot_loss;
    let mut last_sample = None;
    let mut last_logged = None;
    let mut last_health = None;
    let mut unavailable = BTreeSet::new();
    let mut external_fsd = false;
    let mut last_state_write_err = None;
    watchdog.send("READY=1");
    loop {
        let start = Instant::now();
        let sampled_at = clock().boot_ms;
        let retry = engine.advance_shutdown(sampled_at);
        let mut audit_records = retry.audit;
        if retry
            .effects
            .iter()
            .any(|effect| matches!(effect.kind, EffectKind::Shutdown { .. }))
        {
            persist_checkpoint(
                &mut engine.state,
                &checkpoint,
                &journal,
                &store,
                &mut last_state,
                &mut audit_records,
            );
        }
        let mut early_notifications = Vec::new();
        for effect in retry.effects {
            if matches!(effect.kind, EffectKind::Notify) {
                early_notifications.push(effect);
                continue;
            }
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
        let current = if profile.telemetry {
            acquire(&mut client, config.retries, boundary)
        } else {
            Sample {
                error: Some("telemetry disabled".into()),
                wall_ms: clock().wall_ms,
                ..Sample::default()
            }
        };
        let now = clock();
        engine.set_receipt_time(now.boot_ms);
        if let Some(active) = &mut store {
            if let Some(late) = active.late_initial() {
                if let Some(older) = late.state {
                    // Resume persistence without replacing newer policy state.
                    // A proven current-boot outage or commitment may tighten it.
                    if older.boot_id == engine.state.boot_id {
                        if engine.state.online_samples < 2 {
                            engine.state.outage_ms = engine
                                .state
                                .outage_ms
                                .into_iter()
                                .chain(older.outage_ms)
                                .min();
                            if engine.state.last_power.is_none() {
                                engine.state.last_power = older.last_power;
                            }
                        }
                        if !engine.state.committed
                            && older.shutdown_execution.as_ref().is_some_and(|item| {
                                item.boot_id == engine.state.boot_id
                                    && item.belongs_to(config.shutdown_mode())
                            })
                        {
                            let mut recovered = older.clone();
                            recovered.restore(engine.state.boot_id.clone(), now.boot_ms);
                            engine.state.committed = recovered.committed;
                            engine.state.shutdown_execution = recovered.shutdown_execution;
                        }
                    }
                    engine.state.generation = engine.state.generation.max(older.generation);
                }
                last_state.clear();
                audit_records
                    .push(json!({"event":"durable_state_writer_recovered","severity":"warning"}));
            }
        }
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
        let mut alarm_alerts = Vec::new();
        while let Ok(receipt) = workers.receipts.try_recv() {
            engine.state.notifications.remove(&receipt.id);
            let failed = matches!(
                receipt.outcome,
                crate::policy::Outcome::Failed | crate::policy::Outcome::Uncertain
            );
            if receipt.alarm && failed && engine.state.alarm.attempts >= config.alarm.attempts {
                alarm_alerts.push(receipt.pick.clone());
            }
            if failed {
                if action_failures.len() < 128 || action_failures.contains_key(&receipt.pick.action)
                {
                    action_failures.insert(
                        receipt.pick.action.clone(),
                        json!({"detail":receipt.detail,
                        "boot_ms":now.boot_ms,"action_id":receipt.id}),
                    );
                }
            } else {
                action_failures.remove(&receipt.pick.action);
            }
            audit_records.push(engine.receipt(receipt));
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
                if reset["shutdown_retry"] == "confirmed" {
                    engine.request_shutdown_retry("operator retry", false);
                    audit_records
                        .push(json!({"event":"shutdown_retry_requested","severity":"warning"}));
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
        let mut decision = if profile.telemetry {
            engine.step(current.clone(), now)
        } else {
            engine.advance_shutdown(now.boot_ms)
        };
        decision.effects.extend(early_notifications);
        for pick in alarm_alerts {
            engine.notify_actions(&config.alarm.notify, &pick, now.boot_ms, &mut decision);
        }
        if state_alert {
            engine.operational_alert("safety_state_uncertain", now.boot_ms, &mut decision);
            state_alert = false;
        }
        health.telemetry(current.power().is_some(), now.boot_ms);
        for check in health.completed(now.boot_ms) {
            let name = check.name;
            crate::incidents::observe(
                &mut engine.state.protection_incidents,
                name,
                check.problem.as_deref(),
                now.boot_ms,
            );
            if check.problem.is_none() && check.elapsed_ms > config.shutdown.request_timeout_ms {
                audit_records.push(json!({"event":"capability_check_slow","capability":name,
                    "elapsed_ms":check.elapsed_ms,"severity":"warning"}));
            }
            if !check.changed {
                continue;
            }
            if let Some(problem) = check.problem {
                unavailable.insert(name);
                audit_records.push(json!({"event":"capability_unavailable","capability":name,
                    "detail":problem,"elapsed_ms":check.elapsed_ms,"severity":"warning"}));
            } else {
                audit_records.push(
                    json!({"event":"capability_available","capability":name,"severity":"info"}),
                );
                // A waiting shutdown retries at once. Only the notification waits.
                if unavailable.remove(name) && name == "host_shutdown" {
                    engine.request_shutdown_retry("broker authorization restored", false);
                }
            }
        }
        let outage = engine.state.last_power == Some(crate::nut::Power::Battery)
            || engine.state.committed
            || engine.state.preparation.is_some();
        let mut protection_notices = BTreeMap::new();
        for notice in crate::incidents::advance(
            &mut engine.state.protection_incidents,
            &config.protection_alerts,
            now.boot_ms,
            outage,
        ) {
            use crate::incidents::Kind;
            audit_records.push(
                json!({"event":"protection_incident","incident_notice":&notice,
                "severity":if notice.kind == Kind::Restored {"info"} else {"critical"}}),
            );
            let name = notice.capability.as_str();
            match notice.kind {
                Kind::Restored => engine.lifecycle_alert(
                    "protection_restored",
                    Some(name),
                    now.boot_ms,
                    &mut decision,
                ),
                // A separate rule, so an earlier alert's cooldown cannot hide it.
                Kind::Outage => engine.operational_alert(
                    &format!("{name}_unavailable:outage"),
                    now.boot_ms,
                    &mut decision,
                ),
                _ => engine.operational_alert(
                    &format!("{name}_unavailable"),
                    now.boot_ms,
                    &mut decision,
                ),
            }
            protection_notices.insert(notice.capability.clone(), notice);
        }
        if !engine.state.startup_notified
            && (current.power().is_some()
                || now.boot_ms.saturating_sub(timestamp.boot_ms) >= 10_000)
        {
            engine.state.startup_notified = true;
            engine.lifecycle_alert("guardian_startup", None, now.boot_ms, &mut decision);
            if engine.state.startup_after_commitment {
                engine.lifecycle_alert(
                    "startup_after_commitment",
                    None,
                    now.boot_ms,
                    &mut decision,
                );
            }
        }
        let lifecycle: Vec<_> = audit_records
            .iter()
            .chain(&decision.audit)
            .filter_map(|record| {
                let event = record["event"].as_str()?;
                matches!(event, "preparation_started" | "shutdown_committed").then(|| {
                    (
                        event.to_owned(),
                        record["rule"].as_str().unwrap_or("policy").to_owned(),
                    )
                })
            })
            .collect();
        for (event, reason) in lifecycle {
            engine.lifecycle_alert(&event, Some(&reason), now.boot_ms, &mut decision);
        }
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
            let mut context = effect_context(&config, &engine.state, &current, now);
            context["protection"] = health.json()["host_shutdown"].clone();
            context["host_recovery"] = json!(config.host_recovery);
            context["previous_boot_evidence"] = json!(engine.state.previous_boot);
            context["protection_notices"] = json!(protection_notices);
            // Messages stay short, so the evidence behind them is kept here.
            if decision
                .effects
                .iter()
                .any(|effect| matches!(effect.kind, EffectKind::Notify))
            {
                audit_records.push(json!({"event":"notification_evidence","severity":"info",
                    "context":&context}));
            }
            Arc::new(context)
        };
        decision.effects.retain(|effect| {
            if matches!(effect.kind, EffectKind::Notify) {
                queue_notification(
                    &config,
                    &mut engine.state,
                    effect,
                    &context,
                    now.boot_ms,
                    &mut audit_records,
                );
                false
            } else {
                true
            }
        });
        // Record attempted shutdown on boot-local tmpfs before hand-off. The
        // durable mailbox never synchronizes on this thread.
        persist_checkpoint(
            &mut engine.state,
            &checkpoint,
            &journal,
            &store,
            &mut last_state,
            &mut audit_records,
        );
        decision
            .effects
            .sort_by_key(|effect| !matches!(effect.kind, EffectKind::Shutdown { .. }));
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
        let mut jobs =
            pending_notifications(&config, &mut engine.state, now.boot_ms, &mut audit_records);
        jobs.retain(|job| {
            let provider = config.notification_channel(&job.effect.pick.action);
            if health.is_available(provider.name()) {
                return true;
            }
            if let Some(item) = engine.state.notifications.get_mut(&job.effect.id) {
                item.in_flight = false;
                if item.retry_after_ms == 0 {
                    audit_records.push(notification_record(
                        "notification_deferred",
                        &job.effect.id,
                        &job.effect.pick,
                        "provider prerequisites unavailable",
                    ));
                }
                item.retry_after_ms = now.boot_ms.saturating_add(5000);
            }
            false
        });
        if !jobs.is_empty() {
            persist_checkpoint(
                &mut engine.state,
                &checkpoint,
                &journal,
                &store,
                &mut last_state,
                &mut audit_records,
            );
        }
        for job in jobs {
            let id = job.effect.id.clone();
            if let Err(job) = workers.dispatch(job) {
                if let Some(item) = engine.state.notifications.get_mut(&id) {
                    item.in_flight = false;
                    item.retry_after_ms = now.boot_ms.saturating_add(5000);
                }
                audit_records.push(notification_record(
                    "notification_deferred",
                    &id,
                    &job.effect.pick,
                    "provider queue unavailable; retained until deadline",
                ));
            } else {
                let pick = &engine.state.notifications[&id].pick;
                audit_records.push(notification_record(
                    "notification_dispatched",
                    &id,
                    pick,
                    "handed to provider worker",
                ));
            }
        }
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
        status["capabilities"] = health.json();
        status["action_failures"] = json!(action_failures);
        status["protection"] = json!({"host_shutdown_requested":profile.host_shutdown,
            "host_shutdown_unavailable":health.host_unavailable(),
            "outstanding_failure":engine.state.phase==Phase::ShutdownFailed ||
                engine.state.shutdown_execution.as_ref().is_some_and(|item|item.progress_unconfirmed),
            "state_uncertain":engine.state.uncertain_start});
        watchdog.send(if engine.state.phase == Phase::ShutdownFailed {
            "STATUS=Monitoring active; committed host shutdown failed"
        } else if engine
            .state
            .shutdown_execution
            .as_ref()
            .is_some_and(|item| item.progress_unconfirmed)
        {
            "STATUS=Monitoring active; accepted shutdown has not progressed"
        } else if health.host_unavailable() {
            "STATUS=Monitoring active; requested host protection unavailable"
        } else if profile.host_shutdown != Execution::Live {
            "STATUS=Monitoring active; host protection not armed"
        } else {
            "STATUS=Monitoring active; host broker verified, see protection status"
        });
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

fn shutdown_notice(rule: &str) -> bool {
    rule.starts_with("lifecycle:shutdown_committed:")
        || rule.starts_with("shutdown_terminal_failure:")
        || rule.starts_with("shutdown_progress_unconfirmed:")
        || rule == "lifecycle:startup_after_commitment"
        || rule.starts_with("host_shutdown_unavailable")
        || rule.starts_with("lifecycle:low_battery:")
}
fn notification_record(event: &str, id: &str, pick: &crate::policy::Pick, detail: &str) -> Value {
    json!({"event":event,"action_id":id,"incident":pick.incident,"rule":pick.rule,
        "action":pick.action,"severity":pick.severity,"detail":detail})
}

fn queue_notification(
    config: &Config,
    state: &mut State,
    effect: &Effect,
    context: &Value,
    now: u64,
    records: &mut Vec<Value>,
) {
    let pick = &effect.pick;
    if config.notification_mode(&pick.action) != Execution::Live {
        records.push(notification_record(
            "notification_inactive",
            &effect.id,
            pick,
            "provider is disabled or simulated",
        ));
        return;
    }
    if state.notifications.values().any(|item| {
        item.pick.incident == pick.incident
            && item.pick.rule == pick.rule
            && item.pick.action == pick.action
            && item.pick.severity == pick.severity
    }) {
        records.push(notification_record(
            "notification_coalesced",
            &effect.id,
            pick,
            "matching pending delivery",
        ));
        return;
    }
    let provider = config.notification_channel(&pick.action);
    let critical = pick.severity == Severity::Critical;
    let reserved = shutdown_notice(&pick.rule);
    let occupied = state
        .notifications
        .values()
        .filter(|item| {
            config.notification_channel(&item.pick.action) == provider
                && (item.pick.severity == Severity::Critical) == critical
                && shutdown_notice(&item.pick.rule) == reserved
        })
        .count();
    if occupied
        >= if reserved {
            8
        } else if critical {
            16
        } else {
            32
        }
    {
        records.push(notification_record(
            "notification_rejected",
            &effect.id,
            pick,
            "provider outbox full",
        ));
        return;
    }
    state.notifications.insert(
        effect.id.clone(),
        PendingNotification {
            pick: pick.clone(),
            context: context.clone(),
            expires_ms: now.saturating_add(300_000),
            retry_after_ms: 0,
            in_flight: false,
        },
    );
}

fn pending_notifications(
    config: &Config,
    state: &mut State,
    now: u64,
    records: &mut Vec<Value>,
) -> Vec<Job> {
    state.notifications.retain(|id, item| {
        if item.in_flight {
            return true;
        }
        let stale = now >= item.expires_ms
            || config.notification_mode(&item.pick.action) != Execution::Live;
        if stale {
            records.push(notification_record(
                "notification_expired",
                id,
                &item.pick,
                "deadline elapsed or capability disabled",
            ));
        }
        !stale
    });
    let mut jobs = Vec::new();
    for (id, item) in &mut state.notifications {
        if !item.in_flight && now >= item.retry_after_ms {
            item.in_flight = true;
            jobs.push(Job {
                effect: Effect {
                    id: id.clone(),
                    pick: item.pick.clone(),
                    kind: EffectKind::Notify,
                },
                context: Arc::new(item.context.clone()),
            });
        }
    }
    jobs.sort_by_key(|job| {
        (
            !shutdown_notice(&job.effect.pick.rule),
            job.effect.pick.severity != Severity::Critical,
        )
    });
    jobs
}

fn persist_checkpoint(
    state: &mut State,
    primary: &Path,
    journal: &Path,
    store: &Option<Store>,
    last: &mut Vec<u8>,
    audit: &mut Vec<Value>,
) {
    let Ok(current) = serde_json::to_vec(state) else {
        return;
    };
    if current == *last {
        return;
    }
    state.generation = state.generation.saturating_add(1);
    let Ok(data) = serde_json::to_vec(state) else {
        return;
    };
    for path in [journal, primary] {
        if let Err(error) = atomic(path, &data, false) {
            audit.push(json!({"event":"checkpoint_write_failed","detail":error.to_string(),"severity":"critical"}));
        }
    }
    if let Some(store) = store.as_ref().filter(|store| !store.awaiting_initial()) {
        store.submit(state.generation, Arc::from(data.as_slice()));
    }
    *last = data;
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
    if config.shutdown_mode() == Mode::DryRun
        && matches!(job.effect.kind, EffectKind::Shutdown { .. })
    {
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
        "last_confirmed_power":state.last_power,
        "outage_elapsed_ms":state.outage_ms.map(|start| now.boot_ms.saturating_sub(start))})
}

pub fn snapshot(config: &Config, state: &State, current: &Sample, now: Clock) -> Value {
    json!({"version":env!("CARGO_PKG_VERSION"),"host":config.host,"ups":config.ups,"mode":config.mode,
        "boot_ms":now.boot_ms,"wall_ms":now.wall_ms,"shutdown_mode":config.shutdown_mode(),"sample":telemetry(config,current),
        "power":current.power(),"communication_healthy":current.power().is_some(),
        "phase":state.phase,"state":state,"recovery_countdowns":state.recovery_countdowns(config,now.boot_ms),
        "shutdown_countdown_ms":state.preparation.as_ref().and_then(|p|p.due_ms).map(|due|due.saturating_sub(now.boot_ms))})
}

pub fn reset(paths: &Paths, kind: &str, id: &str) -> Result<(), String> {
    if !nut::token(id)
        || !matches!(
            kind,
            "rule" | "workload" | "ownership" | "state_uncertainty" | "shutdown_retry"
        )
    {
        return Err("invalid reset identifier".into());
    }
    let status: Value = read_json(&paths.runtime.join("status.json")).map_err(|e| e.to_string())?;
    let key = if kind == "rule" { "rules" } else { "workloads" };
    if !matches!(kind, "state_uncertainty" | "shutdown_retry")
        && status["state"][key].get(id).is_none()
    {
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

pub fn observation_only(config: &Config) -> Result<(), String> {
    let requested = config.effective_profile();
    if requested.host_shutdown == Execution::Live || requested.ups_output == Execution::Live {
        return Err("observation installer refuses live host or UPS output control".into());
    }
    Ok(())
}

pub fn dry_only(config: &Config) -> Result<(), String> {
    let profile = config.effective_profile();
    if config.mode != Mode::DryRun
        || config.shutdown.arm
        || config.alarm.enabled
        || [
            profile.host_shutdown,
            profile.ups_output,
            profile.beeper,
            profile.notifications,
            profile.pushover,
            profile.email,
            profile.exec,
            profile.mitigation,
            profile.recovery,
            profile.preparation,
        ]
        .contains(&Execution::Live)
    {
        return Err("initial installer accepts dry_run, unarmed shutdown and unmanaged beeper settings only".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_outbox_preserves_pending_and_does_not_resubmit_in_flight() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        config.actions.insert(
            "page".into(),
            crate::config::Action::Notify {
                command: crate::config::Command {
                    argv: vec!["/usr/bin/true".into()],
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
        let mut state = State::new("boot".into());
        let mut records = Vec::new();
        let effect = |id: &str| Effect {
            id: id.into(),
            kind: EffectKind::Notify,
            pick: crate::policy::Pick {
                incident: "incident".into(),
                rule: id.into(),
                action: "page".into(),
                severity: Severity::Critical,
            },
        };
        for id in ["pending", "ambiguous"] {
            queue_notification(
                &config,
                &mut state,
                &effect(id),
                &Value::Null,
                1,
                &mut records,
            );
        }
        state.notifications.get_mut("ambiguous").unwrap().in_flight = true;
        let mut restored: State =
            serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
        restored.restore("boot".into(), 2);
        let jobs = pending_notifications(&config, &mut restored, 2, &mut records);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].effect.id, "pending");
        restored.restore("new-boot".into(), 0);
        assert!(restored.notifications.is_empty());
    }

    #[test]
    fn saturated_provider_outbox_does_not_evict_other_provider() {
        let mut config: Config =
            toml::from_str(include_str!("../tests/fixtures/policy.toml")).unwrap();
        for channel in ["email", "pushover"] {
            config.actions.insert(
                channel.into(),
                crate::config::Action::Notify {
                    command: crate::config::Command {
                        argv: vec!["/fixture/notify.py".into(), channel.into()],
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
        let mut state = State::new("boot".into());
        let mut records = Vec::new();
        for number in 0..21 {
            let channel = if number == 20 { "email" } else { "pushover" };
            let effect = Effect {
                id: number.to_string(),
                kind: EffectKind::Notify,
                pick: crate::policy::Pick {
                    incident: number.to_string(),
                    rule: "fixture".into(),
                    action: channel.into(),
                    severity: Severity::Critical,
                },
            };
            queue_notification(&config, &mut state, &effect, &Value::Null, 1, &mut records);
        }
        assert_eq!(state.notifications.len(), 17);
        assert_eq!(
            records
                .iter()
                .filter(|row| row["event"] == "notification_rejected")
                .count(),
            4
        );
        assert!(state
            .notifications
            .values()
            .any(|item| item.pick.action == "email"));
    }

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
