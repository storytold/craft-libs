//! A length field keeps the document's unit and shows the user's.

use craft_behavior::NumberCodec;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::runtime::env::{Env, LengthUnits, UnitKind};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::click;
use craft_ui::testing::{Frames, trial};
use craft_ui::text::NumberField;
use egui::{Event, Key, Modifiers, Pos2, Ui};
use std::cell::{Cell, RefCell};

/// A length the field starts from, in the document's points.
const START: f64 = 72.0;
/// How far two lengths may differ and still count as the same.
const SAME: f64 = 1e-6;

/// A field over points that shows inches, driven by `drive` after it holds focus.
fn in_inches(start: f64, drive: impl FnOnce(&mut Frames, &mut dyn FnMut(&mut Ui))) -> f64 {
    in_lengths(LengthUnits::new(UnitKind::Points, UnitKind::Inches, START), start, drive)
}

/// A field over `lengths`, driven by `drive` after it holds focus.
fn in_lengths(lengths: LengthUnits, start: f64, drive: impl FnOnce(&mut Frames, &mut dyn FnMut(&mut Ui))) -> f64 {
    let mut frames = Frames::new();
    let value = RefCell::new(Some(start));
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        at.set(NumberField::length("Width", Bind::bound(&mut *guard), lengths).id_salt("width").show(ui).response.rect.center());
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    drive(&mut frames, &mut show);
    frames.idle(3, &mut show);
    value.into_inner().unwrap_or_default()
}

fn type_and_commit(text: &'static str) -> impl FnOnce(&mut Frames, &mut dyn FnMut(&mut Ui)) {
    move |frames, show| {
        frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut *show);
        frames.frame(vec![Event::Text(text.into())], &mut *show);
        frames.idle(1, &mut *show);
        frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut *show);
    }
}

/// Typed units convert to the document's unit, a bare number is in the shown unit, and an arrow steps by the shown
/// unit's step.
#[trial]
fn a_length_field_types_and_steps_in_the_shown_unit() {
    let one = in_inches(START, type_and_commit("1 in"));
    let metric = in_inches(START, type_and_commit("25.4 mm"));
    assert!((metric - one).abs() < SAME, "25.4 mm is one inch: {metric} against {one}");

    let bare = in_inches(START, type_and_commit("2"));
    let spelled = in_inches(START, type_and_commit("2 in"));
    assert!((bare - spelled).abs() < SAME, "a bare number is in the shown unit: {bare} against {spelled}");

    let stepped = in_inches(one, |frames, show| {
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], show);
    });
    let tenth_up = in_inches(START, type_and_commit("1.1"));
    assert!((stepped - tenth_up).abs() < SAME, "an arrow moves a tenth of an inch: {stepped} against {tenth_up}");
}

#[trial]
fn a_length_field_falls_back_to_the_stored_unit_when_resolution_is_missing() {
    let lengths = LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 0.0).bare_in(UnitKind::Millimetres);
    let bare = in_lengths(lengths, START, type_and_commit("2"));
    let spelled = in_lengths(lengths, START, type_and_commit("2 in"));
    assert_eq!(bare, 2.0, "bare text uses the stored unit when resolution is missing");
    assert_eq!(spelled, bare, "the stored unit can be typed explicitly");
    let stepped = in_lengths(lengths, bare, |frames, show| {
        frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], show);
    });
    assert!((stepped - bare - UnitKind::Inches.step()).abs() < SAME, "the default step uses the stored unit: {stepped}");
}

#[trial]
fn a_length_popup_slider_uses_its_effective_step_when_snapping() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use egui::vec2;
    use std::rc::Rc;

    let inches = LengthUnits::new(UnitKind::Points, UnitKind::Inches, START);
    let fallback = LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 0.0);
    for (lengths, high, explicit, step, snap) in [
        (inches, 720.0, None, UnitKind::Inches.step() * START, true),
        (inches, 720.0, None, UnitKind::Inches.step() * START, false),
        (inches, 720.0, Some(0.5), 0.5 * START, true),
        (fallback, 10.0, None, UnitKind::Inches.step(), true),
    ] {
        let value = Rc::new(Cell::new(Some(high / 2.0)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field =
                NumberField::length("Width", Bind::bound(&mut now), lengths).range(0.0..=high).popup_slider(0.0..=high).snap_popup_slider(snap);
            let field = if let Some(step) = explicit { field.step(step) } else { field };
            field.show(ui);
            held.set(now);
        });
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the popup button");
        fixture.click(&chevron).settle();
        let track = fixture.by_role(Role::SLIDER).first().expect("the popup slider").rect;
        let on_step = |value: f64| (value / step - (value / step).round()).abs() < SAME;
        let mut landings = Vec::new();
        for share in [0.213, 0.373, 0.617] {
            let at = egui::pos2(track.left() + track.width() * share, track.center().y);
            fixture.click_at(at).settle();
            landings.push(value.get().expect("a click sets the length"));
            fixture.drag_at(at, vec2(track.width() * 0.073, 0.0)).settle();
            landings.push(value.get().expect("a drag sets the length"));
        }
        assert!(landings.windows(2).all(|pair| pair[1] > pair[0]), "clicks and drags move along the track: {landings:?}");
        if snap {
            assert!(landings.iter().copied().all(on_step), "the popup lands on its {step} step grid: {landings:?}");
        } else {
            assert!(landings.iter().copied().any(|value| !on_step(value)), "the popup can land between steps: {landings:?}");
        }
    }
}

#[trial]
fn a_length_field_writes_the_exact_bound_from_text_and_its_popup() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::text::PopupSliderEscape;
    use egui::vec2;
    use std::rc::Rc;

    let lengths = LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 30.0);
    let end = 1.077;
    for escape in [PopupSliderEscape::KeepLast, PopupSliderEscape::Restore] {
        let value = Rc::new(Cell::new(Some(0.5)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            NumberField::length("Width", Bind::bound(&mut now), lengths)
                .range(0.0..=end)
                .popup_slider(0.0..=end)
                .popup_slider_escape(escape)
                .snap_popup_slider(false)
                .show(ui);
            held.set(now);
        });
        fixture.settle();
        let field = *fixture.by_role(Role::SPIN_BUTTON).first().expect("the field");
        for (typed, expected) in [("40", end), ("15", 0.5)] {
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(value.get(), Some(expected), "typing {typed} writes the exact stored value");
        }
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the popup button");
        fixture.click(&chevron).settle();
        let track = fixture.by_role(Role::SLIDER).first().expect("the popup slider").rect;
        fixture.drag_at(track.center(), vec2(track.width(), 0.0)).settle();
        assert_eq!(value.get(), Some(end), "the popup track writes the exact stored bound");
    }
}

/// Left and Right, with or without Shift, move the caret in a length field and leave the length alone.
#[trial]
fn horizontal_arrows_leave_a_length() {
    let points = LengthUnits::new(UnitKind::Points, UnitKind::Points, START);
    let kept = in_lengths(points, 2360.0, |frames, show| {
        // Presses that stepped the value would leave it eleven steps down and one up.
        for (key, modifiers) in [(Key::ArrowLeft, Modifiers::NONE), (Key::ArrowLeft, Modifiers::SHIFT), (Key::ArrowRight, Modifiers::NONE)] {
            frames.frame(vec![key_press(key, modifiers)], &mut *show);
        }
    });
    assert_eq!(kept, 2360.0, "the arrows moved the caret only");
}

/// A Feet & Inches length is written, typed and stepped as feet, as a Feet length is, and only its name tells the two
/// apart.
#[trial]
fn a_feet_and_inches_length_counts_feet() {
    let feet = LengthUnits::new(UnitKind::Points, UnitKind::Feet, START);
    let feet_inches = LengthUnits::new(UnitKind::Points, UnitKind::FeetInches, START);
    for text in ["1.5", "18 in", "1.5 ft"] {
        let plain = in_lengths(feet, START, type_and_commit(text));
        let both = in_lengths(feet_inches, START, type_and_commit(text));
        assert!((both - plain).abs() < SAME && both != START, "{text} reads as feet: {both} against {plain}");
    }
    let stepped = |lengths: LengthUnits| {
        in_lengths(lengths, START, |frames, show| {
            frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], show);
        })
    };
    assert!((stepped(feet_inches) - stepped(feet)).abs() < SAME, "an arrow steps both by the same tenth of a foot");

    let mut frames = Frames::new();
    frames.frame(vec![], |ui| {
        let units = Env::of(ui).units();
        assert_eq!(units.show(UnitKind::FeetInches, 1.5), units.show(UnitKind::Feet, 1.5), "both write feet");
        assert_ne!(units.name(UnitKind::FeetInches), units.name(UnitKind::Feet), "a list of units tells them apart");
        for kind in [UnitKind::Feet, UnitKind::FeetInches] {
            let reader = units.length_reader(LengthUnits::new(UnitKind::Points, kind, START));
            let named = reader.read_tagged("1.5 ft", None).ok().and_then(|(_, tag)| tag).and_then(UnitKind::from_tag);
            assert_eq!(named, Some(kind), "a typed ft names the field's own unit");
        }
    });
}

/// With bare numbers in points, a bare number in a picas field reads as points; a spelled unit still reads as written.
#[trial]
fn a_bare_number_reads_in_the_lengths_bare_unit() {
    let picas = LengthUnits::new(UnitKind::Points, UnitKind::Picas, START);
    let in_points = picas.bare_in(UnitKind::Points);
    let bare = in_lengths(in_points, START, type_and_commit("12"));
    let spelled = in_lengths(in_points, START, type_and_commit("12 pt"));
    assert!((bare - spelled).abs() < SAME, "a bare 12 is 12 points: {bare} against {spelled}");
    let in_picas = in_lengths(picas, START, type_and_commit("12"));
    assert!(in_picas > bare, "without it a bare 12 is 12 picas: {in_picas} against {bare}");
    let picas_spelled = in_lengths(in_points, START, type_and_commit("1 pica"));
    let picas_plain = in_lengths(picas, START, type_and_commit("1"));
    assert!((picas_spelled - picas_plain).abs() < SAME, "a spelled pica is still a pica");
}

/// Any length field reads picas and points written together (`2p6`) as their sum, and a percentage after `*` as a
/// share of the quantity before it.
#[trial]
fn picas_with_points_and_a_percentage_factor_read_as_print_apps_write_them() {
    let mm = LengthUnits::new(UnitKind::Points, UnitKind::Millimetres, START);
    let together = in_lengths(mm, START, type_and_commit("2p6"));
    let summed = in_lengths(mm, START, type_and_commit("2 pica + 6 pt"));
    assert!((together - summed).abs() < SAME && together != START, "2p6 is two picas and six points: {together} against {summed}");
    let share = in_lengths(mm, START, type_and_commit("3cm*50%"));
    let half = in_lengths(mm, START, type_and_commit("1.5cm"));
    assert!((share - half).abs() < SAME && share != START, "3cm*50% is half of 3 cm: {share} against {half}");
}

/// With `NumberCodec::share_of_start`, a lone percentage typed key by key is that share of the length the edit began
/// on, applied on Enter: the numbers typed before the `%` apply as typed, and the share does not read them.
#[trial]
fn a_lone_percentage_is_that_share_of_the_length_the_edit_began_on() {
    let mm = LengthUnits::new(UnitKind::Points, UnitKind::Millimetres, START);
    let mut frames = Frames::new();
    let value = RefCell::new(Some(START));
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let codec = NumberCodec::new(Env::of(ui).units().length_reader(mm), 2).share_of_start();
        let mut guard = value.borrow_mut();
        let field = NumberField::length("Width", Bind::bound(&mut *guard), mm).codec(codec).id_salt("width");
        at.set(field.show(ui).response.rect.center());
    };
    let half = |v: Option<f64>| v.is_some_and(|v| (v - START / 2.0).abs() < SAME);
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    for typed in ["5", "0", "%"] {
        frames.frame(vec![Event::Text(typed.into())], &mut show);
        frames.idle(1, &mut show);
    }
    let typed = *value.borrow();
    assert!(typed != Some(START) && !half(typed), "the numbers apply as typed, the share waits for Enter: {typed:?}");
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    let committed = value.into_inner();
    assert!(half(committed), "50% is half the length the edit began on: {committed:?}");
}

/// A unit written in the text remains explicit when bare numbers use another unit, in every look.
#[trial]
fn length_suffixes_survive_a_different_bare_unit_in_every_look() {
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberLook;
    use std::rc::Rc;

    for look in [NumberLook::Centred, NumberLook::Inline, NumberLook::Plain] {
        for (bare, text, expected) in [
            (Some(UnitKind::Points), "1 pica", 12.0),
            (Some(UnitKind::Points), "1pica", 12.0),
            (Some(UnitKind::Points), "1", 1.0),
            (None, "1", 12.0),
            (Some(UnitKind::Points), "1 in", 72.0),
            (Some(UnitKind::Points), "1 pt + 1 pica", 13.0),
            (Some(UnitKind::Points), "1 bogus pica", START),
            (Some(UnitKind::Points), "1 pica pica", START),
            (Some(UnitKind::Pixels), "12", 6.0),
        ] {
            let value = Rc::new(Cell::new(Some(START)));
            let v = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = v.get();
                let picas = LengthUnits::new(UnitKind::Points, UnitKind::Picas, 144.0);
                let lengths = bare.map_or(picas, |unit| picas.bare_in(unit));
                NumberField::length("Width", Bind::bound(&mut now), lengths).show(ui);
                v.set(now);
            });
            fixture.root_value(look);
            fixture.settle();
            fixture.key(Key::Tab, Modifiers::NONE).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
            assert!((value.get().unwrap_or_default() - expected).abs() < SAME, "{look:?}, {bare:?}, {text}: {:?}", value.get());
        }
    }
}

/// Where the unit stands outside the text, typing the shown number again keeps the length, also when bare numbers use
/// another unit. With the unit in the text, the number without it is in the bare unit.
#[trial]
fn the_shown_number_typed_again_keeps_the_length() {
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberLook;
    use std::rc::Rc;

    // 72 points show as 6 picas.
    for (look, bare) in [(NumberLook::Centred, START), (NumberLook::Plain, 6.0), (NumberLook::Inline, 6.0)] {
        for (text, expected) in [("6", bare), ("6 ", bare), ("6.0", bare), ("6 pt", 6.0), ("6 pica", START), ("7", 7.0), ("3+3", 6.0), ("2×3", 6.0)]
        {
            let value = Rc::new(Cell::new(Some(START)));
            let v = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = v.get();
                let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Picas, 144.0).bare_in(UnitKind::Points);
                NumberField::length("Width", Bind::bound(&mut now), lengths).show(ui);
                v.set(now);
            });
            fixture.root_value(look);
            fixture.settle();
            fixture.key(Key::Tab, Modifiers::NONE).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
            assert!((value.get().unwrap_or_default() - expected).abs() < SAME, "{look:?}, {text:?}: {:?}", value.get());
        }
    }
}

/// Deleting the number from a length field's typed text puts back the length from before the typing, in every look,
/// though the unit left in the text is one the field reads.
#[trial]
fn deleting_the_number_beside_a_read_unit_puts_the_length_back() {
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberLook;
    use std::rc::Rc;

    for look in [NumberLook::Centred, NumberLook::Inline, NumberLook::Plain] {
        let value = Rc::new(Cell::new(Some(START)));
        let v = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = v.get();
            let picas = LengthUnits::new(UnitKind::Points, UnitKind::Picas, 144.0);
            NumberField::length("Width", Bind::bound(&mut now), picas).show(ui);
            v.set(now);
        });
        fixture.root_value(look);
        fixture.settle();
        let field = fixture.by_label("Width").expect("the field");
        fixture.click(&field).settle();
        // Over the number "6" (72 pt in picas); any unit after it stays.
        fixture.key(Key::Home, Modifiers::NONE).settle();
        fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
        fixture.type_text("7").settle();
        assert!((value.get().unwrap_or_default() - 84.0).abs() < SAME, "{look:?}: 7 picas applies as typed: {:?}", value.get());
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(START), "{look:?}: the unit alone puts the length back");
    }
}
