//! Gesture regressions for the colour balance wheel.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{CancelReason, EditEvent, PartKey};
use craft_color_ui::ui::BalanceWheel;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Key, Modifiers, vec2};

/// A drag stays in the unit disc, commits once, resets on double click, and restores on Escape.
#[trial]
fn a_wheel_drag_sets_the_offset_a_double_click_centres_and_escape_restores() {
    let value = Rc::new(Cell::new([0.0, 0.0]));
    let events = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(Id::NULL));
    let rerun = Rc::new(Cell::new(false));
    let (shown, recorded, owner, request) = (value.clone(), events.clone(), id.clone(), rerun.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = BalanceWheel::new("Balance", Bind::given(shown.get())).show(ui);
        owner.set(out.offset.response.id);
        for event in &out.offset.events {
            if let Some(next) = event.value() {
                shown.set(*next);
            }
            if let EditEvent::Cancel { before: Some(craft_behavior::Mixed::Same(before)), .. } = event {
                shown.set(*before);
            }
            recorded.borrow_mut().push(event.clone());
        }
        if request.get() && out.offset.events.iter().any(|event| matches!(event, EditEvent::Begin { .. })) {
            request.set(false);
            ui.ctx().request_discard("check input is applied once");
        }
    });
    fixture.room(vec2(320.0, 320.0));
    fixture.settle();
    let well = fixture.part(id.get(), PartKey::new("well")).expect("well");
    let center = well.center();
    let delta = vec2(400.0, -200.0);
    rerun.set(true);
    fixture.frame(vec![craft_ui::testing::pointer::moved(center)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(center)]);
    assert!(fixture.passes() > 1, "the press frame was rerun");
    for step in 1..=4 {
        fixture.frame(vec![craft_ui::testing::pointer::moved(center + delta * (step as f32 / 4.0))]);
    }
    fixture.release_at(center + delta);
    let [x, y] = value.get();
    assert!((x.hypot(y) - 1.0).abs() < 0.001 && x > 0.0 && y > 0.0 && (x / y - 2.0).abs() < 0.01);
    assert_eq!(events.borrow().iter().filter(|e| matches!(e, EditEvent::Begin { .. })).count(), 1);
    assert_eq!(events.borrow().iter().filter(|e| matches!(e, EditEvent::Commit { .. })).count(), 1);

    fixture.idle(30);
    let click = center + vec2(20.0, 0.0);
    fixture.click_at(click);
    fixture.click_at(click);
    assert_eq!(value.get(), [0.0, 0.0]);
    assert!(events.borrow().iter().any(|e| matches!(e, EditEvent::Set { after, .. } if *after == [0.0, 0.0])));

    fixture.idle(30);
    let before = value.get();
    fixture.drag_hold_at(center, vec2(40.0, -30.0));
    assert_ne!(value.get(), before);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release_at(center + vec2(40.0, -30.0));
    assert_eq!(value.get(), before);
    assert!(events.borrow().iter().any(|e| matches!(e, EditEvent::Cancel { reason: CancelReason::Escape, .. })));
}

/// The lightness slider beside the wheel is as wide as its thumb across the track, in a theme whose pointer target is
/// narrower than its knob: the knob is whole, not cut by the slider's column.
#[trial]
fn the_lightness_slider_holds_its_whole_thumb() {
    let ids = Rc::new(Cell::new(None));
    let seen = ids.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = BalanceWheel::new("Shadows", Bind::given([0.0, 0.0])).lightness(Bind::given(0.0), -1.0..=1.0).show(ui);
        seen.set(out.lightness.map(|lightness| (lightness.response.id, lightness.response.rect)));
    });
    fixture.theme_id(craft_theme::ThemeId::parse("craft.pro").expect("a theme id")).room(vec2(320.0, 320.0)).settle();
    let (slider, column) = ids.get().expect("the wheel shows its lightness slider");
    let thumb = fixture.part_rect(slider, craft_ui::value_drag::Slider::THUMB).expect("the slider's sensed thumb");
    assert!(column.expand(0.5).contains_rect(thumb), "the thumb {thumb:?} lies inside the slider's column {column:?}");
    // The sensed thumb spans the column across the track and the knob along it; craft.pro's knob is round, as wide as
    // it is long, so the column holds the whole knob only when it is at least as wide as the thumb is long.
    assert!(thumb.width() + 0.5 >= thumb.height(), "the column {column:?} is as wide as the round knob {thumb:?} is long");
}

/// A wheel whose edit target changes during a drag of the puck or of the lightness slider cancels the drag with
/// `HostChanged`, even when the new target holds the value the drag reached: the rest of the press edits neither target.
#[trial]
fn changing_a_wheels_edit_target_cancels_a_drag_with_equal_values() {
    type Target = ([f64; 2], f64);
    for on_slider in [false, true] {
        let current = Rc::new(Cell::new(0_usize));
        let values: Rc<[Cell<Target>; 2]> = Rc::new([Cell::new(([0.0, 0.0], 0.0)), Cell::new(([0.0, 0.0], 0.0))]);
        // Each pass's events, with the target shown in that pass.
        let events = Rc::new(RefCell::new(Vec::<(usize, &'static str, Option<CancelReason>)>::new()));
        let ids = Rc::new(Cell::new((Id::NULL, None)));
        let (target, shown, recorded, owner) = (current.clone(), values.clone(), events.clone(), ids.clone());
        let mut fixture = Fixture::new(move |ui| {
            let at = target.get();
            let (mut offset, mut lightness) = shown[at].get();
            let out =
                BalanceWheel::new("Balance", Bind::bound(&mut offset)).lightness(Bind::bound(&mut lightness), -1.0..=1.0).edit_target(at).show(ui);
            shown[at].set((offset, lightness));
            owner.set((out.offset.response.id, out.lightness.as_ref().map(|lightness| lightness.response.rect)));
            let kinds = out.offset.events.iter().map(kind).chain(out.lightness.iter().flat_map(|lightness| lightness.events.iter().map(kind)));
            recorded.borrow_mut().extend(kinds.map(|(name, reason)| (at, name, reason)));
        });
        fixture.room(vec2(320.0, 320.0));
        fixture.settle();
        let (wheel, slider) = ids.get();
        let from = if on_slider {
            slider.expect("the lightness slider").center()
        } else {
            fixture.part(wheel, PartKey::new("well")).expect("well").center()
        };
        let step = if on_slider { vec2(0.0, -30.0) } else { vec2(30.0, -20.0) };
        fixture.drag_hold_at(from, step);
        let dragged = values[0].get();
        assert_ne!(dragged, ([0.0, 0.0], 0.0), "the drag edits the first target (slider: {on_slider})");

        values[1].set(dragged);
        current.set(1);
        fixture.frame(vec![craft_ui::testing::pointer::moved(from + step * 2.0)]);
        fixture.release_at(from + step * 2.0);
        assert_eq!(values[1].get(), dragged, "the rest of the press leaves the second target (slider: {on_slider})");
        let events = events.borrow();
        let second: Vec<_> = events.iter().filter(|(at, ..)| *at == 1).collect();
        assert!(
            second.iter().any(|(_, name, reason)| *name == "cancel" && *reason == Some(CancelReason::HostChanged)),
            "the drag ends with HostChanged (slider: {on_slider}): {second:?}"
        );
        assert!(
            second.iter().all(|(_, name, _)| *name == "cancel"),
            "the second target gets no edit but the cancel (slider: {on_slider}): {second:?}"
        );
    }
}

fn kind<T>(event: &EditEvent<T>) -> (&'static str, Option<CancelReason>) {
    match event {
        EditEvent::Begin { .. } => ("begin", None),
        EditEvent::Update { .. } => ("update", None),
        EditEvent::Commit { .. } => ("commit", None),
        EditEvent::Cancel { reason, .. } => ("cancel", Some(*reason)),
        EditEvent::Set { .. } => ("set", None),
        _ => ("other", None),
    }
}
