//! A press held longer than the longest click: a slow, small drag moves what a click on a canvas control leaves alone,
//! where the drag moves it by the pointer's travel; a control whose drag jumps to the pointer keeps the click.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::geometry::CropBox;
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_ui::canvas::{Canvas, CropOverlay, RotateView, Rulers, SplitAt, SplitLayout, SplitViews};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Vec2, pos2, vec2};

const BY: Vec2 = Vec2::new(2.0, 2.0);

/// Slow clicks at `at`, one still and one that drifts by `drift`, each of which leaves `read` as it was; then a drag past
/// slop by `past`, which changes it.
fn only_a_drag_past_slop_changes<T: PartialEq + std::fmt::Debug>(fixture: &mut Fixture, at: Pos2, drift: Vec2, past: Vec2, read: impl Fn() -> T) {
    let before = read();
    for by in [Vec2::ZERO, drift] {
        fixture.advance(1.0).drag_slowly_at(at, by).settle();
        assert_eq!(read(), before, "a slow click that drifts by {by:?}");
    }
    fixture.advance(1.0).drag_at(at, past).settle();
    assert_ne!(read(), before, "a drag past slop");
}

/// A crop frame over a canvas, its value and the count of its edits.
struct Crop {
    fixture: Fixture,
    value: Rc<RefCell<CropBox>>,
    edits: Rc<Cell<usize>>,
    /// The middle of the canvas, inside the frame.
    middle: Pos2,
}

fn crop(start: CropBox, draws: bool) -> Crop {
    let (value, edits) = (Rc::new(RefCell::new(start)), Rc::new(Cell::new(0)));
    let (shown, count) = (value.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let _ = Canvas::new("Document").view(view).show(ui, |ui, body| {
            let mut value = shown.borrow_mut();
            let overlay = CropOverlay::new("Crop", Bind::bound(&mut *value));
            let overlay = if draws { overlay.default_frame() } else { overlay };
            count.set(count.get() + overlay.show_at(ui, body.rect).edit.events.len());
        });
    });
    let middle = fixture.settle().by_label("Document").expect("the canvas").center();
    Crop { fixture, value, edits, middle }
}

/// A slow drag smaller than slop moves the crop frame by the drag, wherever inside it begins; a slow click edits nothing.
#[trial]
fn a_slow_small_drag_moves_the_crop_frame() {
    let start = CropBox::upright(DocRect::new(100.0, 80.0, 300.0, 220.0));
    let moved = |from: Vec2| {
        let mut crop = crop(start, false);
        let at = crop.middle + from;
        crop.fixture.drag_at(at, BY).settle();
        crop.fixture.advance(1.0).drag_slowly_at(at, Vec2::ZERO).settle();
        assert_eq!(crop.edits.get(), 0, "a click edits nothing, a slow one included");
        crop.fixture.advance(1.0).drag_slowly_at(at, BY).settle();
        let end = *crop.value.borrow();
        assert!((end.rect.width() - start.rect.width()).abs() < 1e-6, "the frame keeps its size");
        end.rect.origin() - start.rect.origin()
    };
    let (one, other) = (moved(vec2(30.0, 20.0)), moved(vec2(-40.0, -10.0)));
    assert!(one.hypot() > 0.0 && (one - other).hypot() < 0.01, "the frame moves by the drag alone: {one:?} and {other:?}");
}

/// Inside a default frame, where a drag draws a new one, a slow click draws none.
#[trial]
fn a_slow_click_draws_no_crop_frame() {
    let start = CropBox::upright(DocRect::new(0.0, 0.0, 400.0, 300.0));
    let Crop { mut fixture, value, middle, .. } = crop(start, true);
    only_a_drag_past_slop_changes(&mut fixture, middle, BY, vec2(60.0, 40.0), || *value.borrow());
}

/// The compass turns by a drag past slop, not by a slow click on its rim, and the second press of a double click resets it
/// however long it is held.
#[trial]
fn a_slow_click_turns_no_compass_and_a_slow_double_click_resets_it() {
    const RIM: Rect = Rect { min: pos2(100.0, 100.0), max: pos2(200.0, 200.0) };
    let turn = Rc::new(RefCell::new(40.0));
    let shown = turn.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = Canvas::new("Document").show(ui, |ui, _| {
            let _ = RotateView::new("Rotation", Bind::bound(&mut *shown.borrow_mut()), false).show_at(ui, RIM);
        });
    });
    let at = RIM.center() + vec2(40.0, 0.0);
    only_a_drag_past_slop_changes(fixture.settle(), at, BY, vec2(0.0, 30.0), || *turn.borrow());
    fixture.advance(1.0).click_at(at).drag_slowly_at(at, BY).settle();
    assert_eq!(*turn.borrow(), 0.0, "a slow double click resets it");
}

/// A slow click on a split view's divider beside its middle leaves the split as it is.
#[trial]
fn a_slow_click_moves_no_split_divider() {
    let split = Rc::new(RefCell::new(SplitAt::default()));
    let id = Rc::new(Cell::new(None));
    let (shown, owner) = (split.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut at = shown.borrow().clone();
        let views = SplitViews::new("Views", SplitLayout::TwoUpVertical, Bind::bound(&mut at)).count(2).show_panes(ui, |ui, _, pane| {
            ui.allocate_rect(pane.rect, egui::Sense::hover());
        });
        owner.set(Some(views.output.edit.response.id));
        *shown.borrow_mut() = at;
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let id = id.get().expect("the split views");
    let divider = fixture.part_rect(id, craft_behavior::PartKey::new("divider").at(0)).expect("the divider");
    let beside = divider.center() + divider.size().min(Vec2::splat(8.0)) / 4.0;
    only_a_drag_past_slop_changes(&mut fixture, beside, BY, vec2(40.0, 40.0), || split.borrow().clone());
}

/// Rulers around a canvas, their zero point, the count of passes that reported a guide, and the corner of the view inside
/// them.
fn rulers() -> (Fixture, Rc<RefCell<Point>>, Rc<Cell<usize>>, Pos2) {
    let (zero, guides) = (Rc::new(RefCell::new(Point::ZERO)), Rc::new(Cell::new(0)));
    let content = Rc::new(Cell::new(Rect::NOTHING));
    let (shown, count, seen) = (zero.clone(), guides.clone(), content.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut zero = shown.borrow_mut();
        let strips = Rulers::new("Rulers", Bind::bound(&mut *zero));
        let out = Canvas::new("Document").with_rulers(Some(strips)).show(ui, |_, _| {});
        if let Some(rulers) = out.output.rulers {
            seen.set(rulers.content_rect());
            count.set(count.get() + usize::from(rulers.guide.is_some()));
        }
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    (fixture, zero, guides, content.get().min)
}

/// A slow click on a ruler strip that drifts over the strip's edge places no guide.
#[trial]
fn a_slow_click_on_a_ruler_strip_places_no_guide() {
    let (mut fixture, _, guides, inside) = rulers();
    for (strip, across) in [(vec2(200.0, -1.0), Vec2::Y), (vec2(-1.0, 200.0), Vec2::X)] {
        only_a_drag_past_slop_changes(&mut fixture, inside + strip, across * 2.0, across * 60.0, || guides.get());
    }
}

/// A slow click on the corner of the rulers that drifts over the corner's edge leaves the zero point where it is.
#[trial]
fn a_slow_click_on_the_ruler_corner_moves_no_zero_point() {
    let (mut fixture, zero, _, inside) = rulers();
    only_a_drag_past_slop_changes(&mut fixture, inside - Vec2::splat(1.0), BY, vec2(80.0, 60.0), || *zero.borrow());
}
