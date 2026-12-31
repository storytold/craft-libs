//! The download worker of the tests. It fails on a system without processes.

use std::process::ExitCode;

#[cfg(any(unix, windows))]
fn main() -> ExitCode {
    craft_model_store::download_worker()
}

#[cfg(not(any(unix, windows)))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
