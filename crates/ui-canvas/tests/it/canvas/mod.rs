//! `Canvas` (20.6): a press away from every canvas control's parts reaches the tool.

pub(crate) mod crop;

pub(crate) mod ctrl_shift_wheel_page;

pub(crate) mod display_part;

pub(crate) mod document_origin;
pub(crate) mod editor;

pub(crate) mod flick_glide;

pub(crate) mod focus_on_show;

pub(crate) mod grabbing_hand;

pub(crate) mod hand_over_press;

pub(crate) mod hand_pan_limit;

pub(crate) mod list_reveal;

pub(crate) mod memo_reads;

pub(crate) mod modal_wheel;

pub(crate) mod momentary_modifiers;
pub(crate) mod momentary_open_outline;

pub(crate) mod momentary_other_window;

pub(crate) mod navigate;

#[path = "../../../src/canvas/navigate/bar_scrubby_tooltip_tests.rs"]
pub(crate) mod bar_scrubby_tooltip_tests;
pub(crate) mod home_end_keys;

pub(crate) mod navigator;
pub(crate) mod navigator_zoom_field_arrows;
pub(crate) mod navigator_zoom_field_commit;
pub(crate) mod navigator_zoom_field_range;

pub(crate) mod node_graph;

pub(crate) mod opacity_keys;

pub(crate) mod overscroll_off_one_axis;

pub(crate) mod overscroll_off_limit;

pub(crate) mod overscroll_one_axis_pan;

pub(crate) mod page_step_overlap;

pub(crate) mod pan_whole_pixels;

pub(crate) mod pan_limit_rotated;

pub(crate) mod press_focus;

pub(crate) mod pasteboard;

#[path = "../../../src/canvas/pasteboard/selected_name_bold_tests.rs"]
pub(crate) mod selected_name_bold_tests;

pub(crate) mod raster;

pub(crate) mod rotate_angle_field;

pub(crate) mod rulers;

pub(crate) mod rotate_all_windows;
pub(crate) mod rotate_compass_overlay;

pub(crate) mod rotate_view_cursor;

pub(crate) mod rotate_options_dial;

pub(crate) mod scrollbars;

pub(crate) mod surround_color;

pub(crate) mod scroll_limit_keys_wheel;

pub(crate) mod shift_page_step;

pub(crate) mod snap;

pub(crate) mod split;

pub(crate) mod story_canvas;

pub(crate) mod surface_space;

pub(crate) mod tool;

pub(crate) mod tool_keys;

pub(crate) mod tool_story;

pub(crate) mod tools;

pub(crate) mod wheel_shift_page;

pub(crate) mod wheel_turn;

pub(crate) mod zoom_lent_out_drag;

pub(crate) mod zoom_report;

pub(crate) mod zoom_shift_fill;

pub(crate) mod zoom_scheme;

pub(crate) mod birds_eye_view;
pub(crate) mod zoom_hold_curve;
#[path = "../../../src/canvas/zoom_motion_alt_release_tests.rs"]
pub(crate) mod zoom_motion_alt_release;
pub(crate) mod zoom_motion_scrub_clamp;
#[path = "../../../src/canvas/zoom_motion_step_easing_tests.rs"]
pub(crate) mod zoom_motion_step_easing;

#[path = "../../../src/canvas/zoom_motion_scrub_rate_tests.rs"]
pub(crate) mod zoom_motion_scrub_rate_tests;
pub(crate) mod zoom_wheel_pref_ctrl;

pub(crate) mod rotate_angle_label_scrub;
