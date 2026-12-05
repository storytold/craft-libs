//! The root's `ScrubDrags` decides which drags scrub a number field: its body, its side label, both or neither.

use super::START;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::runtime::env::ScrubDrags;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Pos2, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const DRAG: f32 = 40.0;

/// Whether a drag from `from` changed the value.
fn dragged(fixture: &mut Fixture, value: &Cell<Option<f64>>, from: Pos2) -> bool {
    let before = value.get();
    fixture.drag_at(from, Vec2::new(DRAG, 0.0));
    value.get() != before
}

/// Whether a drag on the label and one on the body of a number field move its value under `drags`; the default root
/// when `None`.
fn scrubs(drags: Option<ScrubDrags>) -> (bool, bool) {
    let value = Rc::new(Cell::new(Some(START)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut number = shown.get();
        Field::new("Opacity").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            NumberField::new("Opacity", Bind::bound(&mut number)).scrub_by_label().show(ui);
        });
        shown.set(number);
    });
    if let Some(drags) = drags {
        fixture.root_value(drags);
    }
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).unwrap_or_else(|| panic!("the side label is shown"));
    let body = fixture.by_label("Opacity").map(|target| target.center()).unwrap_or_else(|| panic!("the number field is shown"));
    let by_label = dragged(&mut fixture, &value, label);
    let by_body = dragged(&mut fixture, &value, body);
    (by_label, by_body)
}

/// How far a drag on the label of a number field by `by` points moves its value, with scrub acceleration `on` or not.
/// A fixture frame is one fixed step of the clock, so a longer drag is a faster one.
fn moved_by(by: f32, on: bool) -> f64 {
    let value = Rc::new(Cell::new(Some(START)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut number = shown.get();
        Field::new("Opacity").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            NumberField::new("Opacity", Bind::bound(&mut number)).scrub_by_label().scrub_acceleration(on).show(ui);
        });
        shown.set(number);
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).unwrap_or_else(|| panic!("the side label is shown"));
    fixture.drag_at(label, Vec2::new(by, 0.0));
    value.get().unwrap_or(START) - START
}

#[trial]
fn scrub_acceleration_speeds_up_a_fast_drag_and_leaves_a_slow_one_and_the_default_alone() {
    let (fast, slow) = (4000.0, 8.0);
    let plain = moved_by(fast, false);
    let quick = moved_by(fast, true);
    assert!(plain > 0.0, "a drag to the right raises the value");
    assert!(quick > plain, "a fast drag moves further with acceleration on: {quick} against {plain}");
    assert!(quick < 4.0 * plain, "the first pass has no speed, so the gain stays under the 4x cap: {quick} against {plain}");
    assert_eq!(moved_by(slow, true), moved_by(slow, false), "a slow drag is below the speed that accelerates");
}

#[trial]
fn scrub_drags_label_only_leaves_the_body_to_text_and_off_scrubs_nothing() {
    assert_eq!(scrubs(None), (true, true), "by default both the label and the body scrub");
    assert_eq!(scrubs(Some(ScrubDrags::LabelOnly)), (true, false), "label only: the label scrubs, the body's drag is the text's");
    assert_eq!(scrubs(Some(ScrubDrags::Off)), (false, false), "off: neither scrubs");
}
