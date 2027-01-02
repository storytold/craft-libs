//! Behaviour tests of `client`.
// Unwrapping, expecting and panicking on failure is fine in tests, unlike in shipped code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_ui::testing::trial;
use serde_json::json;

#[allow(clippy::wildcard_imports, reason = "tests use most of the module under test and its helpers")]
use super::*;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Writes `reply` and its newline in one write. `writeln!` on a bare stream writes in pieces, so the client can see
/// part of a line and close the connection before the rest is sent.
fn say(out: &mut impl std::io::Write, reply: serde_json::Value) -> std::io::Result<()> {
    out.write_all(format!("{reply}\n").as_bytes())
}

// call returns Ok(result) for ok replies and Err(error) otherwise.

// A stale reply left by a timed-out call is skipped, and a transport failure closes the client.
#[trial]
fn replies_are_matched_by_id() {
    use std::io::BufRead;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(&stream);
        let mut out = &stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        say(&mut out, json!({"id": 1, "ok": true})).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        say(&mut out, json!({"id": 99, "ok": true, "result": "stale"})).unwrap();
        say(&mut out, json!({"id": 2, "ok": true, "result": "fresh"})).unwrap();
        // Closing the connection ends the third call.
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    assert_eq!(client.call("a", json!({})), Ok(json!("fresh")));
    server.join().unwrap();
    assert!(client.call("b", json!({})).is_err(), "the closed connection fails the call");
    assert_eq!(client.call("c", json!({})), Err("connection closed".to_string()), "a failed client stays closed");
}

// A refusal the app answers as an object reaches the caller as its JSON text.
#[trial]
fn an_object_error_is_kept_as_json_text() {
    use std::io::BufRead;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(&stream);
        let mut out = &stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        say(&mut out, json!({"id": 1, "ok": true})).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        say(&mut out, json!({"id": 2, "ok": false, "error": {"error": "invalid", "detail": "ops[0].seed"}})).unwrap();
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    let error = client.call("a", json!({})).unwrap_err();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&error).unwrap(), json!({"error": "invalid", "detail": "ops[0].seed"}));
    server.join().unwrap();
}

// A cancelled wait gives up on a reply that never comes and closes the connection, so a late reply can't answer a
// later call.
#[trial]
fn a_cancelled_call_stops_waiting_and_closes_the_connection() {
    use std::io::BufRead;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(&stream);
        let mut out = &stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        say(&mut out, json!({"id": 1, "ok": true})).unwrap();
        // The call is read and never answered while the client waits.
        line.clear();
        reader.read_line(&mut line).unwrap();
        wait.recv().unwrap();
        say(&mut out, json!({"id": 2, "ok": true, "result": "late"})).ok();
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    let asked = std::cell::Cell::new(0);
    let cancelled = || {
        asked.set(asked.get() + 1);
        asked.get() > 1
    };
    assert_eq!(client.call_until("slow", json!({}), &cancelled), Err("cancelled".to_string()));
    assert!(client.is_broken(), "a cancelled call closes the connection");
    done.send(()).unwrap();
    server.join().unwrap();
    assert_eq!(client.call("next", json!({})), Err("connection closed".to_string()), "the late reply answers nothing");
}

// A connection the server closed, or one holding a line no call asked for, is unusable: the next
// call sends nothing and fails, so the caller reconnects instead of reading the wrong answer.
#[trial]
fn an_unasked_line_makes_the_connection_unusable_before_sending() {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (said, wait) = std::sync::mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(&stream);
        let mut out = &stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        say(&mut out, json!({"id": 1, "ok": true})).unwrap();
        wait.recv().unwrap();
        say(&mut out, json!({"id": null, "ok": false, "error": "idle connection closed"})).unwrap();
        out.flush().unwrap();
        // The client's close shows as an end of input or, with the unread line, a reset.
        line.clear();
        reader.read_line(&mut line).ok().filter(|&read| read > 0).map(|_| line)
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    assert!(client.is_usable(), "an idle connection with nothing pending is usable");
    said.send(()).unwrap();
    // A blocking peek (under the client's read timeout) returns once the line has arrived.
    assert!(client.socket().peek(&mut [0]).unwrap() > 0, "the unasked line arrived");
    assert!(!client.is_usable(), "the unasked line makes the connection unusable");
    assert_eq!(client.call("next", json!({})), Err("connection closed".to_string()));
    assert!(client.is_broken(), "the unusable connection is closed");
    assert_eq!(server.join().unwrap(), None, "the call sent nothing");
}

// A server that refuses a connection at accept writes why and closes: the sign-in reads that waiting line as its
// answer, so the caller learns the reason, and sends nothing.
#[trial]
fn a_refusal_waiting_at_sign_in_is_the_reason_connect_gives() {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = std::io::BufReader::new(&stream);
        let mut out = &stream;
        say(&mut out, json!({"id": null, "ok": false, "error": "connection limit reached"})).unwrap();
        out.flush().unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).ok().filter(|&read| read > 0).map(|_| line)
    });
    let stream = std::net::TcpStream::connect(addr).unwrap();
    // A hang guard only: the server thread writes the refusal without waiting on a timer, so a run that works never
    // reaches the limit.
    stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
    assert!(stream.peek(&mut [0]).unwrap() > 0, "the refusal is waiting before the sign-in");
    let signed = ControlClient::over(stream).unwrap().sign_in(TOKEN, Limits::default());
    assert_eq!(signed.err(), Some(ConnectError::Refused("connection limit reached".into())));
    assert_eq!(server.join().unwrap(), None, "the sign-in sent nothing");
}

// Even complete JSON cannot confirm a mutation when the peer closes before the frame's newline.
#[trial]
fn a_reply_cut_off_before_its_newline_is_a_lost_reply() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let mut reader = std::io::BufReader::new(&stream);
        let mut out = &stream;
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        say(&mut out, json!({"id": 1, "ok": true})).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        let reply = json!({"id": request["id"], "ok": true, "result": "completed"});
        out.write_all(reply.to_string().as_bytes()).unwrap();
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    assert!(client.call("engine.execute", json!({})).is_err(), "a cut-off reply cannot confirm the mutation");
    assert!(client.is_broken(), "the incomplete frame invalidates the connection");
    server.join().unwrap();
}

/// A deadline that no test reaches.
fn in_an_hour() -> Instant {
    Instant::now() + Duration::from_secs(3600)
}

/// Starts a server for one connection that answers the one-frame sign-in and then hands the connection, and the
/// reader it read the sign-in through, to `then`.
fn after_sign_in(
    then: impl FnOnce(&std::net::TcpStream, &mut BufReader<&std::net::TcpStream>) + Send + 'static,
) -> (SocketAddr, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&stream);
        reader.read_line(&mut String::new()).unwrap();
        say(&mut &stream, json!({"id": 1, "ok": true})).unwrap();
        then(&stream, &mut reader);
    });
    (addr, server)
}

/// A request much longer than the socket buffers of both ends together.
fn long_request() -> Value {
    json!({"padding": "x".repeat(16 << 20)})
}

// A sign-in that the server leaves without an answer ends once it is cancelled, at each step of both sign-ins.
#[trial]
fn a_sign_in_without_an_answer_is_cancelled() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for (challenged, answers) in [(false, 0), (true, 0), (true, 1)] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let silent = std::sync::Arc::new(AtomicBool::new(false));
        let is_silent = silent.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut handshake = crate::security::ServerHandshake::new();
            let mut line = String::new();
            for _ in 0..answers {
                reader.read_line(&mut line).unwrap();
                say(&mut &stream, handshake.reply(&line, TOKEN).0).unwrap();
                line.clear();
            }
            reader.read_line(&mut line).unwrap();
            silent.store(true, Ordering::Release);
            // Ends when the test drops the sender.
            wait.recv().ok();
            line
        });
        let cancelled = || is_silent.load(Ordering::Acquire);
        let signed = if challenged {
            ControlClient::connect_challenged_until(addr, TOKEN, in_an_hour(), &cancelled)
        } else {
            ControlClient::connect_until(addr, TOKEN, in_an_hour(), &cancelled)
        };
        let row = format!("challenged: {challenged}, answers: {answers}");
        assert_eq!(signed.err(), Some(ConnectError::Transport("cancelled".into())), "{row}");
        drop(done);
        let unanswered: Value = serde_json::from_str(&server.join().unwrap()).unwrap();
        let method = if challenged && answers == 0 { CHALLENGE_METHOD } else { AUTH_METHOD };
        assert_eq!(unanswered["method"], method, "{row}");
    }
}

// A sign-in that is cancelled or late before it starts makes no connection.
#[trial]
fn a_sign_in_that_is_over_before_it_starts_makes_no_connection() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    for (deadline, cancelled, why) in [(in_an_hour(), true, "cancelled"), (Instant::now(), false, "timed out connecting")] {
        let signed = [
            ControlClient::connect_until(addr, TOKEN, deadline, &|| cancelled),
            ControlClient::connect_challenged_until(addr, TOKEN, deadline, &|| cancelled),
        ];
        for signed in signed {
            assert_eq!(signed.err(), Some(ConnectError::Transport(why.into())));
        }
        assert_eq!(listener.accept().map(drop).map_err(|e| e.kind()), Err(ErrorKind::WouldBlock), "{why}");
    }
}

// The deadline of a challenged sign-in also ends the wait for the answer to the proof.
#[trial]
fn one_deadline_covers_both_answers_of_a_challenged_sign_in() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        // A client that waits past its deadline gets its answer then, and is signed in.
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let mut reader = BufReader::new(&stream);
        let mut handshake = crate::security::ServerHandshake::new();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        say(&mut &stream, handshake.reply(&line, TOKEN).0).unwrap();
        line.clear();
        reader.read_line(&mut line).unwrap();
        // The client's close ends this read.
        if reader.read_line(&mut String::new()).is_err_and(|e| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)) {
            say(&mut &stream, handshake.reply(&line, TOKEN).0).ok();
        }
    });
    let signed = ControlClient::connect_challenged_until(addr, TOKEN, Instant::now() + Duration::from_millis(500), &|| false);
    assert_eq!(signed.err(), Some(ConnectError::Transport("timed out waiting for the reply".into())));
    server.join().unwrap();
}

// An answer that arrives a byte at a time and never ends keeps the client neither past its deadline nor past a cancel.
#[trial]
fn an_answer_in_endless_parts_ends_at_the_deadline_or_a_cancel() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for (time, cancelled, why) in
        [(Duration::from_millis(500), false, "timed out waiting for the reply"), (Duration::from_secs(3600), true, "cancelled")]
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let answering = std::sync::Arc::new(AtomicBool::new(false));
        let is_answering = answering.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            BufReader::new(&stream).read_line(&mut String::new()).unwrap();
            // Ends when the client closes the connection.
            while (&stream).write_all(b" ").is_ok() {
                answering.store(true, Ordering::Release);
            }
        });
        let is_cancelled = || cancelled && is_answering.load(Ordering::Acquire);
        let limits = Limits { deadline: Some(Instant::now() + time), cancelled: Some(&is_cancelled) };
        let signed = ControlClient::over(stream).unwrap().sign_in(TOKEN, limits);
        assert_eq!(signed.err(), Some(ConnectError::Transport(why.into())));
        server.join().unwrap();
    }
}

// A call that is cancelled before it starts sends nothing.
#[trial]
fn a_call_cancelled_before_it_starts_sends_nothing() {
    let (addr, server) = after_sign_in(|_, reader| {
        let mut sent = String::new();
        reader.read_line(&mut sent).unwrap();
        assert_eq!(sent, "");
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    assert_eq!(client.call_until("open", json!({}), &|| true), Err("cancelled".to_string()));
    server.join().unwrap();
}

// A cancel ends a call while the server reads nothing of a request that is too long for the socket buffers.
#[trial]
fn a_request_the_server_does_not_read_is_cancelled() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let (count, counted) = std::sync::mpsc::channel();
    let arriving = std::sync::Arc::new(AtomicBool::new(false));
    let is_arriving = arriving.clone();
    let (addr, server) = after_sign_in(move |_, reader| {
        assert!(!reader.fill_buf().unwrap().is_empty(), "the request has begun to arrive");
        arriving.store(true, Ordering::Release);
        wait.recv().ok();
        let mut sent = Vec::new();
        // A reset instead of the end of the stream ends the reading too.
        let _ = std::io::Read::read_to_end(reader, &mut sent);
        count.send(sent.len()).unwrap();
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    let cancelled = || is_arriving.load(Ordering::Acquire);
    assert_eq!(client.call_until("open", long_request(), &cancelled), Err("cancelled".to_string()));
    assert!(client.is_broken(), "a partly sent request closes the connection");
    drop(done);
    assert!(counted.recv().unwrap() < 16 << 20, "the cancel came while the request was being sent");
    server.join().unwrap();
}

// A request that is too long for the socket buffers arrives whole and gets its reply.
#[trial]
fn a_long_request_arrives_whole() {
    let (addr, server) = after_sign_in(|stream, reader| {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        let whole = request["params"] == long_request();
        say(&mut &*stream, json!({"id": request["id"], "ok": true, "result": whole})).unwrap();
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    assert_eq!(client.call("open", long_request()), Ok(json!(true)));
    server.join().unwrap();
}

// A server that refuses a request, reads no more of it and waits for the client to close: the call gives the refusal
// while the socket takes no more bytes. An answer that is no refusal is a transport failure.
#[trial]
fn a_refusal_is_read_while_the_request_is_stuck() {
    let early = "the server answered before the whole request was sent";
    for (answer, error, broken) in [(json!({"id": null, "ok": false, "error": "busy"}), "busy", false), (json!({}), early, true)] {
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let (addr, server) = after_sign_in(move |stream, reader| {
            assert!(!reader.fill_buf().unwrap().is_empty(), "the request has begun to arrive");
            say(&mut &*stream, answer).unwrap();
            stream.shutdown(std::net::Shutdown::Write).unwrap();
            // Ends when the test drops the sender.
            wait.recv().ok();
        });
        let mut client = ControlClient::connect(addr, TOKEN).unwrap();
        assert_eq!(client.call("open", long_request()), Err(error.to_string()));
        assert_eq!((client.is_broken(), client.is_usable()), (broken, false), "{error}");
        drop(done);
        server.join().unwrap();
    }
}

// A cancel while only the start of a refusal has arrived is reported as the cancel.
#[trial]
fn a_cancel_ends_the_wait_for_the_rest_of_a_refusal() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let started = std::sync::Arc::new(AtomicBool::new(false));
    let has_started = started.clone();
    let (addr, server) = after_sign_in(move |mut stream, reader| {
        assert!(!reader.fill_buf().unwrap().is_empty(), "the request has begun to arrive");
        stream.write_all(br#"{"id": null, "ok": false"#).unwrap();
        started.store(true, Ordering::Release);
        // Ends when the test drops the sender.
        wait.recv().ok();
    });
    let mut client = ControlClient::connect(addr, TOKEN).unwrap();
    // The first time it is asked after the start has arrived, the client may still be sending.
    let asked = std::cell::Cell::new(0);
    let cancelled = || {
        if has_started.load(Ordering::Acquire) {
            asked.set(asked.get() + 1);
        }
        asked.get() > 1
    };
    assert_eq!(client.call_until("open", long_request(), &cancelled), Err("cancelled".to_string()));
    assert!(client.is_broken(), "the cancelled call closes the connection");
    drop(done);
    server.join().unwrap();
}

// A server that refuses a request and closes before it has read all of it: the call gives the refusal and the client
// is not broken, so its caller knows that the request did not run. Any other line leaves the lost connection as the
// error. Windows drops what arrived before a reset, so the refusal can't be read there.
#[cfg(unix)]
#[trial]
fn a_refusal_sent_before_the_whole_request_was_read_is_the_calls_error() {
    let refused = "request exceeds 1024 bytes";
    for (answer, refusal) in [
        (Some(json!({"id": null, "ok": false, "error": refused})), true),
        (Some(json!({"id": 2, "ok": false, "error": refused})), true),
        (Some(json!({"id": 99, "ok": false, "error": refused})), false),
        (Some(json!({"id": 2, "ok": true, "result": "done"})), false),
        (Some(json!({"id": 2, "error": refused})), false),
        (Some(json!({"ok": false, "error": refused})), false),
        (None, false),
    ] {
        let row = format!("{answer:?}");
        // The connection closes with most of the request unread, which resets it.
        let (addr, server) = after_sign_in(move |stream, reader| {
            assert!(!reader.fill_buf().unwrap().is_empty(), "the request has begun to arrive");
            if let Some(answer) = answer {
                say(&mut &*stream, answer).unwrap();
            }
        });
        let mut client = ControlClient::connect(addr, TOKEN).unwrap();
        let error = client.call("open", long_request()).unwrap_err();
        server.join().unwrap();
        assert_eq!((error == refused, client.is_broken()), (refusal, !refusal), "{row}: {error}");
        assert!(!client.is_usable(), "{row}: part of the request was sent");
        assert_eq!(client.call("next", json!({})), Err("connection closed".to_string()), "{row}");
    }
}

// A child process the client's program starts while it is connected gets no handle to the connection, so dropping
// the client closes it for the server at once (#5346).
#[trial]
fn a_child_process_does_not_keep_a_dropped_client_connection_open() {
    use std::io::BufRead;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    // Reads and writes through the accepted socket only, so the child gets no handle to this end either.
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        // A hang guard only: a close is read at once, so a run that works never reaches it.
        stream.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
        let mut reader = std::io::BufReader::new(&stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        say(&mut &stream, json!({"id": 1, "ok": true})).unwrap();
        line.clear();
        match reader.read_line(&mut line) {
            Ok(read) => read == 0,
            Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
        }
    });
    // The sign-in is a round trip: the client is connected when the child starts.
    let client = ControlClient::connect(addr, TOKEN).unwrap();
    // It runs until its input closes.
    let mut child = std::process::Command::new(if cfg!(windows) { "sort" } else { "cat" })
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    drop(client);
    let closed = server.join().unwrap();
    assert!(child.try_wait().unwrap().is_none(), "the child process ended first");
    drop(child.stdin.take());
    child.wait().unwrap();
    assert!(closed, "the dropped client's connection stayed open while a child process ran");
}
