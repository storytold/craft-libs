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

/// A scrub that runs past an end of the range and on holds the value at that end without banking the overshoot: the
/// first points back move the value again, at both ends, rather than after winding back over all the travel past it.
#[trial]
fn a_scrub_past_a_range_end_moves_back_at_once() {
    for (toward, end) in [(-1.0_f32, 0.0), (1.0, 10.0)] {
        let (mut fixture, value) = caption_field(5.0, 0.0..=10.0, 1.0, 0);
        let caption = fixture.texts().iter().find(|text| text.text == "Opacity").expect("the visible scrub caption").rect;
        let from = caption.center();
        fixture.frame(vec![moved(from)]).frame(vec![press(from)]);
        // 5 points reach the end, 40 more go past it.
        for step in 1..=45 {
            fixture.frame(vec![moved(from + vec2(toward * step as f32, 0.0))]);
        }
        let held = value.get().expect("the field holds a value");
        for step in (42..45).rev() {
            fixture.frame(vec![moved(from + vec2(toward * step as f32, 0.0))]);
        }
        let back = value.get().expect("the field holds a value");
        fixture.frame(vec![release(from + vec2(toward * 42.0, 0.0))]).settle();
        assert_eq!(held, end, "the drag past the end holds the value there");
        assert!(back > 0.0 && back < 10.0, "3 points back leave the end at once: {held} to {back}");
    }
}

/// A scrub held at a range end by a coarse drag stays there when the modifier lets go with no travel: the travel past
/// the end, made at the coarse rate, does not come back at the normal rate as a jump into the range.
#[trial]
fn a_modifier_change_past_a_range_end_keeps_the_value_there() {
    // 20 points reach the end only at the coarse rate: without Shift they would leave the value inside the range
    let (mut fixture, value) = caption_field(5.0, 0.0..=100.0, 1.0, 0);
    let caption = fixture.texts().iter().find(|text| text.text == "Opacity").expect("the visible scrub caption").rect;
    let from = caption.center();
    fixture.hold(Modifiers::SHIFT).frame(vec![moved(from)]).frame(vec![press(from)]);
    let to = from + vec2(20.0, 0.0);
    for step in 1..=20 {
        fixture.frame(vec![moved(from + vec2(step as f32, 0.0))]);
    }
    let held = value.get().expect("the field holds a value");
    fixture.hold(Modifiers::NONE).frame(vec![moved(to)]).frame(vec![moved(to)]);
    let after = value.get().expect("the field holds a value");
    fixture.frame(vec![release(to)]).settle();
    assert_eq!(held, 100.0, "a coarse drag past the end holds the value there");
    assert_eq!(after, held, "letting go of the modifier without travel leaves the value at the end");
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
