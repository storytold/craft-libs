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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use craft_jsonrpc::RpcError;
use serde_json::{Value, json};

use crate::bridge::Remote;
use crate::session::{ChatEvent, summarize};
use crate::tools::{AgentContext, ToolResult};

/// The largest request body accepted (tool arguments are small; an image goes the other way).
const MAX_BODY: usize = 16 * 1024 * 1024;
/// The largest header block accepted.
const MAX_HEADERS: usize = 64 * 1024;
/// How long a call waits for the person's Allow before it is refused.
const ALLOW_WAIT: Duration = Duration::from_secs(600);

/// Where a tool call reports to the panel, and how much it may do without asking.
#[derive(Clone)]
pub struct Gate {
    /// The app's rules: which calls ask, the card titles, the read-only set.
    pub context: Arc<dyn AgentContext>,
    /// 0: ask before what the app says needs an Allow, 1: auto (shared with the panel's toggle).
    pub permission: Arc<AtomicU8>,
    /// The panel's event stream.
    pub sink: Arc<dyn Fn(ChatEvent) + Send + Sync>,
    /// Set by Stop: calls still arriving are refused.
    pub cancel: Arc<AtomicBool>,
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

/// A running endpoint; dropping it stops the listener.
pub struct Endpoint {
    pub url: String,
    pub token: String,
    stop: Arc<AtomicBool>,
    port: u16,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the blocking accept so the thread sees the flag.
        let _ = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(200));
    }
}

/// One JSON-RPC message on its way to the server thread, and where its answer goes.
type Job = (Value, Sender<Option<Value>>);

/// Start serving the app's tools on a free loopback port.
pub fn start(remote: Remote, gate: Gate) -> std::io::Result<Endpoint> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let token = new_token().map_err(std::io::Error::other)?;
    let stop = Arc::new(AtomicBool::new(false));

    // One server thread keeps the MCP session state; the connections hand it messages in turn.
    let (jobs, inbox) = channel::<Job>();
    std::thread::Builder::new().name("craft-agent-mcp".into()).spawn(move || serve_jobs(&remote, &gate, &inbox))?;

    let accept_stop = stop.clone();
    let accept_token = token.clone();
    std::thread::Builder::new().name("craft-agent-mcp-accept".into()).spawn(move || {
        for stream in listener.incoming() {
            if accept_stop.load(Ordering::Relaxed) {
                break;
            }
            let stream = match stream {
                Ok(s) => s,
                Err(e) => {
                    log::debug!("a connection to the MCP endpoint failed: {e}");
                    continue;
                }
            };
            let jobs = jobs.clone();
            let token = accept_token.clone();
            if let Err(e) = std::thread::Builder::new().name("craft-agent-mcp-conn".into()).spawn(move || connection(stream, &token, &jobs)) {
                log::warn!("can't start a connection thread: {e}");
            }
        }
    })?;
    Ok(Endpoint { url: format!("http://127.0.0.1:{port}/mcp"), token, stop, port })
}

fn serve_jobs(remote: &Remote, gate: &Gate, inbox: &Receiver<Job>) {
    let mut server = Server::new(remote, gate);
    while let Ok((msg, reply)) = inbox.recv() {
        let _ = reply.send(server.handle(&msg));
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

    /// The answer to one JSON-RPC message or batch; `None` for notifications alone.
    pub(crate) fn handle(&mut self, msg: &Value) -> Option<Value> {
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
                    "tools/list" => Ok(craft_mcp::tool_list(Value::Array(list(remote, gate)?))),
                    "tools/call" => {
                        let params = request.params.cloned().unwrap_or_else(|| json!({}));
                        let (name, args) = craft_mcp::tool_call(&params)?;
                        let id = request.id.map_or_else(String::new, Value::to_string);
                        Ok(call(remote, gate, &id, name, &args).to_value())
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
/// app reads only.
fn list(remote: &Remote, gate: &Gate) -> Result<Vec<Value>, RpcError> {
    let mut tools = remote.tools().map_err(|e| RpcError::new(-32603, e))?;
    tools.push(crate::skills::tool_definition());
    if gate.reading_only() {
        tools = match gate.context.read_only() {
            Some(set) => set.filter(&tools),
            None => vec![crate::skills::tool_definition()],
        };
    }
    Ok(tools)
}

/// Run one call through the Stop check, the read-only refusal and the Ask/Auto gate, reporting its
/// card to the panel.
pub(crate) fn call(remote: &Remote, gate: &Gate, call_id: &str, name: &str, args: &Value) -> ToolResult {
    let context = &gate.context;
    let end = |ok: bool, title: String, text: &str| {
        (gate.sink)(ChatEvent::ToolEnd { id: call_id.to_string(), name: name.to_string(), ok, title, text: summarize(text) });
    };
    (gate.sink)(ChatEvent::ToolStart { id: call_id.to_string(), name: name.to_string(), args: args.clone() });
    // A call that arrives after Stop runs nothing.
    if gate.cancel.load(Ordering::Relaxed) {
        end(false, name.to_string(), "Stopped by the user");
        return ToolResult::error("Not run: the user stopped the agent");
    }
    if gate.reading_only()
        && let Some(reason) = context.read_only_refusal(name, args)
    {
        end(false, context.tool_title(name, args), &reason);
        return ToolResult::error(format!("Not run: {reason}"));
    }
    if name == crate::skills::TOOL_NAME {
        let (text, ok) = crate::skills::call(&gate.skills, args);
        end(ok, context.tool_title(name, args), &text);
        return if ok { ToolResult::text(text) } else { ToolResult::error(text) };
    }
    if let Some(reason) = context.approval(name, args)
        && gate.permission.load(Ordering::Relaxed) == 0
    {
        let (tx, rx) = channel();
        (gate.sink)(ChatEvent::Permission { id: call_id.to_string(), name: name.to_string(), args: args.clone(), reason: reason.clone(), reply: tx });
        let allowed = rx.recv_timeout(ALLOW_WAIT).unwrap_or_else(|e| {
            log::warn!("no answer to the permission request: {e}");
            false
        });
        if !allowed {
            end(false, name.to_string(), "Denied by the user");
            return ToolResult::error(format!("Not run: the user denied this action ({reason})"));
        }
        // Stop may have come while the Allow was waiting.
        if gate.cancel.load(Ordering::Relaxed) {
            end(false, name.to_string(), "Stopped by the user");
            return ToolResult::error("Not run: the user stopped the agent");
        }
    }
    let result = remote.call(name, args);
    if !result.is_error && context.mutating(name, args) {
        gate.edited.store(true, Ordering::Relaxed);
    }
    end(!result.is_error, context.tool_title(name, args), &result.joined_text());
    for shown in &result.shown {
        (gate.sink)(ChatEvent::Shown(shown.clone()));
    }
    result
}

/// Serve one keep-alive connection until it closes or sends something unreadable.
fn connection(stream: TcpStream, token: &str, jobs: &Sender<Job>) {
    if let Err(e) = stream.set_read_timeout(Some(Duration::from_secs(900))) {
        log::warn!("can't set the read timeout: {e}");
    }
    let mut out = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            log::warn!("can't clone the connection: {e}");
            return;
        }
    };
    let mut reader = BufReader::new(stream);
    loop {
        let request = match read_request(&mut reader) {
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
        let response = respond(&request, token, &mut |msg| {
            let (tx, rx) = channel();
            if jobs.send((msg, tx)).is_err() {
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

/// Answer one request: the checks, then the JSON-RPC message (or batch) through `forward`.
pub fn respond(req: &Request, token: &str, forward: &mut dyn FnMut(Value) -> Option<Value>) -> Response {
    if req.header("origin").is_some() {
        return Response::status(403);
    }
    let host = req.header("host").unwrap_or("");
    let host_name = host.rsplit_once(':').map_or(host, |(h, _)| h);
    if !matches!(host_name, "127.0.0.1" | "localhost" | "[::1]") {
        return Response::status(403);
    }
    let authorized = req.header("authorization").and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|t| same(t.trim(), token));
    if !authorized {
        return Response::status(401);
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
    let answer = match msg {
        Value::Array(batch) => {
            let answers: Vec<Value> = batch.into_iter().filter_map(&mut *forward).collect();
            if answers.is_empty() { None } else { Some(Value::Array(answers)) }
        }
        one => forward(one),
    };
    match answer {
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
            cancel: Arc::new(AtomicBool::new(false)),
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
            Some(crate::ReadOnly::new(["inspect"], "Only read.", "Edit again."))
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
            let tools = names(server.handle(&list));
            assert!(tools.iter().any(|t| t == "inspect") && !tools.iter().any(|t| t == "create"), "{live} {turn}: {tools:?}");
            let answer = server.handle(&create).unwrap_or_default();
            assert_eq!(answer.pointer("/result/isError"), Some(&json!(true)), "{answer}");
            assert!(answer.to_string().contains("only reads"), "{answer}");
        }
        let g = gate(false, false);
        let tools = names(Server::new(&remote, &g).handle(&list));
        assert!(
            tools.iter().any(|t| t == "create") && tools.iter().any(|t| t == crate::skills::TOOL_NAME),
            "outside it every tool is listed: {tools:?}"
        );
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
        let answer = Server::new(&remote, &g).handle(&save).unwrap_or_default();
        assert!(answer.to_string().contains("denied"), "{answer}");
        assert_eq!(asked.lock().map(|a| a.clone()).unwrap_or_default(), vec!["writes a file".to_string()]);
        g.permission.store(1, Ordering::Relaxed);
        let answer = Server::new(&remote, &g).handle(&save).unwrap_or_default();
        assert!(answer.to_string().contains("ran save_file"), "Auto runs it: {answer}");
    }

    #[test]
    fn the_handshake_names_the_app_and_a_stopped_turn_runs_nothing() {
        let (remote, _window) = window();
        let g = gate(false, false);
        let mut server = Server::new(&remote, &g);
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}});
        let answer = server.handle(&init).unwrap_or_default();
        assert_eq!(answer.pointer("/result/serverInfo/name").and_then(Value::as_str), Some("sample"));
        assert!(server.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        g.cancel.store(true, Ordering::Relaxed);
        let create = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "create", "arguments": {}}});
        let answer = server.handle(&create).unwrap_or_default();
        assert!(answer.to_string().contains("stopped"), "{answer}");
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(new_token(), new_token());
        assert_eq!(new_token().map(|t| t.len()), Ok(32));
    }
}
