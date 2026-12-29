//! Escape during a grabbed Color Picker field leaves the primary edit in place (#19724).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{CancelReason, EditEvent, Mixed};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::PointPicker;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

use crate::ui::ColorPickerDialog;

fn picker() -> (Fixture, Rc<RefCell<DialogHost>>) {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    dialogs.borrow_mut().open(ColorPickerDialog::foreground(Srgba::rgb(0.2, 0.4, 0.6)));
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(900.0, 700.0)).settle();
    (fixture, dialogs)
}

fn area(fixture: &Fixture) -> Rect {
    fixture.by_label("Saturation and brightness").expect("the dialog's color field").rect
}

fn color(dialogs: &RefCell<DialogHost>) -> Srgba {
    dialogs.borrow().get::<ColorPickerDialog>().expect("the picker remains open").current().expect("the current color").color
}

fn saturation_brightness(dialogs: &RefCell<DialogHost>) -> (f32, f32) {
    let picked = dialogs.borrow().get::<ColorPickerDialog>().expect("the picker remains open").current().expect("the current color");
    let values = picked.model.expect("the area keeps its HSB values").values;
    (values[1], values[2])
}

fn point(rect: Rect, x: f32, y: f32) -> Pos2 {
    pos2(rect.left() + x * rect.width(), rect.top() + y * rect.height())
}

fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }
}

fn escape(pressed: bool, repeat: bool) -> Event {
    Event::Key { key: Key::Escape, physical_key: Some(Key::Escape), pressed, repeat, modifiers: Modifiers::NONE }
}

fn start_drag(fixture: &mut Fixture, rect: Rect) {
    let start = point(rect, 0.25, 0.3);
    fixture.frame(vec![Event::PointerMoved(start), pointer(start, PointerButton::Primary, true)]);
    fixture.frame(vec![Event::PointerMoved(point(rect, 0.5, 0.65))]);
}

#[trial]
fn picker_area_keeps_capture_and_commits_after_escape() {
    let (mut fixture, dialogs) = picker();
    let area = area(&fixture);
    let before = color(&dialogs);
    start_drag(&mut fixture, area);
    let dragging = color(&dialogs);
    assert_ne!(dragging, before, "the field drag is already editing the color");

    fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(color(&dialogs), dragging, "Escape leaves the grab and its latest value in place");
    fixture.frame(vec![Event::PointerMoved(point(area, 0.65, 0.4))]);
    let continued = color(&dialogs);
    assert_ne!(continued, dragging, "the held pointer keeps editing after Escape");

    let end = point(area, 0.85, 0.25);
    fixture.frame(vec![escape(true, false), pointer(end, PointerButton::Primary, false)]);
    let released = color(&dialogs);
    assert_eq!(saturation_brightness(&dialogs), (85.0, 75.0), "Escape before release still lets the release point land");
    fixture.frame(vec![escape(true, true), Event::PointerMoved(point(area, 0.1, 0.9))]);
    assert_eq!(color(&dialogs), released, "a held Escape repeat cannot close the picker after release");
    fixture.frame(vec![escape(false, false)]);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(matches!(dialogs.borrow_mut().take::<ColorPickerDialog>(), Some(DialogResult::Cancel)));
}

#[trial]
fn release_then_escape_in_one_input_commits_the_field_before_idle_escape() {
    let (mut fixture, dialogs) = picker();
    let area = area(&fixture);
    start_drag(&mut fixture, area);
    let end = point(area, 0.85, 0.25);
    fixture.frame(vec![pointer(end, PointerButton::Primary, false), escape(true, false), escape(false, false)]);
    assert_eq!(saturation_brightness(&dialogs), (85.0, 75.0), "the release pass applies its sample while the dialog is open");
    fixture.settle();
    assert!(matches!(dialogs.borrow_mut().take::<ColorPickerDialog>(), Some(DialogResult::Cancel)), "the later Escape retains idle behavior");
}

#[trial]
fn ordinary_point_picker_and_the_picker_strip_still_cancel_their_drags() {
    let value = Rc::new(Cell::new(Mixed::each([0.1f64, 0.2])));
    let held = Rc::clone(&value);
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let shown = Rc::clone(&rect);
    let cancelled = Rc::new(Cell::new(false));
    let ended = Rc::clone(&cancelled);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.get();
        let edit = PointPicker::new(Bind::bound(&mut value), 0.0..=1.0, 0.0..=1.0).show(ui);
        shown.set(edit.response.rect);
        ended.set(ended.get() || edit.events.iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::Escape, .. })));
        held.set(value);
    });
    fixture.room(vec2(400.0, 260.0)).settle();
    start_drag(&mut fixture, rect.get());
    fixture.key(Key::Escape, Modifiers::NONE);
    assert!(cancelled.get(), "the ordinary PointPicker inherits the framework cancel");

    let (mut fixture, dialogs) = picker();
    let area = area(&fixture);
    let strip = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .map(|target| target.rect)
        .find(|rect| rect.left() >= area.right() - 1.0 && rect.height() > rect.width())
        .expect("the vertical strip beside the field");
    let before = color(&dialogs);
    start_drag(&mut fixture, strip);
    assert_ne!(color(&dialogs), before);
    fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(color(&dialogs), before, "the strip retains its usual Escape rollback");
}

#[trial]
fn a_secondary_press_on_the_field_does_not_hold_escape() {
    let (mut fixture, dialogs) = picker();
    let at = area(&fixture).center();
    let before = color(&dialogs);
    fixture.frame(vec![Event::PointerMoved(at), pointer(at, PointerButton::Secondary, true)]);
    assert_eq!(color(&dialogs), before, "secondary does not begin a field edit");
    // The point picker doesn't declare CONTEXT_CLICK on the well or thumb, so the secondary press owns no capture.
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(matches!(dialogs.borrow_mut().take::<ColorPickerDialog>(), Some(DialogResult::Cancel)));
}
