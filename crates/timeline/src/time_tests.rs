//! Tick, TimeRange and TimeView.

use crate::time::{TICKS_PER_SECOND, Tick, TimeView, VIEW_EXTENT_PAST_END};
use craft_ui::testing::trial;

fn secs(s: i64) -> Tick {
    Tick(s * TICKS_PER_SECOND)
}

#[trial]
fn zoom_about_keeps_the_anchor_under_the_pointer() {
    // Content long enough that the span floor is the bare `MIN_ZOOM`.
    let long = secs(1_000_000);
    let mut view = TimeView::new(secs(10), 40.0);
    let anchor = secs(15);
    let x = view.x_of(anchor, 100.0);
    view.zoom_about_within(2.0, anchor, 1000.0, long);
    assert!(view.points_per_second > 40.0);
    assert!((view.x_of(anchor, 100.0) - x).abs() < 0.01);
    assert_eq!(view.time_at(x, 100.0), anchor);

    // The zoom stops at its limits.
    view.zoom_about_within(1e9, anchor, 1000.0, long);
    assert_eq!(view.points_per_second, TimeView::MAX_ZOOM);
    view.zoom_about_within(1e-12, anchor, 1000.0, long);
    assert_eq!(view.points_per_second, TimeView::least_zoom(long, 1000.0));

    // On short content zooming out stops where the whole span fills the view, above `MIN_ZOOM`.
    let short = secs(6);
    let mut view = TimeView::new(Tick::ZERO, 40.0);
    view.zoom_about_within(1e-12, Tick::ZERO, 1000.0, short);
    let floor = TimeView::least_zoom(short, 1000.0);
    assert!(floor > TimeView::MIN_ZOOM);
    assert_eq!(view.points_per_second, floor);
    let shown = 1000.0 / view.points_per_second;
    assert!(shown >= (short + VIEW_EXTENT_PAST_END).seconds() - 1e-6);

    // An anchor outside the view zooms about the middle; the start never goes below zero.
    let mut view = TimeView::new(secs(10), 40.0);
    view.zoom_about_within(2.0, secs(500), 1000.0, long);
    assert!((view.x_of(secs(500), 0.0) - 500.0).abs() < 0.01);
    let mut view = TimeView::new(Tick::ZERO, 40.0);
    view.zoom_about_within(0.5, secs(1), 1000.0, long);
    assert!(view.start >= Tick::ZERO);
}

#[trial]
#[allow(deprecated)]
fn the_deprecated_zoom_about_keeps_its_old_bare_min_zoom_floor() {
    // The three-argument form zooms about the anchor as before and only stops at `MIN_ZOOM`, even on short content.
    let mut view = TimeView::new(secs(10), 40.0);
    let anchor = secs(15);
    let x = view.x_of(anchor, 100.0);
    view.zoom_about(2.0, anchor, 1000.0);
    assert_eq!(view.points_per_second, 80.0);
    assert!((view.x_of(anchor, 100.0) - x).abs() < 0.01);
    view.zoom_about(1e9, anchor, 1000.0);
    assert_eq!(view.points_per_second, TimeView::MAX_ZOOM);
    let mut view = TimeView::new(Tick::ZERO, 40.0);
    view.zoom_about(1e-12, Tick::ZERO, 1000.0);
    assert_eq!(view.points_per_second, TimeView::MIN_ZOOM);
    assert!(TimeView::least_zoom(secs(6), 1000.0) > TimeView::MIN_ZOOM);
    view.zoom_about(f64::NAN, Tick::ZERO, 1000.0);
    assert_eq!(view.points_per_second, TimeView::MIN_ZOOM);
}

#[trial]
fn scroll_by_moves_by_points_and_stays_in_the_span() {
    // Guards the one scroll rule of the view and the panel's pan: the far end clamps too, not only zero.
    let end = secs(60);
    let mut view = TimeView::new(secs(10), 40.0);
    let x = view.x_of(secs(20), 0.0);
    view.scroll_by(80.0, end, 1000.0);
    assert!(view.start > secs(10));
    assert!((view.x_of(secs(20), 0.0) - (x - 80.0)).abs() < 0.01);

    view.scroll_by(-1e9, end, 1000.0);
    assert_eq!(view.start, Tick::ZERO);
    view.scroll_by(1e9, end, 1000.0);
    assert_eq!(view.start, view.max_start(end, 1000.0));

    let mut flat = TimeView::new(secs(10), 0.0);
    flat.scroll_by(80.0, end, 1000.0);
    assert_eq!(flat.start, secs(10));
}
