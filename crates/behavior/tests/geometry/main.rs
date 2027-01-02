//! Canvas geometry rules: the transform box, snapping, the outline draft, the marquee gesture,
//! the move gesture, the ⇧ direction rules, the crop frame and the area outside it.

mod crop;
mod crop_grid_cell;
mod crop_spiral_orientations;
mod crop_spiral_smooth;
mod draft;
mod draft_lasso_alt_close;
mod draft_lasso_retract;
mod edge_drag_offset;
mod lock;
mod marquee;
mod marquee_fixed_ratio_canvas;
mod marquee_fixed_ratio_fit;
mod move_gesture;
mod outside;
mod quad;
mod quad_corner_shear;
mod quad_mode_side_handles;
mod snap;
