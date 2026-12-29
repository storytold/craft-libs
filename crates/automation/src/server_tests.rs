//! Admission guards, and failures a real listener does not give on demand.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::trial;
use serde_json::{Value, json};

use super::{MAX_REFUSING, Refusals, ServerLimits, accepted, discard_received, serve_on};
use crate::security::MAX_CONNECTIONS;

// A failed accept must wait before retrying, without losing successful accepts between failures.
#[trial]
fn a_failed_accept_waits_before_the_next() {
    let failed = || Err(std::io::Error::other("no file descriptors left"));
    let waits = Cell::new(0);
    let incoming = [failed(), Ok(1), failed(), failed(), Ok(2)].into_iter().map(|result| {
        result.inspect(|connection| {
            let preceding_failures = if *connection == 1 { 1 } else { 3 };
            assert_eq!(waits.get(), preceding_failures, "every failure waits before the next accept");
        })
    });
    let connections: Vec<_> = accepted(incoming, || waits.set(waits.get() + 1)).collect();
    assert_eq!(connections, [1, 2]);
    assert_eq!(waits.get(), 3);
}

// A connection whose thread can't start is told why and keeps no place: after more of them than the server serves at
// once, the next connection is served.
#[trial]
fn connections_that_get_no_thread_are_refused_and_the_next_one_is_served() {
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let refused = MAX_CONNECTIONS + 1;
    let failures = Cell::new(refused);
    let start = move |work: Box<dyn FnOnce() + Send>| {
        if failures.get() > 0 {
            failures.set(failures.get() - 1);
            return Err(std::io::Error::other("no thread left"));
        }
        std::thread::Builder::new().spawn(work).map(drop)
    };
    let host = WindowHost::of(&egui::Context::default());
    // Input another source, such as a script, has queued.
    host.inject_text(egui::ViewportId::ROOT, "x");
    let queued = host.clone();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let (_requests, server) = serve_on(listener, TOKEN.into(), host, ServerLimits::default(), start).expect("started");
    let connect = || {
        let stream = TcpStream::connect(server.addr).expect("connected");
        // Only stops a hung test.
        stream.set_read_timeout(Some(Duration::from_secs(60))).expect("timeout");
        stream
    };
    let read = |reader: &mut BufReader<TcpStream>| -> Value {
        let mut line = String::new();
        reader.read_line(&mut line).expect("a line");
        serde_json::from_str(&line).expect("a JSON line")
    };
    for at in 0..refused {
        let mut reader = BufReader::new(connect());
        let reply = read(&mut reader);
        assert!(reply["ok"] == false && reply["error"].as_str().is_some_and(|e| e.contains("no thread")), "connection {at}: {reply}");
        assert_eq!(reader.read_line(&mut String::new()).expect("the end"), 0, "connection {at} is closed");
    }
    assert!(!queued.injected_idle(), "a refused connection leaves the queued input alone");
    let mut stream = connect();
    writeln!(stream, "{}", json!({"id": 1, "method": "auth", "params": {"token": TOKEN}})).expect("written");
    let served = read(&mut BufReader::new(stream));
    assert_eq!(served["result"]["authenticated"], true, "{served}");
}

// A refused peer that has sent its first request reads the reply and then the end, not a reset, also when no thread
// drains it.
#[trial]
fn input_sent_before_a_refusal_does_not_reset_the_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let mut peer = TcpStream::connect(listener.local_addr().expect("an address")).expect("connected");
    peer.set_read_timeout(Some(Duration::from_secs(60))).expect("timeout");
    let (mut refused, _) = listener.accept().expect("accepted");
    peer.write_all(b"a request\n").expect("sent");
    // Waits until the request has arrived.
    refused.peek(&mut [0]).expect("arrived");
    refused.write_all(b"a refusal\n").expect("replied");
    discard_received(&refused);
    drop(refused);
    let mut said = String::new();
    peer.read_to_string(&mut said).expect("the reply, then the end");
    assert_eq!(said, "a refusal\n");
}

// A silent refused peer holds one drain slot; excess peers cannot add threads, and a dropped slot is reusable.
#[trial]
fn a_refusal_past_the_drain_cap_closes_without_a_drain() {
    let refusals = Refusals::new();
    let mut permits: Vec<_> = (0..MAX_REFUSING).map(|_| refusals.try_acquire()).collect();
    assert!(permits.iter().all(Option::is_some), "every slot within the cap is granted");
    assert!(refusals.try_acquire().is_none(), "a peer past the cap closes without a drain");
    drop(permits.pop());
    let replacement = refusals.try_acquire();
    assert!(replacement.is_some(), "a finished drain frees its slot");
    assert!(refusals.try_acquire().is_none(), "reusing a slot still observes the cap");
}
