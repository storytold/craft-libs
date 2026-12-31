//! Tests that start a binary by its path on the computer that built them.

const CLI: &str = env!("CARGO_BIN_EXE_my-cli");

#[test]
fn the_program_prints_its_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_my-cli")).arg("--version").output().unwrap();
    assert_eq!(output.stdout, b"my-cli 1.0\n");
    assert_eq!(run(std::env!("CARGO_BIN_EXE_my-cli", "build the program first")), 0);
    let Some(path) = option_env!("CARGO_BIN_EXE_my-cli") else { panic!("the program is not built") };
    assert_eq!(run(path), 0);
}

struct Program;

impl Program {
    fn path() -> PathBuf {
        PathBuf::from(core::option_env!(core::concat!("CARGO_BIN_EXE_", "my-cli")).unwrap())
    }
}

macro_rules! start {
    ($name:literal) => {
        Command::new(env!(concat!("CARGO_BIN_EXE_", $name))).spawn().unwrap()
    };
}

/// Looks up another binary.
fn worker() -> PathBuf {
    let probe = std::env::var_os("NEXTEST_BIN_EXE_my_probe").map(PathBuf::from);
    probe.unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_my-worker")))
}

/// Sets the variable for the program and does not read it.
fn child() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_my-cli"));
    command.env("CARGO_BIN_EXE_my-cli", "/usr/bin/my-cli");
    command
}

#[test]
fn a_resolved_path_covers_only_itself() {
    let cli = resolve_binary("my-cli", option_env!("CARGO_BIN_EXE_my-cli")).unwrap();
    assert_eq!(run(cli), run(env!("CARGO_BIN_EXE_my-worker")));
    let cli = resolve_binary_in("my-cli", None, |_| option_env!("CARGO_BIN_EXE_my-cli").map(Into::into)).unwrap();
    assert_eq!(run(cli), 0);
}

/// Looks up one binary and sets the variable of the other for it.
fn probe() -> Command {
    let mut command = Command::new(std::env::var_os("NEXTEST_BIN_EXE_my_probe").unwrap());
    command.env("CARGO_BIN_EXE_my-cli", env!("CARGO_BIN_EXE_my-cli"));
    command
}

/// Cargo keeps the `-` of the name.
fn misspelled() -> PathBuf {
    std::env::var_os("CARGO_BIN_EXE_my_cli").map_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_my-cli")), PathBuf::from)
}
