//! `SliderField`'s typed range, reversed limits, drafts that are no number, a deleted number, and its place in a ribbon.

use craft_ui::buttons::{ControlPlace, RibbonLook};
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::form::{FieldDecimals, SliderField};
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::Cell;
use std::ops::RangeInclusive;
use std::rc::Rc;

/// A slider field over `range` holding its value, and whether a commit reported a range alert.
struct Rig {
    value: Rc<Cell<f64>>,
    alerted: Rc<Cell<bool>>,
    fixture: Fixture,
}

impl Rig {
    /// The field at `start` over the track `range`, its typed values held to `typed` and snapped to `step` where set.
    fn new(start: f64, range: RangeInclusive<f64>, typed: Option<RangeInclusive<f64>>, step: Option<f64>) -> Rig {
        let (value, alerted) = (Rc::new(Cell::new(start)), Rc::new(Cell::new(false)));
        let (held, alert) = (Rc::clone(&value), Rc::clone(&alerted));
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = SliderField::new("Strength", Bind::bound(&mut now), range.clone());
            let field = match &typed {
                Some(typed) => field.typed_range(typed.clone()),
                None => field,
            };
            let field = match step {
                Some(step) => field.step(step),
                None => field,
            };
            if field.show(ui).out_of_range.is_some() {
                alert.set(true);
            }
            held.set(now);
        });
        fixture.settle();
        Rig { value, alerted, fixture }
    }

    /// Types `text` over the field's value and commits it with Enter.
    fn type_in(&mut self, text: &str) {
        self.alerted.set(false);
        let field = self.fixture.by_label("Strength").expect("the number field");
        self.fixture.click(&field).settle();
        self.fixture.key(Key::A, Modifiers::COMMAND);
        self.fixture.type_text(text);
        self.fixture.key(Key::Enter, Modifiers::NONE).settle();
    }

    /// The value the slider's node reports.
    fn on_slider(&self) -> Option<f64> {
        let slider = self.fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        self.fixture.tree().numeric_of(slider.node).and_then(|numeric| numeric.value)
    }
}

/// A typed number that commits in the pass of a press on the slider stays the number field's event, and the slider's own
/// events count as the slider's.
#[trial]
fn a_slider_field_tells_the_sliders_events_from_a_typed_commit_in_the_same_pass() {
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::pointer::{moved, press};
    use craft_ui::value_drag::TrackPress;

    let value = Rc::new(Cell::new(1.0));
    let parts = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&value), Rc::clone(&parts));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let shown = SliderField::new("Strength", Bind::bound(&mut now), 0.0..=10.0).track_press(TrackPress::OnPress).show(ui);
        let typed = shown.edit.events.len() - shown.slid_events;
        let events = shown.edit.events.iter().enumerate();
        seen.borrow_mut().push(events.filter_map(|(at, event)| event.value().map(|v| (*v, at >= typed))).collect::<Vec<_>>());
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Strength").expect("the number field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3");
    parts.borrow_mut().clear();
    let track = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider").rect;
    let at = track.left_center() + Vec2::new(track.width() * 0.8, 0.0);
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE), moved(at), press(at)]).settle();
    fixture.release_at(at).settle();
    let parts = parts.borrow();
    let both = parts.iter().find(|pass| pass.len() > 1).unwrap_or_else(|| panic!("one pass holds both edits: {parts:?}"));
    assert_eq!(both.first(), Some(&(3.0, false)), "the typed 3 is the number field's: {both:?}");
    assert!(both[1..].iter().all(|(v, slid)| *slid && *v > 5.0), "the press on the track is the slider's: {both:?}");
}

/// A value typed past the track but inside the typed range is kept, with no alert, and the slider shows the track's
/// nearer end; one past the typed range is held to it and alerted; a drag on the slider stays on the track; with an
/// unbounded typed range the typed value still snaps to the step.
#[trial]
fn a_slider_field_keeps_typed_values_inside_its_typed_range() {
    let mut rig = Rig::new(0.5, 0.0..=1.0, Some(-10.0..=10.0), None);
    rig.type_in("5");
    assert_eq!(rig.value.get(), 5.0, "a value inside the typed range was not kept");
    assert!(!rig.alerted.get(), "a value inside the typed range raised a range alert");
    let shown = rig.on_slider().expect("the slider's value");
    assert!((0.0..=1.0).contains(&shown) && shown > 0.5, "the slider does not sit at the track's nearer end: {shown}");

    rig.type_in("25");
    let held = rig.value.get();
    assert!(held <= 10.0 && held > 1.0, "a value past the typed range was not held to it: {held}");
    assert!(rig.alerted.get(), "a value past the typed range raised no range alert");

    let slider = rig.fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
    rig.fixture.drag_at(slider.center(), Vec2::new(-slider.rect.width() / 4.0, 0.0)).settle();
    let dragged = rig.value.get();
    assert!((0.0..=1.0).contains(&dragged), "a drag on the slider left the track: {dragged}");

    let mut open = Rig::new(0.5, 0.0..=1.0, Some(f64::NEG_INFINITY..=f64::INFINITY), Some(0.5));
    open.type_in("1.38");
    assert_eq!(open.value.get(), 1.5, "a value typed into an unbounded range did not snap to the step");
    assert!(!open.alerted.get(), "an unbounded range raised a range alert");
}

/// A key or a wheel notch on the track takes a value between two stops to the next stop in its direction, with Alt too
/// and from an end of the range that is off the stops. An f32 rounding of a stop counts as the stop.
#[trial]
fn a_slider_steps_from_between_two_stops_to_the_next_one() {
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let shown = |start: f64, high: f64| {
        let value = Rc::new(Cell::new(start));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            SliderField::new("Angle", Bind::bound(&mut now), -180.0..=high).step(0.1).typed_decimals(6).show(ui);
            held.set(now);
        });
        fixture.settle();
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        fixture.access(AccessActionKind::Focus, &slider).settle();
        (fixture, value, slider)
    };
    for (start, high, key, mods, expected) in [
        (35.264, 180.0, Key::ArrowRight, Modifiers::NONE, 35.3),
        (35.264, 180.0, Key::ArrowLeft, Modifiers::NONE, 35.2),
        (35.21, 180.0, Key::ArrowRight, Modifiers::ALT, 35.3),
        (35.29, 180.0, Key::ArrowLeft, Modifiers::ALT, 35.2),
        (35.264, 180.0, Key::ArrowRight, Modifiers::SHIFT, 36.2),
        (35.299999, 180.0, Key::ArrowRight, Modifiers::NONE, 35.3),
        (f64::from(35.3_f32), 180.0, Key::ArrowRight, Modifiers::NONE, 35.4),
        // The rounding is a little less than 35.3: a fine move down does not go up to it.
        (f64::from(35.3_f32), 180.0, Key::ArrowLeft, Modifiers::ALT, f64::from(35.3_f32)),
        (35.3, 180.0, Key::ArrowRight, Modifiers::NONE, 35.4),
        (1.04, 1.04, Key::ArrowLeft, Modifiers::NONE, 1.0),
        (1.02, 1.04, Key::ArrowRight, Modifiers::NONE, 1.04),
        (35.264, 180.0, Key::Home, Modifiers::NONE, -180.0),
    ] {
        let (mut fixture, value, _) = shown(start, high);
        fixture.key(key, mods).settle();
        assert!((value.get() - expected).abs() < 1e-9, "{key:?} with {mods:?} from {start}: {}, expected {expected}", value.get());
    }
    for (lines, expected) in [(1.0, 35.3), (-1.0, 35.2)] {
        let (mut fixture, value, slider) = shown(35.264, 180.0);
        fixture.frame(vec![moved(slider.rect.center())]);
        fixture.frame(vec![wheel_lines(lines)]).settle();
        assert!((value.get() - expected).abs() < 1e-9, "a wheel notch of {lines} from 35.264: {}, expected {expected}", value.get());
    }
}

/// A move goes past a stop that the host's decimals round back to where it began, but not past one the host keeps and
/// only the field's text rounds. A step widened from an f32 has its stops at the decimals it stands for.
#[trial]
fn a_slider_step_reaches_a_value_the_host_keeps() {
    use craft_ui::testing::focus::AccessActionKind;
    // The start of the range, the step, the host's decimals, the key and the value it gives from 0.3.
    for (low, step, kept, key, expected) in [
        (0.05, 0.2, 1, Key::ArrowLeft, 0.1),
        (0.05, 0.2, 2, Key::ArrowLeft, 0.25),
        (0.005, 0.01, 1, Key::ArrowRight, 0.4),
        (0.005, 0.01, 1, Key::ArrowLeft, 0.2),
        (0.0, 0.03, 1, Key::ArrowRight, 0.4),
        (0.0, f64::from(0.1_f32), 1, Key::ArrowRight, 0.4),
    ] {
        let value = Rc::new(Cell::new(0.3));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            SliderField::new("Offset", Bind::bound(&mut now), low..=low + 1.0)
                .step(step)
                .typed_decimals(kept)
                .field_decimals(FieldDecimals::AtMost(1))
                .stored_offsets(Some(kept))
                .show(ui);
            let scale = if kept == 1 { 10.0 } else { 100.0 };
            held.set((now * scale).round() / scale);
        });
        fixture.settle();
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
        fixture.access(AccessActionKind::Focus, &slider).settle();
        fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(value.get(), expected, "{key:?} from 0.3 by {step} in a host that keeps {kept} decimals");
    }
}

#[trial]
fn slider_field_access_values_follow_effective_typing_precision() {
    use craft_ui::testing::focus::AccessActionKind;
    for (places, exact, expected) in [(None, false, 1.0), (Some(2), false, 0.75), (None, true, 0.75)] {
        let value = Rc::new(Cell::new(0.0));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = SliderField::new("Strength", Bind::bound(&mut now), 0.0..=1.0).typed_decimals(0).round_trip_f32(exact);
            let field = match places {
                Some(places) => field.typing_decimals(places),
                None => field,
            };
            field.show(ui);
            held.set(now);
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field");
        fixture.access(AccessActionKind::SetValue(0.75), &field).settle();
        assert_eq!(value.get(), expected, "typing precision {places:?}, exact {exact}");
    }
}

/// The slider field passes on its number field's report of typed text that is no number, before any Enter, and
/// clears it when a number is typed again.
#[trial]
fn a_slider_field_reports_typed_text_that_is_no_number_before_enter() {
    let value = Rc::new(Cell::new(0.5));
    let invalid = Rc::new(Cell::new(false));
    let (held, seen) = (Rc::clone(&value), Rc::clone(&invalid));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        seen.set(SliderField::new("Strength", Bind::bound(&mut now), 0.0..=1.0).show(ui).invalid);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Strength").expect("the number field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("abc");
    assert!(invalid.get(), "text that is no number was not reported before Enter");
    assert_eq!(value.get(), 0.5, "text that is no number changed the value");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("0.25");
    assert!(!invalid.get(), "a number typed again still reports invalid text");
    assert_eq!(value.get(), 0.25, "the corrected draft applies as typed");
}

/// While the number is deleted, the value is the one from before the typing, and the output says that the field is
/// empty, also in the pass whose edit puts that value back. A step of the slider in that time is the slider's edit.
#[trial]
fn a_slider_field_reports_a_deleted_number() {
    use craft_ui::testing::focus::{AccessActionKind, access_request_on};

    let value = Rc::new(Cell::new(0.5));
    let (is_empty, edit_is_empty) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (held, seen, of_edit) = (Rc::clone(&value), Rc::clone(&is_empty), Rc::clone(&edit_is_empty));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = SliderField::new("Strength", Bind::bound(&mut now), 0.0..=1.0).show(ui);
        seen.set(out.empty_draft);
        if !out.edit.events.is_empty() {
            of_edit.set(out.empty_draft);
        }
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Strength").expect("the number field");
    fixture.click(&field).settle();
    let type_and_delete = |fixture: &mut Fixture| {
        fixture.key(Key::A, Modifiers::COMMAND).type_text("0.25");
        assert_eq!((value.get(), is_empty.get()), (0.25, false), "a number applies as typed");
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
        assert_eq!((value.get(), is_empty.get(), edit_is_empty.get()), (0.5, true, true), "the number is deleted");
    };
    type_and_delete(&mut fixture);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((value.get(), is_empty.get()), (0.5, false), "Enter in the empty field keeps the value");

    type_and_delete(&mut fixture);
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider");
    // The set and the step move the focus to the slider. The focus returns in the same frame, so the number field stays
    // in its edit.
    let set = access_request_on(AccessActionKind::SetValue(0.5), &slider);
    fixture.frame(vec![set, access_request_on(AccessActionKind::Focus, &field)]).settle();
    assert_eq!((value.get(), is_empty.get()), (0.5, false), "the slider is set to the value from before the typing");

    type_and_delete(&mut fixture);
    let step = access_request_on(AccessActionKind::Increment, &slider);
    fixture.frame(vec![step, access_request_on(AccessActionKind::Focus, &field)]).settle();
    assert!(value.get() > 0.5, "the slider steps from the value before the typing: {}", value.get());
    assert!(!edit_is_empty.get(), "the step is the slider's edit");
}

/// Enter on typed text that is no number puts back the value from before the typing, and the output says so until the
/// text changes. Text that reads as a number again applies, and Escape drops refused text.
#[trial]
fn a_slider_field_puts_the_value_back_when_enter_refuses_the_text() {
    let (value, is_empty) = (Rc::new(Cell::new(0.5)), Rc::new(Cell::new(false)));
    let (held, seen) = (Rc::clone(&value), Rc::clone(&is_empty));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        seen.set(SliderField::new("Strength", Bind::bound(&mut now), 0.0..=1.0).show(ui).empty_draft);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Strength").expect("the number field");
    fixture.click(&field).settle();
    let type_and_refuse = |fixture: &mut Fixture| {
        fixture.key(Key::A, Modifiers::COMMAND).type_text("0.25").settle();
        fixture.type_text("x").settle();
        assert_eq!((value.get(), is_empty.get()), (0.25, false), "the last number that was read stays until Enter");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((value.get(), is_empty.get()), (0.5, true), "Enter refuses the text");
    };
    type_and_refuse(&mut fixture);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!((value.get(), is_empty.get()), (0.5, false), "Escape drops the text and keeps the value");

    let field = fixture.by_label("Strength").expect("the number field");
    fixture.click(&field).settle();
    type_and_refuse(&mut fixture);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("0.75").settle();
    assert_eq!((value.get(), is_empty.get()), (0.75, false), "the corrected text applies");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((value.get(), is_empty.get()), (0.75, false), "Enter commits it");
}

/// Limits imported high end first: the field neither panics nor refuses a value typed between them.
#[trial]
fn a_slider_field_with_reversed_limits_takes_typed_values_between_them() {
    // Reversed on purpose: imported limits can arrive high end first.
    let mut rig = Rig::new(0.5, std::ops::RangeInclusive::new(1.0, 0.0), None, None);
    rig.type_in("0.25");
    assert_eq!(rig.value.get(), 0.25, "a value between reversed limits was not taken");
    assert!(!rig.alerted.get(), "a value between reversed limits raised a range alert");
}

/// In a ribbon whose fields are higher than a control, a stacked field's number field is as high as they are, and the slider
/// stands under it.
#[trial]
fn a_stacked_number_field_is_as_high_as_a_ribbons_fields() {
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |scope| {
                scope.values.set(ControlPlace::Ribbon).set(RibbonLook::new(32, 16).row(40));
            },
            |ui| SliderField::new("Strength", Bind::given(0.5), 0.0..=1.0).show(ui),
        );
    });
    fixture.settle();
    let field = fixture.by_label("Strength").expect("the number field").rect;
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the slider").rect;
    assert!(field.height() > 39.5, "the number field {field:?} has the ribbon's row height");
    assert!(field.bottom() <= slider.top() + 0.5, "the slider {slider:?} is under the field {field:?}");
}
