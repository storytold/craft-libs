//! `model-list-check`: whether the entries of the model list are right. README.md describes it.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::process::ExitCode;

#[cfg(not(target_arch = "wasm32"))]
use craft_model_list::check::{Checker, Limits, run};

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::io::Result<ExitCode> {
    let checker = Checker::new(Limits::PATIENT);
    run(std::env::args_os().skip(1), &checker, &mut std::io::stdout().lock()).map(ExitCode::from)
}

#[cfg(target_arch = "wasm32")]
fn main() -> ExitCode {
    ExitCode::from(2)
}
