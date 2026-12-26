//! Deleting one process row uses its own key, from the context menu, keyboard and trash button.

use craft_ui::runtime::commands::{CommandState, EditCommands};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, PointerButton, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::ui::channels::{ChannelKind, ChannelRow, ChannelsCommands, ChannelsEvent, ChannelsFooterButton, ChannelsPanel, states};

const RGB: u8 = 0;
const GREEN: u8 = 1;
const BLUE: u8 = 2;
type Events = Rc<RefCell<Vec<ChannelsEvent<u8>>>>;

fn panel(targets: &[u8], allow_color_deletion: bool) -> (Fixture, Events) {
    panel_with_permission(targets, Rc::new(Cell::new(allow_color_deletion)))
}

fn panel_with_permission(targets: &[u8], allow_color_deletion: Rc<Cell<bool>>) -> (Fixture, Events) {
    let mut rows =
        [(RGB, ChannelKind::Composite, "RGB"), (GREEN, ChannelKind::Color, "Green"), (BLUE, ChannelKind::Color, "Blue")].map(|(key, kind, name)| {
            let mut row = ChannelRow::new(key, kind, name);
            row.targeted = targets.contains(&key);
            row
        });
    let events = Events::default();
    let reported = Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        for row in &mut rows {
            row.allow_color_deletion = allow_color_deletion.get();
        }
        reported.borrow_mut().extend(ChannelsPanel::new(&rows).show(ui).events);
    });
    fixture.room(Vec2::new(900.0, 700.0)).idle(6);
    (fixture, events)
}

fn context(fixture: &mut Fixture, name: &str) {
    let pos = fixture.by_label(name).expect("a named channel row").center();
    fixture.frame(vec![pointer::moved(pos)]);
    for pressed in [true, false] {
        fixture.frame(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
    }
    fixture.idle(2);
}

fn deleted(events: &Events) -> Vec<u8> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            ChannelsEvent::Command { command: ChannelsCommands::Delete, key: Some(key), .. } => Some(std::slice::from_ref(key)),
            ChannelsEvent::Footer { button: ChannelsFooterButton::Delete, rows, .. }
            | ChannelsEvent::FooterDrop { button: ChannelsFooterButton::Delete, rows, .. } => Some(rows.as_slice()),
            _ => None,
        })
        .flatten()
        .copied()
        .collect()
}

#[trial]
fn process_channel_delete_uses_the_clicked_or_dragged_row() {
    let (mut menu, events) = panel(&[RGB, GREEN, BLUE], true);
    context(&mut menu, "Green");
    assert!(menu.by_label("Duplicate Channel").is_some(), "the process row opens its regular context menu");
    let delete = menu.by_label("Delete Channel").expect("the process row's Delete Channel menu item");
    menu.click(&delete).idle(2);
    assert_eq!(deleted(&events), [GREEN], "the menu deletes the right-clicked row, even with the composite targeted");

    let (mut drag, events) = panel(&[RGB, GREEN, BLUE], true);
    let row = drag.by_label("Green").expect("the Green row");
    let trash = drag.by_label("Delete current channel").expect("the trash button");
    drag.drag(&row, trash.center() - row.center()).idle(3);
    assert_eq!(deleted(&events), [GREEN], "the drop deletes the grabbed row, even with the composite targeted");
}

/// A right-click that moves before its release asks for no row's menu; it must not bring back the menu of the row
/// right-clicked before, whose Delete Channel would delete that channel (photocraft#23505).
#[trial]
fn a_moved_right_click_never_opens_the_previous_rows_menu() {
    let (mut fixture, events) = panel(&[RGB, GREEN, BLUE], true);
    context(&mut fixture, "Green");
    assert!(fixture.by_label("Delete Channel").is_some(), "the Green row's menu opened");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Delete Channel").is_none(), "Escape closed it");

    let blue = fixture.by_label("Blue").expect("the Blue row").center();
    let moved = blue + Vec2::new(12.0, 0.0);
    fixture.frame(vec![pointer::moved(blue)]);
    fixture.frame(vec![pointer::secondary(blue, true)]);
    fixture.frame(vec![pointer::moved(moved)]);
    fixture.frame(vec![pointer::secondary(moved, false)]);
    fixture.idle(3);
    // Whatever menu the release opened, its Delete Channel must not reach the Green row.
    if let Some(delete) = fixture.by_label("Delete Channel") {
        fixture.click(&delete).idle(2);
    }
    assert!(!deleted(&events).contains(&GREEN), "the row right-clicked before is not deleted");
}

/// A right-click on another row while a row's menu is open opens that row's menu: the close of the menu it replaces
/// doesn't drop the new row's target.
#[trial]
fn a_right_click_on_another_row_with_a_menu_open_opens_that_rows_menu() {
    let (mut fixture, events) = panel(&[RGB, GREEN, BLUE], true);
    // The lower row first: the menu hangs down from the pointer and leaves the upper row free.
    context(&mut fixture, "Blue");
    context(&mut fixture, "Green");
    let delete = fixture.by_label("Delete Channel").expect("the second row's menu opened");
    fixture.click(&delete).idle(2);
    assert_eq!(deleted(&events), [GREEN], "the pick acts on the row right-clicked last");
}

#[trial]
fn process_channel_delete_from_the_keyboard_and_footer_requires_one_target() {
    let (mut single, events) = panel(&[GREEN], true);
    let row = single.by_label("Green").unwrap();
    single.click(&row);
    assert!(single.focused_role().is_some(), "clicking the process row gives the list focus");
    single.key(Key::Delete, Modifiers::NONE).idle(3);
    assert_eq!(deleted(&events), [GREEN], "Delete on one focused process row");
    events.borrow_mut().clear();
    let trash = single.by_label("Delete current channel").unwrap();
    single.click(&trash).idle(2);
    assert_eq!(deleted(&events), [GREEN], "the trash button deletes a single targeted process row");

    for (targets, opted_in) in [(&[GREEN, BLUE][..], true), (&[GREEN][..], false), (&[RGB, GREEN, BLUE][..], true)] {
        let (mut blocked, events) = panel(targets, opted_in);
        let name = if targets.contains(&RGB) { "RGB" } else { "Green" };
        let row = blocked.by_label(name).unwrap();
        blocked.click(&row).key(Key::Delete, Modifiers::NONE).idle(2);
        let trash = blocked.by_label("Delete current channel").unwrap();
        blocked.click(&trash).idle(2);
        assert!(deleted(&events).is_empty(), "ambiguous, composite and unconfigured targets have no process delete");
        if !opted_in || targets.contains(&RGB) {
            blocked.drag(&row, trash.center() - row.center()).idle(3);
            assert!(deleted(&events).is_empty(), "this row also refuses a trash drop");
            context(&mut blocked, name);
            assert!(blocked.by_label("Delete Channel").is_none(), "this row's context menu keeps the default");
        }
    }
}

#[trial]
fn revoking_process_channel_delete_during_a_drag_blocks_the_drop() {
    let allow = Rc::new(Cell::new(true));
    let (mut fixture, events) = panel_with_permission(&[GREEN], Rc::clone(&allow));
    let row = fixture.by_label("Green").expect("the Green row").center();
    let trash = fixture.by_label("Delete current channel").expect("the trash button").center();
    fixture.frame(vec![pointer::moved(row)]);
    fixture.frame(vec![Event::PointerButton { pos: row, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    fixture.frame(vec![pointer::moved(row + Vec2::new(16.0, 0.0))]);
    fixture.frame(vec![pointer::moved(trash)]);
    allow.set(false);
    fixture.frame(Vec::new());
    fixture.frame(vec![Event::PointerButton { pos: trash, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    fixture.idle(3);
    assert!(deleted(&events).is_empty(), "the current row revokes delete before the drop");
}

/// A row the host refuses to delete takes neither a click on the trash button nor a drop on it; its neighbour still does.
#[trial]
fn a_refused_row_is_not_deleted_from_the_footer() {
    const INK: u8 = 4;
    const ALPHA: u8 = 5;
    for (target, refused) in [(INK, true), (INK, false), (ALPHA, true)] {
        let mut rows = [
            ChannelRow::new(INK, ChannelKind::Spot(craft_theme::Srgba::rgb(0.0, 1.0, 1.0)), "Cyan"),
            ChannelRow::new(ALPHA, ChannelKind::Alpha(Default::default()), "Alpha 1"),
        ];
        rows[0].refuse_footer_delete = refused;
        for row in &mut rows {
            row.targeted = row.key == target;
        }
        let expected = if target == INK && refused { vec![] } else { vec![target] };
        let events = Events::default();
        let reported = Rc::clone(&events);
        let mut fixture = Fixture::new(move |ui| {
            reported.borrow_mut().extend(ChannelsPanel::new(&rows).show(ui).events);
        });
        fixture.room(Vec2::new(900.0, 700.0)).idle(6);
        let trash = fixture.by_label("Delete current channel").expect("the trash button");
        fixture.click(&trash).idle(2);
        assert_eq!(deleted(&events), expected, "a click with {target} targeted, refused: {refused}");
        events.borrow_mut().clear();
        let row = fixture.by_label(if target == INK { "Cyan" } else { "Alpha 1" }).expect("the targeted row");
        fixture.drag(&row, trash.center() - row.center()).idle(3);
        assert_eq!(deleted(&events), expected, "a drop of {target}, refused: {refused}");
    }
}

/// The panel menu's Delete Channel acts on a targeted Quick Mask row only when the host takes it, as the footer's Delete
/// does, and on the alpha channel when that is the target (photocraft#28365).
#[trial]
fn the_panel_menu_deletes_the_targeted_quick_mask_when_the_host_allows_it() {
    const ALPHA: u8 = 3;
    const MASK: u8 = 4;
    for (target, opted_in, deletes) in
        [(MASK, false, None), (MASK, true, Some(MASK)), (ALPHA, true, Some(ALPHA)), (RGB, true, None), (GREEN, true, None)]
    {
        let rows = [
            (RGB, ChannelKind::Composite),
            (GREEN, ChannelKind::Color),
            (ALPHA, ChannelKind::Alpha(Default::default())),
            (MASK, ChannelKind::QuickMask(Default::default())),
        ]
        .map(|(key, kind)| {
            let mut row = ChannelRow::new(key, kind, "");
            row.targeted = key == target;
            row.quick_mask_footer = opted_in && key == MASK;
            row
        });
        let enabled = states(&rows).into_iter().any(|(command, state)| command == ChannelsCommands::Delete && state.is_enabled());
        assert_eq!(enabled, deletes.is_some(), "Delete Channel with row {target} targeted, opted in: {opted_in}");
        let key = match ChannelsCommands::Delete.event(&rows, Default::default()) {
            Some(ChannelsEvent::Command { key, .. }) => key,
            _ => None,
        };
        assert_eq!(key, deletes, "the row Delete Channel reports, opted in: {opted_in}");
    }
}

#[trial]
fn quick_mask_footer_only_switches_save_and_delete_when_the_host_allows_it() {
    const MASK: u8 = 3;
    for (opted_in, in_mask) in [(false, true), (true, false), (true, true)] {
        let mut row = if in_mask {
            ChannelRow::new(MASK, ChannelKind::QuickMask(Default::default()), "Quick Mask")
        } else {
            ChannelRow::new(RGB, ChannelKind::Composite, "RGB")
        };
        row.targeted = true;
        row.quick_mask_footer = opted_in;
        let events = Events::default();
        let reported = Rc::clone(&events);
        let mut fixture = Fixture::new(move |ui| {
            reported.borrow_mut().extend(ChannelsPanel::new(std::slice::from_ref(&row)).show(ui).events);
        });
        fixture.room(Vec2::new(900.0, 700.0)).idle(6);
        for label in ["Load channel as selection", "Save selection as channel", "Create new channel", "Delete current channel"] {
            let button = fixture.by_label(label).expect("the Channels footer contains all four buttons");
            fixture.click(&button).idle(2);
        }
        let buttons: Vec<_> = events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                ChannelsEvent::Footer { button, .. } => Some(*button),
                _ => None,
            })
            .collect();
        let tail = if opted_in && in_mask {
            [ChannelsFooterButton::New, ChannelsFooterButton::Delete]
        } else {
            [ChannelsFooterButton::SaveSelection, ChannelsFooterButton::New]
        };
        assert_eq!(buttons, [ChannelsFooterButton::LoadSelection, tail[0], tail[1]]);
        if opted_in && in_mask {
            assert_eq!(deleted(&events), [MASK]);
        }
    }
}

/// With Quick Mask targeted the focused list leaves Delete and Backspace to the app's Delete command; an alpha row takes
/// them and is deleted, and the composite takes them without a deletion (photocraft#28364).
#[trial]
fn the_focused_quick_mask_row_leaves_the_delete_keys_to_the_app() {
    const ALPHA: u8 = 3;
    const MASK: u8 = 4;
    for (target, app_runs, deletes) in [(MASK, 1, &[][..]), (ALPHA, 0, &[ALPHA][..]), (RGB, 0, &[][..])] {
        for key in [Key::Delete, Key::Backspace] {
            let rows = [
                (RGB, ChannelKind::Composite, "RGB"),
                (ALPHA, ChannelKind::Alpha(Default::default()), "Alpha 1"),
                (MASK, ChannelKind::QuickMask(Default::default()), "Quick Mask"),
            ]
            .map(|(key, kind, name)| {
                let mut row = ChannelRow::new(key, kind, name);
                row.targeted = key == target;
                row
            });
            let name = rows.iter().find(|row| row.targeted).map(|row| row.name.clone()).expect("a targeted row");
            let events = Events::default();
            let reported = Rc::clone(&events);
            let mut fixture = Fixture::new(move |ui| reported.borrow_mut().extend(ChannelsPanel::new(&rows).show(ui).events));
            fixture.command_state(EditCommands::Delete, CommandState::new());
            fixture.room(Vec2::new(900.0, 700.0)).idle(6);
            let row = fixture.by_label(&name).expect("the targeted row");
            fixture.click(&row).idle(2);
            assert!(fixture.focused_role().is_some(), "the click gives the list the keys");
            take_output(fixture.ctx());
            fixture.key(key, Modifiers::NONE).idle(2);
            let fired = take_output(fixture.ctx()).fired;
            let runs = fired.iter().filter(|fired| fired.command == EditCommands::Delete.into()).count();
            assert_eq!(runs, app_runs, "{key:?} on {name}: runs of the app's Delete");
            assert_eq!(deleted(&events), deletes, "{key:?} on {name}: channels the panel deletes");
        }
    }
}
