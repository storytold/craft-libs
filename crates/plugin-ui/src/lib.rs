#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

//! The panels of plug-ins, and the question before a plug-in is installed.
//!
//! A plug-in never draws. It answers each event of its panel with a JSON object whose `items` the app draws with its own
//! controls:
//!
//! | `type` | Draws | Keys |
//! |---|---|---|
//! | `heading`, `text` | a heading, a text | `text` |
//! | `separator` | a divider | |
//! | `button` | a button | `id`, `label`, `enabled`? |
//! | `file` | a button that asks for a file | `id`, `label`, `extensions`?, `enabled`? |
//! | `string` | a text field | `id`, `label`?, `value`?, `multiline`? |
//! | `number`, `int` | a number field, with a slider for `"widget": "slider"` | `id`, `label`?, `value`?, `min`?, `max`?, `step`?, `unit`?, `widget`?, `enabled`? |
//! | `bool` | a checkbox | `id`, `label`, `value`? |
//! | `choice` | a dropdown | `id`, `label`?, `options`, `value`? |
//! | `row` | its items side by side | `items` |
//! | `group` | its items under a heading that folds | `label`, `items`, `id`?, `open`? |
//!
//! An item of another type is left out. A panel takes [`MAX_ITEMS`] items, nested [`MAX_DEPTH`] deep.
//!
//! - [`PanelState`] keeps what a panel shows and the values of its fields. [`check`] and [`numeric_slider`] check an answer.
//! - `ui::PluginPanel` draws it and reports [`PanelEvent`]s and a [`FileRequest`] (`ui` feature).
//! - `ui::InstallPrompt` asks before a plug-in is installed (`ui` feature).
//! - [`display_text`] writes a manifest's text so that hidden characters show.
//!
//! The app runs the plug-in, sends it the events, decides which commands it may run, reads the picked files and keeps the
//! permissions the person granted.

mod items;
mod shown;

/// The panel and the install question for egui (`ui` feature).
#[cfg(feature = "ui")]
pub mod ui;

pub use items::{
    FileRequest, ItemError, MAX_DEPTH, MAX_EXTENSION, MAX_EXTENSIONS, MAX_ID, MAX_ITEMS, MAX_SLIDER_LABEL, NumericSlider, PanelEvent, PanelState,
    check, numeric_slider,
};
pub use shown::{MAX_SHOWN, display_text};

/// The registrations of this crate's UI types and stories, for the test suite and the gallery.
#[cfg(feature = "screen-testing")]
pub mod testing {
    #[cfg(feature = "suite")]
    craft_ui::registry!();
}

#[cfg(test)]
pub(crate) mod items_tests;
#[cfg(test)]
pub(crate) mod shown_tests;

#[cfg(all(test, feature = "screen-testing"))]
extern crate self as craft_plugin_ui;
#[cfg(all(test, feature = "screen-testing"))]
#[path = "../tests/it/main.rs"]
pub(crate) mod integration;

#[cfg(test)]
fn main() {
    craft_ui::registry!();
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register]));
}
