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
use std::sync::mpsc::{Receiver, channel, sync_channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Usage;
use crate::cli::{
    MAX_LINE, MAX_STDERR, Outcome, QUEUED_LINES, Turn, failure, hand_over, note_error, read_capped, read_lines, server_name, split_antigravity_model,
    start_thread, stop, waiting_for,
};

/// Maximum wait for ACP setup calls (`initialize`, `session/new`, `session/resume`, config updates).
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);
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

struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<String>,
    erx: Receiver<String>,
    next_id: u64,
    app_server: String,
    wrote_text: bool,
    needs_para: bool,
    last_status: String,
    cancel: Arc<AtomicBool>,
}

enum CallResult {
    Ok(Value),
    Err(String),
    Stopped,
}

impl Client {
    fn send(&mut self, msg: &Value) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err("the agent's input pipe closed".into());
        };
        let line = serde_json::to_string(msg).map_err(|e| format!("can't encode ACP request: {e}"))?;
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("can't write to the agent: {}", e.kind()))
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
            let _ = self.send(&json!({
                "jsonrpc": "2.0",
                "method": "session/cancel",
                "params": {"sessionId": sid},
            }));
        }
        self.stdin.take();
        stop(&mut self.child);
    }

    fn handle_server_request(&mut self, msg: &Value) {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let reply = if method == "session/request_permission" {
            let outcome = permission_outcome(&msg["params"], &self.app_server);
            json!({"jsonrpc": "2.0", "id": id, "result": outcome})
        } else {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("unsupported method: {method}")}})
        };
        if let Err(e) = self.send(&reply) {
            log::warn!("can't reply to ACP request `{method}`: {e}");
        }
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
        let id = self.next_id;
        self.next_id += 1;
        if let Err(e) = self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})) {
            return CallResult::Err(e);
        }
        let deadline = timeout.map(|d| Instant::now() + d);
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                self.cancel_and_stop(session_id);
                return CallResult::Stopped;
            }
            if let Some(d) = deadline
                && Instant::now() >= d
            {
                self.cancel_and_stop(session_id);
                return CallResult::Err(format!("{method} timed out"));
            }
            match self.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => {
                    let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { continue };
                    let is_ours = msg.get("id").and_then(Value::as_u64) == Some(id) && (msg.get("result").is_some() || msg.get("error").is_some());
                    if is_ours {
                        if let Some(err) = msg.get("error") {
                            return CallResult::Err(rpc_error_message(err));
                        }
                        return CallResult::Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                    if msg.get("method").is_some() && msg.get("id").is_some() {
                        self.handle_server_request(&msg);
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

    fn finish(mut self) -> (Option<std::process::ExitStatus>, String) {
        // Closing stdin tells `agy acp` to exit cleanly.
        self.stdin.take();
        let deadline = Instant::now() + EXIT_GRACE;
        let status = loop {
            if self.cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
                stop(&mut self.child);
                break None;
            }
            match self.child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => break None,
            }
        };
        let stderr = self.erx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
        (status, stderr)
    }

    fn fail_with_stderr(self, name: &str, failed: &str) -> String {
        let (_, stderr) = self.finish();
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
    if let Err(e) = std::fs::create_dir_all(turn.workdir) {
        log::warn!("can't create the working folder: {}", e.kind());
    }
    let name = turn.kind.label();
    let no_thread = |e: std::io::Error| Some(format!("can't start a thread to run {name}: {e}"));
    // Start pipe readers before the child so a failed thread spawn never launches an unread process.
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
    let mut child = match crate::cli::command(turn, &[], std::path::Path::new(""), false).spawn() {
        Ok(c) => c,
        Err(e) => {
            outcome.error = Some(format!("can't start {name}: {}", e.kind()));
            return outcome;
        }
    };
    let stdin = child.stdin.take();
    hand_over(read_out, child.stdout.take());
    hand_over(read_err, child.stderr.take());
    let mut client = Client {
        child,
        stdin,
        rx,
        erx,
        next_id: 1,
        app_server: server_name(turn.app),
        wrote_text: false,
        needs_para: false,
        last_status: String::new(),
        cancel: Arc::clone(cancel),
    };
    let mut callbacks = Callbacks { on_text, on_status };
    let mut failed = String::new();
    let workdir_str = turn.workdir.to_string_lossy().into_owned();
    let servers = mcp_servers(turn);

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
                    let _ = client.finish();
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
                let _ = client.finish();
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
            "prompt": prompt_blocks(turn),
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

    let (status, stderr) = client.finish();
    if !failed.is_empty() {
        outcome.error = Some(format!("{name}: {failed}"));
    } else if let Some(s) = status
        && !s.success()
    {
        let tail = failure(&stderr);
        outcome.error = Some(if tail.is_empty() { format!("{name} exited with {s}") } else { format!("{name}: {tail}") });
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
}
