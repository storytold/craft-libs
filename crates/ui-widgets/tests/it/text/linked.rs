//! `LinkedFields`: the ratio and equal rules, a typed edit keeping the gesture's starting ratio, and a change of edit
//! target dropping the typed value.

use craft_behavior::{EditEvent, Mixed};
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{LinkMode, LinkedFields, LinkedLayout};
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
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(numbers(values.get()), committed, "Escape restores the pair the gesture began with");
    let events = events.borrow();
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Cancel { .. })).count(), 1);
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a cancelled scale commits neither dimension");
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

fn numbers(parts: Parts) -> [f64; 2] {
    parts.map(|part| match part {
        Mixed::Same(Some(value)) => value,
        _ => panic!("both dimensions are shared numbers"),
    })
}
