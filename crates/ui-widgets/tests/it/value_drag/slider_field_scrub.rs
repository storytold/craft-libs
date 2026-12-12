//! A `SliderField`'s scrub rate reaches its number field: a sideways drag on the value moves it by the rate per
//! point, as the same drag on the thumb would with a rate of the range over the track's width.

use craft_behavior::{EditEvent, MotionMode};
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::form::SliderField;
use craft_ui::runtime::env::{LengthUnits, UnitKind};
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const ROW: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(420.0, 80.0) };

/// The fixture of an exposure field, its value and the edit events it reported.
type Exposure = (Fixture, Rc<RefCell<f64>>, Rc<RefCell<Vec<EditEvent<f64>>>>);

/// A field over -5..=5 on hundredths, scrubbing by `rate` when one is given; the value and the edit events it saw.
fn exposure(rate: Option<f64>) -> Exposure {
    let (value, events) = (Rc::new(RefCell::new(0.5)), Rc::new(RefCell::new(Vec::new())));
    let (held, seen) = (Rc::clone(&value), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let mut current = held.borrow_mut();
        let field = SliderField::new("Exposure", Bind::bound(&mut *current), -5.0..=5.0).step(0.01);
        let field = match rate {
            Some(rate) => field.scrub_step(rate),
            None => field,
        };
        seen.borrow_mut().extend(field.show_at(ui, ROW).edit.events.iter().cloned());
    });
    fixture.motion(MotionMode::Off).settle();
    (fixture, value, events)
}

fn scrub_value(fixture: &mut Fixture, by: f32) {
    let field = fixture.by_role(Role::SPIN_BUTTON).first().copied().expect("the number field");
    fixture.drag_at(field.center(), vec2(by, 0.0)).settle();
}

#[trial]
fn a_slider_field_scrubs_its_value_at_the_rate_it_is_given() {
    let (mut fixture, value, events) = exposure(Some(0.05));
    scrub_value(&mut fixture, 40.0);
    assert!((*value.borrow() - 2.5).abs() < 1e-9, "40 points at 0.05 a point add 2: {}", value.borrow());
    let seen = events.take();
    let count = |begin: bool| {
        seen.iter().filter(|event| if begin { matches!(event, EditEvent::Begin { .. }) } else { matches!(event, EditEvent::Commit { .. }) }).count()
    };
    assert_eq!((count(true), count(false)), (1, 1), "the scrub is one gesture: {seen:?}");
    scrub_value(&mut fixture, -400.0);
    assert_eq!(*value.borrow(), -5.0, "a scrub stops at the range");
}

/// A field over points that shows inches scrubs by its rate in inches: 40 points at 0.03 in a point add 1.2 in.
#[trial]
fn a_length_slider_field_scrubs_its_value_at_the_rate_it_is_given() {
    let value = Rc::new(RefCell::new(72.0));
    let held = Rc::clone(&value);
    let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = held.borrow_mut();
        SliderField::new("Depth", Bind::bound(&mut *current), 0.0..=720.0).lengths(lengths).scrub_step(0.03).show_at(ui, ROW);
    });
    fixture.motion(MotionMode::Off).settle();
    scrub_value(&mut fixture, 40.0);
    assert!((*value.borrow() - 158.4).abs() < 1e-6, "1.2 in over 72 pt is 158.4 pt: {}", value.borrow());
}

#[trial]
fn a_slider_field_without_a_scrub_rate_scrubs_by_its_step() {
    for rate in [None, Some(0.0), Some(-1.0), Some(f64::NAN)] {
        let (mut fixture, value, _) = exposure(rate);
        scrub_value(&mut fixture, 40.0);
        assert!((*value.borrow() - 0.9).abs() < 1e-9, "40 points at the 0.01 step add 0.4 for {rate:?}: {}", value.borrow());
    }
}

#[trial]
fn a_slider_field_can_hide_its_value_while_disabled_and_restore_it_when_enabled() {
    let value = Rc::new(RefCell::new(73.0));
    let enabled = Rc::new(Cell::new(false));
    let blank = Rc::new(Cell::new(false));
    let (bound, is_enabled, blank_when_disabled) = (value.clone(), enabled.clone(), blank.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.borrow_mut();
        let field = SliderField::new("Amount", Bind::bound(&mut *value), 0.0..=100.0).unit_kind(UnitKind::Percent).enabled(is_enabled.get());
        let field = if blank_when_disabled.get() { field.blank_when_disabled() } else { field };
        field.show_at(ui, ROW);
    });
    let rows = |fixture: &Fixture| {
        let field = fixture.by_role(Role::SPIN_BUTTON)[0];
        let slider = fixture.by_role(Role::SLIDER)[0];
        (field, slider)
    };
    let knobs = |fixture: &Fixture, track: Rect| {
        fixture
            .shape_bounds()
            .iter()
            .filter(|rect| track.contains(rect.center()) && rect.width() > 4.0 && rect.width() < 30.0 && rect.height() > 4.0)
            .count()
    };

    fixture.motion(MotionMode::Off).settle();
    let (field, slider) = rows(&fixture);
    let ids = (field.node, slider.node);
    assert_eq!(fixture.tree().numeric_of(field.node).unwrap().value, Some(73.0));
    assert!(knobs(&fixture, slider.rect) > 0, "the ordinary disabled slider still paints its thumb");

    blank.set(true);
    fixture.settle();
    let (field, slider) = rows(&fixture);
    assert_eq!((field.node, slider.node), ids, "the same controls expose the unavailable value");
    for target in [field, slider] {
        assert_eq!(fixture.tree().name_of(target.node), Some("Amount"));
        assert!(fixture.tree().is_disabled_key(target.node));
        assert_eq!(fixture.tree().numeric_of(target.node).unwrap().value, None);
        assert_eq!(fixture.tree().value_of(target.node).unwrap_or_default(), "");
    }
    assert!(!fixture.texts().iter().any(|text| field.rect.contains_rect(text.rect) && !text.text.is_empty()));
    assert_eq!(knobs(&fixture, slider.rect), 0, "the empty slider paints no thumb");
    fixture.drag_at(slider.center(), vec2(50.0, 0.0)).settle();
    assert_eq!(*value.borrow(), 73.0, "the disabled control does not edit the bound value");

    enabled.set(true);
    fixture.settle();
    let (field, slider) = rows(&fixture);
    assert_eq!((field.node, slider.node), ids);
    assert!(!fixture.tree().is_disabled_key(field.node));
    assert_eq!(fixture.tree().numeric_of(field.node).unwrap().value, Some(73.0));
    assert_eq!(fixture.tree().numeric_of(slider.node).unwrap().value, Some(73.0));
    assert!(knobs(&fixture, slider.rect) > 0, "enabling the row restores its thumb");
}
