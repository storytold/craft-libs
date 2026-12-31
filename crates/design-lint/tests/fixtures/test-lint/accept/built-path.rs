//! Tests that look up the path of a binary when they run.

#[test]
fn the_program_prints_its_version() {
    let output = Command::new(craft_testkit::bin_path!("my-cli")).arg("--version").output().unwrap();
    assert_eq!(output.stdout, b"my-cli 1.0\n");
    // Other variables of the build.
    assert_eq!(env!("CARGO_PKG_NAME"), "my-cli");
    assert_eq!(option_env!("CARGO_BIN_NAME"), None);
    assert_eq!(env!("MY_CLI_MODE", "CARGO_BIN_EXE_my-cli needs a mode"), "quiet");
    // Text and tokens.
    assert_eq!(quote!(env!("CARGO_BIN_EXE_my-cli")).to_string(), SOURCE);
    // test/built-path: allow(this test runs only where it was built)
    assert_eq!(run(env!("CARGO_BIN_EXE_my-cli")), 0);
}

macro_rules! bin_path {
    ($name:literal) => {
        match $crate::bin::resolve_binary($name, ::core::option_env!(::core::concat!("CARGO_BIN_EXE_", $name))) {
            Ok(path) => path,
            Err(error) => panic!("{error}"),
        }
    };
}

#[test]
fn the_built_path_is_the_last_choice() {
    let path = resolve_binary("my-cli", Some(env!("CARGO_BIN_EXE_my-cli"))).unwrap();
    assert_eq!(run(path), 0);
    assert_eq!(run(resolve_binary("my-cli", option_env!("CARGO_BIN_EXE_my-cli")).unwrap()), 0);
}

fn cli() -> PathBuf {
    std::env::var_os("NEXTEST_BIN_EXE_my_cli").map_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_my-cli")), PathBuf::from)
}

static WORKER: LazyLock<String> =
    LazyLock::new(|| std::env::var("CARGO_BIN_EXE_my-worker").unwrap_or_else(|_| env!("CARGO_BIN_EXE_my-worker").to_owned()));

macro_rules! program {
    ($name:literal) => {
        std::env::var_os(format!("NEXTEST_BIN_EXE_{}", $name)).unwrap_or_else(|| env!(concat!("CARGO_BIN_EXE_", $name)).into())
    };
}
