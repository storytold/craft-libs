//! ThemeCraft's command layer, shared by the CLI (`themecraft-cli`), the MCP server (feature `mcp`) and the open
//! ThemeCraft window. A command is an id and JSON params ([`commands::COMMANDS`]); [`commands::run`] runs it on a
//! [`Host`]. Every change goes one way: [`plan`] turns the params into the edits the editor's panels make, through the
//! same craft-theme functions, and [`Host::commit`] applies them as one change and saves the theme as its next version.
//! Refusals are short codes ([`Code`]), never sentences.
//!
//! [`Headless`] works on the theme library folder through `craft-theme-store`: the library only when it was granted,
//! paths only inside the automation roots unless trusted. The window host (in the theme editor) commits each change as
//! one undo step in the open draft.

#[cfg(feature = "mcp")]
pub mod agent_link;
#[cfg(feature = "mcp")]
pub mod args;
#[cfg(feature = "mcp")]
mod bridge;
#[cfg(feature = "mcp")]
pub mod budgets;
pub mod commands;
mod error;
mod headless;
mod host;
#[cfg(feature = "mcp")]
pub mod live;
mod ops;
mod plan;
#[cfg(feature = "mcp")]
pub mod server;

pub use commands::{COMMANDS, CommandSpec, Effect, check_bytes, describe, entry_matches, find, list_entry, run, run_batch};
pub use error::{Code, CommandError};
pub use headless::{Files, Headless, THEME_EXTENSION, builtin_copy, export_path, read_import, write_shared};
pub use host::{Committed, Host, Listed, Loaded, Origin, Route, SessionInfo};
pub use ops::{FOLLOW, Op, Source, contrast_code, key_code, parse_contrast, parse_mode, parse_seed, value_json};
pub use plan::{Planned, Step, borrowed, explained_modes, fix_proposals, plan};

#[cfg(feature = "mcp")]
pub use server::{Backend, ServeError, ThemecraftMcp};

#[cfg(test)]
mod tests;
