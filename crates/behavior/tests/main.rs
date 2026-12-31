//! Integration tests, built into the library's own test executable.

mod arrange;
mod canvas_view;
mod cells;
mod codec_override;
mod digit_keys;
mod dock;
mod dock_apply;
mod extents;
mod fit;
#[path = "geometry/main.rs"]
mod geometry;
mod hit_excluding;
mod key_table;
mod list_window;
mod middle_scroll;
mod row_plan;
mod row_window;
