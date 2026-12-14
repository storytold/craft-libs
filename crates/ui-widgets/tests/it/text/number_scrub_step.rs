//! Numeric fields can keep fine discrete steps and a faster scrub.

use craft_ui::contract::{Bind, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::testing::pointer::{moved, press, release, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers, Pos2, vec2};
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

/// A field of `range`, `step` and `decimals` decimals, shown in its own `Field` so its caption scrubs it; `truncate`
/// turns on `truncate_scrubbed`.
fn caption_field(start: f64, range: std::ops::RangeInclusive<f64>, step: f64, decimals: usize, truncate: bool) -> (Fixture, Rc<Cell<Option<f64>>>) {
    let value = Rc::new(Cell::new(Some(start)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Opacity").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let mut current = shown.get();
            let field =
                NumberField::new("Opacity", Bind::bound(&mut current)).range(range.clone()).step(step).fixed_decimals(decimals).scrub_by_label();
            if truncate { field.truncate_scrubbed() } else { field }.show(ui);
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
    let (mut fixture, value) = caption_field(0.0, 0.0..=0.005, 0.01, 0, false);
    let caption = fixture.texts().iter().find(|text| text.text == "Opacity").expect("the visible scrub caption").rect;
    fixture.drag_at(caption.center(), vec2(60.0, 0.0)).settle();
    let scrubbed = value.get().expect("the field holds a value");
    assert!(scrubbed > 0.0, "the drag moved the value to the end of the range: {scrubbed}");
    assert!(scrubbed <= 0.005, "a scrub stays in the field's range: {scrubbed}");
}

#[trial]
fn an_omitted_or_invalid_scrub_rate_uses_the_field_step() {
    for rate in [None, Some(0.0), Some(-1.0), Some(f64::NAN), Some(f64::INFINITY)] {
        let (mut fixture, value) = angle_field(rate);
        scrub_caption(&mut fixture);
        assert_eq!(value.get(), Some(30.50), "the fallback rate for {rate:?} is 0.01 per point");
    }
}

/// An opacity field from 20, one step per point, whose caption scrubs it; `truncate` turns on `truncate_scrubbed`.
fn opacity_field(truncate: bool) -> (Fixture, Rc<Cell<Option<f64>>>) {
    opacity_field_from(20.0, 0.0..=100.0, truncate)
}

/// The same field from `start`, in `range`.
fn opacity_field_from(start: f64, range: std::ops::RangeInclusive<f64>, truncate: bool) -> (Fixture, Rc<Cell<Option<f64>>>) {
    caption_field(start, range, 1.0, 0, truncate)
}

/// Scrubs the caption of `fixture` through `segments`, each a modifier held while the pointer moves right by its
/// points, and releases; the field's value after.
fn scrub_segments(fixture: &mut Fixture, value: &Cell<Option<f64>>, segments: &[(Modifiers, f32)]) -> f64 {
    let from = fixture.texts().iter().find(|text| text.text == "Opacity").expect("the visible scrub caption").rect.center();
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    let mut x = 0.0;
    for &(mods, by) in segments {
        fixture.hold(mods);
        for _ in 0..4 {
            x += by / 4.0;
            fixture.frame(vec![moved(from + vec2(x, 0.0))]);
        }
    }
    fixture.frame(vec![release(Pos2::new(from.x + x, from.y))]);
    fixture.hold(Modifiers::NONE).settle();
    value.get().expect("the field holds a value")
}

/// With `truncate_scrubbed`, the half step an Alt scrub leaves is dropped, not rounded up: Alt +5 points from 20 keeps
/// 20, and Alt +15 then plain +1 ends one below the rounding field (photocraft#19750). A field without it still rounds.
#[trial]
fn a_truncating_scrub_drops_the_fine_fraction_instead_of_rounding_it_up() {
    let alt_half = [(Modifiers::ALT, 5.0)];
    let (mut fixture, value) = opacity_field(false);
    let rounded = scrub_segments(&mut fixture, &value, &alt_half);
    assert!(rounded > 20.0, "a field that rounds takes the half step up: {rounded}");
    let (mut fixture, value) = opacity_field(true);
    assert_eq!(scrub_segments(&mut fixture, &value, &alt_half), 20.0, "the half step is dropped");

    let alt_then_plain = [(Modifiers::ALT, 15.0), (Modifiers::NONE, 1.0)];
    let (mut fixture, value) = opacity_field(false);
    let rounded = scrub_segments(&mut fixture, &value, &alt_then_plain);
    let (mut fixture, value) = opacity_field(true);
    let truncated = scrub_segments(&mut fixture, &value, &alt_then_plain);
    assert_eq!(truncated, rounded - 1.0, "the fine segment's half step is not rounded into the plain one: {truncated} vs {rounded}");
}

/// A truncating scrub cuts toward where it started, not toward zero: an Alt drag of 5 points either way keeps 20, and
/// keeps -20 in a field whose range is below zero, while a whole step of Alt travel still moves a whole step.
#[trial]
fn a_truncating_scrub_cuts_toward_the_start_in_either_direction_and_sign() {
    for (start, range) in [(20.0, 0.0..=100.0), (-20.0, -100.0..=0.0)] {
        for by in [5.0, -5.0] {
            let (mut fixture, value) = opacity_field_from(start, range.clone(), true);
            assert_eq!(scrub_segments(&mut fixture, &value, &[(Modifiers::ALT, by)]), start, "Alt {by:+} points from {start} keeps it");
        }
        let (mut fixture, value) = opacity_field_from(start, range.clone(), true);
        let right = scrub_segments(&mut fixture, &value, &[(Modifiers::ALT, 15.0)]);
        let (mut fixture, value) = opacity_field_from(start, range.clone(), true);
        let left = scrub_segments(&mut fixture, &value, &[(Modifiers::ALT, -15.0)]);
        assert_eq!(right - start, start - left, "a longer Alt drag moves the same either way from {start}: {left} {right}");
    }
}

/// On a field with decimals, a plain drag of whole steps lands where the rounding field does: the float error of the
/// travel from the start does not cut it one step short.
#[trial]
fn a_truncating_scrub_keeps_whole_steps_on_a_decimal_field() {
    for (start, step, decimals, by) in [(100.0, 0.1, 1, -11.0), (20.0, 0.01, 2, -24.0)] {
        let drag = [(Modifiers::NONE, by)];
        let (mut fixture, value) = caption_field(start, 0.0..=200.0, step, decimals, false);
        let rounded = scrub_segments(&mut fixture, &value, &drag);
        assert!(rounded < start, "the drag moved the value down from {start}: {rounded}");
        let (mut fixture, value) = caption_field(start, 0.0..=200.0, step, decimals, true);
        assert_eq!(scrub_segments(&mut fixture, &value, &drag), rounded, "{by} points from {start} by {step}");
    }
}

/// Presses the caption of `fixture`, drags it right by `by` points with no modifier in one move, which starts the
/// scrub, then holds `mods` for the next pass with the pointer still; the field's value after that pass.
fn value_after_a_still_pass(fixture: &mut Fixture, value: &Cell<Option<f64>>, by: f32, mods: Modifiers) -> f64 {
    let from = fixture.texts().iter().find(|text| text.text == "Opacity").expect("the visible scrub caption").rect.center();
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    fixture.frame(vec![moved(from + vec2(by, 0.0))]);
    fixture.hold(mods);
    fixture.frame(vec![moved(from + vec2(by, 0.0))]);
    let after = value.get().expect("the field holds a value");
    fixture.frame(vec![release(from + vec2(by, 0.0))]);
    fixture.hold(Modifiers::NONE).settle();
    after
}

/// Shift or Alt pressed on the first pass after the scrub starts, with the pointer still, scales none of the travel
/// made before it: the value is the one the same drag gives with no modifier (photocraft#19750).
#[trial]
fn a_modifier_pressed_right_after_the_scrub_starts_keeps_the_value() {
    let (mut fixture, value) = opacity_field(false);
    let plain = value_after_a_still_pass(&mut fixture, &value, 10.0, Modifiers::NONE);
    assert!(plain > 20.0, "the plain drag moved the value: {plain}");
    for mods in [Modifiers::SHIFT, Modifiers::ALT] {
        let (mut fixture, value) = opacity_field(false);
        let held = value_after_a_still_pass(&mut fixture, &value, 10.0, mods);
        assert_eq!(held, plain, "pressing {mods:?} without moving keeps the plain value");
    }
}
