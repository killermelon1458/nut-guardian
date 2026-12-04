// Adversarial executor tests. Injected as a child of `execute`.
// Commands are harmless shell snippets under /bin/sh; no production helper is used.
use super::*;
use crate::config::{Hook, Mode};
use crate::policy::Pick;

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

fn alive(marker: &str) -> bool {
    Process::new("/usr/bin/pgrep")
        .args(["-f", marker])
        .stdout(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn kill(marker: &str) {
    let _ = Process::new("/usr/bin/pkill").args(["-KILL", "-f", marker]).status();
}

fn pick(action: &str) -> Pick {
    Pick {
        incident: "audit".into(),
        rule: "audit".into(),
        action: action.into(),
        severity: Severity::Warning,
    }
}

fn base_config(mode: Mode) -> Config {
    let mut config: Config = toml::from_str(include_str!("../../config/obtuse.toml")).unwrap();
    config.mode = mode;
    config.shutdown.arm = false;
    config
}

fn add_hook(config: &mut Config, name: &str, workload: &str, script: &str, timeout_ms: u64) {
    config.hooks.insert(
        name.into(),
        Hook {
            command: shell(script, timeout_ms),
            workload: workload.into(),
            critical: false,
            order: 0,
            parallel_group: None,
            failure: HookFailure::Continue,
        },
    );
}

const CHANGED: &str = r#"printf '{"version":1,"outcome":"changed"}'"#;

#[test]
fn audit_guarantee_hook_timeout_kills_term_ignoring_tree() {
    let marker = "sleep 41.0101";
    let script = format!("trap '' TERM; ({marker}) & ({marker}) & wait");
    let start = Instant::now();
    let (outcome, _) = execute(&shell(&script, 200), &Value::Null, true, None, None);
    let elapsed = start.elapsed();
    thread::sleep(Duration::from_millis(100));
    let survivors = alive(marker);
    kill(marker);
    println!("AUDIT hang: outcome={outcome:?} elapsed={elapsed:?} survivors={survivors}");
    assert_eq!(outcome, Outcome::Uncertain);
    assert!(elapsed < Duration::from_millis(400));
    assert!(!survivors);
}

#[test]
fn audit_characterize_new_session_descendant_escapes_cancellation() {
    let marker = "sleep 42.0202";
    let script = format!("/usr/bin/setsid {marker} </dev/null >/dev/null 2>&1 & {CHANGED}");
    let (outcome, _) = execute(&shell(&script, 1000), &Value::Null, true, None, None);
    thread::sleep(Duration::from_millis(150));
    let survivor = alive(marker);
    kill(marker);
    println!("AUDIT setsid escape: outcome={outcome:?} descendant survived={survivor}");
    assert!(survivor, "documented limitation: other-session descendants survive");
}

#[test]
fn audit_guarantee_stdout_holding_grandchild_is_reaped_after_leader_exit() {
    let marker = "sleep 43.0303";
    let script = format!("({marker}) & {CHANGED}");
    let start = Instant::now();
    let (outcome, _) = execute(&shell(&script, 5000), &Value::Null, true, None, None);
    let elapsed = start.elapsed();
    thread::sleep(Duration::from_millis(100));
    let survivor = alive(marker);
    kill(marker);
    println!("AUDIT grandchild: outcome={outcome:?} elapsed={elapsed:?} survivor={survivor}");
    assert_eq!(outcome, Outcome::Changed);
    assert!(elapsed < Duration::from_millis(1000));
    assert!(!survivor);
}

#[test]
fn audit_guarantee_output_flood_is_bounded() {
    let start = Instant::now();
    let (outcome, detail) = execute(&shell("exec /usr/bin/yes", 10_000), &Value::Null, true, None, None);
    let elapsed = start.elapsed();
    println!("AUDIT flood: {outcome:?} {detail} after {elapsed:?}");
    assert_eq!(outcome, Outcome::Uncertain);
    assert!(elapsed < Duration::from_millis(500));
}

#[test]
fn audit_guarantee_hook_ignoring_large_stdin_is_bounded() {
    let payload = json!({"pad": "x".repeat(120 * 1024)});
    let start = Instant::now();
    let (outcome, _) = execute(&shell("exec sleep 5", 300), &payload, true, None, None);
    assert_eq!(outcome, Outcome::Uncertain);
    assert!(start.elapsed() < Duration::from_millis(600));
}

#[test]
fn audit_guarantee_cancellation_flag_stops_running_hook() {
    let flag = AtomicBool::new(false);
    let start = Instant::now();
    let outcome = thread::scope(|scope| {
        let handle = scope.spawn(|| execute(&shell("exec sleep 44.0404", 10_000), &Value::Null, true, None, Some(&flag)));
        thread::sleep(Duration::from_millis(200));
        flag.store(true, Ordering::Release);
        handle.join().unwrap().0
    });
    assert_eq!(outcome, Outcome::Uncertain);
    assert!(start.elapsed() < Duration::from_millis(500));
    assert!(!alive("sleep 44.0404"));
}

fn hook_job(name: &str, recovery: bool) -> Job {
    Job {
        effect: Effect {
            id: format!("id-{name}"),
            pick: pick(name),
            kind: EffectKind::Hook { hook: name.into(), recovery },
        },
        context: Arc::new(json!({"boot_ms": crate::runtime::clock().boot_ms})),
    }
}

/// C7. A slow mitigation for one workload delays mitigation of an unrelated
/// workload: the protection queue has a single worker thread.
#[test]
fn audit_guarantee_independent_mitigations_are_not_serialized() {
    let mut config = base_config(Mode::HostShutdown);
    add_hook(&mut config, "slow", "workload_a", &format!("sleep 2; {CHANGED}"), 3000);
    add_hook(&mut config, "fast", "workload_b", CHANGED, 3000);
    let workers = Workers::new(Arc::new(config)).unwrap();
    let start = Instant::now();
    workers.dispatch(hook_job("slow", false)).map_err(|_| ()).unwrap();
    workers.dispatch(hook_job("fast", false)).map_err(|_| ()).unwrap();
    let mut fast_latency = None;
    while start.elapsed() < Duration::from_secs(5) {
        if let Ok(receipt) = workers.receipts.recv_timeout(Duration::from_millis(50)) {
            if receipt.id == "id-fast" {
                fast_latency = Some(start.elapsed());
                break;
            }
        }
    }
    println!("AUDIT C7 unrelated workload mitigation latency behind a 2 s hook: {fast_latency:?}");
    assert!(fast_latency.is_some_and(|t| t < Duration::from_millis(500)));
}

/// Slow notifications must not delay mitigation.
#[test]
fn audit_guarantee_slow_notification_does_not_delay_mitigation() {
    let mut config = base_config(Mode::HostShutdown);
    config.actions.insert(
        "slow_notify".into(),
        Action::Notify { command: shell("sleep 3", 5000), template: String::new(), retries: 0 },
    );
    add_hook(&mut config, "fast", "workload_b", CHANGED, 3000);
    let workers = Workers::new(Arc::new(config)).unwrap();
    let start = Instant::now();
    let notify = Job {
        effect: Effect { id: "n".into(), pick: pick("slow_notify"), kind: EffectKind::Notify },
        context: Arc::new(Value::Null),
    };
    workers.dispatch(notify).map_err(|_| ()).unwrap();
    workers.dispatch(hook_job("fast", false)).map_err(|_| ()).unwrap();
    let mut latency = None;
    while start.elapsed() < Duration::from_secs(5) {
        if let Ok(receipt) = workers.receipts.recv_timeout(Duration::from_millis(50)) {
            if receipt.id == "id-fast" {
                latency = Some(start.elapsed());
                break;
            }
        }
    }
    assert!(latency.is_some_and(|t| t < Duration::from_millis(500)));
}

/// Notification back-off sleeps occupy the shared side worker; generic exec
/// actions queue behind them.
#[test]
fn audit_characterize_notification_backoff_delays_exec_actions() {
    let mut config = base_config(Mode::HostShutdown);
    config.actions.insert(
        "failing_notify".into(),
        Action::Notify { command: shell("exit 1", 100), template: String::new(), retries: 3 },
    );
    config.actions.insert("exec".into(), Action::Exec { command: shell("true", 1000) });
    let workers = Workers::new(Arc::new(config)).unwrap();
    let start = Instant::now();
    for (id, action, kind) in [("n", "failing_notify", EffectKind::Notify), ("e", "exec", EffectKind::Exec)] {
        workers
            .dispatch(Job { effect: Effect { id: id.into(), pick: pick(action), kind }, context: Arc::new(Value::Null) })
            .map_err(|_| ())
            .unwrap();
    }
    let mut exec_latency = None;
    while start.elapsed() < Duration::from_secs(12) {
        if let Ok(receipt) = workers.receipts.recv_timeout(Duration::from_millis(50)) {
            if receipt.id == "e" {
                exec_latency = Some(start.elapsed());
                break;
            }
        }
    }
    println!("AUDIT exec latency behind one failing notification with retries=3: {exec_latency:?}");
    assert!(exec_latency.is_some_and(|t| t >= Duration::from_secs(7)));
}

/// Dry-run enforcement for every effect path. A marker file is touched by any
/// command that actually runs.
#[test]
fn audit_guarantee_dry_run_spawns_no_effect_command() {
    let dir = std::env::temp_dir().join(format!("guardian-audit-dry-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let touch = |name: &str| format!("/usr/bin/touch {}/{name}; {CHANGED}", dir.display());
    let mut config = base_config(Mode::DryRun);
    add_hook(&mut config, "mitigate", "w1", &touch("mitigate"), 1000);
    add_hook(&mut config, "recover", "w2", &touch("recover"), 1000);
    add_hook(&mut config, "prepare", "w3", &touch("prepare"), 1000);
    config.actions.insert("exec".into(), Action::Exec { command: shell(&touch("exec"), 1000) });
    config.actions.insert(
        "notify".into(),
        Action::Notify { command: shell(&touch("notify"), 1000), template: String::new(), retries: 0 },
    );
    let config = Arc::new(config);
    let locks: HookLocks = config.hooks.values().map(|h| (h.workload.clone(), Mutex::new(()))).collect();
    let ctx = Arc::new(json!({"boot_ms": crate::runtime::clock().boot_ms}));
    let job = |id: &str, action: &str, kind| Job { effect: Effect { id: id.into(), pick: pick(action), kind }, context: ctx.clone() };
    let mut outcomes = vec![];
    for (name, kind) in [
        ("mitigate", EffectKind::Hook { hook: "mitigate".into(), recovery: false }),
        ("recover", EffectKind::Hook { hook: "recover".into(), recovery: true }),
        ("exec", EffectKind::Exec),
        ("beeper", EffectKind::Beeper(crate::nut::Beeper::Mute)),
        ("notify", EffectKind::Notify),
    ] {
        let receipts = run(&config, job(name, name, kind), None, &locks);
        outcomes.push((name, receipts[0].outcome));
    }
    let prep = job("p", "prepare", EffectKind::Preparation { hooks: vec![("prepare".into(), "p1".into())], deadline_ms: u64::MAX });
    preparation(&config, &prep, &[("prepare".into(), "p1".into())], u64::MAX, None, &locks, |r| outcomes.push(("prepare", r.outcome)));
    let shutdown_receipt = shutdown(&config, Effect { id: "s".into(), pick: pick("graceful"), kind: EffectKind::Shutdown { emergency: true } });
    outcomes.push(("shutdown", shutdown_receipt.outcome));
    let spawned: Vec<_> = ["mitigate", "recover", "prepare", "exec", "notify"]
        .into_iter()
        .filter(|name| dir.join(name).exists())
        .collect();
    fs::remove_dir_all(&dir).unwrap();
    println!("AUDIT dry-run outcomes {outcomes:?}; commands that really ran: {spawned:?}");
    assert_eq!(spawned, vec!["notify"], "only notify (documented) may spawn in dry_run");
}

/// Non-critical preparation hooks are bounded by the system preparation window
/// and critical ones by the absolute deadline, even if they hang.
#[test]
fn audit_guarantee_preparation_hooks_respect_deadline() {
    let mut config = base_config(Mode::HostShutdown);
    config.shutdown.preparation_secs = 1;
    add_hook(&mut config, "hang", "w1", "exec sleep 45.0505", 120_000);
    let config = Arc::new(config);
    let locks: HookLocks = config.hooks.values().map(|h| (h.workload.clone(), Mutex::new(()))).collect();
    let now = crate::runtime::clock().boot_ms;
    let job = Job {
        effect: Effect { id: "p".into(), pick: pick("prepare"), kind: EffectKind::Preparation { hooks: vec![], deadline_ms: now + 60_000 } },
        context: Arc::new(json!({"boot_ms": now})),
    };
    let start = Instant::now();
    let mut outcome = None;
    preparation(&config, &job, &[("hang".into(), "h1".into())], now + 60_000, None, &locks, |r| outcome = Some(r.outcome));
    let elapsed = start.elapsed();
    println!("AUDIT preparation hang: {outcome:?} after {elapsed:?} (window 1 s, hook timeout 120 s)");
    assert!(elapsed < Duration::from_millis(1500));
    assert!(!alive("sleep 45.0505"));
}
