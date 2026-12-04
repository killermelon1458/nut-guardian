//! The durable writer is single-owner. Its mailbox retains the newest snapshot
//! while an older write is in flight. No filesystem operation holds the mailbox lock.
use crate::policy::State;
use crate::runtime::{atomic, create_private, lock, read_json};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

type Write = (u64, Arc<[u8]>);

#[derive(Default)]
struct Mailbox {
    next: Mutex<(u64, Option<Write>)>,
    ready: Condvar,
}

pub struct Store {
    mailbox: Arc<Mailbox>,
    written: Arc<AtomicU64>,
    pub errors: mpsc::Receiver<String>,
    initial: Option<mpsc::Receiver<io::Result<Initial>>>,
}

pub struct Initial {
    pub state: Option<State>,
    pub problem: Option<String>,
    pub established: bool,
}

pub fn checked(path: &Path) -> io::Result<State> {
    let state: State = read_json(path)?;
    if state.version != 1 || !crate::nut::token(&state.boot_id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "incompatible safety state",
        ));
    }
    Ok(state)
}

fn read_durable(root: &Path) -> Initial {
    let primary = checked(&root.join("state.json"));
    let backup = checked(&root.join("state.backup.json"));
    let marked = root.join("initialized").symlink_metadata().is_ok();
    let existed = |result: &io::Result<State>| !matches!(result, Err(error) if error.kind() == io::ErrorKind::NotFound);
    let established = marked || existed(&primary) || existed(&backup);
    let problem = match (&primary, &backup) {
        (Ok(_), Ok(_)) => None,
        (Ok(state), Err(error))
            if state.generation == 0 && error.kind() == io::ErrorKind::NotFound =>
        {
            None
        }
        (Ok(_), Err(_)) => Some("secondary state missing or invalid; using primary"),
        (Err(_), Ok(_)) => Some("primary state missing or invalid; using redundant snapshot"),
        (Err(_), Err(_)) if established => {
            Some("all durable state copies are missing, incompatible or unreadable")
        }
        _ => None,
    }
    .map(str::to_owned);
    let state = primary
        .into_iter()
        .chain(backup)
        .max_by_key(|copy| copy.generation);
    Initial {
        state,
        problem,
        established,
    }
}

impl Store {
    pub fn start(root: PathBuf) -> io::Result<(Option<Self>, Initial)> {
        let mailbox = Arc::new(Mailbox::default());
        let written = Arc::new(AtomicU64::new(0));
        let (init_send, init_receive) = mpsc::sync_channel(1);
        let (report, errors) = mpsc::sync_channel(4);
        let thread_mail = mailbox.clone();
        let thread_written = written.clone();
        thread::Builder::new()
            .name("safety-state".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut delay = 1;
                let _lease = loop {
                    match create_private(&root).and_then(|()| lock(&root.join("daemon.lock"))) {
                        Ok(lease) => break lease,
                        Err(error) if error.raw_os_error() == Some(nix::libc::EAGAIN) => {
                            let _ = init_send.send(Err(io::Error::new(
                                io::ErrorKind::AlreadyExists,
                                "state directory already in use",
                            )));
                            return;
                        }
                        Err(error) => {
                            let _ =
                                report.try_send(format!("durable storage inaccessible: {error}"));
                            thread::sleep(Duration::from_secs(delay));
                            delay = (delay * 2).min(30);
                        }
                    }
                };
                if init_send.send(Ok(read_durable(&root))).is_err()
                    && Arc::strong_count(&thread_mail) == 1
                {
                    return;
                }
                let mut initialized = root.join("initialized").exists();
                loop {
                    let mut pending = thread_mail.next.lock().unwrap();
                    while pending.1.is_none() {
                        pending = thread_mail.ready.wait(pending).unwrap();
                    }
                    let (generation, data) = pending.1.take().unwrap();
                    drop(pending);
                    let result = (|| {
                        if !initialized {
                            atomic(&root.join("initialized"), b"guardian safety state\n", true)?;
                            initialized = true;
                        }
                        // Either complete copy may recover the newest committed generation.
                        atomic(&root.join("state.backup.json"), &data, true)?;
                        atomic(&root.join("state.json"), &data, true)?;
                        Ok::<_, io::Error>(())
                    })();
                    match result {
                        Ok(()) => thread_written.store(generation, Ordering::Release),
                        Err(error) => {
                            let _ = report.try_send(error.to_string());
                            thread::sleep(Duration::from_secs(1));
                            let mut pending = thread_mail.next.lock().unwrap();
                            if pending.1.is_none() {
                                pending.1 = Some((generation, data));
                            }
                        }
                    }
                }
            })?;
        let (initial, later) = match init_receive.recv_timeout(Duration::from_millis(300)) {
            Ok(result) => (result?, None),
            Err(_) => (
                Initial {
                    state: None,
                    problem: Some("state startup probe pending; retry is active".into()),
                    established: true,
                },
                Some(init_receive),
            ),
        };
        Ok((
            Some(Self {
                mailbox,
                written,
                errors,
                initial: later,
            }),
            initial,
        ))
    }

    pub fn awaiting_initial(&self) -> bool {
        self.initial.is_some()
    }

    pub fn late_initial(&mut self) -> Option<Initial> {
        let result = self.initial.as_ref()?.try_recv().ok()?;
        self.initial = None;
        match result {
            Ok(value) => Some(value),
            Err(error) => Some(Initial {
                state: None,
                problem: Some(error.to_string()),
                established: true,
            }),
        }
    }

    pub fn submit(&self, generation: u64, data: Arc<[u8]>) {
        let mut mailbox = self.mailbox.next.lock().unwrap();
        if generation <= mailbox.0 {
            return;
        }
        *mailbox = (generation, Some((generation, data)));
        self.mailbox.ready.notify_one();
    }

    pub fn generation(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }
    pub fn acknowledged(&self, generation: u64) -> bool {
        self.generation() >= generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_copy_can_recover_current_boot_state_and_a_marker_detects_total_loss() {
        let root =
            std::env::temp_dir().join(format!("guardian-store-tests-{}", std::process::id()));
        create_private(&root).unwrap();
        let mut state = State::new("test-boot".into());
        state.generation = 4;
        state.outage_ms = Some(1000);
        atomic(
            &root.join("state.backup.json"),
            &serde_json::to_vec(&state).unwrap(),
            false,
        )
        .unwrap();
        atomic(&root.join("state.json"), b"invalid", false).unwrap();
        let initialized = root.join("initialized");
        atomic(&initialized, b"existing", false).unwrap();
        let recovered = read_durable(&root);
        assert_eq!(recovered.state.unwrap().outage_ms, Some(1000));
        assert!(recovered.problem.is_some());
        std::fs::remove_file(root.join("state.backup.json")).unwrap();
        std::fs::remove_file(root.join("state.json")).unwrap();
        let lost = read_durable(&root);
        assert!(lost.state.is_none() && lost.established && lost.problem.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;

    #[test]
    fn inaccessible_startup_retries_and_accepts_later_durable_writes() {
        let parent =
            std::env::temp_dir().join(format!("guardian-store-reopen-{}", std::process::id()));
        create_private(&parent).unwrap();
        let root = parent.join("state");
        std::fs::write(&root, "directory temporarily unavailable").unwrap();
        let (store, initial) = Store::start(root.clone()).unwrap();
        assert!(initial.problem.is_some());
        let mut store = store.unwrap();
        assert!(store.awaiting_initial());
        std::fs::remove_file(&root).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < until && store.late_initial().is_none() {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!store.awaiting_initial());
        let mut state = State::new("test-boot".into());
        state.generation = 3;
        let data = Arc::from(serde_json::to_vec(&state).unwrap());
        store.submit(3, data);
        store.submit(2, Arc::from(b"older".as_slice()));
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < until && !store.acknowledged(3) {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(store.acknowledged(3));
        assert_eq!(checked(&root.join("state.json")).unwrap().generation, 3);
        std::fs::remove_dir_all(parent).unwrap();
    }
}
