use crate::config::{Logging, Retention, Sampling, Severity};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread;
use std::time::{Duration, Instant};

enum Message {
    Event(Value),
    Telemetry(Value),
}

pub struct Logger {
    queue: SyncSender<Message>,
    dropped: u64,
    journal: Option<SyncSender<String>>,
    journal_dropped: u64,
    severity: Severity,
}

impl Logger {
    pub fn new(root: &Path, settings: Logging) -> io::Result<Self> {
        let root = root.to_owned();
        let settings_severity = settings.severity;
        let (queue, receiver) = mpsc::sync_channel(64);
        let journal = if settings.journal {
            let (send, receive) = mpsc::sync_channel::<String>(64);
            thread::Builder::new()
                .name("journal".into())
                .stack_size(256 * 1024)
                .spawn(move || {
                    while let Ok(line) = receive.recv() {
                        let _ = writeln!(io::stdout().lock(), "{line}");
                    }
                })?;
            Some(send)
        } else {
            None
        };
        let journal_errors = journal.clone();
        thread::Builder::new()
            .name("logging".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut settings = settings;
                if settings.events || settings.text || settings.telemetry {
                    if let Err(error) = crate::runtime::create_private(&root) {
                        if let Some(channel) = &journal_errors {
                            let _ = channel.try_send(
                                serde_json::json!({"event":"log_directory_unavailable",
                                "severity":"warning","detail":error.to_string()})
                                .to_string(),
                            );
                        }
                        settings.events = false;
                        settings.text = false;
                        settings.telemetry = false;
                    }
                }
                let mut writer = Writer::new(&root, settings);
                writer.journal_errors = journal_errors;
                let mut flush = Instant::now();
                loop {
                    let interval = Duration::from_secs(writer.settings.flush_secs.max(1));
                    match receiver.recv_timeout(interval.saturating_sub(flush.elapsed())) {
                        Ok(Message::Event(value)) => writer.event(&value),
                        Ok(Message::Telemetry(value)) => writer.telemetry(&value),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            writer.flush();
                            break;
                        }
                    }
                    if flush.elapsed() >= interval {
                        writer.flush();
                        flush = Instant::now();
                    }
                }
            })?;
        Ok(Self {
            queue,
            dropped: 0,
            journal,
            journal_dropped: 0,
            severity: settings_severity,
        })
    }

    fn push(&mut self, message: Message) {
        if self.dropped > 0 {
            let event = serde_json::json!({"event":"log_queue_overflow","dropped":self.dropped,
                "wall_ms":crate::runtime::clock().wall_ms,"severity":"warning"});
            if self.queue.try_send(Message::Event(event)).is_ok() {
                self.dropped = 0;
            }
        }
        if let Err(TrySendError::Full(_)) = self.queue.try_send(message) {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    pub fn event(&mut self, record: Value) {
        if severity(&record) < self.severity {
            return;
        }
        if let Some(journal) = &self.journal {
            if self.journal_dropped > 0 {
                let message = serde_json::json!({"event":"journal_queue_overflow","severity":"warning","dropped":self.journal_dropped});
                if journal.try_send(message.to_string()).is_ok() {
                    self.journal_dropped = 0;
                }
            }
            if journal.try_send(record.to_string()).is_err() {
                self.journal_dropped = self.journal_dropped.saturating_add(1);
            }
        }
        self.push(Message::Event(record));
    }
    pub fn telemetry(&mut self, record: Value) {
        self.push(Message::Telemetry(record));
    }
}

pub fn significant_change(
    settings: &Logging,
    current: &crate::nut::Sample,
    previous: &crate::nut::Sample,
) -> bool {
    if current.power() != previous.power()
        || current.flags() != previous.flags()
        || current.error != previous.error
    {
        return true;
    }
    if settings.change_thresholds.is_empty() {
        return current.raw != previous.raw;
    }
    settings.change_thresholds.iter().any(|(metric, delta)| {
        let before = previous.numeric(metric);
        let after = current.numeric(metric);
        match (before, after) {
            (Some(old), Some(new)) => (new - old).abs() >= *delta,
            _ => before != after,
        }
    })
}

pub fn telemetry_due(
    settings: &Logging,
    now: u64,
    last: Option<u64>,
    abnormal: bool,
    changed: bool,
    event: bool,
) -> bool {
    if !settings.telemetry {
        return false;
    }
    let min = if abnormal {
        settings.abnormal_secs
    } else {
        settings.normal_secs
    };
    let interval = last.is_none_or(|time| now.saturating_sub(time) >= min.saturating_mul(1000));
    match settings.sampling {
        Sampling::Interval => interval,
        Sampling::Change => interval && changed,
        Sampling::Abnormal => abnormal && interval,
        Sampling::EventOnly => event,
        Sampling::Disabled => false,
    }
}

fn severity(event: &Value) -> Severity {
    match event["severity"].as_str() {
        Some("critical") => Severity::Critical,
        Some("warning") => Severity::Warning,
        Some("debug") => Severity::Debug,
        _ => Severity::Info,
    }
}

struct Writer {
    settings: Logging,
    telemetry: Stream,
    events: Stream,
    text: Stream,
    last_error: Option<Instant>,
    journal_errors: Option<SyncSender<String>>,
}

impl Writer {
    fn new(root: &Path, settings: Logging) -> Self {
        Self {
            settings,
            telemetry: Stream::new(root.join("telemetry.jsonl")),
            events: Stream::new(root.join("events.jsonl")),
            text: Stream::new(root.join("guardian.log")),
            last_error: None,
            journal_errors: None,
        }
    }

    fn report(&mut self, result: io::Result<()>) {
        if let (Err(error), Some(journal)) = (result, &self.journal_errors) {
            if self
                .last_error
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(60))
            {
                let _ = journal.try_send(
                    serde_json::json!({"event":"log_write_failed",
                    "severity":"warning","detail":error.to_string()})
                    .to_string(),
                );
                self.last_error = Some(Instant::now());
            }
        }
    }

    fn event(&mut self, event: &Value) {
        let severity = severity(event);
        let now = event["wall_ms"]
            .as_u64()
            .unwrap_or_else(|| crate::runtime::clock().wall_ms);
        let serial = event.to_string();
        let flush = severity >= Severity::Warning || self.settings.flush_secs == 0;
        if self.settings.events {
            let result = self.events.write(&self.settings, now, &serial, flush);
            self.report(result);
        }
        if self.settings.text {
            let text = format!(
                "{now} {:?} {} rule={} incident={} action={} id={} {}",
                severity,
                event["event"].as_str().unwrap_or("event"),
                event["rule"].as_str().unwrap_or("-"),
                event["incident"].as_str().unwrap_or("-"),
                event["action"].as_str().unwrap_or("-"),
                event["action_id"].as_str().unwrap_or("-"),
                event["detail"]
            );
            let result = self.text.write(&self.settings, now, &text, flush);
            self.report(result);
        }
    }

    fn telemetry(&mut self, event: &Value) {
        let now = event["wall_ms"]
            .as_u64()
            .unwrap_or_else(|| crate::runtime::clock().wall_ms);
        let result = self.telemetry.write(
            &self.settings,
            now,
            &event.to_string(),
            self.settings.flush_secs == 0,
        );
        self.report(result);
    }

    fn flush(&mut self) {
        for result in [
            self.telemetry.flush(),
            self.events.flush(),
            self.text.flush(),
        ] {
            self.report(result);
        }
    }
}

struct Stream {
    path: PathBuf,
    file: Option<BufWriter<File>>,
    size: u64,
    opened: Option<Instant>,
    bucket: Option<u64>,
}

impl Stream {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            size: 0,
            opened: None,
            bucket: None,
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), Write::flush)
    }
    fn archive_name(&self, stamp: u64) -> PathBuf {
        let base = self.path.file_name().unwrap().to_string_lossy();
        self.path.with_file_name(format!("{stamp:020}-{base}"))
    }

    fn write(&mut self, settings: &Logging, now: u64, line: &str, flush: bool) -> io::Result<()> {
        if settings.external_rotation
            && self.file.as_ref().is_some_and(|open| {
                let current = open.get_ref().metadata().ok();
                let path = fs::symlink_metadata(&self.path).ok();
                !current
                    .zip(path)
                    .is_some_and(|(a, b)| b.is_file() && a.dev() == b.dev() && a.ino() == b.ino())
            })
        {
            self.flush()?;
            self.file = None;
        }
        let bin = (settings.calendar_secs != 0).then(|| now / 1000 / settings.calendar_secs);
        let rotate = !settings.external_rotation
            && self.file.is_some()
            && ((settings.rotate_bytes != 0
                && self.size > 0
                && self.size.saturating_add(line.len() as u64 + 1) > settings.rotate_bytes)
                || (settings.rotate_secs != 0
                    && self
                        .opened
                        .is_some_and(|time| time.elapsed().as_secs() >= settings.rotate_secs))
                || (self.bucket.is_some() && self.bucket != bin));
        if rotate {
            self.flush()?;
            self.file = None;
            let mut collision = true;
            for increment in 0..64 {
                let archive = self.archive_name(now.saturating_add(increment));
                // link fails if any destination already exists, including a symlink.
                match fs::hard_link(&self.path, &archive) {
                    Ok(()) => {
                        fs::remove_file(&self.path)?;
                        collision = false;
                        break;
                    }
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
            if collision {
                return Err(io::Error::other("rotation archive names exhausted"));
            }
            if settings.retention == Retention::Internal {
                self.retain(settings, now)?;
            }
        }
        if self.file.is_none() {
            let file = OpenOptions::new()
                .append(true)
                .create(true)
                .mode(0o600)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                .open(&self.path)?;
            let meta = file.metadata()?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Err(io::Error::other("unsafe logging target"));
            }
            self.size = meta.len();
            self.opened = Some(Instant::now());
            self.bucket = bin;
            self.file = Some(BufWriter::with_capacity(settings.buffer_bytes, file));
        }
        let writer = self.file.as_mut().unwrap();
        writeln!(writer, "{line}")?;
        self.size = self.size.saturating_add(line.len() as u64 + 1);
        if flush {
            writer.flush()?;
        }
        Ok(())
    }

    fn retain(&self, settings: &Logging, now: u64) -> io::Result<()> {
        let base = self.path.file_name().unwrap().to_string_lossy();
        let mut files = Vec::new();
        for entry in fs::read_dir(self.path.parent().unwrap())? {
            let entry = entry?;
            let file = entry.file_name();
            let Some((prefix, suffix)) = file.to_str().and_then(|name| name.split_once('-')) else {
                continue;
            };
            if suffix != base
                || prefix.len() != 20
                || !prefix.bytes().all(|byte| byte.is_ascii_digit())
            {
                continue;
            }
            let Some(stamp) = prefix.parse::<u64>().ok() else {
                continue;
            };
            let metadata = fs::symlink_metadata(entry.path())?;
            if metadata.is_file() && metadata.nlink() == 1 {
                files.push((stamp, metadata.len(), entry.path()));
            }
        }
        files.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let mut bytes = 0u64;
        for (index, (stamp, size, path)) in files.into_iter().enumerate() {
            bytes = bytes.saturating_add(size);
            if (settings.max_age_secs > 0
                && now.saturating_sub(stamp) > settings.max_age_secs.saturating_mul(1000))
                || (settings.max_files > 0 && index >= settings.max_files)
                || (settings.max_bytes > 0 && bytes > settings.max_bytes)
            {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotating_keeps_only_its_own_regular_archives() {
        let directory =
            std::env::temp_dir().join(format!("guardian-rotation-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let active = directory.join("events.jsonl");
        let unrelated = directory.join("00000000000000000001-elsewhere.jsonl");
        let link = directory.join("00000000000000000001-events.jsonl");
        fs::write(&unrelated, "owner data").unwrap();
        std::os::unix::fs::symlink(&unrelated, &link).unwrap();
        let config = Logging {
            rotate_bytes: 6,
            retention: Retention::Internal,
            max_files: 1,
            ..Logging::default()
        };
        let mut stream = Stream::new(active.clone());
        stream.write(&config, 10, "alpha", true).unwrap();
        stream.write(&config, 20, "beta", true).unwrap();
        stream.write(&config, 30, "gamma", true).unwrap();
        assert!(!stream.archive_name(20).exists());
        assert!(stream.archive_name(30).exists());
        assert_eq!(fs::read_to_string(active).unwrap(), "gamma\n");
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "owner data");
        assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn disabled_sampling_and_full_disk_errors_are_isolated() {
        let mut settings = Logging::default();
        assert!(!telemetry_due(&settings, 0, None, true, true, true));
        settings.telemetry = true;
        settings.sampling = Sampling::Disabled;
        assert!(!telemetry_due(&settings, 0, None, true, true, true));
        let mut stream = Stream::new(PathBuf::from("/dev/full"));
        stream.file = Some(BufWriter::new(
            OpenOptions::new().write(true).open("/dev/full").unwrap(),
        ));
        settings.rotate_bytes = 0;
        assert!(stream.write(&settings, 0, "record", true).is_err());
    }
}
