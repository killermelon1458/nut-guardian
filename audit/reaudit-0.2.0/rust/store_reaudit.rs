// NUT Guardian 0.2.0 re-audit: durable writer tests. Child module of `store`.
use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Instant;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("guardian-reaudit-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

fn encoded(generation: u64) -> Arc<[u8]> {
    let mut state = State::new("boot-r".into());
    state.generation = generation;
    state.outage_ms = Some(generation);
    Arc::from(serde_json::to_vec(&state).unwrap().as_slice())
}

fn disk_generation(root: &Path, name: &str) -> Option<u64> {
    checked(&root.join(name)).ok().map(|state| state.generation)
}

/// Rapid out-of-order-prone submissions: the durable copies never go backwards and converge on the newest.
#[test]
fn reaudit_guarantee_durable_generation_is_monotonic_and_converges() {
    let root = scratch("monotonic");
    let (store, initial) = Store::start(root.clone()).unwrap();
    let store = store.unwrap();
    assert!(initial.state.is_none() && !initial.established);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let (root, stop) = (root.clone(), stop.clone());
        thread::spawn(move || {
            // Per copy: each file must never go backwards. (Across copies the backup is
            // written first, so primary may trail backup by design; recovery takes the max.)
            let mut last = [0u64; 2];
            let mut regressions = 0;
            while !stop.load(Ordering::Acquire) {
                for (index, name) in ["state.json", "state.backup.json"].into_iter().enumerate() {
                    if let Some(g) = disk_generation(&root, name) {
                        if g < last[index] { regressions += 1; }
                        last[index] = last[index].max(g);
                    }
                }
            }
            regressions
        })
    };
    for generation in 1..=2000 {
        store.submit(generation, encoded(generation));
    }
    let start = Instant::now();
    while !store.acknowledged(2000) && start.elapsed() < Duration::from_secs(20) {
        thread::sleep(Duration::from_millis(10));
    }
    stop.store(true, Ordering::Release);
    let regressions = watcher.join().unwrap();
    let primary = disk_generation(&root, "state.json");
    let backup = disk_generation(&root, "state.backup.json");
    println!("REAUDIT store: acknowledged={} primary={primary:?} backup={backup:?} per-copy regressions observed={regressions}", store.generation());
    assert_eq!((primary, backup), (Some(2000), Some(2000)));
    assert_eq!(regressions, 0);
    drop(store);
    let _ = fs::remove_dir_all(root);
}

/// Failed writes (read-only directory) are reported, never acknowledged, and the newest
/// snapshot is written once the fault clears; an older snapshot never replaces it.
#[test]
fn reaudit_guarantee_failed_writes_report_and_recover_with_newest_snapshot() {
    let root = scratch("readonly");
    let (store, _) = Store::start(root.clone()).unwrap();
    let store = store.unwrap();
    store.submit(1, encoded(1));
    let start = Instant::now();
    while !store.acknowledged(1) && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(10));
    }
    fs::set_permissions(&root, fs::Permissions::from_mode(0o500)).unwrap();
    for generation in 2..=5 {
        store.submit(generation, encoded(generation));
        thread::sleep(Duration::from_millis(50));
    }
    let error = store.errors.recv_timeout(Duration::from_secs(3)).ok();
    thread::sleep(Duration::from_millis(1500));
    let during = store.generation();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let start = Instant::now();
    while !store.acknowledged(5) && start.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(20));
    }
    println!("REAUDIT store read-only fault: error={error:?}; acknowledged during fault={during}; after={} primary={:?}",
        store.generation(), disk_generation(&root, "state.json"));
    assert!(error.is_some());
    assert_eq!(during, 1);
    assert_eq!(disk_generation(&root, "state.json"), Some(5));
    drop(store);
    let _ = fs::remove_dir_all(root);
}

/// A crash between the backup and primary rename leaves copies of different generations.
/// Recovery must pick the newer, and report the disagreement only as a warning-level problem.
#[test]
fn reaudit_guarantee_split_copies_recover_newest_generation() {
    let root = scratch("split");
    crate::runtime::create_private(&root).unwrap();
    crate::runtime::atomic(&root.join("state.backup.json"), &encoded(9), false).unwrap();
    crate::runtime::atomic(&root.join("state.json"), &encoded(8), false).unwrap();
    crate::runtime::atomic(&root.join("initialized"), b"x", false).unwrap();
    let initial = read_durable(&root);
    println!("REAUDIT split copies 8/9: selected generation {:?}, problem {:?}", initial.state.as_ref().map(|s| s.generation), initial.problem);
    assert_eq!(initial.state.map(|s| s.generation), Some(9));
    let _ = fs::remove_dir_all(root);
}

/// Total durable loss with the initialization marker present is distinguished from first start.
/// Marker loss as well makes total loss indistinguishable from a first installation.
#[test]
fn reaudit_characterize_total_loss_detection_depends_on_marker() {
    let root = scratch("loss");
    crate::runtime::create_private(&root).unwrap();
    crate::runtime::atomic(&root.join("initialized"), b"x", false).unwrap();
    let with_marker = read_durable(&root);
    fs::remove_file(root.join("initialized")).unwrap();
    let without = read_durable(&root);
    println!("REAUDIT total loss: marker present -> established={} problem={:?}; marker absent -> established={} problem={:?}",
        with_marker.established, with_marker.problem, without.established, without.problem);
    assert!(with_marker.established && with_marker.problem.is_some());
    assert!(!without.established && without.problem.is_none());
    let _ = fs::remove_dir_all(root);
}

/// A second instance on the same state directory is refused (lease), not silently sharing writes.
#[test]
fn reaudit_guarantee_second_writer_is_refused() {
    let root = scratch("lease");
    let (first, _) = Store::start(root.clone()).unwrap();
    let second = Store::start(root.clone());
    println!("REAUDIT second store on same directory: {:?}", second.as_ref().map(|_| "started").map_err(|e| e.to_string()));
    assert!(second.is_err());
    drop(first);
    let _ = fs::remove_dir_all(root);
}
