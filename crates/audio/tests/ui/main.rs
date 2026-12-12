//! The trials of the craft-audio widgets: every test is a registered trial.

mod controls;
mod meter;
mod mixer;
mod response;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(
        module_path!(),
        env!("CARGO_PKG_NAME"),
        &craft_ui::testing::Registry::of(&[register, craft_audio::testing::register, craft_ui::testing::register]),
    );
}
