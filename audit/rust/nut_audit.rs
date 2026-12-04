// Adversarial NUT protocol tests. Injected as a child of `nut`.
use super::*;
use std::net::TcpListener;
use std::thread;

fn server(script: impl FnOnce(TcpListener) + Send + 'static, timeout_ms: u64) -> (Client, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client::new(listener.local_addr().unwrap(), "ups".into(), Duration::from_millis(timeout_ms));
    (client, thread::spawn(move || script(listener)))
}

fn read_request(socket: &mut BufReader<TcpStream>) -> String {
    socket.get_ref().set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut line = String::new();
    let _ = socket.read_line(&mut line);
    line.trim_end().to_owned()
}

fn body(status: &str) -> String {
    format!("BEGIN LIST VAR ups\nVAR ups battery.charge \"100\"\nVAR ups ups.status \"{status}\"\nEND LIST VAR ups\n")
}

#[test]
fn audit_guarantee_bytewise_fragmented_response_is_accepted() {
    let (mut client, handle) = server(
        |listener| {
            let (socket, _) = listener.accept().unwrap();
            let mut socket = BufReader::new(socket);
            assert_eq!(read_request(&mut socket), "LIST VAR ups");
            let reply = format!("BEGIN LIST VAR ups\nVAR ups ups.status \"OB\"\nVAR ups device.model \"Ü-550\"\nEND LIST VAR ups\n");
            for byte in reply.as_bytes() {
                socket.get_mut().write_all(&[*byte]).unwrap();
                socket.get_mut().flush().unwrap();
                thread::sleep(Duration::from_millis(1));
            }
            thread::sleep(Duration::from_millis(100));
        },
        2000,
    );
    let vars = client.variables().unwrap();
    assert_eq!(vars["ups.status"], "OB");
    assert_eq!(vars["device.model"], "Ü-550");
    handle.join().unwrap();
}

#[test]
fn audit_guarantee_slow_drip_cannot_exceed_transaction_deadline() {
    let (mut client, handle) = server(
        |listener| {
            let (socket, _) = listener.accept().unwrap();
            let mut socket = BufReader::new(socket);
            read_request(&mut socket);
            for byte in body("OB").as_bytes() {
                if socket.get_mut().write_all(&[*byte]).is_err() {
                    return;
                }
                thread::sleep(Duration::from_millis(40));
            }
        },
        400,
    );
    let start = Instant::now();
    assert!(client.variables().is_err());
    let elapsed = start.elapsed();
    println!("AUDIT slow drip rejected after {elapsed:?} (timeout 400 ms)");
    assert!(elapsed < Duration::from_millis(500));
    handle.join().unwrap();
}

#[test]
fn audit_guarantee_silent_peer_is_bounded() {
    let (mut client, handle) = server(
        |listener| {
            let (_socket, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(900));
        },
        300,
    );
    let start = Instant::now();
    assert!(client.variables().is_err());
    assert!(start.elapsed() < Duration::from_millis(400));
    handle.join().unwrap();
}

/// C9. A peer that emits an extra (duplicated or late) response leaves it
/// buffered on the persistent connection; the next poll consumes it as current.
#[test]
fn audit_guarantee_buffered_extra_response_is_not_reused_as_fresh_data() {
    let (mut client, handle) = server(
        |listener| {
            let (socket, _) = listener.accept().unwrap();
            let mut socket = BufReader::new(socket);
            read_request(&mut socket);
            // Old reading delivered twice (e.g. a retransmitting proxy).
            socket.get_mut().write_all(format!("{}{}", body("OB"), body("OB")).as_bytes()).unwrap();
            read_request(&mut socket);
            // The current state is online.
            socket.get_mut().write_all(body("OL").as_bytes()).unwrap();
            thread::sleep(Duration::from_millis(200));
        },
        1000,
    );
    assert_eq!(client.variables().unwrap()["ups.status"], "OB");
    let second = client.variables().unwrap();
    println!("AUDIT C9 second poll returned ups.status={} while server state is OL", second["ups.status"]);
    handle.join().unwrap();
    assert_eq!(second["ups.status"], "OL", "stale buffered response accepted as fresh");
}

#[test]
fn audit_guarantee_malformed_responses_are_rejected() {
    let many_rows: String = (0..600).map(|i| format!("VAR ups x.v{i} \"1\"\n")).collect();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("wrong header", b"BEGIN LIST VAR other\nEND LIST VAR other\n".to_vec()),
        ("other ups row", b"BEGIN LIST VAR ups\nVAR other ups.status \"OL\"\nEND LIST VAR ups\n".to_vec()),
        ("unquoted", b"BEGIN LIST VAR ups\nVAR ups ups.status OL\nEND LIST VAR ups\n".to_vec()),
        ("unterminated quote", b"BEGIN LIST VAR ups\nVAR ups ups.status \"OL\nEND LIST VAR ups\n".to_vec()),
        ("trailing escape", b"BEGIN LIST VAR ups\nVAR ups ups.status \"OL\\\"\nEND LIST VAR ups\n".to_vec()),
        ("embedded quote", b"BEGIN LIST VAR ups\nVAR ups ups.status \"O\"L\"\nEND LIST VAR ups\n".to_vec()),
        ("invalid utf8", b"BEGIN LIST VAR ups\nVAR ups ups.status \"\xff\"\nEND LIST VAR ups\n".to_vec()),
        ("duplicate key", b"BEGIN LIST VAR ups\nVAR ups ups.status \"OL\"\nVAR ups ups.status \"OB\"\nEND LIST VAR ups\n".to_vec()),
        ("bad key", b"BEGIN LIST VAR ups\nVAR ups ups/status \"OL\"\nEND LIST VAR ups\n".to_vec()),
        ("err mid list", b"BEGIN LIST VAR ups\nVAR ups ups.status \"OL\"\nERR DATA-STALE\n".to_vec()),
        ("err unknown ups", b"ERR UNKNOWN-UPS\n".to_vec()),
        ("eof before end", b"BEGIN LIST VAR ups\nVAR ups ups.status \"OL\"\n".to_vec()),
        ("overlong line", format!("BEGIN LIST VAR ups\nVAR ups ups.status \"{}\"\nEND LIST VAR ups\n", "A".repeat(9000)).into_bytes()),
        ("too many rows", format!("BEGIN LIST VAR ups\n{many_rows}END LIST VAR ups\n").into_bytes()),
    ];
    for (name, reply) in cases {
        let (mut client, handle) = server(
            move |listener| {
                let (socket, _) = listener.accept().unwrap();
                let mut socket = BufReader::new(socket);
                read_request(&mut socket);
                let _ = socket.get_mut().write_all(&reply);
                thread::sleep(Duration::from_millis(50));
            },
            500,
        );
        let result = client.variables();
        handle.join().unwrap();
        assert!(result.is_err(), "{name} accepted: {result:?}");
    }
}

#[test]
fn audit_characterize_status_classification() {
    let cases = [
        ("OL", Some(Power::Online)),
        ("OB", Some(Power::Battery)),
        ("OB LB", Some(Power::Battery)),
        ("OL FSD", Some(Power::Online)),
        ("OB OFF", Some(Power::Battery)),
        ("OL OB", None),
        ("OB OL LB", None),
        ("WAIT", None),
        ("OL WAIT", None),
        ("", None),
        ("ol", None),
        ("BYPASS", None),
        ("OFF", None),
        ("OL\u{a0}OB", None),
        ("  OB  ", Some(Power::Battery)),
    ];
    for (status, want) in cases {
        let mut sample = Sample::default();
        sample.raw.insert("ups.status".into(), status.into());
        assert_eq!(sample.power(), want, "{status:?}");
    }
    let mut sample = Sample::default();
    for (raw, want) in [
        ("1e2", Some(100.0)),
        ("+50", Some(50.0)),
        (" 50", None),
        ("50 ", None),
        ("0x10", None),
        ("Infinity", None),
        ("1e400", None),
        ("100.5", None),
    ] {
        sample.raw.insert("battery.charge".into(), raw.into());
        assert_eq!(sample.numeric("battery.charge"), want, "{raw:?}");
    }
}
