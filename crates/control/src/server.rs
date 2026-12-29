//! The loopback JSON-lines control server: one request per line, one reply per line, behind the
//! launch's token (docs/control-protocol.md). Agents and tests drive an app through it (adapted
//! from CADCraft, MIT OR Apache-2.0). What the app's requests mean is the app's [`Protocol`]; the
//! window answers them from the [`ControlRequest`]s it is sent.

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use craft_control_protocol::connections::{Connections, Refused, Seat as ConnectionSeat, close_tcp, discard_received};
use craft_control_protocol::{ReadFailure, TOKEN_WAIT, send};
use serde_json::{Value, json};

use crate::Effect;
use crate::auth::tokens_match;
use crate::cancel::{Cancel, Ticket};
use crate::request::{ControlRequest, DOCUMENT_WATCH, DocumentWatch, Subscriber};

/// What the server needs to know of a request before it sends it to the window: how to name it
/// in messages, what it does if it outlasts its wait, and what `control.running` shows of it.
#[derive(Clone, Debug)]
pub struct Summary {
    /// The request in messages ("`engine.execute` (solid.fillet)").
    pub what: String,
    /// What it still does when it finishes after its wait.
    pub effect: Effect,
    /// The command it runs, for `control.running` (never its parameters).
    pub command: Option<&'static str>,
    /// The number of steps it runs, for `control.running`.
    pub steps: Option<usize>,
    /// It may take as long as a batch.
    pub long: bool,
}

/// What an app's requests mean to its control server.
pub trait Protocol: Send + Sync {
    fn summary(&self, method: &str, params: &Value) -> Summary;
    /// What the app calls its document in messages ("design").
    fn document(&self) -> &'static str;
    /// The event a subscribed connection is sent when the document moves ("design.changed").
    fn change_event(&self) -> &'static str;
    /// The method that answers the document's id and revision now ("document.revision").
    fn revision_method(&self) -> &'static str;
    /// Where a client reads how to talk to the channel, named when its token is refused
    /// ("docs/control-protocol.md").
    fn docs(&self) -> &'static str;
    /// The `control.capabilities` result: what this app's channel does beyond the methods every
    /// version has, for a client to find out before it relies on it (an older app answers
    /// `control.capabilities` with "unknown method").
    fn capabilities(&self) -> Value;
}

/// An app's control server: its [`Protocol`], how it wakes the window for a request, and the
/// requests every connection of its listeners has the window running (`control.running`).
pub struct Hub {
    protocol: Box<dyn Protocol>,
    wake: Box<dyn Fn() + Send + Sync>,
    /// Longest request line accepted.
    max_line: usize,
    waits: Waits,
    clock: Clock,
    watch: &'static DocumentWatch,
    running: Arc<Running>,
    connections: Connections,
}

/// The time a connection's token deadline is measured on: [`Instant::now`], or a clock a test
/// moves.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

impl Hub {
    /// A server for `protocol`'s requests; `wake` makes the window look at its requests now.
    pub fn new(protocol: impl Protocol + 'static, wake: impl Fn() + Send + Sync + 'static, max_line: usize) -> Self {
        Hub {
            protocol: Box::new(protocol),
            wake: Box::new(wake),
            max_line,
            waits: Waits::default(),
            clock: Arc::new(Instant::now),
            watch: &DOCUMENT_WATCH,
            running: Arc::new(Running::new()),
            connections: Connections::new(MAX_CONNECTIONS, MAX_WAITING),
        }
    }

    /// Other waits (tests).
    pub fn with_waits(mut self, waits: Waits) -> Self {
        self.waits = waits;
        self
    }

    /// Another clock for the token deadline than [`Instant::now`] (tests).
    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// Another document watch than the app's [`DOCUMENT_WATCH`] (tests).
    pub fn with_watch(mut self, watch: &'static DocumentWatch) -> Self {
        self.watch = watch;
        self
    }

    /// Serve `listener` with `token` on threads of their own, at most [`MAX_CONNECTIONS`]
    /// clients at once. Beside them at most 16 connections may wait to show the token; a new one
    /// then closes the one that has waited longest. `patient`: every request may wait as long as a
    /// batch (a person decides on it). A listener that is not on a loopback address is refused: the channel never goes on
    /// the network.
    pub fn listen(self: &Arc<Self>, listener: TcpListener, token: String, requests: Sender<ControlRequest>, patient: bool) -> std::io::Result<()> {
        self.listen_stoppable(listener, token, requests, patient).map(drop)
    }

    /// [`Hub::listen`], and a [`Stop`] that closes the listener and the connections it accepted
    /// (a channel turned off in the app's settings). Dropping the [`Stop`] leaves it serving.
    /// When no thread can start to accept connections, the error is returned and the port is closed.
    /// When none can start for one connection, that connection is refused with the reason.
    pub fn listen_stoppable(
        self: &Arc<Self>,
        listener: TcpListener,
        token: String,
        requests: Sender<ControlRequest>,
        patient: bool,
    ) -> std::io::Result<Stop> {
        let start: Start = Arc::new(|work| std::thread::Builder::new().name("craft-control".into()).spawn(work).map(drop));
        self.listen_on(listener, token, requests, patient, start)
    }

    /// [`Hub::listen_stoppable`], with `start` for its threads.
    fn listen_on(
        self: &Arc<Self>,
        listener: TcpListener,
        token: String,
        requests: Sender<ControlRequest>,
        patient: bool,
        start: Start,
    ) -> std::io::Result<Stop> {
        let addr = listener.local_addr()?;
        if !addr.ip().is_loopback() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("the control channel listens on loopback only, not {addr}")));
        }
        let hub = Arc::clone(self);
        let token = Arc::new(token);
        let shared = Arc::new(Accepted::default());
        let (closed_tx, closed) = channel::<()>();
        let stop = Stop { addr, shared: Arc::clone(&shared), closed };
        let start_connection = Arc::clone(&start);
        start(Box::new(move || {
            // Dropped when this thread ends, with the listener: `Stop::stop` waits for that.
            let _closed = closed_tx;
            let refuse = |mut stream: &TcpStream, why: &str| {
                let _ = send(&mut stream, &json!({"ok": false, "error": why}));
                discard_received(stream);
            };
            for stream in listener.incoming().flatten() {
                if shared.stopped.load(Ordering::SeqCst) {
                    break;
                }
                // One handle, shared with the list for `Stop`: a `try_clone` is inheritable on
                // Windows (rust-lang/rust#70719), so every child process the app started while the
                // connection was open would hold it open after the server ended it.
                let stream = Arc::new(stream);
                if hub.connections.refusal().is_some() {
                    refuse(&stream, TOO_MANY);
                    continue;
                }
                let id = shared.next.fetch_add(1, Ordering::Relaxed);
                let guard = ServingGuard::new(Arc::clone(&shared), id);
                // The thread starts first and is then given the connection and its place, so when it
                // can't start, the connection is still here to refuse and has closed no other one.
                let (give, given) = channel::<(Arc<TcpStream>, ConnectionSeat)>();
                let serving = (Arc::clone(&hub), requests.clone(), Arc::clone(&token), Arc::clone(&shared));
                let started = start_connection(Box::new(move || {
                    let (hub, tx, token, _shared) = serving;
                    // Dropped when this thread ends, however it ends: removes the stream copy
                    // and counts the serving thread as ended, even on a panic.
                    let _guard = guard;
                    if let Ok((stream, mut seat)) = given.recv() {
                        hub.serve_seated(stream, &token, tx, patient, Some(&mut seat));
                    }
                }));
                if started.is_err() {
                    refuse(&stream, "no thread can start for this connection");
                    continue;
                }
                let Ok(seat) = hub.connections.admit_tcp(&stream) else {
                    refuse(&stream, TOO_MANY);
                    continue;
                };
                shared.lock().push((id, Arc::clone(&stream)));
                // Stopped while this one was being accepted: it is closed with the rest.
                if shared.stopped.load(Ordering::SeqCst) {
                    shared.close_all();
                }
                let _ = give.send((stream, seat));
            }
            // A captured value drops after the body's locals, so without this `_closed` would tell
            // `Stop::stop` the port is free while the listener still holds it (#14752).
            drop(listener);
        }))?;
        Ok(stop)
    }
}

/// Runs a job on a thread of its own, or gives the error when no thread can start; the job is then
/// dropped without having run.
type Start = Arc<dyn Fn(Box<dyn FnOnce() + Send>) -> std::io::Result<()> + Send + Sync>;

/// The connections a stoppable listener accepted, so stopping it can close them too.
#[derive(Default)]
struct Accepted {
    stopped: AtomicBool,
    next: AtomicU64,
    streams: Mutex<Vec<(u64, Arc<TcpStream>)>>,
    /// Serving threads that have not ended yet, and a wakeup when the last one does. Shutting a
    /// connection down does not drop its socket until its serving thread ends, and until then
    /// the port can still refuse a rebind, so stopping waits for the threads themselves.
    serving: Mutex<usize>,
    served: Condvar,
}

impl Accepted {
    fn lock(&self) -> MutexGuard<'_, Vec<(u64, Arc<TcpStream>)>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close_all(&self) {
        for (_, stream) in self.lock().drain(..) {
            close_tcp(&stream);
        }
    }

    fn serving_ended(&self) {
        let mut serving = self.serving.lock().unwrap_or_else(PoisonError::into_inner);
        *serving = serving.saturating_sub(1);
        if *serving == 0 {
            self.served.notify_all();
        }
    }

    /// Waits until every serving thread has ended, at most `bound`: a connection whose request
    /// is still being answered elsewhere must not hold stopping open without limit.
    fn wait_served(&self, bound: Duration) {
        let deadline = Instant::now() + bound;
        let mut serving = self.serving.lock().unwrap_or_else(PoisonError::into_inner);
        while *serving > 0 {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else { return };
            let (guard, _) = self.served.wait_timeout(serving, left).unwrap_or_else(PoisonError::into_inner);
            serving = guard;
        }
    }
}

/// One accepted connection's place among the serving threads: counted from acceptance until
/// this guard drops, which removes its stream copy and wakes a stopping listener waiting for
/// the last serving thread. Dropping runs on panic and on a thread that never started alike,
/// so the count cannot leak.
struct ServingGuard {
    shared: Arc<Accepted>,
    id: u64,
}

impl ServingGuard {
    fn new(shared: Arc<Accepted>, id: u64) -> Self {
        *shared.serving.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        ServingGuard { shared, id }
    }
}

impl Drop for ServingGuard {
    fn drop(&mut self) {
        self.shared.lock().retain(|(i, _)| *i != self.id);
        self.shared.serving_ended();
    }
}

/// Stops a listener started with [`Hub::listen_stoppable`].
pub struct Stop {
    addr: std::net::SocketAddr,
    shared: Arc<Accepted>,
    closed: Receiver<()>,
}

impl Stop {
    /// The port the listener is on.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Stop accepting, close the port and end every connection it accepted. It waits, in
    /// bounded phases, for the listener to close, for its serving threads to end, and for the
    /// port to bind again; when those complete within their bounds the same port can be bound
    /// again at once. The phases are cumulative, each bounded at two seconds, and none is a
    /// guarantee: when a phase expires — no connection could wake the listener, a request is
    /// still being answered elsewhere, or the port still refuses a rebind — it returns anyway
    /// and the port may refuse a rebind until the connection holding it ends.
    pub fn stop(self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        // The listener waits in `accept`: a connection of our own wakes it to see the flag. Once
        // that connection is made, the listener accepts it and ends however busy the machine is.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        let _ = self.closed.recv_timeout(Duration::from_secs(2));
        self.shared.close_all();
        self.shared.wait_served(Duration::from_secs(2));
        // Ended connections can leave the port refusing a rebind briefly after their sockets
        // drop, so this phase waits until it actually binds again, within its own bound; on
        // expiry the port may still refuse. The probe listener is dropped at once.
        let deadline = Instant::now() + Duration::from_secs(2);
        while TcpListener::bind(self.addr).is_err() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Clients that have shown the token served at once, so a flood must not be able to spawn threads
/// without end.
pub const MAX_CONNECTIONS: usize = 16;
/// Connections beside [`MAX_CONNECTIONS`] that may wait to show the token. When all wait, a new one
/// closes the one that has waited longest.
const MAX_WAITING: usize = 16;
/// The error of a connection that gets no place.
const TOO_MANY: &str = "too many connections";
/// Lines that are not JSON before the connection is closed, so garbage cannot loop forever.
const MAX_BAD_LINES: usize = 8;
/// How long a subscribed connection waits after a `design.changed` line before the next: what
/// changes meanwhile (a parameter dragged) goes out as one line, the latest (#6985).
const EVENT_GAP: Duration = Duration::from_millis(100);

/// A new random token: 32 bytes from the operating system, as hex. The generator lives in
/// [`craft_control_protocol`], so this crate and servers built on that crate make the same tokens.
pub use craft_control_protocol::new_token;

/// One line without its newline (and a `\r` before it), or `None` at the end of the stream, read
/// with [`craft_control_protocol::read_bounded_line`]. A line of more than `max` bytes, not
/// counting its `\r\n` or `\n`, is refused with `InvalidData`, and at most `max + 2` bytes of it
/// are buffered, so a client that sends gigabytes with no newline cannot make this thread
/// allocate until the process is killed. A read that times out (the token deadline) fails with
/// `TimedOut`.
fn read_line(r: &mut impl BufRead, max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    match craft_control_protocol::read_bounded_line(r, &mut line, max) {
        Ok(true) => Ok(Some(line)),
        Ok(false) => Ok(None),
        Err(ReadFailure::Timeout) => Err(std::io::ErrorKind::TimedOut.into()),
        Err(ReadFailure::Rejected(e)) => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
    }
}

/// The `"token"` of a request line that is a JSON object, read without building the rest of it.
/// Until a connection shows the token, a line costs only its own bytes: parsed whole, a 16 MiB
/// line of `[0,0,…]` is hundreds of MB, and 16 such connections could exhaust memory before any
/// token was checked.
fn token_of(line: &str) -> Option<String> {
    struct Token;
    impl<'de> serde::de::Visitor<'de> for Token {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a request object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut token = None;
            while let Some(key) = map.next_key::<String>()? {
                if key == "token" {
                    token = Some(map.next_value::<String>()?);
                } else {
                    map.next_value::<serde::de::IgnoredAny>()?;
                }
            }
            Ok(token)
        }
    }
    let mut de = serde_json::Deserializer::from_str(line);
    let token = serde::Deserializer::deserialize_map(&mut de, Token).ok()?;
    de.end().ok()?;
    token
}

/// The reply to a connection that didn't show the token, naming the app's `docs`; the
/// connection is then closed.
fn unauthorized(docs: &str) -> Value {
    json!({"ok": false, "error": format!("unauthorized: send the control token as \"token\" (see {docs})")})
}

/// Refuse the connection: `reply`, then the end of what we send, then what the client had
/// already sent read and dropped (a little, briefly). Closing a socket with unread input resets
/// the connection, and a reset can reach the client before it has read the refusal.
fn refuse(mut out: &TcpStream, reader: &mut BufReader<ClientInput<'_>>, reply: &Value) {
    use std::io::Read;
    let _ = send(&mut out, reply);
    let _ = out.shutdown(std::net::Shutdown::Write);
    let input = reader.get_mut();
    input.deadline = Some((input.clock)() + Duration::from_millis(500));
    let _ = std::io::copy(&mut reader.by_ref().take(64 * 1024), &mut std::io::sink());
}

/// What a client sends. Until it shows the token, all of its reads share one deadline, so neither
/// blank lines nor a line sent a byte at a time buy it more time. After that it may stay idle as
/// long as it likes.
struct ClientInput<'a> {
    /// The connection's socket, which its replies are written to as well.
    socket: &'a TcpStream,
    deadline: Option<Instant>,
    /// What the deadline is measured on.
    clock: Clock,
}

impl ClientInput<'_> {
    /// No deadline any more: the client showed the token.
    fn admit(&mut self) -> std::io::Result<()> {
        self.deadline = None;
        self.socket.set_read_timeout(None)
    }
}

impl std::io::Read for ClientInput<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since((self.clock)());
            if left.is_zero() {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            self.socket.set_read_timeout(Some(left))?;
        }
        self.socket.read(buf)
    }
}

/// How long a request waits for the app's reply: most requests, and a batch (or every request,
/// on a patient connection); and how long a new connection has to show the token.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    pub short: Duration,
    pub long: Duration,
    pub token: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Waits { short: Duration::from_secs(60), long: Duration::from_secs(3600), token: TOKEN_WAIT }
    }
}

/// A request that timed out but is still running in the app (#1618): its id and method, and where
/// its reply will land.
struct Pending {
    id: Value,
    method: String,
    /// The request in messages ("`engine.execute` (solid.fillet)").
    what: String,
    reply: Receiver<Value>,
    /// Where it is in the app, to cancel it (`control.cancel`).
    job: Arc<Ticket>,
}

/// `control.cancel {id?}`: cancel the request this connection still waits for (the one
/// `control.pending` reports; `id`, when given, must name it). A connection can only cancel its
/// own requests. Waiting its turn, it is removed; computing off the window thread, it is stopped
/// as the app's Stop stops it. Either way nothing of it is applied and the connection is free.
/// One that runs on the window thread can't be cancelled; one that finished is answered.
fn cancel(pending: &mut Option<Pending>, late: Option<Value>, id: Option<&Value>, document: &str) -> Value {
    let id = id.filter(|v| !v.is_null());
    let mine = pending.as_ref().filter(|p| id.is_none_or(|id| *id == p.id));
    let Some(p) = mine else {
        return match id {
            None => json!({"ok": true, "result": {"cancelled": null, "note": "nothing to cancel: no request of this connection is running"}}),
            Some(id) => json!({"ok": false, "error": format!(
                "nothing to cancel: request {} is not running on this connection (a connection can only cancel its own requests)",
                id.to_string().chars().take(64).collect::<String>()
            )}),
        };
    };
    let (what, id) = (format!("request {} ({})", p.id, p.what), p.id.clone());
    let finished = |p: Pending, reply: Value| {
        json!({"ok": true, "result": {"cancelled": null, "pending": p.id, "method": p.method, "done": true, "reply": reply,
            "note": format!("nothing to cancel: {what} had already finished; its reply is here")}})
    };
    if let Some(reply) = late {
        return pending.take().map_or(Value::Null, |p| finished(p, reply));
    }
    let outcome = p.job.cancel();
    let note = match outcome {
        Cancel::Removed => format!("cancelled: {what} was still waiting its turn and will not run; nothing was applied"),
        Cancel::Stopped { writes_file: false } => format!("stopped: {what} was computing off the window thread; nothing was applied"),
        Cancel::Stopped { writes_file: true } => {
            format!("stopped: {what} was computing on a copy of the {document}, which is unchanged; its worker may still write the file")
        }
        Cancel::Already => format!("{what} was already cancelled or stopped; nothing of it was applied"),
        Cancel::Running => {
            // It may have just finished.
            if let Some(reply) = pending.as_ref().and_then(|p| p.reply.try_recv().ok()) {
                return pending.take().map_or(Value::Null, |p| finished(p, reply));
            }
            return json!({"ok": false, "cancellable": false, "error": format!(
                "cannot be cancelled: {what} already runs in the app (on its window thread, or as a file it opens) and will \
                 still finish; ask `control.pending` for its result. Only a request still waiting its turn, or a change or \
                 export computing off the window thread, can be cancelled"
            )});
        }
    };
    let method = pending.take().map(|p| p.method);
    let how = match outcome {
        Cancel::Removed => "removed",
        Cancel::Stopped { .. } => "stopped",
        _ => "already",
    };
    json!({"ok": true, "result": {"cancelled": id, "method": method, "outcome": how, "note": note}})
}

/// Every request the app has been sent and not answered yet, from every connection, for
/// `control.running` (#3654). Each connection's own thread answers that, so it never waits behind
/// a running request.
struct Running {
    list: Mutex<Vec<InFlight>>,
    /// Notified each time a request leaves the list.
    left: Condvar,
    connections: AtomicU64,
    keys: AtomicU64,
}

/// What `control.running` says about a request: never its parameters beyond the command id.
struct InFlight {
    key: u64,
    connection: u64,
    id: Value,
    method: String,
    command: Option<&'static str>,
    steps: Option<usize>,
    since: Instant,
    started: Arc<AtomicBool>,
}

impl Running {
    fn new() -> Self {
        Running { list: Mutex::new(Vec::new()), left: Condvar::new(), connections: AtomicU64::new(0), keys: AtomicU64::new(0) }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<InFlight>> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// List `req`, sent on `connection`, until the returned ticket is dropped; `command` and
    /// `steps` as the app's [`Protocol`] summarised it.
    fn add(self: &Arc<Self>, connection: u64, id: &Value, req: &ControlRequest, command: Option<&'static str>, steps: Option<usize>) -> Listing {
        let key = self.keys.fetch_add(1, Ordering::Relaxed);
        // Ids and methods come from the client: only short ones are repeated to the others.
        let id = match id {
            Value::Number(_) => id.clone(),
            Value::String(s) if s.len() <= 64 => id.clone(),
            _ => Value::Null,
        };
        let method = req.method.chars().take(64).collect();
        let started = req.started.clone();
        self.lock().push(InFlight { key, connection, id, method, command, steps, since: Instant::now(), started });
        Listing { running: Arc::clone(self), key }
    }

    /// The `control.running` result, as `asker`'s connection sees it.
    fn result(&self, asker: u64) -> Value {
        let rows: Vec<Value> = self
            .lock()
            .iter()
            .map(|e| {
                let mut r = json!({
                    "connection": e.connection,
                    "id": e.id,
                    "method": e.method,
                    "running_s": (e.since.elapsed().as_secs_f64() * 10.0).round() / 10.0,
                    "queued": !e.started.load(Ordering::Relaxed),
                });
                if let Some(c) = e.command {
                    r["command"] = json!(c);
                }
                if let Some(n) = e.steps {
                    r["steps"] = json!(n);
                }
                if e.connection == asker {
                    r["self"] = json!(true);
                }
                r
            })
            .collect();
        json!({"running": rows})
    }
}

/// A listed request; dropped when its reply arrives.
struct Listing {
    running: Arc<Running>,
    key: u64,
}

impl Drop for Listing {
    fn drop(&mut self) {
        let key = self.key;
        self.running.lock().retain(|e| e.key != key);
        self.running.left.notify_all();
    }
}

/// The reply to a timed-out request, received on a thread of its own so the request stays listed
/// until the app answers, also once its connection has closed (#3654).
fn watch(reply: Receiver<Value>, ticket: Listing) -> Receiver<Value> {
    let (late_tx, late_rx) = channel();
    // A small thread per timed-out request (each connection has at most one). If none can be
    // made, the reply is lost and `control.pending` says the app ended the request without one.
    // The reply is passed on before the request leaves the list: once `control.running` no longer
    // shows it, its connection's `control.pending` has it.
    let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn(move || {
        if let Ok(v) = reply.recv() {
            let _ = late_tx.send(v);
        }
        drop(late_tx);
        drop(ticket);
    });
    late_rx
}

/// The reply text for a request that outlasts its wait. A request that only reads changes
/// nothing when it finishes; an export or a save still writes its file, and any other request
/// still applies, as it was not cancelled.
pub fn timeout_message(what: &str, effect: Effect, document: &str) -> String {
    match effect {
        Effect::ReadsOnly => {
            format!("timeout: {what} is still running in the app ({}); ask `control.pending` for its answer", effect.when_done(document))
        }
        Effect::WritesFile => format!(
            "timeout: {what} is still running in the app and will still write the file when it finishes (it was not cancelled: \
             don't send it again; the {document} does not change); ask `control.pending` for its result, or `control.cancel` to \
             cancel it"
        ),
        Effect::Changes => format!(
            "timeout: {what} is still running in the app and will still apply when it finishes (it was not cancelled: don't send it \
             again); ask `control.pending` for its result, or `control.cancel` to cancel it"
        ),
    }
}

/// The reply text for a request refused because an earlier one on the connection still runs.
fn busy_message(p: &Pending, method: &str) -> String {
    let method: String = method.chars().take(128).collect();
    format!(
        "busy: request {} ({}) is still running, so `{method}` was not run; ask `control.pending` for that request's result, then \
         send this one again",
        p.id, p.what
    )
}

/// A subscribed connection's socket, for its replies and its events: each line is written whole
/// and alone, so an event never lands inside a reply (#6985).
struct Lines {
    /// The connection's one handle, shared with its own thread.
    socket: Arc<TcpStream>,
    turn: Mutex<()>,
}

impl Lines {
    fn send(&self, line: &Value) -> std::io::Result<()> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        send(&mut &*self.socket, line)
    }
}

/// A subscribed connection's seat on the watch: it leaves exactly once, whichever thread sees
/// the connection's end first — the connection's own thread at the end of the stream, or the
/// events thread at the first write a closed client refuses. The seat used to wait for the
/// events thread alone, and that thread only leaves its wait when the design moves, so the
/// count could outlive the connection by a second or more (#8315).
struct Seat(Mutex<Option<Subscriber>>);

impl Seat {
    fn new(counted: Subscriber) -> Self {
        Seat(Mutex::new(Some(counted)))
    }

    /// Leave the watch now: the seat goes once, whoever gets here first.
    fn release(&self) {
        let counted = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        drop(counted);
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.release();
    }
}

/// A connection's `control.subscribe` (#6985): its `design.changed` lines, sent from a thread of
/// their own until the connection ends.
struct Subscription {
    lines: Arc<Lines>,
    stop: Arc<AtomicBool>,
    seat: Arc<Seat>,
    /// The events thread, joined when the subscription ends: it writes to the connection's socket,
    /// so leaving it detached would keep the connection's port held after the serving thread ends.
    events: Option<std::thread::JoinHandle<()>>,
}

impl Subscription {
    /// Write `reply`, the window's answer to `control.subscribe` naming the design `seen`, on
    /// `out`, then send `design`'s changes after it: the reply goes out before any event. `None`,
    /// with nothing written, when no thread was left for the events.
    fn start(
        watch: &'static DocumentWatch,
        event: &'static str,
        counted: Subscriber,
        out: &Arc<TcpStream>,
        seen: (String, u64),
        reply: &Value,
    ) -> Option<(Self, std::io::Result<()>)> {
        let lines = Arc::new(Lines { socket: Arc::clone(out), turn: Mutex::new(()) });
        let stop = Arc::new(AtomicBool::new(false));
        let seat = Arc::new(Seat::new(counted));
        let first = lines.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let (l, s, watch_seat) = (lines.clone(), stop.clone(), Arc::clone(&seat));
        // The connection's seat on the watch rides the events thread: it leaves when the thread
        // does, so the next failed write to a closed client retires it even while the connection's
        // own thread is slow to see the end of the stream (#7226). The connection's own thread
        // leaves it too, so a closed connection stops counting at once (#8315).
        let events = std::thread::Builder::new().stack_size(64 * 1024).spawn(move || send_events(watch, event, &l, &s, seen, watch_seat)).ok()?;
        let sent = send(&mut &*lines.socket, reply);
        drop(first);
        Some((Subscription { lines, stop, seat, events: Some(events) }, sent))
    }
}

/// The design a `control.subscribe` reply names.
fn document_of(reply: &Value) -> Option<(String, u64)> {
    let result = reply.get("result")?;
    Some((result.get("document_id")?.as_str()?.to_string(), result.get("revision")?.as_u64()?))
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The seat on the watch goes now: the connection is over, and nothing counts it any more
        // (#8315).
        self.seat.release();
        // The socket closes now, not when the thread next looks; a line blocked on a client that
        // stopped reading ends too.
        close_tcp(&self.lines.socket);
        // The events thread writes to the connection's socket: joined here, so it has let go of
        // that socket before the serving thread ends and a stopped listener's port is free to
        // rebind. Its watch wait is bounded and a blocked write ends on the close above.
        if let Some(events) = self.events.take() {
            let _ = events.join();
        }
    }
}

/// The `design.changed` lines of a subscribed connection, each time the design differs from the
/// last one it was told of (`seen`), until `stop`. Holds the connection's seat on the watch
/// (`seat`), which it leaves when the thread ends: on `stop`, or on the first write a closed
/// client refuses (#7226).
fn send_events(watch: &DocumentWatch, event: &str, lines: &Lines, stop: &AtomicBool, mut seen: (String, u64), seat: Arc<Seat>) {
    while !stop.load(Ordering::Relaxed) {
        let Some(now) = watch.wait(&seen, stop, Duration::from_secs(1)).filter(|now| *now != seen) else { continue };
        if lines.send(&json!({"event": event, "params": {"document_id": now.0, "revision": now.1}})).is_err() {
            break;
        }
        seen = now;
        std::thread::sleep(EVENT_GAP);
    }
    // The client is gone: it is not counted on the watch any more, whatever the connection's own
    // thread still has to notice (#8315).
    seat.release();
}

/// Write `reply` on the connection: through its subscription once it has one.
fn answer(mut out: &TcpStream, events: Option<&Subscription>, reply: &Value) -> std::io::Result<()> {
    match events {
        Some(e) => e.lines.send(reply),
        None => send(&mut out, reply),
    }
}

impl Hub {
    /// Serve one connection until it closes: the token first, then one request per line, each
    /// sent to the window on `requests` and its reply written back. The socket is then shut down, so
    /// the connection ends also when another handle to it exists.
    pub fn serve(&self, stream: TcpStream, token: &str, requests: Sender<ControlRequest>, patient: bool) {
        self.serve_seated(Arc::new(stream), token, requests, patient, None);
    }

    /// Whether the client whose first request is `line` may go on: the request carries `token`, and
    /// the connection's `seat`, if it has one, became a signed-in place. A client that may not has
    /// been told why, except on a connection that was closed for a newer one.
    fn let_in(&self, line: &str, token: &str, seat: Option<&mut ConnectionSeat>, out: &TcpStream, reader: &mut BufReader<ClientInput<'_>>) -> bool {
        if !token_of(line).is_some_and(|t| tokens_match(&t, token)) {
            refuse(out, reader, &unauthorized(self.protocol.docs()));
            return false;
        }
        match seat.map_or(Ok(()), ConnectionSeat::sign_in) {
            Ok(()) => reader.get_mut().admit().is_ok(),
            Err(Refused::Closed) => false,
            Err(_) => {
                refuse(out, reader, &json!({"ok": false, "error": TOO_MANY}));
                false
            }
        }
    }

    /// [`Hub::serve`] for a connection that holds `seat` among the hub's connections. `stream` is
    /// read, written and handed to a subscription's events thread, never duplicated: a `try_clone`
    /// is inheritable on Windows (rust-lang/rust#70719), so every child process the app started
    /// while the connection was open would hold it.
    fn serve_seated(
        &self,
        stream: Arc<TcpStream>,
        token: &str,
        requests: Sender<ControlRequest>,
        patient: bool,
        mut seat: Option<&mut ConnectionSeat>,
    ) {
        let (waits, running, documents, tx) = (self.waits, &self.running, self.watch, requests);
        let connection = running.connections.fetch_add(1, Ordering::Relaxed) + 1;
        let clock = Arc::clone(&self.clock);
        let mut reader = BufReader::new(ClientInput { socket: &stream, deadline: Some(clock() + waits.token), clock });
        let mut bad = 0usize;
        let mut authenticated = false;
        let mut pending: Option<Pending> = None;
        let mut events: Option<Subscription> = None;
        loop {
            // A first `control.subscribe` on its way to the window (#6985).
            let mut joining = None;
            let line = match read_line(&mut reader, self.max_line) {
                Ok(Some(l)) => String::from_utf8_lossy(&l).into_owned(),
                Ok(None) => break,
                // Closed without a word: a client that connected early and only now sends its first
                // request would read a line here as the reply to it. It finds the connection closed
                // and opens another.
                Err(e) if !authenticated && matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => break,
                Err(e) => {
                    let _ = answer(&stream, events.as_ref(), &json!({"ok": false, "error": e.to_string()}));
                    break;
                }
            };
            if line.trim().is_empty() {
                continue;
            }
            // The first request must carry the token; later ones on the same connection may.
            if !authenticated {
                if !self.let_in(&line, token, seat.as_deref_mut(), &stream, &mut reader) {
                    break;
                }
                authenticated = true;
            }
            let reply = match serde_json::from_str::<Value>(&line) {
                Ok(msg) => {
                    let id = msg.get("id").cloned().unwrap_or(Value::Null);
                    let method = msg.get("method").and_then(Value::as_str).unwrap_or("").to_string();
                    let params = msg.get("params").cloned().unwrap_or(json!({}));
                    // A request that timed out may have finished since (#1618). `control.running` and
                    // `control.capabilities` only look, so they leave that reply where it is.
                    let late = pending.as_ref().filter(|_| !matches!(method.as_str(), "control.running" | "control.capabilities")).and_then(|p| {
                        match p.reply.try_recv() {
                            Ok(reply) => Some(reply),
                            Err(TryRecvError::Disconnected) => Some(json!({"ok": false, "error": "the app ended the request without a reply"})),
                            Err(TryRecvError::Empty) => None,
                        }
                    });
                    let mut r = if method == "control.running" {
                        json!({"ok": true, "result": running.result(connection)})
                    } else if method == "control.capabilities" {
                        json!({"ok": true, "result": self.protocol.capabilities()})
                    } else if method == "control.cancel" {
                        let r = cancel(&mut pending, late, params.get("id"), self.protocol.document());
                        (self.wake)();
                        r
                    } else if method == "control.pending" {
                        match (pending.take(), late) {
                            (None, _) => json!({"ok": true, "result": {"pending": null}}),
                            (Some(p), Some(reply)) => {
                                json!({"ok": true, "result": {"pending": p.id, "method": p.method, "done": true, "reply": reply}})
                            }
                            (Some(p), None) => {
                                let r = json!({"ok": true, "result": {"pending": p.id, "method": p.method, "done": false}});
                                pending = Some(p);
                                r
                            }
                        }
                    } else if let Some(p) = pending.as_ref().filter(|_| late.is_none()) {
                        // Nothing more is queued behind it, to run unseen when it ends.
                        json!({"ok": false, "busy": true, "error": busy_message(p, &method)})
                    } else if method == "control.subscribe" && events.is_some() {
                        if late.is_some() {
                            // As below: finished, and the client moved on without asking.
                            pending = None;
                        }
                        // Its events already say how the design moves; a second answer could only
                        // arrive behind a newer one.
                        {
                            let (event, revision, document) =
                                (self.protocol.change_event(), self.protocol.revision_method(), self.protocol.document());
                            json!({"ok": false, "error": format!("already subscribed: this connection is sent {event} lines; ask {revision} for the {document} now")})
                        }
                    } else {
                        if late.is_some() {
                            // Finished, and the client moved on without asking: it is dropped.
                            pending = None;
                        }
                        // A batch replaces many short requests: the whole of it may take long (#743).
                        let Summary { what, effect, command, steps, long } = self.protocol.summary(&method, &params);
                        let wait = if patient || long { waits.long } else { waits.short };
                        // Counted before the window answers, so it publishes every change from its
                        // answer on.
                        joining = (method == "control.subscribe").then(|| documents.join());
                        let (req, rrx) = ControlRequest::new(method.clone(), params);
                        let job = Arc::clone(&req.ticket);
                        let ticket = running.add(connection, &id, &req, command, steps);
                        if tx.send(req).is_err() {
                            break;
                        }
                        (self.wake)();
                        match rrx.recv_timeout(wait) {
                            Ok(r) => r,
                            Err(_) => {
                                let r = json!({"ok": false, "running": true, "error": timeout_message(&what, effect, self.protocol.document())});
                                pending = Some(Pending { id: id.clone(), method, what, reply: watch(rrx, ticket), job });
                                r
                            }
                        }
                    };
                    if let Some(o) = r.as_object_mut() {
                        o.insert("id".into(), id);
                    }
                    r
                }
                Err(e) => {
                    bad += 1;
                    json!({"ok": false, "error": format!("bad JSON: {e}")})
                }
            };
            // Subscribed once the window named the design (not when it refused or timed out).
            let sent = match joining.zip(document_of(&reply)) {
                Some((counted, seen)) => match Subscription::start(documents, self.protocol.change_event(), counted, &stream, seen, &reply) {
                    Some((subscription, sent)) => {
                        events = Some(subscription);
                        sent
                    }
                    None => {
                        send(&mut &*stream, &json!({"id": reply.get("id"), "ok": false, "error": "not subscribed: no thread left for the events"}))
                    }
                },
                None => answer(&stream, events.as_ref(), &reply),
            };
            if sent.is_err() {
                break;
            }
            if bad >= MAX_BAD_LINES {
                break;
            }
        }
        // Whoever else holds the socket (the list for `Stop`, the caller), the connection is over, and
        // so is a read or a write that waits on it.
        close_tcp(&stream);
    }
}

#[cfg(test)]
#[expect(clippy::disallowed_methods, reason = "a test client reads and writes through copies of its socket")]
mod tests {
    use super::*;
    use std::io::Write;

    /// The longest request line, as an app might accept.
    const MAX_LINE: usize = 16 << 20;

    /// An app whose requests all may change its document and take the short wait.
    struct Plain;

    impl Protocol for Plain {
        fn summary(&self, method: &str, _: &Value) -> Summary {
            Summary { what: format!("`{method}`"), effect: Effect::Changes, command: None, steps: None, long: false }
        }
        fn document(&self) -> &'static str {
            "design"
        }
        fn change_event(&self) -> &'static str {
            "design.changed"
        }
        fn revision_method(&self) -> &'static str {
            "document.revision"
        }
        fn docs(&self) -> &'static str {
            "docs/control-protocol.md"
        }
        fn capabilities(&self) -> Value {
            json!({})
        }
    }

    /// A server for [`Plain`] with these waits and this document watch.
    fn hub(waits: Waits, watch: &'static DocumentWatch) -> Arc<Hub> {
        Arc::new(Hub::new(Plain, || {}, MAX_LINE).with_waits(waits).with_watch(watch))
    }

    /// [`Plain`], except that only `slow` and `queued` take the short wait.
    struct Holding;

    impl Protocol for Holding {
        fn summary(&self, method: &str, params: &Value) -> Summary {
            Summary { long: !matches!(method, "slow" | "queued"), ..Plain.summary(method, params) }
        }
        fn document(&self) -> &'static str {
            Plain.document()
        }
        fn change_event(&self) -> &'static str {
            Plain.change_event()
        }
        fn revision_method(&self) -> &'static str {
            Plain.revision_method()
        }
        fn docs(&self) -> &'static str {
            Plain.docs()
        }
        fn capabilities(&self) -> Value {
            Plain.capabilities()
        }
    }

    /// A server for [`Holding`] whose test window holds `slow` and `queued` back: they time out at
    /// once, as neither has its reply yet, and every other request waits for its reply. The hour
    /// only stops a hung test.
    fn holding_hub() -> Arc<Hub> {
        let waits = Waits { short: Duration::ZERO, long: Duration::from_secs(3600), token: TOKEN_WAIT };
        Arc::new(Hub::new(Holding, || {}, MAX_LINE).with_waits(waits))
    }

    /// Wait until `hub` lists no request in `control.running`. A request that timed out leaves the
    /// list once its connection's `control.pending` has its reply. Each wait ends when the list
    /// tells the test that a request left it; one that runs out its ten seconds fails the test,
    /// even if the list has emptied since without telling it.
    fn wait_until_nothing_runs(hub: &Hub) {
        let mut list = hub.running.lock();
        while !list.is_empty() {
            let (now, waited) = hub.running.left.wait_timeout(list, Duration::from_secs(10)).unwrap_or_else(PoisonError::into_inner);
            list = now;
            assert!(!waited.timed_out(), "no request was reported leaving the list");
        }
        assert!(list.is_empty(), "a request still runs");
    }

    /// The channel never goes on the network: a listener on any address but loopback is refused,
    /// and nothing is served on it.
    #[test]
    fn a_listener_off_loopback_is_refused() {
        let (tx, _rx) = channel::<ControlRequest>();
        let open = TcpListener::bind("0.0.0.0:0").unwrap();
        let e = hub(Waits::default(), &DOCUMENT_WATCH).listen(open, "0123456789abcdef0123456789abcdef".into(), tx.clone(), false).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
        assert!(e.to_string().contains("loopback only"), "{e}");
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        assert!(hub(Waits::default(), &DOCUMENT_WATCH).listen(local, "0123456789abcdef0123456789abcdef".into(), tx, false).is_ok());
    }

    /// A connection that doesn't show the token in time is closed without a word, however it fills
    /// the time. One that does keeps working when it idles for longer than that.
    #[test]
    fn the_token_has_a_time_limit_and_an_authenticated_client_may_idle() {
        use std::io::Read;
        let token = "0123456789abcdef0123456789abcdef";
        let limit = Duration::from_secs(3600);
        // A server for one connection, whose clock stands still until the test moves it with the
        // returned `at` (the time since the connection's deadline was set). It returns once that
        // deadline is set: the clock's first reading.
        let serve_one = |limit: Duration| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let (tx, rx) = channel::<ControlRequest>();
            std::thread::spawn(move || {
                for req in rx {
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            });
            let start = Instant::now();
            let now = Arc::new(Mutex::new(start));
            let (read_tx, read) = channel::<()>();
            let clock: Clock = {
                let now = Arc::clone(&now);
                Arc::new(move || {
                    let t = *now.lock().unwrap();
                    // Told only once the time is read, so the test moves the clock after it.
                    let _ = read_tx.send(());
                    t
                })
            };
            let waits = Waits { short: Duration::from_secs(3600), long: Duration::from_secs(3600), token: limit };
            let hub = Arc::new(Hub::new(Plain, || {}, MAX_LINE).with_waits(waits).with_clock(clock));
            std::thread::spawn(move || {
                if let Some(stream) = listener.incoming().flatten().next() {
                    hub.serve(stream, token, tx, false);
                }
            });
            let s = TcpStream::connect(addr).unwrap();
            // Only stops a hung test.
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            read.recv_timeout(Duration::from_secs(20)).expect("the connection's deadline is set");
            let at = move |after: Duration| *now.lock().unwrap() = start + after;
            (s, at)
        };
        // What the server sent until it closed the connection.
        let until_closed = |s: &mut TcpStream| {
            let mut got = Vec::new();
            loop {
                let mut buf = [0u8; 256];
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => got.extend_from_slice(buf.get(..n).unwrap()),
                    Err(e) => {
                        assert!(!matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut), "still open");
                        break;
                    }
                }
            }
            got
        };
        // A connection that sends nothing is closed when the limit runs out on the socket's own
        // read timeout, without a word.
        let (mut s, _) = serve_one(Duration::from_millis(100));
        let got = until_closed(&mut s);
        assert!(got.is_empty(), "a silent connection was answered: {}", String::from_utf8_lossy(&got));
        for drip in [&b"\n"[..], b"\r\n \n", b" ", b"{"] {
            // Once the limit has passed, the next thing sent closes the connection without a
            // word, however the time before it was filled.
            let (mut s, at) = serve_one(limit);
            s.write_all(drip).unwrap();
            at(limit / 2);
            s.write_all(drip).unwrap();
            at(limit);
            let _ = s.write_all(drip);
            let got = until_closed(&mut s);
            assert!(got.is_empty(), "{drip:?} was answered: {}", String::from_utf8_lossy(&got));
            // Before the limit, the connection is still open: a request finished then is answered.
            // A `{` is the request's own first byte.
            let request = format!("{}\n", json!({"id": 1, "method": "ui.view", "token": token}));
            let rest = request.strip_prefix(std::str::from_utf8(drip).unwrap()).unwrap_or(&request);
            let (mut s, at) = serve_one(limit);
            s.write_all(drip).unwrap();
            at(limit - Duration::from_secs(60));
            s.write_all(rest.as_bytes()).unwrap();
            let mut l = String::new();
            BufReader::new(&s).read_line(&mut l).unwrap();
            assert!(serde_json::from_str::<Value>(&l).is_ok_and(|r| r["ok"] == true), "{drip:?} closed before the limit: {l}");
        }

        let (mut s, at) = serve_one(limit);
        let mut lines = BufReader::new(s.try_clone().unwrap());
        let mut ask = |line: Value| -> Value {
            writeln!(s, "{line}").unwrap();
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        assert_eq!(ask(json!({"id": 1, "method": "ui.view", "token": token}))["ok"], true);
        at(limit * 3);
        assert_eq!(ask(json!({"id": 2, "method": "ui.view"}))["ok"], true, "idle for longer than the limit");

        // A wrong token is still answered, at once.
        let (mut wrong, _) = serve_one(limit);
        writeln!(wrong, "{}", json!({"id": 1, "method": "ui.view", "token": "nope"})).unwrap();
        let mut l = String::new();
        BufReader::new(wrong).read_line(&mut l).unwrap();
        assert!(l.contains("unauthorized"), "{l}");
    }

    /// #1989: `control.cancel` cancels the connection's own outstanding request. One still
    /// waiting its turn is removed and never runs, and the connection is free at once; one that
    /// already runs in the app can't be, and says so; another connection's request is refused;
    /// with nothing outstanding there is nothing to cancel.
    #[test]
    fn control_cancel_cancels_only_this_connections_request() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let (gate_tx, gate_rx) = channel::<()>();
        // `()` once the window has taken `slow` to run it.
        let (started_tx, started) = channel::<()>();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = ran.clone();
        // A stand-in for the window thread: `queued` waits behind the others (never taken until
        // `slow` is done), `slow` runs until the gate opens.
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for req in rx {
                if req.method == "queued" {
                    held.push(req);
                    continue;
                }
                if !req.ticket.take() {
                    continue;
                }
                seen.lock().unwrap().push(req.method.clone());
                if req.method == "slow" {
                    let _ = started_tx.send(());
                    let _ = gate_rx.recv();
                }
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                if req.method == "slow" {
                    for req in held.drain(..) {
                        if req.ticket.take() {
                            seen.lock().unwrap().push(req.method.clone());
                        }
                    }
                }
            }
        });
        let hub = holding_hub();
        let server = Arc::clone(&hub);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&server));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let connect = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let out = s.try_clone().unwrap();
            (out, BufReader::new(s))
        };
        let ask = |(out, lines): &mut (TcpStream, BufReader<TcpStream>), v: Value| -> Value {
            writeln!(out, "{v}").unwrap();
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let mut a = connect();
        let mut b = connect();
        let r = ask(&mut b, json!({"id": 1, "method": "control.cancel", "token": token}));
        assert!(r["ok"] == true && r["result"]["cancelled"].is_null(), "nothing to cancel: {r}");

        // Waiting its turn: removed, never run, and the connection is free.
        let r = ask(&mut a, json!({"id": 1, "method": "queued", "token": token}));
        assert_eq!(r["running"], true, "{r}");
        let r = ask(&mut a, json!({"id": 2, "method": "control.cancel", "params": {"id": 1}}));
        assert_eq!((&r["ok"], &r["result"]["cancelled"], &r["result"]["outcome"]), (&json!(true), &json!(1), &json!("removed")), "{r}");
        assert!(r["result"]["note"].as_str().is_some_and(|n| n.contains("will not run")), "{r}");
        let r = ask(&mut a, json!({"id": 3, "method": "control.pending"}));
        assert_eq!(r["result"]["pending"], Value::Null, "{r}");

        // Already running in the app: it can't be, and it still answers.
        let r = ask(&mut a, json!({"id": 4, "method": "slow"}));
        assert_eq!(r["running"], true, "{r}");
        // The ten seconds only stop a hung test.
        started.recv_timeout(Duration::from_secs(10)).expect("the window took `slow`");
        let r = ask(&mut b, json!({"id": 2, "method": "control.cancel", "params": {"id": 4}}));
        assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.contains("its own requests")), "another connection's: {r}");
        let r = ask(&mut a, json!({"id": 5, "method": "control.cancel", "params": {"id": 99}}));
        assert!(r["ok"] == false && r["error"].as_str().is_some_and(|e| e.starts_with("nothing to cancel")), "{r}");
        let r = ask(&mut a, json!({"id": 6, "method": "control.cancel"}));
        assert!(r["ok"] == false && r["cancellable"] == false, "{r}");
        assert!(r["error"].as_str().is_some_and(|e| e.starts_with("cannot be cancelled") && e.contains("control.pending")), "{r}");
        gate_tx.send(()).unwrap();
        wait_until_nothing_runs(&hub);
        let r = ask(&mut a, json!({"id": 7, "method": "control.pending"}));
        assert_eq!(r["result"]["reply"]["result"], "slow", "{r}");
        let r = ask(&mut a, json!({"id": 8, "method": "control.cancel"}));
        assert!(r["ok"] == true && r["result"]["cancelled"].is_null(), "{r}");
        assert_eq!(*ran.lock().unwrap(), ["slow"], "the cancelled request never ran");
    }

    /// #1618: a request that outlasts its wait says it is still running; the connection keeps its
    /// reply for `control.pending`, and refuses other requests as `busy` until it lands, so none
    /// is queued to run unseen behind it.
    #[test]
    fn a_timed_out_request_can_be_asked_for_later() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        // The slow request is held until the test has seen it time out, so the test does not
        // race the clock on a loaded machine.
        let (gate_tx, gate_rx) = channel::<()>();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = ran.clone();
        std::thread::spawn(move || {
            for req in rx {
                seen.lock().unwrap().push(req.method.clone());
                if req.method == "slow" {
                    let _ = gate_rx.recv();
                }
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
            }
        });
        let hub = holding_hub();
        let server = Arc::clone(&hub);
        std::thread::spawn(move || {
            if let Some(stream) = listener.incoming().flatten().next() {
                server.serve(stream, token, tx, false);
            }
        });
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut out = s.try_clone().unwrap();
        let mut lines = BufReader::new(s);
        let mut ask = |v: Value| -> Value {
            writeln!(out, "{v}").unwrap();
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let r = ask(json!({"id": 1, "method": "slow", "token": token}));
        assert!(r["ok"] == false && r["running"] == true && r["error"].as_str().is_some_and(|e| e.starts_with("timeout")), "{r}");
        let r = ask(json!({"id": 2, "method": "ui.view"}));
        assert!(r["busy"] == true && r["id"] == 2, "{r}");
        let r = ask(json!({"id": 3, "method": "control.pending"}));
        assert_eq!((&r["result"]["pending"], &r["result"]["done"]), (&json!(1), &json!(false)), "{r}");
        gate_tx.send(()).unwrap();
        wait_until_nothing_runs(&hub);
        let r = ask(json!({"id": 4, "method": "control.pending"}));
        assert_eq!(
            (&r["result"]["pending"], &r["result"]["done"], &r["result"]["reply"]["result"]),
            (&json!(1), &json!(true), &json!("slow")),
            "{r}"
        );
        let r = ask(json!({"id": 5, "method": "control.pending"}));
        assert_eq!(r["result"]["pending"], Value::Null, "{r}");
        let r = ask(json!({"id": 6, "method": "ui.view"}));
        assert_eq!((&r["ok"], &r["result"]), (&json!(true), &json!("ui.view")), "{r}");
        assert_eq!(*ran.lock().unwrap(), ["slow", "ui.view"], "the busy request never reached the app");
    }

    /// #6985: a connection that sends `control.subscribe` gets the design in the reply, then a
    /// `design.changed` line each time the window publishes another: never before the reply,
    /// none for the same design, the latest after a burst, each line whole between its replies.
    /// A second subscribe is refused without reaching the window. A connection that did not
    /// subscribe gets no events, and one that closed is no longer counted.
    #[test]
    fn subscribed_connections_are_told_of_design_changes() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        // The window: it answers `control.subscribe` as the app does, publishing the design first;
        // then the design changes at once, before the reply may have been written.
        std::thread::spawn(move || {
            for req in rx {
                if req.method == "control.subscribe" {
                    WATCH.publish("d-1", 3);
                    let _ = req.reply.send(json!({"ok": true, "result": {"document_id": "d-1", "revision": 3}}));
                    WATCH.publish("d-1", 4);
                } else {
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            }
        });
        let hub = hub(Waits::default(), &WATCH);
        // `()` each time a connection's own thread is done with it.
        let (ended_tx, ended) = channel::<()>();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub, ended) = (tx.clone(), Arc::clone(&hub), ended_tx.clone());
                std::thread::spawn(move || {
                    hub.serve(stream, token, tx, false);
                    let _ = ended.send(());
                });
            }
        });
        let open = || {
            let s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            (s.try_clone().unwrap(), BufReader::new(s))
        };
        let next = |lines: &mut BufReader<TcpStream>| -> Value {
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            serde_json::from_str(&l).unwrap()
        };
        let changed = |id: &str, revision: u64| json!({"event": "design.changed", "params": {"document_id": id, "revision": revision}});

        let (mut quiet_out, mut quiet) = open();
        writeln!(quiet_out, "{}", json!({"id": 1, "method": "ui.view", "token": token})).unwrap();
        assert_eq!(next(&mut quiet)["id"], 1);

        let (mut out, mut lines) = open();
        writeln!(out, "{}", json!({"id": 1, "method": "control.subscribe", "token": token})).unwrap();
        assert_eq!(next(&mut lines), json!({"id": 1, "ok": true, "result": {"document_id": "d-1", "revision": 3}}));
        assert_eq!(next(&mut lines), changed("d-1", 4), "the change after the window's answer comes after the reply");
        assert!(WATCH.subscribed());
        // The design it was told of is no news; another revision is.
        WATCH.publish("d-1", 4);
        WATCH.publish("d-1", 5);
        assert_eq!(next(&mut lines), changed("d-1", 5));
        // A burst ends with its latest.
        for revision in 6..=10 {
            WATCH.publish("d-1", revision);
        }
        let mut last = 5;
        while last < 10 {
            let e = next(&mut lines);
            let revision = e["params"]["revision"].as_u64().unwrap();
            assert!(e["event"] == "design.changed" && revision > last, "{e} after {last}");
            last = revision;
        }
        // Another tab: another id, whatever its revision.
        WATCH.publish("d-2", 2);
        assert_eq!(next(&mut lines), changed("d-2", 2));
        // Subscribed already: refused here (the window would have published d-1 again).
        writeln!(out, "{}", json!({"id": 2, "method": "control.subscribe"})).unwrap();
        let r = next(&mut lines);
        assert!(r["id"] == 2 && r["ok"] == false && r["error"].as_str().is_some_and(|e| e.starts_with("already subscribed")), "{r}");
        // Replies still come, whole, and nothing else was sent meanwhile.
        writeln!(out, "{}", json!({"id": 3, "method": "ui.view"})).unwrap();
        assert_eq!(next(&mut lines), json!({"id": 3, "ok": true, "result": "ui.view"}));
        writeln!(quiet_out, "{}", json!({"id": 2, "method": "ui.view"})).unwrap();
        assert_eq!(next(&mut quiet), json!({"id": 2, "ok": true, "result": "ui.view"}), "no events without subscribing");
        // Closed, it is no longer counted once its own thread is done with it (the quiet one is
        // still open). The ten seconds only stop a hung test.
        drop((out, lines));
        ended.recv_timeout(Duration::from_secs(10)).expect("the closed connection ended");
        assert!(!WATCH.subscribed());
    }

    /// #8315: a closed connection leaves the watch at once. The seat of a subscribed connection
    /// goes when the connection's own thread sees the end of the stream, not only when the
    /// events thread notices: that thread waits for the design to move, so a connection that
    /// closed while the design stood still kept the watch counting it for a second or more.
    #[test]
    fn a_closed_connection_leaves_the_watch_at_once() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        // The window names the design once and then leaves it alone: nothing moves it, so the
        // events thread has nothing to write and only the end of the connection can retire it.
        std::thread::spawn(move || {
            for req in rx {
                if req.method == "control.subscribe" {
                    WATCH.publish("d-1", 3);
                    let _ = req.reply.send(json!({"ok": true, "result": {"document_id": "d-1", "revision": 3}}));
                } else {
                    let _ = req.reply.send(json!({"ok": true, "result": req.method}));
                }
            }
        });
        let hub = hub(Waits::default(), &WATCH);
        // `()` once the connection's own thread is done with it.
        let (ended_tx, ended) = channel::<()>();
        std::thread::spawn(move || {
            if let Some(stream) = listener.incoming().flatten().next() {
                hub.serve(stream, token, tx, false);
                let _ = ended_tx.send(());
            }
        });
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut out = s.try_clone().unwrap();
        let mut lines = BufReader::new(s);
        writeln!(out, "{}", json!({"id": 1, "method": "control.subscribe", "token": token})).unwrap();
        let mut l = String::new();
        lines.read_line(&mut l).unwrap();
        let reply: Value = serde_json::from_str(&l).unwrap();
        assert!(reply["ok"] == true, "{reply}");
        assert!(WATCH.subscribed(), "the connection is subscribed");
        // The client goes away without asking anything else. The design stands still, so the
        // events thread has nothing to write: the seat must be gone when the connection's own
        // thread is done, not when the events thread next wakes. The ten seconds only stop a hung
        // test.
        drop((out, lines));
        ended.recv_timeout(Duration::from_secs(10)).expect("the closed connection ended");
        assert!(!WATCH.subscribed(), "a closed connection is not counted on the watch");
    }

    /// #7226: the events thread leaves the watch at the first write its socket refuses, while the
    /// connection's own thread still holds the seat and has not seen the end of the stream.
    #[test]
    fn the_events_thread_leaves_the_watch_when_a_write_fails() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (socket, _) = listener.accept().unwrap();
        // The socket takes no more writes, as one to a client that closed: the next line fails.
        socket.shutdown(std::net::Shutdown::Write).unwrap();
        let lines = Arc::new(Lines { socket: Arc::new(socket), turn: Mutex::new(()) });
        let stop = Arc::new(AtomicBool::new(false));
        WATCH.publish("d-1", 3);
        let seat = Arc::new(Seat::new(WATCH.join()));
        // The connection's own thread, which keeps its share of the seat throughout.
        let held = Arc::clone(&seat);
        assert!(WATCH.subscribed(), "the connection is subscribed");
        // `()` once the events thread has ended.
        let (ended_tx, ended) = channel::<()>();
        let (l, s) = (Arc::clone(&lines), Arc::clone(&stop));
        std::thread::spawn(move || {
            send_events(&WATCH, "design.changed", &l, &s, ("d-1".to_string(), 3), seat);
            let _ = ended_tx.send(());
        });
        WATCH.publish("d-1", 4);
        // The ten seconds only stop a hung test.
        ended.recv_timeout(Duration::from_secs(10)).expect("the events thread ended at the failed write");
        assert!(!stop.load(Ordering::Relaxed), "nothing stopped the events thread but the write");
        assert!(!WATCH.subscribed(), "the seat left with the events thread");
        drop((held, client));
    }

    /// The token is read from a request object without building the rest of it: other fields,
    /// however large or nested, are only skipped. Anything but an object with a string token is
    /// no token.
    #[test]
    fn token_is_read_without_parsing_the_request() {
        assert_eq!(token_of(r#"{"id":1,"token":"abc","params":{"a":[1,[2,{"b":null}]]}}"#).as_deref(), Some("abc"));
        let flood = format!(r#"{{"params":[{}0],"token":"t"}}"#, "0,".repeat(1 << 20));
        assert_eq!(token_of(&flood).as_deref(), Some("t"));
        for no in [r#"["abc"]"#, r#"{"token":5}"#, r#"{"token":"a"} x"#, r#"{"id":1}"#, "GET / HTTP/1.1", r#""token""#] {
            assert_eq!(token_of(no), None, "{no}");
        }
    }

    /// #205: a connection runs nothing until a request carries the launch's token; a wrong or
    /// missing token, or garbage, is refused and the connection closed. Once shown, the token
    /// need not be repeated on that connection.
    #[test]
    fn requests_run_only_after_the_token() {
        use std::io::Read;
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        let ran = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = ran.clone();
        std::thread::spawn(move || {
            for req in rx {
                seen.lock().unwrap().push(req.method.clone());
                let _ = req.reply.send(json!({"ok": true, "result": null}));
            }
        });
        let hub = hub(Waits::default(), &DOCUMENT_WATCH);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (tx, hub) = (tx.clone(), Arc::clone(&hub));
                std::thread::spawn(move || hub.serve(stream, token, tx, false));
            }
        });
        let session = |lines: &[String]| {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            for l in lines {
                let _ = writeln!(s, "{l}");
            }
            let _ = s.shutdown(std::net::Shutdown::Write);
            let mut text = String::new();
            let _ = s.read_to_string(&mut text);
            text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>()
        };
        for first in [
            json!({"id": 1, "method": "app.quit", "params": {"force": true}}).to_string(),
            json!({"id": 1, "method": "app.quit", "token": "0123456789abcdef0123456789abcdee"}).to_string(),
            json!({"id": 1, "method": "app.quit", "token": "0123"}).to_string(),
            json!({"id": 1, "method": "app.quit", "token": 7}).to_string(),
            "not json".to_string(),
        ] {
            let replies = session(&[first.clone(), json!({"id": 2, "method": "app.quit", "token": token}).to_string()]);
            assert_eq!(replies.len(), 1, "{first}: closed after refusing: {replies:?}");
            assert!(replies[0]["error"].as_str().is_some_and(|e| e.starts_with("unauthorized")), "{first}: {replies:?}");
        }
        assert!(ran.lock().unwrap().is_empty(), "nothing ran without the token");
        let replies = session(&[
            json!({"id": 1, "method": "ui.inspect", "token": token}).to_string(),
            json!({"id": 2, "method": "engine.commands"}).to_string(),
        ]);
        assert_eq!(replies.len(), 2, "{replies:?}");
        assert!(replies.iter().all(|r| r["ok"] == true), "{replies:?}");
        assert_eq!(*ran.lock().unwrap(), ["ui.inspect", "engine.commands"]);
    }

    /// A request longer than the cap is refused instead of allocated.
    #[test]
    fn lines_past_the_cap_are_refused() {
        let flood = vec![b'A'; MAX_LINE + 2];
        let mut r = BufReader::new(flood.as_slice());
        let e = read_line(&mut r, MAX_LINE).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        assert!(e.to_string().contains(&format!("longer than {MAX_LINE} bytes")), "{e}");
    }

    /// The cap is exact: a line of `max` bytes is read, and one byte more is refused even when its
    /// newline arrives in the same read as the rest of it. The `\r\n` or `\n` after the line does
    /// not count toward the cap.
    #[test]
    fn the_cap_holds_for_a_line_read_at_once() {
        for end in [&b"\n"[..], &b"\r\n"[..]] {
            let mut fits = vec![b'A'; 1000];
            fits.extend_from_slice(end);
            assert_eq!(read_line(&mut BufReader::new(fits.as_slice()), 1000).unwrap().unwrap().len(), 1000);
            let mut over = vec![b'A'; 1001];
            over.extend_from_slice(end);
            let e = read_line(&mut BufReader::new(over.as_slice()), 1000).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        }
    }

    /// The cap holds when the line arrives a few bytes at a time, and at the end of the stream:
    /// a `\r\n` split across two reads does not count toward it, and a last line of one byte
    /// more than the cap with no newline is refused.
    #[test]
    fn the_cap_holds_across_reads() {
        let mut fits = vec![b'A'; 1000];
        fits.extend_from_slice(b"\r\n");
        assert_eq!(read_line(&mut BufReader::with_capacity(7, fits.as_slice()), 1000).unwrap().unwrap().len(), 1000);
        let last = vec![b'A'; 1001];
        let e = read_line(&mut BufReader::with_capacity(7, last.as_slice()), 1000).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
    }

    /// A read interrupted by a signal is tried again instead of ending the connection, and a
    /// `\r` before the newline is not part of the line.
    #[test]
    fn interrupted_reads_are_retried() {
        struct Interrupting(Vec<&'static [u8]>);
        impl std::io::Read for Interrupting {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                let chunk = self.0.remove(0);
                if chunk.is_empty() {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                buf[..chunk.len()].copy_from_slice(chunk);
                Ok(chunk.len())
            }
        }
        let mut r = BufReader::new(Interrupting(vec![b"", b"{\"a\"", b"", b":1}\r\n"]));
        assert_eq!(read_line(&mut r, MAX_LINE).unwrap().unwrap(), b"{\"a\":1}");
        assert!(read_line(&mut r, MAX_LINE).unwrap().is_none());
    }

    /// A read that times out before the token is shown fails with `TimedOut`, which closes the
    /// connection without a reply.
    #[test]
    fn timed_out_reads_report_timed_out() {
        struct Slow;
        impl std::io::Read for Slow {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::WouldBlock.into())
            }
        }
        let e = read_line(&mut BufReader::new(Slow), MAX_LINE).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
    }

    /// Ordinary framing: lines split on newlines, blank lines kept, no trailing newline needed.
    #[test]
    fn lines_split_on_newlines() {
        let text = b"{\"a\":1}\n\n{\"b\":2}\nlast".to_vec();
        let mut r = BufReader::new(text.as_slice());
        let mut got = Vec::new();
        while let Some(line) = read_line(&mut r, MAX_LINE).unwrap() {
            got.push(String::from_utf8(line).unwrap());
        }
        assert_eq!(got, vec!["{\"a\":1}", "", "{\"b\":2}", "last"]);
        assert!(read_line(&mut r, MAX_LINE).unwrap().is_none());
    }

    /// A line that spans several reads of the underlying stream still arrives whole.
    #[test]
    fn lines_longer_than_one_buffer_arrive_whole() {
        let long = "x".repeat(200_000);
        let text = format!("{long}\n{long}\n").into_bytes();
        let mut r = BufReader::with_capacity(64, text.as_slice());
        assert_eq!(read_line(&mut r, MAX_LINE).unwrap().unwrap().len(), long.len());
        assert_eq!(read_line(&mut r, MAX_LINE).unwrap().unwrap().len(), long.len());
        assert!(read_line(&mut r, MAX_LINE).unwrap().is_none());
        // The same line against a smaller cap is refused.
        let mut r = BufReader::with_capacity(64, text.as_slice());
        assert!(read_line(&mut r, 1000).is_err());
    }

    /// A large reply reaches the socket in a few buffered writes, not one per JSON piece (a
    /// component tree of thousands of components took half a second to send) and not as one copy
    /// of the whole line, and reads back as it was.
    #[test]
    fn a_large_reply_is_written_in_a_few_buffered_writes() {
        struct Counted {
            writes: usize,
            largest: usize,
            bytes: Vec<u8>,
        }
        impl Write for Counted {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.writes += 1;
                self.largest = self.largest.max(buf.len());
                self.bytes.extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let components: Vec<Value> = (0..2000).map(|i| json!({"id": i, "name": format!("Part {i}"), "bodies": ["a", "b"], "parent": 0})).collect();
        let reply = json!({"ok": true, "id": 7, "result": {"components": components}});
        let mut out = Counted { writes: 0, largest: 0, bytes: Vec::new() };
        send(&mut out, &reply).unwrap();
        const BUFFER: usize = 64 * 1024;
        assert!(out.bytes.len() > BUFFER, "the reply must not fit in one buffer");
        assert!(out.writes <= out.bytes.len().div_ceil(BUFFER) + 1, "{} writes for {} bytes", out.writes, out.bytes.len());
        // Every JSON fragment in this fixture is shorter than the buffer.
        // Fragments at least as large as the buffer can bypass it.
        assert!(out.largest <= BUFFER);
        assert_eq!(out.bytes.last(), Some(&b'\n'));
        assert_eq!(serde_json::from_slice::<Value>(&out.bytes).unwrap(), reply);
    }

    /// A listener whose accepting thread can't start gives the error and leaves its port free.
    #[test]
    fn a_listener_that_gets_no_thread_is_an_error_and_closes_its_port() {
        let reserved = craft_testkit::port::ReservedPort::new().unwrap();
        let (tx, _rx) = channel::<ControlRequest>();
        let start: Start = Arc::new(|_| Err(std::io::Error::other("no thread left")));
        let hub = hub(Waits::default(), &DOCUMENT_WATCH);
        let e = hub.listen_on(reserved.listen().unwrap(), "0123456789abcdef0123456789abcdef".into(), tx, false, start).err().unwrap();
        assert!(e.to_string().contains("no thread left"), "{e}");
        let bound = reserved.listen();
        assert!(bound.is_ok(), "the port is free again: {:?}", bound.err());
    }

    /// A connection whose thread can't start is told why and closed. It keeps no place, so after
    /// more of them than the listener serves at once, the next connection is served.
    #[test]
    fn connections_that_get_no_thread_are_refused_and_the_next_one_is_served() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        std::thread::spawn(move || {
            for req in rx {
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
            }
        });
        let refused = MAX_CONNECTIONS + 1;
        let asked = std::sync::atomic::AtomicUsize::new(0);
        // The first thread accepts the connections; the next ones, one per connection, fail.
        let start: Start = Arc::new(move |work| {
            if (1..=refused).contains(&asked.fetch_add(1, Ordering::SeqCst)) {
                return Err(std::io::Error::other("no thread left"));
            }
            std::thread::Builder::new().spawn(work).map(drop)
        });
        let stop = hub(Waits::default(), &DOCUMENT_WATCH).listen_on(listener, token.into(), tx, false, start).unwrap();
        let connect = || {
            let s = TcpStream::connect(addr).unwrap();
            // Only stops a hung test.
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            s
        };
        for at in 0..refused {
            let mut lines = BufReader::new(connect());
            let mut l = String::new();
            lines.read_line(&mut l).unwrap();
            let reply: Value = serde_json::from_str(&l).unwrap();
            assert!(reply["ok"] == false && reply["error"].as_str().is_some_and(|e| e.contains("no thread")), "connection {at}: {reply}");
            l.clear();
            assert_eq!(lines.read_line(&mut l).unwrap(), 0, "connection {at} is closed: {l}");
        }
        let mut client = connect();
        writeln!(client, "{}", json!({"id": 1, "method": "ui.view", "token": token})).unwrap();
        let mut l = String::new();
        BufReader::new(&client).read_line(&mut l).unwrap();
        assert!(serde_json::from_str::<Value>(&l).is_ok_and(|r| r["ok"] == true), "{l}");
        stop.stop();
    }

    /// A client with the token takes the oldest waiting place and gets served. Once the signed-in
    /// places fill, the hub refuses the next connection.
    #[test]
    fn a_client_with_the_token_is_served_while_silent_connections_fill_every_waiting_place() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = channel::<ControlRequest>();
        std::thread::spawn(move || {
            for req in rx {
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
            }
        });
        // The token wait is far off, so it ends no silent connection.
        let waits = Waits { token: Duration::from_secs(3600), ..Waits::default() };
        let hub = hub(waits, &DOCUMENT_WATCH);
        let stop = hub.listen_stoppable(listener, token.into(), tx, false).unwrap();
        let connect = || {
            let s = TcpStream::connect(addr).unwrap();
            // Only stops a hung test.
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            s
        };
        let line = |s: &TcpStream| {
            let mut l = String::new();
            BufReader::new(s).read_line(&mut l).unwrap();
            serde_json::from_str::<Value>(&l).unwrap()
        };
        let ask = |client: &mut TcpStream| {
            writeln!(client, "{}", json!({"id": 0, "method": "ui.view", "token": token})).unwrap();
            let reply = line(client);
            assert_eq!(reply["ok"], true, "{reply}");
        };
        let mut clients = Vec::new();
        let sign_in = || {
            let mut client = connect();
            ask(&mut client);
            clients.push(client.try_clone().unwrap());
            client
        };
        craft_testkit::waiting::fill_waiting_places(MAX_WAITING, connect, sign_in, ask);

        // The clients are still connected. Each seat frees its waiting place as soon as it signs in.
        let mut seats = Vec::new();
        for _ in clients.len()..MAX_CONNECTIONS {
            let mut seat = hub.connections.admit(|| {}).unwrap();
            seat.sign_in().unwrap();
            seats.push(seat);
        }
        let reply = line(&connect());
        assert_eq!(reply, json!({"ok": false, "error": TOO_MANY}));
        stop.stop();
    }

    /// A client that shows the token when every place for one has been taken since it connected is
    /// told so, and one that was closed for a newer connection is not let in.
    #[test]
    fn a_client_that_gets_no_signed_in_place_is_not_served() {
        let token = "0123456789abcdef0123456789abcdef";
        let said = |connections: Connections, mut seat: ConnectionSeat| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            // Only stops a hung test.
            client.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            writeln!(client, "{}", json!({"id": 1, "method": "ui.view", "token": token})).unwrap();
            client.shutdown(std::net::Shutdown::Write).unwrap();
            let (stream, _) = listener.accept().unwrap();
            let (tx, rx) = channel::<ControlRequest>();
            hub(Waits::default(), &DOCUMENT_WATCH).serve_seated(Arc::new(stream), token, tx, false, Some(&mut seat));
            assert!(rx.try_recv().is_err(), "the request reached the window");
            drop(connections);
            let mut said = String::new();
            std::io::Read::read_to_string(&mut client, &mut said).unwrap();
            said
        };
        let full = Connections::new(1, 2);
        let late = full.admit(|| {}).ok().unwrap();
        let mut signed_in = full.admit(|| {}).ok().unwrap();
        signed_in.sign_in().unwrap();
        assert_eq!(said(full, late), format!("{}\n", json!({"ok": false, "error": TOO_MANY})));
        let one = Connections::new(1, 1);
        let closed = one.admit(|| {}).ok().unwrap();
        let _newer = one.admit(|| {}).ok().unwrap();
        assert_eq!(said(one, closed), "");
    }

    /// A stopped listener frees its port at once and ends the connections it had, so a channel
    /// turned off in the settings leaves nothing listening and can be turned on again on the
    /// same port.
    #[test]
    fn a_stopped_listener_closes_its_port_and_its_connections() {
        use std::io::Read;
        let token = "0123456789abcdef0123456789abcdef";
        let reserved = craft_testkit::port::ReservedPort::new().unwrap();
        let listener = reserved.listen().unwrap();
        let port = reserved.port();
        let (tx, rx) = channel::<ControlRequest>();
        let (requests_open, requests_ended) = channel::<()>();
        std::thread::spawn(move || {
            let _requests_open = requests_open;
            for req in rx {
                let result = if req.method == "control.subscribe" { json!({"document_id": "d-1", "revision": 1}) } else { json!(req.method) };
                let _ = req.reply.send(json!({"ok": true, "result": result}));
            }
        });
        let stop = hub(Waits::default(), &DOCUMENT_WATCH).listen_stoppable(listener, token.into(), tx, false).unwrap();
        assert_eq!(stop.port(), port);
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        // Only stops a hung test.
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        // Once its subscribe request is answered, the server holds the connection and its events
        // thread holds a cloned socket, so stopping has both to close. It has shown the token,
        // so the token wait cannot end it: only stopping can.
        writeln!(client, "{}", json!({"id": 1, "method": "control.subscribe", "token": token})).unwrap();
        let mut l = String::new();
        BufReader::new(&client).read_line(&mut l).unwrap();
        assert!(serde_json::from_str::<Value>(&l).is_ok_and(|r| r["ok"] == true), "{l}");
        stop.stop();
        let mut byte = [0u8; 1];
        match client.read(&mut byte) {
            Ok(n) => assert_eq!(n, 0, "the connection ends"),
            Err(e) => {
                assert!(!matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut), "the connection ends, not waits: {e}")
            }
        }
        // The connection's thread held the last sender of requests while it waited for the next line.
        let ended = requests_ended.recv_timeout(Duration::from_secs(60));
        assert_eq!(ended, Err(std::sync::mpsc::RecvTimeoutError::Disconnected), "the connection's thread ends");
        // `stop` returns once the port is closed.
        let bound = reserved.listen();
        assert!(bound.is_ok(), "the port is free again: {:?}", bound.err());
    }

    /// Stopping while a request is still being answered returns within its bound rather than
    /// hanging on the reply; the connection ends once the reply lands, and only then is the
    /// port free to bind again.
    #[test]
    fn stopping_with_a_reply_pending_returns_within_its_bound() {
        let token = "0123456789abcdef0123456789abcdef";
        let reserved = craft_testkit::port::ReservedPort::new().unwrap();
        let listener = reserved.listen().unwrap();
        let port = reserved.port();
        let (tx, rx) = channel::<ControlRequest>();
        let (gate_tx, gate_rx) = channel::<()>();
        let (seen_tx, seen) = channel::<()>();
        let (requests_open, requests_ended) = channel::<()>();
        std::thread::spawn(move || {
            let _requests_open = requests_open;
            for req in rx {
                let _ = seen_tx.send(());
                let _ = gate_rx.recv();
                let _ = req.reply.send(json!({"ok": true, "result": req.method}));
            }
        });
        let stop = hub(Waits::default(), &DOCUMENT_WATCH).listen_stoppable(listener, token.into(), tx, false).unwrap();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        writeln!(client, "{}", json!({"id": 1, "method": "ui.view", "token": token})).unwrap();
        // The window has the request and is holding its reply behind the gate.
        assert_eq!(seen.recv_timeout(Duration::from_secs(60)), Ok(()), "the request reached the window");
        // Stopping on its own thread: it must hand back while the reply is still gated, which
        // the handshake shows without bounding wall-clock time.
        let (stopped_tx, stopped) = channel::<()>();
        std::thread::spawn(move || {
            stop.stop();
            let _ = stopped_tx.send(());
        });
        assert_eq!(stopped.recv_timeout(Duration::from_secs(60)), Ok(()), "stop returns while the reply is pending");
        // The reply lands: the connection ends and its thread with it.
        gate_tx.send(()).unwrap();
        let mut l = String::new();
        let _ = BufReader::new(&client).read_line(&mut l);
        let ended = requests_ended.recv_timeout(Duration::from_secs(60));
        assert_eq!(ended, Err(std::sync::mpsc::RecvTimeoutError::Disconnected), "the connection's thread ends");
        drop(client);
        let bound = reserved.listen();
        assert!(bound.is_ok(), "the port is free once the connection ends: {:?}", bound.err());
    }

    /// Another handle to the socket, as a child process can hold one on Windows, does not keep a
    /// connection open that [`Hub::serve`] ended.
    #[test]
    fn a_served_connection_ends_while_another_handle_to_it_exists() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        // Only stops a hung test.
        client.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        writeln!(client, "{}", json!({"id": 1, "method": "ui.view", "token": "0123456789abcdef0123456789abcdef"})).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let other = stream.try_clone().unwrap();
        let (tx, window) = channel::<ControlRequest>();
        // The app is gone, so the first request ends the connection without a reply.
        drop(window);
        hub(Waits::default(), &DOCUMENT_WATCH).serve(stream, "0123456789abcdef0123456789abcdef", tx, false);
        let mut said = String::new();
        std::io::Read::read_to_string(&mut client, &mut said).expect("the connection ends");
        assert_eq!(said, "");
        drop(other);
    }

    /// A read that waits on another handle to the socket ends with the connection.
    #[test]
    fn the_end_of_a_served_connection_ends_the_read_that_waits_on_another_handle_to_it() {
        let token = "0123456789abcdef0123456789abcdef";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        writeln!(client, "{}", json!({"id": 1, "method": "ui.view", "token": token})).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let other = Arc::new(stream.try_clone().unwrap());
        let (tx, window) = channel::<ControlRequest>();
        let app = std::thread::spawn(move || {
            let request = window.recv().unwrap();
            // Only stops a hung test. Set here, because the first request clears the limit of the socket.
            other.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let reads = Arc::clone(&other);
            let read = std::thread::spawn(move || std::io::Read::read(&mut &*reads, &mut [0; 1]));
            // Canceling finds the read once it waits, and leaves it waiting while the socket is open.
            #[cfg(windows)]
            while !craft_win32::socket::cancel_io(&*other) {
                assert!(!read.is_finished(), "the read waits for input");
                std::thread::yield_now();
            }
            // The reply can't be sent, which ends the connection.
            other.shutdown(std::net::Shutdown::Write).unwrap();
            request.reply.send(json!({"ok": true})).unwrap();
            read.join().unwrap()
        });
        hub(Waits::default(), &DOCUMENT_WATCH).serve(stream, token, tx, false);
        let read = app.join().unwrap();
        assert!(!matches!(&read, Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)), "{read:?}");
    }

    /// A child process the app starts while it serves a connection gets no handle to it, so a
    /// connection the server ends is closed for the client too (#5346).
    #[test]
    fn a_child_process_does_not_keep_a_closed_connection_open() {
        let token = "0123456789abcdef0123456789abcdef";
        // Nothing reaches the window: the connection's own thread answers every line sent here.
        let (tx, _window) = channel::<ControlRequest>();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let stop = hub(Waits::default(), &DOCUMENT_WATCH).listen_stoppable(listener, token.into(), tx, false).unwrap();
        let client = TcpStream::connect(("127.0.0.1", stop.port())).unwrap();
        // Only stops a hung test.
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let (mut out, mut lines, mut l) = (&client, BufReader::new(&client), String::new());
        // Once its first request is answered, the server holds the connection.
        writeln!(out, "{}", json!({"id": 1, "method": "control.capabilities", "token": token})).unwrap();
        lines.read_line(&mut l).unwrap();
        assert!(serde_json::from_str::<Value>(&l).is_ok_and(|r| r["ok"] == true), "{l}");
        // Started now, as Reveal starts the file manager; it runs until its input closes.
        let mut child = std::process::Command::new(if cfg!(windows) { "sort" } else { "cat" })
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Too many lines that are not JSON: the server ends the connection.
        out.write_all("not json\n".repeat(MAX_BAD_LINES).as_bytes()).unwrap();
        for _ in 0..MAX_BAD_LINES {
            l.clear();
            lines.read_line(&mut l).unwrap();
            assert!(serde_json::from_str::<Value>(&l).is_ok_and(|r| r["error"].as_str().is_some_and(|e| e.starts_with("bad JSON"))), "{l}");
        }
        let ended = std::io::Read::read_to_end(&mut lines, &mut Vec::new());
        assert!(child.try_wait().unwrap().is_none(), "the child process ended first");
        drop(child.stdin.take());
        child.wait().unwrap();
        assert!(ended.is_ok(), "the connection the server ended stayed open while a child process ran: {ended:?}");
        stop.stop();
    }
}
