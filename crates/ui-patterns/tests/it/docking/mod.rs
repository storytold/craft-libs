//! Docking (20.6): panels and groups dragged through the drag session land on the group and side the pointer is over.

use craft_theme::{Contrast, ControlSize, Mode, Variant};
use craft_ui::docking::DockSizes;
use craft_ui::testing::style::{tokens, with_cx};

pub(crate) mod render;

pub(crate) mod body_drag;
pub(crate) mod current_outline;
pub(crate) mod delete_workspace_focus;
pub(crate) mod flyout_collapse;
pub(crate) mod flyout_content;
pub(crate) mod flyout_float;
pub(crate) mod flyout_focus;
pub(crate) mod flyout_passes;
pub(crate) mod focus;
pub(crate) mod menu_requests;
pub(crate) mod pane_scroll;
pub(crate) mod panel_menu;
pub(crate) mod runs;
pub(crate) mod tab_menu;

pub(crate) mod split;

pub(crate) mod drop;
pub(crate) mod drop_areas;
pub(crate) mod drop_lines;
pub(crate) mod drop_marks;
pub(crate) mod drop_names;
pub(crate) mod drop_preview;
pub(crate) mod drop_session;

pub(crate) mod docked_rail;
pub(crate) mod float_order;
pub(crate) mod floating;
pub(crate) mod floating_area;
pub(crate) mod floating_rail;
pub(crate) mod hidden;
pub(crate) mod locked_sizes;
pub(crate) mod rail_look;
pub(crate) mod side_edge;
pub(crate) mod source_keys;
pub(crate) mod sources;
pub(crate) mod undocked_rail;

pub(crate) mod app_modal;
pub(crate) mod columns;
pub(crate) mod delete_workspace_access_keys;
pub(crate) mod delete_workspace_button;
pub(crate) mod delete_workspace_f4;
pub(crate) mod dock_back;
pub(crate) mod documents;
pub(crate) mod group_view;
pub(crate) mod host_body;
pub(crate) mod host_keys;
pub(crate) mod host_runs;
pub(crate) mod new_workspace_tab_select;
pub(crate) mod panel_scope;
pub(crate) mod tab_focus;
pub(crate) mod tab_minimize;
pub(crate) mod workspace_dialogs;

pub(crate) mod native;
pub(crate) mod native_drag;
pub(crate) mod native_float;
pub(crate) mod native_stack;
pub(crate) mod panes;
pub(crate) mod tool_window_keys;

/// The docking sizes of the default theme with the given divider gap, least pane and strip height.
fn sizes(gap: f32, least_pane: f32, strip: f32) -> DockSizes {
    with_cx(&egui::Context::default(), &tokens(Mode::Light, Contrast::Standard), Variant::SECONDARY, ControlSize::Md, |cx| {
        let mut sizes = DockSizes::style(cx);
        sizes.gap = gap;
        sizes.least_pane = least_pane;
        sizes.strip = strip;
        sizes
    })
}

/// Panel specs that name each panel by its number ("Panel 3"), with every permission.
#[derive(craft_ui::contract::PlainData)]
struct Numbered;

impl<P: std::fmt::Display> craft_ui::docking::PanelSpecs<P> for Numbered {
    fn spec(&self, panel: &P) -> craft_ui::docking::PanelSpec {
        craft_ui::docking::PanelSpec::new(format!("Panel {panel}"))
    }
}
