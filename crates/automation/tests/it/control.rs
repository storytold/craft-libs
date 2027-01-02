//! `ControlChannel` deadlines and the loopback server's limits: connections, request size, authentication.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use craft_automation::client::{ConnectError, ControlClient};
use craft_automation::control::{
    ControlChannel, ControlRequest, ControlResponse, Reply, expired_error, result_reply, timeout_error, undrawn_error_after,
};
use craft_automation::protocol::{MAX_RESPONSE_BYTES, write_reply};
use craft_automation::security::{CHALLENGE_METHOD, MAX_CONNECTIONS, MAX_REQUEST_BYTES, ProofRole, generate_nonce, handshake_proof, proof_matches};
use craft_automation::server::{self, ServeOptions, ServerLimits};
use craft_testkit::port::ReservedPort;
use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::testing::{Fixture, trial};
use egui::Context;
use serde_json::{Value, json};

/// An expired queued request is replied `expired_error` and never dispatched; a dispatched one that times out gets
/// `timeout_error`.
#[trial]
fn deadlines_distinguish_expired_from_timed_out() {
    let (tx, rx) = channel();
    let mut channel = ControlChannel::new(rx);

    let (mut stale, stale_reply) = ControlRequest::new("ui.inspect", json!({}));
    stale.deadline = Some(motion::now() - Duration::from_secs(1));
    let stale_dispatch = stale.dispatch.clone();
    let (live, _live_reply) = ControlRequest::new("ui.key", json!({}));
    let live_dispatch = live.dispatch.clone();
    tx.send(stale).expect("sent");
    tx.send(live).expect("sent");

    let next = channel.next_request().expect("the live request is dispatched");
    assert_eq!(next.method, "ui.key");
    assert!(channel.next_request().is_none());
    assert_eq!(stale_reply.try_recv().expect("a reply"), json!({"ok": false, "error": expired_error()}));
    assert_eq!(stale_dispatch.give_up(), expired_error());
    assert_eq!(live_dispatch.give_up(), timeout_error());
    assert!(timeout_error().starts_with("timeout:") && expired_error().starts_with("timeout:"));

    // A request the transport abandoned before the UI thread claimed it is not run.
    let (abandoned, abandoned_reply) = ControlRequest::new("ui.click", json!({}));
    let _ = abandoned.dispatch.give_up();
    tx.send(abandoned).expect("sent");
    assert!(channel.next_request().is_none());
    assert_eq!(abandoned_reply.try_recv().expect("a reply")["error"], json!(expired_error()));
}

/// A request sent without a deadline runs even when nobody waits for its reply any more: a fire-and-forget step
/// (a key press, a release) still happens.
#[trial]
fn a_request_without_a_deadline_is_dispatched_after_its_reply_receiver_is_dropped() {
    let (tx, rx) = channel();
    let mut channel = ControlChannel::new(rx);

    let (request, reply) = ControlRequest::new("ui.key", json!({"key": "Escape"}));
    assert!(request.deadline.is_none(), "a new request has no deadline");
    drop(reply);
    tx.send(request).expect("sent");

    let next = channel.next_request().expect("the deadline-free request is dispatched");
    assert_eq!(next.method, "ui.key");
    assert_eq!(next.params, json!({"key": "Escape"}));
    assert!(channel.next_request().is_none(), "the request runs once");
}

/// Before the frame the app takes only the input requests at the front of the queue: a request of another method
/// stops it there and runs first in the logic phase, so the requests keep their order. An expired input request at
/// the front is replied with `expired_error` and skipped, and an abandoned one is not run.
#[trial]
fn input_requests_are_taken_before_the_frame_only_from_the_front() {
    use craft_automation::synthetic::is_input_method;

    let (tx, rx) = channel();
    let mut channel = ControlChannel::new(rx);
    let (mut stale, stale_reply) = ControlRequest::new("ui.wheel", json!({"dy": 1}));
    stale.deadline = Some(motion::now() - Duration::from_secs(1));
    let (abandoned, abandoned_reply) = ControlRequest::new("ui.wheel", json!({"dy": 2}));
    let _ = abandoned.dispatch.give_up();
    let (first, _first_reply) = ControlRequest::new("ui.wheel", json!({"dy": 3}));
    let (other, _other_reply) = ControlRequest::new("ui.inspect", json!({}));
    let (last, _last_reply) = ControlRequest::new("ui.move", json!({"x": 1, "y": 1}));
    for request in [stale, abandoned, first, other, last] {
        tx.send(request).expect("sent");
    }

    let taken = channel.next_request_if(is_input_method).expect("the live turn at the front is taken");
    assert_eq!(taken.params, json!({"dy": 3}));
    assert_eq!(stale_reply.try_recv().expect("a reply"), json!({"ok": false, "error": expired_error()}));
    assert_eq!(abandoned_reply.try_recv().expect("a reply")["error"], json!(expired_error()));
    assert!(channel.next_request_if(is_input_method).is_none(), "`ui.inspect` stops the early requests");
    assert!(channel.next_request_if(is_input_method).is_none(), "and stays first");
    assert_eq!(channel.next_request().map(|request| request.method), Some("ui.inspect".to_owned()), "it runs next");
    assert_eq!(channel.next_request_if(is_input_method).map(|request| request.method), Some("ui.move".to_owned()));
    assert!(channel.next_request().is_none(), "every request ran once");
}

/// An abandoned request of another method at the front does not stop the early requests: it is replied with
/// `expired_error` and skipped, and the live input request behind it is taken before the frame.
#[trial]
fn an_abandoned_request_of_another_method_does_not_stop_the_early_requests() {
    use craft_automation::synthetic::is_input_method;

    let (tx, rx) = channel();
    let mut channel = ControlChannel::new(rx);
    let (abandoned, abandoned_reply) = ControlRequest::new("ui.inspect", json!({}));
    let _ = abandoned.dispatch.give_up();
    let (turn, _turn_reply) = ControlRequest::new("ui.wheel", json!({"dy": 1}));
    for request in [abandoned, turn] {
        tx.send(request).expect("sent");
    }

    let taken = channel.next_request_if(is_input_method).expect("the live turn behind the abandoned request is taken");
    assert_eq!(taken.method, "ui.wheel");
    assert_eq!(abandoned_reply.try_recv().expect("a reply")["error"], json!(expired_error()));
    assert!(channel.next_request().is_none(), "the abandoned request does not run");
}

/// A request that arrives after the app took its requests for a frame asks for the next frame, also when the frame
/// runs twice: the transport's own wake, sent before the frame, is spent on its first pass.
#[trial]
fn a_request_left_waiting_at_a_frame_end_asks_for_the_next_frame() {
    let ctx = Context::default();
    let (tx, rx) = channel();
    let mut channel = ControlChannel::new(rx);
    let host = WindowHost::of(&ctx);
    let wakes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = wakes.clone();
    ctx.set_request_repaint_callback(move |info| sink.lock().expect("wakes").push(info.current_cumulative_pass_nr));
    let frame = |ui: &mut dyn FnMut(&mut egui::Ui)| ctx.run_ui(egui::RawInput::default(), ui).textures_delta.clear();
    frame(&mut |_| {});
    frame(&mut |_| {});
    let (request, _reply) = ControlRequest::new("engine.execute", json!({}));
    tx.send(request).expect("sent");
    ctx.request_repaint();
    frame(&mut |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a layout change");
        }
        channel.poll_input(&host);
    });
    // eframe keeps a wake only while the pass number it names is at most one pass old.
    let now = ctx.cumulative_pass_nr();
    assert!(wakes.lock().expect("wakes").iter().any(|nr| now <= nr + 1), "the frame asks for the next one");
    assert_eq!(channel.next_request().map(|request| request.method), Some("engine.execute".to_owned()), "the request still runs");
}

/// A job's reply goes to the requests waiting on that job only, as the app built it (an error with partial results
/// keeps both); the other job's waiter keeps waiting.
#[trial]
fn a_finished_job_answers_only_its_own_waiters() {
    let (_tx, rx) = channel();
    let mut channel = ControlChannel::new(rx);
    let (first, first_reply) = ControlRequest::new("engine.execute", json!({}));
    let (second, second_reply) = ControlRequest::new("engine.execute", json!({}));
    channel.settle(first, Reply::AfterJob(1), None, 0.0);
    channel.settle(second, Reply::AfterJob(2), None, 0.0);

    let partial = json!({"ok": false, "error": "cancelled", "result": {"files": ["done.png"]}});
    channel.job_finished(1, &partial);
    assert_eq!(first_reply.try_recv().expect("job 1 replied"), partial);
    assert!(second_reply.try_recv().is_err(), "job 2 still runs");
    assert_eq!(channel.waiting(), 1);

    channel.job_finished(2, &result_reply(Ok(json!(7))));
    assert_eq!(second_reply.try_recv().expect("job 2 replied"), json!({"ok": true, "result": 7}));
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// How long a test waits for a reply, a close or a request before it fails as hung. A server that works sends each
/// one without waiting on a timer, so the result does not depend on this limit or on how fast the machine runs.
const HANG: Duration = Duration::from_secs(60);

fn read_json(reader: &mut impl BufRead) -> Option<Value> {
    let mut line = String::new();
    (reader.read_line(&mut line).ok()? > 0).then(|| serde_json::from_str(&line).expect("a JSON line"))
}

fn host() -> WindowHost {
    WindowHost::of(&Context::default())
}

/// A connection that keeps sending without authenticating is closed at the deadline, whatever it sends, and nothing it
/// sent is dispatched.
#[trial]
fn an_unauthenticated_connection_is_closed_at_the_deadline_whatever_it_sends() {
    let start = motion::now();
    let at = Arc::new(Mutex::new(start));
    let read_at = Arc::clone(&at);
    let (ended, connection_ended) = channel();
    // Each read of the clock is announced, so the test moves it only after the connection has set its deadline.
    let (read, clock_read) = channel();
    let clock = Arc::new(move || {
        let now = *read_at.lock().expect("the clock");
        let _ = read.send(());
        now
    });
    let options = ServeOptions::from(ServerLimits::default().auth_deadline(Duration::from_secs(10))).clock(clock).ended(ended);
    let (rx, server) = server::serve_with(TcpListener::bind("127.0.0.1:0").expect("bound"), TOKEN.into(), host(), options).expect("started");
    let mut stream = TcpStream::connect(server.addr).expect("connected");
    stream.set_read_timeout(Some(HANG)).expect("timeout");
    let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
    clock_read.recv_timeout(HANG).expect("the connection set its deadline");
    // Blank lines and the start of a line, sent while the deadline is ahead: none is a frame the handshake refuses.
    stream.write_all(b"\n \n  ").expect("written");
    *at.lock().expect("the clock") = start + Duration::from_secs(10);
    // The server may already have closed when this is written; if not, it wakes the server's read.
    let _ = stream.write_all(b" ");
    assert!(is_closed(&mut reader), "the input sent did not keep the connection open past the deadline");
    assert!(nothing_more_dispatched(&rx, server, &connection_ended, 1), "nothing was dispatched");
}

/// Whether the server closed the connection: the next read is the end of the stream, or an error other than a timeout.
/// A server that closes with input still unread makes the kernel send a reset, so the read fails with
/// `ConnectionReset` or `ConnectionAborted` instead of returning the end of the stream (mostly on Windows).
fn is_closed(reader: &mut impl BufRead) -> bool {
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(read) => read == 0,
        Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
    }
}

/// A reader whose every read fails with the given error kind.
struct Failing(std::io::ErrorKind);

impl std::io::Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(self.0.into())
    }
}

/// A reset or aborted connection counts as closed; a read timeout does not.
#[trial]
fn a_reset_connection_counts_as_closed() {
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset, TimedOut, WouldBlock};
    assert!(is_closed(&mut BufReader::new(Failing(ConnectionReset))), "a reset is a close");
    assert!(is_closed(&mut BufReader::new(Failing(ConnectionAborted))), "an abort is a close");
    assert!(!is_closed(&mut BufReader::new(Failing(TimedOut))), "a timeout is not a close");
    assert!(!is_closed(&mut BufReader::new(Failing(WouldBlock))), "a timeout is not a close");
}

/// A server whose `ended` receiver gets `()` each time one of its connections has ended. Its clock stands still, so no
/// connection reaches the authentication deadline: only the client or a refusal ends one. The frozen clock does not
/// stop the socket's read timeout, which runs on real time and is the time left to the deadline capped at the idle
/// timeout. The deadline is a minute, so a waiting connection's read times out after the 30-second idle timeout
/// instead of after 10 seconds.
fn serve_counting_ends() -> (Receiver<ControlRequest>, server::Listening, Receiver<()>) {
    let (ended, connection_ended) = channel();
    let start = motion::now();
    let options = ServeOptions::from(ServerLimits::default().auth_deadline(Duration::from_secs(60))).clock(Arc::new(move || start)).ended(ended);
    let (rx, server) = server::serve_with(TcpListener::bind("127.0.0.1:0").expect("bound"), TOKEN.into(), host(), options).expect("started");
    (rx, server, connection_ended)
}

/// Stops `server` and waits for its `connections` connections to end, so the request receiver `rx` is disconnected
/// once every request that reached it has been taken: `rx` then answers whether anything more was dispatched.
fn nothing_more_dispatched(rx: &Receiver<ControlRequest>, server: server::Listening, ended: &Receiver<()>, connections: usize) -> bool {
    drop(server);
    for _ in 0..connections {
        ended.recv_timeout(HANG).expect("a connection ended");
    }
    rx.recv_timeout(HANG).err() == Some(RecvTimeoutError::Disconnected)
}

/// With `MAX_CONNECTIONS` clients authenticated, the next connection is told `connection limit reached` and closed; once
/// one of them ends, its place serves a new connection.
#[trial]
fn connections_past_the_limit_are_refused_with_the_reason() {
    let (rx, server, ended) = serve_counting_ends();
    let connect = || {
        let stream = TcpStream::connect(server.addr).expect("connected");
        stream.set_read_timeout(Some(HANG)).expect("timeout");
        let reader = BufReader::new(stream.try_clone().expect("cloned"));
        (stream, reader)
    };
    let mut open: Vec<TcpStream> = (0..MAX_CONNECTIONS).map(|_| authenticated(server.addr).0).collect();

    let (mut extra, mut reader) = connect();
    let auth = json!({"id": 1, "method": "auth", "params": {"token": TOKEN}});
    extra.write_all(format!("{auth}\n").as_bytes()).expect("pipelined auth written before reading");
    let refused = read_json(&mut reader).expect("a refusal");
    assert_eq!(refused, json!({"id": null, "ok": false, "error": "connection limit reached"}));
    assert!(is_closed(&mut reader), "the refused connection is closed");

    drop(open.pop());
    // The server frees the place when it reads the close; a new connection is served once it has.
    ended.recv_timeout(HANG).expect("the closed connection ended");
    let (mut stream, mut reader) = connect();
    writeln!(stream, "{}", json!({"id": 1, "method": "auth", "params": {"token": TOKEN}})).expect("written");
    let served = read_json(&mut reader).expect("a reply");
    assert_eq!(served["result"]["authenticated"], true, "the freed place serves: {served}");
    drop((stream, reader));
    drop(open);
    assert!(nothing_more_dispatched(&rx, server, &ended, MAX_CONNECTIONS), "nothing was dispatched");
}

/// Peers refused at the connection limit that stay connected without sending anything do not hold up the refusals after
/// them: each drain runs on a thread of its own, and past the cap on drains at once a refused connection closes without
/// one. The server's clock stands still, so no drain reaches the end of its linger and each one lasts until its peer
/// closes: a refusal that waited behind a drain, or for a free drain slot, would never arrive.
#[trial]
fn silent_refused_peers_do_not_delay_the_next_refusal() {
    let (rx, server, ended) = serve_counting_ends();
    let connect = || {
        let stream = TcpStream::connect(server.addr).expect("connected");
        stream.set_read_timeout(Some(HANG)).expect("timeout");
        stream
    };
    let open: Vec<TcpStream> = (0..MAX_CONNECTIONS).map(|_| authenticated(server.addr).0).collect();
    // More silent peers than drains may run at once, so the later ones are refused past the cap.
    let silent: Vec<TcpStream> = (0..2 * MAX_CONNECTIONS).map(|_| connect()).collect();
    // Each reads its refusal, sending nothing, so it stays silent and its drain (if it got one) runs on.
    for (at, peer) in silent.iter().enumerate() {
        let refused = read_json(&mut BufReader::new(peer)).expect("a silent peer's refusal");
        assert_eq!(refused["error"], "connection limit reached", "silent peer {at}: {refused}");
    }
    let mut reader = BufReader::new(connect());
    let refused = read_json(&mut reader).expect("a refusal while every drain slot is held");
    assert_eq!(refused["error"], "connection limit reached", "{refused}");
    drop((reader, silent, open));
    assert!(nothing_more_dispatched(&rx, server, &ended, MAX_CONNECTIONS), "nothing was dispatched");
}

/// A first frame that is not JSON, and one with a wrong token, each get the `authentication required` refusal and the
/// connection closes at once, without waiting for the deadline and without dispatching anything: a client cannot keep
/// guessing on one connection.
#[trial]
fn a_refused_first_frame_closes_the_connection() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let wrong = "f".repeat(TOKEN.len());
    for (first, id) in [("not json".to_owned(), Value::Null), (json!({"id": 4, "method": "auth", "params": {"token": wrong}}).to_string(), json!(4))]
    {
        let mut stream = TcpStream::connect(server.addr).expect("connected");
        stream.set_read_timeout(Some(HANG)).expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
        let second = json!({"id": 5, "method": "test.after"});
        stream.write_all(format!("{first}\n{second}\n").as_bytes()).expect("both lines written before reading");
        assert_eq!(read_json(&mut reader).expect("a refusal"), json!({"id": id, "ok": false, "error": "authentication required"}), "{first}");
        assert!(is_closed(&mut reader), "{first}: the connection is closed, the second guess unanswered");
    }
    assert!(rx.try_recv().is_err(), "nothing was dispatched");
}

/// A child process the app starts while a connection is open gets no handle to it, so once the server has closed the
/// connection its socket is gone and what the client sends next is answered with a reset. A child holding a handle (on
/// Windows, any child started while the server held an inheritable `try_clone`) would keep the socket open, taking that
/// input, until the child exited.
#[trial]
fn a_child_process_does_not_keep_a_closed_connection_open() {
    let (_rx, server, ended) = serve_counting_ends();
    let stream = TcpStream::connect(server.addr).expect("connected");
    stream.set_read_timeout(Some(HANG)).expect("timeout");
    let mut out = &stream;
    let mut reader = BufReader::new(&stream);
    // A challenge leaves the connection open; its answer shows the server is serving it.
    let challenge = json!({"id": 1, "method": CHALLENGE_METHOD, "params": {"clientNonce": generate_nonce().expect("a nonce")}});
    writeln!(out, "{challenge}").expect("written");
    assert_eq!(read_json(&mut reader).expect("a challenge")["ok"], true);
    // Started now, as Reveal starts the file manager; it runs until its input closes.
    let mut child = Command::new(if cfg!(windows) { "sort" } else { "cat" })
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a child process");
    // A wrong proof is refused, and the server closes the connection.
    writeln!(out, "{}", json!({"id": 2, "method": "auth", "params": {"proof": "0".repeat(64)}})).expect("written");
    assert_eq!(read_json(&mut reader).expect("a refusal")["error"], "authentication required");
    ended.recv_timeout(HANG).expect("the connection ended");
    let refused = input_is_refused(&stream);
    assert!(child.try_wait().expect("the child's state").is_none(), "the child process ended first");
    drop(child.stdin.take());
    child.wait().expect("the child exited");
    assert!(refused, "the closed connection still took input while a child process ran");
    drop(server);
}

/// Whether the server's socket for `stream` is gone: input sent to a closed socket is answered with a reset, which a
/// later write reports. A socket that is still open takes input until its buffers are full, and the write then waits
/// for [`HANG`], even after the server has shut down its side for writing.
fn input_is_refused(mut stream: &TcpStream) -> bool {
    stream.set_write_timeout(Some(HANG)).expect("timeout");
    loop {
        if let Err(e) = stream.write(&[b'\n'; 64 * 1024]) {
            return !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut);
        }
    }
}

/// A web page can reach loopback: a browser `POST` whose body is a valid `auth` line is refused at its request line
/// and the connection closed, so neither the body's `auth` nor a request after it reaches the app.
#[trial]
fn a_browser_post_never_reaches_the_app() {
    // The server's clock stands still, so the close comes from the refusal, not the deadline.
    let (rx, server, ended) = serve_counting_ends();
    let mut stream = TcpStream::connect(server.addr).expect("connected");
    stream.set_read_timeout(Some(HANG)).expect("timeout");
    let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
    let body = format!("{}\n{}\n", json!({"id": 1, "method": "auth", "params": {"token": TOKEN}}), json!({"id": 2, "method": "test.ping"}));
    write!(stream, "POST / HTTP/1.1\r\n").expect("written");
    let refused = read_json(&mut reader).expect("a reply to the request line");
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "authentication required", "{refused}");
    // The rest of what the browser sends; the server may already have closed.
    let _ = write!(stream, "Host: 127.0.0.1\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    let _ = stream.flush();
    let mut rest = String::new();
    let closed = match reader.read_line(&mut rest) {
        Ok(read) => read == 0,
        Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
    };
    assert!(closed, "the connection closes after the refusal, answering nothing more: {rest:?}");
    drop((stream, reader));
    assert!(nothing_more_dispatched(&rx, server, &ended, 1), "nothing reached the app");
}

/// A request line over `MAX_REQUEST_BYTES` without a newline gets an error reply and the connection is closed.
#[trial]
fn an_over_long_request_is_refused_and_closes_the_connection() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let mut stream = TcpStream::connect(server.addr).expect("connected");
    stream.set_read_timeout(Some(HANG)).expect("timeout");
    let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
    writeln!(stream, "{}", json!({"id": 1, "method": "auth", "params": {"token": TOKEN}})).expect("written");
    assert_eq!(read_json(&mut reader).expect("a reply")["ok"], true);
    // The server may close while this is still being written.
    let _ = stream.write_all(&vec![b'x'; MAX_REQUEST_BYTES + 16]);
    let reply = read_json(&mut reader).expect("a reply");
    assert_eq!(reply["ok"], false);
    assert!(reply["error"].as_str().expect("an error").starts_with("request exceeds"), "{reply}");
    assert!(read_json(&mut reader).is_none(), "the connection is closed");
    assert!(rx.try_recv().is_err());
}

/// Authenticated requests use the app's cap inclusively; unauthenticated peers keep the smaller cap.
#[trial]
fn a_request_at_the_apps_cap_is_served_and_one_past_it_is_refused() {
    let cap = MAX_REQUEST_BYTES + 256;
    let (rx, server) =
        server::serve_with(TcpListener::bind("127.0.0.1:0").expect("bound"), TOKEN.into(), host(), ServerLimits::default().max_request(cap))
            .expect("started");
    let handler = std::thread::spawn(move || {
        let req = rx.recv_timeout(Duration::from_secs(5)).expect("the request at the cap reaches the app");
        assert_eq!(req.method, "test.boundary");
        req.reply.send(json!({"ok": true, "result": req.params})).expect("replied");
        rx
    });
    let request_line = |bytes| {
        let mut request = json!({"id": 2, "method": "test.boundary", "params": {"data": ""}});
        // The empty-string envelope plus one newline is fixed; each ASCII payload byte adds one byte.
        let envelope = request.to_string().len() + 1;
        request["params"]["data"] = json!("x".repeat(bytes - envelope));
        format!("{request}\n")
    };
    let (mut stream, mut reader) = authenticated(server.addr);
    let at_cap = request_line(cap);
    stream.write_all(at_cap.as_bytes()).expect("at-cap request written");
    let reply = read_json(&mut reader).expect("the request at the cap is served");
    assert_eq!(reply["ok"], true);
    let sent: Value = serde_json::from_str(&at_cap).expect("a request");
    assert_eq!(reply["result"], sent["params"], "the whole payload reached the app");
    let rx = handler.join().expect("handler ran");

    stream.write_all(request_line(cap + 1).as_bytes()).expect("one-past-cap request written");
    let refused = read_json(&mut reader).expect("a refusal");
    assert_eq!(refused["ok"], false);
    assert!(refused["error"].as_str().is_some_and(|error| error.contains(&cap.to_string())), "{refused}");
    assert!(is_closed(&mut reader), "a request over the app cap closes the connection");

    let mut unauthenticated = TcpStream::connect(server.addr).expect("connected");
    unauthenticated.set_read_timeout(Some(Duration::from_secs(5))).expect("timeout");
    let mut reader = BufReader::new(unauthenticated.try_clone().expect("cloned"));
    unauthenticated.write_all(request_line(MAX_REQUEST_BYTES + 1).as_bytes()).expect("pre-auth request written");
    let refused = read_json(&mut reader).expect("the pre-authentication cap still applies");
    assert_eq!(refused["ok"], false);
    assert!(refused["error"].as_str().is_some_and(|error| error.contains(&MAX_REQUEST_BYTES.to_string())), "{refused}");
    assert!(is_closed(&mut reader));
    assert!(rx.try_recv().is_err(), "neither oversized line was dispatched");
}

/// A request no frame picks up within the pickup deadline is answered at once with the reason and withdrawn, so a frame
/// that comes later never runs it; a request a frame picked up keeps waiting for its reply past that deadline
/// (LoopCraft #129: requests fail fast while the window isn't drawn, slow work keeps its time).
#[trial]
fn a_request_no_frame_picks_up_is_withdrawn_with_the_reason_and_one_picked_up_keeps_its_time() {
    let pickup = Duration::from_millis(200);
    let (rx, server) =
        server::serve_with(TcpListener::bind("127.0.0.1:0").expect("bound"), TOKEN.into(), host(), ServerLimits::default().pickup_deadline(pickup))
            .expect("started");
    let (mut stream, mut reader) = authenticated(server.addr);

    stream.write_all(b"{\"id\": 1, \"method\": \"engine.execute\", \"params\": {}}\n").expect("written");
    let undrawn = read_json(&mut reader).expect("a reply while no frame runs");
    assert_eq!(undrawn, json!({"id": 1, "ok": false, "error": undrawn_error_after(pickup)}), "the reply says the window isn't drawn");
    let mut channel = ControlChannel::new(rx);
    assert!(channel.next_request().is_none(), "the withdrawn request never runs when frames come back");

    // A busy runner can starve this thread past the pickup deadline; the request is then withdrawn and, as its reply
    // says, safe to re-send, so the trial re-sends it until a frame picks it up first.
    let slow = loop {
        stream.write_all(b"{\"id\": 2, \"method\": \"engine.execute\", \"params\": {}}\n").expect("written");
        if let Some(request) = picked_up_before_withdrawal(&mut channel, &mut reader, pickup) {
            break request;
        }
    };
    // Wait for a later request on another connection to miss its pickup deadline.
    // The first request is already in a frame and must still accept its reply.
    let (mut other, mut other_reader) = authenticated(server.addr);
    other.write_all(b"{\"id\": 3, \"method\": \"engine.execute\", \"params\": {}}\n").expect("written");
    let withdrawn = read_json(&mut other_reader).expect("the later request expired");
    assert_eq!(withdrawn, json!({"id": 3, "ok": false, "error": undrawn_error_after(pickup)}));
    assert!(channel.next_request().is_none(), "the later request was withdrawn");
    slow.reply.send(json!({"ok": true, "result": "done"})).expect("replied");
    let answered = read_json(&mut reader).expect("the reply of the picked-up request");
    assert_eq!(answered, json!({"id": 2, "ok": true, "result": "done"}), "a picked-up request keeps its time past the pickup deadline");
}

/// Sends the test's request on the connection in `unsent`, which it takes; answers whether it did.
fn send_once(unsent: &RefCell<Option<TcpStream>>) -> bool {
    let Some(mut stream) = unsent.take() else { return false };
    stream.write_all(b"{\"id\": 1, \"method\": \"engine.execute\", \"params\": {}}\n").expect("written");
    true
}

/// A channel that already holds the first request the server puts in `rx`.
fn channel_with_its_request(rx: &Receiver<ControlRequest>) -> ControlChannel {
    let (tx, queued) = channel();
    tx.send(rx.recv_timeout(HANG).expect("the server queues the request")).expect("the channel is open");
    ControlChannel::new(queued)
}

/// What an app does with the requests in one frame, each step in turn.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// The UI thread works this many pickup deadlines long and takes no request.
    Works(u32),
    /// The app answers the requests that came.
    Answers,
}

/// The reply to one request, sent in the first of `frames`: each entry is one frame of a window that is drawn, and none
/// is drawn after the last.
fn reply_over_frames(pickup: Duration, frames: &[&'static [Step]]) -> Value {
    let step = Rc::new(Cell::new(&[] as &'static [Step]));
    let served = Rc::new(RefCell::new(None::<Receiver<ControlRequest>>));
    let request = Rc::new(RefCell::new(None::<TcpStream>));
    let (now, queue, unsent) = (step.clone(), served.clone(), request.clone());
    let mut channel = None::<ControlChannel>;
    let mut fx = Fixture::new(move |_| {
        if send_once(&unsent) {
            channel = queue.borrow().as_ref().map(channel_with_its_request);
        }
        for step in now.get() {
            match step {
                Step::Works(deadlines) => std::thread::sleep(pickup * *deadlines),
                Step::Answers => {
                    while let Some(request) = channel.as_mut().and_then(ControlChannel::next_request) {
                        request.reply.send(json!({"ok": true, "result": "done"})).expect("replied");
                    }
                }
            }
        }
    });
    let (rx, server) =
        server::listen_with(0, TOKEN.into(), WindowHost::of(fx.ctx()), ServerLimits::default().pickup_deadline(pickup)).expect("started");
    *served.borrow_mut() = Some(rx);
    let (stream, mut reader) = authenticated(server.addr);
    *request.borrow_mut() = Some(stream);
    for steps in frames {
        step.set(steps);
        fx.frame(Vec::new());
    }
    send_once(&request);
    read_json(&mut reader).expect("a reply")
}

/// A drawn window keeps a request however long it is busy or holds the request back, and a request to a window that is
/// not drawn is withdrawn with the limit in use, also when the window went away after a long frame (#10816).
#[trial]
fn a_busy_window_keeps_a_request_and_an_undrawn_one_gives_it_back() {
    use Step::{Answers, Works};
    let pickup = Duration::from_millis(400);
    let answered = json!({"id": 1, "ok": true, "result": "done"});
    let undrawn = json!({"id": 1, "ok": false, "error": undrawn_error_after(pickup)});
    let cases: [(&str, &[&'static [Step]], &Value); 5] = [
        ("one long frame", &[&[Works(4), Answers]], &answered),
        ("a long frame, then one that answers", &[&[Works(4)], &[Answers]], &answered),
        ("frames that hold the request back", &[&[Works(1)], &[Works(1)], &[Works(1)], &[Works(1)], &[Answers]], &answered),
        ("no frame", &[], &undrawn),
        ("a long frame, then none", &[&[Works(4)]], &undrawn),
    ];
    std::thread::scope(|scope| {
        for (name, frames, expected) in cases {
            scope.spawn(move || assert_eq!(reply_over_frames(pickup, frames), *expected, "{name}"));
        }
    });
    assert!(undrawn["error"].as_str().is_some_and(|error| error.contains("within 400ms")), "{undrawn}");
}

/// Polls `channel` for the request just sent: `Some` when a frame picked it up, `None` once the server's withdrawal
/// reply (read here) came first.
fn picked_up_before_withdrawal(channel: &mut ControlChannel, reader: &mut BufReader<TcpStream>, pickup: Duration) -> Option<ControlRequest> {
    reader.get_ref().set_nonblocking(true).expect("non-blocking");
    let picked = loop {
        if let Some(request) = channel.next_request() {
            break Some(request);
        }
        match reader.fill_buf() {
            Ok(_) => break None,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => std::thread::yield_now(),
            Err(error) => panic!("the connection failed: {error}"),
        }
    };
    reader.get_ref().set_nonblocking(false).expect("blocking");
    if picked.is_none() {
        assert_eq!(read_json(reader).expect("the withdrawal")["error"], json!(undrawn_error_after(pickup)), "only a withdrawal answers first");
    }
    picked
}

/// No budget failure may leak a partial line or replace an id to squeeze an error under the cap.
#[trial]
fn reply_caps_bound_errors_and_reserve_the_newline_before_writing() {
    let small = json!({"id": "small", "ok": true});
    let exact = small.to_string().len() + 1;
    let cases = [
        (json!({}), 0, None),
        (json!({}), 1, None),
        (json!({}), 2, None),
        (json!({}), 3, Some(true)),
        (json!({"id": "i".repeat(512), "ok": true}), 128, None),
        (json!({"id": "small", "ok": true, "result": "x".repeat(512)}), 128, Some(false)),
        (small, exact, Some(true)),
    ];
    for (reply, cap, original) in cases {
        let mut output = Vec::new();
        let result = write_reply(&mut output, &reply, cap);
        let Some(original) = original else {
            assert!(result.is_err(), "the reply and its same-id error cannot fit under {cap}");
            assert!(output.is_empty(), "an encoding failure writes nothing");
            if cap == 0 {
                assert_eq!(result.expect_err("zero cannot hold a newline").kind(), std::io::ErrorKind::InvalidInput);
            }
            continue;
        };
        result.expect("a bounded line fits");
        assert!(output.len() <= cap, "the newline counts against the cap");
        assert_eq!(output.last(), Some(&b'\n'));
        let framed: Value = serde_json::from_slice(&output).expect("one complete JSON frame");
        assert_eq!(framed.get("id"), reply.get("id"), "an error preserves the request id");
        if original {
            assert_eq!(framed, reply);
            assert_eq!(output.len(), cap, "an exactly fitting line is accepted");
        } else {
            assert_eq!(framed["ok"], false);
            assert!(framed["error"].is_string());
        }
    }
}

/// Answers the next request, which must be `test.ping`, with `pong`.
fn answer_one_ping(rx: Receiver<ControlRequest>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let req = rx.recv_timeout(HANG).expect("a request");
        assert_eq!(req.method, "test.ping");
        let pong: ControlResponse = json!({"ok": true, "result": "pong"});
        req.reply.send(pong).expect("replied");
    })
}

/// Authenticates with the one-frame token, sends `test.ping` and returns its reply.
fn ping(addr: SocketAddr) -> Value {
    let mut stream = TcpStream::connect(addr).expect("connected");
    stream.set_read_timeout(Some(HANG)).expect("timeout");
    let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
    writeln!(stream, "{}", json!({"id": 1, "method": "auth", "params": {"token": TOKEN}})).expect("written");
    assert_eq!(read_json(&mut reader).expect("a reply")["ok"], true);
    writeln!(stream, "{}", json!({"id": 2, "method": "test.ping"})).expect("written");
    read_json(&mut reader).expect("a reply")
}

/// A server serves on the port it was asked for, and after it is dropped the port binds again at once; dropping one
/// server leaves another one serving. A server on port 0 reports the port it bound.
#[trial]
fn a_listening_server_stops_when_dropped_and_frees_its_port() {
    let reserved = ReservedPort::new().expect("a port");
    let (rx, server) = server::listen(reserved.port(), TOKEN.into(), host()).expect("started");
    let (other_rx, other) = server::listen(0, TOKEN.into(), host()).expect("started");
    let addr = server.addr;
    assert_eq!(addr.port(), reserved.port());
    assert_ne!(other.addr.port(), 0);
    let handler = answer_one_ping(rx);
    assert_eq!(ping(addr), json!({"id": 2, "ok": true, "result": "pong"}));
    handler.join().expect("handler ran");

    drop(server);
    reserved.listen().expect("the port is free once the server is dropped");

    let handler = answer_one_ping(other_rx);
    assert_eq!(ping(other.addr), json!({"id": 2, "ok": true, "result": "pong"}));
    handler.join().expect("handler ran");
}

/// A connection that authenticates with the challenge handshake learns the server holds the token, never sends it,
/// and then has its requests dispatched.
#[trial]
fn a_challenge_authenticated_connection_is_served() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let handler = answer_one_ping(rx);
    let mut stream = TcpStream::connect(server.addr).expect("connected");
    stream.set_read_timeout(Some(HANG)).expect("timeout");
    let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
    let client_nonce = generate_nonce().expect("a nonce");
    writeln!(stream, "{}", json!({"id": 1, "method": CHALLENGE_METHOD, "params": {"clientNonce": client_nonce}})).expect("written");
    let challenge = read_json(&mut reader).expect("a reply");
    let server_nonce = challenge["result"]["serverNonce"].as_str().expect("a server nonce").to_owned();
    let server_proof = challenge["result"]["serverProof"].as_str().expect("a server proof");
    assert!(proof_matches(TOKEN, ProofRole::Server, &client_nonce, &server_nonce, server_proof), "{challenge}");
    let proof = handshake_proof(TOKEN, ProofRole::Client, &client_nonce, &server_nonce).expect("a proof");
    writeln!(stream, "{}", json!({"id": 2, "method": "auth", "params": {"proof": proof}})).expect("written");
    assert_eq!(read_json(&mut reader).expect("a reply")["result"]["authenticated"], true);
    writeln!(stream, "{}", json!({"id": 3, "method": "test.ping"})).expect("written");
    assert_eq!(read_json(&mut reader).expect("a reply"), json!({"id": 3, "ok": true, "result": "pong"}));
    handler.join().expect("handler ran");
}

/// `ControlClient::connect_challenged` signs in with the challenge handshake and is served; a client holding
/// another token is refused.
#[trial]
fn the_challenge_client_signs_in_and_another_token_is_refused() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let handler = answer_one_ping(rx);
    let mut client = ControlClient::connect_challenged(server.addr, TOKEN).expect("signed in");
    assert_eq!(client.call("test.ping", json!({})), Ok(json!("pong")));
    handler.join().expect("handler ran");
    let other = TOKEN.replace('0', "1");
    assert!(matches!(ControlClient::connect_challenged(server.addr, &other), Err(ConnectError::Refused(_))));
}

/// A listener that doesn't hold the token (another program on a port an app left) gets nothing derived from it: the
/// challenge client refuses its proof and closes the connection without sending its own.
#[trial]
fn the_challenge_client_sends_no_proof_to_a_listener_without_the_token() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let addr = listener.local_addr().expect("an address");
    let impostor = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("a connection");
        stream.set_read_timeout(Some(HANG)).expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
        let mut out = stream;
        let first = read_json(&mut reader).expect("the challenge");
        let fake = "ab".repeat(32);
        let reply = json!({"id": first["id"], "ok": true, "result": {"serverNonce": fake, "serverProof": fake}});
        out.write_all(format!("{reply}\n").as_bytes()).expect("written");
        // What follows the challenge, read as bytes: `Ok(0)` is the client closing; a timeout or another error is not.
        let mut rest = String::new();
        let after = reader.read_line(&mut rest).map(|n| (n, rest)).map_err(|e| e.kind());
        (first, after)
    });
    let refused = ControlClient::connect_challenged(addr, TOKEN);
    let (first, second) = impostor.join().expect("impostor ran");
    assert!(matches!(refused, Err(ConnectError::Refused(_))), "{:?}", refused.err());
    assert_eq!(first["method"], CHALLENGE_METHOD);
    assert!(!first.to_string().contains(TOKEN), "the challenge carries no token");
    assert_eq!(second, Ok((0, String::new())), "the client closes the connection and sends nothing after the challenge");
}

/// Sends one state of a states file and saves its capture as `<label>-<id>.png`: the client sample of
/// docs/porting.md, section 6.4.
fn capture_state(client: &mut ControlClient, doc: &Value, state: &Value, label: &str) -> Result<Value, String> {
    let set = |client: &mut ControlClient, method: &str, params: Value| client.call(method, params).map(|_| ());
    set(client, "ui.resize", doc["size"].clone())?;
    set(client, "ui.set", json!({"theme": doc["theme"]}))?;
    for step in state["steps"].as_array().into_iter().flatten() {
        client.call(step["method"].as_str().ok_or("a step needs a method")?, step["params"].clone())?;
    }
    let id = state["id"].as_str().ok_or("a state needs an id")?;
    client.call("ui.screenshot", json!({"path": format!("{label}-{id}.png")}))
}

/// The documented states-file client sends the set-up requests and each step in order, then asks for the capture,
/// against a server and a method table built as the guide shows.
#[trial]
fn the_documented_capture_client_sends_setup_steps_and_capture() {
    let (requests, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let addr = server.addr;
    let doc = json!({
        "size": {"width": 1280, "height": 800},
        "theme": "pro",
        "states": [{"id": "pencil", "title": "Pencil tool", "steps": [{"method": "ui.set", "params": {"tool": "Pencil"}}]}],
    });
    let client_doc = doc.clone();
    let client = std::thread::spawn(move || {
        let mut client = ControlClient::connect(addr, TOKEN).expect("connected");
        capture_state(&mut client, &client_doc, &client_doc["states"][0], "new")
    });
    // Each request is waited for as it arrives and then taken through the channel, as the app's frame takes it.
    let (forward, forwarded) = channel();
    let mut channel = ControlChannel::new(forwarded);
    let mut seen: Vec<String> = Vec::new();
    while seen.len() < 4 {
        forward.send(requests.recv_timeout(HANG).expect("a request")).expect("forwarded");
        let req = channel.next_request().expect("the forwarded request is dispatched");
        seen.push(format!("{} {}", req.method, req.params));
        let reply = match req.method.as_str() {
            "ui.screenshot" => Reply::from_result(Ok(json!({"path": req.params["path"], "width": 1280, "height": 800}))),
            _ => Reply::from_result(Ok(Value::Null)),
        };
        channel.settle(req, reply, None, 0.0);
    }
    let reply = client.join().expect("client ran").expect("the capture replied");
    assert_eq!(
        seen,
        [
            r#"ui.resize {"height":800,"width":1280}"#,
            r#"ui.set {"theme":"pro"}"#,
            r#"ui.set {"tool":"Pencil"}"#,
            r#"ui.screenshot {"path":"new-pencil.png"}"#,
        ]
    );
    assert_eq!(reply, json!({"path": "new-pencil.png", "width": 1280, "height": 800}));
}

/// Connects and authenticates with the one-frame token.
fn authenticated(addr: SocketAddr) -> (TcpStream, BufReader<TcpStream>) {
    let mut stream = TcpStream::connect(addr).expect("connected");
    stream.set_read_timeout(Some(HANG)).expect("timeout");
    let mut reader = BufReader::new(stream.try_clone().expect("cloned"));
    writeln!(stream, "{}", json!({"id": "auth", "method": "auth", "params": {"token": TOKEN}})).expect("written");
    assert_eq!(read_json(&mut reader).expect("a reply")["ok"], true);
    (stream, reader)
}

/// A complete request at the byte limit reaches the app and receives its reply.
#[trial]
fn a_request_at_the_limit_is_served() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let handler = answer_one_ping(rx);
    let (mut stream, mut reader) = authenticated(server.addr);
    let prefix = r#"{"id":2,"method":"test.ping","params":{"padding":""#;
    let suffix = "\"}}\n";
    let padding = "x".repeat(MAX_REQUEST_BYTES - prefix.len() - suffix.len());
    let line = format!("{prefix}{padding}{suffix}");
    assert_eq!(line.len(), MAX_REQUEST_BYTES);
    stream.write_all(line.as_bytes()).expect("written");
    let reply = read_json(&mut reader).expect("reply");
    assert_eq!(reply["id"], 2);
    assert_eq!(reply["result"], "pong");
    handler.join().expect("handler");
}

/// A reply over `MAX_RESPONSE_BYTES` becomes an error reply with the request's id on its own line, and the next
/// request on the connection is still served.
#[trial]
fn an_oversized_reply_keeps_its_framing_and_id_and_the_connection_serves_on() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let handler = std::thread::spawn(move || {
        let first = rx.recv_timeout(HANG).expect("a request");
        assert_eq!(first.method, "test.large");
        assert!(first.deadline.is_some_and(|d| d > motion::now()), "native requests carry their reply deadline");
        first.reply.send(json!({"ok": true, "result": "x".repeat(MAX_RESPONSE_BYTES)})).expect("replied");
        let second = rx.recv_timeout(HANG).expect("a request");
        assert_eq!(second.method, "test.small");
        second.reply.send(json!({"ok": true, "result": "still serving"})).expect("replied");
    });
    let (mut stream, mut reader) = authenticated(server.addr);
    writeln!(stream, "{}", json!({"id": 2, "method": "test.large"})).expect("written");
    let rejected = read_json(&mut reader).expect("a reply");
    assert_eq!(rejected["id"], 2);
    assert_eq!(rejected["ok"], false);
    assert!(rejected["error"].as_str().expect("an error").contains("operation may have completed"), "{rejected}");
    writeln!(stream, "{}", json!({"id": 3, "method": "test.small"})).expect("written");
    let accepted = read_json(&mut reader).expect("a reply");
    assert_eq!(accepted["id"], 3);
    assert_eq!(accepted["result"], "still serving");
    handler.join().expect("handler ran");
}

/// A request that isn't valid JSON is answered with `id: null` and a `bad JSON` error, and the connection keeps
/// serving.
#[trial]
fn a_bad_json_request_gets_a_null_id_and_the_connection_serves_on() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let handler = std::thread::spawn(move || {
        let req = rx.recv_timeout(HANG).expect("a request");
        assert_eq!(req.method, "test.after");
        req.reply.send(json!({"ok": true, "result": "still serving"})).expect("replied");
    });
    let (mut stream, mut reader) = authenticated(server.addr);
    writeln!(stream, "{{not json}}").expect("written");
    let bad = read_json(&mut reader).expect("a reply");
    let bad = bad.as_object().expect("an object");
    assert_eq!(bad.get("id"), Some(&Value::Null), "{bad:?}");
    assert_eq!(bad.get("ok"), Some(&Value::Bool(false)));
    assert!(bad.get("error").and_then(Value::as_str).expect("an error").starts_with("bad JSON: "), "{bad:?}");
    writeln!(stream, "{}", json!({"id": 7, "method": "test.after"})).expect("written");
    let after = read_json(&mut reader).expect("a reply");
    assert_eq!(after["id"], 7);
    assert_eq!(after["result"], "still serving");
    handler.join().expect("handler ran");
}

/// A second `auth` on an authenticated connection is refused as already authenticated without reaching the app, and
/// the connection keeps serving.
#[trial]
fn a_repeated_auth_is_answered_already_authenticated_without_dispatching() {
    let (rx, server) = server::listen(0, TOKEN.into(), host()).expect("started");
    let handler = std::thread::spawn(move || {
        let req = rx.recv_timeout(HANG).expect("a request");
        assert_eq!(req.method, "test.after", "a repeated auth must not reach the app");
        req.reply.send(json!({"ok": true, "result": "still serving"})).expect("replied");
    });
    let (mut stream, mut reader) = authenticated(server.addr);
    writeln!(stream, "{}", json!({"id": "again", "method": "auth", "params": {"token": TOKEN}})).expect("written");
    let again = read_json(&mut reader).expect("a reply");
    assert_eq!(again["id"], "again");
    assert_eq!(again["ok"], false);
    assert_eq!(again["error"], "already authenticated");
    writeln!(stream, "{}", json!({"id": 9, "method": "test.after"})).expect("written");
    let after = read_json(&mut reader).expect("a reply");
    assert_eq!(after["id"], 9);
    assert_eq!(after["result"], "still serving");
    handler.join().expect("handler ran");
}

/// Ported from WordCraft (#7317). A request that is complete JSON but ends at EOF with no newline (the client wrote it
/// and shut its end down) still reaches the app and is answered: a client cannot know it was dropped.
#[trial]
fn a_complete_json_request_at_eof_can_reach_the_app() {
    let (rx, server, ended) = serve_counting_ends();
    let handler = std::thread::spawn(move || {
        let req = rx.recv_timeout(HANG).expect("the request reached the app");
        assert_eq!(req.method, "test.once");
        req.reply.send(json!({"ok": true, "result": "once"})).expect("replied");
        rx
    });
    let (mut stream, mut reader) = authenticated(server.addr);
    stream.write_all(json!({"id": 3, "method": "test.once"}).to_string().as_bytes()).expect("written");
    stream.shutdown(std::net::Shutdown::Write).expect("shut down");
    let reply = read_json(&mut reader).expect("a reply");
    assert_eq!((&reply["id"], &reply["result"]), (&json!(3), &json!("once")));
    let mut rest = String::new();
    assert_eq!(reader.read_line(&mut rest).expect("closed, not timed out"), 0, "closed after the last request: {rest:?}");
    let rx = handler.join().expect("handler ran");
    assert!(nothing_more_dispatched(&rx, server, &ended, 1), "it ran exactly once");
}

/// Connections that never authenticate do not keep a client with the token out: when as many wait as the server lets
/// wait, a new connection closes the one that has waited longest, and authenticated clients stay connected.
#[trial]
fn a_client_with_the_token_is_served_while_silent_connections_fill_every_waiting_place() {
    // As many as may wait to authenticate.
    const WAITING: usize = 16;
    // The server's clock stands still, so no silent connection reaches the authentication deadline.
    let (rx, server, ended) = serve_counting_ends();
    let silent_peer = || {
        let stream = TcpStream::connect(server.addr).expect("connected");
        stream.set_read_timeout(Some(HANG)).expect("timeout");
        stream
    };
    let mut connections = 0;
    let silent = craft_testkit::waiting::fill_waiting_places(
        WAITING,
        || {
            connections += 1;
            silent_peer()
        },
        || authenticated(server.addr),
        |(client, reader)| {
            writeln!(client, "{}", json!({"id": 2, "method": "auth"})).expect("written");
            assert_eq!(read_json(reader).expect("a reply")["id"], 2, "the authenticated client is still served");
        },
    );
    drop(silent);
    // The two clients ended too.
    assert!(nothing_more_dispatched(&rx, server, &ended, connections + 2), "nothing was dispatched");
}

/// All requests of a connection carry one id, which no other connection gets. The id is reported when that connection
/// has ended, with a frame for the app to see it in; a connection that never authenticated is not reported.
#[trial]
fn requests_name_their_connection_and_its_end_is_reported() {
    let ctx = Context::default();
    let frames = Arc::new(AtomicUsize::new(0));
    let asked = Arc::clone(&frames);
    ctx.set_repaint_observer(move |_| {
        asked.fetch_add(1, Ordering::Relaxed);
    });
    let (ended, connection_ended) = channel();
    let (gone, disconnected) = channel();
    let limits = ServerLimits::default().auth_deadline(HANG).pickup_deadline(HANG);
    let options = ServeOptions::from(limits).ended(ended).disconnected(gone);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let (rx, server) = server::serve_with(listener, TOKEN.into(), WindowHost::of(&ctx), options).expect("started");
    let ask = |(stream, reader): &mut (TcpStream, BufReader<TcpStream>)| {
        writeln!(stream, "{}", json!({"id": 1, "method": "test.ping"})).expect("written");
        let request = rx.recv_timeout(HANG).expect("a request");
        request.reply.send(json!({"ok": true})).expect("replied");
        assert_eq!(read_json(reader).expect("a reply")["ok"], true);
        request.connection.expect("the request names its connection")
    };
    let end = || connection_ended.recv_timeout(HANG).expect("a connection ended");

    let (mut first, mut second) = (authenticated(server.addr), authenticated(server.addr));
    let (first_id, second_id) = (ask(&mut first), ask(&mut second));
    assert_ne!(first_id, second_id);
    assert_eq!(ask(&mut first), first_id, "a later request names the same connection");

    frames.store(0, Ordering::Relaxed);
    drop(TcpStream::connect(server.addr).expect("connected"));
    end();
    assert!(disconnected.try_recv().is_err(), "a connection that never authenticated is not reported");
    assert_eq!(frames.load(Ordering::Relaxed), 0);

    drop(first);
    end();
    assert_eq!(disconnected.try_iter().collect::<Vec<_>>(), std::slice::from_ref(&first_id));
    assert!(frames.load(Ordering::Relaxed) > 0, "the app gets a frame to see the end in");

    let mut third = authenticated(server.addr);
    let third_id = ask(&mut third);
    assert!(third_id != first_id && third_id != second_id, "an id is not used again");
    assert_eq!(ask(&mut second), second_id);
    drop(second);
    end();
    assert_eq!(disconnected.try_iter().collect::<Vec<_>>(), [second_id]);
}

/// A request's reply is a plain `Sender<ControlResponse>`: an app may swap in its own channel (to read the answer
/// itself and pass it on later) and send on the one it took out.
#[trial]
fn a_requests_reply_is_a_plain_sender_the_app_can_swap() {
    let (mut req, original) = ControlRequest::new("ui.click", json!({}));
    let (mine, answers): (std::sync::mpsc::Sender<ControlResponse>, Receiver<ControlResponse>) = channel();
    let taken = std::mem::replace(&mut req.reply, mine);
    req.reply.send(json!({"ok": true, "result": "first"})).expect("the swapped-in channel takes the reply");
    assert_eq!(answers.recv_timeout(Duration::from_secs(1)), Ok(json!({"ok": true, "result": "first"})));
    taken.send(json!({"ok": true, "result": "passed on"})).expect("the original sender still reaches the transport");
    assert_eq!(original.recv_timeout(Duration::from_secs(1)), Ok(json!({"ok": true, "result": "passed on"})));
}
