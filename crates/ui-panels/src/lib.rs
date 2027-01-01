#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The panels of the craft UI library: sections, dialogs, docking and rails (layer 5), and the canvas data that
//! patterns read without the canvas.
//!
//! The root re-exports craft-ui-widgets' modules and the ones it re-exports.
#![warn(missing_docs)]

// The derives' output names the crate as `craft_ui`, here as in every other crate.
extern crate self as craft_ui;

#[cfg(feature = "testing")]
pub use craft_ui_widgets::registry;
#[cfg(feature = "suite")]
#[doc(hidden)]
pub use craft_ui_widgets::story_kit;
#[doc(hidden)]
pub use craft_ui_widgets::{__open_style_fields, __private, __register_command_set, __register_contract, __register_pattern};
pub use craft_ui_widgets::{InstallError, InstallSpec, contract, fonts, install, layout, primitives, runtime, style, words};
pub use craft_ui_widgets::{
    bars, buttons, choice, controls, display, edit, form, graph, layout_components, list, menu, notices, pickers, popover, table, tabs, text,
    tile_grid, value_drag,
};

#[doc(hidden)]
pub mod canvas_data;
mod collapse;
pub mod dialog;
pub mod docking;
pub mod rails;
pub mod sections;
#[cfg(feature = "testing")]
mod testing_internals;

/// The fixture, the suite runner and the story helpers, with `check_host_reset`, the check of a hosted dialog's Reset, and
/// `internals`: crate-private logic the trials check without a frame.
#[cfg(feature = "testing")]
pub mod testing {
    mod host_reset;

    pub use craft_ui_widgets::testing::*;
    pub use host_reset::{check_host_reset, check_reset_drops_answer};

    pub mod internals {
        //! Crate-private logic the trials check without a frame.
        pub use crate::testing_internals::*;
    }

    #[cfg(feature = "suite")]
    crate::registry!();
}
