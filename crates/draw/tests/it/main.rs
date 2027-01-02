//! The screen tests of craft-draw, folded into the lib's test target.

// draw-shape
pub(crate) mod add_beside;
pub(crate) mod adjust;
pub(crate) mod corner;
pub(crate) mod presses;
pub(crate) mod shape_cells;
pub(crate) mod star_gear;

// draw-gradient-b
pub(crate) mod gradient_fill;
pub(crate) mod gradient_map;
pub(crate) mod gradient_overlay;
pub(crate) mod gradient_swatch;

// draw-connector
pub(crate) mod connector;
pub(crate) mod shape_drag;

// draw-paths
pub(crate) mod paths_panel;

// draw-pen-a
pub(crate) mod bezier;

// draw-pen-b
pub(crate) mod object_transform;
pub(crate) mod offset;
pub(crate) mod pen;
pub(crate) mod pen_options;

// draw-crop-b
pub(crate) mod crop_bar;
pub(crate) mod crop_orientation_shared;
pub(crate) mod crop_size;
pub(crate) mod crop_tool;
pub(crate) mod perspective_crop;
pub(crate) mod perspective_crop_edges;

// draw-artboard
pub(crate) mod artboard;

// draw-bars
pub(crate) mod measure;
pub(crate) mod ruler_look;
pub(crate) mod slice;

// draw-stroke
pub(crate) mod stroke_button;
pub(crate) mod stroke_editor;

// draw-brush-presets
pub(crate) mod brush_picker_tooltips;
pub(crate) mod brush_presets;
pub(crate) mod brush_sections;
pub(crate) mod brush_size;
pub(crate) mod brushes_size;
pub(crate) mod brushes_size_entry;
pub(crate) mod paint_bar;
pub(crate) mod tip_ellipse;

// draw-transform-a
pub(crate) mod transform_box;
pub(crate) mod transform_context_distance;
pub(crate) mod transform_distorted_readout;
pub(crate) mod transform_mode_menu;
pub(crate) mod transform_placement_menu;
pub(crate) mod transform_quarter_turn_readout;
pub(crate) mod transform_session;

// draw-transform-b
pub(crate) mod symmetry;
pub(crate) mod transform_bar;
pub(crate) mod transform_fields;
pub(crate) mod transform_fields_note;
pub(crate) mod transform_interpolation_label;

// draw-presets
pub(crate) mod presets;

// dialogs-w13
pub(crate) mod pattern_fill;
