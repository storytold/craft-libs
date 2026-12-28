//! A field's trailing group: after the control at the row's end, and after it in Tab order.

use craft_behavior::IconId;
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, FieldLayout, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::runtime::env::Direction;
use craft_ui::testing::layout::Block;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SLACK: f32 = 0.5;
const EXPOSE: &str = "Expose as input";
const MORE: &str = "More";

/// What a field row shows: the row, its control and its two trailing buttons.
#[derive(Clone, Copy)]
struct Seen {
    row: Rect,
    control: Rect,
    actions: [Rect; 2],
}

/// A Roughness row with a slider field and two trailing buttons, in a room `width` wide, shown and settled.
fn rig(width: f32) -> (Rc<Cell<Seen>>, Fixture) {
    let seen = Rc::new(Cell::new(Seen { row: Rect::NOTHING, control: Rect::NOTHING, actions: [Rect::NOTHING; 2] }));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = 0.5;
        let mut actions = [Rect::NOTHING; 2];
        let shown = Field::new("Roughness")
            .trailing(|ui, _| {
                actions[0] = IconButton::new(IconId::new("settings")).label(EXPOSE).show(ui).rect;
                actions[1] = IconButton::new(IconId::new("more")).label(MORE).show(ui).rect;
            })
            .show(ui, |ui, _| {
                SliderField::new("Roughness", Bind::bound(&mut value), 0.0..=1.0).layout(SliderFieldLayout::Inline).show(ui).edit.response.rect
            });
        if let Some(control) = shown.inner {
            out.set(Seen { row: shown.output.rect, control, actions });
        }
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    (seen, fixture)
}

/// In a wide and in a narrow room the buttons lie after the control, in reading order, without overlap and inside
/// the row, the last at its end; Tab goes through the control's stops, then each button, then leaves the group.
#[trial]
fn a_field_ends_its_row_with_its_trailing_group() {
    let (wide, _) = rig(600.0);
    let (narrow, mut fixture) = rig(240.0);
    for (room, seen) in [("wide", wide.get()), ("narrow", narrow.get())] {
        let [expose, more] = seen.actions;
        assert!(seen.control.width() > 0.0 && expose.width() > 0.0 && more.width() > 0.0, "a {room} row hid a part: {:?}", seen.actions);
        assert!(seen.control.max.x <= expose.min.x + SLACK, "the first button overlaps the control in a {room} row");
        assert!(expose.max.x <= more.min.x + SLACK, "the buttons overlap or swap in a {room} row");
        assert!(more.max.x <= seen.row.max.x + SLACK, "the last button runs past the {room} row");
        assert!(seen.row.max.x - more.max.x < expose.width(), "the buttons do not end the {room} row");
    }
    assert!(narrow.get().control.width() < wide.get().control.width(), "the control did not give the narrow row's room up");
    assert!((narrow.get().actions[1].width() - wide.get().actions[1].width()).abs() < SLACK, "a button narrowed with the row");

    let expose = fixture.by_label(EXPOSE).expect("the expose button").node;
    let more = fixture.by_label(MORE).expect("the more button").node;
    let mut before = Vec::new();
    for _ in 0..6 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let at = fixture.tree().focused_key();
        if at == expose {
            break;
        }
        before.push(fixture.tree().role_of(at));
    }
    assert_eq!(fixture.tree().focused_key(), expose, "Tab never reached the first trailing button");
    assert!(!before.is_empty(), "the first trailing button came before the control in Tab order");
    assert!(
        before.iter().all(|role| *role == Some(Role::SPIN_BUTTON) || *role == Some(Role::SLIDER)),
        "a stop other than the control's came before the trailing group: {before:?}"
    );
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(fixture.tree().focused_key(), more, "Tab did not go from the first trailing button to the second");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let after = fixture.tree().focused_key();
    assert!(after != more && after != expose, "Tab did not leave the trailing group");
}

/// A trailing button of a field whose label stands above its control is centered on the control, not on the label and
/// the control together, whether the control is taller or shorter than the button.
#[trial]
fn a_trailing_button_under_a_label_above_is_centered_on_the_control() {
    for height in [12.0, 60.0] {
        let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let mut button = Rect::NOTHING;
            let shown = Field::new("Profile")
                .layout(FieldLayout::Above)
                .trailing(|ui, _| button = IconButton::new(IconId::new("more")).label(MORE).show(ui).rect)
                .show(ui, |ui, _| Block::new(Vec2::new(100.0, height)).show(ui).rect);
            if let Some(control) = shown.inner {
                out.set((control, button));
            }
        });
        fixture.room(Vec2::new(300.0, 200.0)).settle();
        let (control, button) = seen.get();
        let label = fixture.texts().into_iter().find(|run| run.text == "Profile").expect("the label is painted").rect;
        assert!(label.max.y <= control.min.y + SLACK, "the label stands above the control: {label:?} {control:?}");
        assert!(button.width() > 0.0 && button.min.x >= control.max.x - SLACK, "the button stands after the control");
        // A control shorter than the button leaves the button the room below the label.
        if height > button.height() {
            assert!((button.center().y - control.center().y).abs() <= 1.0, "the button is off the control: {button:?} {control:?}");
        } else {
            assert!(button.min.y <= control.max.y && button.max.y >= control.min.y, "the button is beside the control: {button:?} {control:?}");
        }
    }
}

/// What a group of three slider rows shows, the first with the two trailing buttons: each row and its control.
#[derive(Clone, Copy)]
struct SeenGroup {
    rows: [Rect; 3],
    controls: [Rect; 3],
    actions: [Rect; 2],
}

/// A `FieldGroup` of three slider rows in a room 480 wide and `direction`, shown and settled: only the first row has
/// a trailing group.
fn group_rig(direction: Direction) -> SeenGroup {
    let seen = Rc::new(Cell::new(SeenGroup { rows: [Rect::NOTHING; 3], controls: [Rect::NOTHING; 3], actions: [Rect::NOTHING; 2] }));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut values = [0.5; 3];
        let mut actions = [Rect::NOTHING; 2];
        let mut rows = [Rect::NOTHING; 3];
        let mut controls = [Rect::NOTHING; 3];
        FieldGroup::new("Brush").show(ui, |ui, _| {
            for (at, (label, value)) in ["Size", "Flow", "Hardness"].into_iter().zip(values.iter_mut()).enumerate() {
                let field = Field::new(label);
                let field = if at == 0 {
                    field.trailing(|ui, _| {
                        actions[0] = IconButton::new(IconId::new("settings")).label(EXPOSE).show(ui).rect;
                        actions[1] = IconButton::new(IconId::new("more")).label(MORE).show(ui).rect;
                    })
                } else {
                    field
                };
                let shown = field.show(ui, |ui, _| {
                    SliderField::new(label, Bind::bound(&mut *value), 0.0..=1.0).layout(SliderFieldLayout::Inline).show(ui).edit.response.rect
                });
                rows[at] = shown.output.rect;
                controls[at] = shown.inner.unwrap_or(Rect::NOTHING);
            }
        });
        out.set(SeenGroup { rows, controls, actions });
    });
    fixture.direction(direction).room(Vec2::new(480.0, 200.0)).settle();
    seen.get()
}

/// In a `FieldGroup` the rows share the trailing column: the two rows without a trailing group end their controls
/// where the row with one does, short of their row's end edge by the group's room, and the group ends at its row's
/// end edge. Right to left mirrors it.
#[trial]
fn rows_of_a_group_end_their_controls_at_one_edge() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let seen = group_rig(direction);
        let rtl = direction == Direction::Rtl;
        // The distance from the row's end edge, along reading order: right edge left to right, left edge right to left.
        let from_end = |row: Rect, part: Rect| if rtl { part.min.x - row.min.x } else { row.max.x - part.max.x };
        let [expose, more] = seen.actions;
        assert!(expose.width() > 0.0 && more.width() > 0.0, "{direction:?}: a trailing button is hidden: {:?}", seen.actions);
        assert!(seen.controls.iter().all(|control| control.width() > 0.0), "{direction:?}: a row hid its control: {:?}", seen.controls);
        assert!(from_end(seen.rows[0], more).abs() < SLACK, "{direction:?}: the trailing group does not end its row");
        let group = expose.union(more);
        let reserved = from_end(seen.rows[0], seen.controls[0]);
        assert!(reserved >= group.width() - SLACK, "{direction:?}: the first row's control runs into its trailing group");
        for at in 1..3 {
            let gap = from_end(seen.rows[at], seen.controls[at]);
            assert!(
                (gap - reserved).abs() < SLACK,
                "{direction:?}: row {at} ends its control {gap} from its end edge, the row with the trailing group {reserved}"
            );
        }
    }
}
