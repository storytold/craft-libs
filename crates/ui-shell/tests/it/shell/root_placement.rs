//! Where the root window opens: its saved placement is validated against the monitors the app's window system lists
//! before the window exists, so a placement saved on a display that is no longer connected opens on one that is.

#![cfg(feature = "app")]

use craft_behavior::Monitor;
use craft_behavior::placement::{Defaults, Placement};
use craft_ui::shell::app::{AppSpec, native_options};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_window::restore::{MAIN, Store};
use egui::{Pos2, Rect, Vec2};
use std::sync::{Arc, Mutex};

/// The primary monitor: 1920 × 1080 pixels at the origin.
fn primary() -> Monitor {
    Monitor::new(craft_behavior::MonitorKey::new("A", [1920, 1080]), [0, 0], [1920, 1080], 1.0)
}

/// A second monitor to the primary's right, 1920 × 1080 pixels.
fn second() -> Monitor {
    Monitor::new(craft_behavior::MonitorKey::new("B", [1920, 1080]), [1920, 0], [1920, 1080], 1.0)
}

/// The native options of an app whose root window was last at `saved`, with `monitors` connected.
fn options(saved: &Placement, monitors: Vec<Monitor>) -> eframe::NativeOptions {
    let system = Arc::new(FakeSystem::new());
    system.set_monitors(monitors);
    let store = Arc::new(Mutex::new(Store::in_memory()));
    store.lock().unwrap().set(MAIN, saved);
    let spec = AppSpec::new("trial.placement", "Trial", Defaults::new([1200.0, 800.0], [400.0, 300.0])).placement(store).window_system(system);
    native_options(&spec)
}

/// The window a placement opens: its outer top-left corner and inner size.
fn opened(options: &eframe::NativeOptions) -> Rect {
    let position = options.viewport.position.unwrap_or(Pos2::ZERO);
    Rect::from_min_size(position, options.viewport.inner_size.unwrap_or_default())
}

/// The saved rectangle `placement` opens, on `monitor`.
fn saved_on(monitor: &Monitor, pos: [i32; 2], size: [f32; 2]) -> Placement {
    let mut placement = Placement::new(size, monitor.scale);
    placement.position_px = Some(pos);
    placement.monitor = Some(monitor.key.clone());
    placement
}

/// A root window saved on a display that is no longer connected opens on a connected one: the monitors are known
/// before the window exists, so the saved rectangle is validated against them.
#[trial]
fn a_root_saved_on_a_display_that_is_gone_opens_on_a_connected_one() {
    let gone = second();
    let placement = saved_on(&gone, [2000, 100], [900.0, 700.0]);
    let opened = opened(&options(&placement, vec![primary()]));
    assert!(primary().rect_px().contains(opened.min), "the window opens on the monitor that is left: {opened:?}");
}

/// A root window saved diagonally off every connected display — its corner in a gap no monitor covers — opens on one
/// of them, whatever the corner's two coordinates say on their own.
#[trial]
fn a_root_saved_diagonally_off_every_display_opens_on_one() {
    let placement = saved_on(&primary(), [2200, 1300], [900.0, 700.0]);
    let opened = opened(&options(&placement, vec![primary()]));
    assert!(primary().rect_px().contains(opened.min), "a corner beyond both edges of the only monitor comes back: {opened:?}");
    assert_eq!(opened.size(), Vec2::new(900.0, 700.0), "its size fits the monitor, so it is kept");
}

/// A root window saved on a connected display stays where it was, and one saved larger than the display it opens on
/// opens within it: the size a window manager clamps to the monitor is the one the position is kept with.
#[trial]
fn a_root_saved_within_the_displays_it_knows_stays_and_a_larger_one_opens_within_them() {
    let monitor = primary();
    let kept = saved_on(&monitor, [120, 80], [900.0, 700.0]);
    assert_eq!(opened(&options(&kept, vec![monitor.clone()])), Rect::from_min_size(Pos2::new(120.0, 80.0), Vec2::new(900.0, 700.0)));
    let wide = saved_on(&monitor, [0, 0], [2400.0, 800.0]);
    let opened = opened(&options(&wide, vec![monitor.clone()]));
    assert!(opened.max.x <= 1920.0 && opened.max.y <= 1080.0, "the saved size is clamped to the monitor: {opened:?}");
}
