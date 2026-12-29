//! The header row and the toggle column: a header drag resizes or moves a column, and a keyed slice reports toggles by key.

use super::kit::{Count, Dismissed, Row};
use super::table::Table;
use craft_behavior::{CanvasTransform, ColumnKey, ColumnWidth, ItemSource, keyed};
use craft_ui::contract::{
    CollectionEvent, CollectionProps, CollectionResponse, ColumnEvent, ColumnKind, ColumnSpec, Props as _, ShowCollection as _, ToggleColumn,
};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::drag::{self, DropMark};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;

const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const VIEW: Vec2 = Vec2::new(400.0, 240.0);
const COL: f32 = 100.0;
const NAME: ColumnKey = ColumnKey::new("name");
const SIZE: ColumnKey = ColumnKey::new("size");
const DATE: ColumnKey = ColumnKey::new("date");
const MUTE: ColumnKey = ColumnKey::new("mute");

/// What a collection reported and where its rows were.
#[derive(Default)]
struct Scene {
    events: RefCell<Vec<CollectionEvent<usize, Dismissed>>>,
    rows: RefCell<Vec<(usize, Rect)>>,
}

impl Scene {
    fn take(&self, out: CollectionResponse<usize, Dismissed>) {
        self.events.borrow_mut().extend(out.events);
    }

    fn note(&self, key: usize, rect: Rect) {
        let mut rows = self.rows.borrow_mut();
        rows.retain(|(held, _)| *held != key);
        rows.push((key, rect));
    }

    fn row(&self, key: usize) -> Rect {
        self.rows.borrow().iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect).expect("the row was shown")
    }

    /// The centre of header cell `at`, `width` wide columns from the left edge.
    fn header_cell(&self, at: usize, widths: &[f32]) -> Pos2 {
        let top = self.row(0).min.y;
        let before: f32 = widths[..at].iter().sum();
        Pos2::new(ORIGIN.x + before + widths[at] / 2.0, (ORIGIN.y + top) / 2.0)
    }

    fn columns(&self) -> Vec<ColumnEvent> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| if let CollectionEvent::Column(column) = event { Some(column.clone()) } else { None })
            .collect()
    }

    fn sorts(&self) -> Vec<(ColumnKey, bool)> {
        self.columns()
            .into_iter()
            .filter_map(|event| if let ColumnEvent::Sort { key, descending, .. } = event { Some((key, descending)) } else { None })
            .collect()
    }

    fn moves(&self) -> Vec<(ColumnKey, usize)> {
        self.columns().into_iter().filter_map(|event| if let ColumnEvent::Moved { key, to, .. } = event { Some((key, to)) } else { None }).collect()
    }

    fn widths(&self) -> Vec<f32> {
        self.columns().into_iter().filter_map(|event| if let ColumnEvent::Resized { width, .. } = event { Some(width) } else { None }).collect()
    }

    fn toggles(&self) -> Vec<(usize, bool)> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| {
                if let CollectionEvent::Toggle(edit) = event {
                    edit.value()
                        .filter(|_| matches!(edit, craft_behavior::EditEvent::Set { .. } | craft_behavior::EditEvent::Commit { .. }))
                        .map(|toggle| (toggle.key, toggle.on))
                } else {
                    None
                }
            })
            .collect()
    }
}

fn show_table(ui: &mut Ui, props: CollectionProps, source: &dyn ItemSource<usize>, scene: &Scene) {
    in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
        let out = Table::new(props).id_salt("table").show_items(ui, source, &mut |key, cx| {
            scene.note(*key, cx.rect);
            Row::new()
        });
        scene.take(out);
    });
}

fn name_column(width: f32) -> ColumnSpec {
    ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(width)).sortable().resizable().movable()
}

fn file_columns(width: f32) -> CollectionProps {
    CollectionProps::new().columns(vec![
        name_column(width),
        ColumnSpec::new(SIZE, "Size", ColumnWidth::Fixed(COL)).sortable(),
        ColumnSpec::new(DATE, "Date", ColumnWidth::Fixed(COL)).movable(),
    ])
}

/// Dragging a header's edge resizes a column the app owns the width of; dragging the header marks the gap on the side
/// of the column centre the pointer is on, and the release moves the column into that gap.
#[trial]
fn a_header_drag_resizes_and_moves_a_column() {
    let (scene, source) = (Scene::default(), Count(4));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let width = scene.widths().last().copied().unwrap_or(COL);
        show_table(ui, file_columns(width), &source, &scene);
    };
    frames.idle(3, &mut show);
    let edge = scene.header_cell(0, &[COL]) + Vec2::new(COL / 2.0 - 1.0, 0.0);
    pointer::drag(&mut frames, edge, Vec2::new(30.0, 0.0), &mut show);
    let width = scene.widths().last().copied().expect("the edge drag reports the new width");
    assert!(width > COL, "the column grew: {width}");
    assert!(scene.moves().is_empty() && scene.sorts().is_empty(), "a resize moves nothing and sorts nothing");

    let widths = [width, COL, COL];
    let from = scene.header_cell(0, &widths);
    let past_second = scene.header_cell(1, &widths) + Vec2::new(COL / 4.0, 0.0);
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![pointer::moved(from + (past_second - from) * (step as f32 / 4.0))], &mut show);
    }
    frames.idle(1, &mut show);
    let gap = ORIGIN.x + width + COL;
    assert!(
        matches!(drag::mark(&frames.ctx), Some(DropMark::Line { from, to, .. }) if from.x == gap && to.x == gap),
        "the drop line stands at the second column's far edge: {:?}",
        drag::mark(&frames.ctx)
    );
    assert!(scene.moves().is_empty(), "nothing moves before the release");
    frames.frame(vec![pointer::release(past_second)], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(scene.moves(), vec![(NAME, 1)]);
    assert!(scene.sorts().is_empty(), "a drag is not a click");
}

/// A slice shown with `keyed(..).with_toggled(..)` after its first item was removed: the toggle cells show the rows'
/// own state, and presses and sweeps report the rows' keys, not their positions.
#[trial]
fn a_keyed_slice_reports_toggle_presses_and_sweeps_by_key() {
    let mut rows: Vec<(usize, bool)> = vec![(10, false), (11, false), (12, false), (13, true)];
    rows.remove(0);
    let props = || {
        CollectionProps::new().columns(vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
            ColumnSpec::new(MUTE, "Mute", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
        ])
    };
    for press in [false, true] {
        let scene = Scene::default();
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let source = keyed(&rows, |row| row.0).with_toggled(|row, column| *column == MUTE && row.1);
            show_table(ui, props(), &source, &scene);
        };
        frames.idle(3, &mut show);
        let cell = |key: usize| Pos2::new(ORIGIN.x + COL * 1.5, scene.row(key).center().y);
        if press {
            pointer::click(&mut frames, cell(13), &mut show);
            assert_eq!(scene.toggles(), vec![(13, false)], "the cell shows the row's own state, so a press turns it off");
        } else {
            pointer::drag(&mut frames, cell(11), cell(12) - cell(11), &mut show);
            assert_eq!(scene.toggles(), vec![(11, true), (12, true)], "the sweep reports the rows' keys");
        }
    }
}

#[trial]
fn a_collection_sweep_follows_each_move_in_the_same_frame() {
    let scene = Scene::default();
    let mut frames = Frames::new();
    let rows = [0, 1, 2];
    let mut show = |ui: &mut Ui| {
        let props = CollectionProps::new().columns(vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
            ColumnSpec::new(MUTE, "Mute", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
        ]);
        show_table(ui, props, &keyed(&rows, |row| *row), &scene);
    };
    frames.idle(3, &mut show);
    let cell = |row| Pos2::new(ORIGIN.x + COL * 1.5, scene.row(row).center().y);
    let (first, last) = (cell(0), cell(2));
    let outside_column = Vec2::new(-COL, 0.0);
    frames.frame(vec![pointer::moved(first)], &mut show);
    frames.frame(vec![pointer::press(first)], &mut show);
    frames.frame(vec![pointer::moved(first + outside_column), pointer::moved(last + outside_column), pointer::moved(last)], &mut show);
    frames.frame(vec![pointer::release(last)], &mut show);
    assert_eq!(scene.toggles(), vec![(0, true), (2, true)]);
}

/// The toggle column of the sweep trials, beside a name column.
fn sweep_columns() -> CollectionProps {
    CollectionProps::new().columns(vec![
        ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
        ColumnSpec::new(MUTE, "Mute", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
    ])
}

/// A sweep whose pointer jumps from one row's cell to a row two below between frames, with no move over the row
/// between, still flips that row: the sweep follows the travel from frame to frame, not only the cells it was seen in.
#[trial]
fn a_sweep_that_jumps_past_a_row_between_frames_flips_it() {
    let scene = Scene::default();
    let mut frames = Frames::new();
    let rows = [0, 1, 2];
    let mut show = |ui: &mut Ui| show_table(ui, sweep_columns(), &keyed(&rows, |row| *row), &scene);
    frames.idle(3, &mut show);
    let cell = |row| Pos2::new(ORIGIN.x + COL * 1.5, scene.row(row).center().y);
    let (first, last) = (cell(0), cell(2));
    frames.frame(vec![pointer::moved(first)], &mut show);
    frames.frame(vec![pointer::press(first)], &mut show);
    frames.frame(vec![pointer::moved(last)], &mut show);
    frames.frame(vec![pointer::release(last)], &mut show);
    let flipped: Vec<usize> = scene.toggles().into_iter().map(|(key, _)| key).collect();
    assert!(flipped.contains(&1), "the row the pointer jumped past flips with the rows at both ends: {flipped:?}");
    assert!(flipped.contains(&0) && flipped.contains(&2), "the sweep flips the rows it starts and ends on: {flipped:?}");
}

/// A secondary press and release on a toggle cell flips nothing: only the primary button presses or sweeps a toggle.
#[trial]
fn a_secondary_press_on_a_toggle_cell_flips_nothing() {
    let scene = Scene::default();
    let mut frames = Frames::new();
    let rows = [0, 1, 2];
    let mut show = |ui: &mut Ui| show_table(ui, sweep_columns(), &keyed(&rows, |row| *row), &scene);
    frames.idle(3, &mut show);
    let cell = Pos2::new(ORIGIN.x + COL * 1.5, scene.row(1).center().y);
    frames.frame(vec![pointer::moved(cell)], &mut show);
    frames.frame(vec![pointer::secondary(cell, true)], &mut show);
    frames.frame(vec![pointer::secondary(cell, false)], &mut show);
    frames.idle(1, &mut show);
    assert!(scene.toggles().is_empty(), "a secondary press reports no toggle: {:?}", scene.toggles());
    // The same cell under the primary button does flip, so the cell is one a press reaches. Past the double-click time,
    // so the click is one of its own.
    frames.advance(1.0);
    pointer::click(&mut frames, cell, &mut show);
    assert_eq!(scene.toggles(), vec![(1, true)], "a primary click on the same cell flips it");
}

#[trial]
fn a_sweep_uses_the_transformed_collection_body() {
    let scene = Scene::default();
    let mut frames = Frames::new();
    let scale = 0.75;
    let offset = Vec2::new(18.0, 7.0);
    let rows = [0, 1, 2];
    let mut show = |ui: &mut Ui| {
        let props = CollectionProps::new()
            .columns(vec![ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)), ColumnSpec::toggle(MUTE, "Mute", ToggleColumn::sweepable())]);
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let source = keyed(&rows, |row| *row);
            let out = Table::new(props).id_salt("zoomed").transformed(CanvasTransform::new(scale, offset)).show_items(ui, &source, &mut |key, cx| {
                scene.note(*key, cx.rect);
                Row::new()
            });
            scene.take(out);
        });
    };
    frames.idle(3, &mut show);
    let origin = scene.row(0).min;
    let cell = |row| {
        let local = Pos2::new(ORIGIN.x + COL + 10.0, scene.row(row).center().y);
        origin + (local - origin) * scale + offset
    };
    pointer::drag(&mut frames, cell(0), cell(2) - cell(0), &mut show);
    assert_eq!(scene.toggles(), vec![(0, true), (1, true), (2, true)]);
}

/// A toggle column's key flips that column on every selected row as one gesture, while Space keeps flipping the first
/// toggle column.
#[trial]
fn a_toggle_column_key_flips_the_column_on_the_selected_rows() {
    const SOLO: ColumnKey = ColumnKey::new("solo");
    let rows: Vec<(usize, bool)> = vec![(10, false), (11, false), (12, false)];
    let props = || {
        CollectionProps::new().select(craft_ui::contract::SelectMode::Multi).space(craft_ui::contract::SpaceAction::ToggleCell).columns(vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
            ColumnSpec::new(SOLO, "Solo", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
            ColumnSpec::new(MUTE, "Mute", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(
                ToggleColumn::sweepable().key(craft_keymap::Chord::new(craft_keymap::Mods::SHIFT, craft_keymap::Key::Space)),
            )),
        ])
    };
    let scene = Scene::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let source = keyed(&rows, |row| row.0).with_toggled(|row, column| *column == MUTE && row.1);
        show_table(ui, props(), &source, &scene);
    };
    frames.idle(3, &mut show);
    let name = |key: usize| Pos2::new(ORIGIN.x + COL / 2.0, scene.row(key).center().y);
    pointer::click(&mut frames, name(11), &mut show);
    let mut press = |key: Key, mods: Modifiers| {
        frames.frame(vec![input::key_press(key, mods)], &mut show);
        frames.frame(vec![craft_ui::testing::focus::key_release(key, mods)], &mut show);
    };
    press(Key::ArrowDown, Modifiers::SHIFT);
    scene.events.borrow_mut().clear();
    press(Key::Space, Modifiers::SHIFT);
    let columns = |scene: &Scene| -> Vec<(usize, ColumnKey)> {
        scene
            .events
            .borrow()
            .iter()
            .filter_map(
                |event| if let CollectionEvent::Toggle(edit) = event { edit.value().map(|toggle| (toggle.key, toggle.column.clone())) } else { None },
            )
            .collect()
    };
    let mut flipped = columns(&scene);
    flipped.sort_unstable_by_key(|(key, _)| *key);
    flipped.dedup();
    assert_eq!(flipped, vec![(11, MUTE), (12, MUTE)], "Shift+Space flips Mute on both selected rows");
    scene.events.borrow_mut().clear();
    press(Key::Space, Modifiers::NONE);
    assert!(columns(&scene).iter().all(|(_, column)| *column == SOLO) && !columns(&scene).is_empty(), "Space flips the first toggle column");
}

/// A toggle cell tells assistive technology its key by the active layout's name, also after a switch.
#[trial]
fn a_toggle_cells_shortcut_follows_the_layout() {
    let rows: Vec<(usize, bool)> = vec![(10, false)];
    let props = || {
        CollectionProps::new().columns(vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
            ColumnSpec::new(MUTE, "Mute", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(
                ToggleColumn::sweepable().key(craft_keymap::Chord::new(craft_keymap::Mods::SHIFT, craft_keymap::Key::OpenBracket)),
            )),
        ])
    };
    let scene = Scene::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let source = keyed(&rows, |row| row.0).with_toggled(|row, column| *column == MUTE && row.1);
        show_table(ui, props(), &source, &scene);
    };
    for typed in ['ü', 'ğ'] {
        let layout = egui::KeyboardLayout::new([(Key::OpenBracket, Some(typed), None)]);
        frames.ctx.set_keyboard_layout(Some(layout));
        frames.idle(3, &mut show);
        let name = typed.to_uppercase().to_string();
        let tree = frames.tree();
        let shortcuts: Vec<Option<&str>> = tree.with_role(Role::SWITCH).into_iter().map(|cell| tree.shortcut_of(cell)).collect();
        assert_eq!(shortcuts, [Some(format!("Shift+{name}").as_str())]);
    }
}

/// The repeats of a held key as the platforms send them: marked, or as presses with no release between them.
fn repeats(key: Key, mods: Modifiers) -> [(&'static str, egui::Event); 2] {
    [("marked", input::key_repeat(key, mods)), ("unmarked", input::key_press(key, mods))]
}

/// Holds `key` down: its press, one repeat in a frame of its own and two in one frame, with no release.
fn hold(frames: &mut Frames, key: Key, mods: Modifiers, repeat: &egui::Event, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![input::key_press(key, mods)], &mut *show);
    frames.frame(vec![repeat.clone()], &mut *show);
    frames.frame(vec![repeat.clone(), repeat.clone()], &mut *show);
}

/// A toggle column's key and a Space that toggles the lead's cell flip once however long they are held, and flip again at
/// the next press.
#[trial]
fn a_held_toggle_key_flips_its_column_once() {
    let rows: Vec<(usize, bool)> = vec![(10, false), (11, false)];
    let props = || {
        CollectionProps::new().select(craft_ui::contract::SelectMode::Multi).space(craft_ui::contract::SpaceAction::ToggleCell).columns(vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(COL)),
            ColumnSpec::new(MUTE, "Mute", ColumnWidth::Fixed(COL))
                .kind(ColumnKind::Toggle(ToggleColumn::sweepable().key(craft_keymap::Chord::new(craft_keymap::Mods::ALT, craft_keymap::Key::L)))),
        ])
    };
    for (key, mods) in [(Key::L, Modifiers::ALT), (Key::Space, Modifiers::NONE)] {
        for (how, repeat) in repeats(key, mods) {
            let scene = Scene::default();
            let mut frames = Frames::new();
            let mut show = |ui: &mut Ui| {
                let source = keyed(&rows, |row| row.0).with_toggled(|row, column| *column == MUTE && row.1);
                show_table(ui, props(), &source, &scene);
            };
            frames.idle(3, &mut show);
            pointer::click(&mut frames, Pos2::new(ORIGIN.x + COL / 2.0, scene.row(11).center().y), &mut show);
            scene.events.borrow_mut().clear();
            hold(&mut frames, key, mods, &repeat, &mut show);
            assert_eq!(scene.toggles(), [(11, true)], "{key:?} held with {how} repeats flips the cell once");
            frames.frame(vec![craft_ui::testing::focus::key_release(key, mods)], &mut show);
            frames.frame(vec![input::key_press(key, mods)], &mut show);
            assert_eq!(scene.toggles(), [(11, true), (11, true)], "the next press of {key:?} flips the cell again");
        }
    }
}

/// Enter on a sortable header sorts once however long it is held, so the order does not flip back, and sorts again at the
/// next press.
#[trial]
fn a_held_enter_on_a_header_sorts_once() {
    for (how, repeat) in repeats(Key::Enter, Modifiers::NONE) {
        let scene = Scene::default();
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| show_table(ui, file_columns(COL), &Count(4), &scene);
        frames.idle(3, &mut show);
        // Tab enters the rows and Shift+Tab goes back to the header row, on its first column.
        for mods in [Modifiers::NONE, Modifiers::SHIFT] {
            frames.frame(vec![input::key_press(Key::Tab, mods)], &mut show);
            frames.frame(vec![craft_ui::testing::focus::key_release(Key::Tab, mods)], &mut show);
        }
        frames.idle(2, &mut show);
        scene.events.borrow_mut().clear();
        hold(&mut frames, Key::Enter, Modifiers::NONE, &repeat, &mut show);
        assert_eq!(scene.sorts(), [(NAME, false)], "Enter held with {how} repeats sorts once");
        frames.frame(vec![craft_ui::testing::focus::key_release(Key::Enter, Modifiers::NONE)], &mut show);
        frames.frame(vec![input::key_press(Key::Enter, Modifiers::NONE)], &mut show);
        assert_eq!(scene.sorts().len(), 2, "the next press of Enter sorts again");
    }
}

/// Four rows, the third a sub-row of the second (`ItemSource::sub_row`) without indent.
struct WithSubRow;

impl craft_behavior::DisplayOrder<usize> for WithSubRow {
    fn len(&self) -> usize {
        4
    }

    fn key(&self, at: usize) -> usize {
        at
    }
}

impl ItemSource<usize> for WithSubRow {
    fn sub_row(&self, at: usize) -> Option<usize> {
        (at == 2).then_some(0)
    }
}

/// A step of the trial: what it does with the frames, the scene and the table's `show`.
type Act<'a> = dyn Fn(&mut Frames, &Scene, &mut dyn FnMut(&mut Ui)) + 'a;

/// A sub-row's toggle cell lies at the start of its content: a press there flips it, a press in its empty toggle
/// column does nothing, and a sweep down the column passes it by.
#[trial]
fn a_sub_rows_toggle_takes_presses_at_the_start_of_its_content() {
    let props = || {
        CollectionProps::new().columns(vec![
            ColumnSpec::new(MUTE, "Mute", ColumnWidth::Fixed(COL)).kind(ColumnKind::Toggle(ToggleColumn::sweepable())),
            ColumnSpec::new(NAME, "Name", ColumnWidth::Fixed(2.0 * COL)),
        ])
    };
    let run = |act: &Act<'_>| {
        let scene = Scene::default();
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| show_table(ui, props(), &WithSubRow, &scene);
        frames.idle(3, &mut show);
        act(&mut frames, &scene, &mut show);
        scene.toggles()
    };
    let column = |scene: &Scene, key: usize| Pos2::new(ORIGIN.x + COL / 2.0, scene.row(key).center().y);
    let placed = |scene: &Scene, key: usize| Pos2::new(ORIGIN.x + COL * 1.5, scene.row(key).center().y);
    let flipped = run(&|frames, scene, mut show| pointer::click(frames, column(scene, 2), &mut show));
    assert!(flipped.is_empty(), "the sub-row's own toggle column is empty: {flipped:?}");
    let flipped = run(&|frames, scene, mut show| pointer::click(frames, placed(scene, 2), &mut show));
    assert_eq!(flipped, vec![(2, true)], "a press on the placed cell flips it");
    let flipped = run(&|frames, scene, mut show| pointer::drag(frames, column(scene, 0), column(scene, 3) - column(scene, 0), &mut show));
    assert_eq!(flipped, vec![(0, true), (1, true), (3, true)], "the sweep down the column passes the sub-row by");
}
