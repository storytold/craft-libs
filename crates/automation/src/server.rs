//! The loopback JSON-lines TCP transport: one request per line, one reply per line.

use std::io::{BufReader, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use craft_control_protocol::connections::{Connections, Seat, discard_received};
use craft_ui::runtime::frame::Drawing;
use craft_ui::runtime::motion;
use craft_ui::runtime::windows::WindowHost;
use egui::ViewportId;
use serde_json::{Value, json};

use crate::control::{ConnectionId, ControlRequest, ControlResponse, Dispatch, PICKUP_DEADLINE, REPLY_DEADLINE, undrawn_error_after};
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
    /// The time a request waits for a frame of a window that is not drawn before it is withdrawn ([`PICKUP_DEADLINE`]).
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

    /// Sets the time a request waits for a frame of a window that is not drawn.
    pub fn pickup_deadline(self, d: Duration) -> Self {
        Self { pickup_deadline: d, ..self }
    }
}

/// How [`serve_with`] runs a server: its [`ServerLimits`], the clock its authentication deadline and
/// the drain of a refused connection are read against, and the signals for an ended connection. A [`ServerLimits`]
/// converts into the options with the real clock and no signal.
#[non_exhaustive]
pub struct ServeOptions {
    /// The caps on lines and the time a connection has to authenticate.
    pub limits: ServerLimits,
    /// The clock the authentication deadline, and the drain of a connection refused at the
    /// connection limit, are read against.
    pub clock: DeadlineClock,
    /// Sent `()` each time a connection has ended: its request sender is dropped and its place, under
    /// [`MAX_CONNECTIONS`] or among the connections that wait to authenticate, is free again.
    pub ended: Option<Sender<()>>,
    /// Sent the [`ControlRequest::connection`] of each authenticated connection when it has ended, and the root window
    /// is then asked for a frame. Every request of the connection has been answered or given up by then: none is still
    /// to be dispatched, and one that was dispatched may still run. A connection that never authenticated has no id and
    /// is not reported.
    pub disconnected: Option<Sender<ConnectionId>>,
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

    /// Sets the sender that gets the id of each authenticated connection that has ended.
    pub fn disconnected(self, disconnected: Sender<ConnectionId>) -> Self {
        Self { disconnected: Some(disconnected), ..self }
    }
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServerLimits::default().into()
    }
}

impl From<ServerLimits> for ServeOptions {
    fn from(limits: ServerLimits) -> Self {
        Self { limits, clock: real_clock(), ended: None, disconnected: None }
    }
}

impl std::fmt::Debug for ServeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServeOptions")
            .field("limits", &self.limits)
            .field("ended", &self.ended.is_some())
            .field("disconnected", &self.disconnected.is_some())
            .finish_non_exhaustive()
    }
}

/// Serves a listener under the supplied caps ([`ServerLimits`], or [`ServeOptions`] with a clock and an ended-connection
/// signal), waiting after failed accepts and bounding refused drains. A connection for which no thread can start is
/// refused with the reason, and the server goes on accepting. [`MAX_CONNECTIONS`] authenticated clients are served at
/// once. Beside them at most 16 connections may wait to authenticate; a new one then closes the one that has waited
/// longest.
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
    let ServeOptions { limits, clock, ended, disconnected } = options.into();
    let (tx, rx) = channel::<ControlRequest>();
    let addr = listener.local_addr()?;
    // Inspection must work for the first request, before any connection has arrived.
    host.keep_access_tree();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    let accept = std::thread::Builder::new().name("control server".into()).spawn(move || {
        let connections = Connections::new(MAX_CONNECTIONS, MAX_WAITING);
        let refusals = Refusals::new();
        let token = Arc::new(token);
        let refuse = |stream: Arc<TcpStream>, why: &str| {
            if configure_stream(&stream).is_err()
                || write_reply(&mut &*stream, &json!({"id": null, "ok": false, "error": why}), limits.max_response).is_err()
                || (&*stream).flush().is_err()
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
            let stream = Arc::new(stream);
            if connections.refusal().is_some() {
                refuse(stream, LIMIT_REACHED);
                continue;
            }
            // The thread starts first and is then given the connection and its place. When it can't start, the
            // connection is still here to refuse, and it took no place, so it closed no other connection.
            let (give, given) = channel::<(Arc<TcpStream>, Seat)>();
            let serving = (tx.clone(), host.clone(), Arc::clone(&token), Arc::clone(&clock), ended.clone(), disconnected.clone());
            let started = start(Box::new(move || {
                let Ok((stream, mut seat)) = given.recv() else { return };
                let (tx, host, token, clock, ended, disconnected) = serving;
                let connection = serve_connection(stream, &token, &tx, &host, limits, clock, &mut seat);
                drop(tx);
                // The last signed-in client's held input needs releasing; other clients keep theirs.
                seat.release(|| host.end_injection());
                if let (Some(disconnected), Some(connection)) = (disconnected, connection)
                    && disconnected.send(connection).is_ok()
                {
                    host.repaint_in(ViewportId::ROOT, -1.0);
                }
                if let Some(ended) = ended {
                    let _ = ended.send(());
                }
            }));
            if started.is_err() {
                refuse(stream, "no thread can start for this connection");
                continue;
            }
            match connections.admit_tcp(&stream) {
                Ok(seat) => {
                    let _ = give.send((stream, seat));
                }
                Err(_) => refuse(stream, LIMIT_REACHED),
            }
        }
    })?;
    Ok((rx, Listening { addr, stop, accept: Some(accept) }))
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
/// Connections beside [`MAX_CONNECTIONS`] that may wait to authenticate. When all wait, a new one closes the one that
/// has waited longest.
const MAX_WAITING: usize = 16;
/// The error of a connection that gets no place.
const LIMIT_REACHED: &str = "connection limit reached";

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

/// The handshake's reply and step once `seat` has followed them: authenticating takes a signed-in place before the reply
/// is sent, and is rejected when there is none. The reply to a connection that was closed for a newer one reaches nobody.
fn seated((reply, step): (Value, AuthStep), seat: &mut Seat) -> (Value, AuthStep) {
    if step == AuthStep::Authenticated && seat.sign_in().is_err() {
        return (json!({"id": reply.get("id"), "ok": false, "error": LIMIT_REACHED}), AuthStep::Rejected);
    }
    (reply, step)
}

/// Serve one connection: it must authenticate ([`ServerHandshake`]) within `limits.auth_deadline` of
/// connecting, read against `clock`, however much it sends meanwhile; after that only the idle timeout applies.
/// Authenticating moves `seat` to a signed-in place, and is refused when there is none. It also gives the connection
/// the id its requests carry, which is returned once the connection has ended; `None` when it never authenticated.
fn serve_connection(
    stream: Arc<TcpStream>,
    token: &str,
    tx: &Sender<ControlRequest>,
    host: &WindowHost,
    limits: ServerLimits,
    clock: DeadlineClock,
    seat: &mut Seat,
) -> Option<ConnectionId> {
    if configure_stream(&stream).is_err() {
        return None;
    }
    // Replies go out through the socket the reader reads (`send`), not through a `try_clone` of it: on Windows a
    // duplicate is inheritable (rust-lang/rust#70719), so every child process the app started while it was open would
    // hold the connection open after the server closed it, until the child exited.
    let mut reader = BufReader::new(AuthDeadlineStream::with_clock(stream, limits.auth_deadline, clock));
    let mut line = String::new();
    let mut handshake = ServerHandshake::new();
    let mut connection = None;
    loop {
        let cap = if connection.is_some() { limits.max_request } else { MAX_REQUEST_BYTES };
        match read_bounded_line(&mut reader, &mut line, cap) {
            Ok(LineRead::Eof) | Err(_) => break,
            Ok(LineRead::TooLong) => {
                let reply = json!({
                    "id": null,
                    "ok": false,
                    "error": format!("request exceeds {cap} bytes"),
                });
                send(&reader, &reply, limits.max_response);
                break;
            }
            Ok(LineRead::Line) if line.trim().is_empty() => continue,
            Ok(LineRead::Line) => {}
        }
        if connection.is_none() {
            let (reply, step) = seated(handshake.reply(&line, token), seat);
            if step == AuthStep::Authenticated {
                connection = Some(ConnectionId::unique());
                if reader.get_mut().authenticated().is_err() {
                    break;
                }
            }
            if !send(&reader, &reply, limits.max_response) || step == AuthStep::Rejected {
                break;
            }
            continue;
        }
        if let Some(reply) = repeat_auth_reply(&line) {
            if !send(&reader, &reply, limits.max_response) {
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
                req.connection.clone_from(&connection);
                let waiting = Waiting { dispatch: req.dispatch.clone(), deadline, pickup: limits.pickup_deadline, host, seen: host.drawing() };
                if tx.send(req).is_err() {
                    break;
                }
                let mut r = waiting.reply(&rrx);
                if let Some(o) = r.as_object_mut() {
                    o.insert("id".into(), id);
                }
                r
            }
            Err(e) => json!({"id": null, "ok": false, "error": format!("bad JSON: {e}")}),
        };
        if !send(&reader, &reply, limits.max_response) {
            break;
        }
    }
    let stream = reader.get_ref().get_ref();
    close_after_reply(stream, &motion::now);
    let _ = stream.shutdown(Shutdown::Both);
    connection
}

/// The least time between two looks at a busy window.
const BUSY_POLL: Duration = Duration::from_millis(100);

/// A request in the app's queue, from its connection's side.
struct Waiting<'a> {
    dispatch: Dispatch,
    /// When the connection stops waiting, whatever the window does.
    deadline: Instant,
    /// How long a window that is not drawn may leave the request in the queue.
    pickup: Duration,
    host: &'a WindowHost,
    /// The root window's passes at the last look.
    seen: Drawing,
}

impl Waiting<'_> {
    /// The app's reply, or why there is none. A window that is not drawn answers nothing, so its request is withdrawn
    /// after [`Self::pickup`] rather than run late; a busy one keeps it until the deadline.
    fn reply(mut self, replies: &Receiver<ControlResponse>) -> Value {
        let mut wait = self.pickup;
        loop {
            self.host.repaint_in(ViewportId::ROOT, -1.0);
            let ended = match replies.recv_timeout(wait.min(self.left())) {
                Ok(reply) => return reply,
                Err(ended) => ended,
            };
            if self.dispatch.started() {
                return replies.recv_timeout(self.left()).unwrap_or_else(|_| self.given_up());
            }
            if self.left().is_zero() {
                return self.given_up();
            }
            if ended == RecvTimeoutError::Disconnected || !self.is_drawn() {
                return self.withdrawn(replies);
            }
            wait = self.pickup.max(BUSY_POLL);
        }
    }

    fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(motion::now())
    }

    /// Whether a pass runs, or the root window has ended one since the last look.
    fn is_drawn(&mut self) -> bool {
        let before = std::mem::replace(&mut self.seen, self.host.drawing());
        self.seen.in_pass || self.seen.root_passes != before.root_passes
    }

    /// Takes the request back, unless a frame claims it first.
    fn withdrawn(&self, replies: &Receiver<ControlResponse>) -> Value {
        if self.dispatch.withdraw() {
            json!({"ok": false, "error": undrawn_error_after(self.pickup)})
        } else {
            replies.recv_timeout(self.left()).unwrap_or_else(|_| self.given_up())
        }
    }

    fn given_up(&self) -> Value {
        json!({"ok": false, "error": self.dispatch.give_up()})
    }
}

/// Writes `reply` and flushes it through the socket `reader` reads, the connection's only handle; answers whether both
/// succeeded.
fn send(reader: &BufReader<AuthDeadlineStream>, reply: &Value, max: usize) -> bool {
    let mut out = reader.get_ref().get_ref();
    write_reply(&mut out, reply, max).is_ok() && out.flush().is_ok()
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
