//! Never built by `cl`: see the manifest. The package exists for its dependency list.
//!
//! A `--workspace` command compiles this bin. Each dependency in the manifest has its line here, so cargo counts it as
//! used; a dependency added there needs a line too.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_artcraft_ui as _;
use craft_audio as _;
use craft_automation as _;
use craft_browse as _;
use craft_color_ui as _;
#[cfg(not(target_arch = "wasm32"))]
use craft_dialogs as _;
use craft_draw as _;
#[cfg(not(target_arch = "wasm32"))]
use craft_font_manager as _;
use craft_gpu as _;
use craft_imaging as _;
use craft_layers as _;
use craft_menu as _;
use craft_pages as _;
use craft_plugin_ui as _;
use craft_print as _;
use craft_review as _;
use craft_table as _;
use craft_text as _;
use craft_theme_store as _;
use craft_timeline as _;
use craft_ui_gallery as _;
#[cfg(not(target_arch = "wasm32"))]
use craft_update as _;
use epaint_default_fonts as _;

fn main() {}
