//! The trials of the craft-audio widgets: every test is a registered trial.

mod controls;
mod launcher;
mod meter;
mod mixer;
mod pads;
mod piano_keys;
mod piano_roll;
mod response;
mod step_lane;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(
        module_path!(),
        env!("CARGO_PKG_NAME"),
        &craft_ui::testing::Registry::of(&[register, craft_audio::testing::register, craft_ui::testing::register]),
    );
}
