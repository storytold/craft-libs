//! The MCP server (rmcp) over the command layer. Tool names use `snake_case` (dots are not valid in every client's
//! tool-name grammar). Theme work goes through `command_run` and `command_batch`; the tools that carry a file path
//! (`theme_import`, `theme_export`) are the only ones that touch files, inside the automation roots.

mod conventions;
mod transport;
mod window;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use craft_theme::{ThemeDef, ThemeId};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock as Content};
use rmcp::{ErrorData as McpError, tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::budgets::{MAX_BATCH_STEPS, json_text};
use crate::commands::{self, COMMANDS};
use crate::error::{Code, CommandError};
use crate::headless::Headless;
use crate::host::{Committed, Host, Listed, Loaded, SessionInfo};
use crate::live::{Live, LiveConfig, Target};
use crate::ops::contrast_code;
use crate::plan::Planned;

/// Why a served session ended.
#[derive(Debug)]
pub enum ServeError {
    /// Reading or writing the stream failed, or a request was over the limit.
    Io(String),
    /// The MCP session itself failed.
    Other(String),
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServeError::Io(message) | ServeError::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for ServeError {}

/// Where tools run.
pub enum Backend {
    /// The theme library folder, without the app.
    Headless(Arc<Mutex<Headless>>),
    /// The open ThemeCraft window when the person lets agents use it, else a headless session; found again before each
    /// call.
    Live(Arc<Live>),
}

/// The server: tools over one [`Backend`].
#[derive(Clone)]
pub struct ThemecraftMcp {
    backend: Arc<Backend>,
    /// Whether the last tool list was the headless one, so a route change sends `tool_list_changed` once.
    last_headless: Arc<AtomicBool>,
    tool_router: ToolRouter<Self>,
}

// ---------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------

/// What `theme_inspect` shows.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum View {
    /// The theme file as written.
    File,
    /// Each role's value, source and pairs; each seed's colour and overrides (default).
    #[default]
    Explain,
    /// The failing contrast pairs.
    Contrast,
    /// The changes since the base theme.
    Changes,
    /// The file's errors and the failing pairs of the theme and every app, in both contrasts.
    Check,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InspectParams {
    /// Theme id from `theme_list`.
    #[serde(default)]
    theme: Option<String>,
    /// What to show (default `explain`).
    #[serde(default)]
    view: View,
    /// Contrast level of the `explain` and `contrast` views (default `standard`); the other views ignore it.
    #[serde(default)]
    contrast: Option<ContrastChoice>,
    /// App id for the `explain` and `contrast` views. `explain` defaults to the theme itself; `contrast` to the theme
    /// and every app section.
    #[serde(default)]
    app: Option<String>,
    /// Role path prefix for the `explain` view (default every role).
    #[serde(default)]
    role: Option<String>,
}

/// The contrast levels, as `contrast_code` spells them.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ContrastChoice {
    /// Standard contrast.
    Standard,
    /// High contrast.
    High,
}

impl ContrastChoice {
    fn code(self) -> &'static str {
        contrast_code(match self {
            Self::Standard => craft_theme::Contrast::Standard,
            Self::High => craft_theme::Contrast::High,
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ImportParams {
    /// Theme file beneath the read roots: relative (searched in launch order) or absolute.
    path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExportParams {
    /// Theme id from `theme_list`.
    theme: String,
    /// File beneath the write root: relative or absolute, named `<name>.crafttheme` (a path with no extension gets `.crafttheme`). An existing file is refused (`exists`) unless `replace`.
    path: String,
    /// Overwrite an existing file (default false).
    #[serde(default)]
    replace: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListParams {
    /// Only the command with this exact id.
    #[serde(default)]
    id: Option<String>,
    /// Return only id, title, effect and enabled for each command.
    #[serde(default)]
    compact: Option<bool>,
    /// Only commands whose id or title contains this text (case-insensitive).
    #[serde(default)]
    filter: Option<String>,
    /// Only commands that can run through `command_run` now.
    #[serde(default)]
    enabled_only: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunParams {
    /// Command id, e.g. `theme.edit` (see `command_list`).
    id: String,
    /// Command parameters as a JSON object (see `command_list` with this id for the `params` doc).
    #[serde(default)]
    params: Option<Value>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BatchParams {
    /// Commands to run in order: `[{"id": "theme.new", "params": {...}}, ...]`, at most 256.
    steps: Vec<RunParams>,
    /// Stop at the first failing step (default true).
    #[serde(default)]
    stop_on_error: Option<bool>,
}

// ---------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------

fn ok_json(value: &Value) -> CallToolResult {
    match json_text(value) {
        Ok(text) => CallToolResult::success(vec![Content::text(text)]),
        Err(error) => fail(format!("{error}; operation may have completed")),
    }
}

fn fail(text: impl fmt::Display) -> CallToolResult {
    CallToolResult::error(vec![Content::text(text.to_string())])
}

/// A command refusal as the tool result: `{error, next?, detail?}` with `isError`.
fn refused(error: &CommandError) -> CallToolResult {
    fail(error.to_json())
}

/// The tool that carries the paths of a command that takes one.
fn path_tool(id: &str) -> Option<&'static str> {
    match id {
        "theme.exportTheme" => Some("theme_export"),
        "library.import" => Some("theme_import"),
        _ => None,
    }
}

/// The registry as rows, before any filter: `{id, title, effect, params}`.
fn registry_rows() -> Vec<Value> {
    COMMANDS.iter().map(commands::list_entry).collect()
}

/// The command rows `command_list` and the commands resource show: `{id, title, effect, enabled, params?, use?}`,
/// from the registry or the window's own rows. A command that takes a path is not enabled for `command_run`; `use`
/// names its tool.
fn command_rows(rows: Vec<Value>, id: Option<&str>, compact: bool, filter: Option<&str>, enabled_only: bool) -> Vec<Value> {
    rows.into_iter()
        .map(|mut row| {
            let tool = row["id"].as_str().and_then(path_tool);
            if let Some(tool) = tool {
                row["enabled"] = json!(false);
                row["use"] = json!(tool);
            } else if row.get("enabled").is_none() {
                row["enabled"] = json!(true);
            }
            if compact {
                row.as_object_mut().map(|row| row.remove("params"));
            }
            row
        })
        .filter(|row| {
            id.is_none_or(|id| row["id"] == id)
                && filter.is_none_or(|filter| commands::entry_matches(row, filter))
                && (!enabled_only || row["enabled"] == true)
        })
        .collect()
}

/// The headless host as `command_run` and `command_batch` see it: the commands that take a path refuse with
/// `use-tool`, so files only move through the tools that carry confined paths.
struct Gated<'a>(&'a mut Headless);

impl Host for Gated<'_> {
    fn info(&self) -> SessionInfo {
        self.0.info()
    }
    fn shown(&self) -> Option<ThemeId> {
        self.0.shown()
    }
    fn list(&mut self) -> Result<Vec<Listed>, CommandError> {
        self.0.list()
    }
    fn load(&mut self, id: &ThemeId) -> Result<Loaded, CommandError> {
        self.0.load(id)
    }
    fn commit(&mut self, loaded: &Loaded, planned: &Planned) -> Result<Committed, CommandError> {
        self.0.commit(loaded, planned)
    }
    fn create(&mut self, theme: ThemeDef) -> Result<ThemeId, CommandError> {
        self.0.create(theme)
    }
    fn import(&mut self, path: &Path, _as_copy: bool) -> Result<ThemeId, CommandError> {
        Err(CommandError::new(Code::UseTool).next("theme_import").detail(path.display().to_string()))
    }
    fn export(&mut self, id: &ThemeId, _path: &Path, _replace: bool) -> Result<PathBuf, CommandError> {
        Err(CommandError::new(Code::UseTool).next("theme_export").detail(id.to_string()))
    }
    fn selection(&mut self) -> Result<craft_theme_store::Accepted, CommandError> {
        self.0.selection()
    }
    fn use_theme(&mut self, scope: craft_theme_store::Scope, change: craft_theme_store::SelectionChange) -> Result<(), CommandError> {
        self.0.use_theme(scope, change)
    }
    fn show_in_apps(&mut self, id: &ThemeId, shown: bool) -> Result<(), CommandError> {
        self.0.show_in_apps(id, shown)
    }
    fn delete(&mut self, id: &ThemeId) -> Result<bool, CommandError> {
        self.0.delete(id)
    }
}

/// `{read_folder, write_folder}`, the shape every Craft app's `agent_folders` answers: the first read root and the
/// write root, or `null`.
fn folders_answer(info: &SessionInfo) -> Value {
    let path = |roots: &[PathBuf]| roots.first().map(|root| root.display().to_string());
    json!({ "read_folder": path(&info.read_roots), "write_folder": path(&info.write_roots) })
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

impl ThemecraftMcp {
    /// A server on a headless session.
    pub fn headless(host: Headless) -> Self {
        Self::with_backend(Backend::Headless(Arc::new(Mutex::new(host))))
    }

    /// A server that uses the open ThemeCraft window while agents may and it runs, and a headless session otherwise.
    pub fn live(config: LiveConfig) -> Self {
        Self::with_backend(Backend::Live(Arc::new(Live::new(config))))
    }

    /// A server on `backend`.
    pub fn with_backend(backend: Backend) -> Self {
        ThemecraftMcp { backend: Arc::new(backend), last_headless: Arc::new(AtomicBool::new(true)), tool_router: Self::tool_router() }
    }

    /// Serves MCP over stdin and stdout until the client disconnects.
    pub async fn serve_stdio(self) -> Result<(), ServeError> {
        self.serve_io(tokio::io::stdin(), tokio::io::stdout()).await
    }

    /// Where calls go now: the backend's session, or the live lookup's last choice.
    fn target(&self) -> Option<Target> {
        match &*self.backend {
            Backend::Headless(host) => Some(Target::Headless(Arc::clone(host))),
            Backend::Live(live) => live.current(),
        }
    }

    /// Whether the window tools are unavailable now. Before the first lookup a live server lists them.
    fn headless_now(&self) -> bool {
        match &*self.backend {
            Backend::Headless(_) => true,
            Backend::Live(live) => matches!(live.current(), Some(Target::Headless(_))),
        }
    }

    /// Under the live backend, finds the window (or applies the closed-app choice) before a call; the error is the call's
    /// result. Other backends are always ready.
    async fn ready(&self) -> Result<(), String> {
        match &*self.backend {
            Backend::Live(live) => live.resolve().await,
            Backend::Headless(_) => Ok(()),
        }
    }

    /// Runs `f` on a session on a blocking thread.
    async fn on_headless<T: Send + 'static>(host: Arc<Mutex<Headless>>, f: impl FnOnce(&mut Headless) -> T + Send + 'static) -> Result<T, McpError> {
        tokio::task::spawn_blocking(move || {
            // A panicking command leaves the library files as they were, so a poisoned lock is still usable.
            let mut guard = host.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut guard)
        })
        .await
        .map_err(|e| McpError::internal_error(format!("task failed: {e}"), None))
    }

    /// One command on the current route. `gated` refuses the commands that take a path (`use-tool`): `command_run` and
    /// `command_batch` are gated, the tools that carry a path are not. On the window route the path is the window's to
    /// confine, as for every Craft app.
    async fn run_command(&self, id: String, params: Value, gated: bool) -> Result<CallToolResult, McpError> {
        match self.target() {
            Some(Target::Headless(host)) => Ok(match Self::on_headless(host, move |host| run_gated(host, &id, &params, gated)).await? {
                Ok(value) => ok_json(&value),
                Err(error) => refused(&error),
            }),
            Some(Target::Window(window)) => Ok(window::command(&window, &id, params, gated).await),
            None => Ok(fail("no session")),
        }
    }

    /// The window tool `name` on the open window, or why there is none.
    fn window_for(&self, name: &str) -> Result<Arc<crate::bridge::Bridge>, CallToolResult> {
        match self.target() {
            Some(Target::Window(window)) => Ok(window),
            _ => Err(fail(format!(
                "`{name}` needs the ThemeCraft window, and this MCP session is headless. Open ThemeCraft with agents allowed, then restart this MCP session."
            ))),
        }
    }
}

fn run_gated(host: &mut Headless, id: &str, params: &Value, gated: bool) -> Result<Value, CommandError> {
    if gated { commands::run(&mut Gated(host), id, params) } else { commands::run(host, id, params) }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScreenshotParams {
    /// Downscale the screenshot to this longest side (maximum 2048); omit or 0 keeps the size.
    #[serde(default)]
    max_side: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ControlParams {
    /// The control method, e.g. `ui.inspect`.
    method: String,
    /// The method's params as a JSON object.
    #[serde(default)]
    params: Option<Value>,
}

#[tool_router]
impl ThemecraftMcp {
    #[tool(
        description = "Where this app opens and saves theme files for agents. Put theme files to import in read_folder (or a folder below it) and find exports in write_folder. null means no such folder is granted. Paths passed to other tools may be relative to these folders."
    )]
    async fn agent_folders(&self) -> Result<CallToolResult, McpError> {
        match self.target() {
            Some(Target::Headless(host)) => Ok(ok_json(&Self::on_headless(host, |host| folders_answer(&host.info())).await?)),
            Some(Target::Window(_)) => {
                let Backend::Live(live) = &*self.backend else { return Ok(fail("no session")) };
                Ok(match live.window_folders().await {
                    Ok(folders) => ok_json(&craft_control::agents::folders_answer(&folders)),
                    Err(error) => fail(error),
                })
            }
            None => Ok(fail("no session")),
        }
    }

    #[tool(
        description = "List the built-in themes and, when the library is granted, the library themes: id, name, origin, basedOn, variants, version, issues."
    )]
    async fn theme_list(&self) -> Result<CallToolResult, McpError> {
        self.run_command("library.list".into(), json!({}), false).await
    }

    #[tool(
        description = "Show a theme: view `explain` (default; every role's value, source and pairs, every seed's colour and overrides), `contrast` (failing pairs), `changes` (since its base theme), `check` (file errors and every failing pair, same shape as `contrast`) or `file` (the file as written). `app` and `role` apply to `explain` and `contrast` as in theme.explain."
    )]
    async fn theme_inspect(&self, Parameters(p): Parameters<InspectParams>) -> Result<CallToolResult, McpError> {
        let command = match p.view {
            View::File => "theme.show",
            View::Explain => "theme.explain",
            View::Contrast => "theme.contrast",
            View::Changes => "theme.changes",
            View::Check => "theme.check",
        };
        let mut params = json!({ "theme": p.theme });
        if let Some(contrast) = p.contrast.filter(|_| matches!(p.view, View::Explain | View::Contrast)) {
            params["contrast"] = json!(contrast.code());
        }
        if let Some(app) = p.app.filter(|_| matches!(p.view, View::Explain | View::Contrast)) {
            params["app"] = json!(app);
        }
        if let Some(role) = p.role.filter(|_| matches!(p.view, View::Explain)) {
            params["role"] = json!(role);
        }
        self.run_command(command.into(), params, false).await
    }

    #[tool(
        description = "Add a theme file (`.crafttheme` or `.json`) from the read roots to the theme library (as a copy with a free id). Needs the library grant."
    )]
    async fn theme_import(&self, Parameters(p): Parameters<ImportParams>) -> Result<CallToolResult, McpError> {
        self.run_command("library.import".into(), json!({ "path": p.path }), false).await
    }

    #[tool(description = "Write a theme as a `.crafttheme` file in the write root. An existing file is refused (`exists`) unless `replace` is true.")]
    async fn theme_export(&self, Parameters(p): Parameters<ExportParams>) -> Result<CallToolResult, McpError> {
        self.run_command("theme.exportTheme".into(), json!({ "theme": p.theme, "path": p.path, "replace": p.replace }), false).await
    }

    #[tool(
        description = "Discover commands with {\"compact\": true} for rows with id, title, effect and enabled. Pass {\"id\": \"theme.edit\"} for one command's full row with its params. Returns a bare JSON array. A command that takes a path is not enabled here; its row names the tool in `use`."
    )]
    async fn command_list(&self, Parameters(p): Parameters<ListParams>) -> Result<CallToolResult, McpError> {
        let rows = match self.target() {
            Some(Target::Window(window)) => match window::command_rows(&window).await {
                Ok(rows) => rows,
                Err(error) => return Ok(fail(error)),
            },
            _ => registry_rows(),
        };
        let rows = command_rows(rows, p.id.as_deref(), p.compact.unwrap_or(false), p.filter.as_deref(), p.enabled_only.unwrap_or(false));
        Ok(ok_json(&Value::Array(rows)))
    }

    #[tool(
        description = "Run one command by id with JSON params (see command_list). Returns the command's JSON result; a refusal is {error, next?, detail?} with isError. Each theme.edit saves the library file at once; in the open window it is also one undo step."
    )]
    async fn command_run(&self, Parameters(p): Parameters<RunParams>) -> Result<CallToolResult, McpError> {
        self.run_command(p.id, p.params.unwrap_or_else(|| json!({})), true).await
    }

    #[tool(
        description = "Run several commands in one call, in order. Returns {completed, failed, results:[{id, result|error}]}; stops at the first error unless stop_on_error is false. Not a transaction: earlier steps stay applied."
    )]
    async fn command_batch(&self, Parameters(p): Parameters<BatchParams>) -> Result<CallToolResult, McpError> {
        if p.steps.len() > MAX_BATCH_STEPS {
            return Ok(refused(&CommandError::invalid("steps").next("command_batch")));
        }
        let stop = p.stop_on_error.unwrap_or(true);
        let steps: Vec<(String, Value)> = p.steps.into_iter().map(|step| (step.id, step.params.unwrap_or_else(|| json!({})))).collect();
        match self.target() {
            Some(Target::Headless(host)) => {
                let out = Self::on_headless(host, move |host| {
                    commands::run_batch(&mut Gated(host), steps.iter().map(|(id, params)| (id.as_str(), params)), stop)
                })
                .await?;
                Ok(ok_json(&out))
            }
            Some(Target::Window(window)) => Ok(window::batch(&window, steps, stop).await),
            None => Ok(fail("no session")),
        }
    }

    #[tool(description = "Window route: the shown theme, mode, scope and open dialogs of the ThemeCraft window.")]
    async fn ui_inspect(&self) -> Result<CallToolResult, McpError> {
        match self.window_for("ui_inspect") {
            Ok(window) => Ok(window::command_call(&window, "ui.inspect", json!({})).await),
            Err(refusal) => Ok(refusal),
        }
    }

    #[tool(description = "Window route: a PNG screenshot of the ThemeCraft window, to see the preview. max_side (at most 2048) scales it down.")]
    async fn ui_screenshot(&self, Parameters(p): Parameters<ScreenshotParams>) -> Result<CallToolResult, McpError> {
        match self.window_for("ui_screenshot") {
            Ok(window) => Ok(window::screenshot(&window, p.max_side).await),
            Err(refusal) => Ok(refusal),
        }
    }

    #[tool(description = "Window route: call any control method of the ThemeCraft window with raw params.")]
    async fn control_call(&self, Parameters(p): Parameters<ControlParams>) -> Result<CallToolResult, McpError> {
        match self.window_for("control_call") {
            Ok(window) => Ok(window::command_call(&window, &p.method, p.params.unwrap_or_else(|| json!({}))).await),
            Err(refusal) => Ok(refusal),
        }
    }
}
