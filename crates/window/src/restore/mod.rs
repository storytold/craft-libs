//! Window restore: the file that remembers where each window was. The core has no egui.
//!
//! - [`place`](craft_behavior::placement::place) (in craft-behavior, which floating dock windows share): saved
//!   [`Placement`](craft_behavior::placement::Placement) + connected [`Monitor`](craft_behavior::Monitor)s + app
//!   [`Defaults`](craft_behavior::placement::Defaults) → the geometry to open with.
//! - [`Store`]: `window.json` beside the app's `config.toml` on desktop (open it with
//!   `Store::for_settings` and the app's settings type), memory on the web (the
//!   browser owns the tab's size, so nothing is written), one [`Placement`](craft_behavior::placement::Placement) per window key
//!   (`"main"` for the first window).
//! - `legacy` (desktop only): readers for what apps stored before, such as eframe's `"window"`
//!   entry in `app.ron`.
//!
//! Keep one [`Store`] per app, shared by every window (for example behind an `Arc<Mutex<_>>`):
//! each write rewrites the whole file from that store's copy, so two stores in one process
//! overwrite each other.
//!
//! ```
//! use craft_behavior::placement::{Defaults, place};
//! use craft_behavior::{Monitor, MonitorKey};
//! use craft_window::restore::Store;
//!
//! let mut store = Store::in_memory();
//! let monitors = [Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0, 0], [1920, 1080], 1.0)];
//! let defaults = Defaults::new([1200.0, 800.0], [480.0, 320.0]);
//! let opened = place(store.get("main").as_ref(), &monitors, Some(0), &defaults);
//! store.set("main", &opened);
//! assert_eq!(store.get("main"), Some(opened));
//! ```

#[cfg(not(target_arch = "wasm32"))]
pub mod legacy;
mod store;

#[cfg(not(target_arch = "wasm32"))]
pub use store::write_pending;
pub use store::{FILE_NAME, MAIN, Pending, ReadOnly, SCHEMA_VERSION, Store};

use craft_behavior::Monitor;
use craft_behavior::placement::{Defaults, Placement, place};

/// The `frame` (title bar and borders, in points) comes off the room each monitor has for the window's size, and the
/// returned size is the inner one. Everything else follows [`place`].
pub fn place_framed(saved: &Placement, frame: [f32; 2], monitors: &[Monitor], defaults: &Defaults) -> Placement {
    let frame = frame.map(|room| room.max(0.0));
    if frame == [0.0; 2] {
        return place(Some(saved), monitors, None, defaults);
    }
    // The frame is taken off the room of each monitor, so the sizes stay the inner ones throughout.
    let less = |length: u32, room: f32, scale: f32| length.saturating_sub((room * scale).ceil() as u32).max(1);
    let mut monitors = monitors.to_vec();
    for monitor in &mut monitors {
        let scale = if monitor.scale.is_finite() && monitor.scale > 0.0 { monitor.scale } else { 1.0 };
        let (pos, size, room) = match monitor.work_px {
            Some((pos, size)) => (pos, size, frame),
            None => (monitor.pos_px, monitor.size_px, std::array::from_fn(|i| defaults.screen_room[i].max(0.0) + frame[i])),
        };
        monitor.work_px = Some((pos, std::array::from_fn(|i| less(size[i], room[i], scale))));
    }
    place(Some(saved), &monitors, None, defaults)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_behavior::MonitorKey;

    /// A window saved on a taller display is shortened by its title bar too, and one that fits with its title bar keeps
    /// its size and place.
    #[test]
    fn a_framed_window_fits_the_work_area_with_its_title_bar() {
        let monitor = Monitor::new(MonitorKey::new("Main", [2048, 1152]), [0, 0], [2048, 1152], 1.0).with_work_px([0, 25], [2048, 1127]);
        let monitors = [monitor];
        let defaults = Defaults::new([1440.0, 900.0], [800.0, 500.0]);
        let saved = |height: f32| {
            let mut saved = Placement::new([1600.0, height], 1.0);
            saved.position_px = Some([100, 25]);
            saved
        };
        let frame = [0.0, 28.0];
        let tall = place_framed(&saved(1400.0), frame, &monitors, &defaults);
        assert_eq!((tall.normal.size, tall.position_px), ([1600.0, 1127.0 - 28.0], Some([100, 25])));
        let fitting = saved(1099.0);
        let kept = place_framed(&fitting, frame, &monitors, &defaults);
        assert_eq!((kept.normal.size, kept.position_px), (fitting.normal.size, fitting.position_px));
        // The minimum is the content's, not the frame's: a window below it is raised to it.
        assert_eq!(place_framed(&saved(100.0), frame, &monitors, &defaults).normal.size, [1600.0, 500.0]);
        // Without a work area the frame comes off the display less the app's screen room.
        let unknown = [Monitor::new(MonitorKey::new("Main", [2048, 1152]), [0, 0], [2048, 1152], 1.0)];
        let mut low = saved(1400.0);
        low.position_px = Some([100, 100]);
        let placed = place_framed(&low, frame, &unknown, &defaults);
        assert_eq!(placed.normal.size, [1600.0, 1152.0 - 48.0 - 28.0]);
        assert!(placed.position_px.unwrap()[1] as f32 + placed.normal.size[1] + frame[1] <= unknown[0].size_px[1] as f32);
        // An invalid scale takes the same room off the work area as scale 1.
        let mut unscaled = monitors[0].clone();
        unscaled.scale = 0.0;
        let placed = place_framed(&saved(1400.0), frame, &[unscaled], &defaults);
        assert_eq!((placed.normal.size, placed.position_px), (tall.normal.size, tall.position_px));
        // At scale 2 the title bar takes twice the pixels.
        let dense = [Monitor::new(MonitorKey::new("Dense", [3200, 2000]), [0, 0], [3200, 2000], 2.0).with_work_px([0, 50], [3200, 1950])];
        let mut tall = Placement::new([1600.0, 1400.0], 2.0);
        tall.position_px = Some([0, 50]);
        assert_eq!(place_framed(&tall, frame, &dense, &defaults).normal.size, [1600.0, 975.0 - 28.0]);
    }

    #[test]
    fn a_zero_frame_matches_place_with_fractional_screen_room() {
        let monitors = [Monitor::new(MonitorKey::new("Main", [2048, 1152]), [0, 0], [2048, 1152], 1.0)];
        let defaults = Defaults::new([1440.0, 900.0], [800.0, 500.0]).with_screen_room([20.5; 2]);
        let saved = Placement::new([1600.0, 1400.0], 1.0);
        assert_eq!(place_framed(&saved, [0.0; 2], &monitors, &defaults), place(Some(&saved), &monitors, None, &defaults));
    }
}
