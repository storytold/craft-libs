//! A press held longer than the longest click: a slow, small drag moves what a click on a canvas control leaves alone,
//! and a click that acts still acts.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::geometry::CropBox;
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_ui::canvas::{Canvas, CropOverlay, RotateView, SplitAt, SplitLayout, SplitViews};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2, pos2, vec2};

const BY: Vec2 = Vec2::new(2.0, 2.0);

#[trial]
fn a_slow_small_drag_moves_the_crop_frame() {
    let start = CropBox::upright(DocRect::new(100.0, 80.0, 300.0, 220.0));
    let crop = Rc::new(RefCell::new(start));
    let shown = crop.clone();
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let _ = Canvas::new("Document").view(view).show(ui, |ui, body| {
            let _ = CropOverlay::new("Crop", Bind::bound(&mut *shown.borrow_mut())).show_at(ui, body.rect);
        });
    });
    let at = fixture.settle().by_label("Document").expect("the canvas").center() + vec2(30.0, 20.0);
    fixture.drag_at(at, BY).settle();
    assert_eq!(*crop.borrow(), start, "a click moves nothing");
    fixture.advance(1.0).drag_slowly_at(at, BY).settle();
    assert_ne!(crop.borrow().rect.origin(), start.rect.origin());
    assert!((crop.borrow().rect.width() - start.rect.width()).abs() < 1e-6, "the frame keeps its size");
}

/// The compass turns by a slow small drag, not by a click, and the second press of a double click resets it however
/// long it is held.
#[trial]
fn a_slow_small_drag_turns_the_compass_and_a_slow_double_click_resets_it() {
    const RIM: Rect = Rect { min: pos2(100.0, 100.0), max: pos2(200.0, 200.0) };
    let turn = Rc::new(RefCell::new(40.0));
    let shown = turn.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = Canvas::new("Document").show(ui, |ui, _| {
            let _ = RotateView::new("Rotation", Bind::bound(&mut *shown.borrow_mut()), false).show_at(ui, RIM);
        });
    });
    let at = RIM.center() + vec2(40.0, 0.0);
    fixture.settle().drag_at(at, BY).settle();
    assert_eq!(*turn.borrow(), 40.0, "a click turns nothing");
    fixture.advance(1.0).drag_slowly_at(at, BY).settle();
    assert_ne!(*turn.borrow(), 40.0, "a slow small drag turns it");
    fixture.advance(1.0).click_at(at).drag_slowly_at(at, BY).settle();
    assert_eq!(*turn.borrow(), 0.0, "a slow double click resets it");
}

#[trial]
fn a_slow_small_drag_moves_a_split_divider() {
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
    let divider = fixture.part_rect(id, craft_behavior::PartKey::new("divider").at(0)).expect("the divider").center();
    let before = split.borrow().clone();
    fixture.drag_at(divider, BY).settle();
    assert_eq!(*split.borrow(), before, "a click moves nothing");
    fixture.advance(1.0).drag_slowly_at(divider, BY).settle();
    assert_ne!(*split.borrow(), before);
}
