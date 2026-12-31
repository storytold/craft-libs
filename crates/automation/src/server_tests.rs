//! Admission guards, and failures a real listener does not give on demand.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use craft_control_protocol::connections::Connections;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::{Frames, trial};
use serde_json::{Value, json};

use super::{LIMIT_REACHED, MAX_REFUSING, Refusals, ServeOptions, ServerLimits, Waiting, accepted, seated, serve_connection, serve_on, serve_with};
use crate::control::ControlRequest;
use crate::security::{AuthStep, MAX_CONNECTIONS};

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

// The input the last authenticated client left is released when it goes, also while a connection that never
// authenticated stays open, and not when only such a connection goes.
#[trial]
fn input_is_released_with_the_last_authenticated_client() {
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let host = WindowHost::of(&egui::Context::default());
    let (ended, connection_ended) = std::sync::mpsc::channel();
    let options = ServeOptions::from(ServerLimits::default().auth_deadline(Duration::from_secs(3600))).ended(ended);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let (_requests, server) = serve_with(listener, TOKEN.into(), host.clone(), options).expect("started");
    // Only stops a hung test.
    let hang = Duration::from_secs(60);
    let silent = TcpStream::connect(server.addr).expect("connected");
    let mut client = TcpStream::connect(server.addr).expect("connected");
    client.set_read_timeout(Some(hang)).expect("timeout");
    writeln!(client, "{}", json!({"id": 1, "method": "auth", "params": {"token": TOKEN}})).expect("written");
    let mut reply = String::new();
    BufReader::new(&client).read_line(&mut reply).expect("a reply");
    assert!(reply.contains("\"authenticated\":true"), "{reply}");

    drop(TcpStream::connect(server.addr).expect("connected"));
    connection_ended.recv_timeout(hang).expect("the connection that never authenticated ended");
    host.inject_text(egui::ViewportId::ROOT, "x");
    drop(client);
    connection_ended.recv_timeout(hang).expect("the client ended");
    assert!(host.injected_idle(), "the client's input was released");
    host.inject_text(egui::ViewportId::ROOT, "x");
    drop(silent);
    connection_ended.recv_timeout(hang).expect("the silent connection ended");
    assert!(!host.injected_idle(), "a connection that never authenticated releases nothing");
}

// A client that authenticates when every place for one was taken since it connected is told so and not let in.
#[trial]
fn authenticating_without_a_free_place_is_rejected() {
    let connections = Connections::new(1, 2);
    let mut late = connections.admit(|| {}).expect("a place");
    let mut signed_in = connections.admit(|| {}).expect("a place");
    let answer = || (json!({"id": 7, "ok": true}), AuthStep::Authenticated);
    assert_eq!(seated(answer(), &mut signed_in), answer());
    assert_eq!(seated(answer(), &mut late), (json!({"id": 7, "ok": false, "error": LIMIT_REACHED}), AuthStep::Rejected));
    let challenged = (json!({"id": 7}), AuthStep::Challenged);
    assert_eq!(seated(challenged.clone(), &mut late), challenged, "a step before the last takes no place");
}

#[trial]
fn a_waiting_client_gets_a_refusal_if_the_last_signed_in_place_is_taken() {
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let peer = TcpStream::connect(listener.local_addr().expect("an address")).expect("connected");
    let hang = Duration::from_secs(60);
    peer.set_read_timeout(Some(hang)).expect("timeout");
    let stream = Arc::new(listener.accept().expect("accepted").0);
    let connections = Connections::new(1, 2);
    let mut seat = connections.admit_tcp(&stream).expect("a waiting place");
    let (tx, requests) = mpsc::channel();
    let (waiting, started) = mpsc::sync_channel(1);
    let server = std::thread::spawn(move || {
        let host = WindowHost::of(&egui::Context::default());
        let limits = ServerLimits::default().pickup_deadline(Duration::ZERO);
        let now = Instant::now();
        let clock = Arc::new(move || {
            let _ = waiting.try_send(());
            now
        });
        serve_connection(stream, TOKEN, &tx, &host, limits, clock, &mut seat);
    });
    started.recv_timeout(hang).expect("the server started authenticating");
    let mut signed_in = connections.admit(|| {}).expect("another waiting place");
    signed_in.sign_in().expect("the last signed-in place");

    let mut peer = BufReader::new(peer);
    writeln!(peer.get_mut(), "{}\n{}", json!({"id": 7, "method": "auth", "params": {"token": TOKEN}}), json!({"id": 8, "method": "ping"}))
        .expect("sent auth and a request");
    let mut reply = String::new();
    peer.read_line(&mut reply).expect("a reply");
    let reply: Value = serde_json::from_str(&reply).expect("a JSON reply");
    assert_eq!(reply, json!({"id": 7, "ok": false, "error": "connection limit reached"}));
    assert_eq!(peer.read_line(&mut String::new()).expect("end of stream"), 0);
    drop(peer);
    server.join().expect("server finished");
    assert!(matches!(requests.try_recv(), Err(mpsc::TryRecvError::Disconnected)), "a request was dispatched");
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

// An app that holds a request back between short passes is drawn, although no pass runs when the server looks.
#[trial]
fn a_pass_that_ended_since_the_last_look_shows_a_drawn_window() {
    let mut frames = Frames::new();
    let host = WindowHost::of(&frames.ctx);
    let (request, _replies) = ControlRequest::new("ping", json!({}));
    let hour = Duration::from_secs(3600);
    let mut waiting = Waiting { dispatch: request.dispatch, deadline: Instant::now() + hour, pickup: hour, host: &host, seen: host.drawing() };
    assert!(!waiting.is_drawn(), "no pass has run");
    frames.frame(vec![], |_| {});
    assert!(waiting.is_drawn(), "a pass ended since the last look");
    assert!(!waiting.is_drawn(), "none has ended since then");
}
