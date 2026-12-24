//! Roving grids: a group that hands Up and Down to its value members (`Roving::vertical_members`), and a group whose
//! rows are Tab entries of their own (`Roving::row_stops`).

use craft_behavior::{Input, NavMove, NavShape, Roving};
use craft_ui::runtime::focus::{FocusTarget, KeepKeys, KeyUse, request};
use craft_ui::testing::focus::{Group, Stop, intents_of, is_focused, key_release, named_id, register_group, register_stop, widget};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Frames, trial};
use egui::{Id, Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};

fn id(name: &str) -> Id {
    named_id(name)
}

/// A press of `key` with `modifiers` and its release, each in a frame of its own.
fn tap(frames: &mut Frames, key: Key, modifiers: Modifiers, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![key_press(key, modifiers)], &mut *show);
    frames.frame(vec![key_release(key, modifiers)], show);
}

/// A bound value control, as a slider declares its keys: it keeps all four arrows to step its value.
const VALUE: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows);

/// One grid of two value members in one row, on the arena root `grid`, and whether its group registers before its
/// members (a part group) or after them (a body group, which registers after `update`).
struct Grid {
    grid: &'static str,
    members: [&'static str; 2],
    roving: Roving,
    group_first: bool,
}

impl Grid {
    fn show(&self, ui: &mut Ui) {
        widget(ui, id(self.grid));
        let group = Group::new(id(self.grid), self.roving);
        if self.group_first {
            register_group(ui.ctx(), group);
        }
        for member in self.members {
            register_stop(ui.ctx(), Stop::new(id(member), VALUE).root(id(self.grid)).in_group(id(self.grid)));
        }
        if !self.group_first {
            register_group(ui.ctx(), group);
        }
    }
}

/// A value control in a group with `vertical_members` steps its value with Up and Down while Left and Right move the
/// focus to its neighbour, whether the group registers after its members or before them; a group without the option
/// leaves all four arrows to its member. Guards the shared key routing and egui filter: a wrong rule makes every grid
/// slider steal or lose arrows.
#[trial]
fn a_value_control_in_a_grid_turns_on_up_and_down_and_the_grid_roves_on_left_and_right() {
    let shape = NavShape::bounded_grid(2);
    let grids = [
        Grid { grid: "after", members: ["a0", "a1"], roving: Roving::new(shape).vertical_members(true), group_first: false },
        Grid { grid: "before", members: ["b0", "b1"], roving: Roving::new(shape).vertical_members(true), group_first: true },
        Grid { grid: "plain", members: ["c0", "c1"], roving: Roving::new(shape), group_first: false },
    ];
    // Each member's value, stepped by the Up and Down it reads, and the sideways moves it read.
    let values = RefCell::new(Vec::<(&'static str, i32)>::new());
    let sideways = RefCell::new(Vec::<&'static str>::new());
    let focused = Cell::new(None::<&'static str>);
    let mut show = |ui: &mut Ui| {
        focused.set(None);
        for grid in &grids {
            grid.show(ui);
            for member in grid.members {
                if is_focused(ui.ctx(), id(member)) {
                    focused.set(Some(member));
                }
                let mut intents = intents_of(ui.ctx(), Some(id(member)), false);
                while let Some((mv, _)) = intents.take_move() {
                    let step = match mv {
                        NavMove::Up => 1,
                        NavMove::Down => -1,
                        _ => {
                            sideways.borrow_mut().push(member);
                            continue;
                        }
                    };
                    let mut values = values.borrow_mut();
                    match values.iter_mut().find(|(name, _)| *name == member) {
                        Some((_, value)) => *value += step,
                        None => values.push((member, step)),
                    }
                }
            }
        }
    };
    let value_of = |member: &str| values.borrow().iter().find(|(name, _)| *name == member).map_or(0, |(_, value)| *value);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);

    for (first, second) in [("a0", "a1"), ("b0", "b1")] {
        request(&frames.ctx, FocusTarget::Id(id(first)));
        frames.idle(2, &mut show);
        assert_eq!(focused.get(), Some(first), "the request focuses the grid's first member");
        let before = value_of(first);
        tap(&mut frames, Key::ArrowUp, Modifiers::NONE, &mut show);
        let raised = value_of(first);
        assert!(raised > before, "Up reaches {first}'s value");
        tap(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
        assert!(value_of(first) < raised, "Down reaches {first}'s value");
        assert_eq!(focused.get(), Some(first), "Up and Down move no focus in the grid");
        tap(&mut frames, Key::ArrowRight, Modifiers::NONE, &mut show);
        assert_eq!(focused.get(), Some(second), "Right moves the focus to the neighbour");
        assert!(!sideways.borrow().contains(&first), "Right is the grid's, not {first}'s");
        let before = value_of(second);
        tap(&mut frames, Key::ArrowUp, Modifiers::NONE, &mut show);
        assert!(value_of(second) > before, "Up reaches the value of the member the focus moved to");
    }

    request(&frames.ctx, FocusTarget::Id(id("c0")));
    frames.idle(2, &mut show);
    assert_eq!(focused.get(), Some("c0"));
    tap(&mut frames, Key::ArrowRight, Modifiers::NONE, &mut show);
    assert_eq!(focused.get(), Some("c0"), "a group without the option leaves Right to its member and moves no focus");
    assert!(sideways.borrow().contains(&"c0"), "Right reaches the member of a group without the option");
}

/// Rows of two grids between each other, `c` over `s` in each channel: the controls of every row, and its steps, of which
/// the middle row has one. Tab goes through them in document order, one entry a row, and back to the member a row was left
/// at; Up and Down go to the same place in the row of the same grid, or to the end of a shorter one. Guards the order of
/// the entries and the row count of uneven rows: a grid listed as a whole, or cells counted by index, lands elsewhere.
#[trial]
fn rows_of_two_grids_take_turns_under_tab_and_keep_to_their_own_grid_under_the_arrows() {
    const ROWS: [(&str, &[&str]); 6] = [
        ("controls0", &["c00", "c01"]),
        ("steps0", &["s00", "s01", "s02"]),
        ("controls1", &["c10", "c11"]),
        ("steps1", &["s10"]),
        ("controls2", &["c20", "c21"]),
        ("steps2", &["s20", "s21", "s22"]),
    ];
    let focused = Cell::new(None::<&'static str>);
    let mut show = |ui: &mut Ui| {
        focused.set(None);
        for (row, members) in ROWS {
            widget(ui, id(row));
            for member in members {
                register_stop(ui.ctx(), Stop::new(id(member), KeyUse::of(Input::Pointer)).root(id(row)).in_group(id(row)));
                if is_focused(ui.ctx(), id(member)) {
                    focused.set(Some(member));
                }
            }
            let grid = if row.starts_with('c') { "controls" } else { "steps" };
            register_group(ui.ctx(), Group::new(id(row), Roving::new(NavShape::Flat).grid_row(grid)));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let mut press = |key: Key, modifiers: Modifiers| {
        tap(&mut frames, key, modifiers, &mut show);
        focused.get()
    };
    for first in ["c00", "s00", "c10", "s10", "c20", "s20"] {
        assert_eq!(press(Key::Tab, Modifiers::NONE), Some(first), "Tab goes through the rows in document order");
    }
    press(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(press(Key::ArrowRight, Modifiers::NONE), Some("s22"));
    assert_eq!(press(Key::ArrowDown, Modifiers::NONE), Some("s22"), "the last row keeps the focus");
    assert_eq!(press(Key::ArrowUp, Modifiers::NONE), Some("s10"), "Up enters the shorter row of the same grid at its end");
    assert_eq!(press(Key::ArrowUp, Modifiers::NONE), Some("s00"), "the row after a shorter one keeps its places");
    assert_eq!(press(Key::ArrowRight, Modifiers::NONE), Some("s01"));
    assert_eq!(press(Key::Tab, Modifiers::SHIFT), Some("c00"), "Shift+Tab goes to the row before, of the other grid");
    press(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(press(Key::ArrowDown, Modifiers::NONE), Some("c11"), "Down goes to the same control of the next row");
    assert_eq!(press(Key::Tab, Modifiers::SHIFT), Some("s01"), "a row is entered where it was left");
}

/// Stops around a grid of two rows of two members, `r0 r1` over `r2 r3`, with or without `row_stops`.
fn row_grid(ui: &mut Ui, rows: bool, focused: &Cell<Option<&'static str>>) {
    let control = |ui: &mut Ui, name: &str| {
        widget(ui, id(name));
        register_stop(ui.ctx(), Stop::new(id(name), KeyUse::of(Input::Pointer)));
    };
    control(ui, "first");
    widget(ui, id("grid"));
    for member in ["r0", "r1", "r2", "r3"] {
        register_stop(ui.ctx(), Stop::new(id(member), KeyUse::of(Input::Pointer)).root(id("grid")).in_group(id("grid")));
    }
    register_group(ui.ctx(), Group::new(id("grid"), Roving::new(NavShape::bounded_grid(2)).row_stops(rows)));
    control(ui, "last");
    focused.set(["first", "r0", "r1", "r2", "r3", "last"].into_iter().find(|name| is_focused(ui.ctx(), id(name))));
}

/// In a grid with `row_stops` each row is one Tab entry: Tab leaves the row, Shift+Tab enters the row before at the
/// member it last held the focus at, and the arrows still cross rows. A grid without the option stays one entry. Guards
/// the per-row record: a wrong row, a record of the wrong group or none at all lands Tab on another member.
#[trial]
fn each_row_of_a_row_stop_grid_is_one_tab_entry_and_comes_back_to_its_cell() {
    let focused = Cell::new(None::<&'static str>);
    let mut show = |ui: &mut Ui| row_grid(ui, true, &focused);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let mut press = |key: Key, modifiers: Modifiers| {
        tap(&mut frames, key, modifiers, &mut show);
        focused.get()
    };
    assert_eq!(press(Key::Tab, Modifiers::NONE), Some("first"));
    assert_eq!(press(Key::Tab, Modifiers::NONE), Some("r0"), "Tab enters the first row at its first member");
    assert_eq!(press(Key::ArrowRight, Modifiers::NONE), Some("r1"), "Right moves along the row");
    assert_eq!(press(Key::Tab, Modifiers::NONE), Some("r2"), "Tab leaves the row for the next one, at its first member");
    assert_eq!(press(Key::ArrowRight, Modifiers::NONE), Some("r3"));
    assert_eq!(press(Key::Tab, Modifiers::NONE), Some("last"), "Tab from the last row leaves the grid");
    assert_eq!(press(Key::Tab, Modifiers::SHIFT), Some("r3"), "Shift+Tab enters the last row where it was left");
    assert_eq!(press(Key::Tab, Modifiers::SHIFT), Some("r1"), "Shift+Tab enters the row before at its last focused member");
    assert_eq!(press(Key::ArrowDown, Modifiers::NONE), Some("r3"), "Down crosses into the next row");
    assert_eq!(press(Key::ArrowLeft, Modifiers::NONE), Some("r2"));
    assert_eq!(press(Key::Tab, Modifiers::SHIFT), Some("r1"), "the row the arrows left keeps its last focused member");

    // Without the option the grid is one Tab entry: Tab from its member leaves it.
    let focused = Cell::new(None::<&'static str>);
    let mut show = |ui: &mut Ui| row_grid(ui, false, &focused);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let mut press = |key: Key, modifiers: Modifiers| {
        tap(&mut frames, key, modifiers, &mut show);
        focused.get()
    };
    assert_eq!(press(Key::Tab, Modifiers::NONE), Some("first"));
    assert_eq!(press(Key::Tab, Modifiers::NONE), Some("r0"));
    assert_eq!(press(Key::ArrowDown, Modifiers::NONE), Some("r2"));
    assert_eq!(press(Key::Tab, Modifiers::NONE), Some("last"), "a grid without row stops is one Tab entry");
}
