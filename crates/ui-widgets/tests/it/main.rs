//! The integration binary of craft-ui-widgets: every test is a registered trial.

// The test files name the library as `craft_ui`, as the crates that use it do.
extern crate craft_ui_widgets as craft_ui;

pub(crate) mod access;
pub(crate) mod adjust;
pub(crate) mod adjust_collection_padding;
pub(crate) mod adjust_collections;
pub(crate) mod adjust_controls;
pub(crate) mod adjust_cues;
pub(crate) mod adjust_leaf_padding;
pub(crate) mod adjust_places;
pub(crate) mod adjust_sides;
pub(crate) mod app_icon;
pub(crate) mod bars;
pub(crate) mod body;
pub(crate) mod buttons;
pub(crate) mod caption_ink;
pub(crate) mod checkbox_sweep;
pub(crate) mod commands;
pub(crate) mod contract;
pub(crate) mod disabled_fade;
pub(crate) mod disabled_high_contrast;
pub(crate) mod disabled_response;
pub(crate) mod disabled_solid;
pub(crate) mod field_text_centred;
pub(crate) mod focus_ring;
pub(crate) mod form;
pub(crate) mod graph;
pub(crate) mod graph_annotations;
pub(crate) mod held_toggles;
pub(crate) mod high_contrast_button_edges;
pub(crate) mod icon_ink;
pub(crate) mod inverted_look;
pub(crate) mod kept_axis;
pub(crate) mod keys;
pub(crate) mod label;
pub(crate) mod layer;
pub(crate) mod layout;
pub(crate) mod link;
pub(crate) mod list;
pub(crate) mod menu;
pub(crate) mod meter;
pub(crate) mod notices;
pub(crate) mod overlay;
pub(crate) mod part_rings;
pub(crate) mod pickers;
pub(crate) mod picture;
pub(crate) mod placeholder_block;
pub(crate) mod plan_row;
pub(crate) mod popover;
pub(crate) mod primary_role;
pub(crate) mod progress;
pub(crate) mod rich_list;
pub(crate) mod roving_members;
pub(crate) mod runtime;
pub(crate) mod segmented;
pub(crate) mod semibold_tab_look;

pub(crate) mod shrinking_tab_look;
pub(crate) mod slow_press;
pub(crate) mod status_card_title;
pub(crate) mod suite_rtl;
pub(crate) mod suite_rules;
pub(crate) mod suite_title;
pub(crate) mod tab_content_entry;
pub(crate) mod tab_presence;
pub(crate) mod tab_underline;
pub(crate) mod table;
pub(crate) mod tabs;
pub(crate) mod text;
pub(crate) mod text_tab_look;
pub(crate) mod tile_grid;
pub(crate) mod toggle_enabled;
pub(crate) mod unadjusted;
pub(crate) mod value_drag;
pub(crate) mod values;

craft_ui::registry!();

fn main() {
    craft_ui::testing::run(
        module_path!(),
        env!("CARGO_PKG_NAME"),
        &craft_ui::testing::Registry::of(&[register, craft_ui::testing::register, craft_ui_test_kit::testing::register]),
    );
}
