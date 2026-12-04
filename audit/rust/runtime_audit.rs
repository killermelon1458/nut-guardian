// Runtime persistence edge cases. Injected as a child of `runtime`.
use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("guardian-audit-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    create_private(&dir).unwrap();
    dir
}

#[test]
fn audit_guarantee_fifo_or_symlink_control_files_cannot_block_loop() {
    let dir = scratch("fifo");
    let fifo = dir.join("reset.json");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
    let start = Instant::now();
    assert!(read_json::<Value>(&fifo).is_err());
    assert!(start.elapsed() < Duration::from_millis(100));
    let link = dir.join("state.json");
    std::os::unix::fs::symlink("/etc/hostname", &link).unwrap();
    assert!(read_json::<Value>(&link).is_err());
    fs::remove_dir_all(dir).unwrap();
}

/// C4. A truncated/corrupt state file silently discards outage start, last
/// confirmed power, preparation, commitment, attempts and lockout. The
/// `uncertain_start` marker is recorded but nothing reads it.
#[test]
fn audit_characterize_corrupt_state_discards_protection_history() {
    let dir = scratch("corrupt");
    let file = dir.join("state.json");
    let mut state = State::new("boot".into());
    state.outage_ms = Some(1000);
    state.last_power = Some(crate::nut::Power::Battery);
    atomic(&file, &serde_json::to_vec(&state).unwrap(), true).unwrap();
    let mut bytes = fs::read(&file).unwrap();
    bytes.truncate(bytes.len() / 2);
    fs::write(&file, bytes).unwrap();
    let restored = read_json::<State>(&file);
    assert!(restored.is_err(), "corrupt state is rejected, so run() starts from State::new");
    let fresh = State::new("boot".into());
    assert!(fresh.outage_ms.is_none() && fresh.last_power.is_none());
    let source = include_str!("../policy.rs").to_owned() + include_str!("../runtime.rs") + include_str!("../execute.rs");
    let reads = source.matches("uncertain_start").count();
    println!("AUDIT C4 occurrences of uncertain_start in policy/runtime/execute: {reads} (declaration, constructor, assignment only)");
    assert_eq!(reads, 3);
    fs::remove_dir_all(dir).unwrap();
}
