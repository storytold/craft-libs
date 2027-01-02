//! The integration binary of craft-font-manager: every test is a registered trial.

pub(crate) mod axes;
pub(crate) mod current_font_in_view;
// The picker's emoji section trials sit beside its list code, the file storytold/photocraft#17350 names; they build
// their faces with this binary's dev-dependencies, so they compile here and not in the library.
#[path = "../../src/picker/emoji_section_tests.rs"]
pub(crate) mod emoji_section_tests;
pub(crate) mod filter_menu_hover;
pub(crate) mod glyph_search;
pub(crate) mod glyphs;
pub(crate) mod menu_size;
pub(crate) mod missing;
pub(crate) mod palette_window;
pub(crate) mod panel;
pub(crate) mod picker;
pub(crate) mod picker_store;
pub(crate) mod properties;
pub(crate) mod recent_steps;
#[path = "../support/reports.rs"]
pub(crate) mod reports;
pub(crate) mod row_sample_word;
pub(crate) mod sources;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(
        module_path!(),
        env!("CARGO_PKG_NAME"),
        &craft_ui::testing::Registry::of(&[register, craft_font_manager::testing::register]),
    );
}
