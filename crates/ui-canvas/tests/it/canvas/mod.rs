//! `Canvas` (20.6): a press away from every canvas control's parts reaches the tool.

pub(crate) mod crop;

pub(crate) mod editor;

pub(crate) mod modal_wheel;

pub(crate) mod navigate;

#[path = "../../../src/canvas/navigate/bar_scrubby_tooltip_tests.rs"]
pub(crate) mod bar_scrubby_tooltip_tests;

pub(crate) mod navigator;

pub(crate) mod opacity_keys;

pub(crate) mod press_focus;

pub(crate) mod pasteboard;

pub(crate) mod raster;

pub(crate) mod rulers;

pub(crate) mod scrollbars;

pub(crate) mod snap;

pub(crate) mod split;

pub(crate) mod story_canvas;

pub(crate) mod tool;

pub(crate) mod tool_keys;

pub(crate) mod tool_story;

pub(crate) mod tools;

pub(crate) mod wheel_turn;

pub(crate) mod zoom_scheme;
