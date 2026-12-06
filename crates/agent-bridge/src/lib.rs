//! # craft-agent-bridge
//!
//! Native Model Context Protocol (MCP) server, Hermes Agent skill provider, and fast JSON-RPC
//! IPC bridge for the Storytold ArtCraft Suite (WordCraft, PdfCraft, PhotoCraft, CADCraft, etc.).
//!
//! Rather than forcing AI agents to execute slow, brittle Python wrappers or simulate mouse clicks,
//! `craft-agent-bridge` allows any agent (Hermes, Claude, Antigravity, or custom local models)
//! to connect directly over standard stdio JSON-RPC or Unix domain socket.
//!
//! Provides:
//! - Direct, sub-millisecond document/canvas operations
//! - Native Tool definitions conforming to MCP 2024-11-05
//! - Auto-generated Hermes Agent Skill markdown (`SKILL.md`) for any app in the suite
//! - Safe state inspection, rollback, and execution without graphical lag
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Standard JSON-RPC 2.0 Request received from an AI Agent or MCP Client.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: Option<serde_json::Value>,
    pub method: String,
    pub params: Option<serde_json::Value>,
}

/// Distinguishes an omitted JSON-RPC `id` (notification) from an explicit `"id": null` (request).
#[derive(Clone, Debug, Default)]
enum RequestId {
    #[default]
    Missing,
    Present(serde_json::Value),
}

impl<'de> Deserialize<'de> for RequestId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde_json::Value::deserialize(deserializer).map(Self::Present)
    }
}

#[derive(Deserialize)]
struct IncomingJsonRpcRequest {
    jsonrpc: String,
    #[serde(default)]
    id: RequestId,
    method: String,
    params: Option<serde_json::Value>,
}

/// Standard JSON-RPC 2.0 Response returned to the AI Agent.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// Description of an MCP Tool exposed natively by a Craft App.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct McpTool {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: serde_json::Value,
}

/// Core Bridge Trait implemented by any Craft App engine or document model.
pub trait AppActionHandler: Send + Sync {
    /// Returns the app's unique identifier (e.g. "wordcraft", "photocraft", "pdfcraft").
    fn app_id(&self) -> &str;

    /// Lists all tools/actions this app exposes natively to AI agents.
    fn list_tools(&self) -> Vec<McpTool>;

    /// Executes an agent action natively in memory and returns structured results.
    fn execute_action(&self, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String>;
}

/// Native Agent Server that runs over stdio (MCP standard) or socket.
pub struct AgentBridgeServer {
    app_id: String,
    tools: HashMap<String, McpTool>,
    validators: HashMap<String, Result<jsonschema::Validator, String>>,
    handler: Box<dyn AppActionHandler>,
}

impl AgentBridgeServer {
    /// Creates a new native server for an app.
    pub fn new(handler: Box<dyn AppActionHandler>) -> Self {
        let app_id = handler.app_id().to_string();
        let tools: HashMap<String, McpTool> = handler.list_tools().into_iter().map(|t| (t.name.clone(), t)).collect();
        let validators = tools
            .iter()
            .map(|(name, tool)| {
                let compiled = jsonschema::options()
                    .should_validate_formats(true)
                    .build(&tool.input_schema)
                    .map_err(|err| format!("invalid input schema for '{name}': {err}"));
                (name.clone(), compiled)
            })
            .collect();
        Self { app_id, tools, validators, handler }
    }

    /// Runs a blocking JSON-RPC 2.0 loop over buffered reader and writer streams (e.g. stdio).
    pub fn serve_stdio<R: std::io::BufRead, W: std::io::Write>(&self, reader: R, mut writer: W) -> std::io::Result<()> {
        for line in reader.lines() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(reply) = self.handle_rpc_message(trimmed) {
                writeln!(writer, "{reply}")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    fn schema_expects_object(schema: &serde_json::Value) -> bool {
        Self::schema_expects_object_inner(schema, schema, 0)
    }

    fn schema_expects_object_inner(root: &serde_json::Value, schema: &serde_json::Value, depth: usize) -> bool {
        if depth >= 8 {
            return false;
        }
        let Some(obj) = schema.as_object() else {
            return false;
        };
        if let Some(type_val) = obj.get("type") {
            if let Some(expected) = type_val.as_str() {
                return expected == "object";
            }
            if let Some(allowed) = type_val.as_array() {
                return allowed.iter().filter_map(|v| v.as_str()).any(|expected| expected == "object");
            }
            return true;
        }
        if obj.contains_key("properties") || obj.contains_key("required") {
            return true;
        }
        if let Some(ptr) = obj.get("$ref").and_then(|v| v.as_str()).and_then(|r| r.strip_prefix('#')) {
            let resolved = if ptr.is_empty() { Some(root) } else { root.pointer(ptr) };
            if let Some(target) = resolved
                && Self::schema_expects_object_inner(root, target, depth + 1)
            {
                return true;
            }
        }
        for key in ["allOf", "anyOf", "oneOf"] {
            if let Some(items) = obj.get(key).and_then(|v| v.as_array())
                && items.iter().any(|sub| Self::schema_expects_object_inner(root, sub, depth + 1))
            {
                return true;
            }
        }
        false
    }

    fn validate_tool_call(&self, tool_name: &str, arguments: &serde_json::Value) -> Option<JsonRpcError> {
        let Some(compiled) = self.validators.get(tool_name) else {
            return Some(JsonRpcError { code: -32602, message: format!("Unknown tool: {tool_name}"), data: None });
        };
        match compiled {
            Ok(validator) => {
                if let Err(err) = validator.validate(arguments) {
                    return Some(JsonRpcError { code: -32602, message: format!("Invalid arguments for tool '{tool_name}': {err}"), data: None });
                }
            }
            Err(reason) => {
                return Some(JsonRpcError { code: -32602, message: format!("Invalid arguments for tool '{tool_name}': {reason}"), data: None });
            }
        }
        None
    }

    /// Handles a single incoming line from an AI agent over stdio / JSON-RPC.
    pub fn handle_rpc_message(&self, input: &str) -> Option<String> {
        let req: IncomingJsonRpcRequest = match serde_json::from_str(input) {
            Ok(r) => r,
            Err(e) => {
                let err_resp = JsonRpcResponse {
                    jsonrpc: "2.0".into(),
                    id: None,
                    result: None,
                    error: Some(JsonRpcError { code: -32700, message: format!("Parse error: {e}"), data: None }),
                };
                return serde_json::to_string(&err_resp).ok();
            }
        };

        let _ = &req.jsonrpc;
        // JSON-RPC 2.0 notifications omit `id`: the method is still dispatched, and only the
        // response is suppressed. Explicit `"id": null` is a request and receives a response.
        let is_notification = matches!(req.id, RequestId::Missing);
        let id = match req.id {
            RequestId::Missing => None,
            RequestId::Present(val) => Some(val),
        };

        let response = match req.method.as_str() {
            "initialize" => JsonRpcResponse {
                jsonrpc: "2.0".into(),
                id,
                result: Some(serde_json::json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": format!("craft-mcp-{}", self.app_id),
                        "version": env!("CARGO_PKG_VERSION")
                    }
                })),
                error: None,
            },
            "notifications/initialized" | "notifications/cancelled" => {
                JsonRpcResponse { jsonrpc: "2.0".into(), id, result: Some(serde_json::json!({})), error: None }
            }
            "ping" => JsonRpcResponse { jsonrpc: "2.0".into(), id, result: Some(serde_json::json!({})), error: None },
            "tools/list" => {
                let tool_list: Vec<&McpTool> = self.tools.values().collect();
                JsonRpcResponse { jsonrpc: "2.0".into(), id, result: Some(serde_json::json!({ "tools": tool_list })), error: None }
            }
            "tools/call" => {
                let params = req.params.unwrap_or(serde_json::Value::Null);
                let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let arguments = match params.get("arguments") {
                    Some(args) => args.clone(),
                    None => {
                        if self.tools.get(tool_name).is_some_and(|t| Self::schema_expects_object(&t.input_schema)) {
                            serde_json::json!({})
                        } else {
                            serde_json::Value::Null
                        }
                    }
                };

                if let Some(error) = self.validate_tool_call(tool_name, &arguments) {
                    if is_notification {
                        return None;
                    }
                    let response = JsonRpcResponse { jsonrpc: "2.0".into(), id, result: None, error: Some(error) };
                    return serde_json::to_string(&response).ok();
                }

                match self.handler.execute_action(tool_name, arguments) {
                    Ok(val) => JsonRpcResponse {
                        jsonrpc: "2.0".into(),
                        id,
                        result: Some(serde_json::json!({
                            "content": [
                                {
                                    "type": "text",
                                    "text": serde_json::to_string_pretty(&val).unwrap_or_default()
                                }
                            ]
                        })),
                        error: None,
                    },
                    Err(err_msg) => JsonRpcResponse {
                        jsonrpc: "2.0".into(),
                        id,
                        result: Some(serde_json::json!({
                            "content": [
                                { "type": "text", "text": format!("Execution error: {err_msg}") }
                            ],
                            "isError": true
                        })),
                        error: None,
                    },
                }
            }
            _ => JsonRpcResponse {
                jsonrpc: "2.0".into(),
                id,
                result: None,
                error: Some(JsonRpcError { code: -32601, message: format!("Method not found: {}", req.method), data: None }),
            },
        };

        if is_notification {
            return None;
        }
        serde_json::to_string(&response).ok()
    }

    /// Generates a complete Hermes Agent Skill file (`SKILL.md`) for this app.
    pub fn generate_hermes_skill(&self) -> String {
        let app = &self.app_id;
        let mut out = String::new();
        out.push_str(
            "---
",
        );
        out.push_str(&format!(
            "name: {app}
"
        ));
        out.push_str(&format!(
            "description: \"Native MCP and JSON-RPC control for {app}\"
"
        ));
        out.push_str(
            "---

",
        );
        out.push_str(&format!(
            "# {app} Agent Skill

"
        ));
        out.push_str(
            "Direct native tools supported:

",
        );
        for tool in self.tools.values() {
            out.push_str(&format!(
                "### `{}`
{}

",
                tool.name, tool.description
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockWordCraft;
    impl AppActionHandler for MockWordCraft {
        fn app_id(&self) -> &str {
            "wordcraft"
        }
        fn list_tools(&self) -> Vec<McpTool> {
            vec![McpTool {
                name: "insert_heading".into(),
                description: "Inserts a styled heading into the active document".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {
                        "level": { "type": "integer" },
                        "text": { "type": "string" }
                    },
                    "required": ["text"]
                }),
            }]
        }
        fn execute_action(&self, tool_name: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
            if tool_name == "insert_heading" {
                let text = args.get("text").and_then(|t| t.as_str()).unwrap_or("");
                Ok(serde_json::json!({ "status": "success", "inserted": text }))
            } else {
                Err(format!("Unknown tool: {tool_name}"))
            }
        }
    }

    #[test]
    fn rpc_initialize_and_tool_call() {
        let server = AgentBridgeServer::new(Box::new(MockWordCraft));
        let init_resp = server.handle_rpc_message(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).unwrap();
        assert!(init_resp.contains("craft-mcp-wordcraft"));

        let list_resp = server.handle_rpc_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#).unwrap();
        assert!(list_resp.contains("insert_heading"));

        let call_resp = server
            .handle_rpc_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"insert_heading","arguments":{"text":"מבוא"}}}"#)
            .unwrap();
        assert!(call_resp.contains("מבוא"));
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::*;
    use std::io::Cursor;

    struct EchoHandler;

    impl AppActionHandler for EchoHandler {
        fn app_id(&self) -> &str {
            "testcraft"
        }

        fn list_tools(&self) -> Vec<McpTool> {
            vec![McpTool {
                name: "open_doc".into(),
                description: "Open a document by path".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": { "path": { "type": "string" } },
                    "required": ["path"]
                }),
            }]
        }

        fn execute_action(&self, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String> {
            Ok(serde_json::json!({ "tool": tool_name, "arguments": arguments }))
        }
    }

    #[test]
    fn mcp_tool_serializes_camel_case_input_schema() {
        let server = AgentBridgeServer::new(Box::new(EchoHandler));
        let raw = server.handle_rpc_message(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).expect("tools/list response");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        let tool = &parsed["result"]["tools"][0];
        assert!(tool.get("inputSchema").is_some(), "expected inputSchema key in {tool}");
        assert!(tool.get("input_schema").is_none(), "unexpected snake_case input_schema key");
    }

    #[test]
    fn notifications_return_none_and_ping_succeeds() {
        let server = AgentBridgeServer::new(Box::new(EchoHandler));
        assert!(
            server.handle_rpc_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none(),
            "notifications without id must not emit a response"
        );

        let null_id_raw = server.handle_rpc_message(r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#).expect("explicit null id must emit response");
        let null_id_parsed: serde_json::Value = serde_json::from_str(&null_id_raw).expect("valid json");
        assert!(null_id_parsed.get("id").is_some_and(serde_json::Value::is_null), "expected explicit null id in {null_id_parsed}");
        assert_eq!(null_id_parsed["result"], serde_json::json!({}));

        let raw = server.handle_rpc_message(r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#).expect("ping response");
        let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
        assert_eq!(parsed["id"], 7);
        assert_eq!(parsed["result"], serde_json::json!({}));
        assert!(parsed.get("error").is_none() || parsed["error"].is_null());
    }

    #[test]
    fn tools_call_validates_tool_name_required_and_typed_arguments() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingHandler(Arc<AtomicUsize>);
        impl AppActionHandler for CountingHandler {
            fn app_id(&self) -> &str {
                "testcraft"
            }

            fn list_tools(&self) -> Vec<McpTool> {
                EchoHandler.list_tools()
            }

            fn execute_action(&self, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                EchoHandler.execute_action(tool_name, arguments)
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let server = AgentBridgeServer::new(Box::new(CountingHandler(Arc::clone(&calls))));

        let unknown: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"missing_tool","arguments":{}}}"#)
                .expect("unknown tool response"),
        )
        .expect("json");
        assert_eq!(unknown["error"]["code"], -32602);

        let missing_req: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"open_doc","arguments":{}}}"#)
                .expect("missing required arg response"),
        )
        .expect("json");
        assert_eq!(missing_req["error"]["code"], -32602);

        let wrong_type: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"open_doc","arguments":{"path":123}}}"#)
                .expect("invalid type response"),
        )
        .expect("json");
        assert_eq!(wrong_type["error"]["code"], -32602);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "invalid calls must not invoke execute_action");

        let valid: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"open_doc","arguments":{"path":"doc.docx"}}}"#)
                .expect("valid tool call response"),
        )
        .expect("json");
        let valid_text = valid["result"]["content"][0]["text"].as_str().expect("text payload");
        assert!(valid_text.contains("open_doc"), "unexpected payload: {valid_text}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn serve_stdio_processes_lines_and_skips_notifications() {
        let server = AgentBridgeServer::new(Box::new(EchoHandler));
        let input = concat!(
            "\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":10,\"method\":\"ping\"}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":11,\"method\":\"tools/call\",\"params\":{\"name\":\"open_doc\",\"arguments\":{\"path\":\"a.docx\"}}}\n"
        );
        let mut out = Vec::new();
        server.serve_stdio(Cursor::new(input.as_bytes()), &mut out).expect("serve_stdio");
        let output_str = String::from_utf8(out).expect("utf8");
        let lines: Vec<&str> = output_str.lines().collect();
        assert_eq!(lines.len(), 2);
        let first: serde_json::Value = serde_json::from_str(lines[0]).expect("line 0 json");
        let second: serde_json::Value = serde_json::from_str(lines[1]).expect("line 1 json");
        assert_eq!(first["id"], 10);
        assert_eq!(second["id"], 11);
        let second_text = second["result"]["content"][0]["text"].as_str().expect("text payload");
        assert!(second_text.contains("a.docx"), "unexpected payload: {second_text}");
    }

    #[test]
    fn tools_call_validates_schema_constraints_such_as_enum_and_bounds() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct ConstrainedHandler(Arc<AtomicUsize>);
        impl AppActionHandler for ConstrainedHandler {
            fn app_id(&self) -> &str {
                "testcraft"
            }

            fn list_tools(&self) -> Vec<McpTool> {
                vec![McpTool {
                    name: "read_page".into(),
                    description: "Read a page with constrained options".into(),
                    input_schema: serde_json::json!({
                        "type": "object",
                        "properties": {
                            "mode": { "type": "string", "enum": ["read", "preview"] },
                            "page": { "type": "integer", "minimum": 1, "maximum": 100 }
                        },
                        "required": ["mode"],
                        "additionalProperties": false
                    }),
                }]
            }

            fn execute_action(&self, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({ "tool": tool_name, "arguments": arguments }))
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let server = AgentBridgeServer::new(Box::new(ConstrainedHandler(Arc::clone(&calls))));

        let bad_enum: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_page","arguments":{"mode":"write"}}}"#)
                .expect("enum error response"),
        )
        .expect("json");
        assert_eq!(bad_enum["error"]["code"], -32602);

        let bad_bounds: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(
                    r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_page","arguments":{"mode":"read","page":0}}}"#,
                )
                .expect("minimum error response"),
        )
        .expect("json");
        assert_eq!(bad_bounds["error"]["code"], -32602);

        let extra_prop: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(
                    r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_page","arguments":{"mode":"read","extra":true}}}"#,
                )
                .expect("additionalProperties error response"),
        )
        .expect("json");
        assert_eq!(extra_prop["error"]["code"], -32602);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "schema violations must not invoke execute_action");

        let ok_resp: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(
                    r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_page","arguments":{"mode":"read","page":5}}}"#,
                )
                .expect("valid response"),
        )
        .expect("json");
        assert!(ok_resp.get("error").is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn notifications_invoke_method_without_emitting_response() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct SideEffectHandler(Arc<AtomicUsize>);
        impl AppActionHandler for SideEffectHandler {
            fn app_id(&self) -> &str {
                "testcraft"
            }

            fn list_tools(&self) -> Vec<McpTool> {
                EchoHandler.list_tools()
            }

            fn execute_action(&self, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                EchoHandler.execute_action(tool_name, arguments)
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let server = AgentBridgeServer::new(Box::new(SideEffectHandler(Arc::clone(&calls))));

        // Recognized MCP notification still emits no response.
        assert!(server.handle_rpc_message(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());

        // Invalid tools/call notification fails validation without calling execute_action and emits no response.
        assert!(
            server.handle_rpc_message(r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"open_doc","arguments":{"path":123}}}"#).is_none()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Valid tools/call notification invokes execute_action while suppressing the response.
        assert!(
            server
                .handle_rpc_message(r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"open_doc","arguments":{"path":"note.md"}}}"#)
                .is_none()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn tools_call_enforces_pattern_and_ref_constraints() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct PatternHandler(Arc<AtomicUsize>);
        impl AppActionHandler for PatternHandler {
            fn app_id(&self) -> &str {
                "testcraft"
            }

            fn list_tools(&self) -> Vec<McpTool> {
                vec![McpTool {
                    name: "scoped_action".into(),
                    description: "Action constrained by pattern and $ref".into(),
                    input_schema: serde_json::json!({
                        "type": "object",
                        "$defs": {
                            "mode": { "type": "string", "pattern": "^read$" }
                        },
                        "properties": {
                            "mode": { "$ref": "#/$defs/mode" }
                        },
                        "required": ["mode"],
                        "additionalProperties": false
                    }),
                }]
            }

            fn execute_action(&self, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({ "tool": tool_name, "arguments": arguments }))
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let server = AgentBridgeServer::new(Box::new(PatternHandler(Arc::clone(&calls))));

        let bad_pattern: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(
                    r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"scoped_action","arguments":{"mode":"write"}}}"#,
                )
                .expect("pattern error response"),
        )
        .expect("json");
        assert_eq!(bad_pattern["error"]["code"], -32602);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "pattern violation must not invoke execute_action");

        let ok_pattern: serde_json::Value = serde_json::from_str(
            &server
                .handle_rpc_message(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"scoped_action","arguments":{"mode":"read"}}}"#)
                .expect("valid pattern response"),
        )
        .expect("json");
        assert!(ok_pattern.get("error").is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn tools_call_omitted_arguments_defaults_for_ref_and_allof_object_schemas() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct ComposedHandler(Arc<AtomicUsize>);
        impl AppActionHandler for ComposedHandler {
            fn app_id(&self) -> &str {
                "testcraft"
            }

            fn list_tools(&self) -> Vec<McpTool> {
                vec![
                    McpTool {
                        name: "ref_tool".into(),
                        description: "Object schema via $ref".into(),
                        input_schema: serde_json::json!({
                            "$defs": { "opts": { "type": "object", "properties": { "flag": { "type": "boolean" } } } },
                            "$ref": "#/$defs/opts"
                        }),
                    },
                    McpTool {
                        name: "allof_tool".into(),
                        description: "Object schema via allOf".into(),
                        input_schema: serde_json::json!({
                            "allOf": [{ "type": "object", "properties": { "flag": { "type": "boolean" } } }]
                        }),
                    },
                ]
            }

            fn execute_action(&self, tool_name: &str, arguments: serde_json::Value) -> Result<serde_json::Value, String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(serde_json::json!({ "tool": tool_name, "arguments": arguments }))
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let server = AgentBridgeServer::new(Box::new(ComposedHandler(Arc::clone(&calls))));
        for (id, name) in [(1, "ref_tool"), (2, "allof_tool")] {
            let resp: serde_json::Value = serde_json::from_str(
                &server
                    .handle_rpc_message(&format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}"}}}}"#))
                    .expect("json-rpc response"),
            )
            .expect("json");
            assert!(resp.get("error").is_none(), "unexpected error for {name}: {resp}");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
