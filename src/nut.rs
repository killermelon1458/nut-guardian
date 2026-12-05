use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    Online,
    Battery,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sample {
    pub wall_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acquired_boot_ms: Option<u64>,
    pub raw: BTreeMap<String, String>,
    pub error: Option<String>,
}

impl Sample {
    pub fn flags(&self) -> Option<BTreeSet<&str>> {
        if self.error.is_some() {
            return None;
        }
        let flags: BTreeSet<_> = self
            .raw
            .get("ups.status")?
            .split_ascii_whitespace()
            .collect();
        if flags.is_empty()
            || flags.contains("WAIT")
            || (flags.contains("OL") && flags.contains("OB"))
            || flags.iter().any(|flag| {
                !flag
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            })
        {
            return None;
        }
        Some(flags)
    }

    pub fn power(&self) -> Option<Power> {
        let flags = self.flags()?;
        match (flags.contains("OL"), flags.contains("OB")) {
            (true, false) => Some(Power::Online),
            (false, true) => Some(Power::Battery),
            _ => None,
        }
    }

    pub fn numeric(&self, metric: &str) -> Option<f64> {
        if self.error.is_some() {
            return None;
        }
        let value = self
            .raw
            .get(metric)?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())?;
        match metric {
            "battery.charge" if !(0.0..=100.0).contains(&value) => None,
            "battery.voltage" | "battery.runtime" | "input.voltage" | "output.voltage"
            | "ups.load" | "ups.realpower" | "output.realpower"
                if value < 0.0 =>
            {
                None
            }
            _ => Some(value),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Beeper {
    Enable,
    Disable,
    Mute,
    Restore,
    Release,
}

impl Beeper {
    pub fn command(self) -> Option<&'static str> {
        match self {
            Self::Enable => Some("beeper.enable"),
            Self::Disable => Some("beeper.disable"),
            Self::Mute => Some("beeper.mute"),
            Self::Restore | Self::Release => None,
        }
    }

    pub fn reported(self) -> Option<&'static str> {
        match self {
            Self::Enable => Some("enabled"),
            Self::Disable => Some("disabled"),
            Self::Mute => Some("muted"),
            Self::Restore | Self::Release => None,
        }
    }
}

pub fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub struct Client {
    server: SocketAddr,
    ups: String,
    timeout: Duration,
    stream: Option<BufReader<TcpStream>>,
}

impl Client {
    pub fn new(server: SocketAddr, ups: String, timeout: Duration) -> Self {
        Self {
            server,
            ups,
            timeout,
            stream: None,
        }
    }

    fn request<T>(
        &mut self,
        f: impl FnOnce(&mut Exchange<'_>, &str) -> io::Result<T>,
    ) -> io::Result<T> {
        let end = Instant::now() + self.timeout;
        if self.stream.is_none() {
            let stream = TcpStream::connect_timeout(&self.server, self.timeout)?;
            stream.set_nodelay(true)?;
            self.stream = Some(BufReader::new(stream));
        }
        let stream = self.stream.as_mut().unwrap();
        if !stream.buffer().is_empty() {
            // NUT has no request identifier. Discard only a complete, already-buffered
            // unsolicited list before issuing another request. Reconnect on a partial frame.
            let buffered = stream.buffer();
            let complete = buffered.starts_with(b"BEGIN LIST ")
                && buffered.ends_with(b"\n")
                && buffered
                    .split(|byte| *byte == b'\n')
                    .rev()
                    .nth(1)
                    .is_some_and(|line| line.starts_with(b"END LIST "));
            if !complete {
                self.stream = None;
                return Err(invalid("unexpected buffered data between NUT requests"));
            }
            let bytes = buffered.len();
            stream.consume(bytes);
        }
        // Also reject bytes already waiting in the kernel receive queue. A peer
        // sending unsolicited data after a new request cannot be disambiguated
        // by the NUT protocol and is outside the trusted-peer model.
        let idle = (|| {
            let socket = stream.get_ref();
            socket.set_nonblocking(true)?;
            let result = socket.peek(&mut [0]);
            socket.set_nonblocking(false)?;
            match result {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(()),
                Ok(0) => Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "NUT peer disconnected",
                )),
                Ok(_) => Err(invalid("unsolicited NUT data waiting between requests")),
                Err(error) => Err(error),
            }
        })();
        if let Err(error) = idle {
            self.stream = None;
            return Err(error);
        }
        let result = f(
            &mut Exchange {
                stream: self.stream.as_mut().unwrap(),
                end,
            },
            &self.ups,
        );
        if result.is_err() {
            self.stream = None;
        }
        result
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    pub fn variables(&mut self) -> io::Result<BTreeMap<String, String>> {
        self.request(|io, ups| {
            let rows = io.list("VAR", ups)?;
            let mut result = BTreeMap::new();
            for row in rows {
                let (key, raw) = row
                    .split_once(' ')
                    .ok_or_else(|| invalid("invalid VAR row"))?;
                if !token(key) || result.insert(key.to_owned(), unquote(raw)?).is_some() {
                    return Err(invalid("invalid or duplicate VAR name"));
                }
            }
            Ok(result)
        })
    }

    pub fn capabilities(&mut self) -> io::Result<BTreeSet<String>> {
        self.request(|io, ups| {
            io.list("CMD", ups)?
                .into_iter()
                .map(|row| {
                    if token(&row) {
                        Ok(row)
                    } else {
                        Err(invalid("invalid CMD row"))
                    }
                })
                .collect()
        })
    }

    // Use a dedicated connection. Read-only telemetry never authenticates.
    pub fn beeper(&mut self, action: Beeper, user: &str, password: &str) -> io::Result<()> {
        let command = action
            .command()
            .ok_or_else(|| invalid("unresolved beeper restore"))?;
        if !token(user) || !token(password) {
            return Err(invalid("invalid credential format"));
        }
        self.request(|io, ups| {
            if !io.list("CMD", ups)?.iter().any(|item| item == command) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "beeper command unsupported",
                ));
            }
            io.expect_ok(&format!("USERNAME {user}"))?;
            io.expect_ok(&format!("PASSWORD {password}"))?;
            // Older NUT servers acknowledge queueing; reported state is verified separately.
            io.expect_ok(&format!("INSTCMD {ups} {command}"))
        })
    }
}

fn unquote(raw: &str) -> io::Result<String> {
    let raw = raw
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .ok_or_else(|| invalid("unquoted NUT value"))?;
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => result.push(chars.next().ok_or_else(|| invalid("invalid NUT escape"))?),
            '"' => return Err(invalid("unescaped quote in NUT value")),
            _ => result.push(c),
        }
    }
    Ok(result)
}

struct Exchange<'a> {
    stream: &'a mut BufReader<TcpStream>,
    end: Instant,
}

impl Exchange<'_> {
    fn left(&self) -> io::Result<Duration> {
        self.end
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "NUT transaction timed out"))
    }

    fn send(&mut self, command: &str) -> io::Result<()> {
        let request = format!("{command}\n");
        let mut pending = request.as_bytes();
        while !pending.is_empty() {
            self.stream
                .get_ref()
                .set_write_timeout(Some(self.left()?))?;
            let count = self.stream.get_mut().write(pending)?;
            if count == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            pending = &pending[count..];
        }
        Ok(())
    }

    fn line(&mut self) -> io::Result<String> {
        let mut line = Vec::new();
        loop {
            self.stream.get_ref().set_read_timeout(Some(self.left()?))?;
            let bytes = self.stream.fill_buf()?;
            if bytes.is_empty() {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "NUT disconnected",
                ));
            }
            let newline = bytes.iter().position(|c| *c == b'\n');
            let count = newline.map_or(bytes.len(), |n| n + 1);
            if line.len() + count > 8192 {
                return Err(invalid("NUT line too long"));
            }
            line.extend_from_slice(&bytes[..count]);
            self.stream.consume(count);
            if newline.is_some() {
                let line = String::from_utf8(line).map_err(|_| invalid("invalid NUT text"))?;
                let line = line.trim_end_matches(['\r', '\n']);
                if let Some(code) = line.strip_prefix("ERR ") {
                    return Err(match code {
                        "DATA-STALE" | "DRIVER-NOT-CONNECTED" => {
                            invalid("NUT data stale or driver unavailable")
                        }
                        "ACCESS-DENIED" | "PASSWORD-INCORRECT" => io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "NUT authorization rejected",
                        ),
                        _ => invalid("NUT server rejected request"),
                    });
                }
                return Ok(line.to_owned());
            }
        }
    }

    fn list(&mut self, kind: &str, ups: &str) -> io::Result<Vec<String>> {
        let request = format!("LIST {kind} {ups}");
        self.send(&request)?;
        if self.line()? != format!("BEGIN {request}") {
            return Err(invalid("unexpected NUT list header"));
        }
        let suffix = format!("END {request}");
        let prefix = format!("{kind} {ups} ");
        let mut rows = Vec::new();
        let mut bytes = 0;
        loop {
            let line = self.line()?;
            if line == suffix {
                return Ok(rows);
            }
            bytes += line.len();
            if rows.len() >= 512 || bytes > 128 * 1024 {
                return Err(invalid("NUT response too large"));
            }
            rows.push(
                line.strip_prefix(&prefix)
                    .ok_or_else(|| invalid("unexpected NUT list row"))?
                    .to_owned(),
            );
        }
    }

    fn expect_ok(&mut self, request: &str) -> io::Result<()> {
        self.send(request)?;
        if self.line()? != "OK" {
            return Err(invalid("NUT command not acknowledged"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn pair(f: impl FnOnce(TcpListener) + Send + 'static) -> (Client, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = Client::new(
            listener.local_addr().unwrap(),
            "mock".into(),
            Duration::from_millis(500),
        );
        (client, thread::spawn(move || f(listener)))
    }

    fn exchange(io: &mut BufReader<TcpStream>, request: &str, reply: &str) {
        io.get_ref()
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut line = String::new();
        io.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), request);
        io.get_mut().write_all(reply.as_bytes()).unwrap();
    }

    #[test]
    fn persistent_protocol_read_only_reconnect_and_driver_stale() {
        let (mut client, server) = pair(|listener| {
            let (first, _) = listener.accept().unwrap();
            let mut first = BufReader::new(first);
            exchange(&mut first,"LIST VAR mock","BEGIN LIST VAR mock\nVAR mock ups.status \"OL\"\nVAR mock ups.model \"A \\\"B\\\"\"\nEND LIST VAR mock\n");
            exchange(&mut first, "LIST VAR mock", "ERR DATA-STALE\n");
            drop(first);
            let (second, _) = listener.accept().unwrap();
            exchange(
                &mut BufReader::new(second),
                "LIST VAR mock",
                "BEGIN LIST VAR mock\nVAR mock ups.status \"OB LB\"\nEND LIST VAR mock\n",
            );
        });
        let vars = client.variables().unwrap();
        assert_eq!(vars["ups.model"], "A \"B\"");
        assert!(client
            .variables()
            .unwrap_err()
            .to_string()
            .contains("stale"));
        assert_eq!(client.variables().unwrap()["ups.status"], "OB LB");
        server.join().unwrap();
    }

    #[test]
    fn beeper_checks_capabilities_and_reports_auth_rejection() {
        let (mut client, server) = pair(|listener| {
            let (socket, _) = listener.accept().unwrap();
            exchange(
                &mut BufReader::new(socket),
                "LIST CMD mock",
                "BEGIN LIST CMD mock\nCMD mock load.off\nEND LIST CMD mock\n",
            );
            let (socket, _) = listener.accept().unwrap();
            let mut socket = BufReader::new(socket);
            exchange(
                &mut socket,
                "LIST CMD mock",
                "BEGIN LIST CMD mock\nCMD mock beeper.mute\nEND LIST CMD mock\n",
            );
            exchange(&mut socket, "USERNAME test", "OK\n");
            exchange(&mut socket, "PASSWORD mock_secret", "OK\n");
            exchange(
                &mut socket,
                "INSTCMD mock beeper.mute",
                "ERR ACCESS-DENIED\n",
            );
        });
        assert_eq!(
            client
                .beeper(Beeper::Mute, "test", "mock_secret")
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
        assert_eq!(
            client
                .beeper(Beeper::Mute, "test", "mock_secret")
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        server.join().unwrap();
    }

    #[test]
    fn beeper_disconnect_before_ack_and_reconnect_capability_discovery() {
        let (mut client, server) = pair(|listener| {
            let (socket, _) = listener.accept().unwrap();
            let mut socket = BufReader::new(socket);
            let supported = "BEGIN LIST CMD mock\nCMD mock beeper.enable\nEND LIST CMD mock\n";
            exchange(&mut socket, "LIST CMD mock", supported);
            exchange(&mut socket, "USERNAME test", "OK\n");
            exchange(&mut socket, "PASSWORD mock", "OK\n");
            exchange(&mut socket, "INSTCMD mock beeper.enable", "");
            drop(socket);
            let (socket, _) = listener.accept().unwrap();
            exchange(&mut BufReader::new(socket), "LIST CMD mock", supported);
        });
        assert_eq!(
            client
                .beeper(Beeper::Enable, "test", "mock")
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
        assert_eq!(
            client.capabilities().unwrap(),
            ["beeper.enable".to_owned()].into()
        );
        assert!(client.beeper(Beeper::Restore, "test", "mock").is_err());
        assert!(client.beeper(Beeper::Mute, "test\nFSD", "mock").is_err());
        assert_eq!(
            [Beeper::Enable, Beeper::Disable, Beeper::Mute]
                .iter()
                .filter_map(|mode| mode.command())
                .collect::<Vec<_>>(),
            ["beeper.enable", "beeper.disable", "beeper.mute"]
        );
        server.join().unwrap();
    }

    #[test]
    fn partial_response_cannot_extend_transaction_timeout() {
        let (mut client, server) = pair(|listener| {
            let (socket, _) = listener.accept().unwrap();
            exchange(
                &mut BufReader::new(socket),
                "LIST VAR mock",
                "BEGIN LIST VAR mock\nVAR mock ",
            );
            // A real peer keeping the socket open is exercised below using a new pair.
        });
        assert!(client.variables().is_err());
        server.join().unwrap();
        let (mut client, server) = pair(|listener| {
            let (socket, _) = listener.accept().unwrap();
            let mut socket = BufReader::new(socket);
            exchange(
                &mut socket,
                "LIST VAR mock",
                "BEGIN LIST VAR mock\nVAR mock ",
            );
            thread::sleep(Duration::from_millis(750));
        });
        let started = Instant::now();
        assert!(client.variables().is_err());
        assert!(started.elapsed() < Duration::from_millis(740));
        server.join().unwrap();
    }
}
