//! The layout services: `LabelColumn`, `ColumnGroup`, `SectionGroup`, the `Grid` cursor, `measure_slot` and `arrange`.

pub(crate) mod arrange;
pub(crate) mod body;
pub(crate) mod column_group;
mod inset;
mod label;
pub(crate) mod section_group;
mod slot;

pub use arrange::{Placed, arrange};
pub use body::{
    BodyLayout, CellAlign, GridFit, ParagraphSpan, RowAlign, RowUnitCount, ShrinkOrder, ShrinkUnit, empty_cell, fits_one_line,
    fits_one_line_narrowed, levelled_unit, plan_levels, shrink_widths,
};
pub use column_group::ColumnGroup;
#[doc(hidden)]
pub use column_group::ambient_width;
#[doc(hidden)]
pub use column_group::report_beyond;
pub(crate) use column_group::{
    Columns, GLYPHS, LABEL_CONTROL, LABEL_STACK, LABELS, LEAD, Reached, ambient_existing_width, ambient_label_room, ambient_room, note_beside,
};
pub use inset::ContentInset;
pub use label::{control_baseline, place_label, record_control_baseline};
pub use section_group::SectionGroup;
pub use slot::measure_slot;

/// Whether a control of `role` shown in `ui` stands in the body of a beside label whose control fills the width the
/// label leaves: any control in an inspector's row, a select or a text field in a form's under
/// `FormControls::Fill`. A composite whose root is a container (a picker whose face sits in a `Stack`) asks it for
/// the role its face plays, and fills as that control would.
pub fn cell_fills(ui: &egui::Ui, role: crate::runtime::access::Role) -> bool {
    crate::runtime::env::Env::of(ui).cell_fills.reaches(role)
}

pub(crate) use crate::runtime::egui::alloc::corner_of;
pub(crate) use crate::runtime::env::Shrink;

#[cfg(feature = "testing")]
pub(crate) use body::run_body;
pub(crate) use body::{
    BodyLine, BracketTook, GivesWay, HeldKind, InFlow, SpreadNote, ask_fill_share, ask_shortfall, at_flow_start, close_cuts, close_first_line,
    close_flow_start, close_view_children, content_fills, count_content_fill, count_fill_view, counting_fills, counts_in_no_room, fill_share,
    fill_size, fills_next_cell, finds_cut_labels, flow_fill_room, flow_region, flow_room, flow_start, grid_cell, held_cell_width, held_kind,
    holds_collection, holds_narrow_collection, in_grid_content_column, in_grid_sized_column, keep_cell_width, leaf_fill_room, measures_in_real_run,
    members_line, needs_fill_least, next_grid_cell, next_grid_row, note_leaf_least, note_spread_child, note_spread_cut, note_view_fill, open_cuts,
    open_first_lines, open_view_children, open_view_fill, open_view_flow, place_in_cell, report_asked_width, report_bracket_control, report_cut,
    report_fill_least, report_held, report_held_cell, report_least, report_line_break, report_overhang, report_past_view, report_rows_extent,
    report_shrink, report_shrink_floor, report_stack_rank, report_view_held_cell, report_view_line, room_moved, row_alone_room, run_body_measured,
    settled_cell_width, shares_y, shrink_cap, spread_alone_room, spread_asks, spread_cap, spread_holds, stack_dropped, stack_ranked,
    take_asked_width, take_bracket, take_cell, take_in_flow, take_shortfall, take_view_content_fill, take_view_fill, take_view_in_flow, view_cell,
    view_fill_axis, view_line, width_differs, wrapped_region,
};
#[doc(hidden)]
pub use body::{place_in_flow, room_in_flow, view_room};
