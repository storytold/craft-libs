//! Native Windows tool images choose bitmap scale independently of canvas geometry.

use super::{Os, PaintedCursor, RootEnv, Scale, ShellInfo, frames, linux, painted, trial};
use craft_ui::runtime::cursor::WindowsToolCursorScale;
use egui::{CustomCursorImage, Pos2};

/// A tool pointer drawn as strokes: a crosshair with a short stroke beside it.
fn strokes() -> Vec<Vec<Pos2>> {
    vec![
        vec![Pos2::new(-8.0, 0.0), Pos2::new(8.0, 0.0)],
        vec![Pos2::new(0.0, -8.0), Pos2::new(0.0, 8.0)],
        vec![Pos2::new(4.0, 4.0), Pos2::new(12.0, 4.0)],
    ]
}

fn image(shell: ShellInfo, native: f32, zoom: f32, setting: WindowsToolCursorScale, cursor: PaintedCursor) -> CustomCursorImage {
    let mut frames = frames(shell, native);
    let mut root = RootEnv::new().scale(Scale::new(zoom));
    root.values.set(setting);
    frames.root(root);
    frames.frame(Vec::new(), |_| {});
    painted(&mut frames, cursor).image.expect("the window receives the cursor bitmap")
}

fn same_image(a: &CustomCursorImage, b: &CustomCursorImage) {
    assert_eq!(a.size, b.size);
    assert_eq!(a.hotspot, b.hotspot);
    assert_eq!(a.rgba, b.rgba);
}

#[trial]
fn windows_tool_images_rasterise_the_same_art_at_one_or_two_times() {
    let windows = linux().os(Os::Windows);
    for cursor in [PaintedCursor::Hand, PaintedCursor::arrow(false), PaintedCursor::PreciseCrosshair, PaintedCursor::strokes(strokes())] {
        let snapped = |scale| image(windows.clone(), scale, 1.0, WindowsToolCursorScale::OneOrTwo, cursor.clone());
        let original = |scale| image(windows.clone(), scale, 1.0, WindowsToolCursorScale::Continuous, cursor.clone());

        let one = snapped(1.0);
        let two = snapped(1.5);
        same_image(&one, &snapped(1.25));
        same_image(&two, &snapped(1.75));
        same_image(&one, &original(1.0));
        same_image(&two, &original(2.0));
        assert_ne!(one.size, original(1.25).size);
        // A fixed antialiasing fringe surrounds the art, and the hotspot stays on an odd bitmap's centre pixel.
        assert!(two.size[0].abs_diff(2 * one.size[0]) <= 5);
        assert_eq!(two.hotspot.map(|position| 2 * position + 1), two.size);
    }
    // A tool pointer drawn as strokes looks as the same strokes did as an outline.
    let outline = image(windows.clone(), 1.0, 1.0, WindowsToolCursorScale::Continuous, PaintedCursor::outline(strokes()));
    same_image(&outline, &image(windows, 1.0, 1.0, WindowsToolCursorScale::Continuous, PaintedCursor::strokes(strokes())));
}

#[trial]
fn tool_bitmap_setting_leaves_brushes_other_scales_and_other_platforms_unchanged() {
    let windows = linux().os(Os::Windows);
    let compare = |shell: ShellInfo, native, zoom, cursor: PaintedCursor| {
        let before = image(shell.clone(), native, zoom, WindowsToolCursorScale::Continuous, cursor.clone());
        let after = image(shell, native, zoom, WindowsToolCursorScale::OneOrTwo, cursor);
        same_image(&before, &after);
    };
    for native in [1.25, 1.5, 1.75] {
        compare(windows.clone(), native, 1.0, PaintedCursor::circle(20.0));
        // A shaped brush tip is canvas geometry too, though it is drawn as the same kind of strokes as a tool pointer.
        compare(windows.clone(), native, 1.0, PaintedCursor::outline(strokes()));
    }
    compare(windows.clone(), 0.75, 1.0, PaintedCursor::Hand);
    compare(windows.clone(), 2.25, 1.0, PaintedCursor::Hand);
    compare(windows, 1.25, 2.0, PaintedCursor::Hand);
    compare(linux(), 1.25, 1.0, PaintedCursor::Hand);
    compare(linux().os(Os::Mac), 1.5, 1.0, PaintedCursor::Hand);
}
