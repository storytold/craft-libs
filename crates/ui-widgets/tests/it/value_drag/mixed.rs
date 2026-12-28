//! A mixed slider: the bare track, with no thumb to see, grab or name, until an edit gives it a value.

use super::FIELD;
use craft_behavior::{Mixed, MotionMode};
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::form::SliderField;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::tile_grid::{ThumbnailSlider, TileZoom};
use craft_ui::value_drag::{Slider, SliderFill, SliderThumb, TrackPress};
use egui::{Id, Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Value = Rc<RefCell<Mixed<f64>>>;

/// A slider from 0 to 100 over `value` that resets to 70, set up by `with`, and its id.
fn slider(value: &Value, with: impl Fn(Slider<'_>) -> Slider<'_> + 'static) -> (Fixture, Id) {
    let id = Rc::new(Cell::new(Id::NULL));
    let (seen, bound) = (Rc::clone(&id), Rc::clone(value));
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.borrow_mut();
        let slider = with(Slider::new(Bind::bound_mixed(&mut *value).reset(70.0), 0.0..=100.0).label("Opacity").automation_key("opacity"));
        seen.set(slider.show_at(ui, FIELD).response.id);
    });
    fixture.motion(MotionMode::Off).settle();
    (fixture, id.get())
}

/// The painted shapes on `track` that do not span it: a thumb, or a fill to one.
fn marks(fixture: &Fixture, track: Rect) -> usize {
    let on_track = |rect: &&Rect| rect.is_positive() && track.contains(rect.center());
    fixture.shape_bounds().iter().filter(on_track).filter(|rect| rect.width() < track.width() * 0.8).count()
}

#[trial]
fn a_mixed_slider_paints_no_thumb_and_no_fill_whatever_its_look() {
    for thumb in [SliderThumb::Round, SliderThumb::Triangle, SliderThumb::Cap, SliderThumb::Tab] {
        for fill in [SliderFill::None, SliderFill::Start] {
            let value = Rc::new(RefCell::new(Mixed::Mixed));
            let (mut fixture, id) = slider(&value, move |slider| slider.thumb(thumb).fill(fill));
            assert_eq!(marks(&fixture, FIELD), 0, "{thumb:?}, {fill:?}: no thumb and no fill are painted");
            let spans = |rect: &Rect| FIELD.contains(rect.center()) && rect.width() >= FIELD.width() * 0.8;
            assert!(fixture.shape_bounds().iter().any(spans), "{thumb:?}, {fill:?}: the track is painted");
            assert_eq!(fixture.part_rect(id, Slider::THUMB), None, "{thumb:?}: there is no thumb to grab");

            *value.borrow_mut() = Mixed::Same(40.0);
            fixture.settle();
            assert!(marks(&fixture, FIELD) > 0, "{thumb:?}, {fill:?}: one value has a thumb");
        }
    }
}

#[trial]
fn a_mixed_slider_keeps_its_fill_origin_and_gains_a_span_with_a_value() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let (mut fixture, id) = slider(&value, |slider| slider.fill(SliderFill::From(20.0)));
    let mixed = fixture.shape_bounds().to_vec();
    let origin = *mixed.iter().find(|rect| FIELD.contains(rect.center()) && rect.height() > rect.width()).expect("the origin mark");
    assert_eq!(fixture.part_rect(id, Slider::THUMB), None);

    *value.borrow_mut() = Mixed::Same(80.0);
    fixture.settle();
    let thumb = fixture.part_rect(id, Slider::THUMB).expect("the thumb");
    let between = origin.center().lerp(thumb.center(), 0.5);
    let is_span = |rect: &Rect| rect.contains(between) && rect.width() > thumb.width() && rect.width() < FIELD.width() * 0.8;
    let is_thumb = |rect: &Rect| rect.center().distance(thumb.center()) < 1.0 && rect.width() < thumb.width() * 2.0;
    assert!(!mixed.iter().any(is_span), "the mixed track has no span");
    assert!(fixture.shape_bounds().contains(&origin), "the origin mark stays in place");
    assert!(fixture.shape_bounds().iter().any(is_span), "the fill spans toward the thumb");
    assert!(!mixed.iter().any(is_thumb) && fixture.shape_bounds().iter().any(is_thumb), "the thumb appears with a value");
}

#[trial]
fn a_press_at_the_start_of_a_mixed_track_sets_the_value_on_down() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let (mut fixture, id) = slider(&value, |slider| slider.track_press(TrackPress::OnPress));
    let at = Pos2::new(FIELD.left() + 8.0, FIELD.center().y);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    let set = value.borrow().same().copied().expect("the press set a value before the release");
    assert!(set < 10.0, "the value is the one under the pointer: {set}");
    fixture.release_at(at).settle();
    assert_eq!(*value.borrow(), Mixed::Same(set), "the release keeps it");
    assert!(fixture.part_rect(id, Slider::THUMB).is_some_and(|thumb| thumb.contains(at)), "the thumb stands under the pointer");
}

#[trial]
fn a_mixed_track_with_a_drag_only_policy_sets_a_value_on_drag() {
    for policy in [TrackPress::DragOnly, TrackPress::DesktopDragOnly] {
        let value = Rc::new(RefCell::new(Mixed::Mixed));
        let (mut fixture, _) = slider(&value, move |slider| slider.track_press(policy));
        let at = FIELD.center();
        fixture.click_at(at).settle();
        assert_eq!(*value.borrow(), Mixed::Mixed, "{policy:?}: a click leaves the value mixed");

        fixture.drag_at(at, Vec2::new(40.0, 0.0)).settle();
        assert!(value.borrow().same().is_some(), "{policy:?}: a drag sets a value");
    }
}

#[trial]
fn a_keyed_mixed_slider_names_its_track_and_no_thumb() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let (mut fixture, _) = slider(&value, |slider| slider);
    assert_eq!(fixture.tree().find_key("opacity.track").len(), 1);
    assert!(fixture.tree().find_key("opacity.thumb").is_empty(), "a script finds no thumb to drag");

    *value.borrow_mut() = Mixed::Same(40.0);
    fixture.settle();
    assert_eq!(fixture.tree().find_key("opacity.thumb").len(), 1);
}

#[trial]
fn the_thumb_node_of_a_mixed_slider_has_the_thumbs_bounds_from_the_frame_it_appears_in() {
    let at = FIELD.center();
    for (edit, last) in [("click", pointer::release(at)), ("reset", key_press(Key::Delete, Modifiers::NONE))] {
        let value = Rc::new(RefCell::new(Mixed::Mixed));
        let (mut fixture, _) = slider(&value, |slider| slider);
        if edit == "click" {
            fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
        } else {
            fixture.key(Key::Tab, Modifiers::NONE);
        }
        assert_eq!(*value.borrow(), Mixed::Mixed, "{edit}: not edited yet");
        let mut events = vec![last];
        let thumb = (0..4)
            .find_map(|_| {
                fixture.frame(std::mem::take(&mut events));
                let node = fixture.tree().find_key("opacity.thumb").first().copied()?;
                Some(fixture.target(node).expect("the thumb's bounds").rect)
            })
            .unwrap_or_else(|| panic!("{edit}: the slider has a thumb"));
        assert!(thumb.width() < FIELD.width() / 2.0, "{edit}: the node is the thumb and not the whole slider: {thumb:?}");
    }
}

#[trial]
fn a_drag_cancelled_back_to_mixed_leaves_no_thumb() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let (mut fixture, _) = slider(&value, |slider| slider);
    let at = FIELD.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + Vec2::new(30.0, 0.0))]).idle(1);
    assert_eq!(fixture.tree().find_key("opacity.thumb").len(), 1, "the drag shows its value");

    fixture.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
    assert_eq!(fixture.tree().find_key("opacity.track").len(), 1);
    assert!(fixture.tree().find_key("opacity.thumb").is_empty(), "the thumb's node goes in the frame of the cancel");
    assert_eq!(marks(&fixture, FIELD), 0, "so does the thumb");
}

#[trial]
fn a_press_on_the_thumb_still_drags_when_the_host_turns_the_value_mixed_before_it_moves() {
    let value = Rc::new(RefCell::new(Mixed::Same(50.0)));
    let (mut fixture, id) = slider(&value, |slider| slider);
    let from = fixture.part_rect(id, Slider::THUMB).expect("the thumb").center();
    let to = from + Vec2::new(40.0, 0.0);
    fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);

    *value.borrow_mut() = Mixed::Mixed;
    fixture.idle(1);
    assert_eq!(marks(&fixture, FIELD), 0, "the held slider shows the mixed value");
    fixture.frame(vec![pointer::moved(to)]);
    assert!(value.borrow().same().is_some_and(|value| *value > 50.0), "the drag sets a value before release");
    fixture.idle(1);
    let node = *fixture.tree().find_key("opacity.thumb").first().expect("the thumb node");
    let thumb = fixture.target(node).expect("the thumb's bounds").rect;
    assert!(thumb.contains(to), "the thumb's node is where the thumb is drawn: {thumb:?}");
    fixture.release_at(to).settle();
    assert!(fixture.part_rect(id, Slider::THUMB).is_some_and(|thumb| thumb.contains(to)));
}

#[trial]
fn a_mixed_slider_field_shows_no_thumb_until_a_press_gives_a_value() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let bound = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.borrow_mut();
        let row = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(300.0, 70.0));
        SliderField::new("Opacity", Bind::bound_mixed(&mut *value), 0.0..=100.0).show_at(ui, row);
    });
    fixture.motion(MotionMode::Off).settle();
    let track = fixture.by_role(Role::SLIDER)[0].rect;
    assert_eq!(marks(&fixture, track), 0, "the row's track is bare");

    fixture.click_at(track.center()).settle();
    assert_eq!(*value.borrow(), Mixed::Same(50.0));
    assert!(marks(&fixture, track) > 0, "the thumb stands at the new value");
}

#[trial]
fn clicking_a_mixed_thumbnail_slider_sets_its_value_and_shows_its_thumb() {
    let value = Rc::new(RefCell::new(Mixed::Mixed));
    let bound = Rc::clone(&value);
    let zoom = TileZoom::bounded(0.5, 2.5, 0.25, 1.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.borrow_mut();
        ThumbnailSlider::new("Size", Bind::bound_mixed(&mut *value), zoom).show(ui);
    });
    fixture.motion(MotionMode::Off).settle();
    let track = fixture.by_role(Role::SLIDER)[0].rect;
    assert_eq!(marks(&fixture, track), 0, "the mixed track has no thumb");

    let at = track.center();
    fixture.click_at(at).settle();
    let set = value.borrow().same().copied().expect("the click set the bound value");
    assert!(set > zoom.default_value() && set < *zoom.range().end());
    assert!(fixture.shape_bounds().iter().any(|rect| rect.contains(at) && rect.width() < track.width() / 4.0), "the thumb covers the click");
}
