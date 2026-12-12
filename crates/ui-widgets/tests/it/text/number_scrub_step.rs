//! Numeric fields can keep fine discrete steps and a faster scrub.

use craft_ui::contract::{Bind, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::testing::pointer::{moved, press, release, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers, vec2};
use std::cell::Cell;
use std::rc::Rc;

const START: f64 = 30.0;

fn angle_field(scrub_step: Option<f64>) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(Some(START)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Angle").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let mut current = shown.get();
            let field = NumberField::new("Angle", Bind::bound(&mut current)).step(0.01).fixed_decimals(2).range(-359.99..=359.99).scrub_by_label();
            let field = match scrub_step {
                Some(step) => field.scrub_step(step),
                None => field,
            };
            field.show(ui);
            shown.set(current);
        });
    });
    fixture.settle();
    (fixture, value)
}

fn scrub_caption(fixture: &mut Fixture) {
    let field = fixture.by_label("Angle").expect("the Angle number field");
    let caption = fixture.texts().iter().find(|text| text.text == "Angle").expect("the visible scrub caption").rect;
    assert!(!field.rect.intersects(caption), "the caption is a separate handle");
    fixture.drag_at(caption.center(), vec2(50.0, 0.0)).settle();
}

#[trial]
fn a_separate_scrub_rate_keeps_fine_key_and_wheel_steps() {
    let (mut fixture, value) = angle_field(Some(1.0));
    scrub_caption(&mut fixture);
    assert_eq!(value.get(), Some(80.0), "50 points of caption drag add 50 degrees");
    let field = fixture.by_label("Angle").expect("the Angle number field");
    fixture.click(&field).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(80.01), "an arrow still adds one hundredth");
    fixture.frame(vec![moved(field.center())]);
    fixture.frame(vec![wheel_lines(1.0)]).settle();
    assert_eq!(value.get(), Some(80.02), "one wheel notch still adds one hundredth");
}

/// A field of `range`, `step` and `decimals` decimals, shown in its own `Field` so its caption scrubs it.
fn caption_field(start: f64, range: std::ops::RangeInclusive<f64>, step: f64, decimals: usize) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(Some(start)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Opacity").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let mut current = shown.get();
            NumberField::new("Opacity", Bind::bound(&mut current)).range(range.clone()).step(step).fixed_decimals(decimals).scrub_by_label().show(ui);
            shown.set(current);
        });
    });
    fixture.settle();
    (fixture, value)
}

/// A scrub that runs into the end of a range finer than the decimals it rounds to keeps its write in the range: the
/// drag stops at the range's end, 0.005, which the write's decimals (two, from the step) round to 0.01, so the write
/// keeps the range's end after rounding, as a typed value does, rather than sending the value past its range.
#[trial]
fn a_scrub_into_a_range_finer_than_the_precision_keeps_the_range_end() {
    let (mut fixture, value) = caption_field(0.0, 0.0..=0.005, 0.01, 0);
    let caption = fixture.texts().iter().find(|text| text.text == "Opacity").expect("the visible scrub caption").rect;
    fixture.drag_at(caption.center(), vec2(60.0, 0.0)).settle();
    let scrubbed = value.get().expect("the field holds a value");
    assert!(scrubbed > 0.0, "the drag moved the value to the end of the range: {scrubbed}");
    assert!(scrubbed <= 0.005, "a scrub stays in the field's range: {scrubbed}");
}

/// A whole-number field over a host that stores counts (a guide layout's columns) follows a drag in half-point steps,
/// as a Retina pointer moves, both ways: the host's rounded write-back is the scrub's own value, not an outside change
/// that ends the drag.
#[trial]
fn a_half_point_scrub_over_a_rounding_host_keeps_moving_both_ways() {
    const FROM: u32 = 10;
    let count = Rc::new(Cell::new(FROM));
    let held = Rc::clone(&count);
    let mut fixture = Fixture::new(move |ui| {
        let field = NumberField::new("Columns", Bind::given(Some(f64::from(held.get())))).range(1.0..=1000.0).step(1.0).commit_decimals(0).show(ui);
        if let Some(Some(value)) = field.value().copied() {
            held.set(value.round() as u32);
        }
    });
    fixture.settle();
    let from = fixture.by_label("Columns").expect("the Columns number field").center();
    fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
    let half_points = 60;
    for step in 1..=half_points {
        fixture.frame(vec![moved(from + vec2(step as f32 * 0.5, 0.0))]);
    }
    let peak = count.get();
    for step in (0..half_points).rev() {
        fixture.frame(vec![moved(from + vec2(step as f32 * 0.5, 0.0))]);
    }
    let back = count.get();
    fixture.frame(vec![release(from)]).settle();
    assert!(peak > FROM + 15, "30 points to the right keep raising the count: {FROM} to {peak}");
    assert!(back < peak - 15, "the way back keeps lowering it: {peak} to {back}");
}

#[trial]
fn an_omitted_or_invalid_scrub_rate_uses_the_field_step() {
    for rate in [None, Some(0.0), Some(-1.0), Some(f64::NAN), Some(f64::INFINITY)] {
        let (mut fixture, value) = angle_field(rate);
        scrub_caption(&mut fixture);
        assert_eq!(value.get(), Some(30.50), "the fallback rate for {rate:?} is 0.01 per point");
    }
}
