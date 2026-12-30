#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! Shared lifecycle mechanics; application state, theme choices and file policy stay in hosts.
#![warn(missing_docs)]
#[cfg(feature = "appearance")]
pub mod appearance;
pub mod autosave;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod autosave_tests;
#[cfg(all(feature = "browser", target_arch = "wasm32"))]
pub mod browser;
#[cfg(all(feature = "browser", target_arch = "wasm32"))]
pub mod browser_files;
#[cfg(all(test, feature = "browser", target_arch = "wasm32"))]
mod browser_files_tests;
#[cfg(feature = "clipboard")]
pub mod clipboard;
#[cfg(all(test, feature = "clipboard"))]
mod clipboard_tests;
pub mod clock;
#[cfg(not(target_arch = "wasm32"))]
pub mod default_app;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod default_app_tests;
#[cfg(feature = "diagnostics")]
pub mod diagnostics;
pub mod dialog_outcome;
#[cfg(not(target_arch = "wasm32"))]
pub mod dialogs;
#[cfg(feature = "drag-out")]
pub mod drag_out;
#[cfg(all(test, feature = "drag-out"))]
mod drag_out_tests;
pub mod home;
#[cfg(test)]
mod home_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod libs;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod libs_tests;
pub mod logs;
mod message;
#[cfg(test)]
mod message_tests;
pub mod open;
#[cfg(test)]
mod open_tests;
#[cfg(not(target_arch = "wasm32"))]
/// Files and folders for the user only on Windows and macOS, from `craft-owner-only`.
///
/// Windows provides `create_private_file`, `create_private_file_for_current_user`, `create_private_file_unsynced`,
/// `open_new_private_file`, `open_new_private_file_where_kept`, `create_private_dir`, `create_private_dir_where_kept`,
/// `create_private_dir_all_where_kept`, `restrict_to_owner`, `restrict_to_owner_where_kept`, `check_private_where_kept`,
/// `read_with_sddl`, `sddl_of` and `sddl_of_file`.
///
/// macOS provides `create_private_dir_where_kept`, `create_private_dir_all_where_kept`, `has_access_list`,
/// `remove_access_list`, `remove_access_list_if_private`, `remove_access_list_of`, `remove_access_list_opened_at`,
/// `remove_access_list_that_allows`, `restrict_to_owner_where_kept`, `open_new_file_without_list` and `replace_if_listed`.
pub use craft_owner_only as owner_only;
pub mod pacer;
#[cfg(test)]
mod pacer_tests;
pub mod pacing;
#[cfg(any(test, all(feature = "browser", target_arch = "wasm32")))]
mod pick_budget;
#[cfg(test)]
mod pick_budget_tests;
#[cfg(all(feature = "appearance", unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
mod process;
#[cfg(feature = "screen")]
pub mod screen;
pub mod session;
#[cfg(test)]
mod session_tests;
#[cfg(not(target_arch = "wasm32"))]
pub mod temp;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod temp_tests;
#[cfg(feature = "trash")]
pub mod trash;
#[cfg(feature = "usage")]
pub mod usage;
pub mod watch;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod watch_tests;

pub use message::{PlatformText, texts};

#[cfg(test)]
extern crate self as craft_platform;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;
