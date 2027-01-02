//! A value control bound to NaN or infinity has no number to show: it looks, reads and steps as a mixed one does.

use super::FIELD;
use craft_behavior::{CancelReason, EditEvent, EditEvents, EditPolicy, Mixed, MotionMode, Value};
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::form::SliderField;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use craft_ui::value_drag::{
    AngleDial, DialDrag, DialFill, PointMark, PointPicker, RangeSlider, RangeSliderForm, ScalarKeyPolicy, Slider, SliderFill, Thumb, ThumbRow,
    TrackPress,
};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NOT_NUMBERS: [f64; 3] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];

type Shared<T> = Rc<RefCell<T>>;

fn shared<T>(value: T) -> Shared<T> {
    Rc::new(RefCell::new(value))
}

/// The value assistive technology reads from the slider node `at`.
fn read(fixture: &Fixture, at: &Target) -> Option<f64> {
    fixture.tree().numeric_of(at.node).expect("the node has numeric metadata").value
}

/// The node with a numeric value, of a control that has one.
fn only_slider(fixture: &Fixture) -> Target {
    *fixture.by_role(Role::SLIDER).first().expect("the slider node")
}

/// A slider from 0 to 100 over `value`, set up by `with`, and its id.
fn slider(value: &Shared<Mixed<f64>>, with: fn(Slider<'_>) -> Slider<'_>) -> (Fixture, Id) {
    let id = Rc::new(Cell::new(Id::NULL));
    let (seen, bound) = (Rc::clone(&id), Rc::clone(value));
    let mut fixture = Fixture::new(move |ui| {
        let mut value = bound.borrow_mut();
        let slider = with(Slider::new(Bind::bound_mixed(&mut *value), 0.0..=100.0).label("Opacity").automation_key("opacity"));
        seen.set(slider.show_at(ui, FIELD).response.id);
    });
    fixture.motion(MotionMode::Off).settle();
    (fixture, id.get())
}

#[trial]
fn a_slider_bound_to_no_finite_number_shows_no_thumb_no_fill_and_no_value() {
    for start in NOT_NUMBERS {
        let value = shared(Mixed::Same(start));
        let (mut fixture, id) = slider(&value, |slider| slider.fill(SliderFill::Start).value_text("Quiet"));
        let node = only_slider(&fixture);
        assert_eq!(read(&fixture, &node), None, "{start}: no numeric value");
        assert_eq!(fixture.tree().value_of(node.node), None, "{start}: no words for a value it does not show");
        assert_eq!(fixture.part_rect(id, Slider::THUMB), None, "{start}: no thumb to grab");
        assert!(fixture.tree().find_key("opacity.thumb").is_empty(), "{start}: no thumb to name");
        let partial = |rect: &&Rect| rect.is_positive() && FIELD.contains(rect.center()) && rect.width() < FIELD.width() * 0.8;
        assert_eq!(fixture.shape_bounds().iter().filter(partial).count(), 0, "{start}: neither a thumb nor a fill is painted");

        *value.borrow_mut() = Mixed::Same(40.0);
        fixture.settle();
        assert_eq!(read(&fixture, &only_slider(&fixture)), Some(40.0));
        assert!(fixture.part_rect(id, Slider::THUMB).is_some(), "a number has a thumb");
    }
}

#[trial]
fn a_press_at_the_start_of_a_non_finite_slider_sets_the_value_on_down() {
    for start in [f64::NAN, f64::INFINITY] {
        let value = shared(Mixed::Same(start));
        let (mut fixture, _) = slider(&value, |slider| slider.track_press(TrackPress::OnPress));
        let at = Pos2::new(FIELD.left() + 8.0, FIELD.center().y);
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
        let set = value.borrow().same().copied().expect("the press gives the track a value");
        assert!((0.0..10.0).contains(&set), "{start}: the press sets a value near the start, got {set}");
        fixture.release_at(at).settle();
    }
}

#[trial]
fn a_non_finite_slider_with_a_custom_stepper_declares_both_step_actions() {
    for start in NOT_NUMBERS {
        let value = shared(Mixed::Same(start));
        let (fixture, _) = slider(&value, |slider| slider.stepper(|from, direction, steps| from + f64::from(direction) * steps * 5.0));
        let node = only_slider(&fixture).node;
        assert!(fixture.tree().declares_key(node, Declared::Increment), "{start}: Increment");
        assert!(fixture.tree().declares_key(node, Declared::Decrement), "{start}: Decrement");
    }
}

/// The value of the focused slider after `act`, from `start`.
fn slid(start: Mixed<f64>, with: fn(Slider<'_>) -> Slider<'_>, act: fn(&mut Fixture)) -> f64 {
    let value = shared(start);
    let (mut fixture, _) = slider(&value, with);
    fixture.key(Key::Tab, Modifiers::NONE);
    act(&mut fixture);
    fixture.settle();
    let value = value.borrow();
    *value.same().expect("the edit gives the slider a value")
}

/// Every relative edit of a slider with no number counts from where one of a mixed slider does.
#[trial]
fn a_slider_bound_to_no_finite_number_steps_as_a_mixed_one() {
    type With = fn(Slider<'_>) -> Slider<'_>;
    type Act = fn(&mut Fixture);
    let looks: [(&str, With); 3] = [
        ("plain", |slider| slider.step(1.0)),
        ("stepper", |slider| slider.stepper(|from: f64, direction: i32, steps: f64| from + f64::from(direction) * steps * 5.0)),
        ("key policy", |slider| slider.key_policy(ScalarKeyPolicy::new(4.0))),
    ];
    let edits: [(&str, Act); 3] = [
        ("Right", |fixture| {
            fixture.key(Key::ArrowRight, Modifiers::NONE);
        }),
        ("Left", |fixture| {
            fixture.key(Key::ArrowLeft, Modifiers::NONE);
        }),
        ("the wheel", |fixture| {
            fixture.frame(vec![pointer::moved(FIELD.center())]).frame(vec![pointer::wheel_lines(1.0)]);
        }),
    ];
    for (look, with) in looks {
        for (edit, act) in edits {
            let expected = slid(Mixed::Mixed, with, act);
            assert!(expected > 0.0 && expected < 100.0, "{look}, {edit}: a mixed slider steps inside its range");
            for start in NOT_NUMBERS {
                assert_eq!(slid(Mixed::Same(start), with, act), expected, "{look}, {edit} from {start}");
            }
        }
    }
}

/// The slider of a field reads no value while the field holds no finite number, and its keys count as from a mixed one.
#[trial]
fn a_slider_field_bound_to_no_finite_number_steps_its_slider_as_a_mixed_one() {
    let row = Rect::from_min_size(Pos2::new(20.0, 20.0), Vec2::new(300.0, 70.0));
    let stepped = |start: Mixed<f64>, policy: Option<ScalarKeyPolicy>, key| {
        let value = shared(start);
        let bound = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut value = bound.borrow_mut();
            let field = SliderField::new("Opacity", Bind::bound_mixed(&mut *value), 0.0..=100.0);
            let field = if let Some(policy) = policy { field.key_policy(policy) } else { field };
            field.show_at(ui, row);
        });
        fixture.motion(MotionMode::Off).settle();
        let track = only_slider(&fixture);
        let read = read(&fixture, &track);
        // A click on the track gives the slider the focus and a value; the app then takes the value back.
        fixture.click_at(track.rect.center()).settle();
        *value.borrow_mut() = start;
        fixture.settle();
        fixture.key(key, Modifiers::NONE).settle();
        let value = value.borrow();
        (read, *value.same().expect("the key gives the field a value"))
    };
    let plain_policy = ScalarKeyPolicy::new(4.0);
    let grid_policy = plain_policy.model_step(5.0);
    for (policy, key) in [(None, Key::ArrowRight), (Some(plain_policy), Key::ArrowRight), (Some(grid_policy), Key::ArrowUp)] {
        let mixed = stepped(Mixed::Mixed, policy, key);
        assert_eq!(mixed.0, None);
        assert!(mixed.1 > 0.0 && mixed.1 < 100.0);
        if policy == Some(grid_policy) {
            assert_eq!(mixed.1.rem_euclid(5.0), 0.0, "the key lands on the model grid");
        }
        for start in NOT_NUMBERS {
            assert_eq!(stepped(Mixed::Same(start), policy, key), mixed, "{start}, {key:?}, key policy: {policy:?}");
        }
    }
}

type Ends = (Mixed<f64>, Mixed<f64>);
type EndEvents = Shared<Vec<EditEvent<Ends>>>;

/// A range slider from 0 to 100 over `ends` with the least span `least`, and the events it reports.
fn range(ends: &Shared<Ends>, least: Option<f64>) -> (Fixture, EndEvents) {
    let (fixture, events, _) = range_with_form(ends, least, RangeSliderForm::default());
    (fixture, events)
}

/// [`range`] in `form`, and whether a response was ever marked changed.
fn range_with_form(ends: &Shared<Ends>, least: Option<f64>, form: RangeSliderForm) -> (Fixture, EndEvents, Rc<Cell<bool>>) {
    let events = shared(Vec::new());
    let changed = Rc::new(Cell::new(false));
    let (bound, reported) = (Rc::clone(ends), Rc::clone(&events));
    let saw_change = Rc::clone(&changed);
    let mut fixture = Fixture::new(move |ui| {
        let mut ends = bound.borrow_mut();
        let slider = RangeSlider::new(Bind::bound(&mut *ends), 0.0..=100.0).step(1.0).form(form).label("Hue");
        let slider = if let Some(least) = least { slider.min_span(least) } else { slider };
        let out = slider.show_at(ui, FIELD);
        saw_change.set(saw_change.get() || out.response.changed());
        reported.borrow_mut().extend(out.events);
    });
    fixture.motion(MotionMode::Off).settle();
    (fixture, events, changed)
}

/// An end offers Increment, Decrement and `SetValue` while some place keeps the least span, and none of them otherwise.
#[trial]
fn a_range_end_with_no_place_to_go_offers_no_value_action() {
    // The ends are at 30 and 60 of 0 to 100: a span of 100 has room in the range and none beside either end.
    for (least, offers) in [(5.0, true), (40.0, true), (100.0, false), (200.0, false)] {
        let ends = shared((Mixed::Same(30.0), Mixed::Same(60.0)));
        let (fixture, _) = range(&ends, Some(least));
        let nodes = fixture.by_role(Role::SLIDER);
        assert_eq!(nodes.len(), 2, "least span {least}: a node for each end");
        for node in nodes {
            let declares = |action| fixture.tree().declares_key(node.node, action);
            assert_eq!(declares(Declared::SetValue), offers, "least span {least}: SetValue");
            assert_eq!(declares(Declared::Increment) || declares(Declared::Decrement), offers, "least span {least}: a step");
        }
    }
    // The least span is the whole range, so each end has one place: an end that stands there has nothing to set.
    for (upper, offers) in [(100.0, false), (90.0, true), (f64::NAN, true)] {
        let ends = shared((Mixed::Same(0.0), Mixed::Same(upper)));
        let (fixture, _) = range(&ends, Some(100.0));
        let nodes = fixture.by_role(Role::SLIDER);
        assert_eq!(nodes.len(), 2, "upper end {upper}: a node for each end");
        assert_eq!(fixture.tree().declares_key(nodes[1].node, Declared::SetValue), offers, "upper end {upper}: SetValue");
    }
}

#[trial]
fn a_range_body_drag_leaves_a_pair_with_a_missing_end_unchanged() {
    for form in [RangeSliderForm::default(), RangeSliderForm::Span] {
        for least in [None, Some(5.0)] {
            for lower in [Mixed::Mixed, Mixed::Same(f64::NAN)] {
                let ends = shared((lower, Mixed::Same(60.0)));
                let (mut fixture, events, changed) = range_with_form(&ends, least, form);
                let at = Pos2::new(FIELD.left() + FIELD.width() * 0.3, FIELD.center().y);
                fixture.drag_at(at, Vec2::new(30.0, 0.0)).settle();
                assert_eq!(ends.borrow().0.same().map(|n| n.to_bits()), lower.same().map(|n| n.to_bits()), "{form:?}, {least:?}, {lower:?}");
                assert_eq!(ends.borrow().1, Mixed::Same(60.0));
                assert!(events.borrow().is_empty(), "{form:?}, {least:?}, {lower:?}: no edit");
                assert!(!changed.get(), "{form:?}, {least:?}, {lower:?}: response unchanged");
            }
        }
    }
}

#[trial]
fn a_range_with_a_non_finite_end_paints_like_a_mixed_end_and_has_no_value_text() {
    let ends = shared((Mixed::Same(40.0), Mixed::Mixed));
    let (mut fixture, _) = range(&ends, None);
    let mixed = fixture.shape_bounds().len();
    for start in NOT_NUMBERS {
        ends.borrow_mut().1 = Mixed::Same(start);
        fixture.settle();
        let range = fixture.by_label("Hue").expect("the range");
        let upper = fixture.by_role(Role::SLIDER)[1];
        assert_eq!(fixture.shape_bounds().len(), mixed, "{start}: paints like a mixed end");
        assert_eq!(fixture.tree().value_of(range.node), None, "{start}: no range text");
        assert_eq!(fixture.tree().value_of(upper.node), None, "{start}: no upper end text");
    }
}

/// The end with no number reads no value, and a drag of the other end is one edit that leaves it as the app gave it.
#[trial]
fn a_range_slider_end_bound_to_no_finite_number_reads_none_and_stays_as_it_is() {
    for start in NOT_NUMBERS {
        for least in [None, Some(5.0)] {
            let ends = shared((Mixed::Same(40.0), Mixed::Same(start)));
            let (mut fixture, events) = range(&ends, least);
            let nodes = fixture.by_role(Role::SLIDER);
            let (lower, upper) = (nodes[0], nodes[1]);
            assert_eq!((read(&fixture, &lower), read(&fixture, &upper)), (Some(40.0), None), "{start}, {least:?}");

            fixture.drag(&lower, Vec2::new(20.0, 0.0)).settle();
            let dragged = *ends.borrow();
            assert!(dragged.0.same().is_some_and(|lower| *lower > 40.0), "{start}, {least:?}: the drag moves the lower end: {dragged:?}");
            let kept = dragged.1.same().expect("the upper end is not mixed");
            assert_eq!(kept.to_bits(), start.to_bits(), "{start}, {least:?}: the upper end stays as the app gave it");
            let events = events.borrow();
            let count = |of: fn(&EditEvent<Ends>) -> bool| events.iter().filter(|event| of(event)).count();
            assert_eq!(count(|event| matches!(event, EditEvent::Cancel { .. })), 0, "{start}, {least:?}: the drag is not canceled");
            assert_eq!(count(|event| matches!(event, EditEvent::Commit { .. })), 1, "{start}, {least:?}: the drag is one edit");
        }
    }
}

/// A key on an end with no number counts from its end of the range, where a mixed end sits.
#[trial]
fn a_key_gives_a_range_slider_end_with_no_finite_number_a_value() {
    let stepped = |upper: Mixed<f64>| {
        let ends = shared((Mixed::Same(40.0), upper));
        let (mut fixture, _) = range(&ends, None);
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).key(Key::ArrowLeft, Modifiers::NONE).settle();
        let ends = *ends.borrow();
        *ends.1.same().expect("the key gives the end a value")
    };
    let mixed = stepped(Mixed::Mixed);
    assert_eq!(mixed, 99.0, "one step below the end of the range");
    for start in NOT_NUMBERS {
        assert_eq!(stepped(Mixed::Same(start)), mixed, "{start}");
    }
}

/// An app that puts infinity in the other end during a drag has changed the document: the drag ends and the value stays.
#[trial]
fn infinity_written_to_the_other_end_ends_a_range_slider_drag() {
    let ends = shared((Mixed::Same(20.0), Mixed::Same(80.0)));
    let (mut fixture, events) = range(&ends, None);
    let lower = fixture.by_role(Role::SLIDER)[0].center();
    fixture.drag_hold_at(lower, Vec2::new(20.0, 0.0));
    ends.borrow_mut().1 = Mixed::Same(f64::INFINITY);
    fixture.frame(vec![pointer::moved(lower + Vec2::new(40.0, 0.0))]);
    fixture.release_at(lower + Vec2::new(40.0, 0.0)).settle();
    assert_eq!(ends.borrow().1, Mixed::Same(f64::INFINITY), "the app's value stays");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the drag is canceled");
}

/// A host that stores the ends in `f32` writes each proposal back rounded to it; the drag runs on.
#[trial]
fn a_range_slider_drag_survives_a_float32_write_back() {
    let stored = shared((0.2_f32, 0.8_f32));
    let events = shared(Vec::new());
    let (held, reported) = (Rc::clone(&stored), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let mut held = held.borrow_mut();
        let given = (Mixed::Same(f64::from(held.0)), Mixed::Same(f64::from(held.1)));
        let out = RangeSlider::new(Bind::given(given), 0.0..=1.0).label("Hue").show_at(ui, FIELD);
        if let Some((Mixed::Same(lower), Mixed::Same(upper))) = out.value() {
            *held = (*lower as f32, *upper as f32);
        }
        reported.borrow_mut().extend(out.events);
    });
    fixture.motion(MotionMode::Off).settle();
    let lower = fixture.by_role(Role::SLIDER)[0].center();
    let to = |x: f32| -> Vec<Event> { vec![pointer::moved(lower + Vec2::new(x, 0.0))] };
    fixture.frame(to(0.0)).frame(vec![pointer::press(lower)]);
    for x in [13.0, 27.0, 41.0] {
        fixture.frame(to(x));
    }
    fixture.release_at(lower + Vec2::new(41.0, 0.0)).settle();
    assert!(stored.borrow().0 > 0.3, "the drag moved the lower end");
    let events = events.borrow();
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the rounding does not cancel the drag");
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1, "the drag is one edit");
}

#[trial]
fn a_dial_bound_to_no_finite_number_reads_none_and_steps_as_a_mixed_one() {
    let stepped = |start: Mixed<f64>| {
        let value = shared(start);
        let bound = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut value = bound.borrow_mut();
            AngleDial::new(Bind::bound_mixed(&mut *value))
                .range(0.0..=90.0)
                .sweep(135.0)
                .fill(DialFill::FromStart)
                .value_text("Still")
                .label("Angle")
                .show(ui);
        });
        fixture.motion(MotionMode::Off).settle();
        let dial = fixture.by_label("Angle").expect("the dial");
        let shown = (read(&fixture, &dial), fixture.tree().value_of(dial.node).map(str::to_owned), fixture.shape_bounds().len());
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowRight, Modifiers::NONE).settle();
        let value = value.borrow();
        (shown, *value.same().expect("the key gives the dial an angle"))
    };
    let mixed = stepped(Mixed::Mixed);
    assert_eq!((mixed.0.0, mixed.0.1.as_deref()), (None, None));
    assert_eq!(mixed.1, 1.0, "one step from the start of the range");
    assert!(mixed.0.2 < stepped(Mixed::Same(45.0)).0.2, "an angle paints a needle and fill");
    for start in NOT_NUMBERS {
        assert_eq!(stepped(Mixed::Same(start)), mixed, "{start}: no angle, no words, no needle, and the same step");
    }
}

#[trial]
fn a_pointing_dial_bound_to_no_finite_number_looks_and_points_like_a_mixed_one() {
    let clicked = |start| {
        let value = shared(start);
        let bound = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            AngleDial::new(Bind::bound_mixed(&mut *bound.borrow_mut())).label("Angle").show(ui);
        });
        fixture.motion(MotionMode::Off).settle();
        let shapes = fixture.shape_bounds().len();
        let face = fixture.by_label("Angle").expect("the dial").rect;
        fixture.click_at(face.center() - Vec2::new(0.0, face.height() * 0.3)).settle();
        let angle = *value.borrow().same().expect("the click gives the dial an angle");
        (shapes, angle)
    };
    let mixed = clicked(Mixed::Mixed);
    assert!(mixed.1.is_finite());
    for start in NOT_NUMBERS {
        assert_eq!(clicked(Mixed::Same(start)), mixed, "{start}: same shape count and angle");
    }
}

/// An axis with no number reads none and steps from the middle; the other axis keeps its number.
#[trial]
fn a_point_picker_axis_bound_to_no_finite_number_reads_none_and_steps_as_a_mixed_one() {
    let stepped = |x: Mixed<f64>| {
        let point = shared([x, Mixed::Same(25.0)]);
        let bound = Rc::clone(&point);
        let mut fixture = Fixture::new(move |ui| {
            let mut point = bound.borrow_mut();
            PointPicker::new(Bind::bound(&mut *point), 0.0..=100.0, 0.0..=100.0).step(1.0).label("Point").show(ui);
        });
        fixture.motion(MotionMode::Off).settle();
        let axes = fixture.by_role(Role::SLIDER);
        let shown = [read(&fixture, &axes[0]), read(&fixture, &axes[1])];
        let picker = fixture.by_label("Point").expect("the picker");
        assert_eq!(fixture.tree().value_of(picker.node), None);
        assert_eq!(fixture.tree().value_of(axes[0].node), None);
        assert_eq!(fixture.tree().value_of(axes[1].node), Some("25"));
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowRight, Modifiers::NONE).settle();
        let point = *point.borrow();
        (shown, point)
    };
    let mixed = stepped(Mixed::Mixed);
    assert_eq!(mixed, ([None, Some(25.0)], [Mixed::Same(51.0), Mixed::Same(25.0)]));
    for start in NOT_NUMBERS {
        assert_eq!(stepped(Mixed::Same(start)), mixed, "{start}");
    }
}

/// Drag a control whose binding holds NaN until the gesture commits.
fn commit_nan_drag<T: Value + std::fmt::Debug>(
    start: T,
    show: impl Fn(&mut Ui, Bind<'_, T>) -> EditEvents<T> + 'static,
    target: impl FnOnce(&Fixture) -> Pos2,
    has_nan: impl Fn(&T) -> bool,
) -> T {
    let value = shared(start);
    let events = shared(Vec::new());
    let (bound, reported) = (Rc::clone(&value), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = bound.borrow_mut();
        let bind = Bind::bound(&mut *bound);
        reported.borrow_mut().extend(show(ui, bind.policy(EditPolicy::OnCommit)));
    });
    fixture.motion(MotionMode::Off).settle();
    let at = target(&fixture);
    let by = Vec2::new(25.0, -12.0);
    fixture.drag_hold_at(at, by);
    assert!(has_nan(&value.borrow()), "the binding keeps NaN during the drag");
    fixture.release_at(at + by).settle();
    let events = events.borrow();
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "{events:?}");
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1, "{events:?}");
    value.borrow().clone()
}

#[trial]
fn a_slider_drag_from_nan_commits_on_release() {
    let value =
        commit_nan_drag(f64::NAN, |ui, bind| Slider::new(bind, 0.0..=100.0).show_at(ui, FIELD).events, |_| FIELD.center(), |value| value.is_nan());
    assert!(value.is_finite());
}

#[trial]
fn a_slider_field_drag_from_nan_commits_on_release() {
    for round_trip in [false, true] {
        let value = commit_nan_drag(
            f64::NAN,
            move |ui, bind| {
                let row = Rect::from_min_size(FIELD.min, Vec2::new(300.0, 70.0));
                SliderField::new("Opacity", bind, 0.0..=100.0).round_trip_f32(round_trip).show_at(ui, row).edit.events
            },
            |fixture| only_slider(fixture).center(),
            |value| value.is_nan(),
        );
        assert!(value.is_finite(), "round_trip_f32: {round_trip}");
    }
}

#[trial]
fn a_relative_dial_drag_from_nan_commits_on_release() {
    let value = commit_nan_drag(
        f64::NAN,
        |ui, bind| AngleDial::new(bind).label("Angle").range(0.0..=90.0).drag(DialDrag::Relative).show(ui).events,
        |fixture| fixture.by_label("Angle").expect("the dial").center(),
        |value| value.is_nan(),
    );
    assert!(value.is_finite());
}

#[trial]
fn a_point_picker_drag_from_nan_commits_on_release() {
    let value = commit_nan_drag(
        [Mixed::Same(f64::NAN), Mixed::Same(25.0)],
        |ui, bind| PointPicker::new(bind, 0.0..=100.0, 0.0..=100.0).label("Point").show(ui).events,
        |fixture| fixture.by_label("Point").expect("the picker").center(),
        |value| value[0].same().is_some_and(|value| value.is_nan()),
    );
    assert!(value.iter().all(|axis| axis.same().is_some_and(|value| value.is_finite())));
}

#[trial]
fn a_small_host_change_cancels_a_point_picker_drag_when_the_policy_rejects_it() {
    let point = shared(Mixed::each([0.5, 0.5]));
    let events = shared(Vec::new());
    let (bound, reported) = (Rc::clone(&point), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let out = PointPicker::new(Bind::bound(&mut *bound.borrow_mut()), 0.0..=1.0, 0.0..=1.0).host_same(|_, _| false).label("Point").show(ui);
        reported.borrow_mut().extend(out.events);
    });
    fixture.motion(MotionMode::Off).settle();
    let start = fixture.by_label("Point").expect("the picker").center();
    let by = Vec2::new(20.0, 15.0);
    fixture.drag_hold_at(start, by);
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the drag is running");
    let mut changed = *point.borrow();
    changed[0] = Mixed::Same(changed[0].same().expect("the drag gives x a value") + 1e-7);
    *point.borrow_mut() = changed;
    fixture.frame(vec![pointer::moved(start + by * 1.5)]);
    fixture.release_at(start + by * 1.5).settle();
    assert_eq!(*point.borrow(), changed, "the host's value stays");
    let events = events.borrow();
    assert!(events.iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::HostChanged, .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "{events:?}");
}

#[trial]
fn a_point_picker_keeps_its_pointer_mark_when_the_host_keeps_a_nan_axis() {
    let point = shared(Mixed::each([f64::NAN, 50.0]));
    let bound = Rc::clone(&point);
    let mut fixture = Fixture::new(move |ui| {
        let mut stored = bound.borrow_mut();
        let bind = Bind::given(*stored).policy(EditPolicy::OnCommit);
        let out = PointPicker::new(bind, 0.0..=100.0, 0.0..=100.0).step(10.0).mark(PointMark::Ring).mark_at_pointer(true).label("Point").show(ui);
        if let Some(next) = out.events.committed() {
            stored[1] = next[1];
        }
    });
    fixture.motion(MotionMode::Off).settle();
    let well = fixture.by_label("Point").expect("the picker").rect;
    let picked = well.min + well.size() * 0.23;
    fixture.click_at(picked).settle();
    assert!(point.borrow()[0].same().is_some_and(|x| x.is_nan()), "the host keeps x as NaN");
    assert!(point.borrow()[1].same().is_some_and(|y| *y < 50.0), "the host accepts y");
    let ring = fixture.frame_shapes().iter().find_map(|shape| match shape {
        egui::Shape::Circle(circle) if circle.stroke.width > 0.0 && well.expand(0.5).contains(circle.center) => Some(circle.center),
        _ => None,
    });
    assert!(ring.expect("the picker's ring").distance(picked) <= 1.0, "the ring stays at the pointer");
}

#[trial]
fn a_slider_ignores_non_finite_set_value_requests() {
    let value = shared(40.0);
    let events = shared(Vec::new());
    let (bound, reported) = (Rc::clone(&value), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = bound.borrow_mut();
        let slider = Slider::new(Bind::bound(&mut *bound), 0.0..=100.0).label("Opacity");
        reported.borrow_mut().extend(slider.show_at(ui, FIELD).events);
    });
    fixture.motion(MotionMode::Off).settle();
    let node = only_slider(&fixture);
    for next in NOT_NUMBERS {
        fixture.access(AccessActionKind::SetValue(next), &node).settle();
        assert_eq!(*value.borrow(), 40.0, "{next}");
        assert!(events.borrow().is_empty(), "{next}: no edit");
    }
}

#[trial]
fn a_slider_fields_number_child_ignores_non_finite_set_value_requests() {
    for round_trip in [false, true] {
        let value = shared(40.0);
        let events = shared(Vec::new());
        let (bound, reported) = (Rc::clone(&value), Rc::clone(&events));
        let row = Rect::from_min_size(FIELD.min, Vec2::new(300.0, 70.0));
        let mut fixture = Fixture::new(move |ui| {
            let out = SliderField::new("Opacity", Bind::bound(&mut *bound.borrow_mut()), 0.0..=100.0).round_trip_f32(round_trip).show_at(ui, row);
            reported.borrow_mut().extend(out.edit.events);
        });
        fixture.motion(MotionMode::Off).settle();
        let number = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number child");
        for next in NOT_NUMBERS {
            fixture.access(AccessActionKind::SetValue(next), &number).settle();
            assert_eq!(*value.borrow(), 40.0, "{next}, round_trip_f32: {round_trip}");
            assert!(events.borrow().is_empty(), "{next}, round_trip_f32: {round_trip}: no edit");
        }
    }
}

#[trial]
fn a_range_slider_ignores_non_finite_set_value_requests() {
    let initial = (Mixed::Same(20.0), Mixed::Same(80.0));
    let value = shared(initial);
    let (mut fixture, events) = range(&value, None);
    for thumb in fixture.by_role(Role::SLIDER) {
        for next in NOT_NUMBERS {
            fixture.access(AccessActionKind::SetValue(next), &thumb).settle();
            assert_eq!(*value.borrow(), initial, "{next}");
            assert!(events.borrow().is_empty(), "{next}: no edit");
        }
    }
}

/// Among numbers so large that the least span rounds away, an end still stays that far from the other one.
#[trial]
fn the_least_span_holds_where_it_is_smaller_than_the_step_between_two_numbers() {
    const START: f64 = 1e16;
    for (initial, thumb) in [((f64::NAN, START + 8.0), 1), ((START, START + 8.0), 1), ((START, START + 8.0), 0)] {
        let ends = shared((Mixed::Same(initial.0), Mixed::Same(initial.1)));
        let bound = Rc::clone(&ends);
        let mut fixture = Fixture::new(move |ui| {
            let mut ends = bound.borrow_mut();
            let slider = RangeSlider::new(Bind::bound(&mut *ends), START..=START + 8.0).min_span(1.0).label("Hue");
            let _ = slider.show_at(ui, FIELD);
        });
        fixture.motion(MotionMode::Off).settle();
        let target = fixture.by_role(Role::SLIDER)[thumb];
        // The request asks for the place of the other end.
        let asked = if thumb == 1 { START } else { START + 8.0 };
        fixture.access(AccessActionKind::SetValue(asked), &target).settle();
        let ends = ends.borrow();
        let number = |end: &Mixed<f64>| end.same().copied().unwrap_or(START);
        let lower = Some(number(&ends.0)).filter(|end| end.is_finite()).unwrap_or(START);
        assert!(number(&ends.1) - lower >= 1.0, "{initial:?}: thumb {thumb} leaves no span: {ends:?}");
        assert!(number(&ends.1) - lower < 8.0, "{initial:?}: thumb {thumb} moves: {ends:?}");
    }
}

#[trial]
fn a_thumb_row_ignores_non_finite_set_value_requests() {
    let initial = Mixed::each([20.0, 80.0]);
    let value = shared(initial);
    let events = shared(Vec::new());
    let (bound, reported) = (Rc::clone(&value), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = bound.borrow_mut();
        let row = ThumbRow::new(Bind::bound(&mut *bound), 0.0..=100.0).thumbs([Thumb::new("Low"), Thumb::new("High")]);
        reported.borrow_mut().extend(row.show_at(ui, FIELD).edit.events);
    });
    fixture.motion(MotionMode::Off).settle();
    for label in ["Low", "High"] {
        let thumb = fixture.by_label(label).expect("the thumb");
        for next in NOT_NUMBERS {
            fixture.access(AccessActionKind::SetValue(next), &thumb).settle();
            assert_eq!(*value.borrow(), initial, "{label}, {next}");
            assert!(events.borrow().is_empty(), "{label}, {next}: no edit");
        }
    }
}
