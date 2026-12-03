//! One integration test binary (AGENTS.md rule 30).

mod conformance;
mod gate_budget;
mod hooks;
mod json_diff;
#[cfg(feature = "keymap")]
mod keymap_def;
mod registry;
mod schema;
mod tracked;
