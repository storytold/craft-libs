//! `LinkedFields`: the ratio and equal rules, a typed edit keeping the gesture's starting ratio, the values while the
//! text of a field is deleted, a change of edit target dropping the typed value, and captions beside the fields joining
//! the label column of the group around.

use craft_behavior::{EditEvent, Mixed};
use craft_ui::buttons::ToggleButtonStyle;
use craft_ui::contract::{
    Bind, CaptionColumn, Change, InspectorLabelColumn, LabelScheme, LeastWidth, Props as _, Role, Show as _, ShowContainer as _, Sizing, Validity,
};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Message, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use craft_ui::text::{LinkMode, LinkedFields, LinkedFieldsStyle, LinkedLayout};
use egui::{Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Parts = [Mixed<Option<f64>>; 2];
type Values = Rc<Cell<Parts>>;

/// Both fields shared.
fn same(width: f64, height: f64) -> Parts {
    Mixed::each([Some(width), Some(height)])
}

/// Linked width and height with the link on, the values kept in `values` between frames.
fn rig(values: &Values) -> Fixture {
    let shown = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        LinkedFields::new("Size", Bind::bound(&mut current), Bind::given(true)).captions(["W", "H"]).show(ui);
        shown.set(current);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture
}

/// Digits typed one by one into the width scale the height from the values the typing began with, not from the
/// previous digit.
#[trial]
fn typing_into_a_linked_field_keeps_the_starting_ratio() {
    let values: Values = Rc::new(Cell::new(same(500.0, 400.0)));
    let mut fixture = rig(&values);
    fixture.type_text("100");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(values.get(), same(100.0, 80.0));
}

/// Guards the slider layout losing its tracks or holding typing to them: each field shows a track, a width typed
/// past the track's end is kept, and the ratio link scales the height from it.
#[trial]
fn a_slider_pair_keeps_a_track_per_field_and_types_past_it() {
    let values: Values = Rc::new(Cell::new(same(1.0, 2.0)));
    let shown = values.clone();
    let track_end = 5.0;
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        LinkedFields::new("Scaling", Bind::bound(&mut current), Bind::given(true))
            .layout(LinkedLayout::Sliders)
            .track(0.01..=track_end)
            .range(0.01..=100.0)
            .decimals(2)
            .show(ui);
        shown.set(current);
    });
    fixture.settle();
    assert_eq!(fixture.by_role(Role::SLIDER).len(), 2, "each field has its track");
    let width = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the width's number field");
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("8").key(Key::Enter, Modifiers::NONE).settle();
    let typed = numbers(values.get());
    assert!(typed[0] > track_end, "a typed width reaches past the track");
    assert_eq!(typed[1], typed[0] * 2.0, "the linked height keeps the ratio");
}

/// Guards the slider layout's production look: an equal link that is on shows the pair as one track, and the link
/// stands at the end of the last line, under the first once unlinked; a pair shown without its link has no toggle,
/// and its tracks end where the linked pair's do.
#[trial]
fn an_equal_linked_slider_pair_shows_one_track_and_its_link_ends_the_last_line() {
    use craft_ui::contract::{Props as _, Sizing};
    let linked = Rc::new(Cell::new(true));
    let shown = linked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (mut on, mut tiling, mut offset) = (shown.get(), same(1.0, 1.0), same(0.0, 0.0));
        LinkedFields::new("Tiling", Bind::bound(&mut tiling), Bind::bound(&mut on))
            .mode(LinkMode::Equal)
            .layout(LinkedLayout::Sliders)
            .track(-5.0..=5.0)
            .range(-100.0..=100.0)
            .sizing(Sizing::FillWidth)
            .show(ui);
        LinkedFields::new("Offset", Bind::bound(&mut offset), Bind::given(false))
            .mode(LinkMode::Equal)
            .layout(LinkedLayout::Sliders)
            .track(-5.0..=5.0)
            .range(-100.0..=100.0)
            .sizing(Sizing::FillWidth)
            .linkable(false)
            .show(ui);
        shown.set(on);
    });
    fixture.room(egui::vec2(400.0, 300.0)).settle();
    let tracks = |fixture: &Fixture, group: &str| -> Vec<egui::Rect> {
        let of_group = |track: &craft_ui::testing::Target| fixture.tree().name_of(track.node).is_some_and(|name| name.starts_with(group));
        fixture.by_role(Role::SLIDER).into_iter().filter(of_group).map(|track| track.rect).collect()
    };
    let links = |fixture: &Fixture| -> Vec<egui::Rect> {
        let named = |button: &craft_ui::testing::Target| fixture.tree().name_of(button.node) == Some("Make all settings the same");
        fixture.by_role(Role::BUTTON).into_iter().filter(named).map(|button| button.rect).collect()
    };
    assert_eq!(tracks(&fixture, "Tiling").len(), 1, "the linked pair shows one track");
    assert_eq!(tracks(&fixture, "Offset").len(), 2, "the pair without a link shows a track per field");
    let link = *links(&fixture).first().expect("only the linkable pair shows its link");
    assert_eq!(links(&fixture).len(), 1, "the pair without a link shows no toggle");
    let joined = tracks(&fixture, "Tiling")[0];
    assert!(link.left() > joined.right(), "the link stands past the end of the track");
    let offset = tracks(&fixture, "Offset");
    assert!(offset.iter().all(|track| (track.right() - joined.right()).abs() < 0.5), "the tracks end together: {offset:?} {joined:?}");

    let toggle = fixture.by_role(Role::BUTTON).into_iter().find(|button| button.rect == link).expect("the link");
    fixture.click(&toggle).settle();
    assert!(!linked.get(), "the click unlinks the pair");
    let split = tracks(&fixture, "Tiling");
    assert_eq!(split.len(), 2, "unlinked, the pair shows a track per field");
    let link = *links(&fixture).first().expect("the link");
    assert!(link.center().y > split[0].bottom(), "the link stands on the last line, under the first: {link:?} {split:?}");
    assert!(link.left() > split[1].right(), "the link stands past the end of the last track");
}

/// Values and a link the host sets between frames apply as set: a link the host turned on and off again before the
/// pass that sees it turn on sets no field to the first one's value.
#[trial]
fn an_equal_link_turned_off_again_leaves_the_values_alone() {
    let values: Values = Rc::new(Cell::new(same(20.0, 20.0)));
    let link = Rc::new(Cell::new(false));
    let (shown, linked) = (values.clone(), link.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        LinkedFields::new("Scale", Bind::bound(&mut current), Bind::given(linked.get())).mode(LinkMode::Equal).show(ui);
        shown.set(current);
    });
    fixture.settle();
    link.set(true);
    fixture.idle(1);
    values.set(same(20.0, 60.0));
    link.set(false);
    fixture.idle(2);
    assert_eq!(values.get(), same(20.0, 60.0));
}

/// Percentage typing keeps the ratio after an unlocked edit, uses opening dimensions as its percentage base,
/// and commits or cancels the whole pair once even when a frame reruns its pass.
#[trial]
fn scales_share_the_current_ratio_gesture_and_restore_both_dimensions_on_cancel() {
    let opening = [100.0, 200.0];
    let values: Values = Rc::new(Cell::new(same(opening[0], opening[1])));
    let link = Rc::new(Cell::new(false));
    let events = Rc::new(RefCell::new(Vec::<EditEvent<Parts>>::new()));
    let (shown, linked, seen) = (values.clone(), link.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let mut lock = linked.get();
        let out = LinkedFields::new("Size", Bind::bound(&mut current), Bind::bound(&mut lock))
            .captions(["Height", "Width"])
            .layout(LinkedLayout::Column)
            .range(0.01..=1000.0)
            .scales(opening, ["Scale Height".into(), "Scale Width".into()])
            .show(ui);
        shown.set(current);
        linked.set(lock);
        if !out.events.is_empty() {
            craft_ui::runtime::frame::discard_pass(ui.ctx(), "show both dimension and percentage views after an edit");
        }
        seen.borrow_mut().extend(out.events.iter().cloned());
    });
    fixture.settle();
    let width = fixture.by_label("Width").expect("dimension field");
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("300").key(Key::Enter, Modifiers::NONE).settle();
    let unlocked = numbers(values.get());
    assert!(unlocked[1] > opening[1]);
    assert_eq!(unlocked[0], opening[0], "unlocked width leaves height alone");

    let toggle = fixture.by_label("Maintain aspect ratio").expect("the shared link");
    fixture.click(&toggle).settle();
    assert!(link.get());
    assert_eq!(numbers(values.get()), unlocked, "locking adopts the current ratio without resizing");
    events.borrow_mut().clear();

    let scale = fixture.by_label("Scale Width").expect("percentage field");
    fixture.click(&scale).key(Key::A, Modifiers::COMMAND);
    for digit in ["3", "0", "0"] {
        fixture.type_text(digit);
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let committed = numbers(values.get());
    let expected_width = opening[1] * 3.0;
    assert_eq!(committed[1], expected_width);
    assert_eq!(committed[0], unlocked[0] * expected_width / unlocked[1]);
    assert_ne!(committed[0] / opening[0], committed[1] / opening[1], "percentages keep their opening bases after the ratio changes");
    {
        let events = events.borrow();
        let began = events.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count();
        let commits = events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count();
        assert_eq!(began, 1, "typing several digits shares one aggregate gesture");
        assert_eq!(commits, began, "a second pass cannot repeat the commit");
        for event in events.iter() {
            if let Some(parts) = event.value() {
                let proposed = numbers(*parts);
                assert!((proposed[0] * unlocked[1] - proposed[1] * unlocked[0]).abs() < 1e-6, "each proposal keeps the starting ratio");
            }
        }
    }

    events.borrow_mut().clear();
    let height_scale = fixture.by_label("Scale Height").expect("other percentage field");
    fixture.click(&height_scale).key(Key::A, Modifiers::COMMAND).type_text("150");
    assert_ne!(numbers(values.get()), committed, "the proposed scale previews both dimensions");
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE);
    assert_eq!(numbers(values.get()), committed, "a deleted scale changes neither dimension");
    fixture.type_text("150");
    assert_ne!(numbers(values.get()), committed, "the scale typed in its place previews both dimensions");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(numbers(values.get()), committed, "Escape restores the pair the gesture began with");
    let events = events.borrow();
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Cancel { .. })).count(), 1);
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a cancelled scale commits neither dimension");
}

/// A pair from 0 to 100 that starts at `start` with its link on, the values it writes through to, and whether it last
/// said that a field is empty. The percentage views have the numbers of their fields.
fn linked_pair(layout: LinkedLayout, mode: LinkMode, start: Parts) -> (Fixture, Values, Rc<Cell<bool>>) {
    let (values, is_empty) = (Rc::new(Cell::new(start)), Rc::new(Cell::new(false)));
    let (shown, said) = (values.clone(), is_empty.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let out = LinkedFields::new("Size", Bind::bound(&mut current), Bind::given(true))
            .mode(mode)
            .layout(layout)
            .range(0.0..=100.0)
            .scales([100.0; 2], ["Scale Width".into(), "Scale Height".into()])
            .show(ui);
        said.set(out.empty_draft);
        shown.set(current);
    });
    // Wide enough for a row of both fields and both percentage views.
    fixture.room(egui::vec2(800.0, 300.0)).settle();
    (fixture, values, is_empty)
}

/// While the text of a field is deleted, every field has its value from before the typing, and a mixed one is mixed
/// again. That also holds where the deleted number is the one that the field had: under an equal link it went to both.
#[trial]
fn a_pair_has_its_own_values_while_a_field_is_empty() {
    use LinkedLayout::{Column, Columns, Gutter, Row, Sliders};

    for layout in [Row, Column, Columns, Gutter, Sliders] {
        for mode in [LinkMode::Equal, LinkMode::Ratio] {
            for start in [same(50.0, 80.0), [Mixed::Same(Some(50.0)), Mixed::Mixed]] {
                let (mut fixture, values, is_empty) = linked_pair(layout, mode, start);
                let fields = fixture.by_role(Role::SPIN_BUTTON);
                let lines = fields.len() / 2;
                assert!(lines > 0, "{layout:?}, {mode:?}: a field and its percentage view show");
                for (i, field) in fields.iter().enumerate() {
                    let at = i % lines;
                    // A number typed into a mixed field applies on Enter only.
                    let Mixed::Same(Some(own)) = start[at] else { continue };
                    let case = format!("{layout:?}, {mode:?}, field {i}, {start:?}");
                    // In a row, the caption of a percentage view lies in its field, where a click does not start to type.
                    fixture.access(AccessActionKind::Focus, field).settle();
                    fixture.key(Key::A, Modifiers::COMMAND);
                    for typed in [5.0, own] {
                        fixture.type_text(&typed.to_string()).settle();
                        let parts = values.get();
                        assert_eq!((parts[at], is_empty.get()), (Mixed::Same(Some(typed)), false), "{case}: {typed} applies as typed");
                        if mode == LinkMode::Equal {
                            assert_eq!(parts, same(typed, typed), "{case}: an equal link sets both");
                        }
                        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).idle(3);
                        assert_eq!((values.get(), is_empty.get()), (start, true), "{case}: {typed} is deleted");
                    }
                    fixture.key(Key::Escape, Modifiers::NONE).settle();
                    assert_eq!((values.get(), is_empty.get()), (start, false), "{case}: Escape ends the edit");
                }
            }
        }
    }
}

/// Enter on an empty field of an equal pair leaves the other field alone. A slider line always has a number, so it
/// keeps its own.
#[trial]
fn a_field_left_empty_leaves_the_other_field_alone() {
    let start = same(50.0, 80.0);
    for layout in [LinkedLayout::Row, LinkedLayout::Sliders] {
        for typed in ["", "5"] {
            let (mut fixture, values, is_empty) = linked_pair(layout, LinkMode::Equal, start);
            let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the first field");
            fixture.click(&field);
            if !typed.is_empty() {
                fixture.key(Key::A, Modifiers::COMMAND).type_text(typed);
            }
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
            let first = if layout == LinkedLayout::Sliders { start[0] } else { Mixed::Same(None) };
            assert_eq!((values.get(), is_empty.get()), ([first, start[1]], false), "{layout:?}, {typed:?} deleted");
        }
    }
}

/// A step of another field sets its value while the text of the first stays empty, and the output of that pass says
/// that a field has a number.
#[trial]
fn a_step_of_another_field_is_not_the_edit_of_the_empty_one() {
    let values: Values = Rc::new(Cell::new(same(50.0, 80.0)));
    // What the output says in the passes with an edit, and in the last pass.
    let (edits, is_empty) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
    let (shown, seen, said) = (values.clone(), edits.clone(), is_empty.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        let out = LinkedFields::new("Size", Bind::bound(&mut current), Bind::given(false)).range(0.0..=100.0).show(ui);
        if !out.events.is_empty() {
            seen.borrow_mut().push(out.empty_draft);
        }
        said.set(out.empty_draft);
        shown.set(current);
    });
    fixture.settle();
    let fields = fixture.by_role(Role::SPIN_BUTTON);
    fixture.click(&fields[0]).key(Key::A, Modifiers::COMMAND).type_text("5");
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(edits.borrow().last(), Some(&true), "the first field is empty");

    // The step moves the focus to the other field. The focus returns in the same frame, so the first text stays empty.
    let step = access_request_on(AccessActionKind::Increment, &fields[1]);
    fixture.frame(vec![step, access_request_on(AccessActionKind::Focus, &fields[0])]).settle();
    assert_eq!(edits.borrow().last(), Some(&false), "the step is the other field's edit");
    assert!(is_empty.get(), "the first field is still empty after the step");
    let [first, second] = numbers(values.get());
    assert!(second > 80.0, "the other field stepped: {second}");
    assert_eq!(first, 50.0, "the empty field keeps its value");
}

/// A number set in one field stays when the text of the other changes in the same frame, whichever field comes first. A
/// deletion gives the other field its own number back, or the one that follows the set number under a link. A number that
/// is typed on applies, and deleting it later gives back the number from before the typing.
#[trial]
fn a_number_set_while_the_other_field_is_typed_stays() {
    for (linked, is_deleted, other, set, left) in [
        (false, true, 0, 51.0, same(51.0, 80.0)),
        (false, true, 1, 81.0, same(50.0, 81.0)),
        (true, true, 0, 25.0, same(25.0, 40.0)),
        (true, true, 1, 40.0, same(25.0, 40.0)),
        (false, false, 0, 51.0, same(51.0, 80.0)),
        (false, false, 1, 81.0, same(50.0, 81.0)),
    ] {
        let case = format!("linked: {linked}, {set} set in field {other}, deleted: {is_deleted}");
        let values: Values = Rc::new(Cell::new(same(50.0, 80.0)));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            LinkedFields::new("Size", Bind::bound(&mut current), Bind::given(linked)).range(0.0..=100.0).show(ui);
            shown.set(current);
        });
        fixture.settle();
        let fields = fixture.by_role(Role::SPIN_BUTTON);
        assert_eq!(fields.len(), 2, "{case}");
        let at = 1 - other;
        fixture.click(&fields[at]).key(Key::A, Modifiers::COMMAND).type_text("5").settle();
        assert_eq!(values.get()[at], Mixed::Same(Some(5.0)), "{case}: the typed number applies");

        // Setting a field moves the focus to it. The focus returns in the same frame, so the text stays open.
        let number = access_request_on(AccessActionKind::SetValue(set), &fields[other]);
        let back = access_request_on(AccessActionKind::Focus, &fields[at]);
        let typed = if is_deleted { key_press(Key::Backspace, Modifiers::NONE) } else { egui::Event::Text("2".to_owned()) };
        fixture.frame(vec![number, back, typed]).settle();
        if !is_deleted {
            let mut both = left;
            both[at] = Mixed::Same(Some(52.0));
            assert_eq!(values.get(), both, "{case}: both numbers apply");
            fixture.key(Key::Backspace, Modifiers::NONE).key(Key::Backspace, Modifiers::NONE).settle();
        }
        assert_eq!(values.get(), left, "{case}");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(values.get(), left, "{case}, after Escape");
    }
}

/// A number set in one field moves the focus there, which commits the number typed in the other. The commit ends the
/// gesture of the typing, and the set number is an edit of its own after it, whichever field comes first.
#[trial]
fn a_number_set_in_the_other_field_follows_the_commit_of_the_typed_one() {
    let start = same(50.0, 80.0);
    for (at, set, typed, both) in [(0, 81.0, same(5.0, 80.0), same(5.0, 81.0)), (1, 51.0, same(50.0, 5.0), same(51.0, 5.0))] {
        let (values, events): (Values, _) = (Rc::new(Cell::new(start)), Rc::new(RefCell::new(Vec::new())));
        let (shown, seen) = (values.clone(), events.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            let out = LinkedFields::new("Size", Bind::bound(&mut current), Bind::given(false)).range(0.0..=100.0).show(ui);
            seen.borrow_mut().extend(out.edit.events);
            shown.set(current);
        });
        fixture.settle();
        let fields = fixture.by_role(Role::SPIN_BUTTON);
        assert_eq!(fields.len(), 2, "typed in field {at}");
        fixture.click(&fields[at]).key(Key::A, Modifiers::COMMAND).type_text("5").settle();
        assert_eq!(values.get(), typed, "the number typed in field {at} applies");

        fixture.frame(vec![access_request_on(AccessActionKind::SetValue(set), &fields[1 - at])]).settle();
        assert_eq!(values.get(), both, "typed in field {at}: both numbers apply");
        let events = events.borrow();
        let Some(EditEvent::Begin { id: begun, .. }) = events.first() else { panic!("typed in field {at}: the typing begins a gesture") };
        let [.., EditEvent::Commit { id, before, after, .. }, EditEvent::Set { before: set_from, after: set_to, .. }] = events.as_slice() else {
            panic!("typed in field {at}: a commit and a set end the events: {events:?}")
        };
        assert_eq!((id, before, after), (begun, &Mixed::Same(start), &typed), "typed in field {at}: the commit");
        assert_eq!((set_from, set_to), (&Mixed::Same(typed), &both), "typed in field {at}: the set");
    }
}

/// A number that the binding refuses takes no other edit of its frame with it: a number set in the other field applies,
/// and the other field gets its number back when its text is deleted.
#[trial]
fn a_refused_number_leaves_the_other_edit_of_its_frame() {
    for (is_deleted, left) in [(false, same(40.0, 80.0)), (true, same(50.0, 80.0))] {
        for refused in [0, 1] {
            let case = format!("refused in field {refused}, deleted: {is_deleted}");
            let at = 1 - refused;
            // The pair in the order of the fields, when the field `at` is the one that starts at 50.
            let in_order = |parts: Parts| if at == 0 { parts } else { [parts[1], parts[0]] };
            let values: Values = Rc::new(Cell::new(in_order(same(50.0, 80.0))));
            let shown = values.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut current = shown.get();
                let bind = Bind::bound(&mut current).check(|parts: &Parts| {
                    let is_high = parts.iter().any(|part| matches!(part, Mixed::Same(Some(number)) if *number > 85.0));
                    if is_high { Validity::Refuse(Message::new("Too high")) } else { Validity::Ok }
                });
                LinkedFields::new("Size", bind, Bind::given(false)).range(0.0..=100.0).show(ui);
                shown.set(current);
            });
            fixture.settle();
            let fields = fixture.by_role(Role::SPIN_BUTTON);
            assert_eq!(fields.len(), 2, "{case}");
            let high = access_request_on(AccessActionKind::SetValue(90.0), &fields[refused]);
            if is_deleted {
                fixture.click(&fields[at]).key(Key::A, Modifiers::COMMAND).type_text("5").settle();
                assert_eq!(values.get(), in_order(same(5.0, 80.0)), "{case}: the typed number applies");
                let back = access_request_on(AccessActionKind::Focus, &fields[at]);
                fixture.frame(vec![high, back, key_press(Key::Backspace, Modifiers::NONE)]).settle();
            } else {
                fixture.frame(vec![high, access_request_on(AccessActionKind::SetValue(40.0), &fields[at])]).settle();
            }
            assert_eq!(values.get(), in_order(left), "{case}");
        }
    }
}

/// Fields whose edit target changes drop the value typed for the old target, even when the field has the same value
/// for the new one, and keep the focus: a later Enter commits nothing, and the next value typed is built from the new
/// target's values.
#[trial]
fn changing_the_edit_target_drops_the_typed_value_and_starts_from_the_new_values() {
    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(same(20.0, 10.0)), Cell::new(same(20.0, 30.0))]);
    let (shown_target, shown) = (target.clone(), values.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut parts = shown[current].get();
        LinkedFields::new("Size", Bind::bound(&mut parts), Bind::given(false)).captions(["W", "H"]).edit_target(current).show(ui);
        shown[current].set(parts);
    });
    fixture.settle();
    let width = fixture.by_label("W").expect("the width field");
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("10+").settle();
    assert!(fixture.texts().iter().any(|text| text.text.starts_with("10+")), "the field shows the typed value");
    let focus = fixture.focused();

    target.set(1);
    fixture.settle();
    assert_eq!(fixture.focused(), focus, "the field keeps the focus");
    assert!(!fixture.texts().iter().any(|text| text.text.starts_with("10+")), "the field drops the typed value");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((values[0].get(), values[1].get()), (same(20.0, 10.0), same(20.0, 30.0)), "Enter after the change commits nothing");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((values[0].get(), values[1].get()), (same(20.0, 10.0), same(13.0, 30.0)), "the new target keeps its own height");
}

/// Selecting an already linked target records its link state without equalizing its different or mixed values.
#[trial]
fn changing_the_edit_target_records_an_equal_link_without_editing_values() {
    for parts in [same(30.0, 60.0), [Mixed::Same(Some(30.0)), Mixed::Mixed]] {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(same(20.0, 10.0)), Cell::new(parts)]);
        let events = Rc::new(RefCell::new(Vec::<EditEvent<Parts>>::new()));
        let (shown_target, shown, seen) = (target.clone(), values.clone(), events.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let mut parts = shown[current].get();
            let out =
                LinkedFields::new("Size", Bind::bound(&mut parts), Bind::given(current == 1)).mode(LinkMode::Equal).edit_target(current).show(ui);
            shown[current].set(parts);
            seen.borrow_mut().extend(out.events.iter().cloned());
        });
        fixture.settle();
        events.borrow_mut().clear();

        target.set(1);
        fixture.idle(3).settle();
        assert!(events.borrow().is_empty(), "selecting a linked target emits no edit");
        assert_eq!(values[1].get(), parts, "the linked target keeps its own values");
        assert_eq!(values[0].get(), same(20.0, 10.0));
    }
}

/// In a field group, captions beside the fields take the group's label column: the linked fields start where the
/// control of a field with a longer label does, and a field with a shorter label starts where the fields do, in a row
/// that fills the width as well as directly in the group, in an inspector and in a form (whose captions draw a colon).
/// The link stays after the fields, or in the gutter layout before the captions, each caption against its field.
#[trial]
fn captions_beside_the_fields_join_the_groups_label_column() {
    let cases = [(["W", "H"], "Background"), (["Width", "Height"], "X")];
    for ((captions, other), scheme) in cases.into_iter().flat_map(|case| [(case, LabelScheme::Inspector), (case, LabelScheme::Form)]) {
        for layout in [LinkedLayout::Column, LinkedLayout::Columns, LinkedLayout::Gutter] {
            for in_row in [false, true] {
                let mut fixture = Fixture::new(move |ui| {
                    FieldGroup::new("Canvas").labels(scheme).show(ui, |ui, _| {
                        let linked = || {
                            LinkedFields::new("Size", Bind::given(same(20.0, 10.0)), Bind::given(true))
                                .captions(captions)
                                .layout(layout)
                                .sizing(Sizing::FillWidth)
                        };
                        if in_row {
                            Row::new().fill_width().show(ui, |ui, _| linked().show(ui));
                        } else {
                            linked().show(ui);
                        }
                        Field::new(other).show(ui, |ui, _| {
                            NumberField::new(other, Bind::given(Some(1.0))).show(ui);
                        });
                    });
                });
                fixture.settle();
                let rect = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name:?} names a control")).rect;
                let edge = rect(other).min.x;
                let first = rect(captions[0]);
                let case = format!("{captions:?} with {other:?}, {scheme:?}, {layout:?}, in a row {in_row}");
                assert!((first.min.x - edge).abs() <= 0.5, "{case}: the first field starts at the group's control edge: {first:?} {edge}");
                let link = rect("Maintain aspect ratio");
                if layout == LinkedLayout::Gutter {
                    let caption = fixture.texts().iter().find(|run| run.text == captions[0]).map(|run| run.rect).expect("the caption is painted");
                    assert!(link.max.x <= caption.min.x, "{case}: the link comes before the caption: {link:?} {caption:?}");
                    assert!(first.min.x - caption.max.x < 12.0, "{case}: the caption sits against its field: {caption:?} {first:?}");
                } else {
                    assert!(link.min.x >= first.max.x, "{case}: the link stays after the fields: {link:?} {first:?}");
                }
            }
        }
    }
}

/// Outside a field group, and as the control of a labelled field, fields stacked under captions of different widths
/// start at one edge in each of their columns, the captions ending at one edge before them, in both directions.
#[trial]
fn stacked_captions_of_different_widths_line_their_fields_up() {
    let captions = ["Top", "Bottom", "Left", "Right"];
    for (layout, columns) in [(LinkedLayout::Columns, 2), (LinkedLayout::Column, 4), (LinkedLayout::Gutter, 4)] {
        for (in_field, rtl) in [(false, false), (true, false), (false, true)] {
            let mut fixture = Fixture::new(move |ui| {
                let sides = || {
                    LinkedFields::new("Bleed", Bind::given(Mixed::each([Some(1.0); 4])), Bind::given(true))
                        .captions(captions)
                        .mode(LinkMode::Equal)
                        .layout(layout)
                };
                if in_field {
                    Field::new("Bleed").show(ui, |ui, _| sides().show(ui));
                } else {
                    sides().show(ui);
                }
            });
            if rtl {
                fixture.direction(craft_i18n::Direction::Rtl);
            }
            fixture.settle();
            let field = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name:?} names a field")).rect;
            let start = |name: &str| if rtl { field(name).max.x } else { field(name).min.x };
            let caption = |name: &str| {
                let drawn = fixture.texts().iter().find(|run| run.text.trim_matches(':') == name).map(|run| run.rect);
                let rect = drawn.unwrap_or_else(|| panic!("the caption {name:?} is painted"));
                if rtl { rect.min.x } else { rect.max.x }
            };
            let case = format!("{layout:?}, in a field {in_field}, right to left {rtl}");
            for stacked in captions.chunks(columns) {
                for name in &stacked[1..] {
                    let (first, at) = (start(stacked[0]), start(name));
                    assert!((first - at).abs() <= 0.5, "{case}: {name:?} starts at {at}, {:?} at {first}", stacked[0]);
                    assert!((caption(stacked[0]) - caption(name)).abs() <= 1.0, "{case}: {name:?}'s caption sits against its field");
                }
            }
        }
    }
}

/// Another field that stacks under its label keeps the group's label column at its natural width. In a cell too narrow
/// for that column beside a field's least, a caption keeps its own width beside the field instead of stacking above it:
/// the field stays on the caption's line, at its full height.
#[trial]
fn a_caption_too_wide_for_its_cell_keeps_its_own_width_beside_the_field() {
    let mut fixture = Fixture::new(|ui| {
        ui.allocate_ui(egui::vec2(150.0, 400.0), |ui| {
            FieldGroup::new("Canvas").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                LinkedFields::new("Size", Bind::given(same(20.0, 10.0)), Bind::given(true))
                    .captions(["W", "H"])
                    .layout(LinkedLayout::Column)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                Field::new("Background colour").show(ui, |ui, _| {
                    NumberField::new("Background colour", Bind::given(Some(1.0))).show(ui);
                });
            });
        });
    });
    fixture.settle();
    let field = fixture.by_label("W").expect("the W field").rect;
    let caption = fixture.texts().iter().find(|run| run.text == "W").map(|run| run.rect).expect("the W caption is painted");
    let widest = fixture.texts().iter().find(|run| run.text == "Background colour").map(|run| run.rect).expect("the colour label is painted");
    let colour = fixture.by_label("Background colour").expect("the colour field").rect;
    assert!(colour.min.y >= widest.max.y, "the colour field stacks under its label: {colour:?} {widest:?}");
    assert!(field.min.x < widest.max.x, "the cell has no room for the group's column: {field:?} {widest:?}");
    assert!(field.min.x >= caption.max.x, "the field sits after its caption: {field:?} {caption:?}");
    assert!(field.min.y < caption.max.y && caption.min.y < field.max.y, "the caption and the field share a line: {caption:?} {field:?}");
    assert!(field.height() >= caption.height(), "the field keeps its height: {field:?}");
}

/// An inline form whose captions share a column draws a colon after each caption as a form does: the gutter layout
/// measures the caption with it, so the first field still starts at the group's control edge.
#[trial]
fn an_inline_forms_shared_column_counts_the_captions_colon_in_the_gutter_layout() {
    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |scope| {
                scope.values.set(CaptionColumn::SHARED);
            },
            |ui| {
                FieldGroup::new("Canvas").labels(LabelScheme::Inline).show(ui, |ui, _| {
                    LinkedFields::new("Size", Bind::given(same(20.0, 10.0)), Bind::given(true))
                        .captions(["Width", "Height"])
                        .layout(LinkedLayout::Gutter)
                        .sizing(Sizing::FillWidth)
                        .show(ui);
                    Field::new("X").show(ui, |ui, _| {
                        NumberField::new("X", Bind::given(Some(1.0))).show(ui);
                    });
                });
            },
        );
    });
    fixture.settle();
    let edge = fixture.by_label("X").expect("the X field").rect.min.x;
    let first = fixture.by_label("Width").expect("the Width field").rect;
    assert!((first.min.x - edge).abs() <= 0.5, "the first field starts at the group's control edge: {first:?} {edge}");
}

/// In the gutter layout the fields start at the group's control edge also where the group's column is not the
/// captions' natural width: an inspector column the app widens (`InspectorLabelColumn`), and a long label's column
/// the group caps at half its room, where that label wraps.
#[trial]
fn the_gutter_layout_takes_the_groups_floor_and_capped_column() {
    let cases = [("X", 120.0, 400.0), ("A rather long background colour label", 0.0, 300.0)];
    for (other, floor, room) in cases {
        let mut fixture = Fixture::new(move |ui| {
            ui.allocate_ui(egui::vec2(room, 400.0), |ui| {
                with_env(
                    ui,
                    |scope| {
                        scope.values.set(InspectorLabelColumn::at_least(floor));
                    },
                    |ui| {
                        FieldGroup::new("Canvas").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                            LinkedFields::new("Size", Bind::given(same(20.0, 10.0)), Bind::given(true))
                                .captions(["W", "H"])
                                .layout(LinkedLayout::Gutter)
                                .sizing(Sizing::FillWidth)
                                .show(ui);
                            Field::new(other).show(ui, |ui, _| {
                                NumberField::new(other, Bind::given(Some(1.0))).show(ui);
                            });
                        });
                    },
                );
            });
        });
        fixture.settle();
        let edge = fixture.by_label(other).unwrap_or_else(|| panic!("{other:?} names a field")).rect.min.x;
        let first = fixture.by_label("W").expect("the W field").rect;
        assert!((first.min.x - edge).abs() <= 0.5, "{other:?}: the first field starts at the group's control edge: {first:?} {edge}");
        let text = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).expect("the label is painted");
        if floor > 0.0 {
            assert!(text(other).width() < floor, "the floor is wider than the label: {:?}", text(other));
        } else {
            assert!(text(other).height() > text("W").height(), "the capped column wraps the long label: {:?}", text(other));
        }
    }
}

/// A caption wider than the column the group caps leaves the link its gutter: the caption keeps its own width after
/// the link, and its field starts after the caption.
#[trial]
fn a_caption_wider_than_the_capped_column_stays_out_of_the_links_gutter() {
    let mut fixture = Fixture::new(|ui| {
        ui.allocate_ui(egui::vec2(300.0, 400.0), |ui| {
            FieldGroup::new("Canvas").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                LinkedFields::new("Size", Bind::given(same(20.0, 10.0)), Bind::given(true))
                    .captions(["A rather long width caption", "H"])
                    .layout(LinkedLayout::Gutter)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                Field::new("X").show(ui, |ui, _| {
                    NumberField::new("X", Bind::given(Some(1.0))).show(ui);
                });
            });
        });
    });
    fixture.settle();
    let caption = fixture.texts().iter().find(|run| run.text == "A rather long width caption").map(|run| run.rect).expect("the caption is painted");
    let link = fixture.by_label("Maintain aspect ratio").expect("the link").rect;
    let first = fixture.by_label("A rather long width caption").expect("the first field").rect;
    assert!(link.width() + caption.width() > 150.0, "the link and the caption are wider than half the room: {link:?} {caption:?}");
    assert!(link.max.x <= caption.min.x, "the caption stays out of the link's gutter: {link:?} {caption:?}");
    assert!(first.min.x >= caption.max.x, "the field starts after its caption: {first:?} {caption:?}");
}

/// Content-sized columns make room for captions wider than the group's capped column.
#[trial]
fn content_sized_columns_keep_wide_captions_beside_their_fields() {
    const ROOM: f32 = 300.0;
    const CAPTIONS: [&str; 2] = ["Horizontal canvas dimension in pixels", "Vertical canvas dimension in pixels"];
    let mut fixture = Fixture::new(|ui| {
        ui.allocate_ui(egui::vec2(ROOM, 400.0), |ui| {
            FieldGroup::new("Canvas").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                LinkedFields::new("Size", Bind::given(same(20.0, 10.0)), Bind::given(true))
                    .captions(CAPTIONS)
                    .layout(LinkedLayout::Columns)
                    .sizing(Sizing::Content)
                    .show(ui);
            });
        });
    });
    fixture.room(egui::vec2(700.0, 450.0)).settle();
    let texts = fixture.texts();
    for name in CAPTIONS {
        let caption = texts.iter().find(|run| run.text == name).expect("the caption is painted").rect;
        let field = fixture.by_label(name).expect("the number field shows").rect;
        assert!(caption.width() > ROOM / 2.0, "the caption is wider than half the group's room: {caption:?}");
        assert!(field.min.x >= caption.max.x, "the field starts after its caption: {field:?} {caption:?}");
        assert!(field.min.y < caption.max.y && caption.min.y < field.max.y, "the caption and the field share a line: {caption:?} {field:?}");
    }
}

/// Linked fields `height` high in a form with a wide number box, below a field with a long caption: the least width of
/// the linked fields decides the form's label column.
fn form_with_linked_fields_of_height(ui: &mut egui::Ui, layout: LinkedLayout, adjust: &'static Adjust<LinkedFieldsStyle>) {
    static WIDE_NUMBERS: Change<NumberField<'static>> =
        NumberField::change("test.wide-numbers-in-high-lines", |field, _| field.least_width(LeastWidth::Points(180)));

    with_env(
        ui,
        |scope| {
            scope.change(&WIDE_NUMBERS);
            scope.adjust(adjust);
        },
        |ui| {
            FieldGroup::new("Settings").labels(LabelScheme::Form).show(ui, |ui, _| {
                Field::new("Corner radius of all").show(ui, |ui, _| {
                    NumberField::new("Corner radius of all", Bind::given(Some(1.0))).least_width(LeastWidth::Points(70)).show(ui);
                });
                LinkedFields::new("Margins", Bind::given(same(12.0, 12.0)), Bind::given(false))
                    .captions(["Top", "Left"])
                    .range(0.0..=100.0)
                    .layout(layout)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
            });
        },
    );
}

/// Linked fields that a style makes higher than their content come to rest: each frame runs one pass. Their link keeps
/// the width it has at the content's height, clear of the captions and the fields of its line, so the form's label
/// column stays where it is.
#[trial]
fn linked_fields_higher_than_their_content_settle_and_keep_the_links_room() {
    static AS_HIGH: Adjust<LinkedFieldsStyle> = Adjust::new("test.linked-as-high", |style, _| style.metrics.min_size.y = 0.0);
    static HIGHER: Adjust<LinkedFieldsStyle> = Adjust::new("test.linked-higher", |style, _| style.metrics.min_size.y = 120.0);

    let cases = [(LinkedLayout::Column, 290.0), (LinkedLayout::Columns, 560.0), (LinkedLayout::Sliders, 330.0), (LinkedLayout::Gutter, 290.0)];
    for (layout, width) in cases {
        let show = |adjust: &'static Adjust<LinkedFieldsStyle>| {
            let mut fixture = Fixture::new(move |ui| form_with_linked_fields_of_height(ui, layout, adjust));
            fixture.room(egui::vec2(width, 420.0)).idle(6);
            let passes: Vec<usize> = (0..6).map(|_| fixture.frame(Vec::new()).passes()).collect();
            assert_eq!(passes, [1; 6], "{layout:?}: the form settles");
            fixture
        };
        let (plain, higher) = (show(&AS_HIGH), show(&HIGHER));
        let rect = |fixture: &Fixture, name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{layout:?}: {name:?} names a control")).rect;
        assert!(higher.shown().height() > plain.shown().height() + 20.0, "{layout:?}: the style makes the linked fields higher");
        let (link, before) = (rect(&higher, "Maintain aspect ratio"), rect(&plain, "Maintain aspect ratio"));
        assert!((link.width() - before.width()).abs() <= 0.5, "{layout:?}: the link keeps its width: {link:?} {before:?}");
        for name in ["Top", "Corner radius of all"] {
            let (now, then) = (rect(&higher, name).min.x, rect(&plain, name).min.x);
            assert!((now - then).abs() <= 0.5, "{layout:?}: {name:?} starts at {now}, at the content's height at {then}");
        }
        let field = rect(&higher, "Top");
        if layout == LinkedLayout::Gutter {
            let caption = higher.texts().iter().find(|run| run.text.trim_matches(':') == "Top").expect("the caption is painted").rect;
            assert!(link.max.x <= caption.min.x, "the link stays before the caption: {link:?} {caption:?}");
        } else {
            assert!(field.max.x <= link.min.x, "{layout:?}: the link stays after the field: {field:?} {link:?}");
        }
    }
}

/// Where a style makes the link higher than a slider line, a pair shown without its link keeps the room of that link, so
/// its number fields end where the linked pair's do.
#[trial]
fn slider_pairs_with_and_without_a_high_link_end_together() {
    static HIGH_LINK: Adjust<ToggleButtonStyle> = Adjust::new("test.high-link", |style, _| style.metrics.min_size.y = 60.0);

    let mut fixture = Fixture::new(|ui| {
        with_env(
            ui,
            |scope| _ = scope.adjust(&HIGH_LINK),
            |ui| {
                for (name, linkable) in [("Tiling", true), ("Offset", false)] {
                    LinkedFields::new(name, Bind::given(same(1.0, 1.0)), Bind::given(false))
                        .captions([format!("{name} X"), format!("{name} Y")])
                        .layout(LinkedLayout::Sliders)
                        .range(0.0..=100.0)
                        .sizing(Sizing::FillWidth)
                        .linkable(linkable)
                        .show(ui);
                }
            },
        );
    });
    fixture.room(egui::vec2(400.0, 420.0)).settle();
    let link = fixture.by_label("Maintain aspect ratio").expect("the linked pair shows its link").rect;
    let fields: Vec<egui::Rect> = fixture.by_role(Role::SPIN_BUTTON).into_iter().map(|field| field.rect).collect();
    assert_eq!(fields.len(), 4, "each pair shows two number fields");
    assert!(link.width() > 50.0, "the style makes the link's square high: {link:?}");
    for field in &fields {
        assert!((field.max.x - fields[0].max.x).abs() <= 0.5, "the number fields end together: {fields:?}");
        assert!(field.max.x <= link.min.x, "the number fields leave the link its room: {field:?} {link:?}");
    }
}

/// Shown in a rect of another height than their content's, linked fields keep the link's width and centre it on their
/// line: in a lower rect the link takes the line's height, in a higher one it stays a square.
#[trial]
fn the_link_stays_on_its_line_in_a_lower_and_in_a_higher_rect() {
    let link = |height: f32| {
        let place = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(240.0, height));
        let mut fixture = Fixture::new(move |ui| {
            LinkedFields::new("Size", Bind::given(same(20.0, 10.0)), Bind::given(true)).captions(["W", "H"]).show_at(ui, place);
        });
        fixture.settle();
        let link = fixture.by_label("Maintain aspect ratio").expect("the link shows").rect;
        assert!((link.center().y - place.center().y).abs() <= 1.0, "the link is centred in a rect {height} high: {link:?}");
        link
    };
    let (lower, higher) = (link(14.0), link(90.0));
    assert!((lower.width() - higher.width()).abs() <= 0.5, "the link keeps its width: {lower:?} {higher:?}");
    assert!((lower.height() - 14.0).abs() <= 0.5, "the link takes the lower line's height: {lower:?}");
    assert!((higher.height() - higher.width()).abs() <= 0.5, "the link stays a square: {higher:?}");
}

fn numbers(parts: Parts) -> [f64; 2] {
    parts.map(|part| match part {
        Mixed::Same(Some(value)) => value,
        _ => panic!("both dimensions are shared numbers"),
    })
}
