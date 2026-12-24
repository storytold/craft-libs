//! The widest brush outline an app asks for (photocraft#25361): a wider tip shows the precise crosshair.

use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{CanvasView, Cursor, PaintedCursor};
use craft_ui::canvas::ToolContext;
use craft_ui::canvas_controls::brush::{BrushCursor, BrushCursorOptions, BrushTip, BrushTipOutline, PaintingCursor, TipRings};
use craft_ui::testing::trial;
use egui::{Pos2, Rect, Vec2};

/// The limit these tests set, in points.
const LIMIT: f32 = 100.0;

/// Whether `tip` at `zoom` shows the precise crosshair under `options`.
fn crosshair(tip: &BrushTip, options: BrushCursorOptions, zoom: f64) -> bool {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0));
    let view = CanvasView::new(rect, Point::new(200.0, 200.0), zoom);
    let cursor = BrushCursor::new(tip).cursor(&ToolContext::new(rect, None), &options, &view);
    cursor == Cursor::Painted(PaintedCursor::PreciseCrosshair)
}

fn limited(painting: PaintingCursor) -> BrushCursorOptions {
    BrushCursorOptions::new(painting).max_outline(LIMIT)
}

#[trial]
fn a_tip_wider_than_the_limit_on_screen_shows_the_precise_crosshair() {
    let normal = limited(PaintingCursor::NormalBrushTip);
    for (diameter, zoom, over) in [(100.0, 1.0, false), (101.0, 1.0, true), (200.0, 0.5, false), (202.0, 0.5, true)] {
        let cell = BrushTip::new(diameter, BrushTipOutline::pixels(DocRect::new(0.0, 0.0, diameter, diameter), true));
        for tip in [BrushTip::round(diameter, diameter / 2.0), cell] {
            assert_eq!(crosshair(&tip, normal, zoom), over, "{diameter} at {zoom}x: {tip:?}");
        }
    }
    let huge = BrushTip::round(5000.0, 2500.0);
    assert!(!crosshair(&huge, BrushCursorOptions::new(PaintingCursor::NormalBrushTip), 1.0), "no limit unless the app sets one");
    assert!(!crosshair(&huge, limited(PaintingCursor::Standard), 1.0), "Standard draws no outline to limit");
}

#[trial]
fn full_size_reads_the_outline_it_draws() {
    let [normal, full] = [PaintingCursor::NormalBrushTip, PaintingCursor::FullSizeBrushTip].map(limited);
    let soft = BrushTip::new(80.0, BrushTipOutline::round(40.0, 60.0));
    assert!(crosshair(&soft, full, 1.0), "a soft tip reaches beyond its diameter");
    assert!(!crosshair(&soft, normal, 1.0), "Normal reads the diameter");
    // Rings are not recentred: one off the centre is as wide as its points span, not twice its farthest one.
    let traced = |left: f32| {
        let ring = vec![[left, 0.0], [0.0, 0.2], [1.0, 0.0], [0.0, -0.2]];
        BrushTip::new(110.0, BrushTipOutline::traced(TipRings::new(vec![]), TipRings::new(vec![ring])))
    };
    assert!(!crosshair(&traced(-0.3), full, 1.0), "an off-centre ring narrower than the limit");
    assert!(crosshair(&traced(-1.0), full, 1.0), "a centred ring of the same tip");
}
