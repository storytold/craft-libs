//! The theme workspace: the editing sessions of themes and the panels that explain a theme and its appearance. The
//! host holds one [`ThemeWorkspace`], opens a [`ThemeSession`] per theme it shows, sends the edits of its controls to
//! the session, and shows the panels through [`ThemePanels`], which read the session and the pick and send the app
//! layer they edit back out.

#![warn(missing_docs)]

pub(crate) mod browser;
mod chip;
pub(crate) mod detail;
#[cfg(not(target_arch = "wasm32"))]
pub mod drafts;
pub(crate) mod layer;
mod panels;
pub(crate) mod problems;
mod rows;
mod session;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod subject;
mod words;

pub use browser::TokenBrowser;
pub use detail::TokenDetail;
#[cfg(not(target_arch = "wasm32"))]
pub use drafts::Drafts;
pub use layer::{AppLayerEditor, parse_sizes};
pub use panels::{ThemePanel, ThemePanels};
pub use problems::{Problems, ProblemsOutput};
pub use rows::Row;
pub use session::{EditRefused, SessionEdit, Sessions, ThemeSession, ThemeSource};
pub use subject::{Pick, ThemeSubject, ThemeWorkspace, explained};
pub use words::{checking, summary};

/// The stories this crate registers for the integration binary.
#[cfg(feature = "screen-testing")]
pub mod testing {

    #[cfg(feature = "suite")]
    craft_ui::registry!();
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod drafts_tests;
#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod panels_tests;
#[cfg(test)]
mod session_tests;

#[cfg(test)]
fn main() {
    craft_ui::registry!();
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register]));
}
