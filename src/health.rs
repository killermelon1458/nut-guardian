use crate::{
    broker,
    config::{Config, Execution, NotificationChannel},
    execute, runtime,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};

#[derive(Clone, Serialize)]
struct Check {
    requested: Execution,
    available: bool,
    effective: Execution,
    failed_prerequisite: Option<String>,
    last_success_boot_ms: Option<u64>,
}

impl Check {
    fn new(requested: Execution) -> Self {
        Self {
            requested,
            available: requested == Execution::Simulated,
            effective: if requested == Execution::Simulated {
                Execution::Simulated
            } else {
                Execution::Disabled
            },
            failed_prerequisite: (requested == Execution::Live)
                .then(|| "awaiting prerequisite check".into()),
            last_success_boot_ms: None,
        }
    }
    fn update(&mut self, result: Result<(), String>, now: u64) -> bool {
        if self.requested != Execution::Live {
            return false;
        }
        let before = self.failed_prerequisite.clone();
        self.available = result.is_ok();
        self.effective = if self.available {
            Execution::Live
        } else {
            Execution::Disabled
        };
        if self.available {
            self.last_success_boot_ms = Some(now);
        }
        self.failed_prerequisite = result.err();
        before != self.failed_prerequisite
    }
}

type Results = Vec<(&'static str, Result<(), String>, u64)>;

/// One completed check. `changed` marks a new status or a new failure reason.
pub struct Checked {
    pub name: &'static str,
    pub problem: Option<String>,
    pub changed: bool,
    pub elapsed_ms: u64,
}

pub struct Health {
    entries: BTreeMap<&'static str, Check>,
    updates: Option<mpsc::Receiver<Results>>,
}
impl Health {
    pub fn start(config: Arc<Config>) -> std::io::Result<Self> {
        let wanted = config.effective_profile();
        let toggled = |enabled| {
            if enabled {
                Execution::Live
            } else {
                Execution::Disabled
            }
        };
        let mut entries: BTreeMap<_, _> = [
            ("telemetry", toggled(wanted.telemetry)),
            ("logging", toggled(wanted.logging)),
            ("host_shutdown", wanted.host_shutdown),
            ("ups_output", wanted.ups_output),
            ("beeper", wanted.beeper),
            ("exec", wanted.exec),
            ("mitigation", wanted.mitigation),
            ("recovery", wanted.recovery),
            ("preparation", wanted.preparation),
            ("notifications", wanted.notifications),
            ("pushover", wanted.pushover),
            ("email", wanted.email),
        ]
        .into_iter()
        .map(|(name, mode)| (name, Check::new(mode)))
        .collect();
        entries
            .get_mut("logging")
            .unwrap()
            .update(Ok(()), runtime::clock().boot_ms);
        let requires_probe = entries.iter().any(|(name, check)| {
            !matches!(*name, "telemetry" | "logging") && check.requested == Execution::Live
        });
        if !requires_probe {
            return Ok(Self {
                entries,
                updates: None,
            });
        }
        let (send, receive) = mpsc::sync_channel(2);
        thread::Builder::new()
            .name("capability-checks".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut backoff = 1;
                loop {
                    let mut results = vec![];
                    if wanted.host_shutdown == Execution::Live {
                        let started = std::time::Instant::now();
                        results.push((
                            "host_shutdown",
                            broker::request(
                                broker::Operation::Probe,
                                // A loaded host can need seconds to start the broker.
                                // The broker outlives the request deadline, so a slow
                                // answer still proves that a shutdown would be carried out.
                                config.shutdown.probe_timeout_ms,
                                false,
                            )
                            .map_err(|(error, _)| error.to_owned()),
                            started.elapsed().as_millis() as u64,
                        ));
                    }
                    if wanted.beeper == Execution::Live {
                        results.push(("beeper", execute::beeper_preflight(&config), 0));
                    }
                    for (name, mode) in [
                        ("mitigation", wanted.mitigation),
                        ("recovery", wanted.recovery),
                        ("preparation", wanted.preparation),
                    ] {
                        if mode == Execution::Live {
                            results.push((
                                name,
                                execute::containment_available()
                                    .then_some(())
                                    .ok_or_else(|| {
                                        "systemd user cgroup prerequisites absent".into()
                                    }),
                                0,
                            ));
                        }
                    }
                    if wanted.exec == Execution::Live {
                        results.push(("exec", Ok(()), 0));
                    }
                    for (channel, mode) in [
                        (NotificationChannel::Generic, wanted.notifications),
                        (NotificationChannel::Pushover, wanted.pushover),
                        (NotificationChannel::Email, wanted.email),
                    ] {
                        if mode == Execution::Live {
                            let is_system = wanted.host_shutdown == Execution::Live
                                && broker::dedicated_uid() == Some(nix::unistd::geteuid().as_raw());
                            let result = if is_system {
                                crate::notifier::submit(channel, None, 1500)
                                    .map_err(|(error, _)| error.into())
                            } else {
                                Ok(())
                            };
                            results.push((channel.name(), result, 0));
                        }
                    }
                    let failed = results.iter().any(|(_, result, _)| result.is_err());
                    if send.send(results).is_err() {
                        return;
                    }
                    thread::sleep(Duration::from_secs(if failed { backoff } else { 60 }));
                    backoff = if failed { (backoff * 2).min(30) } else { 1 };
                }
            })?;
        Ok(Self {
            entries,
            updates: Some(receive),
        })
    }

    pub fn telemetry(&mut self, available: bool, now: u64) {
        self.entries.get_mut("telemetry").unwrap().update(
            available
                .then_some(())
                .ok_or_else(|| "valid UPS observations unavailable".into()),
            now,
        );
    }

    pub fn completed(&mut self, now: u64) -> Vec<Checked> {
        let mut completed = vec![];
        if let Some(updates) = &self.updates {
            while let Ok(update) = updates.try_recv() {
                for (name, result, elapsed_ms) in update {
                    let entry = self.entries.get_mut(name).unwrap();
                    let changed = entry.update(result, now);
                    completed.push(Checked {
                        name,
                        problem: entry.failed_prerequisite.clone(),
                        changed,
                        elapsed_ms,
                    });
                }
            }
        }
        completed
    }

    pub fn is_available(&self, name: &str) -> bool {
        self.entries
            .get(name)
            .is_some_and(|status| status.available)
    }

    pub fn host_unavailable(&self) -> bool {
        let host = &self.entries["host_shutdown"];
        host.requested == Execution::Live && !host.available
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::json!(self.entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_preserves_requested_mode_during_failure_recovery_and_loss() {
        let mut check = Check::new(Execution::Live);
        assert!(check.update(Err("delayed broker".into()), 0));
        assert_eq!(check.requested, Execution::Live);
        assert_eq!(check.effective, Execution::Disabled);
        assert!(check.update(Ok(()), 50));
        assert_eq!(check.effective, Execution::Live);
        assert!(check.update(Err("authorization lost".into()), 70));
        assert_eq!(check.last_success_boot_ms, Some(50));
        assert_eq!(check.effective, Execution::Disabled);
        assert!(check.update(Ok(()), 80));
        assert_eq!(check.last_success_boot_ms, Some(80));
    }
}
