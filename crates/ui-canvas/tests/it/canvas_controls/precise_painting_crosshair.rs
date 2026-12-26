//! The precise painting crosshair (photocraft#16829, photocraft#16791): Painting Cursors = Precise, Caps Lock and Show
//! Only Crosshair While Painting give four arms round an empty gap with a dot on the hotspot, while a tip too small to
//! read shows as the small tip instead.

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, Cursor, PaintedCursor};
use craft_ui::canvas::ToolContext;
use craft_ui::canvas_controls::brush::{BrushCursor, BrushCursorOptions, BrushTip, PaintingCursor};
use craft_ui::primitives::painted_image;
use craft_ui::runtime::cursor::CursorBitmap;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Frames, trial};
use egui::{Pos2, Rect, Vec2};

/// The pointer of a brush tip `diameter` document units across at 100 %, under `options`, with Caps Lock `caps_lock`
/// and a stroke in progress while `painting`.
fn pointer(diameter: f64, options: BrushCursorOptions, caps_lock: bool, painting: bool) -> PaintedCursor {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    let view = CanvasView::new(rect, Point::new(200.0, 200.0), 1.0);
    let mut cx = ToolContext::new(rect, None);
    cx.caps_lock = caps_lock;
    let tip = BrushTip::round(diameter, diameter / 2.0);
    match BrushCursor::new(&tip).painting(painting).cursor(&cx, &options, &view) {
        Cursor::Painted(painted) => painted,
        other => panic!("a brush cursor is painted, got {other:?}"),
    }
}

/// The window image of `cursor` at `scale` device pixels per point, as the cursor service hands it over.
fn image(cursor: &PaintedCursor, scale: f32) -> CursorBitmap {
    let mut bitmap = None;
    Frames::new().frame(vec![], |ui| bitmap = painted_image(&Env::of(ui), cursor, scale));
    bitmap.expect("the pointer fits a cursor image")
}

/// The pixel `dx`, `dy` device pixels from the hotspot, as straight RGBA.
fn pixel(bitmap: &CursorBitmap, dx: i32, dy: i32) -> [u8; 4] {
    let [hx, hy] = bitmap.hotspot.map(i32::from);
    let at = usize::try_from(((hy + dy) * i32::from(bitmap.size[0]) + hx + dx) * 4).expect("inside the image");
    [bitmap.rgba[at], bitmap.rgba[at + 1], bitmap.rgba[at + 2], bitmap.rgba[at + 3]]
}

/// The pixel `along` device pixels from the hotspot along the unit step `axis`, and `across` to its side.
fn along(bitmap: &CursorBitmap, [x, y]: [i32; 2], along: i32, across: i32) -> [u8; 4] {
    pixel(bitmap, x * along + y * across, y * along + x * across)
}

fn luminance([r, g, b, _]: [u8; 4]) -> f32 {
    (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0
}

const AXES: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

#[trial]
fn precise_caps_lock_and_only_crosshair_while_painting_give_the_precise_crosshair() {
    let tip = 40.0;
    let normal = BrushCursorOptions::new(PaintingCursor::NormalBrushTip);
    assert_eq!(pointer(tip, BrushCursorOptions::new(PaintingCursor::Precise), false, false), PaintedCursor::PreciseCrosshair, "Precise");
    for painting in [PaintingCursor::Standard, PaintingCursor::NormalBrushTip, PaintingCursor::FullSizeBrushTip] {
        assert_eq!(pointer(tip, BrushCursorOptions::new(painting), true, false), PaintedCursor::PreciseCrosshair, "Caps Lock over {painting:?}");
    }
    let only = normal.show_only_crosshair_while_painting(true);
    assert_eq!(pointer(tip, only, false, true), PaintedCursor::PreciseCrosshair, "Show Only Crosshair While Painting, button down");
    assert!(matches!(pointer(tip, only, false, false), PaintedCursor::Circle { .. }), "the tip outline comes back on release");
}

#[trial]
fn a_tip_too_small_to_read_shows_as_a_small_tip_not_the_precise_crosshair() {
    // A tip under 3 points across keeps itself in sight inside clear arms (photocraft#13602); the precise crosshair
    // stays for Precise, Caps Lock and Show Only Crosshair While Painting.
    let tiny = pointer(1.0, BrushCursorOptions::new(PaintingCursor::NormalBrushTip), false, false);
    assert!(matches!(tiny, PaintedCursor::SmallTip { .. }), "the stand-in for an unreadable outline is the small tip, got {tiny:?}");
}

#[trial]
fn the_precise_crosshair_leaves_an_empty_gap_round_a_dot_on_the_hotspot() {
    for scale in [1.0_f32, 2.0] {
        let bitmap = image(&PaintedCursor::PreciseCrosshair, scale);
        let px = |points: f32| (points * scale).round() as i32;
        assert_eq!(bitmap.hotspot, bitmap.size.map(|side| side / 2), "{scale}x: the hotspot is the centre");
        assert!(pixel(&bitmap, 0, 0)[3] > 200, "{scale}x: a dot on the hotspot");
        for axis in AXES {
            assert_eq!(along(&bitmap, axis, px(2.0), 0)[3], 0, "{scale}x {axis:?}: the gap round the dot is empty");
            let arm = along(&bitmap, axis, px(6.0), 0);
            assert!(arm[3] > 200, "{scale}x {axis:?}: an arm beyond the gap");
            assert_eq!(along(&bitmap, axis, px(10.0), 0)[3], 0, "{scale}x {axis:?}: the arm ends");
            // The arm and its halo beside it: one dark and one light, so the arm reads on white and on black.
            let halo = along(&bitmap, axis, px(6.0), px(1.0));
            assert!(halo[3] > 100, "{scale}x {axis:?}: the arm has the theme's halo");
            assert!((luminance(arm) - luminance(halo)).abs() > 0.5, "{scale}x {axis:?}: arm {arm:?} against halo {halo:?}");
        }
    }
    // The plain crosshair stays solid through the centre.
    let plain = image(&PaintedCursor::Crosshair, 1.0);
    assert!(AXES.iter().all(|axis| along(&plain, *axis, 2, 0)[3] > 200), "the plain crosshair keeps its solid centre");
}
