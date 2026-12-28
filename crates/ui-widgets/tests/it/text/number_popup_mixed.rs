//! The popup slider of a number field with no number to show: a mixed value, or a blank one.

use craft_behavior::Mixed;
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, PopupSliderEscape, PopupSliderPlace};
use egui::{Key, Modifiers, Rect, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

type Value = Rc<RefCell<Mixed<Option<f64>>>>;

/// A Level field over `value` with a slider from 0 to 100, set up by `with`, its slider open.
fn opened(value: &Value, with: impl Fn(NumberField<'_, Option<f64>>) -> NumberField<'_, Option<f64>> + 'static) -> Fixture {
    let bound = Rc::clone(value);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.borrow_mut();
        with(NumberField::new("Level", Bind::bound_mixed(&mut *value)).range(0.0..=100.0).step(1.0).popup_slider(0.0..=100.0)).show(ui);
    });
    fixture.room(Vec2::new(1000.0, 800.0)).settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the field shows its chevron");
    fixture.click(&chevron).settle();
    assert!(slider_open(&fixture), "the chevron opened the slider");
    fixture
}

fn slider_open(fixture: &Fixture) -> bool {
    !fixture.by_role(Role::SLIDER).is_empty()
}

fn track(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::SLIDER).first().expect("the slider is open").rect
}

/// Whether anything narrower than the track is painted on it: a thumb, or a fill to one.
fn shows_thumb(fixture: &Fixture) -> bool {
    let track = track(fixture);
    fixture.shape_bounds().iter().any(|rect| rect.is_positive() && track.contains(rect.center()) && rect.width() < track.width() * 0.8)
}

/// The slider's value as assistive technology reads it.
fn read_value(fixture: &Fixture) -> Option<String> {
    let slider = *fixture.by_role(Role::SLIDER).first().expect("the slider is open");
    fixture.tree().value_of(slider.node).map(str::to_owned)
}

fn number(value: &Value) -> Option<f64> {
    value.borrow().same().copied().flatten()
}

#[trial]
fn a_popup_slider_with_no_number_shows_no_thumb_until_it_gets_one() {
    for place in [PopupSliderPlace::FieldAligned, PopupSliderPlace::UnderThumb] {
        for start in [Mixed::Mixed, Mixed::Same(None)] {
            let value = Rc::new(RefCell::new(start));
            let mut fixture = opened(&value, move |field| field.popup_slider_place(place));
            assert!(!shows_thumb(&fixture), "{place:?}, {start:?}: the track is bare");
            assert!(read_value(&fixture).is_none_or(|text| !text.contains("50")), "{place:?}, {start:?}: the middle is not read as the value");
            assert_eq!(*value.borrow(), start, "{place:?}: opening the slider changes nothing");

            *value.borrow_mut() = Mixed::Same(Some(50.0));
            fixture.settle();
            assert!(shows_thumb(&fixture), "{place:?}: a number has a thumb");
        }
    }
}

#[trial]
fn a_click_in_the_middle_of_a_mixed_popup_slider_sets_the_value() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let mut fixture = opened(&value, |field| field);
    let middle = track(&fixture).center();
    fixture.click_at(middle).settle();
    assert_eq!(*value.borrow(), Mixed::Same(Some(50.0)));
    assert!(shows_thumb(&fixture), "the thumb stands at the new value");
}

/// The slider reaches past the field's range, whose nearest value to the slider's middle is 10.
#[trial]
fn the_first_step_of_a_mixed_popup_slider_counts_from_the_middle_kept_in_the_fields_range() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let mut fixture = opened(&value, |field| field.range(0.0..=10.0));
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(number(&value), Some(9.0), "Left steps down from the field's own top");
}

#[trial]
fn a_mixed_strip_opens_with_its_middle_under_the_chevron_whatever_the_fields_range() {
    let left = |start: Mixed<Option<f64>>, top: f64| {
        let value = Rc::new(RefCell::new(start));
        track(&opened(&value, move |field| field.range(0.0..=top).popup_slider_place(PopupSliderPlace::UnderThumb))).left()
    };
    let middle = left(Mixed::Same(Some(50.0)), 100.0);
    assert!((left(Mixed::Same(Some(10.0)), 10.0) - middle).abs() > 1.0, "the strip moves with the opening value");
    assert!((left(Mixed::Mixed, 10.0) - middle).abs() < 1.0, "the strip opens where it does for the middle");

    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let one_value = opened(&value, |field| field.whole_only(true).popup_slider(1.2..=2.8).popup_slider_place(PopupSliderPlace::UnderThumb));
    assert!((track(&one_value).left() - middle).abs() < 1.0, "a track with one whole number opens there too");
}

#[trial]
fn escape_after_the_step_that_gave_a_mixed_field_its_value_keeps_the_step() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let mut fixture = opened(&value, |field| field.popup_slider_escape_undoes_step());
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let first = number(&value).expect("Right gave the mixed field a number");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(number(&value), Some(first), "the field does not take the middle, which it never held");

    *value.borrow_mut() = Mixed::Mixed;
    let mut fixture = opened(&value, |field| field.popup_slider_escape_undoes_step());
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle().key(Key::ArrowRight, Modifiers::NONE).settle();
    assert!(number(&value) > Some(first), "the second step moved the value on");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(number(&value), Some(first), "Escape undid the second step only");
}

#[trial]
fn escape_after_a_step_from_mixed_does_not_put_back_an_older_number() {
    let value = Rc::new(RefCell::new(Mixed::Same(Some(20.0))));
    let mut fixture = opened(&value, |field| field.popup_slider_escape_undoes_step());
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(number(&value), Some(21.0));
    *value.borrow_mut() = Mixed::Mixed;
    fixture.settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let stepped = number(&value).expect("Right gave the mixed field a number");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(number(&value), Some(stepped), "the number from before the field turned mixed stays gone");
}

#[trial]
fn escape_that_ends_the_first_edit_leaves_the_field_mixed() {
    for escape in [PopupSliderEscape::KeepLast, PopupSliderEscape::Restore] {
        let value = Rc::new(RefCell::new(Mixed::Mixed));
        let mut fixture = opened(&value, move |field| field.popup_slider_escape(escape));
        let from = track(&fixture).center();
        fixture.drag_hold_at(from, Vec2::new(30.0, 0.0));
        assert!(number(&value).is_some_and(|value| value > 50.0), "{escape:?}: the drag sets a value");
        fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(*value.borrow(), Mixed::Mixed, "{escape:?}: Escape cancels the drag");
        fixture.release_at(from + Vec2::new(30.0, 0.0)).settle();
        assert_eq!(*value.borrow(), Mixed::Mixed, "{escape:?}: the release changes nothing");
    }

    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let mut fixture = opened(&value, |field| field.popup_slider_escape_undoes_step());
    fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::NONE), key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert!(!slider_open(&fixture), "Escape closed the slider");
    assert_eq!(*value.borrow(), Mixed::Mixed, "a step in the pass of the Escape does not land");
}
