//! Tests that look for the program of the run first, and other values from the build.

const BUILT: &str = env!("CARGO_BIN_EXE_other-tool");

static TOOL: LazyLock<PathBuf> =
    LazyLock::new(|| std::env::var_os("CARGO_BIN_EXE_my-tool").map_or_else(|| env!("CARGO_BIN_EXE_my-tool").into(), PathBuf::from));

fn at_run_time(name: &str) -> Option<OsString> {
    std::env::var_os(format!("NEXTEST_BIN_EXE_{name}"))
}

fn other_tool() -> PathBuf {
    std::env::var_os("NEXTEST_BIN_EXE_other-tool").map_or_else(|| BUILT.into(), PathBuf::from)
}

#[test]
fn a_function_of_the_file_reads_the_variable() {
    let tool = at_run_time("my-tool").unwrap_or_else(|| env!("CARGO_BIN_EXE_my-tool").into());
    assert_eq!(Command::new(tool).status().unwrap().code(), Some(0));
}

#[test]
fn the_test_kit_finds_the_program() {
    let tool = craft_testkit::bin_path!("my-tool");
    assert_eq!(Command::new(tool).status().unwrap().code(), Some(0));
    let found = craft_testkit::bin::resolve_binary("my-tool", option_env!("CARGO_BIN_EXE_my-tool")).unwrap();
    assert_eq!(found.path, *TOOL);
}

#[test]
fn a_message_names_the_variable() {
    let message = find("my-tool").unwrap_err().to_string();
    assert!(message.contains("CARGO_BIN_EXE_my-tool"), "{message}");
    assert_eq!(env!("CARGO_PKG_NAME"), "my-tools");
}
