//! The integration binary of craft-layers: every test is a registered trial.

pub(crate) mod blend_pair;
pub(crate) mod blend_rows;
pub(crate) mod comps;
#[path = "../../src/ui/filter/dropdown_focus_colour_tests.rs"]
mod dropdown_focus_colour_tests;
pub(crate) mod header_availability;
pub(crate) mod inherited_lock;
#[path = "../../src/ui/filter/kind_button_look_tests.rs"]
mod kind_button_look_tests;
#[path = "../../src/ui/filter/narrow_bar_tests.rs"]
mod narrow_bar_tests;
pub(crate) mod options;
pub(crate) mod panel_app_rules;
pub(crate) mod panel_badges;
pub(crate) mod panel_disabled_scope;
pub(crate) mod panel_drag_menu;
pub(crate) mod panel_effects_parts;
pub(crate) mod panel_eye;
pub(crate) mod panel_eye_menu;
pub(crate) mod panel_filter;
pub(crate) mod panel_filter_switch;
pub(crate) mod panel_footer_new_layer;
pub(crate) mod panel_footer_style;
pub(crate) mod panel_frame_cells;
pub(crate) mod panel_group_tile;
pub(crate) mod panel_input;
pub(crate) mod panel_lock;
pub(crate) mod panel_memo;
pub(crate) mod panel_no_thumbnails;
pub(crate) mod panel_order;
pub(crate) mod panel_rename_tab;
pub(crate) mod panel_reveal;
pub(crate) mod panel_row_hook;
pub(crate) mod panel_row_tip;
pub(crate) mod panel_rows;
pub(crate) mod panel_type_thumbnail_tooltip;
#[path = "../../src/ui/filter/smart_icon_theme_tests.rs"]
mod smart_icon_theme_tests;
#[path = "../../src/ui/filter/switch_look_tests.rs"]
mod switch_look_tests;
#[path = "../../src/ui/filter/type_menu_icon_tests.rs"]
mod type_menu_icon_tests;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register, craft_layers::testing::register]));
}
