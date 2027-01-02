//! Running an Agent Client Protocol (ACP) agent such as Google Antigravity (`agy acp`).
//!
//! Unlike the one-shot CLI runners in [`crate::cli`], an ACP server speaks JSON-RPC 2.0 over
//! `stdin`/`stdout`: `initialize`, `session/new` (or `session/resume`) with the app's loopback
//! Streamable HTTP MCP server and per-turn bearer token, optional `session/set_config_option` for
//! model and thinking level, and `session/prompt` with inline text and image blocks.
//!
//! Tool isolation is enforced through ACP's `session/request_permission` callback: calls to the
//! app's own MCP server are approved at the ACP layer (so the app's [`crate::mcp_http`] gate can
//! apply its Ask/Auto and read-only rules), while every other tool request is rejected.

use std::io::{BufReader, Write};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Usage;
use crate::cli::{
    MAX_LINE, MAX_STDERR, Outcome, QUEUED_LINES, Turn, failure, hand_over, note_error, read_capped, read_lines, server_name, split_antigravity_model,
    start_thread, stop, stop_and_wait, waiting_for,
};

/// Maximum wait for ACP setup calls (`initialize`, `session/new`, `session/resume`, config updates).
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Maximum wait for a full outgoing stdin queue to drain before treating the agent as stalled.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Grace period for `agy acp` to exit after closing its `stdin`.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// Build the ACP `mcpServers` array containing the app's loopback HTTP MCP server and bearer token.
pub(crate) fn mcp_servers(turn: &Turn<'_>) -> Value {
    json!([{
        "type": "http",
        "name": server_name(turn.app),
        "url": turn.mcp_url,
        "headers": [{
            "name": "Authorization",
            "value": format!("Bearer {}", turn.mcp_token),
        }],
    }])
}

/// Build the ACP `session/prompt` content blocks (text + inline base64 images).
pub(crate) fn prompt_blocks(turn: &Turn<'_>) -> Value {
    let mut blocks = vec![json!({"type": "text", "text": turn.prompt})];
    for img in turn.images {
        blocks.push(json!({
            "type": "image",
            "mimeType": img.mime,
            "data": img.data,
        }));
    }
    Value::Array(blocks)
}

/// Decide how to answer an ACP `session/request_permission` callback.
///
/// Allows `call_mcp_tool` calls targeting `app_server` (whose own [`crate::mcp_http`] gate handles
/// Ask/Auto approvals and read-only mode) and rejects everything else.
pub(crate) fn permission_outcome(params: &Value, app_server: &str) -> Value {
    let tc = &params["toolCall"];
    let name = tc.get("name").and_then(Value::as_str).unwrap_or("");
    let server = tc.pointer("/args/ServerName").or_else(|| tc.pointer("/rawInput/ServerName")).and_then(Value::as_str).unwrap_or("");
    let allow = name == "call_mcp_tool" && server == app_server;
    let want_kind = if allow { "allow" } else { "reject" };
    let option_id = params.get("options").and_then(Value::as_array).and_then(|opts| {
        opts.iter().find_map(|o| {
            let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
            kind.contains(want_kind).then(|| o.get("optionId").and_then(Value::as_str)).flatten()
        })
    });
    match option_id {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// Extract per-turn token usage from a `session/prompt` result.
///
/// Antigravity's `outputTokens` already includes `thoughtTokens` (`totalTokens == inputTokens +
/// cachedReadTokens + cachedWriteTokens + outputTokens`), so `thoughtTokens` is not added again.
pub(crate) fn usage_from_result(result: &Value) -> Usage {
    let u = &result["usage"];
    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    Usage { input: n("inputTokens").saturating_add(n("cachedReadTokens")).saturating_add(n("cachedWriteTokens")), output: n("outputTokens") }
}

/// Choose a valid `thought_level` value from `config_options` for `desired`, clamping `xhigh` to
/// `high` when a model only supports up to `high` and returning `None` when the model offers no
/// thinking-level option (such as Orchestrator).
pub(crate) fn resolve_thought_level<'a>(config_options: &Value, desired: &'a str) -> Option<&'a str> {
    let offered: Vec<&str> = config_options
        .as_array()?
        .iter()
        .find(|o| o.get("id").and_then(Value::as_str) == Some("thought_level"))?
        .get("options")?
        .as_array()?
        .iter()
        .filter_map(|opt| opt.get("value").and_then(Value::as_str))
        .collect();
    if offered.is_empty() {
        return None;
    }
    if offered.contains(&desired) {
        return Some(desired);
    }
    if desired == "xhigh" && offered.contains(&"high") {
        return Some("high");
    }
    None
}

/// Format a JSON-RPC error object into a short human-readable string.
fn rpc_error_message(err: &Value) -> String {
    let msg = err.get("message").and_then(Value::as_str).unwrap_or("request failed");
    let detail = err.pointer("/data/message").or_else(|| err.pointer("/data/details")).and_then(Value::as_str);
    match detail {
        Some(d) if !d.is_empty() && d != msg => format!("{msg}: {d}"),
        _ => msg.to_string(),
    }
}

struct Callbacks<'a> {
    on_text: &'a mut dyn FnMut(&str),
    on_status: &'a mut dyn FnMut(&str),
}

/// Check whether an unreaped direct child has already exited (is a zombie) on Unix, without
/// reaping it so we retain ownership of its PID and process group until cleanup completes.
#[cfg(unix)]
fn child_exited_unreaped(pid: u32) -> Option<bool> {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some((_, rest)) = stat.rsplit_once(')')
        && let Some(state) = rest.split_whitespace().next()
    {
        return Some(state.starts_with('Z'));
    }
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let state = String::from_utf8_lossy(&out.stdout);
    let state = state.trim();
    if state.is_empty() {
        return None;
    }
    Some(state.starts_with('Z'))
}

struct Client {
    child: Option<Child>,
    in_tx: Option<SyncSender<String>>,
    in_err_rx: Receiver<String>,
    rx: Receiver<String>,
    erx: Receiver<String>,
    next_id: u64,
    app_server: String,
    wrote_text: bool,
    needs_para: bool,
    last_status: String,
    cancel: Arc<AtomicBool>,
    send_timeout: Duration,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.in_tx.take();
        if let Some(mut child) = self.child.take() {
            stop(&mut child);
        }
    }
}

enum CallResult {
    Ok(Value),
    Err(String),
    Stopped,
}

struct FinishResult {
    status: Option<std::process::ExitStatus>,
    stderr: String,
    stopped: bool,
}

impl Client {
    fn try_send_best_effort(&mut self, msg: &Value) {
        let Some(tx) = self.in_tx.as_ref() else { return };
        if let Ok(line) = serde_json::to_string(msg) {
            let _ = tx.try_send(line);
        }
    }

    fn send_waiting(&mut self, msg: &Value, deadline: Option<Instant>, session_id: Option<&str>, method: &str) -> Result<(), CallResult> {
        let mut line = match serde_json::to_string(msg) {
            Ok(l) => l,
            Err(e) => return Err(CallResult::Err(format!("can't encode ACP request: {e}"))),
        };
        let queue_deadline = Instant::now() + self.send_timeout;
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                self.cancel_and_stop(session_id);
                return Err(CallResult::Stopped);
            }
            if let Ok(err) = self.in_err_rx.try_recv() {
                self.in_tx.take();
                return Err(CallResult::Err(err));
            }
            let Some(tx) = self.in_tx.as_ref() else {
                return Err(CallResult::Err("the agent's input pipe closed".into()));
            };
            match tx.try_send(line) {
                Ok(()) => return Ok(()),
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    self.in_tx.take();
                    let err = self.in_err_rx.try_recv().unwrap_or_else(|_| "the agent's input pipe closed".into());
                    return Err(CallResult::Err(err));
                }
                Err(std::sync::mpsc::TrySendError::Full(unsent)) => {
                    line = unsent;
                    let now = Instant::now();
                    if let Some(d) = deadline
                        && now >= d
                    {
                        self.cancel_and_stop(session_id);
                        return Err(CallResult::Err(format!("{method} timed out")));
                    }
                    if now >= queue_deadline {
                        self.cancel_and_stop(session_id);
                        return Err(CallResult::Err("the agent stopped reading its input".into()));
                    }
                    let until = deadline.map_or(queue_deadline, |d| d.min(queue_deadline));
                    std::thread::sleep(until.saturating_duration_since(now).min(Duration::from_millis(5)));
                }
            }
        }
    }

    fn set_status(&mut self, status: &str, on_status: &mut dyn FnMut(&str)) {
        if self.last_status != status {
            self.last_status.clear();
            self.last_status.push_str(status);
            on_status(status);
        }
    }

    fn cancel_and_stop(&mut self, session_id: Option<&str>) {
        if let Some(sid) = session_id {
            // Best-effort non-blocking cancel: never wait on a stalled pipe before terminating.
            self.try_send_best_effort(&json!({
                "jsonrpc": "2.0",
                "method": "session/cancel",
                "params": {"sessionId": sid},
            }));
        }
        self.in_tx.take();
        if let Some(mut child) = self.child.take() {
            stop(&mut child);
        }
    }

    fn handle_server_request(&mut self, msg: &Value, deadline: Option<Instant>, session_id: Option<&str>, method: &str) -> Result<(), CallResult> {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let req_method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let reply = if req_method == "session/request_permission" {
            let outcome = permission_outcome(&msg["params"], &self.app_server);
            json!({"jsonrpc": "2.0", "id": id, "result": outcome})
        } else {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("unsupported method: {req_method}")}})
        };
        self.send_waiting(&reply, deadline, session_id, method)
    }

    fn handle_notification(&mut self, msg: &Value, callbacks: &mut Callbacks<'_>) {
        if msg.get("method").and_then(Value::as_str) != Some("session/update") {
            return;
        }
        let upd = &msg["params"]["update"];
        match upd.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => {
                if upd.pointer("/content/type").and_then(Value::as_str) == Some("text")
                    && let Some(t) = upd.pointer("/content/text").and_then(Value::as_str)
                    && !t.is_empty()
                {
                    self.set_status("", callbacks.on_status);
                    if self.needs_para && self.wrote_text {
                        (callbacks.on_text)("\n\n");
                    }
                    self.needs_para = false;
                    self.wrote_text = true;
                    (callbacks.on_text)(t);
                }
            }
            Some("agent_thought_chunk") => {
                self.set_status("Thinking…", callbacks.on_status);
            }
            Some("tool_call") => {
                if self.wrote_text {
                    self.needs_para = true;
                }
                let name = upd.get("name").and_then(Value::as_str).unwrap_or("");
                let path = upd.pointer("/args/Path").and_then(Value::as_str).unwrap_or("");
                if name == "read_file" && path.contains("/mcp/") {
                    self.set_status("Preparing tools…", callbacks.on_status);
                }
            }
            _ => {}
        }
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
        session_id: Option<&str>,
        callbacks: &mut Callbacks<'_>,
    ) -> CallResult {
        let deadline = timeout.map(|d| Instant::now() + d);
        let id = self.next_id;
        self.next_id += 1;
        if let Err(res) = self.send_waiting(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}), deadline, session_id, method) {
            return res;
        }
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                self.cancel_and_stop(session_id);
                return CallResult::Stopped;
            }
            if let Ok(err) = self.in_err_rx.try_recv() {
                self.in_tx.take();
                return CallResult::Err(err);
            }
            let wait = match deadline {
                Some(d) => {
                    let left = d.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        self.cancel_and_stop(session_id);
                        return CallResult::Err(format!("{method} timed out"));
                    }
                    left.min(Duration::from_millis(100))
                }
                None => Duration::from_millis(100),
            };
            match self.rx.recv_timeout(wait) {
                Ok(line) => {
                    let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { continue };
                    let is_ours = msg.get("method").is_none()
                        && msg.get("id").and_then(Value::as_u64) == Some(id)
                        && (msg.get("result").is_some() || msg.get("error").is_some());
                    if is_ours {
                        if let Some(err) = msg.get("error") {
                            return CallResult::Err(rpc_error_message(err));
                        }
                        return CallResult::Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                    if msg.get("method").is_some() && msg.get("id").is_some() {
                        if let Err(res) = self.handle_server_request(&msg, deadline, session_id, method) {
                            return res;
                        }
                    } else if msg.get("method").is_some() {
                        self.handle_notification(&msg, callbacks);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return CallResult::Err(format!("the agent closed its connection during {method}"));
                }
            }
        }
    }

    fn finish(self) -> FinishResult {
        self.finish_with(EXIT_GRACE, false)
    }

    fn finish_stopping(self) -> String {
        self.finish_with(EXIT_GRACE, true).stderr
    }

    fn poll_exit(child: &mut Child, kill_group: bool) -> Option<Option<std::process::ExitStatus>> {
        if kill_group {
            return Some(stop_and_wait(child));
        }
        #[cfg(unix)]
        match child_exited_unreaped(child.id()) {
            // Direct child is already an unreaped zombie: terminating its process group kills any
            // remaining same-group helpers (even stdio-redirected ones) without signaling a
            // recycled PID, and `wait()` returns the child's original exit status.
            Some(true) => Some(stop_and_wait(child)),
            // Keep `child` unreaped while it is still running or its state cannot be observed so
            // `finish_with` polls until `EXIT_GRACE` and then stops the whole process group.
            Some(false) | None => None,
        }
        #[cfg(not(unix))]
        match child.try_wait() {
            Ok(Some(s)) => Some(Some(s)),
            Ok(None) => None,
            Err(_) => Some(stop_and_wait(child)),
        }
    }

    fn finish_with(mut self, grace: Duration, kill_group: bool) -> FinishResult {
        // Closing stdin tells `agy acp` to exit cleanly.
        self.in_tx.take();
        let Some(mut child) = self.child.take() else {
            let stderr = self.erx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
            return FinishResult { status: None, stderr, stopped: self.cancel.load(Ordering::Relaxed) };
        };
        let deadline = Instant::now() + grace;
        let mut stdout_done = false;
        let mut stderr: Option<String> = None;
        let mut stopped = false;
        let status = loop {
            while !stdout_done {
                match self.rx.try_recv() {
                    Ok(_) => {}
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => stdout_done = true,
                }
            }
            if stderr.is_none() {
                match self.erx.try_recv() {
                    Ok(s) => stderr = Some(s),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => stderr = Some(String::new()),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                }
            }
            // Keep `child` unreaped while stdout or stderr is still open: a helper may still hold a
            // pipe after the direct child exits, and keeping the direct child unreaped preserves
            // ownership of its process group so `stop_and_wait` never signals a recycled PID.
            if stdout_done
                && stderr.is_some()
                && let Some(done) = Self::poll_exit(&mut child, kill_group)
            {
                break done;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if self.cancel.load(Ordering::Relaxed) {
                stopped = true;
                break stop_and_wait(&mut child);
            }
            if left.is_zero() {
                break stop_and_wait(&mut child);
            }
            let step = left.min(Duration::from_millis(20));
            if !stdout_done {
                match self.rx.recv_timeout(step) {
                    Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => stdout_done = true,
                }
            } else if stderr.is_none() {
                match self.erx.recv_timeout(step) {
                    Ok(s) => stderr = Some(s),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => stderr = Some(String::new()),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            } else {
                std::thread::sleep(step);
            }
        };
        let stderr = stderr.unwrap_or_else(|| self.erx.recv_timeout(Duration::from_secs(1)).unwrap_or_default());
        FinishResult { status, stderr, stopped }
    }

    fn fail_with_stderr(self, name: &str, failed: &str) -> String {
        let stderr = self.finish_stopping();
        let tail = failure(&stderr);
        if tail.is_empty() { format!("{name}: {failed}") } else { format!("{name}: {failed} ({tail})") }
    }
}

/// Run one turn against an ACP agent (`agy acp --process-per-session`), streaming text through
/// `on_text` and activity phrases through `on_status`; Stop cancels the turn and terminates the
/// process group.
pub(crate) fn run(turn: &Turn<'_>, on_text: &mut dyn FnMut(&str), on_status: &mut dyn FnMut(&str), cancel: &Arc<AtomicBool>) -> Outcome {
    let mut outcome = Outcome { session: turn.session.map(str::to_string), usage: Usage::default(), stopped: false, error: None };
    if cancel.load(Ordering::Relaxed) {
        outcome.stopped = true;
        return outcome;
    }
    let workdir = match std::path::absolute(turn.workdir) {
        Ok(p) => p,
        Err(e) => {
            outcome.error = Some(format!("can't resolve the working folder: {}", e.kind()));
            return outcome;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&workdir) {
        log::warn!("can't create the working folder: {}", e.kind());
    }
    let turn = Turn {
        kind: turn.kind,
        program: turn.program,
        model: turn.model,
        session: turn.session,
        prompt: turn.prompt,
        system: turn.system,
        app: turn.app,
        app_name: turn.app_name,
        mcp_url: turn.mcp_url,
        mcp_token: turn.mcp_token,
        workdir: &workdir,
        images: turn.images,
    };
    let name = turn.kind.label();
    let no_thread = |e: std::io::Error| Some(format!("can't start a thread to run {name}: {e}"));
    // Start pipe threads before the child so a failed thread spawn never launches an unmanaged
    // process, and so a stalled stdin write never blocks Stop or deadlines on this thread.
    let (in_tx, in_rx) = sync_channel::<String>(QUEUED_LINES);
    let (in_err_tx, in_err_rx) = channel::<String>();
    let write_in = match waiting_for(&start_thread, move |mut stdin: ChildStdin| {
        while let Ok(line) = in_rx.recv() {
            if let Err(e) = stdin.write_all(line.as_bytes()).and_then(|()| stdin.write_all(b"\n")).and_then(|()| stdin.flush()) {
                let _ = in_err_tx.send(format!("can't write to the agent: {}", e.kind()));
                return;
            }
        }
    }) {
        Ok(s) => s,
        Err(e) => {
            outcome.error = no_thread(e);
            return outcome;
        }
    };
    let (tx, rx) = sync_channel::<String>(QUEUED_LINES);
    let read_out = match waiting_for(&start_thread, move |stdout: ChildStdout| read_lines(BufReader::new(stdout), MAX_LINE, &tx)) {
        Ok(s) => s,
        Err(e) => {
            outcome.error = no_thread(e);
            return outcome;
        }
    };
    let (etx, erx) = channel::<String>();
    let read_err = match waiting_for(&start_thread, move |stderr: ChildStderr| {
        let _ = etx.send(read_capped(stderr, MAX_STDERR).0);
    }) {
        Ok(s) => s,
        Err(e) => {
            outcome.error = no_thread(e);
            return outcome;
        }
    };
    if cancel.load(Ordering::Relaxed) {
        outcome.stopped = true;
        return outcome;
    }
    let mut child = match crate::cli::command(&turn, &[], std::path::Path::new(""), false).spawn() {
        Ok(c) => c,
        Err(e) => {
            outcome.error = Some(format!("can't start {name}: {}", e.kind()));
            return outcome;
        }
    };
    hand_over(write_in, child.stdin.take());
    hand_over(read_out, child.stdout.take());
    hand_over(read_err, child.stderr.take());
    let mut client = Client {
        child: Some(child),
        in_tx: Some(in_tx),
        in_err_rx,
        rx,
        erx,
        next_id: 1,
        app_server: server_name(turn.app),
        wrote_text: false,
        needs_para: false,
        last_status: String::new(),
        cancel: Arc::clone(cancel),
        send_timeout: SEND_TIMEOUT,
    };
    let mut callbacks = Callbacks { on_text, on_status };
    let mut failed = String::new();
    let workdir_str = workdir.to_string_lossy().into_owned();
    let servers = mcp_servers(&turn);

    // 1. Handshake
    match client.request(
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": {"name": "craft-agent", "version": env!("CARGO_PKG_VERSION")},
        }),
        Some(SETUP_TIMEOUT),
        None,
        &mut callbacks,
    ) {
        CallResult::Ok(_) => {}
        CallResult::Stopped => {
            outcome.stopped = true;
            return outcome;
        }
        CallResult::Err(e) => {
            note_error(&mut failed, &e);
            outcome.error = Some(client.fail_with_stderr(name, &failed));
            return outcome;
        }
    }

    // 2. Open or resume the session with this turn's loopback MCP server and bearer token.
    let (session_id, mut config_options) = if let Some(sid) = turn.session {
        match client.request(
            "session/resume",
            json!({
                "sessionId": sid,
                "cwd": workdir_str,
                "mcpServers": servers,
            }),
            Some(SETUP_TIMEOUT),
            Some(sid),
            &mut callbacks,
        ) {
            CallResult::Ok(res) => (sid.to_string(), res.get("configOptions").cloned().unwrap_or(Value::Null)),
            CallResult::Stopped => {
                outcome.stopped = true;
                return outcome;
            }
            CallResult::Err(e) => {
                note_error(&mut failed, &e);
                outcome.error = Some(client.fail_with_stderr(name, &failed));
                return outcome;
            }
        }
    } else {
        match client.request(
            "session/new",
            json!({
                "cwd": workdir_str,
                "mcpServers": servers,
                "_meta": {
                    "antigravity": {
                        "systemPrompt": {
                            "append": turn.system,
                        }
                    }
                }
            }),
            Some(SETUP_TIMEOUT),
            None,
            &mut callbacks,
        ) {
            CallResult::Ok(res) => match res.get("sessionId").and_then(Value::as_str) {
                Some(sid) if !sid.is_empty() => {
                    outcome.session = Some(sid.to_string());
                    (sid.to_string(), res.get("configOptions").cloned().unwrap_or(Value::Null))
                }
                _ => {
                    let _ = client.finish_stopping();
                    outcome.error = Some(format!("{name}: session/new returned no sessionId"));
                    return outcome;
                }
            },
            CallResult::Stopped => {
                outcome.stopped = true;
                return outcome;
            }
            CallResult::Err(e) => {
                note_error(&mut failed, &e);
                outcome.error = Some(client.fail_with_stderr(name, &failed));
                return outcome;
            }
        }
    };

    // 3. Apply the chosen base model and thinking level (session/resume resets both to defaults).
    let (base_model, slug_effort) = split_antigravity_model(turn.model);
    if !base_model.is_empty() {
        match client.request(
            "session/set_config_option",
            json!({
                "sessionId": &session_id,
                "configId": "model",
                "value": base_model,
            }),
            Some(SETUP_TIMEOUT),
            Some(&session_id),
            &mut callbacks,
        ) {
            CallResult::Ok(res) => {
                if let Some(opts) = res.get("configOptions") {
                    config_options = opts.clone();
                }
            }
            CallResult::Stopped => {
                outcome.stopped = true;
                return outcome;
            }
            CallResult::Err(e) => {
                note_error(&mut failed, &e);
                let _ = client.finish_stopping();
                outcome.error = Some(format!("{name}: {failed}"));
                return outcome;
            }
        }
    }

    if let Some(desired) = slug_effort
        && let Some(level) = resolve_thought_level(&config_options, desired)
    {
        match client.request(
            "session/set_config_option",
            json!({
                "sessionId": &session_id,
                "configId": "thought_level",
                "value": level,
            }),
            Some(SETUP_TIMEOUT),
            Some(&session_id),
            &mut callbacks,
        ) {
            CallResult::Ok(_) => {}
            CallResult::Stopped => {
                outcome.stopped = true;
                return outcome;
            }
            CallResult::Err(e) => {
                log::warn!("can't set Antigravity thinking level `{level}`: {e}");
            }
        }
    }

    // 4. Send the prompt (with inline images) and stream text until the turn completes.
    client.set_status("Thinking…", callbacks.on_status);
    match client.request(
        "session/prompt",
        json!({
            "sessionId": &session_id,
            "prompt": prompt_blocks(&turn),
        }),
        None,
        Some(&session_id),
        &mut callbacks,
    ) {
        CallResult::Ok(res) => {
            outcome.usage = usage_from_result(&res);
        }
        CallResult::Stopped => {
            outcome.stopped = true;
            return outcome;
        }
        CallResult::Err(e) => note_error(&mut failed, &e),
    }

    if !failed.is_empty() {
        let _ = client.finish_stopping();
        outcome.error = Some(format!("{name}: {failed}"));
    } else {
        let finished = client.finish();
        if finished.stopped {
            outcome.stopped = true;
        } else {
            match finished.status {
                Some(s) if s.success() => {}
                Some(s) => {
                    let tail = failure(&finished.stderr);
                    outcome.error = Some(if tail.is_empty() { format!("{name} exited with {s}") } else { format!("{name}: {tail}") });
                }
                None => {
                    let tail = failure(&finished.stderr);
                    outcome.error = Some(if tail.is_empty() { format!("{name} failed to exit cleanly") } else { format!("{name}: {tail}") });
                }
            }
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CliKind, Image};
    use std::path::Path;

    fn sample_turn<'a>(workdir: &'a Path, images: &'a [Image]) -> Turn<'a> {
        Turn {
            kind: CliKind::Antigravity,
            program: Path::new("agy"),
            model: "gemini-helium",
            session: None,
            prompt: "draw a card",
            system: "rules",
            app: "Vector-Craft",
            app_name: "VectorCraft",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "secret",
            workdir,
            images,
        }
    }

    #[test]
    fn permission_allows_only_the_apps_mcp_server() {
        let options = json!([
            {"optionId": "allow", "kind": "allow_once"},
            {"optionId": "deny", "kind": "reject_once"}
        ]);
        let allow_req = json!({
            "toolCall": {
                "name": "call_mcp_tool",
                "args": {"ServerName": "figcraft", "ToolName": "create_node"}
            },
            "options": options
        });
        assert_eq!(permission_outcome(&allow_req, "figcraft"), json!({"outcome": {"outcome": "selected", "optionId": "allow"}}));
        assert_eq!(permission_outcome(&allow_req, "vectorcraft"), json!({"outcome": {"outcome": "selected", "optionId": "deny"}}));

        let raw_input_req = json!({
            "toolCall": {
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "figcraft", "ToolName": "inspect"}
            },
            "options": options
        });
        assert_eq!(permission_outcome(&raw_input_req, "figcraft"), json!({"outcome": {"outcome": "selected", "optionId": "allow"}}));

        for tool_call in
            [json!({"name": "run_command", "args": {"CommandLine": "rm -rf /"}}), json!({"name": "read_file", "args": {"Path": "/etc/passwd"}})]
        {
            let req = json!({"toolCall": tool_call, "options": options});
            assert_eq!(permission_outcome(&req, "figcraft"), json!({"outcome": {"outcome": "selected", "optionId": "deny"}}));
        }

        let no_opts = json!({"toolCall": {"name": "read_file"}, "options": []});
        assert_eq!(permission_outcome(&no_opts, "figcraft"), json!({"outcome": {"outcome": "cancelled"}}));
    }

    #[test]
    fn mcp_servers_includes_http_name_url_and_bearer_header() {
        let dir = std::env::temp_dir();
        let turn = sample_turn(&dir, &[]);
        let servers = mcp_servers(&turn);
        assert_eq!(
            servers,
            json!([{
                "type": "http",
                "name": server_name("Vector-Craft"),
                "url": "http://127.0.0.1:1/mcp",
                "headers": [{
                    "name": "Authorization",
                    "value": "Bearer secret",
                }],
            }])
        );
    }

    #[test]
    fn prompt_blocks_carry_text_and_inline_images() {
        let dir = std::env::temp_dir();
        let imgs = [Image { mime: "image/png".into(), data: "AAAA".into() }];
        let turn = sample_turn(&dir, &imgs);
        let blocks = prompt_blocks(&turn);
        assert_eq!(blocks[0], json!({"type": "text", "text": "draw a card"}));
        assert_eq!(blocks[1], json!({"type": "image", "mimeType": "image/png", "data": "AAAA"}));
    }

    #[test]
    fn thought_level_clamps_xhigh_when_unsupported_and_skips_orchestrator() {
        let capped_opts = json!([{
            "id": "thought_level",
            "options": [{"value": "low"}, {"value": "medium"}, {"value": "high"}]
        }]);
        assert_eq!(resolve_thought_level(&capped_opts, "medium"), Some("medium"));
        assert_eq!(resolve_thought_level(&capped_opts, "xhigh"), Some("high"));

        let orch_opts = json!([{"id": "model", "options": [{"value": "gemini-pro-orchestrator-neon"}]}]);
        assert_eq!(resolve_thought_level(&orch_opts, "high"), None);
    }

    #[test]
    fn usage_includes_cached_reads_without_double_counting_thoughts_and_saturates() {
        let res = json!({
            "stopReason": "end_turn",
            "usage": {
                "inputTokens": 22925,
                "outputTokens": 1043,
                "cachedReadTokens": 33137,
                "cachedWriteTokens": 0,
                "thoughtTokens": 922,
                "totalTokens": 57105
            }
        });
        let u = usage_from_result(&res);
        assert_eq!(u.input, 56_062);
        assert_eq!(u.output, 1_043);
        assert_eq!(u.input + u.output, 57_105);

        let huge = json!({
            "usage": {
                "inputTokens": u64::MAX,
                "cachedReadTokens": 10,
                "cachedWriteTokens": 5,
                "outputTokens": 7,
                "thoughtTokens": 3
            }
        });
        let sat = usage_from_result(&huge);
        assert_eq!(sat, Usage { input: u64::MAX, output: 7 });
    }

    #[test]
    fn rpc_error_message_handles_nested_details_and_malformed_objects() {
        assert_eq!(rpc_error_message(&json!({"message": "failed", "data": {"message": "bad token"}})), "failed: bad token");
        assert_eq!(rpc_error_message(&json!({"message": "failed", "data": {"details": "timeout"}})), "failed: timeout");
        assert_eq!(rpc_error_message(&json!({"message": "failed", "data": {"message": "failed"}})), "failed");
        assert_eq!(rpc_error_message(&json!({"message": "failed", "data": {"message": ""}})), "failed");
        assert_eq!(rpc_error_message(&json!({})), "request failed");
        assert_eq!(rpc_error_message(&json!({"message": 42, "data": "not-an-object"})), "request failed");
    }

    #[test]
    fn request_skips_hostile_truncated_mismatched_and_oversized_lines() {
        let oversized_fake_result = format!(r#"{{"jsonrpc":"2.0","id":1,"result":{{"spoof":"{}"}}}}"#, "x".repeat(256));
        let stream = [
            "",
            "   ",
            "\u{feff}",
            "not json at all",
            "{",
            r#"{"jsonrpc":"2.0","id":1,"res"#,
            "null",
            "[]",
            "42",
            r#""plain string""#,
            r#"{"jsonrpc":"2.0","result":{"wrong":"missing_id"}}"#,
            r#"{"jsonrpc":"2.0","id":99,"result":{"wrong":"other_id"}}"#,
            r#"{"jsonrpc":"2.0","id":"1","result":{"wrong":"string_id"}}"#,
            r#"{"jsonrpc":"2.0","id":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"unknown/callback","params":{}}"#,
            &oversized_fake_result,
            r#"{"jsonrpc":"2.0","method":"session/update","params":null}"#,
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":123}}}}"#,
            r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Hello."}}}}"#,
            // Final matching response without a trailing newline (EOF before '\n').
            r#"{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}"#,
        ]
        .join("\n");

        let (in_tx, in_rx) = sync_channel::<String>(QUEUED_LINES);
        let (_in_err_tx, in_err_rx) = channel::<String>();
        let (out_tx, out_rx) = sync_channel::<String>(QUEUED_LINES);
        let (_err_tx, err_rx) = channel::<String>();

        let reader = std::thread::spawn(move || {
            read_lines(BufReader::with_capacity(16, stream.as_bytes()), 160, &out_tx);
        });

        let mut client = Client {
            child: None,
            in_tx: Some(in_tx),
            in_err_rx,
            rx: out_rx,
            erx: err_rx,
            next_id: 1,
            app_server: "figcraft".into(),
            wrote_text: false,
            needs_para: false,
            last_status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            send_timeout: SEND_TIMEOUT,
        };
        let mut text = String::new();
        let mut statuses = Vec::new();
        let mut on_text = |t: &str| text.push_str(t);
        let mut on_status = |s: &str| statuses.push(s.to_string());
        let mut callbacks = Callbacks { on_text: &mut on_text, on_status: &mut on_status };

        let result = client.request("session/prompt", json!({"sessionId": "s1"}), Some(Duration::from_secs(5)), Some("s1"), &mut callbacks);
        reader.join().expect("reader thread");

        match result {
            CallResult::Ok(v) => assert_eq!(v, json!({"stopReason": "end_turn"})),
            CallResult::Err(e) => panic!("expected Ok, got Err({e})"),
            CallResult::Stopped => panic!("expected Ok, got Stopped"),
        }
        assert_eq!(text, "Hello.");

        // Outgoing messages: the request itself plus the -32601 reply to `unknown/callback`.
        drop(client);
        let sent: Vec<Value> = in_rx.iter().map(|l| serde_json::from_str(&l).expect("valid json")).collect();
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[0]["method"], "session/prompt");
        assert_eq!(sent[1]["id"], 1);
        assert_eq!(sent[1]["error"]["code"], -32601);
    }

    #[test]
    fn request_errors_when_stream_ends_on_truncated_json_without_response() {
        let stream = "not json\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"half\":";
        let (in_tx, _in_rx) = sync_channel::<String>(QUEUED_LINES);
        let (_in_err_tx, in_err_rx) = channel::<String>();
        let (out_tx, out_rx) = sync_channel::<String>(QUEUED_LINES);
        let (_err_tx, err_rx) = channel::<String>();
        read_lines(BufReader::with_capacity(8, stream.as_bytes()), 160, &out_tx);
        drop(out_tx);

        let mut client = Client {
            child: None,
            in_tx: Some(in_tx),
            in_err_rx,
            rx: out_rx,
            erx: err_rx,
            next_id: 1,
            app_server: "figcraft".into(),
            wrote_text: false,
            needs_para: false,
            last_status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            send_timeout: SEND_TIMEOUT,
        };
        let mut on_text = |_: &str| {};
        let mut on_status = |_: &str| {};
        let mut callbacks = Callbacks { on_text: &mut on_text, on_status: &mut on_status };

        let result = client.request("initialize", json!({}), Some(Duration::from_secs(5)), None, &mut callbacks);
        match result {
            CallResult::Err(e) => assert!(e.contains("closed its connection"), "{e}"),
            CallResult::Ok(v) => panic!("expected Err, got Ok({v})"),
            CallResult::Stopped => panic!("expected Err, got Stopped"),
        }
    }

    #[cfg(unix)]
    struct CleanupDir(std::path::PathBuf);

    #[cfg(unix)]
    impl Drop for CleanupDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    fn write_script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::write(path, body).expect("write script");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[cfg(unix)]
    fn wait_until_dead(pid: u32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let alive = std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !alive {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[cfg(unix)]
    #[test]
    fn stop_and_deadline_stay_active_when_child_stops_reading_stdin() {
        let dir = CleanupDir(std::env::temp_dir().join(format!("craft-agent-acp-stall-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).expect("dir");

        // Part A: `acp::run` with a 1 MiB prompt sent to a child that never reads stdin; Stop
        // must terminate it without blocking on pipe writes.
        let pid_file = dir.0.join("stalled.pid");
        let program = dir.0.join("agy");
        write_script(&program, &format!("#!/bin/sh\necho $$ > '{}'\nexec sleep 30\n", pid_file.display()));

        let big_prompt = "a".repeat(1024 * 1024);
        let mut turn = sample_turn(&dir.0, &[]);
        turn.program = &program;
        turn.model = "";
        turn.prompt = &big_prompt;

        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            trigger.store(true, Ordering::Relaxed);
        });
        let outcome = run(&turn, &mut |_| {}, &mut |_| {}, &cancel);
        assert!(outcome.stopped, "expected Stop to end the stalled run: {:?}", outcome.error);
        assert_eq!(outcome.error, None);
        if let Ok(pid_text) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = pid_text.trim().parse::<u32>()
        {
            assert!(wait_until_dead(pid), "stalled child {pid} survived Stop");
        }

        // Part B: `Client::request` with a 1 MiB payload and a short deadline against a child that
        // never reads stdin must time out and terminate the child rather than blocking on write.
        let (in_tx, in_rx) = sync_channel::<String>(QUEUED_LINES);
        let (in_err_tx, in_err_rx) = channel::<String>();
        let write_in = waiting_for(&start_thread, move |mut stdin: ChildStdin| {
            while let Ok(line) = in_rx.recv() {
                if let Err(e) = stdin.write_all(line.as_bytes()).and_then(|()| stdin.write_all(b"\n")).and_then(|()| stdin.flush()) {
                    let _ = in_err_tx.send(format!("can't write to the agent: {}", e.kind()));
                    return;
                }
            }
        })
        .expect("writer thread");
        let (out_tx, out_rx) = sync_channel::<String>(QUEUED_LINES);
        let read_out =
            waiting_for(&start_thread, move |stdout: ChildStdout| read_lines(BufReader::new(stdout), MAX_LINE, &out_tx)).expect("out thread");
        let (err_tx, err_rx) = channel::<String>();
        let read_err = waiting_for(&start_thread, move |stderr: ChildStderr| {
            let _ = err_tx.send(read_capped(stderr, MAX_STDERR).0);
        })
        .expect("err thread");
        let mut child = crate::cli::command(&turn, &[], Path::new(""), false).spawn().expect("spawn");
        let child_pid = child.id();
        hand_over(write_in, child.stdin.take());
        hand_over(read_out, child.stdout.take());
        hand_over(read_err, child.stderr.take());
        let mut client = Client {
            child: Some(child),
            in_tx: Some(in_tx),
            in_err_rx,
            rx: out_rx,
            erx: err_rx,
            next_id: 1,
            app_server: "figcraft".into(),
            wrote_text: false,
            needs_para: false,
            last_status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            send_timeout: SEND_TIMEOUT,
        };
        let mut on_text = |_: &str| {};
        let mut on_status = |_: &str| {};
        let mut callbacks = Callbacks { on_text: &mut on_text, on_status: &mut on_status };
        let res = client.request("session/prompt", json!({"payload": big_prompt}), Some(Duration::from_millis(150)), Some("s1"), &mut callbacks);
        match res {
            CallResult::Err(e) => assert!(e.contains("timed out"), "{e}"),
            CallResult::Ok(v) => panic!("expected timeout Err, got Ok({v})"),
            CallResult::Stopped => panic!("expected timeout Err, got Stopped"),
        }
        assert!(wait_until_dead(child_pid), "timed-out child {child_pid} survived deadline");
    }

    #[cfg(unix)]
    #[test]
    fn setup_error_terminates_descendants_holding_stdio_and_captures_stderr() {
        let dir = CleanupDir(std::env::temp_dir().join(format!("craft-agent-acp-descendant-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).expect("dir");

        let helper_pid_file = dir.0.join("helper.pid");
        let program = dir.0.join("agy");
        // Spawn a background helper inheriting stdout and stderr, report a setup error, and exit
        // immediately so the direct child is already exited while its helper still holds stdio.
        write_script(
            &program,
            &format!(
                "#!/bin/sh\nsleep 30 &\necho $! > '{}'\nIFS= read -r _\nprintf 'Error: missing session token\\n' >&2\nprintf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{{\"code\":-32000,\"message\":\"setup failed\"}}}}\\n'\nexit 1\n",
                helper_pid_file.display()
            ),
        );

        let mut turn = sample_turn(&dir.0, &[]);
        turn.program = &program;
        turn.model = "";
        let outcome = run(&turn, &mut |_| {}, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        let err = outcome.error.expect("setup error");
        assert!(err.contains("setup failed"), "{err}");
        assert!(err.contains("missing session token"), "{err}");

        let helper_pid: u32 = std::fs::read_to_string(&helper_pid_file).expect("helper pid").trim().parse().expect("u32");
        assert!(wait_until_dead(helper_pid), "descendant helper {helper_pid} survived fail_with_stderr");
    }

    #[cfg(unix)]
    #[test]
    fn relative_workdir_is_resolved_to_absolute_cwd_for_child_and_session_requests() {
        let log_dir = CleanupDir(std::env::temp_dir().join(format!("craft-agent-acp-cwd-log-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&log_dir.0);
        std::fs::create_dir_all(&log_dir.0).expect("log dir");

        let rel_top = format!("craft-agent-acp-rel-{}", std::process::id());
        let _rel_guard = CleanupDir(std::path::PathBuf::from(&rel_top));
        let rel_workdir = std::path::PathBuf::from(&rel_top).join("cli");
        let expected_abs = std::path::absolute(&rel_workdir).expect("absolute workdir");

        let program = log_dir.0.join("agy");
        let requests_file = log_dir.0.join("requests.jsonl");
        let pwd_file = log_dir.0.join("pwd.txt");
        write_script(
            &program,
            &format!(
                "#!/bin/sh\npwd > '{}'\nwhile IFS= read -r line; do\n  printf '%s\\n' \"$line\" >> '{}'\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1}}}}\\n' ;;\n    *'\"method\":\"session/new\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"ses-1\",\"configOptions\":[]}}}}\\n' ;;\n    *'\"method\":\"session/resume\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"configOptions\":[]}}}}\\n' ;;\n    *'\"method\":\"session/prompt\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"end_turn\",\"usage\":{{\"inputTokens\":1,\"outputTokens\":1}}}}}}\\n' ;;\n  esac\ndone\n",
                pwd_file.display(),
                requests_file.display()
            ),
        );

        for (session, expected_method) in [(None, "session/new"), (Some("ses-1"), "session/resume")] {
            let _ = std::fs::remove_file(&requests_file);
            let mut turn = sample_turn(&rel_workdir, &[]);
            turn.program = &program;
            turn.model = "";
            turn.session = session;
            let outcome = run(&turn, &mut |_| {}, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
            assert_eq!(outcome.error, None, "{expected_method}");

            let reqs: Vec<Value> =
                std::fs::read_to_string(&requests_file).expect("requests").lines().map(|l| serde_json::from_str(l).expect("json")).collect();
            let session_req = reqs.iter().find(|r| r.get("method").and_then(Value::as_str) == Some(expected_method)).expect("session request");
            let cwd = session_req.pointer("/params/cwd").and_then(Value::as_str).expect("cwd");
            let cwd_path = Path::new(cwd);
            assert!(cwd_path.is_absolute(), "{expected_method}: cwd was relative: {cwd}");
            assert_eq!(cwd_path, expected_abs.as_path(), "{expected_method}");

            let child_pwd = std::fs::read_to_string(&pwd_file).expect("pwd");
            assert_eq!(
                std::fs::canonicalize(cwd_path).expect("canon cwd"),
                std::fs::canonicalize(child_pwd.trim()).expect("canon pwd"),
                "{expected_method}: ACP cwd must match child process working directory"
            );
        }
    }

    #[test]
    fn callback_burst_past_queue_capacity_delivers_all_replies_when_writer_drains() {
        let burst = QUEUED_LINES + 12;
        let (in_tx, in_rx) = sync_channel::<String>(QUEUED_LINES);
        let (_in_err_tx, in_err_rx) = channel::<String>();
        let (out_tx, out_rx) = sync_channel::<String>(burst + 4);
        let (_err_tx, err_rx) = channel::<String>();

        for i in 1..=burst {
            let cb = json!({
                "jsonrpc": "2.0",
                "id": 100 + i,
                "method": "session/request_permission",
                "params": {
                    "toolCall": {"name": "call_mcp_tool", "args": {"ServerName": "figcraft"}},
                    "options": [{"optionId": "allow", "kind": "allow_once"}]
                }
            });
            out_tx.send(cb.to_string()).expect("send callback");
        }
        out_tx.send(r#"{"jsonrpc":"2.0","id":1,"result":{"stopReason":"end_turn"}}"#.into()).expect("send result");
        drop(out_tx);

        // Simulate a healthy writer that is briefly unscheduled while the burst fills the queue.
        let drainer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            let mut got = Vec::new();
            while let Ok(line) = in_rx.recv() {
                got.push(line);
            }
            got
        });

        let mut client = Client {
            child: None,
            in_tx: Some(in_tx),
            in_err_rx,
            rx: out_rx,
            erx: err_rx,
            next_id: 1,
            app_server: "figcraft".into(),
            wrote_text: false,
            needs_para: false,
            last_status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            send_timeout: Duration::from_secs(2),
        };
        let mut on_text = |_: &str| {};
        let mut on_status = |_: &str| {};
        let mut callbacks = Callbacks { on_text: &mut on_text, on_status: &mut on_status };

        let res = client.request("session/prompt", json!({"sessionId": "s1"}), Some(Duration::from_secs(5)), Some("s1"), &mut callbacks);
        drop(client);
        let sent: Vec<Value> = drainer.join().expect("drainer").into_iter().map(|l| serde_json::from_str(&l).expect("json")).collect();

        match res {
            CallResult::Ok(v) => assert_eq!(v, json!({"stopReason": "end_turn"})),
            CallResult::Err(e) => panic!("expected Ok, got Err({e})"),
            CallResult::Stopped => panic!("expected Ok, got Stopped"),
        }
        // Initial request plus every single callback reply in order; nothing dropped.
        assert_eq!(sent.len(), burst + 1);
        assert_eq!(sent[0]["method"], "session/prompt");
        for (i, reply) in sent.iter().enumerate().skip(1) {
            assert_eq!(reply["id"], json!(100 + i));
            assert_eq!(reply["result"]["outcome"]["optionId"], "allow");
        }
    }

    #[test]
    fn callback_reply_propagates_error_and_cancel_when_writer_queue_stays_full() {
        // Part A: queue stays full past `send_timeout` -> request fails instead of dropping reply.
        let (in_tx, _in_rx) = sync_channel::<String>(1);
        let (_in_err_tx, in_err_rx) = channel::<String>();
        let (out_tx, out_rx) = sync_channel::<String>(4);
        let (_err_tx, err_rx) = channel::<String>();
        out_tx.send(r#"{"jsonrpc":"2.0","id":10,"method":"unknown/cb","params":{}}"#.into()).expect("cb");
        let mut client = Client {
            child: None,
            in_tx: Some(in_tx),
            in_err_rx,
            rx: out_rx,
            erx: err_rx,
            next_id: 1,
            app_server: "figcraft".into(),
            wrote_text: false,
            needs_para: false,
            last_status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            send_timeout: Duration::from_millis(60),
        };
        let mut on_text = |_: &str| {};
        let mut on_status = |_: &str| {};
        let mut callbacks = Callbacks { on_text: &mut on_text, on_status: &mut on_status };
        match client.request("session/prompt", json!({}), None, Some("s1"), &mut callbacks) {
            CallResult::Err(e) => assert!(e.contains("stopped reading"), "{e}"),
            CallResult::Ok(v) => panic!("expected Err, got Ok({v})"),
            CallResult::Stopped => panic!("expected Err, got Stopped"),
        }

        // Part B: Stop while waiting on a full callback queue -> returns Stopped promptly.
        let (in_tx, _in_rx) = sync_channel::<String>(1);
        let (_in_err_tx, in_err_rx) = channel::<String>();
        let (out_tx, out_rx) = sync_channel::<String>(4);
        let (_err_tx, err_rx) = channel::<String>();
        out_tx.send(r#"{"jsonrpc":"2.0","id":11,"method":"unknown/cb","params":{}}"#.into()).expect("cb");
        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            trigger.store(true, Ordering::Relaxed);
        });
        let mut client = Client {
            child: None,
            in_tx: Some(in_tx),
            in_err_rx,
            rx: out_rx,
            erx: err_rx,
            next_id: 1,
            app_server: "figcraft".into(),
            wrote_text: false,
            needs_para: false,
            last_status: String::new(),
            cancel,
            send_timeout: Duration::from_secs(5),
        };
        match client.request("session/prompt", json!({}), None, Some("s1"), &mut callbacks) {
            CallResult::Stopped => {}
            CallResult::Ok(v) => panic!("expected Stopped, got Ok({v})"),
            CallResult::Err(e) => panic!("expected Stopped, got Err({e})"),
        }
    }

    #[test]
    fn request_reports_stdin_write_error_promptly_while_stdout_streams() {
        let (in_tx, _in_rx) = sync_channel::<String>(QUEUED_LINES);
        let (in_err_tx, in_err_rx) = channel::<String>();
        let (out_tx, out_rx) = sync_channel::<String>(QUEUED_LINES);
        let (_err_tx, err_rx) = channel::<String>();

        let stop_stream = Arc::new(AtomicBool::new(false));
        let streaming = Arc::clone(&stop_stream);
        // Continuously emit notifications faster than `recv_timeout(100ms)` so the timeout arm
        // never runs; the writer error arrives after the first notification.
        let producer = std::thread::spawn(move || {
            let note = r#"{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_thought_chunk"}}}"#;
            let mut sent = 0usize;
            while !streaming.load(Ordering::Relaxed) {
                if out_tx.send(note.to_string()).is_err() {
                    break;
                }
                sent += 1;
                if sent == 2 {
                    let _ = in_err_tx.send("can't write to the agent: broken pipe".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });

        let mut client = Client {
            child: None,
            in_tx: Some(in_tx),
            in_err_rx,
            rx: out_rx,
            erx: err_rx,
            next_id: 1,
            app_server: "figcraft".into(),
            wrote_text: false,
            needs_para: false,
            last_status: String::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            send_timeout: SEND_TIMEOUT,
        };
        let mut on_text = |_: &str| {};
        let mut on_status = |_: &str| {};
        let mut callbacks = Callbacks { on_text: &mut on_text, on_status: &mut on_status };

        let res = client.request("session/prompt", json!({"sessionId": "s1"}), None, Some("s1"), &mut callbacks);
        stop_stream.store(true, Ordering::Relaxed);
        drop(client);
        producer.join().expect("producer");

        match res {
            CallResult::Err(e) => assert!(e.contains("broken pipe"), "{e}"),
            CallResult::Ok(v) => panic!("expected Err, got Ok({v})"),
            CallResult::Stopped => panic!("expected Err, got Stopped"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn non_zero_exit_with_helper_holding_stdio_reports_failure_and_kills_helper() {
        let dir = CleanupDir(std::env::temp_dir().join(format!("craft-agent-acp-exit23-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).expect("dir");

        let helper_pid_file = dir.0.join("helper.pid");
        let program = dir.0.join("agy");
        write_script(
            &program,
            &format!(
                "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1}}}}\\n' ;;\n    *'\"method\":\"session/new\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"ses-1\",\"configOptions\":[]}}}}\\n' ;;\n    *'\"method\":\"session/prompt\"'*)\n      sleep 30 &\n      echo $! > '{}'\n      printf '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"end_turn\",\"usage\":{{\"inputTokens\":1,\"outputTokens\":1}}}}}}\\n'\n      exit 23\n      ;;\n  esac\ndone\n",
                helper_pid_file.display()
            ),
        );

        let mut turn = sample_turn(&dir.0, &[]);
        turn.program = &program;
        turn.model = "";
        let outcome = run(&turn, &mut |_| {}, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        let err = outcome.error.expect("non-zero exit must be reported as an error");
        assert!(err.contains("23"), "{err}");

        let helper_pid: u32 = std::fs::read_to_string(&helper_pid_file).expect("helper pid").trim().parse().expect("u32");
        assert!(wait_until_dead(helper_pid), "helper {helper_pid} survived non-zero exit cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn normal_completion_cleans_up_stdio_redirected_helper_and_preserves_exit_status() {
        let dir = CleanupDir(std::env::temp_dir().join(format!("craft-agent-acp-detached-helper-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).expect("dir");

        for exit_code in [0u32, 23u32] {
            let helper_pid_file = dir.0.join(format!("helper-{exit_code}.pid"));
            let program = dir.0.join(format!("agy-{exit_code}"));
            write_script(
                &program,
                &format!(
                    "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1}}}}\\n' ;;\n    *'\"method\":\"session/new\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"ses-1\",\"configOptions\":[]}}}}\\n' ;;\n    *'\"method\":\"session/prompt\"'*)\n      sleep 30 </dev/null >/dev/null 2>&1 &\n      echo $! > '{}'\n      printf '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"end_turn\",\"usage\":{{\"inputTokens\":1,\"outputTokens\":1}}}}}}\\n'\n      exit {exit_code}\n      ;;\n  esac\ndone\n",
                    helper_pid_file.display()
                ),
            );

            let mut turn = sample_turn(&dir.0, &[]);
            turn.program = &program;
            turn.model = "";
            let outcome = run(&turn, &mut |_| {}, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
            if exit_code == 0 {
                assert_eq!(outcome.error, None, "exit 0 must stay a clean success");
            } else {
                let err = outcome.error.expect("non-zero exit must be reported");
                assert!(err.contains(&exit_code.to_string()), "{err}");
            }

            let helper_pid: u32 = std::fs::read_to_string(&helper_pid_file).expect("helper pid").trim().parse().expect("u32");
            assert!(wait_until_dead(helper_pid), "stdio-redirected helper {helper_pid} survived exit {exit_code}");
        }
    }
}
