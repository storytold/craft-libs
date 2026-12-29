//! The app's tools for a command-line agent (Claude Code, Codex, OpenCode).
//!
//! Those programs run their own loop and reach tools over MCP. This serves the app's tools (its
//! [`AgentTools`](crate::AgentTools) over the [`Remote`] bridge, plus `load_skill`) on a loopback
//! HTTP endpoint for the length of the conversation: one JSON-RPC message (or batch) per `POST`,
//! answered as `application/json` (MCP's Streamable HTTP transport without server-sent events).
//!
//! Only this app's child processes are meant to call it: it listens on 127.0.0.1 only, refuses a
//! request without the bearer token handed to the child, and refuses browser requests (an `Origin`
//! header, or a `Host` that is not loopback). Tool calls pass the Ask/Auto gate and report to the
//! panel.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use craft_control_protocol::connections::{Connections, Seat};
use craft_jsonrpc::RpcError;
use serde_json::{Value, json};

use crate::bridge::Remote;
use crate::session::{ChatEvent, summarize};
use crate::tools::{AgentContext, ToolResult};
use crate::{Run, TurnFlag};

/// The largest request body accepted (tool arguments are small; an image goes the other way).
const MAX_BODY: usize = 16 * 1024 * 1024;
/// The largest header block accepted.
const MAX_HEADERS: usize = 64 * 1024;
/// How long a call waits for the person's Allow before it is refused.
/// Short under test, so a wait that misses its run's end shows as a time-out, not a hang.
const ALLOW_WAIT: Duration = if cfg!(test) { Duration::from_secs(5) } else { Duration::from_secs(600) };

/// How often a wait for an Allow looks whether its turn is still on.
const ALLOW_POLL: Duration = Duration::from_millis(100);
/// The most connections that have shown the token served at once; more are closed unread. The
/// program opens a few.
const MAX_CONNECTIONS: usize = 32;
/// The most connections beside those that may wait to show the token. When all wait, a new one closes
/// the one that has waited longest.
const MAX_WAITING: usize = 16;
/// How long a new connection has to start the request that shows the token. The program connects
/// when it has a request to send.
const TOKEN_WAIT: Duration = Duration::from_secs(10);
/// How long a connection that has shown the token may wait for the program's next request: it thinks between them.
const IDLE_WAIT: Duration = Duration::from_secs(900);
/// How long one request may take to arrive once its first byte has: a peer that trickles one in
/// can't hold a connection for longer.
const REQUEST_TIME: Duration = Duration::from_secs(60);

/// Where a tool call reports to the panel, and how much it may do without asking.
#[derive(Clone)]
pub struct Gate {
    /// The app's rules: which calls ask, the card titles, the read-only set.
    pub context: Arc<dyn AgentContext>,
    /// 0: ask before what the app says needs an Allow, 1: auto (shared with the panel's toggle).
    pub permission: Arc<AtomicU8>,
    /// The panel's event stream.
    pub sink: Arc<dyn Fn(ChatEvent) + Send + Sync>,
    /// The running turn's Stop flag. A request is tied to the turn it arrived in: once that turn
    /// was stopped or another one started, it runs nothing.
    pub turn: TurnFlag,
    /// Set when a call changed the document, so the turn can end with a look at it.
    pub edited: Arc<AtomicBool>,
    /// The skills `load_skill` answers from (a tool this endpoint adds to the app's own).
    pub skills: crate::skills::SkillBook,
    /// The app's read-only mode (shared with the panel): only the read-only tools are listed and run.
    pub read_only: Arc<AtomicBool>,
    /// The running turn started in the read-only mode: it stays read-only to its end, whatever the
    /// window does meanwhile.
    pub turn_read_only: Arc<AtomicBool>,
}

impl Gate {
    /// The read-only mode holds for this call: the turn started in it, or the window is in it now.
    fn reading_only(&self) -> bool {
        self.turn_read_only.load(Ordering::Relaxed) || self.read_only.load(Ordering::Relaxed)
    }
}

/// The flag of the turn running now.
fn current(turn: &TurnFlag) -> Arc<Run> {
    turn.read().map(|t| t.clone()).unwrap_or_else(|_| Run::ended())
}

/// Whether a request that arrived in the turn of `stamp` may still act: that turn runs and was not
/// stopped.
fn live(turn: &TurnFlag, stamp: &Arc<Run>) -> bool {
    !stamp.stopped() && Arc::ptr_eq(&current(turn), stamp)
}

/// A running endpoint; dropping it stops the listener.
pub struct Endpoint {
    pub url: String,
    /// The bearer token requests need now; [`renew`](Self::renew) replaces it.
    token: Arc<RwLock<String>>,
    stop: Arc<AtomicBool>,
    port: u16,
}

impl Endpoint {
    /// The bearer token requests need now.
    pub fn token(&self) -> String {
        self.token.read().map(|t| t.clone()).unwrap_or_default()
    }

    /// Replace the token, so whoever holds the old one (an earlier run of the program, or what it
    /// left behind) is refused from now on; the new one is for the next run.
    pub fn renew(&self) -> Result<String, String> {
        let token = new_token()?;
        let mut current = self.token.write().map_err(|_| "the endpoint's token is unreadable".to_string())?;
        current.clone_from(&token);
        Ok(token)
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the blocking accept so the thread sees the flag.
        let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(200));
    }
}

/// One JSON-RPC message on its way to the server thread, the Stop flag of the turn it arrived in,
/// and where its answer goes.
type Job = (Value, Arc<Run>, Sender<Option<Value>>);

/// Start serving the app's tools on a free loopback port.
pub fn start(remote: Remote, gate: Gate) -> std::io::Result<Endpoint> {
    start_waiting(remote, gate, TOKEN_WAIT)
}

/// [`start`], with `token_wait` for the time a new connection has to start the request that shows the
/// token.
fn start_waiting(remote: Remote, gate: Gate, token_wait: Duration) -> std::io::Result<Endpoint> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = Arc::new(RwLock::new(new_token().map_err(std::io::Error::other)?));
    let stop = Arc::new(AtomicBool::new(false));

    // One server thread keeps the MCP session state; the connections hand it messages in turn.
    let (jobs, inbox) = channel::<Job>();
    let turn = gate.turn.clone();
    std::thread::Builder::new().name("craft-agent-mcp".into()).spawn(move || serve_jobs(&remote, &gate, &inbox))?;

    let accept_stop = stop.clone();
    let accept_token = token.clone();
    let connections = Connections::new(MAX_CONNECTIONS, MAX_WAITING);
    std::thread::Builder::new().name("craft-agent-mcp-accept".into()).spawn(move || {
        for stream in listener.incoming() {
            if accept_stop.load(Ordering::Relaxed) {
                break;
            }
            let stream = match stream {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    log::debug!("a connection to the MCP endpoint failed: {e}");
                    continue;
                }
            };
            // Bounded before anything is read: a peer without the token can't tie up more.
            let mut seat = match connections.admit_tcp(&stream) {
                Ok(seat) => seat,
                Err(why) => {
                    log::debug!("refused a connection to the MCP endpoint: {why:?}");
                    continue;
                }
            };
            let jobs = jobs.clone();
            let token = accept_token.clone();
            let turn = turn.clone();
            if let Err(e) = std::thread::Builder::new().name("craft-agent-mcp-conn".into()).spawn(move || {
                connection(&stream, &token, &turn, &jobs, &mut seat, Instant::now() + token_wait);
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }) {
                log::warn!("can't start a connection thread: {e}");
            }
        }
    })?;
    Ok(Endpoint { url: format!("http://127.0.0.1:{port}/mcp"), token, stop, port })
}

fn serve_jobs(remote: &Remote, gate: &Gate, inbox: &Receiver<Job>) {
    let mut server = Server::new(remote, gate);
    while let Ok((msg, stamp, reply)) = inbox.recv() {
        let _ = reply.send(server.handle(&msg, &stamp));
    }
}

/// The MCP server of one conversation: the initialize handshake, `tools/list` and `tools/call`.
pub(crate) struct Server<'a> {
    session: craft_mcp::Session,
    remote: &'a Remote,
    gate: &'a Gate,
}

impl<'a> Server<'a> {
    pub(crate) fn new(remote: &'a Remote, gate: &'a Gate) -> Self {
        let id = crate::cli::server_name(gate.context.app_id());
        let mut session = craft_mcp::Session::new(id, env!("CARGO_PKG_VERSION"), craft_mcp::Policy::Compatible);
        if let Some(text) = gate.context.mcp_instructions() {
            session.set_instructions(text);
        }
        Self { session, remote, gate }
    }

    /// The answer to one JSON-RPC message or batch that arrived in the turn of `stamp`; `None` for
    /// notifications alone.
    pub(crate) fn handle(&mut self, msg: &Value, stamp: &Arc<Run>) -> Option<Value> {
        let in_batch = msg.is_array();
        let limits = craft_mcp::jsonrpc_limits();
        let Self { session, remote, gate } = self;
        let session = std::cell::RefCell::new(session);
        let answer = craft_jsonrpc::process(
            msg,
            limits,
            |request| {
                if let Some(answer) = session.borrow_mut().request(request, in_batch) {
                    return answer;
                }
                match request.method {
                    "tools/list" => Ok(craft_mcp::tool_list(Value::Array(list(remote, gate, stamp)?))),
                    "tools/call" => {
                        let params = request.params.cloned().unwrap_or_else(|| json!({}));
                        let (name, args) = craft_mcp::tool_call(&params)?;
                        let id = request.id.map_or_else(String::new, Value::to_string);
                        Ok(call(remote, gate, stamp, &id, name, &args).to_value())
                    }
                    _ => Err(RpcError::new(-32601, "Method not found")),
                }
            },
            |request| session.borrow_mut().notification(request),
        );
        match answer {
            Ok(a) => a,
            Err(e) => Some(craft_jsonrpc::error_response(Value::Null, e.rpc_error())),
        }
    }
}

/// The tools the agent is offered: the app's, `load_skill`, and only the read-only ones while the
/// app reads only. A run that is over gets none: the window may show another document by now.
fn list(remote: &Remote, gate: &Gate, stamp: &Arc<Run>) -> Result<Vec<Value>, RpcError> {
    let over = || RpcError::new(-32603, "the agent's run is over");
    if !live(&gate.turn, stamp) {
        return Err(over());
    }
    let mut tools = remote.tools().map_err(|e| RpcError::new(-32603, e))?;
    if !live(&gate.turn, stamp) {
        return Err(over());
    }
    tools.push(crate::skills::tool_definition());
    if gate.reading_only() {
        tools = match gate.context.read_only() {
            Some(set) => set.filter(&tools),
            None => vec![crate::skills::tool_definition()],
        };
    }
    Ok(tools)
}

/// Run one call that arrived in the turn of `stamp` through the Stop check, the read-only refusal
/// and the Ask/Auto gate, reporting its card to the panel.
pub(crate) fn call(remote: &Remote, gate: &Gate, stamp: &Arc<Run>, call_id: &str, name: &str, args: &Value) -> ToolResult {
    let context = &gate.context;
    let end = |ok: bool, title: String, text: &str| {
        (gate.sink)(ChatEvent::ToolEnd { id: call_id.to_string(), name: name.to_string(), ok, title, text: summarize(text) });
    };
    let refused = || {
        let reason = context.read_only_refusal(name, args)?;
        end(false, context.tool_title(name, args), &reason);
        Some(ToolResult::error(format!("Not run: {reason}")))
    };
    let stopped = || ToolResult::error("Not run: the user stopped the agent");
    // A call from a run that was stopped or is over runs nothing, and shows no card in the next.
    let early = while_live(gate, stamp, || {
        (gate.sink)(ChatEvent::ToolStart { id: call_id.to_string(), name: name.to_string(), args: args.clone() });
        // Loading a skill only reads, whatever the app's read-only set lists.
        if name == crate::skills::TOOL_NAME {
            let (text, ok) = crate::skills::call(&gate.skills, args);
            end(ok, context.tool_title(name, args), &text);
            return Some(if ok { ToolResult::text(text) } else { ToolResult::error(text) });
        }
        if gate.reading_only() { refused() } else { None }
    });
    match early {
        None => return stopped(),
        Some(Some(done)) => return done,
        Some(None) => {}
    }
    if let Some(reason) = context.approval(name, args)
        && gate.permission.load(Ordering::Relaxed) == 0
    {
        // The card's id is its run's own: JSON-RPC ids start again in every run of the program.
        let card = format!("{:p}-{call_id}", Arc::as_ptr(stamp));
        let (tx, rx) = channel();
        let permission = ChatEvent::Permission { id: card.clone(), name: name.to_string(), args: args.clone(), reason: reason.clone(), reply: tx };
        if while_live(gate, stamp, || (gate.sink)(permission)).is_none() {
            return stopped();
        }
        // The wait ends with the run too: this thread serves every request, the next run's included.
        let asked = std::time::Instant::now();
        let mut ended = false;
        let answer = loop {
            match rx.recv_timeout(ALLOW_POLL) {
                Ok(allow) => break Some(allow),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !live(&gate.turn, stamp) => {
                    ended = true;
                    break None;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if asked.elapsed() < ALLOW_WAIT => {}
                Err(e) => {
                    log::debug!("no answer to the permission request: {e}");
                    break None;
                }
            }
        };
        if answer.is_none() {
            // Taken down even after the run's end: no later card has its id.
            (gate.sink)(ChatEvent::PermissionExpired { id: card });
        }
        match answer {
            None if ended => return stopped(),
            None => {
                while_live(gate, stamp, || end(false, name.to_string(), "Not answered in time"));
                return ToolResult::error(format!("Not run: the user did not answer in time ({reason})"));
            }
            Some(false) => {
                while_live(gate, stamp, || end(false, name.to_string(), "Denied by the user"));
                return ToolResult::error(format!("Not run: the user denied this action ({reason})"));
            }
            // Stop, the run's end or the read-only mode may have come while the Allow was waiting.
            Some(true) => match while_live(gate, stamp, || if gate.reading_only() { refused() } else { None }) {
                None => return stopped(),
                Some(Some(done)) => return done,
                Some(None) => {}
            },
        }
    }
    // The window gets to the call later: Stop, the run's end or the read-only mode may come first.
    let (turn, own, held) = (gate.clone(), stamp.clone(), (name.to_string(), args.clone()));
    let wanted = move || live(&turn.turn, &own) && !(turn.reading_only() && turn.context.read_only_refusal(&held.0, &held.1).is_some());
    let result = remote.call_while(name, args, Arc::new(wanted));
    // The run ended while the window had the call: its answer still goes to the program, but the
    // panel (maybe showing the next chat by now) and the next run's edit mark hear nothing of it.
    while_live(gate, stamp, || {
        if !result.is_error && context.mutating(name, args) {
            gate.edited.store(true, Ordering::Relaxed);
        }
        end(!result.is_error, context.tool_title(name, args), &result.joined_text());
        for shown in &result.shown {
            (gate.sink)(ChatEvent::Shown(shown.clone()));
        }
    });
    result
}

/// Run `f`, which reports to the panel, only while the call's run is the current one and was not
/// stopped, holding the turn's read guard throughout: the run's end waits for it, so nothing `f`
/// sends comes after the run's `Done`. `f` must not call [`live`]: a second read can wait behind
/// the end's write and never return.
fn while_live<T>(gate: &Gate, stamp: &Arc<Run>, f: impl FnOnce() -> T) -> Option<T> {
    let now = gate.turn.read().ok()?;
    if stamp.stopped() || !Arc::ptr_eq(&now, stamp) {
        return None;
    }
    let out = f();
    drop(now);
    Some(out)
}

/// Serve one keep-alive connection until it closes or sends something unreadable. Each request is
/// tied to the turn running when it arrived. The first one that shows the token gives the connection
/// a signed-in `seat`; the connection closes when no such request has started by `token_by`.
/// Requests and answers go through `stream` alone: child processes inherit a `try_clone` of it on
/// Windows (rust-lang/rust#70719) and would hold the connection open.
fn connection(stream: &TcpStream, token: &RwLock<String>, turn: &TurnFlag, jobs: &Sender<Job>, seat: &mut Seat, token_by: Instant) {
    let mut out = stream;
    let mut reader = BufReader::new(Deadlined { stream, deadline: None });
    loop {
        let start_by = (!seat.is_signed_in()).then_some(token_by);
        let request = match timed_request(&mut reader, start_by, REQUEST_TIME) {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(status) => {
                if let Err(e) = write_response(&mut out, &Response::status(status)) {
                    log::warn!("can't answer an unreadable request: {e}");
                }
                return;
            }
        };
        let close = request.header("connection").is_some_and(|v| v.eq_ignore_ascii_case("close"));
        let stamp = current(turn);
        // The token of now: one replaced since the connection opened no longer counts.
        let Ok(token) = token.read().map(|t| t.clone()) else { return };
        if refusal(&request, &token).is_none()
            && let Err(why) = seat.sign_in()
        {
            log::debug!("refused a connection to the MCP endpoint that showed the token: {why:?}");
            return;
        }
        let response = respond(&request, &token, &mut |msg| {
            let (tx, rx) = channel();
            if jobs.send((msg, stamp.clone(), tx)).is_err() {
                return None;
            }
            match rx.recv() {
                Ok(reply) => reply,
                Err(e) => {
                    log::warn!("the agent dropped a request: {e}");
                    None
                }
            }
        });
        if write_response(&mut out, &response).is_err() || close {
            return;
        }
    }
}

/// One HTTP request as read off the socket.
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    fn status(status: u16) -> Self {
        Self { status, body: Vec::new() }
    }
}

/// The status that refuses a request from a browser or without `token`; `None` for one from the child.
fn refusal(req: &Request, token: &str) -> Option<u16> {
    if req.header("origin").is_some() {
        return Some(403);
    }
    let host = req.header("host").unwrap_or("");
    let host_name = host.rsplit_once(':').map_or(host, |(h, _)| h);
    if !matches!(host_name, "127.0.0.1" | "localhost" | "[::1]") {
        return Some(403);
    }
    let authorized = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|t| same(t.trim(), token));
    (!authorized).then_some(401)
}

/// Answer one request: the checks, then the JSON-RPC message (or batch, whole, so its limits hold)
/// through `forward`.
pub fn respond(req: &Request, token: &str, forward: &mut dyn FnMut(Value) -> Option<Value>) -> Response {
    if let Some(status) = refusal(req, token) {
        return Response::status(status);
    }
    if req.path.split('?').next() != Some("/mcp") {
        return Response::status(404);
    }
    match req.method.as_str() {
        "POST" => {}
        // No server-initiated stream and no sessions to end.
        _ => return Response::status(405),
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&req.body) else {
        let body = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}});
        return Response { status: 400, body: body.to_string().into_bytes() };
    };
    match forward(msg) {
        Some(a) => Response { status: 200, body: a.to_string().into_bytes() },
        // A notification or a client's response: accepted, nothing to say.
        None => Response::status(202),
    }
}

/// Compare without stopping at the first different byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Read one request; `Ok(None)` when the peer closed the connection between requests, `Err` with
/// the status to answer for a request this server will not read.
fn read_request(reader: &mut impl BufRead) -> Result<Option<Request>, u16> {
    let line = match read_line_limited(reader, MAX_HEADERS) {
        Ok(Some(l)) => l,
        Ok(None) => return Ok(None),
        Err(LineError::TooLong) => return Err(431),
        Err(LineError::Io) => return Ok(None),
    };
    let mut parts = line.split_whitespace();
    let (Some(method), Some(path)) = (parts.next(), parts.next()) else { return Err(400) };
    let (method, path) = (method.to_string(), path.to_string());
    let mut headers = Vec::new();
    let mut size = line.len();
    loop {
        let h = match read_line_limited(reader, MAX_HEADERS.saturating_sub(size)) {
            Ok(Some(h)) => h,
            Ok(None) | Err(LineError::Io) => return Err(400),
            Err(LineError::TooLong) => return Err(431),
        };
        size += h.len();
        if size > MAX_HEADERS {
            return Err(431);
        }
        let h = h.trim_end_matches(['\r', '\n']);
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let req = Request { method, path, headers, body: Vec::new() };
    if req.header("transfer-encoding").is_some() {
        return Err(411);
    }
    let length = match req.header("content-length") {
        Some(v) => v.parse::<usize>().map_err(|_| 400u16)?,
        None => 0,
    };
    if length > MAX_BODY {
        return Err(413);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(|_| 400u16)?;
    Ok(Some(Request { body, ..req }))
}

/// A connection whose reads end at `deadline`, or wait [`IDLE_WAIT`] each without one.
struct Deadlined<'a> {
    stream: &'a TcpStream,
    deadline: Option<std::time::Instant>,
}

impl std::io::Read for Deadlined<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let wait = match self.deadline {
            Some(d) => d.saturating_duration_since(std::time::Instant::now()),
            None => IDLE_WAIT,
        };
        if wait.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(wait))?;
        self.stream.read(buf)
    }
}

/// The next request: waiting for its first byte until `start_by`, or without one as long as the
/// program thinks, then at most `time` for the rest of it.
fn timed_request(reader: &mut BufReader<Deadlined<'_>>, start_by: Option<Instant>, time: Duration) -> Result<Option<Request>, u16> {
    // The bytes of a request may already be buffered, and those are read without the deadline.
    if start_by.is_some_and(|by| Instant::now() >= by) {
        return Ok(None);
    }
    reader.get_mut().deadline = start_by;
    match reader.fill_buf() {
        Ok([]) | Err(_) => return Ok(None),
        Ok(_) => {}
    }
    reader.get_mut().deadline = Some(std::time::Instant::now() + time);
    read_request(reader)
}

enum LineError {
    TooLong,
    Io,
}

/// One line of at most `limit` bytes, read without keeping more than that; `None` at the end.
fn read_line_limited(reader: &mut impl BufRead, limit: usize) -> Result<Option<String>, LineError> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    let read = reader.by_ref().take(limit as u64 + 1).read_until(b'\n', &mut bytes).map_err(|_| LineError::Io)?;
    if read == 0 {
        return Ok(None);
    }
    if bytes.len() > limit {
        return Err(LineError::TooLong);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn write_response(out: &mut impl Write, r: &Response) -> std::io::Result<()> {
    let reason = match r.status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\nContent-Length: {}\r\n", r.status, r.body.len());
    if !r.body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    if r.status == 405 {
        head.push_str("Allow: POST\r\n");
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    out.write_all(&r.body)?;
    out.flush()
}

/// 128 random bits as hex, from the operating system's secure random number generator.
fn new_token() -> Result<String, String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("no secure random numbers: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn request(headers: &[(&str, &str)], body: &str) -> Request {
        Request {
            method: "POST".into(),
            path: "/mcp".into(),
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn echo(msg: Value) -> Option<Value> {
        msg.get("id").map(|id| json!({"jsonrpc": "2.0", "id": id, "result": {}}))
    }

    #[test]
    fn only_the_child_with_the_token_reaches_the_tools() {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let ok = respond(&request(&[("Host", "127.0.0.1:5"), ("Authorization", "Bearer secret")], body), "secret", &mut echo);
        assert_eq!(ok.status, 200);
        let none = respond(&request(&[("Host", "127.0.0.1:5")], body), "secret", &mut echo);
        assert_eq!(none.status, 401);
        let wrong = respond(&request(&[("Host", "127.0.0.1:5"), ("Authorization", "Bearer secreT")], body), "secret", &mut echo);
        assert_eq!(wrong.status, 401);
        let browser = respond(
            &request(&[("Host", "127.0.0.1:5"), ("Origin", "https://x.test"), ("Authorization", "Bearer secret")], body),
            "secret",
            &mut echo,
        );
        assert_eq!(browser.status, 403, "a page in a browser is refused even with the token");
        let rebound = respond(&request(&[("Host", "evil.test:5"), ("Authorization", "Bearer secret")], body), "secret", &mut echo);
        assert_eq!(rebound.status, 403, "a rebound host name is refused");
    }

    #[test]
    fn a_notification_is_accepted_without_a_body() {
        let r = respond(
            &request(&[("Host", "localhost:1"), ("Authorization", "Bearer t")], r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            "t",
            &mut echo,
        );
        assert_eq!(r.status, 202);
        assert!(r.body.is_empty());
    }

    #[test]
    fn a_request_is_read_with_its_body_and_the_next_one_waits() {
        let raw = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}POST";
        let mut reader = BufReader::new(raw.as_bytes());
        let r = read_request(&mut reader).ok().flatten().expect("a request");
        assert_eq!(r.body, b"{}");
        assert!(read_request(&mut reader).is_err(), "a cut-off request is refused, not waited on forever");
    }

    #[test]
    fn an_endless_header_is_refused_before_it_is_all_read() {
        let raw = format!("POST /mcp HTTP/1.1\r\nX-Long: {}", "a".repeat(MAX_HEADERS * 2));
        let mut reader = BufReader::new(raw.as_bytes());
        assert_eq!(read_request(&mut reader).err(), Some(431));
    }

    fn gate(live: bool, turn: bool) -> Gate {
        Gate {
            context: Arc::new(Sample),
            permission: Arc::new(AtomicU8::new(1)),
            sink: Arc::new(|_| {}),
            turn: Arc::new(std::sync::RwLock::new(Run::of(&Arc::new(AtomicBool::new(false))))),
            edited: Arc::new(AtomicBool::new(false)),
            skills: Arc::new(std::sync::RwLock::new(Vec::new())),
            read_only: Arc::new(AtomicBool::new(live)),
            turn_read_only: Arc::new(AtomicBool::new(turn)),
        }
    }

    /// An app with two tools, one of which only reads, and an Allow before writing a file.
    struct Sample;

    impl AgentContext for Sample {
        fn app_id(&self) -> &str {
            "sample"
        }
        fn app_name(&self) -> &str {
            "Sample"
        }
        fn instructions(&self) -> String {
            "rules".into()
        }
        fn approval(&self, tool: &str, _args: &Value) -> Option<String> {
            (tool == "save_file").then(|| "writes a file".to_string())
        }
        fn read_only(&self) -> Option<crate::ReadOnly> {
            Some(crate::ReadOnly::new(["inspect"], "Only read.", "Edit again.").with_extra(vec![json!({"name": "peek"})]))
        }
    }

    /// The window: answers the tool list and every call from another thread, as the UI thread does.
    fn window() -> (Remote, std::thread::JoinHandle<()>) {
        struct Tools;
        impl crate::AgentTools for Tools {
            fn tools(&mut self) -> Vec<Value> {
                vec![json!({"name": "inspect"}), json!({"name": "create"}), json!({"name": "save_file"})]
            }
            fn call(&mut self, name: &str, _args: &Value, _roots: &craft_mcp::roots::Roots) -> ToolResult {
                ToolResult::text(format!("ran {name}"))
            }
        }
        let (bridge, remote) = crate::bridge::pair(Arc::new(|| {}));
        let handle = std::thread::spawn(move || {
            let roots = craft_mcp::roots::Roots::default();
            let started = std::time::Instant::now();
            while started.elapsed() < Duration::from_secs(5) {
                bridge.serve(&mut Tools, &roots);
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        (remote, handle)
    }

    fn names(answer: Option<Value>) -> Vec<String> {
        answer
            .and_then(|a| a.pointer("/result/tools").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn a_command_line_turn_reads_only_when_it_started_in_the_mode_or_the_window_is_in_it() {
        let (remote, _window) = window();
        let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let create = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "create", "arguments": {}}});
        // Started in the mode and the window left it since; or entered it during the turn.
        for (live, turn) in [(false, true), (true, false)] {
            let g = gate(live, turn);
            let mut server = Server::new(&remote, &g);
            let tools = names(server.handle(&list, &current(&g.turn)));
            assert!(tools.iter().any(|t| t == "inspect") && !tools.iter().any(|t| t == "create"), "{live} {turn}: {tools:?}");
            assert!(tools.iter().any(|t| t == "peek"), "the mode's own tool is offered: {tools:?}");
            let answer = server.handle(&create, &current(&g.turn)).unwrap_or_default();
            assert_eq!(answer.pointer("/result/isError"), Some(&json!(true)), "{answer}");
            assert!(answer.to_string().contains("only reads"), "{answer}");
            let peek = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "peek", "arguments": {}}});
            let answer = server.handle(&peek, &current(&g.turn)).unwrap_or_default();
            assert!(answer.to_string().contains("ran peek"), "{answer}");
        }
        let g = gate(false, false);
        let tools = names(Server::new(&remote, &g).handle(&list, &current(&g.turn)));
        assert!(
            tools.iter().any(|t| t == "create") && tools.iter().any(|t| t == crate::skills::TOOL_NAME),
            "outside it every tool is listed: {tools:?}"
        );
        assert!(!tools.iter().any(|t| t == "peek"), "the mode's own tool only in the mode: {tools:?}");
    }

    #[test]
    fn a_call_that_needs_an_allow_waits_for_it_and_a_denied_one_runs_nothing() {
        let (remote, _window) = window();
        let asked: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let seen = asked.clone();
        let mut g = gate(false, false);
        g.permission.store(0, Ordering::Relaxed);
        g.sink = Arc::new(move |event| {
            if let ChatEvent::Permission { reason, reply, .. } = event {
                seen.lock().map(|mut s| s.push(reason)).ok();
                let _ = reply.send(false);
            }
        });
        let save = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "save_file", "arguments": {}}});
        let answer = Server::new(&remote, &g).handle(&save, &current(&g.turn)).unwrap_or_default();
        assert!(answer.to_string().contains("denied"), "{answer}");
        assert_eq!(asked.lock().map(|a| a.clone()).unwrap_or_default(), vec!["writes a file".to_string()]);
        g.permission.store(1, Ordering::Relaxed);
        let answer = Server::new(&remote, &g).handle(&save, &current(&g.turn)).unwrap_or_default();
        assert!(answer.to_string().contains("ran save_file"), "Auto runs it: {answer}");
    }

    #[test]
    fn the_handshake_names_the_app_and_a_stopped_turn_runs_nothing() {
        let (remote, _window) = window();
        let g = gate(false, false);
        let mut server = Server::new(&remote, &g);
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}});
        let stamp = current(&g.turn);
        let answer = server.handle(&init, &stamp).unwrap_or_default();
        assert_eq!(answer.pointer("/result/serverInfo/name").and_then(Value::as_str), Some("sample"));
        assert!(server.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), &stamp).is_none());
        stamp.stop.store(true, Ordering::Relaxed);
        let create = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "create", "arguments": {}}});
        let answer = server.handle(&create, &stamp).unwrap_or_default();
        assert!(answer.to_string().contains("stopped"), "{answer}");
    }

    #[test]
    fn a_request_from_an_earlier_turn_runs_nothing_in_the_next() {
        let (remote, _window) = window();
        let g = gate(false, false);
        let mut server = Server::new(&remote, &g);
        // Queued in the first turn, which has ended (not stopped); the next turn has started since.
        let old = current(&g.turn);
        if let Ok(mut t) = g.turn.write() {
            *t = Run::of(&Arc::new(AtomicBool::new(false)));
        }
        let create = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "create", "arguments": {}}});
        let answer = server.handle(&create, &old).unwrap_or_default();
        assert!(!answer.to_string().contains("ran create"), "{answer}");
        let answer = server.handle(&create, &current(&g.turn)).unwrap_or_default();
        assert!(answer.to_string().contains("ran create"), "the new turn's own call runs: {answer}");
        // Nor does it read the tools of the next one (the window may show another document).
        let list = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"});
        assert!(names(server.handle(&list, &old)).is_empty(), "an earlier run got the tools of now");
        assert!(!names(server.handle(&list, &current(&g.turn))).is_empty());
    }

    #[test]
    fn the_skill_tool_runs_in_the_read_only_mode_of_an_app_without_a_read_only_set() {
        struct Plain;
        impl AgentContext for Plain {
            fn app_id(&self) -> &str {
                "plain"
            }
            fn app_name(&self) -> &str {
                "Plain"
            }
            fn instructions(&self) -> String {
                "rules".into()
            }
            fn approval(&self, _tool: &str, _args: &Value) -> Option<String> {
                None
            }
        }
        let (remote, _window) = window();
        let mut g = gate(true, false);
        g.context = Arc::new(Plain);
        let mut server = Server::new(&remote, &g);
        let stamp = current(&g.turn);
        let tools = names(server.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}), &stamp));
        assert_eq!(tools, [crate::skills::TOOL_NAME], "only the skill tool is listed");
        let load =
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": crate::skills::TOOL_NAME, "arguments": {"name": "none"}}});
        let answer = server.handle(&load, &stamp).unwrap_or_default();
        assert!(answer.to_string().contains("No skill named"), "the skill tool answered, not the read-only refusal: {answer}");
        let create = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "create", "arguments": {}}});
        assert!(server.handle(&create, &stamp).unwrap_or_default().to_string().contains("only reads"));
    }

    #[test]
    fn the_read_only_mode_entered_while_an_allow_waited_still_refuses_the_call() {
        let (remote, _window) = window();
        let mut g = gate(false, false);
        g.permission.store(0, Ordering::Relaxed);
        let live = g.read_only.clone();
        g.sink = Arc::new(move |event| {
            if let ChatEvent::Permission { reply, .. } = event {
                live.store(true, Ordering::Relaxed);
                let _ = reply.send(true);
            }
        });
        let save = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "save_file", "arguments": {}}});
        let answer = Server::new(&remote, &g).handle(&save, &current(&g.turn)).unwrap_or_default();
        assert!(!answer.to_string().contains("ran save_file"), "{answer}");
        assert!(answer.to_string().contains("only reads"), "{answer}");
    }

    #[test]
    fn the_read_only_mode_entered_while_a_call_waits_for_the_window_refuses_it() {
        struct Tools;
        impl crate::AgentTools for Tools {
            fn tools(&mut self) -> Vec<Value> {
                vec![json!({"name": "create"})]
            }
            fn call(&mut self, name: &str, _args: &Value, _roots: &craft_mcp::roots::Roots) -> ToolResult {
                ToolResult::text(format!("ran {name}"))
            }
        }
        let g = gate(false, false);
        let (bridge, remote) = crate::bridge::pair(Arc::new(|| {}));
        let live = g.read_only.clone();
        // The window is busy for a moment and enters the read-only mode before it gets to the call.
        let window = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            live.store(true, Ordering::Relaxed);
            let roots = craft_mcp::roots::Roots::default();
            let started = std::time::Instant::now();
            while started.elapsed() < Duration::from_secs(5) && bridge.serve(&mut Tools, &roots) == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let create = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "create", "arguments": {}}});
        let answer = Server::new(&remote, &g).handle(&create, &current(&g.turn)).unwrap_or_default();
        let _ = window.join();
        assert!(!answer.to_string().contains("ran create"), "{answer}");
    }

    /// Retire the turn running now after `after`, as its end does.
    fn retire_later(g: &Gate, after: Duration) -> std::thread::JoinHandle<()> {
        let turn = g.turn.clone();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            if let Ok(mut t) = turn.write() {
                *t = Run::ended();
            }
        })
    }

    #[test]
    fn a_wait_for_an_allow_ends_with_its_turn() {
        let (remote, _window) = window();
        let mut g = gate(false, false);
        g.permission.store(0, Ordering::Relaxed);
        let expired = Arc::new(AtomicBool::new(false));
        let seen = expired.clone();
        let unanswered = Arc::new(std::sync::Mutex::new(Vec::new()));
        let keep = unanswered.clone();
        g.sink = Arc::new(move |event| match event {
            // Nobody answers: the card waits (the reply is kept, not dropped).
            ChatEvent::Permission { reply, .. } => keep.lock().map(|mut k| k.push(reply)).unwrap_or_default(),
            ChatEvent::PermissionExpired { .. } => seen.store(true, Ordering::Relaxed),
            _ => {}
        });
        let ended = retire_later(&g, Duration::from_millis(200));
        let save = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "save_file", "arguments": {}}});
        let answer = Server::new(&remote, &g).handle(&save, &current(&g.turn)).unwrap_or_default();
        let _ = ended.join();
        // "stopped", not "did not answer in time": the turn's end, not the time limit, ended the wait.
        assert!(answer.to_string().contains("stopped"), "{answer}");
        assert!(expired.load(Ordering::Relaxed), "the card is taken down");
    }

    #[test]
    fn a_denial_that_comes_after_its_turn_ended_shows_no_card() {
        let (remote, _window) = window();
        let mut g = gate(false, false);
        g.permission.store(0, Ordering::Relaxed);
        let ends = Arc::new(AtomicUsize::new(0));
        let seen = ends.clone();
        let turn = g.turn.clone();
        let deny = Arc::new(std::sync::Mutex::new(None));
        let later = deny.clone();
        // New chat: the turn ends first, then the left card is denied (as the panel does).
        g.sink = Arc::new(move |event| match event {
            ChatEvent::Permission { reply, .. } => {
                let turn = turn.clone();
                let handle = std::thread::spawn(move || {
                    if let Ok(mut t) = turn.write() {
                        *t = Run::ended();
                    }
                    let _ = reply.send(false);
                });
                if let Ok(mut d) = later.lock() {
                    *d = Some(handle);
                }
            }
            ChatEvent::ToolEnd { .. } => {
                seen.fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        });
        let save = json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "save_file", "arguments": {}}});
        let answer = Server::new(&remote, &g).handle(&save, &current(&g.turn)).unwrap_or_default();
        if let Some(handle) = deny.lock().ok().and_then(|mut d| d.take()) {
            let _ = handle.join();
        }
        assert!(!answer.to_string().contains("ran"), "{answer}");
        assert_eq!(ends.load(Ordering::Relaxed), 0, "the next chat got the left call's card");
    }

    #[test]
    fn a_call_answered_after_its_turn_ended_tells_the_panel_nothing() {
        struct Tools;
        impl crate::AgentTools for Tools {
            fn tools(&mut self) -> Vec<Value> {
                vec![json!({"name": "create"})]
            }
            fn call(&mut self, name: &str, _args: &Value, _roots: &craft_mcp::roots::Roots) -> ToolResult {
                ToolResult::text(format!("ran {name}"))
            }
        }
        let mut g = gate(false, false);
        let ends = Arc::new(AtomicUsize::new(0));
        let seen = ends.clone();
        g.sink = Arc::new(move |event| {
            if matches!(event, ChatEvent::ToolEnd { .. } | ChatEvent::Shown(_)) {
                seen.fetch_add(1, Ordering::Relaxed);
            }
        });
        let (bridge, remote) = crate::bridge::pair(Arc::new(|| {}));
        // The window gets to the call only after the turn ended.
        let window = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            let roots = craft_mcp::roots::Roots::default();
            let started = std::time::Instant::now();
            while started.elapsed() < Duration::from_secs(5) && bridge.serve(&mut Tools, &roots) == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let ended = retire_later(&g, Duration::from_millis(100));
        let create = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "create", "arguments": {}}});
        let answer = Server::new(&remote, &g).handle(&create, &current(&g.turn)).unwrap_or_default();
        let _ = (window.join(), ended.join());
        assert!(answer.pointer("/result").is_some(), "the program still gets its answer: {answer}");
        assert_eq!(ends.load(Ordering::Relaxed), 0, "the late answer reached the panel");
        assert!(!g.edited.load(Ordering::Relaxed));
    }

    #[test]
    fn a_request_trickled_in_is_cut_off_at_its_deadline() {
        use std::io::Write as _;
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let mut peer = TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
        let (stream, _) = listener.accept().expect("accept");
        // One header byte at a time for a few seconds, then the end of the request: whole, it
        // would be read, but its deadline comes long before.
        let trickle = std::thread::spawn(move || {
            let _ = peer.write_all(
                b"POST /mcp HTTP/1.1
X: ",
            );
            for _ in 0..100 {
                std::thread::sleep(Duration::from_millis(30));
                if peer.write_all(b"a").is_err() {
                    return;
                }
            }
            let _ = peer.write_all(
                b"
Content-Length: 0

",
            );
        });
        let mut reader = BufReader::new(Deadlined { stream: &stream, deadline: None });
        let read = timed_request(&mut reader, None, Duration::from_millis(200));
        drop(stream);
        let _ = trickle.join();
        assert!(read.is_err(), "the trickled request was read whole");
    }

    #[test]
    fn the_program_is_served_while_silent_connections_fill_every_waiting_place() {
        use std::io::Read;
        let (remote, _window) = window();
        let endpoint = start_waiting(remote, gate(false, false), Duration::from_secs(3600)).expect("endpoint");
        let connect = || {
            let s = TcpStream::connect(("127.0.0.1", endpoint.port)).expect("connect");
            // Only stops a hung test.
            s.set_read_timeout(Some(Duration::from_secs(20))).expect("timeout");
            s
        };
        let post = |s: &mut TcpStream, token: &str| {
            let head = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\n\r\n[]");
            s.write_all(head.as_bytes()).expect("send");
            let mut reader = BufReader::new(s);
            let mut line = String::new();
            reader.read_line(&mut line).expect("a status");
            // The rest of the answer, so the next one starts at its status.
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).expect("a header");
                if let Some(value) = header.strip_prefix("Content-Length: ") {
                    length = value.trim().parse().expect("a length");
                }
                if header.trim().is_empty() {
                    break;
                }
            }
            reader.read_exact(&mut vec![0; length]).expect("the body");
            line.split_whitespace().nth(1).unwrap_or_default().to_string()
        };
        // Every second connection sends a wrong token first, which leaves it among those that wait.
        let mut wrong = false;
        let waiting = || {
            let mut s = connect();
            wrong = !wrong;
            if wrong {
                assert_eq!(post(&mut s, "wrong"), "401");
            }
            s
        };
        let served = |s: &mut TcpStream| assert_eq!(post(s, &endpoint.token()), "200");
        let program = || {
            let mut s = connect();
            served(&mut s);
            s
        };
        craft_testkit::waiting::fill_waiting_places(MAX_WAITING, waiting, program, served);
    }

    #[test]
    fn a_waiting_connection_that_shows_the_token_after_the_last_seat_is_taken_is_closed() {
        use std::io::Read;

        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let peer = TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
        let hang = Duration::from_secs(20);
        peer.set_read_timeout(Some(hang)).expect("timeout");
        let stream = Arc::new(listener.accept().expect("accept").0);
        let connections = Connections::new(1, 2);
        let mut seat = connections.admit_tcp(&stream).expect("a waiting seat");
        let (jobs, inbox) = channel();
        let server = std::thread::spawn(move || {
            let token_by = Instant::now() + Duration::from_secs(3600);
            connection(&stream, &RwLock::new("secret".to_string()), &gate(false, false).turn, &jobs, &mut seat, token_by);
        });

        let mut peer = BufReader::new(peer);
        peer.get_mut().write_all(b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").expect("send without token");
        let mut line = String::new();
        peer.read_line(&mut line).expect("status");
        assert!(line.starts_with("HTTP/1.1 401 "), "{line}");
        while line != "\r\n" {
            line.clear();
            assert_ne!(peer.read_line(&mut line).expect("header"), 0);
        }

        let mut signed_in = connections.admit(|| {}).expect("another waiting seat");
        signed_in.sign_in().expect("the last signed-in seat");
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        write!(
            peer.get_mut(),
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer secret\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .expect("send with token");
        assert!(
            matches!(inbox.recv_timeout(hang), Err(std::sync::mpsc::RecvTimeoutError::Disconnected)),
            "the request reached the jobs channel or the connection stayed open"
        );
        assert_eq!(peer.read(&mut [0; 1]).expect("end of stream"), 0, "the server sent an answer");
        server.join().expect("server finished");
    }

    #[test]
    fn a_request_buffered_with_the_one_before_starts_no_later_than_its_deadline() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let mut peer = TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
        let (stream, _) = listener.accept().expect("accept");
        peer.write_all(b"GET /1 HTTP/1.1\r\n\r\nGET /2 HTTP/1.1\r\n\r\nGET /3 HTTP/1.1\r\n\r\n").expect("send");
        let mut reader = BufReader::new(Deadlined { stream: &stream, deadline: None });
        let far_off = Duration::from_secs(60);
        let first = timed_request(&mut reader, None, far_off).ok().flatten();
        assert_eq!(first.map(|r| r.path), Some("/1".to_string()));
        let second = timed_request(&mut reader, Some(Instant::now() + far_off), far_off).ok().flatten();
        assert_eq!(second.map(|r| r.path), Some("/2".to_string()));
        let late = timed_request(&mut reader, Some(Instant::now()), far_off);
        assert!(matches!(late, Ok(None)), "a request that starts after the deadline is not read");
    }

    #[test]
    fn a_connection_that_showed_the_token_outlives_the_wait_for_it() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let mut peer = TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
        let stream = Arc::new(listener.accept().expect("accept").0);
        let request = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer secret\r\nContent-Length: 2\r\n\r\n{}";
        peer.write_all(request.as_bytes()).expect("send");
        let (jobs, inbox) = channel::<Job>();
        let token_by = Instant::now() + Duration::from_secs(1);
        std::thread::spawn(move || {
            let mut seat = Connections::new(1, 1).admit_tcp(&stream).expect("a place");
            connection(&stream, &RwLock::new("secret".to_string()), &gate(false, false).turn, &jobs, &mut seat, token_by);
        });
        // Only stops a hung test.
        let hang = Duration::from_secs(20);
        let (_, _, reply) = inbox.recv_timeout(hang).expect("the first request");
        // Answered once the wait for the token is over, so the next request starts after it.
        while let Some(left) = token_by.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
            std::thread::park_timeout(left);
        }
        reply.send(None).expect("the connection waits for the answer");
        peer.write_all(request.as_bytes()).expect("send");
        assert!(inbox.recv_timeout(hang).is_ok(), "the connection was closed at the deadline for the token");
    }

    #[test]
    fn a_connection_that_starts_no_request_in_time_is_closed() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let _silent = TcpStream::connect(listener.local_addr().expect("addr")).expect("connect");
        let stream = Arc::new(listener.accept().expect("accept").0);
        let (ended, end) = channel();
        std::thread::spawn(move || {
            let mut seat = Connections::new(1, 1).admit_tcp(&stream).expect("a place");
            let (jobs, _inbox) = channel();
            // Still ahead when the read starts, so the wait for the first byte runs into it.
            let token_by = Instant::now() + Duration::from_millis(200);
            connection(&stream, &RwLock::new("secret".to_string()), &gate(false, false).turn, &jobs, &mut seat, token_by);
            let _ = ended.send(());
        });
        assert!(end.recv_timeout(Duration::from_secs(20)).is_ok(), "the silent connection is still served");
    }

    /// A child process that starts while the endpoint serves a connection does not keep the
    /// connection open after the endpoint closed it (#5346).
    #[test]
    fn a_child_process_does_not_keep_a_closed_connection_open() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let (remote, _window) = window();
        let endpoint = start(remote, gate(false, false)).expect("endpoint");
        let peer = TcpStream::connect(("127.0.0.1", endpoint.port)).expect("connect");
        // Only stops a hung test.
        peer.set_read_timeout(Some(Duration::from_secs(20))).expect("timeout");
        let (mut out, mut answers) = (&peer, BufReader::new(&peer));
        out.write_all(b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").expect("send");
        let mut line = String::new();
        // Answered: the endpoint serves the connection when the child starts.
        while line != "\r\n" {
            line.clear();
            assert_ne!(answers.read_line(&mut line).expect("an answer"), 0);
        }
        // It runs until its input closes.
        let mut child = Command::new(if cfg!(windows) { "sort" } else { "cat" })
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("a child process");
        out.write_all(b"GET /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").expect("send");
        let ended = answers.read_to_end(&mut Vec::new());
        assert!(child.try_wait().expect("the child's state").is_none(), "the child process ended first");
        drop(child.stdin.take());
        child.wait().expect("the child exited");
        assert!(ended.is_ok(), "the closed connection stayed open while a child process ran: {ended:?}");
    }

    #[test]
    fn a_renewed_token_shuts_out_the_old_one() {
        use std::io::Read;
        let (remote, _window) = window();
        let endpoint = start(remote, gate(false, false)).expect("endpoint");
        let status = |token: &str| {
            let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
            let mut s = TcpStream::connect(("127.0.0.1", endpoint.port)).expect("connect");
            let head = format!(
                "POST /mcp HTTP/1.1
Host: 127.0.0.1
Authorization: Bearer {token}
Content-Type: application/json
Content-Length: {}
Connection: close

{body}",
                body.len()
            );
            s.write_all(head.as_bytes()).expect("send");
            let mut answer = String::new();
            let _ = s.read_to_string(&mut answer);
            answer.split_whitespace().nth(1).unwrap_or_default().to_string()
        };
        let old = endpoint.token();
        assert_eq!(status(&old), "200");
        let new = endpoint.renew().expect("renewed");
        assert_eq!(status(&old), "401", "the earlier run's token still reaches the tools");
        assert_eq!(status(&new), "200");
    }

    #[test]
    fn an_empty_batch_is_an_invalid_request() {
        let (remote, _window) = window();
        let g = gate(false, false);
        let answer = Server::new(&remote, &g).handle(&json!([]), &current(&g.turn)).unwrap_or_default();
        assert_eq!(answer.pointer("/error/code"), Some(&json!(-32600)), "{answer}");
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(new_token(), new_token());
        assert_eq!(new_token().map(|t| t.len()), Ok(32));
    }
}
