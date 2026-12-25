//! The integration binary of craft-artcraft-ui: every test is a registered trial.

mod account;
mod generate;
mod library;
mod notices;
mod sign_in;
mod sign_out;
mod support;

craft_ui::registry!();

fn main() {
    let registry = craft_ui::testing::Registry::of(&[register, craft_artcraft_ui::testing::register]);
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &registry);
}
