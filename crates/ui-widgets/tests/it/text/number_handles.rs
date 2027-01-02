//! Number fields under `ScrubDrags::Handle`: the label or the unit drags in steps, the number selects text, and a held
//! step arrow is one edit.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, EditEvent, HoldRepeat, Mixed, PartKey};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::runtime::env::{Scale, ScrubDrags};
use craft_ui::testing::pointer::{moved, press};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, StepArrows, ZoomField};
use egui::{CursorIcon, Id, Key, Modifiers, Pos2, Rect, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const START: f64 = 40.0;
const STEP: f64 = 0.5;

/// How a trial sets its fields up.
type With = fn(NumberField<'static>) -> NumberField<'static>;

/// A host that keeps one number and counts what the field asks of it: the edits that changed the number and the edits
/// it was told to take back.
struct Host {
    value: RefCell<Mixed<Option<f64>>>,
    edits: Cell<usize>,
    cancels: Cell<usize>,
    id: Cell<Id>,
}

impl Host {
    fn new(value: impl Into<Mixed<Option<f64>>>) -> Rc<Host> {
        Rc::new(Host { value: RefCell::new(value.into()), edits: Cell::new(0), cancels: Cell::new(0), id: Cell::new(Id::NULL) })
    }

    fn number(&self) -> Option<f64> {
        self.value.borrow().same().copied().flatten()
    }

    fn counts(&self) -> (usize, usize) {
        (self.edits.get(), self.cancels.get())
    }

    fn show(&self, ui: &mut egui::Ui, field: impl FnOnce(NumberField<'static>) -> NumberField<'static>, name: &'static str) {
        let out = field(NumberField::new(name, Bind::given(*self.value.borrow())).step(STEP)).show(ui);
        self.id.set(out.edit.response.id);
        for event in &out.edit.events {
            match event {
                EditEvent::Update { value, .. } => *self.value.borrow_mut() = Mixed::Same(*value),
                EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => {
                    *self.value.borrow_mut() = Mixed::Same(*after);
                    self.edits.set(self.edits.get() + 1);
                }
                EditEvent::Cancel { before, .. } => {
                    if let Some(before) = before {
                        *self.value.borrow_mut() = *before;
                    }
                    self.cancels.set(self.cancels.get() + 1);
                }
                _ => {}
            }
        }
    }
}

/// A "Width" field over `host` whose side label drags it, and a "Height" field over `other` below it.
fn fields(drags: ScrubDrags, host: &Rc<Host>, other: &Rc<Host>, with: With) -> Fixture {
    let hosts = [("Width", Rc::clone(host)), ("Height", Rc::clone(other))];
    let mut fixture = Fixture::new(move |ui| {
        for (name, host) in &hosts {
            Field::new(*name).side(SideLabel::new().scrub(true)).show(ui, |ui, _| host.show(ui, |field| with(field.scrub_by_label()), name));
        }
    });
    fixture.root_value(drags).settle();
    fixture
}

fn plain(field: NumberField<'static>) -> NumberField<'static> {
    field.step_arrows(StepArrows::Leading).range(0.0..=100.0)
}

fn caption(fixture: &Fixture) -> Pos2 {
    fixture.texts().iter().find(|text| text.text == "Width").expect("the side label").rect.center()
}

fn part(fixture: &Fixture, host: &Host, part: PartKey) -> Rect {
    fixture.part_rect(host.id.get(), part).expect("the field shows the part")
}

/// The middle of the number's own room, past the arrows.
fn number(fixture: &Fixture) -> Pos2 {
    fixture.texts().iter().find(|text| text.text.starts_with("40")).expect("the number").rect.center()
}

/// A drag on the label changes its own field by whole steps as one edit, the same at every interface scale, with the
/// hand shown all the way and no older number painted after the release.
#[trial]
fn a_label_drag_steps_its_field_in_one_edit() {
    let mut results = Vec::new();
    for scale in [1.0, 2.0] {
        let (host, other) = (Host::new(Some(START)), Host::new(Some(START)));
        let mut fixture = fields(ScrubDrags::Handle, &host, &other, plain);
        fixture.scale(Scale::new(scale)).settle();
        let (from, by) = (caption(&fixture), vec2(20.0, 0.0));
        fixture.frame(vec![moved(from)]).idle(1);
        assert_eq!(fixture.cursor_icon(), CursorIcon::Grab, "the label is a handle");
        fixture.drag_hold_at(from, by);
        assert_eq!(fixture.cursor_icon(), CursorIcon::Grabbing, "the pointer stays shown during the drag");
        let dragged = host.number().expect("a number");
        assert!(dragged > START && ((dragged - START) / STEP).fract() == 0.0, "whole steps of the field: {dragged}");
        assert_eq!(host.counts(), (0, 0), "the drag is still one open edit");
        fixture.frame(vec![craft_ui::testing::pointer::release(from + by)]);
        for _ in 0..3 {
            let shown = fixture.texts().iter().filter(|text| text.text.parse::<f64>().is_ok_and(|shown| shown == dragged)).count();
            assert_eq!(shown, 1, "the new number shows from the release on");
            fixture.idle(1);
        }
        assert_eq!((host.number(), host.counts()), (Some(dragged), (1, 0)));
        assert_eq!((other.number(), other.counts()), (Some(START), (0, 0)), "the field below is left alone");
        results.push(dragged);
    }
    assert_eq!(results[0], results[1], "points count, not pixels");
}

/// A drag on the number selects text and changes nothing, and a press on the label that does not move focuses the field.
#[trial]
fn a_drag_on_the_number_selects_text_and_a_click_on_the_label_focuses() {
    let (host, other) = (Host::new(Some(START)), Host::new(Some(START)));
    let mut fixture = fields(ScrubDrags::Handle, &host, &other, plain);
    let number = number(&fixture);
    for (at, icon) in [(number, CursorIcon::Text), (part(&fixture, &host, NumberField::STEP_UP).center(), CursorIcon::Default)] {
        fixture.frame(vec![moved(at)]).idle(1);
        assert_eq!(fixture.cursor_icon(), icon);
    }
    fixture.drag_at(number - vec2(14.0, 0.0), vec2(28.0, 0.0)).settle();
    assert_eq!((host.number(), host.counts()), (Some(START), (0, 0)), "the number is text");
    fixture.type_text("7").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(host.number(), Some(7.0), "the drag had selected the whole number");

    let (host, other) = (Host::new(Some(START)), Host::new(Some(START)));
    let mut fixture = fields(ScrubDrags::Handle, &host, &other, plain);
    let label = caption(&fixture);
    fixture.click_at(label).settle();
    assert_eq!((host.number(), host.counts()), (Some(START), (0, 0)));
    fixture.key(Key::A, Modifiers::COMMAND).type_text("8").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(host.number(), Some(8.0), "the click put the keys into the field");
}

/// Escape in a drag and in a held arrow gives the exact start back, and a change by the host ends a drag and stays. What
/// the pointer does after that, up to its release, changes nothing.
#[trial]
fn escape_and_a_host_change_end_a_drag_until_the_next_press() {
    let start = 40.123;
    for arrow in [false, true] {
        let (host, other) = (Host::new(Some(start)), Host::new(Some(START)));
        let mut fixture = fields(ScrubDrags::Handle, &host, &other, plain);
        let from = if arrow { part(&fixture, &host, NumberField::STEP_UP).center() } else { caption(&fixture) };
        fixture.drag_hold_at(from, vec2(20.0, 0.0));
        assert_ne!(host.number(), Some(start), "arrow: {arrow}: the press changes the number");
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.frame(vec![moved(from + vec2(50.0, 0.0))]).advance(2.0 * HoldRepeat::DELAY).idle(2);
        fixture.release_at(from + vec2(50.0, 0.0)).settle();
        assert_eq!((host.number(), host.counts()), (Some(start), (0, 1)), "arrow: {arrow}: Escape gives the start back");
    }

    let (host, other) = (Host::new(Some(START)), Host::new(Some(START)));
    let mut fixture = fields(ScrubDrags::Handle, &host, &other, plain);
    let from = caption(&fixture);
    fixture.drag_hold_at(from, vec2(20.0, 0.0));
    *host.value.borrow_mut() = Mixed::Same(Some(90.0));
    fixture.idle(1).frame(vec![moved(from + vec2(30.0, 0.0))]).release_at(from + vec2(30.0, 0.0)).settle();
    assert_eq!(host.number(), Some(90.0), "the host's number stays");
}

/// A held arrow is one edit however often it repeats, where each step is an edit of its own by default. It goes on where
/// the pointer leaves the arrow, and at the end of the range it is dimmed and makes no edit.
#[trial]
fn a_held_arrow_is_one_edit_and_dims_at_the_end_of_the_range() {
    let held = |drags: ScrubDrags| {
        let (host, other) = (Host::new(Some(START)), Host::new(Some(START)));
        let mut fixture = fields(drags, &host, &other, plain);
        let up = part(&fixture, &host, NumberField::STEP_UP).center();
        fixture.frame(vec![moved(up)]).frame(vec![press(up)]);
        fixture.advance(HoldRepeat::DELAY).idle(1);
        if drags == ScrubDrags::Handle {
            fixture.frame(vec![moved(up - vec2(0.0, 40.0))]);
        }
        fixture.advance(3.0 * HoldRepeat::INTERVAL).idle(1);
        fixture.release_at(up).settle();
        (host.number().expect("a number"), host.counts().0)
    };
    let (by_default, edits) = held(ScrubDrags::default());
    assert!(by_default > START && edits > 1, "by default each step is an edit: {edits}");
    assert_eq!(held(ScrubDrags::Handle), (by_default, 1), "the same steps, one edit");

    let halves = |value: f64| {
        let (host, other) = (Host::new(Some(value)), Host::new(Some(START)));
        let mut fixture = fields(ScrubDrags::Handle, &host, &other, plain);
        let [up, down] = [NumberField::STEP_UP, NumberField::STEP_DOWN].map(|half| part(&fixture, &host, half));
        let shapes = fixture.frame_shapes();
        let drawn = |half: Rect| {
            let inside = shapes
                .iter()
                .filter(|shape| half.expand(1.0).contains_rect(shape.visual_bounding_rect()) && shape.visual_bounding_rect().is_positive());
            inside.map(|shape| format!("{shape:?}")).collect::<Vec<_>>()
        };
        let drawn = [drawn(up), drawn(down)];
        fixture.click_at(up.center()).settle();
        (drawn, host.counts().0)
    };
    let ([up, down], edits) = halves(START);
    let ([up_at_end, down_at_end], edits_at_end) = halves(100.0);
    assert!(!up.is_empty() && up != up_at_end, "the up arrow is dimmed at the top");
    assert_eq!(down, down_at_end, "the down arrow is not");
    assert_eq!((edits, edits_at_end), (1, 0), "a click at the end makes no edit");
}

/// A mixed value, a read-only and a disabled field take neither a drag nor an arrow.
#[trial]
fn a_mixed_or_locked_field_takes_no_drag_and_no_arrow() {
    let with: [(Mixed<Option<f64>>, With); 3] = [
        (Mixed::Mixed, plain),
        (Mixed::Same(Some(START)), |field| plain(field).read_only(true)),
        (Mixed::Same(Some(START)), |field| plain(field).enabled(false)),
    ];
    for (at, (value, with)) in with.into_iter().enumerate() {
        let (host, other) = (Host::new(value), Host::new(Some(START)));
        let mut fixture = fields(ScrubDrags::Handle, &host, &other, with);
        let label = caption(&fixture);
        fixture.drag_at(label, vec2(20.0, 0.0)).settle();
        let up = part(&fixture, &host, NumberField::STEP_UP).center();
        fixture.click_at(up).settle();
        assert_eq!((*host.value.borrow(), host.counts()), (value, (0, 0)), "case {at}");
    }
}

/// A typed draft is an edit of its own, which ends before a drag or an arrow counts from it.
#[trial]
fn a_typed_draft_applies_before_a_drag_and_an_arrow() {
    for arrow in [false, true] {
        let (host, other) = (Host::new(Some(START)), Host::new(Some(START)));
        let mut fixture = fields(ScrubDrags::Handle, &host, &other, plain);
        let field = fixture.by_label("Width").expect("the field").center();
        fixture.click_at(field).key(Key::A, Modifiers::COMMAND).type_text("70").settle();
        assert_eq!((host.number(), host.counts()), (Some(70.0), (0, 0)), "the typing is still an open edit");
        if arrow {
            let up = part(&fixture, &host, NumberField::STEP_UP).center();
            fixture.click_at(up).settle();
            assert_eq!(host.number(), Some(70.0 + STEP));
        } else {
            let label = caption(&fixture);
            fixture.drag_at(label, vec2(20.0, 0.0)).settle();
            let dragged = host.number().expect("a number");
            assert!(dragged > 70.0 && dragged < 90.0, "the drag counts from the draft: {dragged}");
        }
        assert_eq!(host.counts().0, 2, "arrow: {arrow}: the draft and the gesture are an edit each");
    }
}

/// The unit is a handle only where the app asks for handles. A drag on it grows a zoom by its size, a click on it
/// focuses the field, and Tab goes from the field straight to the next one.
#[trial]
fn a_unit_is_a_handle_that_doubles_a_zoom() {
    for (drags, handle) in [(ScrubDrags::default(), false), (ScrubDrags::LabelOnly, false), (ScrubDrags::Handle, true)] {
        let (host, other) = (Host::new(Some(START)), Host::new(Some(START)));
        let mut fixture = fields(drags, &host, &other, |field| field.range(1.0..=6400.0).unit("%").scrub_by_unit().scrub_doubles());
        let unit = fixture.part_rect(host.id.get(), NumberField::UNIT);
        assert_eq!(unit.is_some(), handle, "{drags:?}");
        let Some(unit) = unit.map(|unit| unit.center()) else { continue };
        fixture.drag_at(unit, vec2(0.0, -100.0)).settle();
        assert_eq!((host.number(), host.counts()), (Some(2.0 * START), (1, 0)), "up doubles");
        fixture.drag_at(unit, vec2(-100.0, 0.0)).settle();
        assert_eq!(host.number(), Some(START), "left halves");

        let other_id = other.id.get();
        fixture.click_at(unit).settle().key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(other_id), "the unit is no stop of its own");
    }
}

/// The `%` of a zoom field drags the zoom, also where a status bar draws it in the number's own text.
#[trial]
fn the_sign_of_a_zoom_field_drags_the_zoom() {
    for status_bar in [false, true] {
        let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let view = Rc::new(Cell::new(CanvasView::new(canvas, Point::new(1000.0, 750.0), 1.0)));
        let (shown, id) = (Rc::clone(&view), Rc::new(Cell::new(Id::NULL)));
        let field_id = Rc::clone(&id);
        let mut fixture = Fixture::new(move |ui| {
            let field = ZoomField::new("Zoom", Some(shown.get()), Size::new(2000.0, 1500.0));
            let out = if status_bar { field.status_bar() } else { field }.show(ui);
            field_id.set(out.response.id);
            if let Some(next) = out.view.landed() {
                shown.set(*next);
            }
        });
        fixture.root_value(ScrubDrags::Handle).settle();
        let sign = fixture.part_rect(id.get(), NumberField::UNIT).expect("the sign is a handle");
        let text = fixture.texts().iter().find(|text| text.text.contains('%')).expect("the painted sign").rect;
        assert!((text.right() - sign.right()).abs() < 3.0, "the handle {sign:?} lies on the sign at the end of {text:?}");
        fixture.drag_at(sign.center(), vec2(40.0, 0.0)).settle();
        assert!(view.get().zoom > 1.0 && view.get().zoom < 2.0, "status bar: {status_bar}: {}", view.get().zoom);
    }
}
