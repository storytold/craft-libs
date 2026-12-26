//! Connection limits and partial-line handling. Each test asserts the secure behavior: silent
//! peers cannot fill the server, and a line that arrives in pieces is not lost.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use craft_ipc::server::{Activate, Activation, ControlSink, Extensions, FrameOpen, Frames, Limits, Server, ServerConfig};
use craft_ipc::{LinkError, RuntimeDir};

struct Sink;
impl ControlSink for Sink {
    fn submit(&self, _method: String, _params: Value) -> Option<std::sync::mpsc::Receiver<Value>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(json!({}));
        Some(rx)
    }
}
struct NoActivate;
impl Activate for NoActivate {
    fn activate(&self, _t: Option<String>, _p: Option<u32>, _o: Option<Value>) -> Activation {
        Activation::No
    }
}
struct NoFrames;
impl Frames for NoFrames {
    fn open(&self, _p: &serde_json::Map<String, Value>) -> Result<FrameOpen, LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }
    fn render(&self, _t: &str, _h: &Value) -> Result<(Value, Vec<u8>), LinkError> {
        Err(LinkError::NotReady("no frames".into()))
    }
    fn close_ticket(&self, _t: &str) {}
}

fn boot_with(label: &str, limits: Limits) -> (Server, PathBuf, String, PathBuf) {
    let dir = std::env::temp_dir().join(format!("cl-ipc-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let runtime = RuntimeDir::at(&dir).unwrap();
    let server = Server::start_with_limits(
        ServerConfig {
            app: "ec".into(),
            app_version: "0.0.1".into(),
            instance: None,
            runtime: Some(runtime),
            tcp_port: None,
            sink: Arc::new(Sink),
            activate: Arc::new(NoActivate),
            frames: Arc::new(NoFrames),
        },
        Extensions::default(),
        limits,
    )
    .unwrap();
    let socket = match &server.record().endpoint {
        craft_ipc::Endpoint::Unix { path } => PathBuf::from(path),
        other => panic!("unix endpoint expected, got {other:?}"),
    };
    let token = server.record().token.clone();
    (server, socket, token, dir)
}

fn boot(label: &str) -> (Server, PathBuf, String, PathBuf) {
    boot_with(label, Limits::default())
}

fn auth_line(token: &str) -> String {
    format!("{{\"id\":0,\"method\":\"auth\",\"params\":{{\"token\":\"{token}\"}}}}\n")
}

const HELLO: &str = "{\"id\":1,\"method\":\"link.hello\",\"params\":{\"protocol\":{\"min\":1,\"max\":1}}}\n";

fn arm_read_timeout(stream: &UnixStream, secs: u64) {
    let result = stream.set_read_timeout(Some(Duration::from_secs(secs)));
    // Darwin refuses socket options after shutdown. The queued denial/EOF can still be read.
    #[cfg(target_os = "macos")]
    if result.as_ref().is_err_and(|err| err.raw_os_error() == Some(libc::EINVAL)) {
        return;
    }
    result.unwrap();
}

fn read_text(stream: &mut UnixStream, secs: u64) -> String {
    arm_read_timeout(stream, secs);
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    text
}

/// Like [`read_text`], and also whether the server closed the connection. `false` means the read
/// timeout passed with the connection still open.
fn read_until_closed(stream: &mut UnixStream, secs: u64) -> (String, bool) {
    arm_read_timeout(stream, secs);
    let mut text = String::new();
    let closed = match stream.read_to_string(&mut text) {
        Ok(_) => true,
        Err(err) => !matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
    };
    (text, closed)
}

fn next_line(reader: &mut BufReader<UnixStream>) -> String {
    let mut line = String::new();
    arm_read_timeout(reader.get_ref(), 5);
    reader.read_line(&mut line).unwrap();
    line
}

/// The server's answer to a new client that authenticates. The server closes a connection just before
/// it frees the slot, so a client that connects right after a close may still be refused and asks
/// again. A pool that never frees a slot ends with the refusal, after 20 seconds.
fn auth_answer_once_a_slot_is_free(socket: &Path, token: &str) -> String {
    let give_up = Instant::now() + Duration::from_secs(20);
    loop {
        let mut client = UnixStream::connect(socket).unwrap();
        // A refused connection may be closed before the line is written. The refusal can still be read.
        let _ = client.write_all(auth_line(token).as_bytes());
        let line = next_line(&mut BufReader::new(client));
        if !line.contains("too many unauthenticated connections") || Instant::now() >= give_up {
            return line;
        }
    }
}

/// 16 silent connections must not lock the legitimate client out. At most 4 unauthenticated
/// connections are admitted, the rest are refused at once, and the admitted ones are closed at the
/// auth deadline. A client that authenticated before the flood keeps working.
#[test]
fn silent_connections_cannot_lock_out_clients() {
    let (server, socket, token, dir) = boot("slots");
    let early = UnixStream::connect(&socket).unwrap();
    let mut early_writer = early.try_clone().unwrap();
    let mut early_reader = BufReader::new(early);
    early_writer.write_all(auth_line(&token).as_bytes()).unwrap();
    assert!(next_line(&mut early_reader).contains("authenticated"));

    let mut hogs = Vec::new();
    for _ in 0..16 {
        hogs.push(UnixStream::connect(&socket).unwrap());
    }
    // The authenticated client still gets its answer while the flood is open.
    early_writer.write_all(HELLO.as_bytes()).unwrap();
    let line = next_line(&mut early_reader);
    assert!(line.contains("\"ok\":true"), "authenticated client lost service: {line:?}");

    // At the auth deadline every silent connection is closed and a new client is served.
    for hog in &mut hogs {
        let (text, closed) = read_until_closed(hog, 10);
        assert!(!text.contains("\"authenticated\""), "{text:?}");
        assert!(closed, "a silent connection stayed open: {text:?}");
    }
    let line = auth_answer_once_a_slot_is_free(&socket, &token);
    assert!(line.contains("\"authenticated\""), "legitimate client was not served: {line:?}");
    drop(hogs);
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// the unauthenticated pool is small, and the refusal for an extra peer is immediate.
#[test]
fn unauthenticated_peers_beyond_the_cap_are_refused_at_once() {
    // The auth deadline is far off, so only authenticating frees a slot.
    let limits = Limits { max_unauthenticated: 2, auth_deadline: Duration::from_secs(600), ..Limits::default() };
    let (server, socket, token, dir) = boot_with("unauth-cap", limits);
    let mut a = UnixStream::connect(&socket).unwrap();
    let b = UnixStream::connect(&socket).unwrap();
    // One thread accepts connections in the order they were made, and admits or refuses each before
    // the next. The third one's refusal shows that the first two hold the slots.
    let mut third = UnixStream::connect(&socket).unwrap();
    let (text, closed) = read_until_closed(&mut third, 5);
    assert!(text.contains("too many unauthenticated connections"), "{text:?}");
    assert!(closed, "the refused connection stayed open: {text:?}");
    // Authenticating frees an unauthenticated slot. The server frees it after the auth reply and
    // before it reads the next request, so the hello reply shows that the slot is free.
    a.write_all(auth_line(&token).as_bytes()).unwrap();
    a.write_all(HELLO.as_bytes()).unwrap();
    let mut reader = BufReader::new(a);
    // The quotes tell the reply apart from "too many unauthenticated connections".
    assert!(next_line(&mut reader).contains("\"authenticated\""));
    let line = next_line(&mut reader);
    assert!(line.contains("\"ok\":true"), "{line:?}");
    let mut fourth = UnixStream::connect(&socket).unwrap();
    fourth.write_all(auth_line(&token).as_bytes()).unwrap();
    let mut reader = BufReader::new(fourth);
    let line = next_line(&mut reader);
    assert!(line.contains("\"authenticated\""), "the freed slot was not given out: {line:?}");
    drop(b);
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// a connection that sends no auth line is closed after the deadline (default 2 s).
#[test]
fn silent_connection_is_closed_at_the_auth_deadline() {
    let (server, socket, _token, dir) = boot("deadline");
    let mut s = UnixStream::connect(&socket).unwrap();
    let start = std::time::Instant::now();
    let text = read_text(&mut s, 6);
    let waited = start.elapsed();
    assert!(text.contains("authentication required"), "{text:?}");
    assert!(waited < Duration::from_secs(4), "closed after {waited:?}"); // time-bound: allow(the 2 s default auth deadline is the subject)
    assert!(waited >= Duration::from_millis(1500), "closed too early: {waited:?}");
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// an auth line that completes after the deadline does not authenticate, even when it lands
/// between two read polls (250 ms apart) and the poll has not yet seen the deadline pass.
#[test]
fn an_auth_line_that_completes_after_the_deadline_is_refused() {
    let limits = Limits { auth_deadline: Duration::from_millis(300), ..Limits::default() };
    let (server, socket, token, dir) = boot_with("lateauth", limits);
    let mut s = UnixStream::connect(&socket).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    if let Err(err) = s.write_all(auth_line(&token).as_bytes()) {
        assert!(
            matches!(err.kind(), std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::NotConnected),
            "{err}"
        );
    }
    let text = read_text(&mut s, 6);
    assert!(text.contains("authentication required"), "{text:?}");
    assert!(!text.contains("\"authenticated\""), "{text:?}");
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// An expired auth prefix closes on the partial-line limit, even when authentication has time left.
#[test]
fn an_auth_prefix_expires_before_the_auth_deadline() {
    let limits = Limits { partial_line: Duration::from_millis(100), auth_deadline: Duration::from_secs(30), ..Limits::default() };
    let (server, socket, token, dir) = boot_with("authprefix", limits);
    let mut s = UnixStream::connect(&socket).unwrap();
    let line = auth_line(&token);
    s.write_all(&line.as_bytes()[..20]).unwrap();
    // The longer auth deadline would outlast this read timeout without the partial-line guard.
    let (text, closed) = read_until_closed(&mut s, 3);
    assert!(text.contains("authentication required"), "{text:?}");
    assert!(!text.contains("\"authenticated\""), "{text:?}");
    assert!(closed, "the expired auth prefix stayed open: {text:?}");
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// a peer that starts a line and stalls is cut at the partial-line deadline.
#[test]
fn a_stalled_partial_line_is_closed() {
    let limits = Limits { partial_line: Duration::from_millis(800), ..Limits::default() };
    let (server, socket, token, dir) = boot_with("stall", limits);
    let mut s = UnixStream::connect(&socket).unwrap();
    s.write_all(auth_line(&token).as_bytes()).unwrap();
    s.write_all(b"{\"id\":1,\"method\":\"link.he").unwrap();
    // The 10 s default partial-line limit would outlast the 4 s read timeout.
    let (text, closed) = read_until_closed(&mut s, 4);
    assert!(text.contains("authenticated"), "{text:?}");
    assert!(text.contains("request line not finished in time"), "{text:?}");
    assert!(closed, "the stalled line stayed open: {text:?}");
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// an authenticated connection with no subscription and no traffic is closed at the idle limit.
/// A subscribed connection stays open.
#[test]
fn idle_connections_are_closed_but_subscribers_stay() {
    let limits = Limits { idle: Duration::from_millis(900), ..Limits::default() };
    let (server, socket, token, dir) = boot_with("idle", limits);
    let mut sub = UnixStream::connect(&socket).unwrap();
    let mut sub_reader = BufReader::new(sub.try_clone().unwrap());
    sub.write_all(auth_line(&token).as_bytes()).unwrap();
    sub.write_all(b"{\"id\":2,\"method\":\"events.subscribe\",\"params\":{\"events\":[\"doc.changed\"]}}\n").unwrap();
    assert!(next_line(&mut sub_reader).contains("authenticated"));
    let line = next_line(&mut sub_reader);
    assert!(line.contains("\"id\":2") && line.contains("\"ok\":true"), "{line:?}");
    // The subscriber sends nothing while two connections, one after the other, live out the idle
    // limit. That keeps it quiet for twice the limit.
    for _ in 0..2 {
        let mut idle = UnixStream::connect(&socket).unwrap();
        idle.write_all(auth_line(&token).as_bytes()).unwrap();
        // The one-hour default idle limit would outlast the 4 s read timeout.
        let (text, closed) = read_until_closed(&mut idle, 4);
        assert!(text.contains("authenticated"), "{text:?}");
        assert!(text.contains("idle connection closed"), "{text:?}");
        assert!(closed, "the idle connection stayed open: {text:?}");
    }
    // The subscriber is still served.
    sub.write_all(HELLO.as_bytes()).unwrap();
    let line = next_line(&mut sub_reader);
    assert!(line.contains("\"id\":1"), "subscriber was cut: {line:?}");
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// a request split at several points, with a pause longer than the 250 ms read poll, is served.
#[test]
fn a_line_split_across_the_250ms_read_poll_is_kept() {
    let (server, socket, token, dir) = boot("split");
    for cut in [1usize, 23, HELLO.len() - 2, HELLO.len() - 1] {
        let mut s = UnixStream::connect(&socket).unwrap();
        s.write_all(auth_line(&token).as_bytes()).unwrap();
        s.write_all(&HELLO.as_bytes()[..cut]).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        s.write_all(&HELLO.as_bytes()[cut..]).unwrap();
        let mut reader = BufReader::new(s);
        assert!(next_line(&mut reader).contains("authenticated"), "cut {cut}");
        let line = next_line(&mut reader);
        assert!(line.contains("\"ok\":true"), "cut {cut}: split request was not served: {line:?}");
    }
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// the auth line itself may arrive in pieces.
#[test]
fn an_auth_line_split_across_the_read_poll_is_kept() {
    let (server, socket, token, dir) = boot("authsplit");
    let mut s = UnixStream::connect(&socket).unwrap();
    let line = auth_line(&token);
    s.write_all(&line.as_bytes()[..20]).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    s.write_all(&line.as_bytes()[20..]).unwrap();
    let mut reader = BufReader::new(s);
    assert!(next_line(&mut reader).contains("authenticated"));
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}

/// Retrying a timely partial auth line must still validate its token.
#[test]
fn a_split_auth_line_with_the_wrong_token_is_refused() {
    let (server, socket, _token, dir) = boot("authsplitwrong");
    let mut s = UnixStream::connect(&socket).unwrap();
    let line = auth_line("wrong-token");
    s.write_all(&line.as_bytes()[..20]).unwrap();
    std::thread::sleep(Duration::from_millis(600));
    s.write_all(&line.as_bytes()[20..]).unwrap();
    let (text, closed) = read_until_closed(&mut s, 3);
    assert!(text.contains("authentication required"), "{text:?}");
    assert!(!text.contains("\"authenticated\""), "{text:?}");
    assert!(closed, "the invalid auth line stayed open: {text:?}");
    drop(server);
    let _ = std::fs::remove_dir_all(dir);
}
