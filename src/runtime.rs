use crate::config::{Config, Mode, Severity, Trust};
use crate::execute::{self, Job, Workers};
use crate::logging::{self, Logger};
use crate::nut::{self, Client, Sample};
use crate::policy::{Clock, EffectKind, Engine, Phase, State};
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

fn create_private(path: &Path) -> io::Result<()> {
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

fn atomic(path: &Path, bytes: &[u8], durable: bool) -> io::Result<()> {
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

fn lock(path: &Path) -> io::Result<Flock<File>> {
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
    if nix::unistd::geteuid().is_root() {
        return Err("daemon must run unprivileged".into());
    }
    execute::validate_live_paths(&config)?;
    create_private(&paths.runtime).map_err(|e| format!("runtime directory: {e}"))?;
    let _running = lock(&paths.runtime.join("daemon.lock"))
        .map_err(|e| format!("another daemon or invalid runtime lock: {e}"))?;
    let state_dir = create_private(&paths.state);
    let _state = if state_dir.is_ok() {
        match lock(&paths.state.join("daemon.lock")) {
            Ok(lock) => Some(lock),
            Err(e) if e.raw_os_error() == Some(nix::libc::EAGAIN) => {
                return Err("state directory already in use".into())
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let can_write = _state.is_some();
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned();
    let state_file = paths.state.join("state.json");
    let timestamp = clock();
    let (mut state, error) = match read_json::<State>(&state_file) {
        Ok(state) if state.version == 1 && nut::token(&state.boot_id) => (state, None),
        result => {
            let corrupt = !matches!(&result,Err(e) if e.kind()==io::ErrorKind::NotFound);
            let mut state = State::new(boot.clone());
            state.uncertain_start = corrupt || !can_write;
            (
                state,
                if corrupt {
                    Some("state unavailable or corrupt; recovery ownership suppressed")
                } else {
                    None
                },
            )
        }
    };
    state.restore(boot, timestamp.boot_ms);
    let mut engine = Engine::new(&config, state);
    let mut log_settings = config.logging.clone();
    let log_error = if log_settings.telemetry || log_settings.events || log_settings.text {
        create_private(&paths.logs).err()
    } else {
        None
    };
    if log_error.is_some() {
        log_settings.telemetry = false;
        log_settings.events = false;
        log_settings.text = false;
    }
    let mut logger = Logger::new(&paths.logs, log_settings.clone()).map_err(|e| e.to_string())?;
    if let Some(error) = log_error {
        audit(
            &mut logger,
            json!({"event":"log_directory_unavailable","detail":error.to_string(),"severity":"warning"}),
            timestamp,
        );
    }
    if let Some(error) = error {
        audit(
            &mut logger,
            json!({"event":"state_unavailable","detail":error,"severity":"warning"}),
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
    let mut last_error = None;
    let mut last_sample = None;
    let mut last_logged = None;
    let mut last_health = None;
    let mut last_state_write_err = None;
    loop {
        let start = Instant::now();
        let sampled_at = clock().boot_ms;
        let boundary = engine
            .next_shutdown_boundary(sampled_at)
            .map(|deadline| (deadline, config.timeout_ms));
        let current = acquire(&mut client, config.retries, boundary);
        let now = clock();
        let mut audit_records = Vec::new();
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
        let healthy = current.power().is_some();
        if last_health != Some(healthy) {
            audit_records.push(json!({"event":if healthy {"communication_healthy"} else {"communication_degraded"},
                "severity":if healthy {Severity::Info} else {Severity::Warning},"detail":current.error}));
            last_health = Some(healthy);
        }
        let mitigating = decision.effects.iter().any(|effect| {
            matches!(
                effect.kind,
                EffectKind::Hook {
                    recovery: false,
                    ..
                }
            )
        });
        workers.inhibit_recovery.store(
            mitigating
                || engine.state.preparation.is_some()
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
        let encoded = serde_json::to_vec(&engine.state).map_err(|e| e.to_string())?;
        if encoded != last_state
            && last_state_write_err
                .is_none_or(|time: u64| now.boot_ms.saturating_sub(time) >= 60_000)
        {
            let result = if can_write {
                atomic(&state_file, &encoded, true)
            } else {
                Err(io::Error::other("state lock unavailable"))
            };
            match result {
                Ok(()) => {
                    last_state = encoded;
                    last_state_write_err = None;
                }
                Err(e) => {
                    last_state_write_err = Some(now.boot_ms);
                    audit_records.push(json!({"event":"state_write_failed","detail":e.to_string(),"severity":"critical"}));
                }
            }
        }
        // Shutdown is isolated from notification and hook queues. Its commitment
        // is saved where possible before requesting the distinct OS operation.
        decision
            .effects
            .sort_by_key(|effect| !matches!(effect.kind, EffectKind::Shutdown { .. }));
        for effect in decision.effects {
            audit_records.push(json!({"event":"action_dispatched","action_id":effect.id,"incident":effect.pick.incident,
                "rule":effect.pick.rule,"action":effect.pick.action,"severity":effect.pick.severity}));
            if matches!(effect.kind, EffectKind::Shutdown { .. }) {
                audit_records.push(engine.receipt(execute::shutdown(&config, effect)));
            } else if (!can_write || last_state_write_err.is_some())
                && matches!(effect.kind, EffectKind::Hook { recovery: true, .. })
            {
                for mut receipt in execute::rejected(
                    &config,
                    Job {
                        effect,
                        context: context.clone(),
                    },
                ) {
                    receipt.detail =
                        "recovery inhibited because durable state is unavailable".into();
                    audit_records.push(engine.receipt(receipt));
                }
            } else if let Err(job) = workers.dispatch(Job {
                effect,
                context: context.clone(),
            }) {
                for receipt in execute::rejected(&config, *job) {
                    audit_records.push(engine.receipt(receipt));
                }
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
        let status = snapshot(&config, &engine.state, &current, now);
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
        thread::sleep(wait);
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
    if !nut::token(id) || !matches!(kind, "rule" | "workload") {
        return Err("invalid reset identifier".into());
    }
    let status: Value = read_json(&paths.runtime.join("status.json")).map_err(|e| e.to_string())?;
    let key = if kind == "rule" { "rules" } else { "workloads" };
    if status["state"][key].get(id).is_none() {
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
