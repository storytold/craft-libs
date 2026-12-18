//! The MCP server in-process (tokio duplex): tools called as a client would.

use craft_mcp::roots::Roots;
use craft_theme::{SUITE_DEFAULT, ThemeId};
use craft_theme_automation::{Files, Headless, ThemecraftMcp};
use craft_theme_store::{Store, StoreOptions, SuiteDir};
use rmcp::model::{CallToolRequestParams, CallToolResult, ClientConfig, ReadResourceRequestParams};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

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

fn ok(result: &CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "tool error: {}", text(result));
    json_of(result)
}

/// The refusal code of an `isError` result.
fn refusal(result: &CallToolResult) -> Value {
    assert_eq!(result.is_error, Some(true), "expected a refusal, got {}", text(result));
    json_of(result)
}

struct Setup {
    library: TempDir,
    read: TempDir,
    write: TempDir,
}

fn setup() -> Setup {
    Setup { library: tempfile::tempdir().unwrap(), read: tempfile::tempdir().unwrap(), write: tempfile::tempdir().unwrap() }
}

fn server(setup: &Setup, library: bool) -> ThemecraftMcp {
    let store = library.then(|| Store::open(&SuiteDir::at(setup.library.path()), StoreOptions::new("mcp tests")));
    let roots = Roots::new(&[setup.read.path().to_path_buf()], &[setup.write.path().to_path_buf()]).expect("roots");
    ThemecraftMcp::headless(Headless::new(store, Files::Confined(roots)))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_makes_edits_checks_and_fixes_a_theme() {
    let setup = setup();
    let client = connect(server(&setup, true)).await;
    let steps = json!([
        { "id": "theme.new", "params": { "base": SUITE_DEFAULT, "name": "Agent Test" } },
        { "id": "theme.edit", "params": { "theme": "agent-test", "ops": [
            { "seed": "accent", "color": "#3366cc" },
            { "role": "text.normal", "source": "surface.panel", "mode": "light" },
        ] } },
        { "id": "theme.contrast", "params": { "theme": "agent-test" } },
        { "id": "theme.fixContrast", "params": { "theme": "agent-test", "apply": true } },
    ]);
    let out = ok(&call(&client, "command_batch", json!({ "steps": steps })).await);
    assert_eq!(out["failed"], 0, "{out}");
    assert_eq!(out["results"][1]["result"]["version"], 2);
    assert_eq!(out["results"][3]["result"]["applied"], true);

    let listed = ok(&call(&client, "theme_list", json!({})).await);
    assert!(listed["themes"].as_array().unwrap().iter().any(|t| t["id"] == "agent-test" && t["origin"] == "library"), "{listed}");
    let shown = ok(&call(&client, "theme_inspect", json!({ "theme": "agent-test", "view": "changes" })).await);
    assert!(shown.is_object(), "{shown}");
    let high = ok(&call(&client, "theme_inspect", json!({ "theme": "agent-test", "view": "contrast", "contrast": "high" })).await);
    assert_eq!(high["contrast"], "high", "{high}");
    assert!(
        client
            .call_tool(CallToolRequestParams::new("theme_inspect").with_arguments(json!({ "id": "agent-test" }).as_object().unwrap().clone()))
            .await
            .is_err()
    );
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_arguments_are_invalid_params() {
    let setup = setup();
    let client = connect(server(&setup, true)).await;
    assert!(
        client.call_tool(CallToolRequestParams::new("theme_list").with_arguments(json!({ "extra": 1 }).as_object().unwrap().clone())).await.is_err()
    );
    let extra = json!({ "id": "theme.new", "params": {}, "wait": false });
    assert!(client.call_tool(CallToolRequestParams::new("command_run").with_arguments(extra.as_object().unwrap().clone())).await.is_err());
    // An unknown key inside a command's params is the command's own `invalid`.
    let result = call(&client, "command_run", json!({ "id": "theme.show", "params": { "nope": 1 } })).await;
    assert_eq!(refusal(&result)["error"], "invalid");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn read_tools_carry_the_read_only_hint() {
    let setup = setup();
    let client = connect(server(&setup, true)).await;
    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    for name in ["agent_folders", "theme_list", "theme_inspect", "theme_import", "theme_export", "command_list", "command_run", "command_batch"] {
        assert!(names.contains(&name.to_owned()), "missing tool {name}: {names:?}");
    }
    let hint = |name: &str| tools.iter().find(|t| t.name == name).and_then(|t| t.annotations.as_ref()).and_then(|a| a.read_only_hint);
    for read in ["agent_folders", "theme_list", "theme_inspect", "command_list"] {
        assert_eq!(hint(read), Some(true), "{read}");
    }
    for write in ["command_run", "command_batch", "theme_import", "theme_export"] {
        assert_eq!(hint(write), Some(false), "{write}");
    }
    assert!(client.peer_info().and_then(|info| info.instructions.clone()).is_some_and(|text| text.contains("command_list")));
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_command_through_command_run_says_use_tool() {
    let setup = setup();
    let client = connect(server(&setup, true)).await;
    let result = call(&client, "command_run", json!({ "id": "theme.exportTheme", "params": { "theme": SUITE_DEFAULT, "path": "out.json" } })).await;
    let error = refusal(&result);
    assert_eq!((error["error"].as_str(), error["next"].as_str()), (Some("use-tool"), Some("theme_export")));
    let batch = ok(&call(&client, "command_batch", json!({ "steps": [{ "id": "library.import", "params": { "path": "a.json" } }] })).await);
    assert_eq!(batch["results"][0]["error"]["next"], "theme_import", "{batch}");
    let rows = ok(&call(&client, "command_list", json!({ "id": "theme.exportTheme" })).await);
    assert_eq!((rows[0]["enabled"].as_bool(), rows[0]["use"].as_str()), (Some(false), Some("theme_export")), "{rows}");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn files_stay_inside_the_roots_and_the_library_needs_its_grant() {
    let setup = setup();
    let client = connect(server(&setup, true)).await;
    let outside = tempfile::tempdir().unwrap();
    let elsewhere = outside.path().join("theme.json").display().to_string();
    let result = call(&client, "theme_export", json!({ "theme": SUITE_DEFAULT, "path": elsewhere })).await;
    assert_eq!(refusal(&result)["error"], "outside-roots");
    let result = call(&client, "theme_import", json!({ "path": elsewhere })).await;
    assert_eq!(refusal(&result)["error"], "outside-roots");

    ok(&call(&client, "command_run", json!({ "id": "theme.new", "params": { "base": SUITE_DEFAULT, "name": "Mine" } })).await);
    let first = ok(&call(&client, "theme_export", json!({ "theme": "mine", "path": "copy.json" })).await);
    assert!(std::path::Path::new(first["path"].as_str().unwrap()).starts_with(setup.write.path().canonicalize().unwrap()), "{first}");
    let result = call(&client, "theme_export", json!({ "theme": "mine", "path": "copy.json" })).await;
    assert_eq!(refusal(&result)["error"], "exists");

    let again = ok(&call(&client, "theme_export", json!({ "theme": "mine", "path": "copy.json", "replace": true })).await);
    assert_eq!(again["path"], first["path"]);

    // An exported built-in imports as a new library theme based on it.
    ok(&call(&client, "theme_export", json!({ "theme": SUITE_DEFAULT, "path": "builtin.json" })).await);
    std::fs::copy(setup.write.path().join("builtin.json"), setup.read.path().join("builtin.json")).unwrap();
    let copy = ok(&call(&client, "theme_import", json!({ "path": "builtin.json" })).await);
    let copy_id = copy["theme"].as_str().unwrap().to_owned();
    assert!(!copy_id.starts_with("craft."), "{copy}");
    let file = ok(&call(&client, "theme_inspect", json!({ "theme": copy_id, "view": "file" })).await);
    assert_eq!(file["file"]["based_on"]["id"], SUITE_DEFAULT, "{file}");
    let on_disk =
        Store::open(&SuiteDir::at(setup.library.path()), StoreOptions::new("mcp tests")).load_theme(&ThemeId::parse(&copy_id).unwrap()).unwrap();
    assert_eq!(craft_theme::format::parse(&on_disk.bytes).unwrap().theme.id.as_str(), copy_id);

    // The exported file is a theme file: importing it from a read root works.
    std::fs::copy(setup.write.path().join("copy.json"), setup.read.path().join("in.json")).unwrap();
    let imported = ok(&call(&client, "theme_import", json!({ "path": "in.json" })).await);
    assert!(ThemeId::parse(imported["theme"].as_str().unwrap()).is_ok());
    client.cancel().await.unwrap();

    let client = connect(server(&setup, false)).await;
    let result = call(&client, "command_run", json!({ "id": "theme.new", "params": { "base": SUITE_DEFAULT, "name": "X" } })).await;
    assert_eq!(refusal(&result)["error"], "no-library");
    let folders = ok(&call(&client, "agent_folders", json!({})).await);
    // The roots are canonical (on Windows a `\\?\` long path), and a temporary folder may be named in its short form
    // (`RUNNER~1`), so both sides are compared canonical.
    let canonical = |folder: &Value| {
        let path = std::path::Path::new(folder.as_str().unwrap());
        assert!(path.is_absolute(), "{folders}");
        path.canonicalize().unwrap()
    };
    assert_eq!(canonical(&folders["read_folder"]), setup.read.path().canonicalize().unwrap(), "{folders}");
    assert_eq!(canonical(&folders["write_folder"]), setup.write.path().canonicalize().unwrap(), "{folders}");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_batch_over_the_step_limit_is_refused() {
    let setup = setup();
    let client = connect(server(&setup, false)).await;
    let steps: Vec<Value> = (0..257).map(|_| json!({ "id": "session.info" })).collect();
    let result = call(&client, "command_batch", json!({ "steps": steps })).await;
    assert_eq!(refusal(&result)["error"], "invalid");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn resources_read_as_json() {
    let setup = setup();
    let client = connect(server(&setup, true)).await;
    let listed = client.list_all_resources().await.unwrap();
    assert_eq!(listed.len(), 4);
    for uri in ["themecraft://format", "themecraft://commands", "themecraft://schema/theme.json", "themecraft://theme"] {
        let read = client.read_resource(ReadResourceRequestParams::new(uri)).await.unwrap_or_else(|e| panic!("{uri}: {e}"));
        let body = serde_json::to_value(&read).unwrap();
        let text = body["contents"][0]["text"].as_str().unwrap_or_else(|| panic!("{uri}: {body}"));
        serde_json::from_str::<Value>(text).unwrap_or_else(|e| panic!("{uri} is not JSON: {e}"));
    }
    assert!(client.read_resource(ReadResourceRequestParams::new("themecraft://nope")).await.is_err());
    client.cancel().await.unwrap();
}

async fn next_reply(replies: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) -> Value {
    let line =
        tokio::time::timeout(std::time::Duration::from_secs(5), replies.next_line()).await.expect("a reply in time").unwrap().expect("a reply line");
    serde_json::from_str(&line).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_line_gets_a_parse_error_and_the_session_goes_on() {
    let setup = setup();
    let (mut client, input) = tokio::io::duplex(1 << 16);
    let (output, replies) = tokio::io::duplex(1 << 16);
    let session = tokio::spawn(server(&setup, false).serve_io(input, output));
    let mut replies = BufReader::new(replies).lines();

    let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "line-test", "version": "1"}
    }});
    client.write_all(format!("{initialize}\n").as_bytes()).await.unwrap();
    assert_eq!(next_reply(&mut replies).await["id"], 1);
    client.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();

    client.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":\xff\xfe}\n").await.unwrap();
    let error = next_reply(&mut replies).await;
    assert_eq!(error["error"]["code"], -32700, "{error}");

    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "theme_list", "arguments": {}}});
    client.write_all(format!("{call}\n").as_bytes()).await.unwrap();
    let reply = next_reply(&mut replies).await;
    assert_eq!(reply["id"], 2, "{reply}");
    assert_ne!(reply["result"]["isError"], true, "{reply}");
    drop(client);
    session.await.unwrap().unwrap();
}
