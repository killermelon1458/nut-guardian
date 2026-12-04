//! Fixed endpoint for each system provider. Payloads carry data only.
use crate::{broker, config::NotificationChannel};
use serde_json::Value;
use std::{
    io::{Read, Write},
    net::Shutdown,
    path::Path,
    time::Duration,
};

pub fn submit(
    channel: NotificationChannel,
    payload: Option<&Value>,
    timeout_ms: u64,
) -> Result<(), (&'static str, bool)> {
    let path = match channel {
        NotificationChannel::Pushover => "/run/nut-guardian-notify/pushover.sock",
        NotificationChannel::Email => "/run/nut-guardian-notify/email.sock",
        NotificationChannel::Generic => {
            return Err(("generic notification has no system endpoint", false))
        }
    };
    let stream = broker::root_stream(Path::new(path))
        .map_err(|_| ("approved system notifier socket unavailable", false))?;
    exchange(stream, payload, timeout_ms)
}

fn exchange(
    mut stream: std::os::unix::net::UnixStream,
    payload: Option<&Value>,
    timeout_ms: u64,
) -> Result<(), (&'static str, bool)> {
    let timeout = Some(Duration::from_millis(timeout_ms));
    stream
        .set_read_timeout(timeout)
        .and_then(|()| stream.set_write_timeout(timeout))
        .map_err(|_| ("cannot bound notifier response", false))?;
    let mut data = vec![if payload.is_some() { b'S' } else { b'P' }];
    if let Some(payload) = payload {
        serde_json::to_writer(&mut data, payload)
            .map_err(|_| ("invalid notification payload", false))?;
    }
    if data.len() > 128 * 1024 {
        return Err(("notification payload exceeds limit", false));
    }
    stream
        .write_all(&data)
        .and_then(|()| stream.shutdown(Shutdown::Write))
        .map_err(|_| ("system notifier submission uncertain", payload.is_some()))?;
    let mut reply = [0];
    stream
        .read_exact(&mut reply)
        .map_err(|_| ("system notifier response unavailable", payload.is_some()))?;
    match reply[0] {
        b'Y' => Ok(()),
        b'N' => Err((
            "system notifier rejected request or provider did not acknowledge",
            false,
        )),
        _ => Err(("invalid system notifier response", payload.is_some())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    #[test]
    fn bounded_fixed_endpoint_reports_provider_results() {
        for (response, expected) in [(b'Y', true), (b'N', false)] {
            let (client, mut server) = UnixStream::pair().unwrap();
            let worker = std::thread::spawn(move || {
                let mut data = Vec::new();
                server.read_to_end(&mut data).unwrap();
                assert_eq!(&data, b"S{}");
                server.write_all(&[response]).unwrap();
            });
            assert_eq!(
                exchange(client, Some(&serde_json::json!({})), 500).is_ok(),
                expected
            );
            worker.join().unwrap();
        }
    }
}
