//! Numeric fields can keep fine discrete steps and a faster scrub.

use craft_ui::contract::{Bind, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::testing::pointer::{moved, press, release, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberWheelSteps};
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

#[trial]
fn a_compact_display_can_keep_more_scrub_decimals() {
    let value = Rc::new(Cell::new(Some(120.24)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Weight").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let mut current = shown.get();
            NumberField::new("Weight", Bind::bound(&mut current)).max_decimals(1).scrub_decimals(3).scrub_by_label().show(ui);
            shown.set(current);
        });
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|text| text.text == "120.2"));
    let caption = fixture.texts().iter().find(|text| text.text == "Weight").expect("the visible scrub caption").rect;
    fixture.drag_at(caption.center(), vec2(20.0, 0.0)).settle();
    assert_eq!(value.get(), Some(140.24));
    assert!(fixture.texts().iter().any(|text| text.text == "140.2"));
}

/// What one input gives on a field by 1 that holds 30.25 and shows two decimals, set up by `setup`.
fn stepped_from_a_quarter(setup: fn(NumberField<'_>) -> NumberField<'_>, input: impl FnOnce(&mut Fixture, egui::Rect)) -> f64 {
    let value = Rc::new(Cell::new(Some(30.25)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Ink").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let mut current = shown.get();
            setup(NumberField::new("Ink", Bind::bound(&mut current)).step(1.0).max_decimals(2).range(0.0..=100.0).scrub_by_label()).show(ui);
            shown.set(current);
        });
    });
    fixture.settle();
    let field = fixture.by_label("Ink").expect("the Ink number field").rect;
    input(&mut fixture, field);
    fixture.settle();
    value.get().expect("a number")
}

/// With `whole_steps` a key and the wheel move as they do without Alt, and the wheel lands where the key does, by each
/// step rule; without it Alt moves a tenth where the decimals show it. A label scrub has its Alt tenth either way.
#[trial]
fn whole_steps_give_alt_no_tenth_and_the_wheel_the_keys_landing() {
    type Setup = fn(NumberField<'_>) -> NumberField<'_>;
    let key = |setup: Setup, modifiers| {
        stepped_from_a_quarter(setup, |fixture, field| {
            fixture.click_at(field.center()).key(Key::ArrowUp, modifiers);
        })
    };
    let turn = |setup: Setup, modifiers, lines| {
        stepped_from_a_quarter(setup, |fixture, field| {
            fixture.click_at(field.center()).frame(vec![moved(field.center())]);
            // The notch reads its own event's modifiers, not the held ones.
            let mut notch = wheel_lines(lines);
            if let egui::Event::MouseWheel { modifiers: own, .. } = &mut notch {
                *own = modifiers;
            }
            fixture.hold(modifiers).frame(vec![notch]);
        })
    };
    let whole: [(&str, Setup, f64, f64); 3] = [
        ("grid", |field| field.whole_steps(), 31.0, 33.0),
        ("kept decimals", |field| field.whole_steps().step_keeps_decimals(), 31.25, 33.25),
        ("exact", |field| field.whole_steps().round_trip_f32(true), 31.25, 33.25),
    ];
    for (name, setup, one, three) in whole {
        for modifiers in [Modifiers::NONE, Modifiers::ALT] {
            assert_eq!(key(setup, modifiers), one, "{name}: Up with {modifiers:?}");
            assert_eq!(turn(setup, modifiers, 1.0), one, "{name}: one notch with {modifiers:?}");
            assert_eq!(turn(setup, modifiers, 3.0), three, "{name}: three notches with {modifiers:?}");
        }
    }
    assert_eq!(key(|field| field, Modifiers::ALT), 30.3, "Alt steps to the next tenth by default");
    let fine = turn(|field| field, Modifiers::ALT, 1.0) - 30.25;
    assert!(fine > 0.0 && fine < 1.0, "an Alt notch moves a share of the step by default: {fine}");
    let scrub = |setup: Setup| {
        stepped_from_a_quarter(setup, |fixture, field| {
            let caption = fixture.texts().iter().find(|text| text.text == "Ink").expect("the caption").rect;
            assert!(!field.intersects(caption), "the caption is a separate handle");
            fixture.hold(Modifiers::ALT).drag_at(caption.center(), vec2(20.0, 0.0));
        })
    };
    let moved = scrub(|field| field.whole_steps());
    assert!(moved == scrub(|field| field) && (moved - 32.25).abs() < 1e-9, "an Alt scrub moves a tenth per point: {moved}");
}

/// A drawing app can land wheel turns on the number's step grid without taking away the field's fine
/// steps or changing its behavior when the field explicitly keeps offsets.
#[trial]
fn number_wheel_grid_lands_without_focus_and_preserves_explicit_offsets() {
    use craft_ui::runtime::env::{WheelScope, with_env};

    let turn = |landing: NumberWheelSteps, keep: bool, lines: f32, modifiers: Modifiers| {
        let value = Rc::new(Cell::new(Some(30.25)));
        let shown = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            with_env(
                ui,
                |overrides| {
                    overrides.wheel = Some(WheelScope::Free);
                    overrides.values.set(landing);
                },
                |ui| {
                    let field = NumberField::new("Ink", Bind::bound(&mut current)).step(1.0).max_decimals(2).range(0.0..=100.0);
                    if keep { field.step_keeps_decimals() } else { field }.show(ui);
                },
            );
            shown.set(current);
        });
        fixture.settle();
        let field = fixture.by_label("Ink").expect("the Ink number field");
        fixture.frame(vec![moved(field.center())]);
        let mut notch = wheel_lines(lines);
        if let egui::Event::MouseWheel { modifiers: own, .. } = &mut notch {
            *own = modifiers;
        }
        fixture.hold(modifiers).frame(vec![notch]).settle();
        value.get().expect("a number")
    };
    for (lines, result) in [(1.0, 31.0), (-1.0, 30.0), (3.0, 33.0)] {
        assert_eq!(turn(NumberWheelSteps::Grid, false, lines, Modifiers::NONE), result);
    }
    assert_eq!(turn(NumberWheelSteps::Grid, false, 1.0, Modifiers::ALT), 30.3);
    // The default shown-unit offset rounds to the fine step (a tenth here).
    let offset = turn(NumberWheelSteps::Offset, false, 1.0, Modifiers::NONE);
    assert_eq!(offset, 31.3);
    assert_eq!(turn(NumberWheelSteps::Grid, true, 1.0, Modifiers::NONE), offset);
}

/// A slider field passes `whole_steps` to its number field, a length one included.
#[trial]
fn a_slider_fields_whole_steps_reach_its_number_field() {
    use craft_ui::form::SliderField;
    use craft_ui::runtime::access::Role;
    use craft_ui::runtime::env::{LengthUnits, UnitKind};
    type Setup = fn(SliderField<'_>) -> SliderField<'_>;
    let setups: [(&str, Setup, f64); 4] = [
        ("whole", |field| field.whole_steps(), 31.0),
        ("default", |field| field, 30.3),
        ("whole length", |field| field.whole_steps().lengths(LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0)), 31.0),
        ("default length", |field| field.lengths(LengthUnits::new(UnitKind::Points, UnitKind::Points, 72.0)), 30.3),
    ];
    for (name, setup, to) in setups {
        let value = Rc::new(Cell::new(30.25));
        let shown = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            setup(SliderField::new("Ink", Bind::bound(&mut current), 0.0..=100.0).step(1.0).typed_decimals(2)).show(ui);
            shown.set(current);
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field");
        fixture.click(&field).key(Key::ArrowUp, Modifiers::ALT).settle();
        assert_eq!(value.get(), to, "{name}");
    }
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

/// Shift held for the first 2 points, still within the press's slop, and released before the scrub starts scales those
/// 2 points: the drag ends past the same 7 points made with no modifier (photocraft#19750).
#[trial]
fn a_modifier_released_before_the_scrub_starts_scales_the_travel_made_while_it_was_down() {
    let (mut fixture, value) = opacity_field(false);
    let plain = scrub_segments(&mut fixture, &value, &[(Modifiers::NONE, 7.0)]);
    let (mut fixture, value) = opacity_field(false);
    let shifted = scrub_segments(&mut fixture, &value, &[(Modifiers::SHIFT, 2.0), (Modifiers::NONE, 5.0)]);
    assert!(shifted > plain, "the 2 points under Shift moved faster: {shifted} vs {plain}");
}
