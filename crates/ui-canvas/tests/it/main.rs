//! The integration binary of craft-ui-canvas: every test is a registered trial.

// The test files name the library as `craft_ui`, as the crates that use it do.
extern crate craft_ui_canvas as craft_ui;

pub(crate) mod canvas;
pub(crate) mod canvas_controls;
pub(crate) mod contract;
pub(crate) mod resized_raster;
// full-window parts
pub(crate) mod full_window_parts;
// end of full-window parts

mod detail_plan;

craft_ui::registry!();

/// A host that writes numbers the en-US way, so a trial that reads them does not depend on the system's language.
pub(crate) fn english_numbers() -> std::sync::Arc<craft_host::Host> {
    let i18n = craft_i18n::I18n::from_owned([("en".to_owned(), String::new(), String::new())], &["en"]).0;
    i18n.set_format(craft_i18n::Format::new(&craft_i18n::Region::default(), craft_i18n::Digits::Latin));
    let app = craft_host::AppInfo { id: "trial", name: "Trial", version: "0" };
    std::sync::Arc::new(craft_host::Host::builder(app).i18n(std::sync::Arc::new(i18n)).build())
}

fn main() {
    craft_ui::testing::run(
        module_path!(),
        env!("CARGO_PKG_NAME"),
        &craft_ui::testing::Registry::of(&[register, craft_ui::testing::register, craft_ui_test_kit::testing::register]),
    );
}
