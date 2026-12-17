//! Whether a window fits its monitor, and the part of a window the user can see and reach.
//!
//! egui doesn't expose the monitor's work area (the screen less the taskbar, Dock or panel), only
//! the monitor's size and the window's position on the desktop. [`TASKBAR`] is the room kept free
//! at the monitor's bottom edge. A window can be larger than its display, and menus sized by the
//! window's content rect then run under the taskbar: [`visible_part`] is the content rect cut to
//! the monitor less that room.

use craft_behavior::{Monitor, placement::monitor_of};
use egui::{Rect, Vec2, ViewportInfo, pos2, vec2};

/// Room kept free at the monitor's bottom edge for a taskbar or Dock egui can't see (the Windows
/// taskbar is 40–48 pt tall; a bottom Dock about as much).
// pc: crates/ui-egui/src/work_area.rs:17 `TASKBAR`.
pub const TASKBAR: f32 = 48.0;
/// Below this, the guess about where the monitor is went wrong: use the whole window.
const MIN_VISIBLE: f32 = 160.0;

/// Whether a window of outer size `outer` fits `monitor`: `outer.x <= monitor.x + 0.5` and
/// `outer.y <= monitor.y - TASKBAR + 0.5`.
// pc: crates/ui-egui/src/work_area.rs:100 `fits`.
pub fn fits(outer: Vec2, monitor: Vec2) -> bool {
    outer.x <= monitor.x + 0.5 && outer.y <= monitor.y - TASKBAR + 0.5
}

/// How the window is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    /// Neither maximized nor full screen.
    Normal,
    /// Maximized.
    Maximized,
    /// Full screen, which covers the taskbar on purpose: all of it can be seen.
    FullScreen,
}

impl WindowState {
    /// The state `info` reports.
    pub fn of(info: &ViewportInfo) -> Self {
        if info.fullscreen == Some(true) {
            Self::FullScreen
        } else if info.maximized == Some(true) {
            Self::Maximized
        } else {
            Self::Normal
        }
    }
}

/// The part of `content` that is visible on a monitor of size `monitor` for a window in `state` with inner rect
/// `inner` (the content's rect on the desktop), both in egui points; the whole of `content` when the monitor is
/// unknown or the input makes no sense.
// pc: crates/ui-egui/src/work_area.rs:24 `visible_part`.
pub fn visible_part(content: Rect, monitor: Option<Vec2>, inner: Option<Rect>, state: WindowState) -> Rect {
    let Some(m) = monitor else { return content };
    if state == WindowState::FullScreen || !m.x.is_finite() || !m.y.is_finite() || m.x < 1.0 || m.y < 1.0 {
        return content;
    }
    // A maximized window is usually inside the work area already, but not always (#3737): on X11
    // a window manager that doesn't reserve a panel's space (a panel without a strut) maximizes it
    // to the whole monitor, and the panel then covers its bottom. Where the window is known, it is
    // checked like any other; only a maximized window with no position (Wayland) is taken to fit.
    if state == WindowState::Maximized && inner.is_none() {
        return content;
    }
    // #3737: Wayland never tells a window where it is, so egui has no `inner_rect` there, only the
    // monitor's size. A window bigger than the monitor less the taskbar still runs under it
    // wherever it is: at best its content starts at the monitor's top, so at most that much of it
    // can be seen.
    let Some(inner) = inner else {
        let room = vec2(m.x, m.y - TASKBAR);
        return trusted(content, Rect::from_min_size(content.min, room));
    };
    if !inner.min.is_finite() || !inner.max.is_finite() {
        return content;
    }
    // Only the monitor's size is known, not where it is on the desktop: assume monitors tile the
    // desktop by their size (true for one monitor, and for side-by-side ones of the same size).
    let c = inner.center();
    let origin = pos2((c.x / m.x).floor() * m.x, (c.y / m.y).floor() * m.y);
    let screen = Rect::from_min_size(origin, m);
    let usable = Rect::from_min_max(screen.min, pos2(screen.max.x, screen.max.y - TASKBAR));
    // Desktop → window coordinates.
    let shift = content.min - inner.min;
    trusted(content, usable.translate(shift))
}

/// The visible part when the host knows the actual desktop layout. Monitor positions
/// are in physical pixels, while the window rectangle uses the current UI scale.
pub fn visible_part_on_monitors(content: Rect, inner: Rect, pixels_per_point: f32, monitors: &[Monitor]) -> Option<Rect> {
    if !inner.is_finite() || !pixels_per_point.is_finite() || pixels_per_point <= 0.0 {
        return None;
    }
    let window_px = Rect::from_min_max(inner.min * pixels_per_point, inner.max * pixels_per_point);
    let monitor = monitor_of(monitors, window_px)?;
    let mut work = monitor.points_at(pixels_per_point);
    if let Some(([x, y], [w, h])) = monitor.work_px {
        work = Rect::from_min_size(pos2(x as f32, y as f32) / pixels_per_point, vec2(w as f32, h as f32) / pixels_per_point);
    } else {
        work.max.y -= TASKBAR;
    }
    Some(trusted(content, work.translate(content.min - inner.min)))
}

/// The visible part of a macOS window, using AppKit's desktop layout and each screen's work area.
#[cfg(all(feature = "appkit", target_os = "macos"))]
pub fn visible_part_on_appkit_screens(content: Rect, inner: Rect, zoom: f32) -> Option<Rect> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let screens = NSScreen::screens(MainThreadMarker::new()?);
    let primary = screens.firstObject()?.frame();
    visible_part_in_appkit_layout(
        content,
        inner,
        zoom,
        primary.origin.y + primary.size.height,
        screens.iter().map(|screen| (screen.frame(), screen.visibleFrame())),
    )
}

#[cfg(all(feature = "appkit", target_os = "macos"))]
fn visible_part_in_appkit_layout(
    content: Rect,
    inner: Rect,
    zoom: f32,
    primary_top: f64,
    screens: impl Iterator<Item = (objc2_foundation::NSRect, objc2_foundation::NSRect)>,
) -> Option<Rect> {
    if !inner.is_finite() || !inner.is_positive() || !zoom.is_finite() || zoom <= 0.0 {
        return None;
    }
    // winit flips AppKit's y axis about the primary screen. egui divides those desktop
    // points by its zoom factor when it reports the viewport's inner rect.
    let appkit_rect = |rect: objc2_foundation::NSRect| {
        Rect::from_min_size(
            pos2(rect.origin.x as f32, (primary_top - rect.origin.y - rect.size.height) as f32),
            vec2(rect.size.width as f32, rect.size.height as f32),
        )
    };
    let window = Rect::from_min_max(inner.min * zoom, inner.max * zoom);
    let shift = content.min - inner.min;
    let mut visible: Vec<_> = screens
        .filter_map(|(screen, work)| {
            let overlap = window.intersect(appkit_rect(screen));
            if !overlap.is_positive() {
                return None;
            }
            // Clip in the window's original coordinates so fractional zoom cannot round a content edge inward.
            let visible = content.intersect((appkit_rect(work) / zoom).translate(shift));
            visible.is_positive().then_some((overlap.area(), visible))
        })
        .collect();
    let best = visible.iter().enumerate().max_by(|(_, a), (_, b)| a.0.total_cmp(&b.0))?.0;
    let (_, mut safe) = visible.swap_remove(best);
    // Keep one safe rectangle for the viewport. Join additional displays when their shared band leaves more room.
    while let Some((at, joined)) = visible
        .iter()
        .enumerate()
        .filter_map(|(at, &(_, next))| shared_band(safe, next).map(|joined| (at, joined)))
        .filter(|(_, joined)| joined.area() > safe.area())
        .max_by(|(_, a), (_, b)| a.area().total_cmp(&b.area()))
    {
        visible.swap_remove(at);
        safe = joined;
    }
    Some(safe)
}

/// A rectangle covered by both work areas together, with no gaps across a display seam.
#[cfg(all(feature = "appkit", target_os = "macos"))]
fn shared_band(a: Rect, b: Rect) -> Option<Rect> {
    let span = a.union(b);
    let shared = a.intersect(b);
    if shared.width() >= 0.0 && shared.height() > 0.0 {
        let horizontal = Rect::from_min_max(pos2(span.left(), shared.top()), pos2(span.right(), shared.bottom()));
        let vertical = Rect::from_min_max(pos2(shared.left(), span.top()), pos2(shared.right(), span.bottom()));
        return Some(if horizontal.area() >= vertical.area() { horizontal } else { vertical });
    }
    (shared.height() == 0.0 && shared.width() > 0.0).then(|| Rect::from_min_max(pos2(shared.left(), span.top()), pos2(shared.right(), span.bottom())))
}

/// `content` cut to `usable`, unless that leaves too little to be a sensible guess.
fn trusted(content: Rect, usable: Rect) -> Rect {
    let visible = content.intersect(usable);
    if !visible.is_positive() || visible.height() < MIN_VISIBLE.min(content.height()) || visible.width() < MIN_VISIBLE.min(content.width()) {
        return content;
    }
    visible
}

#[cfg(test)]
mod tests {
    use super::*;
    use WindowState::{FullScreen, Maximized, Normal};

    const MONITOR: Vec2 = vec2(1366.0, 768.0);

    fn window(x: f32, y: f32, w: f32, h: f32) -> (Rect, Rect) {
        (Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h)), Rect::from_min_size(pos2(x, y), vec2(w, h)))
    }

    #[cfg(all(feature = "appkit", target_os = "macos"))]
    #[test]
    fn appkit_work_area_keeps_the_left_edge_on_a_wider_second_display() {
        use objc2_foundation::{NSPoint, NSRect, NSSize};

        let rect = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let primary = rect(0.0, 0.0, 1512.0, 982.0);
        let external = rect(1512.0, -98.0, 1920.0, 1080.0);
        let work = rect(1512.0, -58.0, 1920.0, 1018.0);
        for zoom in [1.0, 1.25] {
            let (content, inner) = window(1793.0 / zoom, 53.0 / zoom, 1440.0 / zoom, 920.0 / zoom);
            assert_eq!(visible_part_in_appkit_layout(content, inner, zoom, 982.0, [(primary, primary), (external, work)].into_iter()), Some(content));
        }
    }

    #[cfg(all(feature = "appkit", target_os = "macos"))]
    #[test]
    fn appkit_work_area_keeps_room_on_both_sides_of_a_spanning_window() {
        use objc2_foundation::{NSPoint, NSRect, NSSize};

        let rect = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let primary = rect(0.0, 0.0, 1512.0, 982.0);
        let external = rect(1512.0, -98.0, 1920.0, 1080.0);
        let primary_work = rect(0.0, 0.0, 1512.0, 892.0);
        for zoom in [1.0, 1.25] {
            let (content, inner) = window(1320.0 / zoom, 53.0 / zoom, 1440.0 / zoom, 920.0 / zoom);
            let safe =
                |work, second| visible_part_in_appkit_layout(content, inner, zoom, 982.0, [(primary, work), (second, second)].into_iter()).unwrap();
            assert_eq!(safe(primary, external), content);
            let band = safe(primary_work, external);
            assert_eq!(band.left(), content.left());
            assert_eq!(band.right(), content.right());
            assert_eq!(band.bottom(), content.bottom());
            assert!(band.top() > content.top() && band.top() < 132.0 / zoom, "the usable band includes the toolbar");
            let with_gap = safe(primary, rect(1532.0, -98.0, 1920.0, 1080.0));
            assert!(with_gap.left() > 192.0 / zoom, "the safe rect does not join across the gap: {with_gap:?}");
        }
    }

    #[test]
    fn a_window_taller_than_its_display_is_cut_at_the_taskbar() {
        // 1440 × 900 at the desktop origin on 1366 × 768: right and bottom are off-screen.
        let (content, inner) = window(0.0, 0.0, 1440.0, 900.0);
        assert_eq!(visible_part(content, Some(MONITOR), Some(inner), Normal), Rect::from_min_max(pos2(0.0, 0.0), pos2(1366.0, 768.0 - TASKBAR)));
        // Below a 31 pt title bar, a full-height window reaches under the taskbar.
        let (content, inner) = window(0.0, 31.0, 1366.0, 737.0);
        assert_eq!(visible_part(content, Some(MONITOR), Some(inner), Normal).bottom(), 768.0 - TASKBAR - 31.0);
        // A small window clear of the taskbar is all visible.
        let (content, inner) = window(100.0, 80.0, 800.0, 500.0);
        assert_eq!(visible_part(content, Some(MONITOR), Some(inner), Normal), content);
        // On a second monitor to the right, the same.
        let (content, inner) = window(1366.0 + 100.0, 0.0, 1440.0, 900.0);
        assert_eq!(visible_part(content, Some(MONITOR), Some(inner), Normal).bottom(), 768.0 - TASKBAR);
    }

    #[test]
    fn a_staggered_monitors_window_keeps_its_visible_top_left_corner() {
        let m = Monitor::new(craft_behavior::MonitorKey::new("secondary", [1920, 1200]), [1200, 770], [1920, 1200], 1.0)
            .with_work_px([1200, 770], [1920, 1156]);
        for scale in [1.0, 1.5] {
            let content = Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1156.0) / scale);
            let inner = content.translate(vec2(1200.0, 770.0) / scale);
            assert_eq!(visible_part_on_monitors(content, inner, scale, std::slice::from_ref(&m)), Some(content));
        }
    }

    #[test]
    fn a_menu_keeps_its_client_anchor_on_an_offset_portrait_monitor() {
        let laptop = Monitor::new(craft_behavior::MonitorKey::new("laptop", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
        let portrait = Monitor::new(craft_behavior::MonitorKey::new("portrait", [1080, 1920]), [1920, -240], [1080, 1920], 1.5)
            .with_work_px([1920, -240], [1080, 1872]);
        let monitors = [laptop, portrait];
        for scale in [1.0, 1.5] {
            let content = Rect::from_min_size(pos2(0.0, 0.0), vec2(1040.0, 1100.0) / scale);
            let inner = content.translate(vec2(1920., -240.) / scale);
            assert_eq!(visible_part_on_monitors(content, inner, scale, &monitors), Some(content));
            assert!(visible_part(content, Some(vec2(1080., 1920.) / scale), Some(inner), Normal).left() > 0.);
        }
    }

    #[test]
    fn maximized_unknown_or_nonsense_input_keeps_the_window() {
        let (content, inner) = window(0.0, 0.0, 1440.0, 900.0);
        assert_eq!(visible_part(content, Some(MONITOR), Some(inner), FullScreen), content, "full screen covers the taskbar on purpose");
        assert_eq!(visible_part(content, None, Some(inner), Normal), content);
        assert_eq!(visible_part(content, Some(vec2(f32::NAN, 768.0)), Some(inner), Normal), content);
        assert_eq!(visible_part(content, Some(vec2(0.0, 0.0)), Some(inner), Normal), content);
        assert_eq!(visible_part(content, Some(MONITOR), Some(Rect::from_min_size(pos2(f32::INFINITY, 0.0), vec2(10.0, 10.0))), Normal), content);
        // A guess that would leave almost nothing visible is not trusted.
        let (content, inner) = window(0.0, 600.0, 1000.0, 300.0);
        assert_eq!(visible_part(content, Some(MONITOR), Some(inner), Normal), content);
    }

    #[test]
    fn a_maximized_window_under_a_panel_is_still_cut_at_the_taskbar() {
        // #3737, X11: the window manager maximized the window to the whole 1920 × 1080 monitor
        // without reserving the bottom panel's space, so the panel covers it.
        for scale in [1.0_f32, 1.5] {
            let monitor = vec2(1920.0, 1080.0) / scale;
            let content = Rect::from_min_size(pos2(0.0, 0.0), monitor);
            let bottom = monitor.y - TASKBAR;
            assert_eq!(visible_part(content, Some(monitor), Some(content), Maximized).bottom(), bottom, "at {scale}×");
            // A window manager that reserves the panel: the maximized window already ends above it.
            let fitted = Rect::from_min_size(pos2(0.0, 0.0), vec2(monitor.x, bottom));
            assert_eq!(visible_part(fitted, Some(monitor), Some(fitted), Maximized), fitted, "at {scale}×");
            // Full screen is meant to cover the panel.
            assert_eq!(visible_part(content, Some(monitor), Some(content), FullScreen), content, "at {scale}×");
        }
    }

    #[test]
    fn an_unknown_window_position_still_keeps_clear_of_the_taskbar() {
        // #3737, Wayland: only the monitor's size is known. A window taller than the monitor less
        // the taskbar can be seen at most down to there, wherever it is.
        let content = Rect::from_min_size(pos2(0.0, 0.0), vec2(1366.0, 740.0));
        assert_eq!(visible_part(content, Some(MONITOR), None, Normal), Rect::from_min_max(pos2(0.0, 0.0), pos2(1366.0, 768.0 - TASKBAR)));
        let big = Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0));
        assert_eq!(visible_part(big, Some(MONITOR), None, Normal), Rect::from_min_max(pos2(0.0, 0.0), pos2(1366.0, 768.0 - TASKBAR)));
        // One that fits, or a maximized one, is all visible.
        let small = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
        assert_eq!(visible_part(small, Some(MONITOR), None, Normal), small);
        assert_eq!(visible_part(content, Some(MONITOR), None, Maximized), content);
        assert_eq!(visible_part(content, Some(MONITOR), None, FullScreen), content);
    }
}
