//! Catalog metadata, strict tool envelopes and resources.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rmcp::RoleServer;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, ListResourcesResult, ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams,
    ReadResourceResponse, ReadResourceResult, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, ServerHandler};
use serde_json::{Value, json};

use super::{Backend, ThemecraftMcp, command_rows, fail, registry_rows};
use crate::commands::{self, describe};
use crate::live::Target;

const THEME: &str = "themecraft://theme";
const COMMAND_LIST: &str = "themecraft://commands";
const FORMAT: &str = "themecraft://format";
const SCHEMA: &str = "themecraft://schema/theme.json";

const INSTRUCTIONS: &str = "ThemeCraft theme editor. List themes with theme_list; built-ins are read-only, so start with command_run theme.new from one. Discover ids with command_list {\"compact\":true}; theme.edit takes ops (seeds first, then roles). Theme parameters are named `theme` in tools and commands. A seed edit leaves the overrides under it in place: theme.edit reports `overrides` per touched seed and `next` names the clear. Check with theme_inspect view explain and contrast (contrast: standard|high); theme.fixContrast fixes pairs. themeWorkspace.use {theme, app?, mode?} puts a theme in all Craft apps or in one app's own choice; themeWorkspace.showInApps lists a library theme in the apps' theme menus. Edit through tools, never by writing theme files. Paths are relative to the roots; agent_folders tells where. ui_* tools need the open app.";

/// Tools that only read.
const READ: &[&str] = &["agent_folders", "command_list", "theme_inspect", "theme_list", "ui_inspect", "ui_screenshot"];
/// Tools that need the open window.
const WINDOW_ONLY: &[&str] = &["control_call", "ui_inspect", "ui_screenshot"];
/// Tools that add a file or a theme and discard nothing.
const ADDITIVE: &[&str] = &["theme_export", "theme_import"];

fn annotated(mut tool: Tool) -> Tool {
    let words = tool.name.replace('_', " ");
    let mut chars = words.chars();
    let title = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
    let read = READ.contains(&tool.name.as_ref());
    let additive = ADDITIVE.contains(&tool.name.as_ref());
    tool.title = Some(title.clone());
    tool.annotations = Some(ToolAnnotations::from_raw(Some(title), Some(read), Some(!read && !additive), Some(read), Some(false)));
    Arc::make_mut(&mut tool.input_schema).insert("additionalProperties".into(), json!(false));
    tool
}

impl ThemecraftMcp {
    /// Looks up the route for a call. Under the live backend a route change sends `tool_list_changed`: the window tools
    /// are listed only while calls go to the window.
    async fn ready_with_catalog(&self, context: &RequestContext<RoleServer>) -> Result<(), String> {
        let result = self.ready().await;
        if matches!(&*self.backend, Backend::Live(_)) {
            let headless = self.headless_now();
            if self.last_headless.swap(headless, Ordering::Relaxed) != headless {
                let _ = context.peer.notify_tool_list_changed().await;
            }
        }
        result
    }
}

impl ServerHandler for ThemecraftMcp {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().enable_resources();
        let capabilities = if matches!(&*self.backend, Backend::Live(_)) { capabilities.enable_tool_list_changed() } else { capabilities };
        ServerConfig::new(capabilities.build()).with_server_info(Implementation::new("themecraft", env!("CARGO_PKG_VERSION"))).with_instructions(
            match &*self.backend {
                Backend::Live(live) => format!("{INSTRUCTIONS}{}", live.folder_note()),
                Backend::Headless(_) => INSTRUCTIONS.to_owned(),
            },
        )
    }

    async fn list_tools(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListToolsResult, McpError> {
        let headless = self.headless_now();
        let ttl_ms = if matches!(&*self.backend, Backend::Live(_)) { 0 } else { 600000 };
        let tools: Vec<_> =
            self.tool_router.list_all().into_iter().filter(|tool| !(headless && WINDOW_ONLY.contains(&tool.name.as_ref()))).map(annotated).collect();
        serde_json::from_value(json!({"resultType":"complete", "ttlMs":ttl_ms, "cacheScope":"private", "tools":tools}))
            .map_err(|e| McpError::internal_error(e.to_string(), None))
    }

    async fn call_tool(&self, request: CallToolRequestParams, context: RequestContext<RoleServer>) -> Result<CallToolResponse, McpError> {
        if let Some(tool) = self.tool_router.get(&request.name) {
            let properties = tool.input_schema.get("properties").and_then(Value::as_object);
            if let Some(args) = &request.arguments
                && let Some(key) = args.keys().find(|k| properties.is_none_or(|p| !p.contains_key(*k)))
            {
                return Err(McpError::invalid_params(format!("unknown argument `{key}` for {}", request.name), None));
            }
        }
        if let Err(error) = self.ready_with_catalog(&context).await {
            return Ok(fail(error).into());
        }
        let call = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(call).await
    }

    async fn list_resources(&self, _: Option<PaginatedRequestParams>, _: RequestContext<RoleServer>) -> Result<ListResourcesResult, McpError> {
        serde_json::from_value(json!({"resultType":"complete", "ttlMs":600000, "cacheScope":"private", "resources":[
            {"uri":THEME, "name":"theme", "title":"Current theme", "mimeType":"application/json", "description":"theme.explain of the last theme a call touched; empty before any."},
            {"uri":COMMAND_LIST, "name":"commands", "title":"Command catalog", "mimeType":"application/json", "description":"command_list: every command id, title, effect and params."},
            {"uri":FORMAT, "name":"format", "title":"Theme format", "mimeType":"application/json", "description":"format.describe: seeds, steps, roles, codes and rules."},
            {"uri":SCHEMA, "name":"schema", "title":"Theme file JSON Schema", "mimeType":"application/schema+json", "description":"JSON Schema of a theme file."}
        ]})).map_err(|e| McpError::internal_error(e.to_string(), None))
    }

    async fn read_resource(&self, request: ReadResourceRequestParams, context: RequestContext<RoleServer>) -> Result<ReadResourceResponse, McpError> {
        self.ready_with_catalog(&context).await.map_err(|e| McpError::internal_error(e, None))?;
        let value = match request.uri.as_str() {
            THEME => match self.target() {
                Some(Target::Headless(host)) => {
                    let shown = Self::on_headless(host, |host| match host.last().map(|id| id.as_str().to_owned()) {
                        Some(id) => commands::run(host, "theme.explain", &json!({ "theme": id })),
                        None => Ok(json!({})),
                    })
                    .await?;
                    shown.map_err(|e| McpError::internal_error(e.to_json().to_string(), None))?
                }
                Some(Target::Window(window)) => window
                    .call("engine.execute", json!({ "command": "theme.explain", "params": {} }))
                    .await
                    .map_err(|e| McpError::internal_error(e, None))?,
                None => json!({}),
            },
            COMMAND_LIST => Value::Array(command_rows(registry_rows(), None, true, None, false)),
            FORMAT => describe(),
            SCHEMA => craft_theme::format::schema(),
            uri => return Err(McpError::resource_not_found(format!("unknown resource `{uri}`"), None)),
        };
        let text = crate::budgets::json_text(&value).map_err(|e| McpError::internal_error(e, None))?;
        let result: ReadResourceResult = serde_json::from_value(json!({"resultType":"complete", "ttlMs":0, "cacheScope":"private", "contents":[
            {"uri":request.uri, "mimeType":"application/json", "text":text}
        ]}))
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
        Ok(result.into())
    }
}
