//! The start-up probe: a child process that opens the graphics in one mode, and the parent's choice from its results.

use std::ffi::OsString;
use std::path::Path;

use super::{Mode, Start};

/// The argument that makes a process the test-start child.
pub const CHILD_ARG: &str = "--test-graphics-start";

/// Runs the test-start child when `args` ask for it: exit code 0 on a pass, 1 on a failure, 2 for an unknown mode; `None`
/// when `args` are not the child's.
pub fn child_main(args: &[OsString], setup: impl Fn(Mode) -> egui_wgpu::WgpuSetup) -> Option<i32> {
    let _ = (args, setup);
    todo!("pf.C1j")
}

/// Probes the modes on Windows with no `WGPU_BACKEND`, elsewhere `Ok(())`; the modes that failed come back as the error.
pub fn choose(start: &mut Start, forced: bool, log: Option<&Path>) -> Result<(), Vec<(Mode, String)>> {
    let _ = (start, forced, log);
    todo!("pf.C1j")
}
