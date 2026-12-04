// NUT Guardian 0.3.0 targeted verification: dispatch lane tests. Child module of `execute`.
use super::*;
use crate::config::{Capabilities, Execution};
use std::time::Instant;

fn notify(argv: &[&str], timeout_ms: u64) -> Action {
    Action::Notify {
        command: Command {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            timeout_ms,
            cwd: None,
            env: Default::default(),
            uid: None,
            gid: None,
        },
        template: String::new(),
        retries: 0,
    }
}

fn job(id: &str, action: &str, severity: Severity) -> Job {
    Job {
        effect: Effect {
            id: id.into(),
            pick: Pick { incident: "r030".into(), rule: "r030".into(), action: action.into(), severity },
            kind: EffectKind::Notify,
        },
        context: Arc::new(Value::Null),
    }
}

/// Two critical channels (e.g. Pushover and e-mail) configured for the same alert: a hung first
/// provider must not delay the second channel's critical alert by its whole timeout.
#[test]
fn r030_guarantee_critical_channels_do_not_serialize_behind_a_hung_provider() {
    let mut config: Config = toml::from_str(include_str!("../../config/obtuse.toml")).unwrap();
    config.actions.insert("push".into(), notify(&["/usr/bin/sleep", "8"], 9_000));
    config.actions.insert("mail".into(), notify(&["/usr/bin/true"], 1_000));
    config.capabilities = Some(Capabilities { notifications: Execution::Live, ..Capabilities::default() });
    let workers = Workers::new(Arc::new(config)).unwrap();
    let start = Instant::now();
    assert!(workers.dispatch(job("1", "push", Severity::Critical)).is_ok());
    assert!(workers.dispatch(job("2", "mail", Severity::Critical)).is_ok());
    let mut mail_at = None;
    while start.elapsed() < Duration::from_secs(12) && mail_at.is_none() {
        if let Ok(receipt) = workers.receipts.recv_timeout(Duration::from_millis(100)) {
            if receipt.id == "2" {
                mail_at = Some(start.elapsed());
            }
        }
    }
    println!("R030 critical lane: second critical channel receipt after {mail_at:?} while first provider hangs 8 s");
    assert!(mail_at.is_some_and(|t| t < Duration::from_secs(2)), "critical channels serialized on one worker");
}

/// Critical lane capacity: one worker, queue 8. Count rejections when a hung provider holds it.
#[test]
fn r030_characterize_critical_lane_capacity_under_hung_provider() {
    let mut config: Config = toml::from_str(include_str!("../../config/obtuse.toml")).unwrap();
    config.actions.insert("push".into(), notify(&["/usr/bin/sleep", "3"], 4_000));
    config.capabilities = Some(Capabilities { notifications: Execution::Live, ..Capabilities::default() });
    let workers = Workers::new(Arc::new(config)).unwrap();
    let mut rejected = 0;
    for n in 0..12 {
        if workers.dispatch(job(&n.to_string(), "push", Severity::Critical)).is_err() {
            rejected += 1;
        }
    }
    println!("R030 critical lane: 12 critical alerts offered to a 3 s provider -> rejected {rejected}");
    assert!(rejected > 0);
}

/// Containment preflight depends on the per-user bus. Record what the predicate checks.
#[test]
fn r030_characterize_containment_predicate_inputs() {
    let bus = format!("/run/user/{}/bus", geteuid().as_raw());
    println!(
        "R030 containment_available()={} (bus {bus} exists={}, cgroup2={}, systemd-run={})",
        containment_available(),
        std::path::Path::new(&bus).exists(),
        std::path::Path::new("/sys/fs/cgroup/cgroup.controllers").is_file(),
        std::path::Path::new("/usr/bin/systemd-run").is_file()
    );
}

fn marker_alive(marker: &str) -> bool {
    std::process::Command::new("/usr/bin/pgrep").args(["-f", marker]).output()
        .map(|o| o.status.success()).unwrap_or(false)
}

/// F-15 production path: a TERM-ignoring, setsid-detached descendant of a contained hook must not
/// outlive the action deadline. Uses a transient *user* unit only (no system manager, no privileges).
#[test]
fn r030_guarantee_contained_hook_kills_detached_term_ignoring_descendant() {
    if !containment_available() {
        println!("R030 containment: unavailable here, skipped");
        return;
    }
    let marker = format!("47.{}", std::process::id());
    let script = format!("trap '' TERM; /usr/bin/setsid /bin/sh -c \"trap '' TERM; exec /usr/bin/sleep {marker}\" & /usr/bin/sleep 30");
    let command = Command {
        argv: vec!["/bin/sh".into(), "-c".into(), script],
        timeout_ms: 1500,
        cwd: None,
        env: Default::default(),
        uid: None,
        gid: None,
    };
    let start = Instant::now();
    let deadline = crate::runtime::clock().boot_ms + 1500;
    let result = contained(&command, &format!("r030-{}", std::process::id()), &Value::Null, true, deadline, None);
    let returned = start.elapsed();
    thread::sleep(Duration::from_millis(700));
    let survived = marker_alive(&marker);
    if survived {
        let _ = std::process::Command::new("/usr/bin/pkill").args(["-f", &marker]).status();
    }
    println!("R030 containment: result {result:?} after {returned:?}; detached TERM-ignoring descendant alive 700 ms later: {survived}");
    assert!(!survived);
}
