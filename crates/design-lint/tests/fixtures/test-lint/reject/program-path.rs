//! Tests that find a program only where it was compiled.

const TOOL: &str = env!("CARGO_BIN_EXE_my-tool");

#[test]
fn the_tool_prints_its_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_my-tool")).arg("--version").output().unwrap();
    assert_eq!(out.stdout, b"1\n");
}

#[test]
fn the_tool_starts_from_a_macro() {
    assert_eq!(run(vec![option_env!("CARGO_BIN_EXE_my-tool").unwrap()]), 0);
    assert_eq!(std::env::var("HOME").unwrap(), home());
}

struct Tool;

impl Tool {
    fn start() -> Child {
        Command::new(env!("CARGO_BIN_EXE_my-tool")).spawn().unwrap()
    }
}

macro_rules! tool {
    ($name:literal) => {
        env!(concat!("CARGO_BIN_EXE_", $name))
    };
}
