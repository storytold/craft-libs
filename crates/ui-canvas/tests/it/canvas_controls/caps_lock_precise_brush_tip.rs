//! Caps Lock swaps the painting cursor (photocraft#16830): Precise shows the brush-tip circle, the other settings the
//! crosshair, and Caps Lock off gives the setting's own cursor back.

use craft_behavior::kurbo::Point;
use craft_behavior::{CanvasView, Cursor, PaintedCursor};
use craft_ui::canvas::ToolContext;
use craft_ui::canvas_controls::brush::{BrushCursor, BrushCursorOptions, BrushTip, BrushTipOutline, PaintingCursor};
use craft_ui::testing::trial;
use egui::{Rect, pos2};

const SETTINGS: [PaintingCursor; 4] =
    [PaintingCursor::Standard, PaintingCursor::Precise, PaintingCursor::NormalBrushTip, PaintingCursor::FullSizeBrushTip];

fn room() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0))
}

/// A soft round tip whose full reach is wider than its 50 % outline, so Normal and Full Size differ.
fn tip() -> BrushTip {
    BrushTip::new(60.0, BrushTipOutline::round(20.0, 30.0))
}

fn cursor(painting: PaintingCursor, caps_lock: bool, centre: bool) -> Cursor {
    let mut cx = ToolContext::new(room(), None);
    cx.caps_lock = caps_lock;
    let view = CanvasView::new(room(), Point::new(200.0, 150.0), 1.0);
    BrushCursor::new(&tip()).centre(centre).cursor(&cx, &BrushCursorOptions::new(painting), &view)
}

fn crosshair() -> Cursor {
    Cursor::Painted(PaintedCursor::PreciseCrosshair)
}

#[trial]
fn precise_with_caps_lock_shows_the_normal_brush_tip() {
    for centre in [false, true] {
        let swapped = cursor(PaintingCursor::Precise, true, centre);
        assert!(matches!(swapped, Cursor::Painted(PaintedCursor::Circle { .. })), "Precise + Caps Lock is a circle, got {swapped:?}");
        assert_eq!(swapped, cursor(PaintingCursor::NormalBrushTip, false, centre), "the Normal Brush Tip ring, centre mark {centre}");
        assert_ne!(swapped, cursor(PaintingCursor::FullSizeBrushTip, false, centre), "not the Full Size ring");
    }
}

#[trial]
fn the_other_settings_show_the_crosshair_with_caps_lock() {
    for painting in [PaintingCursor::Standard, PaintingCursor::NormalBrushTip, PaintingCursor::FullSizeBrushTip] {
        assert_eq!(cursor(painting, true, false), crosshair(), "{painting:?} + Caps Lock");
    }
}

#[trial]
fn caps_lock_off_gives_each_setting_its_own_cursor_back() {
    for painting in SETTINGS {
        let off = cursor(painting, false, false);
        assert_ne!(off, cursor(painting, true, false), "{painting:?}: Caps Lock changes the cursor");
        assert_eq!(off == crosshair(), painting == PaintingCursor::Precise, "{painting:?} without Caps Lock: only Precise is the crosshair");
    }
}
