//! photocraft#16773: Shift + Page Up / Page Down scroll 10 document pixels, rounded to whole device pixels, at any zoom
//! and display scaling; Cmd/Ctrl + Shift do the same sideways; the page keys without Shift keep their canvas page less
//! the 16-point overlap.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, PageKey};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// A focused canvas over a 3000 × 2000 document centred on (1500, 1000) at `zoom` (100 % = one device pixel per
/// document pixel) on a screen of `ppp`: how far the view centre moves, in document pixels, for `key` with `mods`, and
/// the page a key without Shift scrolls in document pixels: the canvas size less the 16-point overlap.
fn moved(ppp: f32, zoom: f64, key: Key, mods: Modifiers) -> ((f64, f64), (f64, f64)) {
    moved_at_aspect(1.0, ppp, zoom, key, mods)
}

/// [`moved`] for a view whose document pixels are drawn `aspect` times as wide as they are tall.
fn moved_at_aspect(aspect: f64, ppp: f32, zoom: f64, key: Key, mods: Modifiers) -> ((f64, f64), (f64, f64)) {
    moved_in_view(aspect, 0.0, ppp, zoom, key, mods)
}

/// [`moved_at_aspect`] for a view also turned `rotation` degrees clockwise.
fn moved_in_view(aspect: f64, rotation: f64, ppp: f32, zoom: f64, key: Key, mods: Modifiers) -> ((f64, f64), (f64, f64)) {
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let given = shown.get().unwrap_or_else(|| {
            let zoom = CanvasView::points_per_unit(zoom, ui.ctx().pixels_per_point());
            CanvasView::new(ui.available_rect_before_wrap(), Point::new(1500.0, 1000.0), zoom).aspect(aspect).rotation(rotation)
        });
        let canvas = Canvas::new("Document").document(Size::new(3000.0, 2000.0)).view(given).show(ui, |_, _| {});
        shown.set(Some(canvas.output.view.unwrap_or(given)));
    });
    fixture.pixels_per_point(ppp);
    fixture.settle();
    let canvas = fixture.by_role(Role::CANVAS)[0];
    fixture.click(&canvas);
    let before = view.get().expect("the canvas shows a view");
    fixture.key(key, mods);
    let after = view.get().expect("the canvas shows a view");
    let page = (f64::from(before.rect.width() - 16.0) / before.zoom, f64::from(before.rect.height() - 16.0) / before.zoom);
    ((after.center.x - before.center.x, after.center.y - before.center.y), page)
}

/// Rounds to 1/1000 of a document pixel, so a step that went through points compares exactly.
fn round(d: (f64, f64)) -> (f64, f64) {
    ((d.0 * 1000.0).round() / 1000.0, (d.1 * 1000.0).round() / 1000.0)
}

#[trial]
fn shift_page_keys_scroll_ten_document_pixels_rounded_to_whole_device_pixels() {
    let shift_cmd = Modifiers::SHIFT | Modifiers::COMMAND;
    for ppp in [1.0, 1.25, 2.0] {
        // 25 %: 2.5 device pixels round to 3, which are 12 document pixels.
        for (zoom, step) in [(0.25, 12.0), (0.5, 10.0), (1.0, 10.0), (2.0, 10.0), (4.0, 10.0)] {
            // A 3000 × 2000 document at 25 % fits a small canvas, which then has nothing to scroll.
            if zoom < 0.5 && ppp > 1.0 {
                continue;
            }
            let at = format!("{}x display scale, {} % zoom", ppp, zoom * 100.0);
            assert_eq!(round(moved(ppp, zoom, Key::PageDown, Modifiers::SHIFT).0), (0.0, step), "Shift+Page Down, {at}");
            assert_eq!(round(moved(ppp, zoom, Key::PageUp, Modifiers::SHIFT).0), (0.0, -step), "Shift+Page Up, {at}");
            assert_eq!(round(moved(ppp, zoom, Key::PageDown, shift_cmd).0), (step, 0.0), "Ctrl+Shift+Page Down, {at}");
            assert_eq!(round(moved(ppp, zoom, Key::PageUp, shift_cmd).0), (-step, 0.0), "Ctrl+Shift+Page Up, {at}");
        }
    }
}

/// With non-square pixels (a pixel aspect of 2: a document pixel drawn twice as wide as it is tall) Shift still scrolls
/// 10 document pixels sideways, not 5, and up and down as before.
#[trial]
fn shift_page_keys_scroll_ten_document_pixels_with_non_square_pixels() {
    let shift_cmd = Modifiers::SHIFT | Modifiers::COMMAND;
    for (ppp, zoom) in [(1.0, 1.0), (2.0, 1.0), (1.0, 2.0)] {
        let at = format!("{ppp}x display scale, {} % zoom, aspect 2", zoom * 100.0);
        assert_eq!(round(moved_at_aspect(2.0, ppp, zoom, Key::PageDown, shift_cmd).0), (10.0, 0.0), "Ctrl+Shift+Page Down, {at}");
        assert_eq!(round(moved_at_aspect(2.0, ppp, zoom, Key::PageUp, shift_cmd).0), (-10.0, 0.0), "Ctrl+Shift+Page Up, {at}");
        assert_eq!(round(moved_at_aspect(2.0, ppp, zoom, Key::PageDown, Modifiers::SHIFT).0), (0.0, 10.0), "Shift+Page Down, {at}");
        assert_eq!(round(moved_at_aspect(2.0, ppp, zoom, Key::PageUp, Modifiers::SHIFT).0), (0.0, -10.0), "Shift+Page Up, {at}");
    }
}

#[trial]
fn page_keys_without_shift_still_scroll_a_canvas_page() {
    for (ppp, zoom) in [(1.0, 1.0), (1.25, 2.0), (2.0, 2.0)] {
        let (down, page) = moved(ppp, zoom, Key::PageDown, Modifiers::NONE);
        assert_eq!(round(down), round((0.0, page.1)), "Page Down at {ppp}x, {zoom}");
        let (right, page) = moved(ppp, zoom, Key::PageDown, Modifiers::COMMAND);
        assert_eq!(round(right), round((page.0, 0.0)), "Ctrl+Page Down at {ppp}x, {zoom}");
    }
}

#[trial]
fn the_small_step_is_whole_device_pixels_and_never_zero() {
    assert_eq!(PageKey::small_step(1.0, 1.0), 10.0);
    // 125 % display scaling at 100 %: 10 device pixels are 8 points.
    assert_eq!(PageKey::small_step(0.8, 1.25), 8.0);
    // 25 % on a 1x screen: 2.5 device pixels round to 3.
    assert_eq!(PageKey::small_step(0.25, 1.0), 3.0);
    // A tiny zoom still steps one device pixel; bad numbers do not panic or make the step zero.
    assert_eq!(PageKey::small_step(0.001, 2.0), 0.5);
    for (zoom, ppp) in [(f64::NAN, 1.0), (f64::INFINITY, 1.0), (1.0, 0.0), (1.0, f32::NAN), (-1.0, 1.0)] {
        let step = PageKey::small_step(zoom, ppp);
        assert!(step.is_finite() && step > 0.0, "{zoom} {ppp}: {step}");
    }
}

#[trial]
fn the_sideways_small_step_follows_the_pixel_aspect() {
    let view = |aspect: f64| CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)), Point::ZERO, 1.0).aspect(aspect);
    assert_eq!(PageKey::small_steps(&view(1.0), 1.0), egui::vec2(10.0, 10.0));
    // A document pixel twice as wide: 10 of them sideways are 20 points; up and down stay 10.
    assert_eq!(PageKey::small_steps(&view(2.0), 1.0), egui::vec2(20.0, 10.0));
    assert_eq!(PageKey::small_steps(&view(0.5), 2.0), egui::vec2(5.0, 10.0));
    // An aspect that is not a positive number steps as a square pixel.
    for aspect in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(PageKey::small_steps(&view(aspect), 1.0), egui::vec2(10.0, 10.0), "aspect {aspect}");
    }
}

/// autocraft-bot on craft-libs#9058: in a turned view with non-square pixels a Shift step is still 10 document pixels
/// along either screen axis. At a quarter turn screen x runs along the document's y axis, which is drawn without the
/// aspect, so sideways is 10 points there and up and down 20.
#[trial]
fn shift_page_keys_scroll_ten_document_pixels_in_a_turned_view_with_non_square_pixels() {
    let shift_cmd = Modifiers::SHIFT | Modifiers::COMMAND;
    for rotation in [0.0, 90.0, 180.0, 270.0] {
        for (key, mods, what) in [
            (Key::PageDown, shift_cmd, "Ctrl+Shift+Page Down"),
            (Key::PageUp, shift_cmd, "Ctrl+Shift+Page Up"),
            (Key::PageDown, Modifiers::SHIFT, "Shift+Page Down"),
            (Key::PageUp, Modifiers::SHIFT, "Shift+Page Up"),
        ] {
            let (dx, dy) = round(moved_in_view(2.0, rotation, 1.0, 1.0, key, mods).0);
            let length = dx.hypot(dy);
            assert!((length - 10.0).abs() < 1e-9, "{what} at {rotation} degrees, aspect 2: moved ({dx}, {dy}), {length} document pixels");
        }
    }
}

/// The per-axis steps behind it: each screen axis steps 10 times the screen length of one document pixel along it,
/// rounded to whole device pixels.
#[trial]
fn the_small_steps_follow_the_rotation_and_the_pixel_aspect() {
    let view = |rotation: f64| {
        CanvasView::new(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)), Point::ZERO, 1.0).aspect(2.0).rotation(rotation)
    };
    for rotation in [0.0, 180.0, -180.0] {
        assert_eq!(PageKey::small_steps(&view(rotation), 1.0), egui::vec2(20.0, 10.0), "{rotation} degrees");
    }
    for rotation in [90.0, 270.0, -90.0] {
        assert_eq!(PageKey::small_steps(&view(rotation), 1.0), egui::vec2(10.0, 20.0), "{rotation} degrees");
    }
    // Turned 30 degrees, one screen point sideways crosses (cos 30 / 2, sin 30) = 0.661 document pixels and one point
    // down (sin 30 / 2, cos 30) = 0.901: 10 document pixels are 15.12 and 11.09 points, which round to 15 and 11
    // device pixels, a step of 9.92 document pixels either way.
    assert_eq!(PageKey::small_steps(&view(30.0), 1.0), egui::vec2(15.0, 11.0));
    // A zoom that is not a positive number steps one device pixel each way, as before.
    for zoom in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut bad = view(90.0);
        bad.zoom = zoom;
        assert_eq!(PageKey::small_steps(&bad, 2.0), egui::vec2(0.5, 0.5), "zoom {zoom}");
    }
}
