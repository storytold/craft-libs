//! The viewer's integration tests: one binary, run by `libtest-mimic` over the registered trials.

pub(crate) mod app_icons;
pub(crate) mod icons;
pub(crate) mod library;
pub(crate) mod menus;
pub(crate) mod mock;
pub(crate) mod overview;
pub(crate) mod panels;
pub(crate) mod preview;
pub(crate) mod preview_host;
pub(crate) mod registry;
pub(crate) mod sampler;
pub(crate) mod scene_browse;
pub(crate) mod scene_launcher;
pub(crate) mod scene_looks;
pub(crate) mod scene_node_graph;
pub(crate) mod scene_reader;
pub(crate) mod scene_ribbon;
#[cfg(feature = "timeline")]
pub(crate) mod scene_timeline;
pub(crate) mod scenes;
pub(crate) mod shots;
pub(crate) mod theme;
pub(crate) mod viewer;
pub(crate) mod window;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register, craft_ui_gallery::register_all]));
}
