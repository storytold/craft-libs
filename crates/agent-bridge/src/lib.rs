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
    handler: Box<dyn AppActionHandler>,
}

impl AgentBridgeServer {
    /// Creates a new native server for an app.
    pub fn new(handler: Box<dyn AppActionHandler>) -> Self {
        let app_id = handler.app_id().to_string();
        let tools = handler.list_tools().into_iter().map(|t| (t.name.clone(), t)).collect();
        Self { app_id, tools, handler }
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

    const MAX_SCHEMA_DEPTH: usize = 64;

    fn matches_json_type(val: &serde_json::Value, expected: &str) -> bool {
        match expected {
            "string" => val.is_string(),
            "boolean" => val.is_boolean(),
            "number" => val.is_number(),
            "integer" => val.as_i64().is_some() || val.as_u64().is_some(),
            "array" => val.is_array(),
            "object" => val.is_object(),
            "null" => val.is_null(),
            _ => true,
        }
    }

    fn matches_schema_type(val: &serde_json::Value, type_spec: &serde_json::Value) -> bool {
        if let Some(expected) = type_spec.as_str() {
            return Self::matches_json_type(val, expected);
        }
        if let Some(allowed) = type_spec.as_array() {
            return allowed.iter().filter_map(|v| v.as_str()).any(|expected| Self::matches_json_type(val, expected));
        }
        true
    }

    fn validate_schema_string(s: &str, schema_obj: &serde_json::Map<String, serde_json::Value>, path: &str) -> Result<(), String> {
        let len = s.chars().count();
        if let Some(min_len) = schema_obj.get("minLength").and_then(serde_json::Value::as_u64)
            && (len as u64) < min_len
        {
            return Err(format!("{path} length {len} is less than minLength {min_len}"));
        }
        if let Some(max_len) = schema_obj.get("maxLength").and_then(serde_json::Value::as_u64)
            && (len as u64) > max_len
        {
            return Err(format!("{path} length {len} exceeds maxLength {max_len}"));
        }
        Ok(())
    }

    fn validate_schema_number(n: f64, schema_obj: &serde_json::Map<String, serde_json::Value>, path: &str) -> Result<(), String> {
        if let Some(min) = schema_obj.get("minimum").and_then(serde_json::Value::as_f64)
            && n < min
        {
            return Err(format!("{path} ({n}) is less than minimum {min}"));
        }
        if let Some(max) = schema_obj.get("maximum").and_then(serde_json::Value::as_f64)
            && n > max
        {
            return Err(format!("{path} ({n}) exceeds maximum {max}"));
        }
        if let Some(ex_min) = schema_obj.get("exclusiveMinimum").and_then(serde_json::Value::as_f64)
            && n <= ex_min
        {
            return Err(format!("{path} ({n}) must be greater than exclusiveMinimum {ex_min}"));
        }
        if let Some(ex_max) = schema_obj.get("exclusiveMaximum").and_then(serde_json::Value::as_f64)
            && n >= ex_max
        {
            return Err(format!("{path} ({n}) must be less than exclusiveMaximum {ex_max}"));
        }
        if let Some(mult) = schema_obj.get("multipleOf").and_then(serde_json::Value::as_f64)
            && mult > 0.0
            && mult.is_finite()
        {
            let ratio = n / mult;
            if !ratio.is_finite() || (ratio - ratio.round()).abs() > 1e-9 {
                return Err(format!("{path} ({n}) is not a multiple of {mult}"));
            }
        }
        Ok(())
    }

    fn validate_schema_object(
        obj: &serde_json::Map<String, serde_json::Value>,
        schema_obj: &serde_json::Map<String, serde_json::Value>,
        path: &str,
        depth: usize,
    ) -> Result<(), String> {
        if let Some(min_props) = schema_obj.get("minProperties").and_then(serde_json::Value::as_u64)
            && (obj.len() as u64) < min_props
        {
            return Err(format!("{path} has fewer than minProperties ({min_props})"));
        }
        if let Some(max_props) = schema_obj.get("maxProperties").and_then(serde_json::Value::as_u64)
            && (obj.len() as u64) > max_props
        {
            return Err(format!("{path} exceeds maxProperties ({max_props})"));
        }
        let props = schema_obj.get("properties").and_then(serde_json::Value::as_object);
        if let Some(required) = schema_obj.get("required").and_then(serde_json::Value::as_array) {
            for key in required.iter().filter_map(serde_json::Value::as_str) {
                match obj.get(key) {
                    None => return Err(format!("missing required property '{path}.{key}'")),
                    Some(v) if v.is_null() => {
                        let allows_null = props
                            .and_then(|map| map.get(key))
                            .is_some_and(|prop_schema| Self::validate_schema(v, prop_schema, &format!("{path}.{key}"), depth + 1).is_ok());
                        if !allows_null {
                            return Err(format!("required property '{path}.{key}' cannot be null"));
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        for (key, prop_val) in obj {
            let child_path = format!("{path}.{key}");
            if let Some(prop_schema) = props.and_then(|map| map.get(key)) {
                Self::validate_schema(prop_val, prop_schema, &child_path, depth + 1)?;
            } else if let Some(add_props) = schema_obj.get("additionalProperties") {
                match add_props {
                    serde_json::Value::Bool(false) => {
                        return Err(format!("unexpected additional property '{child_path}'"));
                    }
                    serde_json::Value::Object(_) => {
                        Self::validate_schema(prop_val, add_props, &child_path, depth + 1)?;
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn validate_schema_array(
        arr: &[serde_json::Value],
        schema_obj: &serde_json::Map<String, serde_json::Value>,
        path: &str,
        depth: usize,
    ) -> Result<(), String> {
        if let Some(min_items) = schema_obj.get("minItems").and_then(serde_json::Value::as_u64)
            && (arr.len() as u64) < min_items
        {
            return Err(format!("{path} has {} items, fewer than minItems {min_items}", arr.len()));
        }
        if let Some(max_items) = schema_obj.get("maxItems").and_then(serde_json::Value::as_u64)
            && (arr.len() as u64) > max_items
        {
            return Err(format!("{path} has {} items, exceeding maxItems {max_items}", arr.len()));
        }
        if schema_obj.get("uniqueItems").and_then(serde_json::Value::as_bool) == Some(true) {
            for i in 0..arr.len() {
                for j in (i + 1)..arr.len() {
                    if arr.get(i) == arr.get(j) {
                        return Err(format!("{path} elements at indices {i} and {j} are not unique"));
                    }
                }
            }
        }
        if let Some(items) = schema_obj.get("items") {
            match items {
                serde_json::Value::Array(tuple_schemas) => {
                    for (idx, (item, item_schema)) in arr.iter().zip(tuple_schemas.iter()).enumerate() {
                        Self::validate_schema(item, item_schema, &format!("{path}[{idx}]"), depth + 1)?;
                    }
                }
                _ => {
                    for (idx, item) in arr.iter().enumerate() {
                        Self::validate_schema(item, items, &format!("{path}[{idx}]"), depth + 1)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_schema(val: &serde_json::Value, schema: &serde_json::Value, path: &str, depth: usize) -> Result<(), String> {
        if depth > Self::MAX_SCHEMA_DEPTH {
            return Err(format!("schema recursion depth exceeded at {path}"));
        }
        match schema {
            serde_json::Value::Bool(true) => return Ok(()),
            serde_json::Value::Bool(false) => return Err(format!("{path} disallowed by false schema")),
            serde_json::Value::Object(_) => {}
            _ => return Ok(()),
        }
        let Some(schema_obj) = schema.as_object() else {
            return Ok(());
        };
        if let Some(type_spec) = schema_obj.get("type")
            && !Self::matches_schema_type(val, type_spec)
        {
            return Err(format!("invalid type at {path}: expected {type_spec}"));
        }
        if let Some(enum_vals) = schema_obj.get("enum").and_then(serde_json::Value::as_array)
            && !enum_vals.iter().any(|candidate| candidate == val)
        {
            return Err(format!("{path} must match one of the allowed enum values"));
        }
        if let Some(const_val) = schema_obj.get("const")
            && val != const_val
        {
            return Err(format!("{path} must equal constant value {const_val}"));
        }
        if let Some(s) = val.as_str() {
            Self::validate_schema_string(s, schema_obj, path)?;
        }
        if let Some(n) = val.as_f64() {
            Self::validate_schema_number(n, schema_obj, path)?;
        }
        if let Some(obj) = val.as_object() {
            Self::validate_schema_object(obj, schema_obj, path, depth)?;
        }
        if let Some(arr) = val.as_array() {
            Self::validate_schema_array(arr, schema_obj, path, depth)?;
        }
        if let Some(all_of) = schema_obj.get("allOf").and_then(serde_json::Value::as_array) {
            for sub in all_of {
                Self::validate_schema(val, sub, path, depth + 1)?;
            }
        }
        if let Some(any_of) = schema_obj.get("anyOf").and_then(serde_json::Value::as_array)
            && !any_of.iter().any(|sub| Self::validate_schema(val, sub, path, depth + 1).is_ok())
        {
            return Err(format!("{path} failed all anyOf schema branches"));
        }
        if let Some(one_of) = schema_obj.get("oneOf").and_then(serde_json::Value::as_array) {
            let matches = one_of.iter().filter(|sub| Self::validate_schema(val, sub, path, depth + 1).is_ok()).count();
            if matches != 1 {
                return Err(format!("{path} must match exactly one oneOf branch (matched {matches})"));
            }
        }
        if let Some(not_schema) = schema_obj.get("not")
            && Self::validate_schema(val, not_schema, path, depth + 1).is_ok()
        {
            return Err(format!("{path} matched forbidden not schema"));
        }
        Ok(())
    }

    fn schema_expects_object(schema: &serde_json::Value) -> bool {
        let Some(obj) = schema.as_object() else {
            return false;
        };
        if let Some(type_val) = obj.get("type") {
            return Self::matches_schema_type(&serde_json::Value::Object(serde_json::Map::new()), type_val);
        }
        obj.contains_key("properties") || obj.contains_key("required")
    }

    fn validate_tool_call(&self, tool_name: &str, arguments: &serde_json::Value) -> Option<JsonRpcError> {
        let Some(tool) = self.tools.get(tool_name) else {
            return Some(JsonRpcError { code: -32602, message: format!("Unknown tool: {tool_name}"), data: None });
        };
        if let Err(reason) = Self::validate_schema(arguments, &tool.input_schema, "arguments", 0) {
            return Some(JsonRpcError { code: -32602, message: format!("Invalid arguments for tool '{tool_name}': {reason}"), data: None });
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
}
