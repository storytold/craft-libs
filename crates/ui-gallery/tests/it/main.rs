//! The viewer's integration tests: one binary, run by `libtest-mimic` over the registered trials.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod contract_api;
pub(crate) mod frame_looks;
pub(crate) mod mock;
pub(crate) mod overview;
pub(crate) mod own_marks;
pub(crate) mod panels;
pub(crate) mod registry;
pub(crate) mod scene_browse;
pub(crate) mod scene_looks;
pub(crate) mod scene_node_graph;
pub(crate) mod scene_reader;
#[cfg(feature = "menu")]
pub(crate) mod scene_ribbon;
#[cfg(feature = "timeline")]
pub(crate) mod scene_timeline;
pub(crate) mod text_looks;
pub(crate) mod viewer;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register, craft_ui_gallery::register_all]));
}
