//! The loopback JSON-lines TCP transport: one request per line, one reply per line.

use std::io::{BufReader, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;
use egui::ViewportId;
use serde_json::{Value, json};

use crate::control::{ControlRequest, PICKUP_DEADLINE, REPLY_DEADLINE, undrawn_error};
use crate::protocol::{MAX_RESPONSE_BYTES, write_reply};
use crate::security::{
    AUTH_DEADLINE, AuthDeadlineStream, AuthStep, ConnectionLimiter, ConnectionPermit, DeadlineClock, LineRead, MAX_CONNECTIONS, MAX_REQUEST_BYTES,
    ServerHandshake, configure_stream, read_bounded_line, real_clock, repeat_auth_reply,
};

/// Caps on authenticated request and reply lines, and the time a connection has to authenticate.
/// Before authentication, request lines stay capped at `MAX_REQUEST_BYTES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerLimits {
    /// The longest request line after authentication, including its terminating newline.
    pub max_request: usize,
    /// The longest reply line, including its terminating newline.
    pub max_response: usize,
    /// The time a connection has to authenticate.
    pub auth_deadline: Duration,
    /// The time a request waits for a frame to pick it up before it is withdrawn ([`PICKUP_DEADLINE`]).
    pub pickup_deadline: Duration,
}

impl Default for ServerLimits {
    fn default() -> Self {
        Self { max_request: MAX_REQUEST_BYTES, max_response: MAX_RESPONSE_BYTES, auth_deadline: AUTH_DEADLINE, pickup_deadline: PICKUP_DEADLINE }
    }
}

impl ServerLimits {
    /// Sets the longest authenticated request line, including its newline, without imposing a minimum.
    pub fn max_request(self, bytes: usize) -> Self {
        Self { max_request: bytes, ..self }
    }

    /// Sets the longest reply line, including its terminating newline, without imposing a minimum.
    pub fn max_response(self, bytes: usize) -> Self {
        Self { max_response: bytes, ..self }
    }

    /// Sets the time a connection has to authenticate.
    pub fn auth_deadline(self, d: Duration) -> Self {
        Self { auth_deadline: d, ..self }
    }

    /// Sets the time a request waits for a frame to pick it up.
    pub fn pickup_deadline(self, d: Duration) -> Self {
        Self { pickup_deadline: d, ..self }
    }
}

/// How [`serve_with`] runs a server: its [`ServerLimits`], the clock its authentication deadline and
/// the drain of a refused connection are read against, and a signal for each ended connection. A [`ServerLimits`] converts into the
/// options with the real clock and no signal.
#[non_exhaustive]
pub struct ServeOptions {
    /// The caps on lines and the time a connection has to authenticate.
    pub limits: ServerLimits,
    /// The clock the authentication deadline, and the drain of a connection refused at the
    /// connection limit, are read against.
    pub clock: DeadlineClock,
    /// Sent `()` each time a connection has ended: its request sender is dropped and its place under
    /// [`MAX_CONNECTIONS`] is free again.
    pub ended: Option<Sender<()>>,
}

impl ServeOptions {
    /// Sets the clock the authentication deadline, and the drain of a connection refused at the
    /// connection limit, are read against.
    pub fn clock(self, clock: DeadlineClock) -> Self {
        Self { clock, ..self }
    }

    /// Sets the sender that gets `()` each time a connection has ended.
    pub fn ended(self, ended: Sender<()>) -> Self {
        Self { ended: Some(ended), ..self }
    }
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServerLimits::default().into()
    }
}

impl From<ServerLimits> for ServeOptions {
    fn from(limits: ServerLimits) -> Self {
        Self { limits, clock: real_clock(), ended: None }
    }
}

impl std::fmt::Debug for ServeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServeOptions").field("limits", &self.limits).field("ended", &self.ended.is_some()).finish_non_exhaustive()
    }
}

/// Serves a listener under the supplied caps ([`ServerLimits`], or [`ServeOptions`] with a clock and an ended-connection
/// signal), waiting after failed accepts and bounding refused drains. A connection for which no thread can start is
/// refused with the reason, and the server goes on accepting.
pub fn serve_with(
    listener: TcpListener,
    token: String,
    host: WindowHost,
    options: impl Into<ServeOptions>,
) -> std::io::Result<(Receiver<ControlRequest>, Listening)> {
    serve_on(listener, token, host, options, |work| std::thread::Builder::new().name("control connection".into()).spawn(work).map(drop))
}

/// [`serve_with`], with `start` to run each connection on a thread or to say why none can start.
fn serve_on(
    listener: TcpListener,
    token: String,
    host: WindowHost,
    options: impl Into<ServeOptions>,
    start: impl Fn(Box<dyn FnOnce() + Send>) -> std::io::Result<()> + Send + 'static,
) -> std::io::Result<(Receiver<ControlRequest>, Listening)> {
    let ServeOptions { limits, clock, ended } = options.into();
    let (tx, rx) = channel::<ControlRequest>();
    let addr = listener.local_addr()?;
    // Inspection must work for the first request, before any connection has arrived.
    host.keep_access_tree();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let accept = std::thread::Builder::new().name("control server".into()).spawn(move || {
        let limiter = ConnectionLimiter::new(MAX_CONNECTIONS);
        let refusals = Refusals::new();
        let token = Arc::new(token);
        let refuse = |mut stream: TcpStream, why: &str| {
            if configure_stream(&stream).is_err()
                || write_reply(&mut stream, &json!({"id": null, "ok": false, "error": why}), limits.max_response).is_err()
                || stream.flush().is_err()
            {
                return;
            }
            discard_received(&stream);
            if let Some(permit) = refusals.try_acquire() {
                // A silent refused peer must not hold the accept thread through the linger.
                // Spawn failure drops the closure, releasing its permit and socket.
                let clock = Arc::clone(&clock);
                let _ = std::thread::Builder::new().name("control-refused".into()).spawn(move || {
                    let _permit = permit;
                    close_after_reply(&stream, &*clock);
                });
            }
        };
        for stream in accepted(listener.incoming(), || std::thread::sleep(ACCEPT_RETRY)) {
            if stopped.load(Ordering::Acquire) {
                break;
            }
            if limiter.is_full() {
                refuse(stream, "connection limit reached");
                continue;
            }
            // The thread starts first and is then given the connection and its place. When it can't start, the
            // connection is still here to refuse, and it took no place, so it never counts as the last live client.
            let (give, given) = channel::<(TcpStream, ConnectionPermit)>();
            let serving = (tx.clone(), host.clone(), Arc::clone(&token), Arc::clone(&clock), ended.clone());
            let started = start(Box::new(move || {
                let Ok((stream, permit)) = given.recv() else { return };
                let (tx, host, token, clock, ended) = serving;
                serve_connection(stream, &token, &tx, &host, limits, clock);
                drop(tx);
                // The last client's held input needs releasing; other live clients keep theirs.
                if permit.release() {
                    host.end_injection();
                }
                if let Some(ended) = ended {
                    let _ = ended.send(());
                }
            }));
            if started.is_err() {
                refuse(stream, "no thread can start for this connection");
                continue;
            }
            // Only this thread takes places, so the one that was free above still is.
            if let Some(permit) = limiter.try_acquire() {
                let _ = give.send((stream, permit));
            }
        }
    })?;
    Ok((rx, Listening { addr, stop, accept: Some(accept) }))
}

/// Reads and drops what a refused peer has sent so far, at most 64 KiB, without waiting for more. Closing a socket with
/// input left unread resets the connection, and the peer may then see the reset instead of the reply. This covers the
/// input already sent when no thread can start to drain the rest ([`close_after_reply`]).
fn discard_received(mut stream: &TcpStream) {
    if stream.set_nonblocking(true).is_err() {
        return;
    }
    let mut sink = [0; 1024];
    for _ in 0..64 {
        if !matches!(stream.read(&mut sink), Ok(1..)) {
            break;
        }
    }
    let _ = stream.set_nonblocking(false);
}

/// Binds `127.0.0.1:port` and serves it under the supplied limits.
pub fn listen_with(
    port: u16,
    token: String,
    host: WindowHost,
    options: impl Into<ServeOptions>,
) -> std::io::Result<(Receiver<ControlRequest>, Listening)> {
    serve_with(TcpListener::bind(("127.0.0.1", port))?, token, host, options)
}

// Exhausted file descriptors can make every accept fail; retrying immediately would spin.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
const MAX_REFUSING: usize = 16;

fn accepted<T>(incoming: impl Iterator<Item = std::io::Result<T>>, mut wait: impl FnMut()) -> impl Iterator<Item = T> {
    incoming.filter_map(move |stream| stream.map_err(|_| wait()).ok())
}

struct Refusals(ConnectionLimiter);

impl Refusals {
    fn new() -> Self {
        Self(ConnectionLimiter::new(MAX_REFUSING))
    }

    fn try_acquire(&self) -> Option<ConnectionPermit> {
        self.0.try_acquire()
    }
}

/// A running control server. Dropping it stops accepting connections and returns once the port is
/// free, so a restart on the same port binds it again at once; connections already open end at their
/// next request, once the app has dropped the request channel.
#[non_exhaustive]
pub struct Listening {
    /// The bound address (with port 0, the port the system picked); the one a client needs.
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // The accept loop blocks in `accept`: a connection wakes it to see the flag and close the
        // listener. Without that wake-up, joining would block, so it is skipped.
        let woke = TcpStream::connect_timeout(&self.addr, Duration::from_millis(500)).is_ok();
        if woke && let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
    }
}

impl std::fmt::Debug for Listening {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Listening").field("addr", &self.addr).finish_non_exhaustive()
    }
}

/// Binds `127.0.0.1:port` (0 lets the OS pick) and [`serve`]s it.
pub fn listen(port: u16, token: String, host: WindowHost) -> std::io::Result<(Receiver<ControlRequest>, Listening)> {
    listen_with(port, token, host, ServerLimits::default())
}

/// Serves a listener bound earlier (an app's `--control`, bound before its window opens) until the
/// returned [`Listening`] is dropped: authenticates each connection with `token`, forwards its
/// requests to the receiver and wakes the root window through `host`, which keeps each window's access tree
/// ([`WindowHost::keep_access_tree`]) for [`crate::access`]. The app prints
/// `control server listening on <addr>`.
pub fn serve(listener: TcpListener, token: String, host: WindowHost) -> std::io::Result<(Receiver<ControlRequest>, Listening)> {
    serve_with(listener, token, host, ServerLimits::default())
}

/// Serve one connection: it must authenticate ([`ServerHandshake`]) within `limits.auth_deadline` of
/// connecting, read against `clock`, however much it sends meanwhile; after that only the idle timeout applies.
fn serve_connection(stream: TcpStream, token: &str, tx: &Sender<ControlRequest>, host: &WindowHost, limits: ServerLimits, clock: DeadlineClock) {
    if configure_stream(&stream).is_err() {
        return;
    }
    let Ok(read) = stream.try_clone() else { return };
    let mut reader = BufReader::new(AuthDeadlineStream::with_clock(read, limits.auth_deadline, clock));
    let mut out = stream;
    let mut line = String::new();
    let mut handshake = ServerHandshake::new();
    let mut authenticated = false;
    loop {
        let cap = if authenticated { limits.max_request } else { MAX_REQUEST_BYTES };
        match read_bounded_line(&mut reader, &mut line, cap) {
            Ok(LineRead::Eof) | Err(_) => break,
            Ok(LineRead::TooLong) => {
                let reply = json!({
                    "id": null,
                    "ok": false,
                    "error": format!("request exceeds {cap} bytes"),
                });
                let _ = write_reply(&mut out, &reply, limits.max_response);
                let _ = out.flush();
                break;
            }
            Ok(LineRead::Line) if line.trim().is_empty() => continue,
            Ok(LineRead::Line) => {}
        }
        if !authenticated {
            let (reply, step) = handshake.reply(&line, token);
            authenticated = step == AuthStep::Authenticated;
            if authenticated && reader.get_mut().authenticated().is_err() {
                break;
            }
            if write_reply(&mut out, &reply, limits.max_response).is_err() || out.flush().is_err() || step == AuthStep::Rejected {
                break;
            }
            continue;
        }
        if let Some(reply) = repeat_auth_reply(&line) {
            if write_reply(&mut out, &reply, limits.max_response).is_err() || out.flush().is_err() {
                break;
            }
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => {
                let id = msg.get("id").cloned().unwrap_or(Value::Null);
                let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
                let params = msg.get("params").cloned().unwrap_or(json!({}));
                let deadline = motion::now() + REPLY_DEADLINE;
                let (mut req, rrx) = ControlRequest::new(method, params);
                req.deadline = Some(deadline);
                let dispatch = req.dispatch.clone();
                if tx.send(req).is_err() {
                    break;
                }
                host.repaint_in(ViewportId::ROOT, -1.0);
                // No frame picked it up in time: the window is not drawn, so withdraw it rather than wait or run late.
                let mut r = rrx.recv_timeout(limits.pickup_deadline.min(REPLY_DEADLINE)).unwrap_or_else(|_| {
                    if dispatch.withdraw() {
                        json!({"ok": false, "error": undrawn_error()})
                    } else {
                        rrx.recv_timeout(deadline.saturating_duration_since(motion::now()))
                            .unwrap_or_else(|_| json!({"ok": false, "error": dispatch.give_up()}))
                    }
                });
                if let Some(o) = r.as_object_mut() {
                    o.insert("id".into(), id);
                }
                r
            }
            Err(e) => json!({"id": null, "ok": false, "error": format!("bad JSON: {e}")}),
        };
        if write_reply(&mut out, &reply, limits.max_response).is_err() || out.flush().is_err() {
            break;
        }
    }
    close_after_reply(&out, &motion::now);
}

/// How long a closing connection's leftover input is read and dropped ([`close_after_reply`]).
const CLOSE_LINGER: Duration = Duration::from_millis(250);

/// Closes `stream` after its last reply without resetting it: the write side ends first, so the client reads the
/// reply and then the end of the stream, and what the client still sends is read and dropped until it closes too, for
/// at most [`CLOSE_LINGER`] read against `now`. A read that times out before `now` reaches the end of the linger reads
/// again. A socket closed with input unread is reset instead, and the client loses the reply (Linux) or reads the reset
/// where the end of the stream should be (Windows).
fn close_after_reply(mut stream: &TcpStream, now: &dyn Fn() -> Instant) {
    let _ = stream.shutdown(Shutdown::Write);
    let deadline = now() + CLOSE_LINGER;
    let mut sink = [0; 1024];
    loop {
        let left = deadline.saturating_duration_since(now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return;
        }
        match stream.read(&mut sink) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(_) => return,
        }
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
pub(crate) mod server_tests;
