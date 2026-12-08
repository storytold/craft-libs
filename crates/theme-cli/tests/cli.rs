use craft_theme::{SUITE_DEFAULT, ThemeId};
use craft_theme_cli::run_in;
use craft_theme_store::{Store, StoreOptions, SuiteDir};
use tempfile::TempDir;

/// Runs `args` on the library in `dir`: exit code, stdout, stderr.
fn cli(dir: &TempDir, args: &[&str]) -> (i32, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_in(&SuiteDir::at(dir.path()), args.iter().copied(), &mut out, &mut err);
    (code, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
}

#[test]
fn new_edit_a_seed_and_explain_on_a_temp_library() {
    let dir = tempfile::tempdir().expect("temp dir");
    let new = format!(r#"{{"base":"{SUITE_DEFAULT}","name":"Agent Test"}}"#);
    let edit = r##"{"theme":"agent-test","ops":[{"seed":"accent","color":"#3366cc"}]}"##;
    let (code, _, err) = cli(&dir, &["run", "--cmd", "theme.new", "--params", &new, "--cmd", "theme.edit", "--params", edit]);
    assert_eq!(code, 0, "{err}");

    let (code, out, err) = cli(&dir, &["run", "--cmd", "theme.explain", "--params", r#"{"theme":"agent-test"}"#]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("accent"), "{out}");

    let mut store = Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("cli trials"));
    let saved = store.load_theme(&ThemeId::parse("agent-test").expect("id")).expect("saved theme").theme;
    assert_eq!(saved.version, 2);
    assert_eq!(saved.based_on.map(|on| on.id.as_str().to_owned()).as_deref(), Some(SUITE_DEFAULT));
}

#[test]
fn a_failing_command_stops_the_run_and_prints_its_code() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (code, _, err) = cli(&dir, &["run", "--cmd", "theme.nothing"]);
    assert_eq!(code, 1);
    assert!(err.contains("error: not-found: theme.nothing"), "{err}");
}

#[test]
fn usage_errors_exit_2() {
    let dir = tempfile::tempdir().expect("temp dir");
    for args in [
        &["bogus"][..],
        &["commands", "--nope"],
        &["commands", "theme.new", "--filter", "x"],
        &["commands", "--json", "--json"],
        &["run"],
        &["run", "--params", "{}"],
        &["run", "--cmd", "theme.new", "--params", "[1]"],
        &["run", "--cmd", "theme.new", "--params", "{"],
        &["check"],
    ] {
        let (code, _, _) = cli(&dir, args);
        assert_eq!(code, 2, "{args:?}");
    }
}

#[test]
fn commands_lists_and_describes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (code, out, _) = cli(&dir, &["commands", "--filter", "contrast"]);
    assert_eq!(code, 0);
    assert!(out.contains("theme.contrast") && !out.contains("theme.new"), "{out}");
    let (code, out, _) = cli(&dir, &["commands", "theme.edit"]);
    assert_eq!(code, 0);
    assert!(out.contains("ops"), "{out}");
}

#[test]
fn check_reports_a_bad_file_and_schema_prints() {
    let dir = tempfile::tempdir().expect("temp dir");
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "{}").expect("write");
    let bad = bad.to_str().expect("utf8");
    let (code, out, _) = cli(&dir, &["check", bad]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error:") && !out.contains("0 error(s)"), "{out}");

    let (code, out, _) = cli(&dir, &["check", "--json", "/nonexistent/theme.json"]);
    assert_eq!(code, 1);
    assert!(out.contains("cannot read"), "{out}");

    let (code, schema, _) = cli(&dir, &["schema"]);
    assert_eq!(code, 0);
    assert!(schema.contains("$schema"), "{schema}");
}

#[test]
fn a_bad_automation_root_exits_2_before_serving() {
    let dir = tempfile::tempdir().expect("temp dir");
    let write = dir.path().to_str().expect("utf-8");
    let (code, out, err) = cli(&dir, &["mcp", "--headless", "--automation-read-root", "/no/such/root", "--automation-write-root", write]);
    assert_eq!(code, 2, "{err}");
    assert!(out.is_empty(), "stdout carries only the protocol: {out}");
    let (code, _, _) = cli(&dir, &["mcp", "--headless", "--when-closed", "error"]);
    assert_eq!(code, 2);
}

#[test]
fn mcp_without_both_roots_exits_2_naming_the_flags() {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().to_str().expect("utf-8");
    for args in [vec!["mcp"], vec!["mcp", "--headless"], vec!["mcp", "--automation-read-root", path], vec!["mcp", "--automation-write-root", path]] {
        let (code, out, err) = cli(&dir, &args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(out.is_empty(), "stdout carries only the protocol: {out}");
        assert!(err.contains("--automation-read-root") && err.contains("--automation-write-root"), "{err}");
    }
}

#[test]
fn mcp_over_stdio_lists_the_tools() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    let dir = tempfile::tempdir().expect("temp dir");
    let mut child = Command::new(craft_testkit::bin_path!("themecraft-cli"))
        .args(["mcp", "--headless", "--library", "--automation-read-root"])
        .arg(dir.path())
        .arg("--automation-write-root")
        .arg(dir.path())
        .env("CRAFT_SUITE_DIR", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"trial","version":"0"}}}"#;
    let ready = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
    writeln!(stdin, "{init}\n{ready}\n{list}").expect("write");
    let mut tools = String::new();
    for _ in 0..2 {
        tools = lines.next().expect("reply").expect("line");
    }
    drop(stdin);
    let _ = child.wait();
    assert!(tools.contains("command_batch") && tools.contains("theme_list"), "{tools}");
}
