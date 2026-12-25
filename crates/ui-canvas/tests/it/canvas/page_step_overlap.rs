//! photocraft#16772: page keys and scrollbar tracks keep a 16-pixel strip of the old view.

use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{Axis, CanvasView, Granularity, MoveMods, NavMove};
use craft_ui::canvas::{Canvas, CanvasScrollbars, PageKey};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, Vec2, pos2};
use std::cell::Cell;
use std::rc::Rc;

const ROOM: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(1456.0, 800.0));
const DOCUMENT: Size = Size::new(12000.0, 10000.0);
/// The Shift step in points, sideways and up and down: 10 document pixels at 100 % on a 1x screen ([`PageKey::small_steps`]).
const SMALL: Vec2 = Vec2::splat(10.0);

#[trial]
fn page_keys_keep_sixteen_screen_pixels_at_every_zoom() {
    for zoom in [0.5, 1.0, 2.0, 4.0] {
        for (step, sign) in [(NavMove::PageUp, -1.0), (NavMove::PageDown, 1.0)] {
            for sideways in [false, true] {
                let mut view = CanvasView::new(ROOM, Point::new(1500.0, 1000.0), zoom);
                let before = view.center;
                let mods = MoveMods::new(false, sideways, Granularity::Unit);
                let key = PageKey::of(step, mods, ROOM.size(), SMALL).expect("a page key scrolls");
                assert!(key.apply(&mut view, DOCUMENT));
                let delta = view.center - before;
                let expected = sign * if sideways { 1440.0 } else { 784.0 } / zoom;
                assert_eq!(delta, if sideways { (expected, 0.0).into() } else { (0.0, expected).into() });
                assert_eq!(view.zoom, zoom);
            }
        }
    }
}

#[trial]
fn focused_canvas_page_keys_use_the_overlap() {
    for zoom in [1.0, 2.0] {
        let view = Rc::new(Cell::new(CanvasView::new(ROOM, Point::new(6000.0, 5000.0), zoom)));
        let shown = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let given = shown.get();
            let output = Canvas::new("Document").document(DOCUMENT).view(given).show_at(ui, ROOM, |_, _| {}).output;
            shown.set(output.view.unwrap_or(given));
        });
        fixture.room(ROOM.size()).settle().click_at(ROOM.center());
        for (key, modifiers, horizontal, sign) in [
            (Key::PageDown, Modifiers::NONE, false, 1.0),
            (Key::PageUp, Modifiers::NONE, false, -1.0),
            (Key::PageDown, Modifiers::COMMAND, true, 1.0),
            (Key::PageUp, Modifiers::COMMAND, true, -1.0),
        ] {
            let before = view.get();
            fixture.key(key, modifiers);
            let delta = view.get().center - before.center;
            let expected = sign * f64::from(if horizontal { before.rect.width() } else { before.rect.height() } - 16.0) / zoom;
            assert_eq!(delta, if horizontal { (expected, 0.0).into() } else { (0.0, expected).into() });
        }
    }
}

#[trial]
fn scrollbar_track_clicks_keep_the_same_overlap() {
    for zoom in [0.5, 1.0, 2.0] {
        for chrome in [false, true] {
            for axis in [Axis::X, Axis::Y] {
                for sign in [-1.0, 1.0] {
                    let view = Rc::new(Cell::new(CanvasView::new(ROOM, Point::new(6000.0, 5000.0), zoom)));
                    let shown = Rc::clone(&view);
                    let mut fixture = Fixture::new(move |ui| {
                        let mut next = shown.get();
                        let bars = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), DocRect::from_origin_size(Point::ZERO, DOCUMENT));
                        let bars = if chrome { bars.document_chrome() } else { bars };
                        bars.show_at(ui, ROOM);
                        shown.set(next);
                    });
                    fixture.room(ROOM.size()).settle();
                    let label = if axis == Axis::X { "Horizontal scroll bar" } else { "Vertical scroll bar" };
                    let track = fixture.by_label(label).expect("the scrollbar track").rect;
                    // Clear both the centred thumb and the document chrome's end arrows.
                    let at = if axis == Axis::X {
                        pos2(track.center().x + sign * track.width() * 0.3, track.center().y)
                    } else {
                        pos2(track.center().x, track.center().y + sign * track.height() * 0.3)
                    };
                    let before = view.get();
                    fixture.click_at(at);
                    let delta = view.get().center - before.center;
                    let expected = f64::from(sign) * if axis == Axis::X { 1440.0 } else { 784.0 } / zoom;
                    assert_eq!(delta, if axis == Axis::X { (expected, 0.0).into() } else { (0.0, expected).into() });
                }
            }
        }
    }
}

#[trial]
fn shift_page_keys_and_corner_keys_keep_their_existing_actions() {
    for step in [NavMove::PageUp, NavMove::PageDown] {
        for sideways in [false, true] {
            let mods = MoveMods::new(true, sideways, Granularity::Unit);
            let sign = if step == NavMove::PageUp { -1.0 } else { 1.0 };
            assert_eq!(
                PageKey::of(step, mods, ROOM.size(), SMALL),
                Some(PageKey::Scroll(if sideways { Vec2::new(sign * 10.0, 0.0) } else { Vec2::new(0.0, sign * 10.0) }))
            );
        }
    }
    assert_eq!(PageKey::of(NavMove::Start, MoveMods::PLAIN, ROOM.size(), SMALL), Some(PageKey::Start));
    assert_eq!(PageKey::of(NavMove::End, MoveMods::PLAIN, ROOM.size(), SMALL), Some(PageKey::End));
}

#[trial]
fn a_view_shorter_than_the_page_overlap_never_scrolls_backwards() {
    for step in [NavMove::PageUp, NavMove::PageDown] {
        assert_eq!(PageKey::of(step, MoveMods::PLAIN, Vec2::splat(8.0), SMALL), Some(PageKey::Scroll(Vec2::ZERO)));
    }
}
