//! The grid's keys and pointer gestures: the in-cell editor modes, cell navigation the collection does not do,
//! header selection, edge resizing, the fill handle and the range border.

use std::collections::VecDeque;
use std::sync::Arc;

use craft_behavior::{
    CancelReason, EditEvent, EditorInput, GestureId, Intent, ItemLayout as _, Mixed, MoveMods, NavMove, PointerButton, PressCancel, PressPhase,
    PressState,
};
use craft_keymap::{Chord, Key, Mods};
use craft_ui::contract::{Cx, Focus as _, Pointer as _, Remember as _};
use craft_ui::runtime::commands::{ClipContent, Commands as _};
use craft_ui::runtime::pending::Pending;
use egui::{Pos2, Rect};

use super::editor::{EditState, Mode};
use super::paint::{BORDER, COLUMN, COLUMN_EDGE, CORNER, FILL, ROW, ROW_EDGE};
use super::{
    CellAdvance, CellAt, CellDirection, CellEdit, CellGrid, CellGridWords, CellRange, CellSelection, CellSpace, GridEdit, GridMenuTarget, Positions,
    edges,
};

/// The arrows with the direction each takes in a left-to-right sheet.
const ARROWS: [(Key, CellDirection); 4] =
    [(Key::Up, CellDirection::Up), (Key::Down, CellDirection::Down), (Key::Left, CellDirection::Left), (Key::Right, CellDirection::Right)];

/// Enter and Tab (Shift: back) advance the active cell.
const ADVANCES: [(Chord, CellAdvance, bool); 4] = [
    (Chord::plain(Key::Enter), CellAdvance::Enter, false),
    (Chord::new(Mods::SHIFT, Key::Enter), CellAdvance::Enter, true),
    (Chord::plain(Key::Tab), CellAdvance::Tab, false),
    (Chord::new(Mods::SHIFT, Key::Tab), CellAdvance::Tab, true),
];

/// The modifiers `cmd` and `shift` name.
const fn mods(cmd: bool, shift: bool) -> Mods {
    Mods { cmd, ctrl: false, alt: false, shift }
}

const ESCAPE: Chord = Chord::plain(Key::Escape);
const F2: Chord = Chord::plain(Key::F2);
/// Alt+Enter and Ctrl+Enter (the Control key on macOS) open the active cell's editor as F2 does (Excel).
const EDIT_KEYS: [Chord; 2] = [Chord::new(Mods::ALT, Key::Enter), Chord::new(Mods::CTRL, Key::Enter)];
const HOME: Chord = Chord::plain(Key::Home);
const CMD_HOME: Chord = Chord::new(Mods::CMD, Key::Home);
const END: Chord = Chord::plain(Key::End);
const CMD_END: Chord = Chord::new(Mods::CMD, Key::End);
const NEXT_SHEET: Chord = Chord::new(Mods::CMD, Key::PageDown);
const PREVIOUS_SHEET: Chord = Chord::new(Mods::CMD, Key::PageUp);
const COLUMN_KEY: Chord = Chord::new(Mods::CMD, Key::Space);
const ROW_KEY: Chord = Chord::new(Mods::SHIFT, Key::Space);

/// The ranges a drag previews, read by the paint.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Preview {
    fill: Option<CellRange<u32>>,
    moving: Option<CellRange<u32>>,
}

impl Preview {
    pub(super) fn range(&self) -> Option<CellRange<u32>> {
        self.fill.clone().or_else(|| self.moving.clone())
    }
}

/// The gesture a drag on one of the grid's parts runs.
#[derive(Clone, Debug, PartialEq)]
enum Grab {
    /// Selecting whole columns (`rows` false) or rows from `anchor`; `extend` when the drag moves the current range's
    /// far edge (after Shift or Cmd) instead of replacing the selection.
    Lines { rows: bool, anchor: u32, extend: bool },
    /// Resizing the line `line` of a column (`rows` false) or row axis from `from` points at 100 %.
    Resize { rows: bool, line: u32, from: f32, id: GestureId, last: f32 },
    /// Growing `source` by the fill handle; `menu` for a secondary drag.
    Fill { source: CellRange<u32>, last: CellRange<u32>, menu: bool, id: GestureId },
    /// Moving `source` by its border, grabbed `offset` (rows, columns) from its top-left cell.
    Move { source: CellRange<u32>, offset: (i64, i64), last: CellAt<u32>, id: GestureId },
}

impl Grab {
    /// The edit that cancels the gesture and names the value it started with. `None` for a drag over headers, which
    /// reports no edit.
    fn canceled(self, reason: CancelReason) -> Option<GridEdit> {
        match self {
            Self::Resize { rows: true, line, id, from, .. } => {
                Some(GridEdit::ResizeRow { row: line, height: EditEvent::cancel(id, reason, Some(Mixed::Same(from))) })
            }
            Self::Resize { line, id, from, .. } => {
                Some(GridEdit::ResizeColumn { column: line, width: EditEvent::cancel(id, reason, Some(Mixed::Same(from))) })
            }
            Self::Fill { source, id, .. } => Some(GridEdit::Fill { range: EditEvent::cancel(id, reason, Some(Mixed::Same(source))) }),
            Self::Move { source, id, .. } => {
                let (top, _, left, _) = edges(&source);
                Some(GridEdit::MoveCells { to: EditEvent::cancel(id, reason, Some(Mixed::Same(CellAt::new(top, left)))) })
            }
            Self::Lines { .. } => None,
        }
    }
}

/// The range the fill handle grows `source` to when dragged to `target`: along the axis the pointer overshoots most.
fn fill_range(source: &CellRange<u32>, target: CellAt<u32>) -> CellRange<u32> {
    let (top, bottom, left, right) = edges(source);
    let beyond = |value: u32, low: u32, high: u32| if value > high { value - high } else { low.saturating_sub(value) };
    let (rows, columns) = (beyond(target.row, top, bottom), beyond(target.column, left, right));
    if rows == 0 && columns == 0 {
        return source.clone();
    }
    if rows >= columns {
        let (first, last) = if target.row > bottom { (top, target.row) } else { (target.row, bottom) };
        CellRange::cells(CellAt::new(first, left), CellAt::new(last, right))
    } else {
        let (first, last) = if target.column > right { (left, target.column) } else { (target.column, right) };
        CellRange::cells(CellAt::new(top, first), CellAt::new(bottom, last))
    }
}

/// One arrow press and the state it runs in.
struct ArrowStep {
    direction: CellDirection,
    shift: bool,
    jump: bool,
    armed: bool,
    rtl: bool,
}

/// The grid's claimed keys that were pressed in a pass.
struct ClaimedKeys {
    escape: bool,
    advance: Option<(CellAdvance, bool)>,
    /// F2, Alt+Enter or Ctrl+Enter.
    f2: bool,
    /// Each arrow: its direction, whether Shift was held and whether Cmd was held.
    arrows: Vec<(CellDirection, bool, bool)>,
    home: bool,
    end: bool,
    ready: ReadyKeys,
}

/// The claimed keys that move the selection by sheet, column or row in Ready mode.
#[derive(Clone, Copy)]
struct ReadyKeys {
    cmd_home: bool,
    cmd_end: bool,
    next_sheet: bool,
    previous_sheet: bool,
    column_key: bool,
    row_key: bool,
}

impl ClaimedKeys {
    fn take(cx: &mut Cx<'_, CellGrid<'_>>) -> Self {
        let escape = cx.take_claimed(ESCAPE);
        let advance = ADVANCES.iter().find_map(|&(chord, along, back)| cx.take_claimed(chord).then_some((along, back)));
        let f2 = cx.take_claimed(F2);
        let edit_key = EDIT_KEYS.iter().filter(|&&chord| cx.take_claimed(chord)).count() > 0;
        let mut arrows = Vec::new();
        for shift in [false, true] {
            for (key, direction) in ARROWS {
                if cx.take_claimed(Chord::new(mods(false, shift), key)) {
                    arrows.push((direction, shift, false));
                }
                if cx.take_claimed(Chord::new(mods(true, shift), key)) {
                    arrows.push((direction, shift, true));
                }
            }
        }
        ClaimedKeys {
            escape,
            advance,
            f2: f2 || edit_key,
            arrows,
            home: cx.take_claimed(HOME),
            end: cx.take_claimed(END),
            ready: ReadyKeys {
                cmd_home: cx.take_claimed(CMD_HOME),
                cmd_end: cx.take_claimed(CMD_END),
                next_sheet: cx.take_claimed(NEXT_SHEET),
                previous_sheet: cx.take_claimed(PREVIOUS_SHEET),
                column_key: cx.take_claimed(COLUMN_KEY),
                row_key: cx.take_claimed(ROW_KEY),
            },
        }
    }

    /// Whether a key other than an arrow or End was pressed, or an editor input arrived.
    fn ends_end_mode(&self, typed: bool) -> bool {
        self.escape
            || self.advance.is_some()
            || self.f2
            || self.home
            || self.ready.cmd_home
            || self.ready.cmd_end
            || self.ready.next_sheet
            || self.ready.previous_sheet
            || self.ready.column_key
            || self.ready.row_key
            || typed
    }

    fn any(&self) -> bool {
        self.ends_end_mode(false) || self.end || !self.arrows.is_empty()
    }
}

/// Which part of the selection the last selection command brings into view.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyReveal {
    Active,
    Row,
    Extension,
}

/// Applies the editor inputs of a pass in their order: to the open cell, or to the sheet, where a typed or composed text
/// opens the active cell. Returns whether a paste into the sheet was asked for, and whether an Escape came with no cell
/// open.
fn apply_inputs(
    mut inputs: VecDeque<EditorInput>,
    state: &mut EditState,
    selection: &mut CellSelection<u32>,
    space: &CellSpace<'_, u32>,
    edits: &mut Vec<GridEdit>,
    lead: Option<CellAt<u32>>,
    reveal: &mut KeyReveal,
) -> (bool, bool) {
    let (mut paste, mut unused_escape) = (false, false);
    while let Some(next) = inputs.front() {
        // Both end the composition with its text kept. A typed text takes that text's place, and what the input
        // method sent behind it is a composition of its own.
        if state.mode != Mode::Ready && matches!(next, EditorInput::Move(..) | EditorInput::Select { .. }) {
            state.draft.apply_composition(&mut inputs);
        }
        let Some(input) = inputs.pop_front() else { break };
        match (state.mode, input) {
            (Mode::Ready, EditorInput::Delete { forward: true, .. }) => edits.push(GridEdit::Clear),
            (Mode::Ready, EditorInput::Delete { forward: false, .. }) => {
                if let Some(cell) = lead {
                    edits.push(GridEdit::ClearAndEdit);
                    state.open(cell, Mode::Enter, "");
                }
            }
            (Mode::Ready, EditorInput::Edit(craft_behavior::EditCommand::Copy)) => edits.push(GridEdit::Copy),
            (Mode::Ready, EditorInput::Edit(craft_behavior::EditCommand::Cut)) => edits.push(GridEdit::Cut),
            (Mode::Ready, EditorInput::Edit(craft_behavior::EditCommand::Paste)) => paste = true,
            (Mode::Ready, EditorInput::Edit(craft_behavior::EditCommand::SelectAll)) => {
                if let Some(all) = space.all() {
                    selection.select_range(all, space);
                    *reveal = KeyReveal::Active;
                }
            }
            (Mode::Ready, input @ (EditorInput::Text(_) | EditorInput::Preedit { .. })) => {
                if let Some(cell) = lead {
                    let typed = match &input {
                        EditorInput::Text(text) => Some(text.to_string()),
                        _ => None,
                    };
                    state.open(cell, Mode::Enter, "");
                    state.draft.apply(input);
                    edits.push(GridEdit::BeginEdit { typed });
                }
            }
            (Mode::Ready, EditorInput::Cancel) => unused_escape = true,
            (Mode::Ready, _) | (_, EditorInput::Newline { .. } | EditorInput::Tab | EditorInput::Cancel) => {}
            (_, EditorInput::Move(..)) if state.pointing() => {}
            (_, input @ EditorInput::EndComposition) => state.draft.apply(input),
            (_, input) => {
                state.point = None;
                state.draft.apply(input);
            }
        }
    }
    (paste, unused_escape)
}

impl CellGrid<'_> {
    /// The cell space the rules run over: the sheet's size, merged cells, hidden lines and locked cells.
    fn space<'s>(
        &'s self,
        order: &'s Positions,
        hidden_rows: &'s dyn Fn(u32) -> bool,
        hidden_columns: &'s dyn Fn(u32) -> bool,
    ) -> CellSpace<'s, u32> {
        use craft_ui::contract::Collection as _;
        self.cell_space(CellSpace::new(order, self.model.columns().count()).hidden_rows(hidden_rows).hidden_columns(hidden_columns))
    }

    /// One arrow press: it moves the pointed reference of a formula, the caret of an edit, or the selection.
    fn step_arrow(
        &self,
        state: &mut EditState,
        selection: &mut CellSelection<u32>,
        space: &CellSpace<'_, u32>,
        arrow: ArrowStep,
    ) -> Option<KeyReveal> {
        let ArrowStep { direction, shift, jump, armed, rtl } = arrow;
        let model = self.model;
        let pointing = state.pointing();
        let direction = match (rtl, direction) {
            (true, CellDirection::Left) => CellDirection::Right,
            (true, CellDirection::Right) => CellDirection::Left,
            (_, direction) => direction,
        };
        if pointing {
            state.fit_point(space);
            let at = state.point.as_ref().map(|point| CellAt::new(point.range.last, point.range.lead_column)).or(state.cell);
            let next = match at {
                // A cell that the sheet does not have moves no reference, as it takes no selection.
                Some(at) if jump || armed => Some(model.data_edge(at, direction)).filter(|edge| self.holds(*edge)),
                Some(at) => space.neighbour(at, direction),
                None => None,
            };
            if let Some(next) = next {
                state.point_to(next, shift);
            }
        } else if state.mode == Mode::Edit {
            let step = match direction {
                CellDirection::Left => Some(craft_behavior::NavMove::Back),
                CellDirection::Right => Some(craft_behavior::NavMove::Forward),
                _ => None,
            };
            if let Some(step) = step {
                let by = if jump { craft_behavior::Granularity::Word } else { craft_behavior::Granularity::Unit };
                state.draft.apply(EditorInput::Move(step, craft_behavior::MoveMods::new(shift, false, by)));
            }
        } else if state.mode == Mode::Ready
            && (jump || armed)
            && let Some(active) = selection.active().copied().filter(|cell| self.holds(*cell))
        {
            let to = model.data_edge(active, direction);
            return if shift {
                selection.extend_to(to, space).then_some(KeyReveal::Extension)
            } else {
                selection.select(to, space).then_some(KeyReveal::Active)
            };
        }
        None
    }

    /// The Ready-mode keys that jump the selection to the start or end of the data, change the sheet or take a whole
    /// column or row.
    fn ready_keys(
        &self,
        selection: &mut CellSelection<u32>,
        space: &CellSpace<'_, u32>,
        edits: &mut Vec<GridEdit>,
        keys: ReadyKeys,
        frozen_columns: u32,
    ) -> Option<KeyReveal> {
        if keys.next_sheet {
            edits.push(GridEdit::NextSheet);
        }
        if keys.previous_sheet {
            edits.push(GridEdit::PreviousSheet);
        }
        if !self.has_cells() {
            return None;
        }
        let mut changed = false;
        if keys.cmd_home {
            // No cell lies past the frozen panes of a sheet with every row or column frozen.
            let past = |frozen: u32, count: u32| if frozen < count { frozen } else { 0 };
            let row = past(self.sheet_layout().first_navigable() as u32, space.row_count());
            changed |= selection.select(CellAt::new(row, past(frozen_columns, space.column_count())), space);
        }
        if keys.cmd_end {
            changed |= selection.select(self.model.last_used(), space);
        }
        if let Some(active) = selection.active().copied() {
            if keys.column_key
                && let Some(range) = space.whole_columns(active.column, active.column)
            {
                selection.select_range(range, space);
                changed = true;
            }
            if keys.row_key {
                selection.select_range(space.whole_rows(active.row, active.row), space);
                return Some(KeyReveal::Row);
            }
        }
        changed.then_some(KeyReveal::Active)
    }

    fn write_selection(&mut self, cx: &mut Cx<'_, Self>, before: &CellSelection<u32>, after: CellSelection<u32>, label: &str) {
        if &after != before && self.has_cells() {
            let event = EditEvent::set(Mixed::Same(before.clone()), after, Arc::from(label), None);
            let _ = self.selection.reborrow().write(cx, &event);
        }
    }

    fn next_gesture(cx: &mut Cx<'_, Self>) -> GestureId {
        {
            use craft_ui::runtime::commands::CommandAccess as _;
            craft_ui::runtime::edit::next_gesture_id(cx.command_ctx())
        }
    }

    /// Keys and pointer gestures of one pass.
    pub(super) fn run_input(&mut self, cx: &mut Cx<'_, Self>) {
        let before = cx.collection_selection().cloned().unwrap_or_else(|| self.snapshot.clone());
        let mut selection = before.clone();
        let words = cx.env.words::<CellGridWords>();
        let select_label = words.select.as_str().to_owned();
        let order = Positions::new(self.model.rows().count());
        let (rows, columns) = (self.model.rows(), self.model.columns());
        let hidden_rows = |row: u32| !rows.shown(row);
        let hidden_columns = |column: u32| !columns.shown(column);
        let rtl = cx.flow.is_rtl();
        let lead = selection.active().copied().filter(|cell| self.holds(*cell));
        let frozen = self.model.frozen();
        let mut state = cx.memory::<EditState>().clone();
        let mut grab = cx.memory::<Option<Grab>>().clone();
        let mut preview = Preview::default();

        let keys = ClaimedKeys::take(cx);
        let mut inputs: VecDeque<EditorInput> = cx.editor_input().collect();
        let has_cells = self.has_cells();
        if !has_cells {
            inputs.retain(|input| matches!(input, EditorInput::Cancel));
        }
        // Any key other than an arrow or End, and any press, ends the mode.
        let other_key = keys.ends_end_mode(!inputs.is_empty());
        let gone = !state.cell.is_some_and(|cell| self.holds(cell));
        let left = state.mode != Mode::Ready && (gone || lead.is_some_and(|lead| Some(lead) != state.cell));
        // The keys, which run before the inputs, the app's move to another cell and the loss of the open cell close it or
        // read its text: the end of the composition belongs to it. Without them the inputs run in their order.
        if state.mode != Mode::Ready && (left || keys.any()) {
            state.draft.apply_composition(&mut inputs);
        }
        let ClaimedKeys { escape, advance, f2, arrows, home, end, ready } = keys;
        // In a sheet without cells only Escape and the keys that change the sheet do something.
        let (advance, home) = (advance.filter(|_| has_cells), home && has_cells);
        let at_rest = !self.escape_ends(&state, grab.is_some());
        // End mode (Excel): in a sheet with cells, a bare End toggles it in Ready mode and while pointing at a reference.
        // The key stage hands the bare End to a grid that declares `EndKey::EndMode` as a claimed chord; in an edit it
        // moves the caret.
        let end_mode_allowed = has_cells && (state.mode == Mode::Ready || state.pointing());
        let end_mode_key = end && end_mode_allowed;
        let armed = end_mode_allowed && state.end_mode;
        state.end_mode =
            if end_mode_key { !armed } else { armed && arrows.is_empty() && !other_key && !matches!(cx.press().phase, PressPhase::Down { .. }) };

        let (paste, unused_escape);
        let mut edits = Vec::new();
        let mut committed: Option<CellEdit> = None;
        let mut reveal = KeyReveal::Active;
        {
            let space = self.space(&order, &hidden_rows, &hidden_columns);
            let model = self.model;
            let commit = |state: &mut EditState, committed: &mut Option<CellEdit>| {
                if let Some(cell) = state.cell {
                    state.draft.settle_composition();
                    // The text of a cell that the sheet lost has no cell to go into.
                    if !gone {
                        *committed = Some(CellEdit::new(cell, state.draft.text()));
                    }
                }
                state.close();
            };
            if left {
                commit(&mut state, &mut committed);
            }
            if state.mode != Mode::Ready && escape {
                state.close();
            } else if state.mode == Mode::Ready && escape && !self.copy_mark.is_empty() {
                edits.push(GridEdit::ClearCopyMark);
            }
            if let Some((along, back)) = advance {
                if state.mode != Mode::Ready {
                    commit(&mut state, &mut committed);
                }
                if state.mode == Mode::Ready && !self.copy_mark.is_empty() && !back && along == CellAdvance::Enter {
                    edits.push(GridEdit::PasteAtActive);
                } else {
                    selection.advance(along, back, &space);
                }
            }
            if f2
                && state.mode == Mode::Ready
                && let Some(cell) = lead
            {
                state.open(cell, Mode::Edit, &model.cell_text(cell));
                edits.push(GridEdit::BeginEdit { typed: None });
            }
            for &(direction, shift, jump) in &arrows {
                if let Some(moved) = self.step_arrow(&mut state, &mut selection, &space, ArrowStep { direction, shift, jump, armed, rtl }) {
                    reveal = moved;
                }
            }
            if state.mode != Mode::Ready && end && !state.pointing() {
                state.draft.apply(EditorInput::Move(
                    craft_behavior::NavMove::End,
                    craft_behavior::MoveMods::new(false, false, craft_behavior::Granularity::Line),
                ));
            }
            if state.mode == Mode::Edit && home {
                state.draft.apply(EditorInput::Move(craft_behavior::NavMove::Start, craft_behavior::MoveMods::PLAIN));
            } else if state.mode == Mode::Ready {
                if home {
                    let target = if armed { Some(model.last_used()) } else { selection.active().map(|active| CellAt::new(active.row, 0)) };
                    if target.is_some_and(|cell| selection.select(cell, &space)) {
                        reveal = KeyReveal::Active;
                    }
                }
                if let Some(moved) = self.ready_keys(&mut selection, &space, &mut edits, ready, frozen.1) {
                    reveal = moved;
                }
            }
            (paste, unused_escape) = apply_inputs(inputs, &mut state, &mut selection, &space, &mut edits, lead, &mut reveal);
        }
        // An Escape in the pass of the End that turned End mode on ends the mode, as it does in a later pass.
        if unused_escape && !std::mem::take(&mut state.end_mode) && at_rest {
            cx.pass_on_cancel();
        }
        self.pass.edits.extend(edits);
        if committed.is_some() {
            self.pass.committed = committed;
        }
        if paste && let Pending::Ready(ClipContent { text: Some(text), .. }) = cx.clipboard().paste() {
            self.pass.edits.push(GridEdit::Paste(text.to_string()));
        }
        // An arrow that extends the current range scrolls the end that moved into view, also after another key of the pass
        // moved the active cell, and also when the two keys leave the range as it was and change which end moves. Otherwise
        // a key that moves the active cell moves the collection's lead there and scrolls it into view. The key that selects
        // a whole row makes its first cell active, and the sheet keeps its place across. The keys that select whole lines
        // or the whole sheet scroll to no end of it.
        if reveal == KeyReveal::Extension && (selection.current(), selection.anchor_cell()) != (before.current(), before.anchor_cell()) {
            let space = self.space(&order, &hidden_rows, &hidden_columns);
            let (row, column) = selection.head_lines(before.head(&space), &space).unwrap_or_default();
            self.reveal_lines(row, column);
        } else if let Some(active) = selection.active().copied().filter(|active| Some(active) != before.active()) {
            let shown = self.space(&order, &hidden_rows, &hidden_columns).shown_part(active).unwrap_or(active);
            self.reveal_lines(Some(shown.row), (reveal != KeyReveal::Row).then_some(shown.column));
        }
        let (pointer_edits, swapped, clicked) =
            self.run_pointer(cx, &mut selection, &mut grab, &mut preview, &order, &hidden_rows, &hidden_columns, escape);
        if let Some(cell) = clicked {
            self.reveal_lines(Some(cell.row), Some(cell.column));
        }
        self.pass.edits.extend(pointer_edits);
        self.pass.fill_swapped |= swapped;
        // A press on the grid, or a key that moves to another cell, ends the composition in its own pass, as a press ends
        // one in a text field: the editor's report has the input method drop it, so nothing it still sends goes into any
        // cell. The moves not claimed are the collection's, which takes them after this. After a move by the app, the next
        // pass ends the composition as it commits the cell.
        let moves = cx.intents.untaken(&Intent::Move(NavMove::Up, MoveMods::PLAIN));
        if moves || matches!(cx.press().phase, PressPhase::Down { .. }) || selection.active() != before.active() {
            state.draft.settle_composition();
        }
        self.claim_keys(cx, &state, grab.is_some());
        if state.mode != Mode::Ready {
            self.pass.draft = Some(state.draft.text().to_owned());
        }
        *cx.memory::<EditState>() = state;
        *cx.memory::<Option<Grab>>() = grab;
        *cx.memory::<Preview>() = preview;
        self.write_selection(cx, &before, selection, &select_label);
    }

    /// Has the collection scroll the row `row` and the column `column` into view.
    fn reveal_lines(&mut self, row: Option<u32>, column: Option<u32>) {
        (self.reveal, self.reveal_column) = (row, column.map(|column| column as usize));
    }

    /// Whether Escape ends something in the grid: the edit of a cell, a drag, the mark of a copied range or End mode.
    fn escape_ends(&self, state: &EditState, grabbing: bool) -> bool {
        state.mode != Mode::Ready || grabbing || !self.copy_mark.is_empty() || state.end_mode
    }

    /// The chords the grid takes from the key stage this pass.
    fn claim_keys(&self, cx: &mut Cx<'_, Self>, state: &EditState, grabbing: bool) {
        for chord in [F2, HOME, CMD_HOME, CMD_END, NEXT_SHEET, PREVIOUS_SHEET, COLUMN_KEY, ROW_KEY] {
            cx.claim(chord);
        }
        for (chord, ..) in ADVANCES {
            cx.claim(chord);
        }
        if self.escape_ends(state, grabbing) {
            cx.claim(ESCAPE);
        }
        if state.mode == Mode::Ready {
            for chord in EDIT_KEYS {
                cx.claim(chord);
            }
        }
        for (key, _) in ARROWS {
            cx.claim(Chord::new(Mods::CMD, key));
            cx.claim(Chord::new(mods(true, true), key));
        }
        let horizontal = state.mode == Mode::Edit;
        for (key, direction) in ARROWS {
            let takes = state.pointing()
                || (state.end_mode && state.mode == Mode::Ready)
                || horizontal && matches!(direction, CellDirection::Left | CellDirection::Right);
            if takes {
                cx.claim(Chord::plain(key));
                cx.claim(Chord::new(Mods::SHIFT, key));
            }
        }
    }

    /// Whether the sheet no longer has the cells or the line of a running drag. A drag over headers goes on from the last
    /// line when the sheet lost the one that it selects from.
    fn lost(&self, held: &Grab) -> bool {
        let outside = |range: &CellRange<u32>| {
            let (_, bottom, _, right) = edges(range);
            !self.holds(CellAt::new(bottom, right))
        };
        match held {
            Grab::Fill { source, last, .. } => outside(source) || outside(last),
            Grab::Move { source, .. } => outside(source),
            Grab::Resize { rows: true, line, .. } => *line >= self.model.rows().count(),
            Grab::Resize { line, .. } => *line >= self.model.columns().count(),
            Grab::Lines { .. } => false,
        }
    }

    /// `source` with its top-left cell at `to`, or at the nearest place where the whole range lies in the sheet.
    fn moved(&self, source: &CellRange<u32>, to: CellAt<u32>) -> CellRange<u32> {
        let (top, bottom, left, right) = edges(source);
        let (height, width) = (bottom - top, right - left);
        let last = |count: u32, size: u32| count.saturating_sub(size + 1);
        let to = CellAt::new(to.row.min(last(self.model.rows().count(), height)), to.column.min(last(self.model.columns().count(), width)));
        CellRange::cells(to, CellAt::new(to.row + height, to.column + width))
    }

    /// Header, edge, corner, fill and border presses; `escape` (the pass's claimed Escape) cancels a running grab, and so
    /// does a sheet that loses its cells. Returns the edits, whether a fill swaps copying and extending, and the cell that
    /// a click on the range's border selected.
    #[allow(clippy::too_many_arguments)]
    fn run_pointer(
        &self,
        cx: &mut Cx<'_, Self>,
        selection: &mut CellSelection<u32>,
        grab: &mut Option<Grab>,
        preview: &mut Preview,
        order: &Positions,
        hidden_rows: &dyn Fn(u32) -> bool,
        hidden_columns: &dyn Fn(u32) -> bool,
        escape: bool,
    ) -> (Vec<GridEdit>, bool, Option<CellAt<u32>>) {
        let mut edits = Vec::new();
        let (mut swapped, mut clicked) = (false, None);
        if let Some(held) = grab.take_if(|held| self.lost(held)) {
            edits.extend(held.canceled(CancelReason::HostChanged));
        }
        let Some(frame) = self.frame.clone() else { return (edits, swapped, clicked) };
        let geometry = &frame.geometry;
        let words = cx.env.words::<CellGridWords>();
        let zoom = geometry.zoom();
        let rtl = cx.flow.is_rtl();
        let logical = |pos: Pos2| geometry.mirror_pos(pos);
        let model = self.model;
        let range_label = |text: &str| Arc::<str>::from(text);
        let space = self.space(order, hidden_rows, hidden_columns);

        if self.headings {
            let result = cx.part(CORNER).clone();
            if result.press.phase.is_click()
                && self.has_cells()
                && let Some(all) = space.all()
            {
                selection.select_range(all, &space);
            }
        }
        for &column in &frame.columns {
            if self.headings {
                let press = cx.part(COLUMN.at(u64::from(column))).press;
                self.line_press(&mut edits, selection, grab, &space, geometry, press, (false, column), Self::column_header(geometry, column));
            }
            if self.shows_column_edges() {
                let edge = cx.part(COLUMN_EDGE.at(u64::from(column))).press;
                let size = model.columns().size(column) as f32;
                Self::edge_press(cx, &mut edits, grab, &range_label(words.resize_column.as_str()), (false, column), size, zoom, rtl, edge);
                if cx.part_double_pressed(COLUMN_EDGE.at(u64::from(column))) {
                    let next_hidden = column + 1 < model.columns().count() && !model.columns().shown(column + 1);
                    edits.push(if next_hidden { GridEdit::UnhideColumn { column: column + 1 } } else { GridEdit::AutoFitColumn { column } });
                }
            }
        }
        if self.headings {
            for &row in &frame.rows {
                let press = cx.part(ROW.at(u64::from(row))).press;
                self.line_press(&mut edits, selection, grab, &space, geometry, press, (true, row), Self::row_header(geometry, row));
                let edge = cx.part(ROW_EDGE.at(u64::from(row))).press;
                let size = model.rows().size(row) as f32;
                Self::edge_press(cx, &mut edits, grab, &range_label(words.resize_row.as_str()), (true, row), size, zoom, rtl, edge);
                if cx.part_double_pressed(ROW_EDGE.at(u64::from(row))) {
                    let next_hidden = row + 1 < model.rows().count() && !model.rows().shown(row + 1);
                    edits.push(if next_hidden { GridEdit::UnhideRow { row: row + 1 } } else { GridEdit::AutoFitRow { row } });
                }
            }
        }

        let current = selection.current().cloned();
        let fill = cx.part_if_declared(FILL).map_or(PressState::IDLE, |result| result.press);
        if let (PressPhase::DragStart { start, .. }, Some(source)) = (fill.phase, current.clone()) {
            let id = Self::next_gesture(cx);
            *grab = Some(Grab::Fill { last: source.clone(), menu: start.button == PointerButton::Secondary, source: source.clone(), id });
            let label = range_label(words.fill.as_str());
            edits.push(GridEdit::Fill { range: EditEvent::begin(id, Mixed::Same(source), label, None) });
        }
        // A drag starts where the pointer already is: its release may follow with no move between.
        match fill.phase {
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                if let Some(Grab::Fill { source, last, id, .. }) = grab {
                    let range = fill_range(source, geometry.cell_at(logical(pos)));
                    *last = range.clone();
                    edits.push(GridEdit::Fill { range: EditEvent::update(*id, range) });
                }
            }
            PressPhase::Release { pos, click: false, .. } => {
                if let Some(Grab::Fill { source, last, menu, id }) = grab.take() {
                    if menu {
                        edits.push(GridEdit::FillMenu { range: last, anchor: pos });
                    } else {
                        swapped = fill.mods.cmd;
                        edits.push(GridEdit::Fill { range: EditEvent::commit(id, Mixed::Same(source), last.clone()) });
                        selection.select_range(last, &space);
                    }
                }
            }
            PressPhase::Cancel { .. } => {
                if let Some(Grab::Fill { source, id, .. }) = grab.take() {
                    edits.push(GridEdit::Fill { range: EditEvent::cancel(id, craft_behavior::CancelReason::Escape, Some(Mixed::Same(source))) });
                }
            }
            _ => {}
        }

        for side in 0..4u64 {
            let press = cx.part_if_declared(BORDER.at(side)).map_or(PressState::IDLE, |result| result.press);
            if let (PressPhase::DragStart { start, .. }, Some(source)) = (press.phase, current.clone()) {
                let (top, _, left, _) = edges(&source);
                let origin = geometry.cell_at(logical(start.origin));
                let offset = (i64::from(origin.row) - i64::from(top), i64::from(origin.column) - i64::from(left));
                let id = Self::next_gesture(cx);
                *grab = Some(Grab::Move { last: CellAt::new(top, left), source: source.clone(), offset, id });
                let label = range_label(words.move_cells.as_str());
                edits.push(GridEdit::MoveCells { to: EditEvent::begin(id, Mixed::Same(CellAt::new(top, left)), label, None) });
            }
            match press.phase {
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    if let Some(Grab::Move { source, offset, last, id }) = grab {
                        let at = geometry.cell_at(logical(pos));
                        let shift = |value: u32, by: i64| (i64::from(value) - by).clamp(0, i64::from(u32::MAX)) as u32;
                        let moved = self.moved(source, CellAt::new(shift(at.row, offset.0), shift(at.column, offset.1)));
                        *last = moved.top_left();
                        edits.push(GridEdit::MoveCells { to: EditEvent::update(*id, *last) });
                        preview.moving = Some(moved);
                    }
                }
                PressPhase::Release { click: false, .. } => {
                    if let Some(Grab::Move { source, last, id, .. }) = grab.take() {
                        let (top, _, left, _) = edges(&source);
                        // The sheet may be smaller than at the last move of the pointer.
                        let moved = self.moved(&source, last);
                        edits.push(GridEdit::MoveCells { to: EditEvent::commit(id, Mixed::Same(CellAt::new(top, left)), moved.top_left()) });
                        selection.select_range(moved, &space);
                    }
                }
                PressPhase::Release { pos, click: true, .. } => {
                    let cell = geometry.cell_at(logical(pos));
                    selection.select(cell, &space);
                    clicked = Some(cell).filter(|cell| space.landing(cell).is_some());
                }
                PressPhase::Cancel { .. } => {
                    if let Some(Grab::Move { source, id, .. }) = grab.take() {
                        let (top, _, left, _) = edges(&source);
                        let before = Some(Mixed::Same(CellAt::new(top, left)));
                        edits.push(GridEdit::MoveCells { to: EditEvent::cancel(id, craft_behavior::CancelReason::Escape, before) });
                    }
                }
                _ => {}
            }
        }
        // Escape ends a resize, fill or move here: the part's press runs on, and its release finds no grab to commit.
        if escape && let Some(held) = grab.take_if(|held| !matches!(held, Grab::Lines { .. })) {
            edits.extend(held.canceled(CancelReason::Escape));
            cx.cancel_press(PressCancel::Escape);
        }
        if let Some(Grab::Fill { last, .. }) = grab {
            preview.fill = Some(last.clone());
        }
        (edits, swapped, clicked)
    }

    /// A press on a column (`rows` false) or row header: selects the line, Shift+press extends the current range to it
    /// from the anchor's line, Cmd+press adds it as a new range, a drag selects several, a secondary release asks for
    /// the header's menu. In a sheet without cells it only asks for the menu.
    #[allow(clippy::too_many_arguments)]
    fn line_press(
        &self,
        edits: &mut Vec<GridEdit>,
        selection: &mut CellSelection<u32>,
        grab: &mut Option<Grab>,
        space: &CellSpace<'_, u32>,
        geometry: &super::SheetGeometry,
        press: craft_behavior::PressState,
        (rows, line): (bool, u32),
        header: Rect,
    ) {
        let range = |a: u32, b: u32| if rows { Some(space.whole_rows(a.min(b), a.max(b))) } else { space.whole_columns(a.min(b), a.max(b)) };
        match press.phase {
            PressPhase::Down { start, .. } if start.button == PointerButton::Primary && self.has_cells() => {
                // Shift extends the current range from the anchor's line; Cmd adds the line as a new range (Excel).
                let held = selection.anchor_cell().copied().map(|cell| if rows { cell.row } else { cell.column });
                let (anchor, extend) = match held {
                    Some(held) if press.mods.shift => (held, true),
                    _ => (line, press.mods.cmd),
                };
                *grab = Some(Grab::Lines { rows, anchor, extend });
                if let Some(range) = range(anchor, line) {
                    if press.mods.shift {
                        selection.extend_current(range, space);
                    } else if press.mods.cmd {
                        selection.add_range(range, space);
                    } else {
                        selection.select_range(range, space);
                    }
                }
            }
            PressPhase::Drag { pos, .. } => {
                if let Some(Grab::Lines { rows: dragging, anchor, extend }) = grab
                    && *dragging == rows
                    && self.has_cells()
                {
                    let at = geometry.mirror_pos(pos);
                    let to = if rows { geometry.row_at(at.y) } else { geometry.column_at(at.x) };
                    let count = if rows { space.row_count() } else { space.column_count() };
                    if let Some(range) = range((*anchor).min(count.saturating_sub(1)), to) {
                        if *extend {
                            selection.extend_current(range, space);
                        } else {
                            selection.select_range(range, space);
                        }
                    }
                }
            }
            PressPhase::Release { pos, click, .. } => {
                if matches!(grab, Some(Grab::Lines { rows: dragging, .. }) if *dragging == rows) {
                    *grab = None;
                }
                let secondary = press.phase.start().is_some_and(|start| start.button == PointerButton::Secondary);
                if click && secondary {
                    let held = selection.ranges().iter().any(|held| {
                        let (top, bottom, left, right) = edges(held);
                        if rows { (top..=bottom).contains(&line) } else { (left..=right).contains(&line) }
                    });
                    if !held
                        && self.has_cells()
                        && let Some(range) = range(line, line)
                    {
                        selection.select_range(range, space);
                    }
                    let target = if rows { GridMenuTarget::RowHeader(line) } else { GridMenuTarget::ColumnHeader(line) };
                    edits.push(GridEdit::ContextMenu { anchor: header, pointer: Some(pos), target });
                }
            }
            _ => {}
        }
    }

    /// A drag of a header edge: one resize gesture; Esc cancels.
    #[allow(clippy::too_many_arguments)]
    fn edge_press(
        cx: &mut Cx<'_, Self>,
        edits: &mut Vec<GridEdit>,
        grab: &mut Option<Grab>,
        label: &Arc<str>,
        (rows, line): (bool, u32),
        size: f32,
        zoom: f32,
        rtl: bool,
        press: craft_behavior::PressState,
    ) {
        let emit = |edits: &mut Vec<GridEdit>, event: EditEvent<f32>| {
            edits.push(if rows { GridEdit::ResizeRow { row: line, height: event } } else { GridEdit::ResizeColumn { column: line, width: event } });
        };
        if let PressPhase::DragStart { .. } = press.phase {
            let id = Self::next_gesture(cx);
            *grab = Some(Grab::Resize { rows, line, from: size, id, last: size });
            emit(edits, EditEvent::begin(id, Mixed::Same(size), label.clone(), None));
        }
        // A drag starts where the pointer already is: its release may follow with no move between.
        match press.phase {
            PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } => {
                if let Some(Grab::Resize { rows: along_rows, line: held, from, id, last }) = grab
                    && *along_rows == rows
                    && *held == line
                {
                    let moved = if rows {
                        pos.y - start.origin.y
                    } else if rtl {
                        start.origin.x - pos.x
                    } else {
                        pos.x - start.origin.x
                    };
                    let next = (*from + moved / zoom).max(0.0);
                    *last = next;
                    emit(edits, EditEvent::update(*id, next));
                }
            }
            PressPhase::Release { click: false, .. } => {
                if let Some(Grab::Resize { rows: along_rows, line: held, from, id, last }) =
                    grab.take_if(|grab| matches!(grab, Grab::Resize { rows: r, line: l, .. } if *r == rows && *l == line))
                {
                    let _ = (along_rows, held);
                    emit(edits, EditEvent::commit(id, Mixed::Same(from), last));
                }
            }
            PressPhase::Cancel { .. } => {
                if let Some(Grab::Resize { id, from, .. }) =
                    grab.take_if(|grab| matches!(grab, Grab::Resize { rows: r, line: l, .. } if *r == rows && *l == line))
                {
                    emit(edits, EditEvent::cancel(id, craft_behavior::CancelReason::Escape, Some(Mixed::Same(from))));
                }
            }
            _ => {}
        }
    }
}
