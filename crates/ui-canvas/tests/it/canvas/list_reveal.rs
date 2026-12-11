//! Keyboard reveal in a list that overflows inside a zoomed canvas: the focused row ends wholly in view, whether the
//! list scrolls its own rows (a capped list) or leaves the scroll to the canvas's view (an uncapped one).

use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{CanvasView, keyed};
use craft_ui::canvas::{Canvas, ViewTarget};
use craft_ui::contract::{Props as _, ShowCollection as _, ShowContainer as _};
use craft_ui::list::{List, ListRow};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Where the canvas lies in the window: away from its origin, so a transform measured from the window's origin shows.
const CANVAS: Rect = Rect::from_min_max(Pos2::new(80.0, 60.0), Pos2::new(560.0, 380.0));

/// The canvas zoom: the list's rows show twice their laid-out size.
const ZOOM: f64 = 2.0;

/// The list's place in document units, from the canvas body's origin: narrow, so its rows fit across the view.
const LIST: Vec2 = Vec2::new(100.0, 2000.0);

const ROWS: usize = 40;

/// Whether `view` shows all of `row`: a row out of view may report bounds cut to nothing at the view's edge.
fn shows(view: Rect, row: Rect) -> bool {
    row.height() > 1.0 && view.expand(0.5).contains_rect(row)
}

/// A list of `ROWS` rows, capped at `max_rows` when given, in the body of a canvas zoomed to `ZOOM` through the body
/// transform, with the document's origin a little inside the canvas's top left. Returns the fixture and the view the
/// canvas reports each pass.
fn list_in_zoomed_canvas(list_id: Id, max_rows: Option<u16>) -> (Fixture, Rc<Cell<CanvasView>>) {
    // The document origin shows 20 points inside the canvas's top left.
    let centre = Point::new(f64::from(CANVAS.width() / 2.0 - 20.0) / ZOOM, f64::from(CANVAS.height() / 2.0 - 20.0) / ZOOM);
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, centre, ZOOM)));
    let shown = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        in_region(ui, CANVAS, |ui| {
            let mut given = shown.get();
            given.rect = ui.available_rect_before_wrap();
            let extent = DocRect::new(0.0, 0.0, f64::from(LIST.x), f64::from(LIST.y));
            let mut canvas = Canvas::new("Graph").document(ViewTarget::unbounded(extent)).view(given);
            if let Some(transform) = given.layer_transform() {
                canvas = canvas.transform(transform);
            }
            let out = canvas.show(ui, |ui, _| {
                let at = ui.available_rect_before_wrap().min;
                in_region(ui, Rect::from_min_size(at, LIST), |ui| {
                    let keys: Vec<usize> = (0..ROWS).collect();
                    let source = keyed(&keys, |key: &usize| *key);
                    let list = List::new("Rows").id(list_id);
                    let list = match max_rows {
                        Some(rows) => list.max_rows(rows),
                        None => list.natural_height(true),
                    };
                    let _ = list.show_items(ui, &source, &mut |key, _| ListRow::new(format!("Row {key}")));
                });
            });
            shown.set(out.output.view.unwrap_or(given));
        });
    });
    fixture.room(Vec2::new(640.0, 440.0));
    fixture.settle();
    (fixture, view)
}

/// Focuses the list on its first row with a click there.
fn focus_first_row(fixture: &mut Fixture) {
    let first = fixture.by_label("Row 0").expect("the first row is built");
    assert!(CANVAS.contains(first.center()), "the first row starts on the canvas: {:?}", first.rect);
    fixture.click(&first).settle();
}

/// A capped list owns its scroll inside the zoomed canvas: arrowing down past the rows it shows scrolls its rows so the
/// focused row lies wholly inside the list's visible rect, and that rect stays on the canvas.
#[trial]
fn arrowing_down_a_capped_list_in_a_zoomed_canvas_keeps_the_focused_row_in_the_list() {
    let list_id = Id::NULL.with("capped rows");
    let (mut fixture, view) = list_in_zoomed_canvas(list_id, Some(4));
    focus_first_row(&mut fixture);
    for row in 1..10 {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let list = fixture.node_of(list_id).expect("the list's node").rect;
        let focused = fixture.by_label(&format!("Row {row}")).expect("the focused row is built").rect;
        assert!(shows(list, focused), "row {row} lies inside the list's view: {focused:?} in {list:?}");
        assert!(shows(view.get().rect, focused), "row {row} lies on the canvas: {focused:?} in {:?}", view.get().rect);
    }
    assert!((view.get().zoom - ZOOM).abs() < 1e-9, "the reveal keeps the zoom: {:?}", view.get());
}

/// An uncapped list shares the zoomed canvas's view: arrowing down to a row below the canvas's viewport moves the view,
/// by screen points through the zoom, until the focused row shows wholly in the canvas.
#[trial]
fn arrowing_down_an_uncapped_list_in_a_zoomed_canvas_moves_the_view_to_the_focused_row() {
    let list_id = Id::NULL.with("uncapped rows");
    let (mut fixture, view) = list_in_zoomed_canvas(list_id, None);
    focus_first_row(&mut fixture);
    let start = view.get();
    let last = 12;
    for row in 1..=last {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let focused = fixture.by_label(&format!("Row {row}")).expect("the focused row is built").rect;
        assert!(shows(view.get().rect, focused), "row {row} shows wholly in the canvas: {focused:?} in {:?}", view.get().rect);
    }
    assert!(view.get().center.y > start.center.y, "the view moved down to the rows: {start:?} -> {:?}", view.get());
    assert!((view.get().zoom - ZOOM).abs() < 1e-9, "the reveal keeps the zoom: {:?}", view.get());
}
