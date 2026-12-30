//! The integration binary of craft-theme-editor: the trials of the sessions, the library list, the document commands and
//! the drafts.

pub(crate) mod documents;
#[cfg(feature = "drafts")]
pub(crate) mod drafts;
#[cfg(feature = "drafts")]
pub(crate) mod drafts_items;
pub(crate) mod fixtures;
pub(crate) mod listing;
pub(crate) mod session;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register]));
}
