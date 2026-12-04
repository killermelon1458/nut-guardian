// NUT Guardian 0.2.0 re-audit: executor isolation tests. Child module of `execute`.
// Only harmless /bin/sh snippets run. Live shutdown attempts are refused by
// validate_live_paths before any command is built (no nut-guardian account, no broker files).
use super::*;
use crate::config::{Hook, Mode};
use crate::policy::Pick;

fn shell(script: &str, timeout_ms: u64) -> Command {
    Command { argv: vec!["/bin/sh".into(), "-c".into(), script.into()], timeout_ms, cwd: None, env: Default::default(), uid: None, gid: None }
}

fn pick(action: &str) -> Pick {
    Pick { incident: "reaudit".into(), rule: "reaudit".into(), action: action.into(), severity: Severity::Warning }
}

fn base_config(mode: Mode) -> Config {
    let mut config: Config = toml::from_str(include_str!("../../config/obtuse.toml")).unwrap();
    config.mode = mode;
    config.shutdown.arm = false;
    config
}

fn add_hook(config: &mut Config, name: &str, workload: &str, script: &str, timeout_ms: u64) {
    config.hooks.insert(name.into(), Hook {
        command: shell(script, timeout_ms),
        workload: workload.into(),
        critical: false,
        order: 0,
        parallel_group: None,
        failure: HookFailure::Continue,
    });
}

const CHANGED: &str = r#"printf '{"version":1,"outcome":"changed"}'"#;

fn hook_job(name: &str, id: &str, recovery: bool) -> Job {
    Job {
        effect: Effect { id: id.into(), pick: pick(name), kind: EffectKind::Hook { hook: name.into(), recovery } },
        context: Arc::new(json!({"boot_ms": crate::runtime::clock().boot_ms})),
    }
}

fn wait_for(workers: &Workers, id: &str, limit: Duration) -> Option<(Duration, Outcome)> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Ok(receipt) = workers.receipts.recv_timeout(Duration::from_millis(20)) {
            if receipt.id == id {
                return Some((start.elapsed(), receipt.outcome));
            }
        }
    }
    None
}

/// Residual F-08: with every hook worker occupied by hung hooks of other workloads,
/// an unrelated workload's mitigation waits for a worker. Default hook_workers = 2.
#[test]
fn reaudit_guarantee_unrelated_mitigation_not_blocked_when_hung_workloads_reach_worker_count() {
    let mut config = base_config(Mode::HostShutdown);
    assert_eq!(config.hook_workers, 2, "default pool size");
    add_hook(&mut config, "hang_a", "a", "sleep 3", 3000);
    add_hook(&mut config, "hang_b", "b", "sleep 3", 3000);
    add_hook(&mut config, "fast_c", "c", CHANGED, 3000);
    let workers = Workers::new(Arc::new(config)).unwrap();
    workers.dispatch(hook_job("hang_a", "a1", false)).map_err(|_| ()).unwrap();
    workers.dispatch(hook_job("hang_b", "b1", false)).map_err(|_| ()).unwrap();
    thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    workers.dispatch(hook_job("fast_c", "c1", false)).map_err(|_| ()).unwrap();
    let result = wait_for(&workers, "c1", Duration::from_secs(6)).map(|(_, o)| (start.elapsed(), o));
    println!("REAUDIT F-08 residual: workload c mitigation latency with 2 hung workloads and hook_workers=2: {result:?}");
    assert!(result.is_some_and(|(t, _)| t < Duration::from_millis(500)));
}

/// Queue saturation: the shared hook queue holds 16 waiting jobs across all workloads.
#[test]
fn reaudit_characterize_hook_queue_saturation_rejects_other_workloads() {
    let mut config = base_config(Mode::HostShutdown);
    config.hook_workers = 1;
    add_hook(&mut config, "hang", "a", "sleep 2", 2000);
    for i in 0..20 {
        add_hook(&mut config, &format!("h{i}"), &format!("w{i}"), CHANGED, 1000);
    }
    let workers = Workers::new(Arc::new(config)).unwrap();
    workers.dispatch(hook_job("hang", "hang", false)).map_err(|_| ()).unwrap();
    thread::sleep(Duration::from_millis(100));
    let mut rejected = vec![];
    for i in 0..20 {
        if workers.dispatch(hook_job(&format!("h{i}"), &format!("h{i}"), false)).is_err() {
            rejected.push(i);
        }
    }
    println!("REAUDIT hook queue: with 1 busy worker, jobs for distinct workloads rejected (queue full): {rejected:?}");
    assert_eq!(rejected.len(), 4);
}

/// Emergency shutdown hand-off is independent of saturated hook, preparation, notification and command lanes.
#[test]
fn reaudit_guarantee_shutdown_lane_independent_of_all_saturated_lanes() {
    let mut config = base_config(Mode::HostShutdown);
    config.shutdown.arm = true; // authorization is still absent on this host: refused before any command
    add_hook(&mut config, "hang_a", "a", "sleep 3", 3000);
    add_hook(&mut config, "hang_b", "b", "sleep 3", 3000);
    add_hook(&mut config, "prep", "p", "sleep 3", 3000);
    config.actions.insert("slow_notify".into(), Action::Notify { command: shell("sleep 3", 3000), template: String::new(), retries: 0 });
    config.actions.insert("slow_exec".into(), Action::Exec { command: shell("sleep 3", 3000) });
    let workers = Workers::new(Arc::new(config.clone())).unwrap();
    workers.abort_preparation.store(false, Ordering::Release);
    workers.dispatch(hook_job("hang_a", "a1", false)).map_err(|_| ()).unwrap();
    workers.dispatch(hook_job("hang_b", "b1", false)).map_err(|_| ()).unwrap();
    for i in 0..3 {
        let _ = workers.dispatch(Job { effect: Effect { id: format!("n{i}"), pick: pick("slow_notify"), kind: EffectKind::Notify }, context: Arc::new(Value::Null) });
        let _ = workers.dispatch(Job { effect: Effect { id: format!("e{i}"), pick: pick("slow_exec"), kind: EffectKind::Exec }, context: Arc::new(Value::Null) });
    }
    let _ = workers.dispatch(Job {
        effect: Effect { id: "prep".into(), pick: pick("prepare"), kind: EffectKind::Preparation { hooks: vec![("prep".into(), "prep-1".into())], deadline_ms: crate::runtime::clock().boot_ms + 3000 } },
        context: Arc::new(json!({"boot_ms": crate::runtime::clock().boot_ms})),
    });
    thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    workers.dispatch(Job { effect: Effect { id: "sd".into(), pick: pick("emergency"), kind: EffectKind::Shutdown { emergency: true } }, context: Arc::new(Value::Null) }).map_err(|_| ()).unwrap();
    let result = wait_for(&workers, "sd", Duration::from_secs(5)).map(|(_, o)| (start.elapsed(), o));
    println!("REAUDIT emergency shutdown receipt with all other lanes busy: {result:?} (Failed = refused for absent broker authorization)");
    assert!(result.is_some_and(|(t, o)| t < Duration::from_millis(500) && o == Outcome::Failed));
}

/// The broker refuses when authorization artifacts are absent, without spawning anything,
/// and dry run is simulated. Uses the real shutdown() entry point.
#[test]
fn reaudit_guarantee_live_shutdown_refused_without_dedicated_identity_and_root_artifacts() {
    let mut config = base_config(Mode::HostShutdown);
    config.shutdown.arm = true;
    let effect = Effect { id: "x".into(), pick: pick("graceful"), kind: EffectKind::Shutdown { emergency: false } };
    let start = Instant::now();
    let receipt = shutdown(&config, effect.clone());
    println!("REAUDIT live shutdown on this host: {:?} '{}' in {:?}", receipt.outcome, receipt.detail, start.elapsed());
    assert_eq!(receipt.outcome, Outcome::Failed);
    assert!(validate_live_paths(&config).is_err());
    config.mode = Mode::NutManaged;
    assert_eq!(validate_live_paths(&config), Err("NUT-managed broker is unavailable"));
    config.mode = Mode::DryRun;
    config.shutdown.arm = false;
    assert_eq!(shutdown(&config, effect).outcome, Outcome::Simulated);
}

/// The host-deployment preflight passes --detail to pkcheck as the unprivileged service user.
/// polkit refuses details from non-root callers, so the probe cannot succeed for any
/// correctly configured rule. Demonstrated with the exact argv shape against this host's polkitd
/// (a read-only authorization query for the caller's own process; no prompt, no unit started).
#[test]
fn reaudit_guarantee_host_deployment_preflight_can_succeed_for_unprivileged_caller() {
    if geteuid().is_root() {
        return;
    }
    let me = std::process::id().to_string();
    let output = Process::new("/usr/bin/pkcheck")
        .args(["--action-id", "org.freedesktop.systemd1.manage-units", "--process", &me,
               "--detail", "unit", "nut-guardian-host-poweroff.service", "--detail", "verb", "start"])
        .output()
        .expect("pkcheck present");
    let text = String::from_utf8_lossy(&output.stderr).to_string() + &String::from_utf8_lossy(&output.stdout);
    let refused_for_details = text.contains("pass details");
    println!("REAUDIT pkcheck --detail as uid {}: exit {:?}; refused because details are root-only: {refused_for_details}; {}",
        geteuid(), output.status.code(), text.trim());
    assert!(!refused_for_details, "preflight can never grant authorization to the dedicated unprivileged account");
}

/// Replacement for audit_characterize_notification_backoff_delays_exec_actions: exec and
/// notification lanes are independent, and a failing notification still backs off without
/// blocking a second, healthy notification for longer than its own retries.
#[test]
fn reaudit_replacement_exec_lane_independent_of_notification_backoff() {
    let mut config = base_config(Mode::HostShutdown);
    config.actions.insert("failing".into(), Action::Notify { command: shell("exit 1", 100), template: String::new(), retries: 3 });
    config.actions.insert("ok".into(), Action::Notify { command: shell("true", 1000), template: String::new(), retries: 0 });
    config.actions.insert("exec".into(), Action::Exec { command: shell("true", 1000) });
    let workers = Workers::new(Arc::new(config)).unwrap();
    let start = Instant::now();
    for (id, action, kind) in [("n", "failing", EffectKind::Notify), ("ok", "ok", EffectKind::Notify), ("e", "exec", EffectKind::Exec)] {
        workers.dispatch(Job { effect: Effect { id: id.into(), pick: pick(action), kind }, context: Arc::new(Value::Null) }).map_err(|_| ()).unwrap();
    }
    let mut seen = BTreeMap::new();
    while start.elapsed() < Duration::from_secs(12) && seen.len() < 3 {
        if let Ok(receipt) = workers.receipts.recv_timeout(Duration::from_millis(20)) {
            seen.insert(receipt.id.clone(), start.elapsed());
        }
    }
    println!("REAUDIT lane latencies: {seen:?}");
    assert!(seen.get("e").is_some_and(|t| *t < Duration::from_millis(500)), "exec independent of notification back-off");
    // Characterization: the healthy notification queues behind the failing one's ~7 s back-off.
    assert!(seen.get("ok").is_some_and(|t| *t >= Duration::from_secs(7)));
}

/// Notification lane saturation: a burst of failing notifications causes later critical
/// notifications (e.g. shutdown_terminal_failure) to be rejected as "worker queue full".
#[test]
fn reaudit_characterize_notification_queue_saturation_drops_later_alerts() {
    let mut config = base_config(Mode::HostShutdown);
    config.actions.insert("slow".into(), Action::Notify { command: shell("exit 1", 100), template: String::new(), retries: 2 });
    let workers = Workers::new(Arc::new(config)).unwrap();
    let mut rejected = 0;
    for i in 0..20 {
        if workers.dispatch(Job { effect: Effect { id: format!("n{i}"), pick: pick("slow"), kind: EffectKind::Notify }, context: Arc::new(Value::Null) }).is_err() {
            rejected += 1;
        }
    }
    println!("REAUDIT 20 notifications into the side lane: {rejected} rejected immediately");
    assert!(rejected >= 3);
}

/// F-15: a hook descendant that starts a new session survives per-action cancellation.
/// Additionally verify it survives into the *next* action of the same workload (ordering hazard).
#[test]
fn reaudit_characterize_detached_descendant_outlives_action_and_overlaps_next_hook() {
    let marker = format!("sleep 43.{}", std::process::id());
    let mut config = base_config(Mode::HostShutdown);
    add_hook(&mut config, "stop", "svc", &format!("/usr/bin/setsid {marker} </dev/null >/dev/null 2>&1 & {CHANGED}"), 2000);
    add_hook(&mut config, "start", "svc", CHANGED, 2000);
    let workers = Workers::new(Arc::new(config)).unwrap();
    workers.inhibit_recovery.store(false, Ordering::Release);
    workers.dispatch(hook_job("stop", "stop1", false)).map_err(|_| ()).unwrap();
    let first = wait_for(&workers, "stop1", Duration::from_secs(3));
    workers.dispatch(hook_job("start", "start1", true)).map_err(|_| ()).unwrap();
    let second = wait_for(&workers, "start1", Duration::from_secs(3));
    thread::sleep(Duration::from_millis(100));
    let survivor = Process::new("/usr/bin/pgrep").args(["-f", &marker]).stdout(Stdio::null()).status().is_ok_and(|s| s.success());
    let _ = Process::new("/usr/bin/pkill").args(["-KILL", "-f", &marker]).status();
    println!("REAUDIT F-15: stop={first:?} start={second:?}; detached descendant of 'stop' still running after 'start' completed: {survivor}");
    assert!(survivor);
}
