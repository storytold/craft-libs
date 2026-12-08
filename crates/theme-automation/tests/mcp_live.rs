//! The live route: the MCP server finds the open window through its connection file before each call, goes to it,
//! and falls back to a headless session by the closed-app choice. The window is a fake control server on a free
//! loopback port with a small method table.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use base64::Engine as _;
use craft_automation::security::{AuthStep, ServerHandshake, generate_token};
use craft_control::agents::{Connection, TOKEN_FILE, WhenAppClosed, probe, write_connection};
use craft_theme_automation::ThemecraftMcp;
use craft_theme_automation::live::LiveConfig;
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Value, json};
use tempfile::TempDir;

#[derive(Clone, Default)]
struct Client;

impl ClientHandler for Client {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

type Running = RunningService<RoleClient, Client>;

async fn connect(server: ThemecraftMcp) -> Running {
    let (s, c) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(s).await {
            let _ = running.waiting().await;
        }
    });
    Client.serve(c).await.expect("client init")
}

async fn call(client: &Running, name: &str, args: Value) -> CallToolResult {
    let mut request = CallToolRequestParams::new(name.to_owned());
    if let Value::Object(map) = args {
        request = request.with_arguments(map);
    }
    client.call_tool(request).await.expect("call_tool transport")
}

fn text(result: &CallToolResult) -> String {
    result.content.iter().filter_map(|c| c.as_text()).map(|t| t.text.clone()).collect::<Vec<_>>().join("\n")
}

fn json_of(result: &CallToolResult) -> Value {
    serde_json::from_str(&text(result)).unwrap_or_else(|e| panic!("not JSON ({e}): {}", text(result)))
}

async fn tool_names(client: &Running) -> Vec<String> {
    client.list_all_tools().await.unwrap().iter().map(|t| t.name.to_string()).collect()
}

fn has_window_tools(names: &[String]) -> bool {
    ["ui_inspect", "ui_screenshot", "control_call"].iter().all(|tool| names.iter().any(|n| n == tool))
}

fn has_no_window_tools(names: &[String]) -> bool {
    !names.iter().any(|n| n.starts_with("ui_") || n == "control_call")
}

/// A 4x4 PNG, as the window's screenshot reply carries it.
fn tiny_png() -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 4, 4);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&[200u8; 4 * 4 * 4]).unwrap();
    bytes
}

/// A window as `mcp` sees it: a control server on a free port with a fresh token, its connection file published in
/// `dir`. `engine.execute` answers with what it was asked and counts the calls. [`FakeWindow::quit`] stops it.
struct FakeWindow {
    port: u16,
    stop: Arc<AtomicBool>,
    executed: Arc<AtomicUsize>,
}

fn fake_window(dir: &Path) -> FakeWindow {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = generate_token().unwrap();
    let token_file = dir.join(TOKEN_FILE);
    std::fs::write(&token_file, &token).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&token_file, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    write_connection(dir, &Connection::new(port, token_file, "ThemeCraft test")).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let executed = Arc::new(AtomicUsize::new(0));
    let (stopped, count) = (stop.clone(), executed.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            let (token, count) = (token.clone(), count.clone());
            std::thread::spawn(move || {
                let mut out = stream.try_clone().unwrap();
                let mut handshake = ServerHandshake::new();
                let mut authenticated = false;
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    if !authenticated {
                        let (reply, step) = handshake.reply(&line, &token);
                        authenticated = step == AuthStep::Authenticated;
                        if writeln!(out, "{reply}").is_err() || step == AuthStep::Rejected {
                            break;
                        }
                        continue;
                    }
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let id = request["id"].clone();
                    let reply = match request["method"].as_str().unwrap_or("") {
                        "engine.execute" => {
                            count.fetch_add(1, Ordering::SeqCst);
                            if request["params"]["command"] == "theme.broken" {
                                json!({"id": id, "ok": false, "error": {"error": "not-found", "detail": "gone", "next": "theme.new"}})
                            } else {
                                json!({"id": id, "ok": true, "result": {"ran": request["params"]}})
                            }
                        }
                        "engine.commands" => json!({"id": id, "ok": true, "result": [
                            {"id": "theme.edit", "title": "Edit", "effect": "write", "enabled": true},
                            {"id": "library.import", "title": "Import", "effect": "path", "enabled": true}
                        ]}),
                        "ui.inspect" => json!({"id": id, "ok": true, "result": {"shown": "window"}}),
                        "ui.screenshot" => {
                            let encoded = base64::engine::general_purpose::STANDARD.encode(tiny_png());
                            json!({"id": id, "ok": true, "result": {"base64": encoded, "mime": "image/png", "width": 4, "height": 4}})
                        }
                        m => json!({"id": id, "ok": false, "error": format!("unexpected {m}")}),
                    };
                    if writeln!(out, "{reply}").is_err() {
                        break;
                    }
                }
            });
        }
    });
    FakeWindow { port, stop, executed }
}

impl FakeWindow {
    /// The window quits: its port stops accepting.
    fn quit(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(("127.0.0.1", self.port));
        while probe(self.port, Duration::from_millis(200)) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// A configuration that ignores this machine's Documents folder.
fn live(dir: &Path, when_closed: Option<WhenAppClosed>) -> LiveConfig {
    let mut config = LiveConfig::new(dir.to_path_buf());
    config.when_closed = when_closed;
    config.default_folder = None;
    config.launch_timeout = Duration::from_secs(5);
    config
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_go_to_the_open_window_and_the_window_tools_are_listed() {
    let dir = TempDir::new().unwrap();
    let window = fake_window(dir.path());
    let client = connect(ThemecraftMcp::live(live(dir.path(), Some(WhenAppClosed::Error)))).await;
    assert!(has_window_tools(&tool_names(&client).await));

    let run = call(&client, "command_run", json!({"id": "theme.edit", "params": {"theme": "mine"}})).await;
    assert_eq!(json_of(&run)["ran"], json!({"command": "theme.edit", "params": {"theme": "mine"}}));
    let batch =
        json_of(&call(&client, "command_batch", json!({"steps": [{"id": "theme.edit"}, {"id": "theme.broken"}, {"id": "theme.edit"}]})).await);
    assert_eq!((batch["completed"].clone(), batch["failed"].clone()), (json!(1), json!(1)));
    assert_eq!(batch["results"][1]["error"], json!({"error": "not-found", "detail": "gone", "next": "theme.new"}));
    // A refusal on its own carries the same code, detail and next as headless gives.
    let broken = call(&client, "command_run", json!({"id": "theme.broken"})).await;
    assert_eq!(broken.is_error, Some(true));
    assert_eq!(json_of(&broken), json!({"error": "not-found", "detail": "gone", "next": "theme.new"}));

    // The commands that take a path are not run through command_run, in the window as headless.
    let before = window.executed.load(Ordering::SeqCst);
    let refused = call(&client, "command_run", json!({"id": "library.import", "params": {"path": "x.json"}})).await;
    assert_eq!(refused.is_error, Some(true));
    assert_eq!(json_of(&refused)["error"], "use-tool");
    assert_eq!(window.executed.load(Ordering::SeqCst), before);
    let rows = json_of(&call(&client, "command_list", json!({"compact": true})).await);
    let import = rows.as_array().unwrap().iter().find(|row| row["id"] == "library.import").unwrap();
    assert_eq!((import["enabled"].clone(), import["use"].clone()), (json!(false), json!("theme_import")));

    assert_eq!(json_of(&call(&client, "ui_inspect", json!({})).await)["shown"], "window");
    let shot = call(&client, "ui_screenshot", json!({"max_side": 2})).await;
    assert_eq!(shot.is_error, Some(false), "{}", text(&shot));
    assert!(shot.content.iter().any(|c| c.as_image().is_some()));
    assert_eq!(json_of(&call(&client, "control_call", json!({"method": "ui.inspect"})).await)["shown"], "window");
    client.cancel().await.unwrap();
    window.quit();
}

#[tokio::test(flavor = "multi_thread")]
async fn consent_off_serves_a_headless_session_on_the_command_roots() {
    let dir = TempDir::new().unwrap();
    let read = TempDir::new().unwrap();
    // Allow Agent Control off: the window publishes no connection file, so the closed-app choice does not apply and
    // the command roots serve a headless session that says why.
    std::fs::write(dir.path().join("config.toml"), "[agents]\nallowAgentControl = false\n").unwrap();
    let mut config = live(dir.path(), Some(WhenAppClosed::Launch));
    config.read_roots = vec![read.path().to_path_buf()];
    let client = connect(ThemecraftMcp::live(config)).await;
    let folders = json_of(&call(&client, "agent_folders", json!({})).await);
    assert_eq!(folders["read_folder"], json!(read.path().to_string_lossy()));
    assert_eq!(folders["write_folder"], Value::Null);
    assert!(has_no_window_tools(&tool_names(&client).await));
    assert_eq!(call(&client, "ui_inspect", json!({})).await.is_error, Some(true));
    let info = json_of(&call(&client, "command_run", json!({"id": "session.info"})).await);
    assert_eq!((info["route"].clone(), info["reason"].clone()), (json!("headless"), json!("headless: window refuses agents")));
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn no_window_and_agents_accepted_says_no_window() {
    let dir = TempDir::new().unwrap();
    let read = TempDir::new().unwrap();
    let mut config = live(dir.path(), Some(WhenAppClosed::Headless));
    config.read_roots = vec![read.path().to_path_buf()];
    let client = connect(ThemecraftMcp::live(config)).await;
    let info = json_of(&call(&client, "command_run", json!({"id": "session.info"})).await);
    assert_eq!(info["reason"], json!("headless: no window"));
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_instructions_name_the_window_folder_and_the_roots_that_do_not_apply() {
    let dir = TempDir::new().unwrap();
    std::fs::write(dir.path().join("config.toml"), "[agents]\nreadRoot = \"/themes/in\"\nwriteRoot = \"/themes/out\"\n").unwrap();
    let client = connect(ThemecraftMcp::live(live(dir.path(), Some(WhenAppClosed::Error)))).await;
    let instructions = client.peer_info().and_then(|info| info.instructions.clone()).unwrap_or_default();
    assert!(
        instructions.contains("/themes/in") && instructions.contains("/themes/out") && instructions.contains("--automation-read-root"),
        "{instructions}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_quits_leaves_a_headless_session_that_stays() {
    let dir = TempDir::new().unwrap();
    let read = TempDir::new().unwrap();
    let window = fake_window(dir.path());
    let mut config = live(dir.path(), Some(WhenAppClosed::Headless));
    config.read_roots = vec![read.path().to_path_buf()];
    let client = connect(ThemecraftMcp::live(config)).await;
    assert_eq!(call(&client, "command_run", json!({"id": "theme.edit"})).await.is_error, Some(false));
    assert!(has_window_tools(&tool_names(&client).await));
    window.quit();
    // The next call finds no window and serves the roots headless; from then on the window tools are gone.
    let list = call(&client, "theme_list", json!({})).await;
    assert_eq!(list.is_error, Some(false), "{}", text(&list));
    assert!(has_no_window_tools(&tool_names(&client).await));
    assert_eq!(call(&client, "ui_inspect", json!({})).await.is_error, Some(true));
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_window_with_the_error_choice_says_what_to_do() {
    let dir = TempDir::new().unwrap();
    let client = connect(ThemecraftMcp::live(live(dir.path(), Some(WhenAppClosed::Error)))).await;
    let result = call(&client, "theme_list", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text(&result).contains("isn't running"), "{}", text(&result));
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_folders_of_the_window_come_from_its_saved_settings() {
    let dir = TempDir::new().unwrap();
    let default = dir.path().join("Agents");
    std::fs::write(dir.path().join("config.toml"), "[agents]\nreadRoot = \"/themes/in\"\n").unwrap();
    let window = fake_window(dir.path());
    let mut config = live(dir.path(), None);
    config.default_folder = Some(default.clone());
    let client = connect(ThemecraftMcp::live(config)).await;
    let folders = json_of(&call(&client, "agent_folders", json!({})).await);
    assert_eq!(folders, json!({"read_folder": "/themes/in", "write_folder": default.to_string_lossy()}));
    client.cancel().await.unwrap();
    window.quit();
}
