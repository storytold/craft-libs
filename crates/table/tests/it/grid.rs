//! `CellGrid`: End mode, the fill handle, point mode, the rows a pass runs and the chrome over the cells.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use craft_behavior::{CancelReason, CellDirection, CellSelection, EditEvent, Mixed, PartKey, PartRef, ScrollPos};
use craft_table::ui::{
    CellAt, CellEdit, CellGrid, CellGridStyle, CellProblem, CellRange, ColumnEdges, ColumnFilter, GridEdit, GridModel, GridState, LineIndex,
    OutlineAxis, OutlineBandStyle, OutlineGroup, SHEET_COLUMNS, SHEET_ROWS, SheetGeometry,
};
use craft_ui::contract::{PaintUi, Props as _};
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::{Label, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::focus::{AccessActionKind, key_release};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::accesskit::{Action, ActionData, ActionRequest, NodeId, Role, TextPosition, TextSelection, TreeId};
use egui::{Event, ImeEvent, Key, Modifiers, Rect, Vec2};

/// The default line sizes of the test sheet, points at 100 %.
const ROW: f32 = 20.0;
const COLUMN: f32 = 64.0;

struct Sheet {
    rows: LineIndex,
    columns: LineIndex,
    zoom: Rc<Cell<f32>>,
}

impl Sheet {
    fn new(hidden_column: Option<u32>, zoom: Rc<Cell<f32>>) -> Self {
        let custom: BTreeMap<u32, f32> = hidden_column.into_iter().map(|column| (column, 0.0)).collect();
        Sheet { rows: LineIndex::new(&BTreeMap::new(), ROW, SHEET_ROWS), columns: LineIndex::new(&custom, COLUMN, SHEET_COLUMNS), zoom }
    }
}

impl GridModel for Sheet {
    fn rows(&self) -> &LineIndex {
        &self.rows
    }

    fn columns(&self) -> &LineIndex {
        &self.columns
    }

    fn last_used(&self) -> CellAt<u32> {
        CellAt::new(9, 4)
    }

    fn paint_cell(&self, ui: &mut PaintUi<'_>, rect: Rect, cell: CellAt<u32>, zoom: f32) {
        self.zoom.set(zoom);
        ui.draw().text(rect, &TextRun::new(self.cell_text(cell)).elide());
    }

    fn cell_text(&self, cell: CellAt<u32>) -> String {
        format!("{}", cell.row * 10 + cell.column)
    }
}

struct Rig {
    fixture: Fixture,
    state: Rc<RefCell<GridState>>,
    edits: Rc<RefCell<Vec<GridEdit>>>,
    committed: Rc<RefCell<Vec<CellEdit>>>,
    grid: Rc<Cell<Option<egui::Id>>>,
    geometry: Rc<RefCell<Option<SheetGeometry>>>,
}

fn rig(hidden_column: Option<u32>, selection: CellSelection<u32>, zoom: f32) -> Rig {
    rig_with(hidden_column, selection, zoom, |grid| grid)
}

/// A rig whose grid `configure` sets the props of.
fn rig_with(hidden_column: Option<u32>, selection: CellSelection<u32>, zoom: f32, configure: impl Fn(CellGrid<'_>) -> CellGrid<'_> + 'static) -> Rig {
    let seen_zoom = Rc::new(Cell::new(0.0));
    rig_over(move || Sheet::new(hidden_column, seen_zoom.clone()), selection, zoom, configure)
}

/// A rig over the sheet that `model` gives in each pass, whose grid `configure` sets the props of.
fn rig_over<M: GridModel>(
    model: impl Fn() -> M + 'static,
    selection: CellSelection<u32>,
    zoom: f32,
    configure: impl Fn(CellGrid<'_>) -> CellGrid<'_> + 'static,
) -> Rig {
    let state = Rc::new(RefCell::new(GridState::new(selection, zoom)));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let committed = Rc::new(RefCell::new(Vec::new()));
    let (shown_state, shown_edits) = (state.clone(), edits.clone());
    let shown_committed = committed.clone();
    let grid = Rc::new(Cell::new(None));
    let shown_grid = grid.clone();
    let geometry = Rc::new(RefCell::new(None));
    let shown_geometry = geometry.clone();
    let mut fixture = Fixture::new(move |ui| {
        let model = model();
        let mut state = shown_state.borrow().clone();
        let out = configure(CellGrid::new("Sheet", &model, &mut state)).show_sheet(ui);
        shown_grid.set(Some(out.collection.response.id));
        *shown_geometry.borrow_mut() = Some(out.geometry);
        *shown_state.borrow_mut() = state;
        shown_edits.borrow_mut().extend(out.edits);
        shown_committed.borrow_mut().extend(out.committed);
    });
    fixture.settle();
    let target = fixture.node_of(grid.get().expect("the grid showed")).expect("the grid has a node");
    fixture.access(AccessActionKind::Focus, &target);
    fixture.settle();
    Rig { fixture, state, edits, committed, grid, geometry }
}

impl Rig {
    fn press(&mut self, key: Key, modifiers: Modifiers) {
        self.fixture.key(key, modifiers);
        self.fixture.idle(2);
    }

    fn active(&self) -> Option<CellAt<u32>> {
        self.state.borrow().selection.active().copied()
    }

    fn take_edits(&self) -> Vec<GridEdit> {
        self.edits.borrow_mut().drain(..).collect()
    }

    /// The role of the node that has the platform's focus, and the column of a cell's node.
    fn focused(&self) -> Option<(Role, Option<usize>)> {
        let update = self.fixture.tree().update();
        let (_, node) = update.nodes.iter().find(|(id, _)| *id == update.focus)?;
        Some((node.role(), node.column_index()))
    }

    /// The rect of a pointer-only part, as the sensing step recorded it.
    fn part_rect(&self, part: impl Into<PartRef>) -> Rect {
        let id = self.grid.get().expect("the grid showed");
        self.fixture.part_rect(id, part).expect("the part was sensed")
    }

    /// Whether `cell` shows whole beside the frozen panes.
    fn shows(&self, cell: CellAt<u32>) -> bool {
        let geometry = self.geometry.borrow();
        let geometry = geometry.as_ref().expect("the grid showed");
        let (frozen, mut room) = (geometry.frozen(), geometry.cells());
        if cell.column >= frozen.1 {
            room.min.x = geometry.split().x;
        }
        if cell.row >= frozen.0 {
            room.min.y = geometry.split().y;
        }
        room.expand(0.5).contains_rect(geometry.cell_rect(cell))
    }

    fn scroll_to(&mut self, x: f32, y: f32) {
        self.state.borrow_mut().scroll = ScrollPos { x: f64::from(x), y: f64::from(y) };
        self.fixture.idle(2);
    }

    /// A click at the centre of `part` with `modifiers` held.
    fn click_part(&mut self, part: impl Into<PartRef>, modifiers: Modifiers) {
        let at = self.part_rect(part).center();
        self.fixture.hold(modifiers).click_at(at).hold(Modifiers::NONE).idle(2);
    }

    /// An AccessKit request for a selection of the characters from `anchor` to `focus` of the text the open cell shows.
    fn request_selection(&self, anchor: usize, focus: usize) -> Event {
        let grid = self.fixture.node_of(self.grid.get().expect("the grid showed")).expect("the grid has a node");
        let nodes = &self.fixture.tree().update().nodes;
        let run = nodes.iter().find(|(_, node)| node.role() == Role::TextRun).map(|(id, _)| *id).expect("a text run");
        let position = |character_index| TextPosition { node: run, character_index };
        Event::AccessKitActionRequest(ActionRequest {
            action: Action::SetTextSelection,
            target_tree: TreeId::ROOT,
            target_node: NodeId(grid.node.raw()),
            data: Some(ActionData::SetTextSelection(TextSelection { anchor: position(anchor), focus: position(focus) })),
        })
    }

    /// The cell under the screen point `at` in the last pass's geometry.
    fn cell_under(&self, at: egui::Pos2) -> CellAt<u32> {
        let geometry = self.geometry.borrow();
        let geometry = geometry.as_ref().expect("the grid showed");
        geometry.cell_at(geometry.mirror_pos(at))
    }

    fn drag_part(&mut self, part: impl Into<PartRef>, by: Vec2) {
        let from = self.part_rect(part).center();
        self.fixture.drag_at(from, by);
    }
}

fn a1() -> CellSelection<u32> {
    CellSelection::cell(CellAt::new(0, 0))
}

/// End alone only arms End mode; the next arrow jumps to the data edge, and Ctrl+End goes to the last used cell. End
/// toggles the mode, and End then Home goes to the last used cell.
#[trial]
fn end_arms_a_jump_and_ctrl_end_goes_to_the_last_used_cell() {
    let mut armed = rig(None, a1(), 1.0);
    armed.press(Key::End, Modifiers::NONE);
    assert_eq!(armed.active(), Some(CellAt::new(0, 0)), "End alone moves nothing");
    armed.press(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(armed.active(), Some(CellAt::new(SHEET_ROWS - 1, 0)), "the arrow after End jumps to the data edge");
    armed.press(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(armed.active(), Some(CellAt::new(SHEET_ROWS - 2, 0)), "the mode ends with that arrow");
    armed.press(Key::End, Modifiers::COMMAND);
    assert_eq!(armed.active(), Some(CellAt::new(9, 4)));

    let mut twice = rig(None, a1(), 1.0);
    twice.press(Key::End, Modifiers::NONE);
    twice.press(Key::End, Modifiers::NONE);
    twice.press(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(twice.active(), Some(CellAt::new(1, 0)), "End twice leaves the mode, so the arrow steps one row");

    let mut homed = rig(None, a1(), 1.0);
    homed.press(Key::End, Modifiers::NONE);
    homed.press(Key::Home, Modifiers::NONE);
    assert_eq!(homed.active(), Some(CellAt::new(9, 4)), "End then Home goes to the last used cell");
}

fn selected_block() -> CellSelection<u32> {
    CellSelection::range(CellRange::cells(CellAt::new(1, 1), CellAt::new(2, 2)))
}

/// A disabled grid still shows which cells are selected.
#[trial]
fn a_disabled_grid_keeps_the_tint_of_its_selected_cells() {
    let enabled = Rc::new(Cell::new(true));
    let gate = enabled.clone();
    let mut rig = rig_with(None, selected_block(), 1.0, move |grid| grid.enabled(gate.get()));
    let mut fills = |on: bool, at: CellAt<u32>| {
        enabled.set(on);
        rig.fixture.settle();
        let geometry = rig.geometry.borrow().clone().expect("the grid showed");
        let cell = geometry.mirror_rect(geometry.cell_rect(at));
        let shapes = rig.fixture.frame_shapes();
        let fill = |shape: &egui::Shape| match shape {
            egui::Shape::Rect(rect) if rect.rect.center().distance(cell.center()) < 1.0 && rect.fill.a() > 0 => Some(rect.fill),
            _ => None,
        };
        shapes.iter().filter_map(fill).collect::<Vec<_>>()
    };
    let (selected, plain) = (CellAt::new(2, 2), CellAt::new(4, 2));
    assert_ne!(fills(true, selected), fills(true, plain), "premise: the selection tints its cells");
    assert_eq!(fills(false, selected), fills(true, selected), "a selected cell of a disabled grid");
}

#[trial]
fn the_fill_handle_drags_a_range() {
    let mut rig = rig(None, selected_block(), 1.0);
    rig.drag_part(PartKey::new("fill_handle"), Vec2::Y * (ROW * 1.5));
    let fills: Vec<_> =
        rig.take_edits().into_iter().filter_map(|edit| if let GridEdit::Fill { range, .. } = edit { Some(range) } else { None }).collect();
    assert!(matches!(fills.first(), Some(EditEvent::Begin { .. })));
    assert!(
        matches!(fills.last(), Some(EditEvent::Commit { after, .. }) if after.rows().end() - after.rows().start() == 3),
        "the handle sits on the block corner, so 1.5 rows down ends in the second row below: the range grows two rows"
    );
}

#[trial]
fn point_mode_inserts_an_absolute_reference() {
    let mut rig = rig(None, CellSelection::cell(CellAt::new(5, 5)), 1.0);
    rig.fixture.type_text("=");
    rig.fixture.idle(2);
    rig.press(Key::ArrowUp, Modifiers::NONE);
    rig.press(Key::Enter, Modifiers::NONE);
    assert!(rig.take_edits().iter().any(|edit| matches!(edit, GridEdit::BeginEdit { .. })));
    let written = rig.committed.borrow().last().cloned();
    assert_eq!(written, Some(CellEdit::new(CellAt::new(5, 5), "=$F$5")), "the arrow pointed at the cell above and Enter committed the formula");
}

/// A rig over a sheet of six rows and five columns with `active` selected, and the numbers of rows and columns the sheet
/// has in the passes that follow.
fn resizable_rig(active: CellAt<u32>) -> (Rig, Rc<Cell<(u32, u32)>>) {
    resizable_rig_with(active, Vec::new(), |grid| grid)
}

/// A [`resizable_rig`] with the merged cells `merges`, whose grid `configure` sets the props of.
fn resizable_rig_with(
    active: CellAt<u32>,
    merges: Vec<CellRange<u32>>,
    configure: impl Fn(CellGrid<'_>) -> CellGrid<'_> + 'static,
) -> (Rig, Rc<Cell<(u32, u32)>>) {
    let size = Rc::new(Cell::new((6, 5)));
    let shown = size.clone();
    let model = move || {
        let (rows, columns) = shown.get();
        Short { merges: merges.clone(), ..Short::new(rows, columns) }
    };
    (rig_over(model, CellSelection::cell(active), 1.0, configure), size)
}

/// The active cell of a sheet that loses rows or columns goes to the last row and column, where the next entry goes.
#[trial]
fn the_active_cell_stays_in_a_sheet_that_gets_smaller() {
    for (smaller, active) in [((6, 2), CellAt::new(4, 1)), ((3, 5), CellAt::new(2, 3)), ((3, 2), CellAt::new(2, 1))] {
        let (mut rig, size) = resizable_rig(CellAt::new(4, 3));
        size.set(smaller);
        rig.fixture.idle(1);
        assert_eq!(rig.active(), Some(active), "in a sheet of {smaller:?}");
        rig.press(Key::F2, Modifiers::NONE);
        rig.fixture.type_text("x");
        rig.press(Key::Enter, Modifiers::NONE);
        let written = CellEdit::new(active, format!("{}x", active.row * 10 + active.column));
        assert_eq!(rig.committed.borrow().as_slice(), [written], "in a sheet of {smaller:?}");
    }
}

/// A merged cell ends at the last row and column of a sheet that gets smaller, and one that starts past them is not
/// painted. `Short` checks each cell and rect that it paints.
#[trial]
fn merged_cells_end_at_the_edge_of_a_sheet_that_gets_smaller() {
    let merged = |from: (u32, u32), to: (u32, u32)| CellRange::cells(CellAt::new(from.0, from.1), CellAt::new(to.0, to.1));
    let merges = vec![merged((1, 0), (3, 3)), merged((0, 2), (0, 3)), merged((4, 0), (5, 1))];
    let (mut rig, size) = resizable_rig_with(CellAt::new(1, 0), merges, |grid| grid);
    size.set((2, 2));
    rig.fixture.idle(2);
    rig.press(Key::ArrowUp, Modifiers::NONE);
    rig.press(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.state.borrow().selection.ranges(), [merged((1, 0), (1, 1))], "the merged cell is selected up to the edge");
}

/// An open cell closes when the sheet loses it, and its text is not reported, also not for the cell that is in its place
/// later. An open cell that the sheet keeps stays open.
#[trial]
fn an_open_cell_that_leaves_the_sheet_reports_no_text() {
    let open = CellAt::new(1, 3);
    let kept = vec![CellEdit::new(open, "13x")];
    for (smaller, reported) in [((6, 2), vec![]), ((1, 5), vec![]), ((0, 5), vec![]), ((6, 0), vec![]), ((2, 4), kept)] {
        let (mut rig, size) = resizable_rig(open);
        rig.press(Key::F2, Modifiers::NONE);
        rig.fixture.type_text("x");
        size.set(smaller);
        rig.fixture.idle(2);
        size.set((6, 5));
        rig.press(Key::Enter, Modifiers::NONE);
        assert_eq!(*rig.committed.borrow(), reported, "in a sheet of {smaller:?}");
    }
}

/// A sheet without cells reports sheet navigation but no cell edits. It keeps its selection and an arrow takes one
/// step when the cells return.
#[trial]
fn a_sheet_without_cells_reports_no_edit_and_keeps_its_selection() {
    static COPIED: std::sync::LazyLock<[CellRange<u32>; 1]> = std::sync::LazyLock::new(|| [CellRange::cell(CellAt::new(0, 0))]);
    let active = CellAt::new(4, 3);
    let keys = [
        (Key::F2, Modifiers::NONE),
        (Key::Backspace, Modifiers::NONE),
        (Key::Tab, Modifiers::NONE),
        (Key::ArrowDown, Modifiers::NONE),
        (Key::ArrowDown, Modifiers::COMMAND),
        (Key::End, Modifiers::COMMAND),
        (Key::Home, Modifiers::NONE),
        (Key::Home, Modifiers::COMMAND),
        (Key::A, Modifiers::COMMAND),
        (Key::Space, Modifiers::SHIFT),
        (Key::C, Modifiers::COMMAND),
        (Key::X, Modifiers::COMMAND),
        (Key::V, Modifiers::COMMAND),
        (Key::Delete, Modifiers::NONE),
        (Key::Enter, Modifiers::NONE),
    ];
    for empty in [(0, 5), (6, 0)] {
        let (mut rig, size) = resizable_rig_with(active, Vec::new(), |grid| grid.copy_mark(COPIED.as_slice()));
        let first = rig.geometry.borrow().as_ref().expect("the grid showed").cells().min + Vec2::splat(5.0);
        let fill = PartKey::new("fill_handle");
        let handle = rig.part_rect(fill).center();
        size.set(empty);
        rig.fixture.idle(1);
        let grid = rig.grid.get().expect("the grid showed");
        assert!(rig.fixture.part_rect(grid, fill).is_none(), "no fill handle in a sheet of {empty:?}");
        for (key, modifiers) in keys {
            rig.press(key, modifiers);
        }
        rig.fixture.frame(vec![Event::Paste("clipboard text".to_owned())]);
        rig.fixture.type_text("x");
        rig.fixture.drag_at(handle, Vec2::Y * (ROW * 1.5));
        rig.click_part(PartKey::new("corner"), Modifiers::NONE);
        rig.fixture.click_at(first).click_at(first).idle(2);
        let edits = rig.take_edits();
        assert!(edits.is_empty(), "in a sheet of {empty:?}: {edits:?}");
        rig.press(Key::PageDown, Modifiers::COMMAND);
        rig.press(Key::PageUp, Modifiers::COMMAND);
        assert_eq!(rig.take_edits(), [GridEdit::NextSheet, GridEdit::PreviousSheet], "in a sheet of {empty:?}");
        rig.press(Key::End, Modifiers::NONE);
        size.set((6, 5));
        rig.fixture.idle(1);
        assert_eq!(rig.state.borrow().selection, CellSelection::cell(active), "after a sheet of {empty:?}");
        rig.press(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(rig.active(), Some(CellAt::new(active.row - 1, active.column)), "after End in a sheet of {empty:?}");
        rig.fixture.click_at(first).click_at(first).idle(2);
        assert!(rig.take_edits().iter().any(|edit| matches!(edit, GridEdit::BeginEdit { typed: None, .. })), "premise: a double click opens a cell");
    }
}

/// An arrow moves a formula reference from the last column when the sheet loses the referenced column. Without an arrow,
/// the formula keeps the original reference.
#[trial]
fn pointing_goes_on_from_the_last_column_of_a_sheet_that_gets_smaller() {
    let moves = [
        (None, "=$D$1"),
        (Some((Key::ArrowRight, Modifiers::NONE)), "=$B$1"),
        (Some((Key::ArrowDown, Modifiers::NONE)), "=$B$2"),
        (Some((Key::ArrowDown, Modifiers::SHIFT)), "=$B$1:$B$2"),
        (Some((Key::ArrowDown, Modifiers::COMMAND)), "=$B$6"),
    ];
    for (arrow, formula) in moves {
        let (mut rig, size) = resizable_rig(CellAt::new(0, 0));
        rig.fixture.type_text("=");
        rig.fixture.idle(2);
        for _ in 0..3 {
            rig.press(Key::ArrowRight, Modifiers::NONE);
        }
        size.set((6, 2));
        rig.fixture.idle(1);
        if let Some((key, modifiers)) = arrow {
            rig.press(key, modifiers);
        }
        rig.press(Key::Enter, Modifiers::NONE);
        assert_eq!(rig.committed.borrow().as_slice(), [CellEdit::new(CellAt::new(0, 0), formula)], "after {arrow:?}");
    }
}

/// A reference extended upward keeps its moving end when the sheet loses its anchor row. Without an arrow, the formula
/// keeps the original anchor.
#[trial]
fn pointing_goes_on_after_the_reference_anchor_row_leaves() {
    let edited = CellAt::new(0, 0);
    for (extend, formula) in [(false, "=$A$4:$A$6"), (true, "=$A$3:$A$5")] {
        let (mut rig, size) = resizable_rig(edited);
        rig.fixture.type_text("=");
        rig.fixture.idle(2);
        for _ in 0..5 {
            rig.press(Key::ArrowDown, Modifiers::NONE);
        }
        for _ in 0..2 {
            rig.press(Key::ArrowUp, Modifiers::SHIFT);
        }
        size.set((5, 5));
        rig.fixture.idle(1);
        if extend {
            rig.press(Key::ArrowUp, Modifiers::SHIFT);
        }
        rig.press(Key::Enter, Modifiers::NONE);
        assert_eq!(rig.committed.borrow().as_slice(), [CellEdit::new(edited, formula)], "after shrinking, extend = {extend}");
    }
}

/// Cmd+Home goes to the first cell after the frozen panes. Where all rows or all columns are frozen, it goes to the first
/// of them.
#[trial]
fn cmd_home_stays_in_a_sheet_whose_lines_are_all_frozen() {
    for (frozen, home) in [((1, 1), CellAt::new(1, 1)), ((1, 5), CellAt::new(1, 0)), ((6, 1), CellAt::new(0, 1)), ((9, 9), CellAt::new(0, 0))] {
        let model = move || Short { frozen, ..Short::new(6, 5) };
        let mut rig = rig_over(model, CellSelection::cell(CellAt::new(4, 3)), 1.0, |grid| grid);
        rig.press(Key::Home, Modifiers::COMMAND);
        assert_eq!(rig.active(), Some(home), "{frozen:?} rows and columns frozen");
    }
}

/// Page Down stays in the column of the active cell that Tab moved or that the sheet started with, and the platform's
/// focus is on that cell.
#[trial]
fn page_down_stays_in_the_column_of_the_active_cell() {
    for (start, tabs) in [(CellAt::new(2, 3), 0), (CellAt::new(0, 0), 2)] {
        let mut rig = rig(None, CellSelection::cell(start), 1.0);
        for _ in 0..tabs {
            rig.press(Key::Tab, Modifiers::NONE);
        }
        let active = CellAt::new(start.row, start.column + tabs);
        assert_eq!(rig.active(), Some(active), "premise: Tab moved the active cell");
        assert_eq!(rig.focused(), Some((Role::GridCell, Some(active.column as usize))), "{tabs} Tabs from {start:?}");
        rig.press(Key::PageDown, Modifiers::NONE);
        let paged = rig.active().expect("a cell is active");
        assert!(paged.row > active.row && paged.column == active.column, "{paged:?} after {tabs} Tabs from {start:?}");
    }
    // Tab and Page Down in one pass leave the active cell in view and focused.
    let mut rig = rig(None, a1(), 1.0);
    rig.fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE), key_press(Key::PageDown, Modifiers::NONE)]);
    let paged = rig.active().expect("a cell is active");
    assert!(paged.row > 0 && paged.column == 1, "{paged:?} after Tab and Page Down in one pass");
    rig.fixture.idle(2);
    let geometry = rig.geometry.borrow();
    let geometry = geometry.as_ref().expect("the grid showed");
    assert!(geometry.cells().contains(geometry.cell_rect(paged).center()), "{paged:?} is in view");
    assert_eq!(rig.focused(), Some((Role::GridCell, Some(paged.column as usize))), "{paged:?} has focus");
    let update = rig.fixture.tree().update();
    let row = update.nodes.iter().find(|(id, _)| *id == update.focus).and_then(|(_, node)| node.row_index());
    assert_eq!(row, Some(paged.row as usize), "{paged:?} has focus");
}

/// The platform's focus stays on the active cell while its row is scrolled out of the view, and is on its row while its
/// column is.
#[trial]
fn the_focus_stays_in_a_sheet_whose_active_cell_is_scrolled_out() {
    let mut rig = rig(None, a1(), 1.0);
    for (x, y, focused) in [(0.0, 4000.0, (Role::GridCell, Some(0))), (4000.0, 0.0, (Role::Row, None))] {
        rig.state.borrow_mut().scroll = ScrollPos { x, y };
        rig.fixture.idle(2);
        assert_eq!(rig.focused(), Some(focused), "scrolled by {x} and {y}");
    }
}

/// Every key that moves the active cell out of the view scrolls the sheet until the cell shows whole beside the frozen
/// panes, across as from top to bottom, and the platform's focus is on that cell.
#[trial]
fn a_key_scrolls_the_sheet_to_the_active_cell() {
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const CMD: Modifiers = Modifiers::COMMAND;
    const NONE: Modifiers = Modifiers::NONE;
    let (first, far) = (CellAt::new(0, 0), CellAt::new(60, 30));
    let moves = [
        ("Right", first, vec![(Key::ArrowRight, NONE); 30], CellAt::new(0, 30)),
        ("Tab", first, vec![(Key::Tab, NONE); 30], CellAt::new(0, 30)),
        ("Cmd+Right", first, vec![(Key::ArrowRight, CMD)], CellAt::new(0, 99)),
        ("End, Right", first, vec![(Key::End, NONE), (Key::ArrowRight, NONE)], CellAt::new(0, 99)),
        ("Cmd+Down", first, vec![(Key::ArrowDown, CMD)], CellAt::new(199, 0)),
        ("Left", far, vec![(Key::ArrowLeft, NONE)], CellAt::new(60, 29)),
        ("Shift+Tab", far, vec![(Key::Tab, SHIFT)], CellAt::new(60, 29)),
        ("Home", far, vec![(Key::Home, NONE)], CellAt::new(60, 0)),
        ("Cmd+End", far, vec![(Key::End, CMD)], CellAt::new(4, 1)),
        ("Cmd+Home, Right", far, vec![(Key::Home, CMD), (Key::ArrowRight, CMD)], CellAt::new(0, 99)),
    ];
    for (rows, columns) in [(0, 0), (1, 2)] {
        for (name, start, keys, active) in &moves {
            let what = format!("{name} with {rows} rows and {columns} columns frozen");
            let model = move || Short { frozen: (rows, columns), ..Short::new(200, 100) };
            let mut rig = rig_over(model, CellSelection::cell(*start), 1.0, |grid| grid);
            rig.scroll_to(start.column.saturating_sub(columns) as f32 * COLUMN, start.row.saturating_sub(rows) as f32 * ROW);
            assert!(rig.shows(*start), "premise: {what}");
            for (key, modifiers) in keys {
                rig.press(*key, *modifiers);
            }
            // Cmd+Home goes to the first cell after the frozen panes.
            let active = CellAt::new(if *name == "Cmd+Home, Right" { rows } else { active.row }, active.column);
            assert_eq!(rig.active(), Some(active), "{what}");
            assert!(rig.shows(active), "{what}: {active:?} at {:?}", rig.state.borrow().scroll);
            assert_eq!(rig.focused(), Some((Role::GridCell, Some(active.column as usize))), "{what}");
        }
    }
}

/// A key that extends the range to the edge of the data scrolls the sheet to the end that it moved, and the active cell
/// stays. Shift+Space selects the row without a scroll across, and so do the arrows that add rows to it.
#[trial]
fn a_key_that_extends_the_range_scrolls_to_the_end_that_moves() {
    let start = CellAt::new(60, 30);
    let far_rig = || {
        let mut rig = rig_over(|| Short::new(200, 100), CellSelection::cell(start), 1.0, |grid| grid);
        rig.scroll_to(30.0 * COLUMN, 60.0 * ROW);
        rig
    };
    let extend = |key| (key, Modifiers::COMMAND | Modifiers::SHIFT);
    for (keys, end) in [
        (vec![extend(Key::ArrowRight)], CellAt::new(60, 99)),
        (vec![extend(Key::ArrowLeft)], CellAt::new(60, 0)),
        (vec![extend(Key::ArrowDown)], CellAt::new(199, 30)),
        (vec![(Key::End, Modifiers::NONE), (Key::ArrowUp, Modifiers::SHIFT)], CellAt::new(0, 30)),
    ] {
        let mut rig = far_rig();
        for (key, modifiers) in &keys {
            rig.press(*key, *modifiers);
        }
        assert_eq!(rig.active(), Some(start), "{keys:?}");
        let first = CellAt::new(start.row.min(end.row), start.column.min(end.column));
        let last = CellAt::new(start.row.max(end.row), start.column.max(end.column));
        assert_eq!(rig.state.borrow().selection.current(), Some(&CellRange::cells(first, last)), "{keys:?}");
        assert!(rig.shows(end), "{keys:?}: {end:?} at {:?}", rig.state.borrow().scroll);
    }

    let mut rig = far_rig();
    let across = rig.state.borrow().scroll.x;
    rig.press(Key::Space, Modifiers::SHIFT);
    for _ in 0..40 {
        rig.press(Key::ArrowDown, Modifiers::SHIFT);
    }
    let rows = CellRange::cells(CellAt::new(60, 0), CellAt::new(100, 99));
    assert_eq!(rig.state.borrow().selection.current(), Some(&rows), "Shift+Space and 40 times Shift+Down");
    assert!(rig.state.borrow().scroll.x == across && rig.shows(CellAt::new(100, 30)), "the sheet scrolls down alone");

    let mut rig = rig_over(|| Short::new(200, 100), a1(), 1.0, |grid| grid);
    let (key, modifiers) = extend(Key::ArrowRight);
    rig.fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE), key_press(key, modifiers)]);
    rig.fixture.idle(2);
    assert_eq!(rig.active(), Some(CellAt::new(0, 1)), "premise: Tab moved the active cell in the pass of the arrow");
    assert!(rig.shows(CellAt::new(0, 99)), "Tab and an extending arrow in one pass: {:?}", rig.state.borrow().scroll);

    // A jump to one end of the range and an extending arrow back to the other leave the range as it was, with its ends
    // changed over.
    for (jump, back, far) in [(Key::ArrowRight, Key::ArrowLeft, CellAt::new(0, 99)), (Key::ArrowDown, Key::ArrowUp, CellAt::new(199, 0))] {
        let range = CellRange::cells(CellAt::new(0, 0), far);
        let selection = CellSelection::range(range.clone());
        let mut rig = rig_over(|| Short::new(200, 100), selection, 1.0, |grid| grid);
        rig.scroll_to(far.column as f32 * COLUMN / 2.0, far.row as f32 * ROW / 2.0);
        assert!(!rig.shows(CellAt::new(0, 0)) && !rig.shows(far), "premise: {jump:?}: neither end shows");
        rig.fixture.frame(vec![key_press(jump, Modifiers::COMMAND), key_press(back, Modifiers::COMMAND | Modifiers::SHIFT)]);
        rig.fixture.idle(2);
        assert_eq!(rig.active(), Some(far), "premise: {jump:?} moved the active cell");
        assert_eq!(rig.state.borrow().selection.current(), Some(&range), "premise: {jump:?} and {back:?} leave the range");
        assert!(rig.shows(CellAt::new(0, 0)), "{jump:?} and {back:?} in one pass: {:?}", rig.state.borrow().scroll);
    }

    // The range grows over a merged cell whose last row is hidden.
    let model = || Short {
        rows: LineIndex::new(&BTreeMap::from([(1, 0.0)]), ROW, 200),
        merges: vec![CellRange::cells(CellAt::new(0, 98), CellAt::new(1, 99))],
        ..Short::new(200, 100)
    };
    let mut rig = rig_over(model, CellSelection::cell(CellAt::new(0, 1)), 1.0, |grid| grid);
    rig.press(key, modifiers);
    let range = CellRange::cells(CellAt::new(0, 1), CellAt::new(1, 99));
    assert_eq!(rig.state.borrow().selection.current(), Some(&range), "premise: the range ends in the hidden row");
    assert!(rig.shows(CellAt::new(0, 99)), "the end in a hidden row: {:?}", rig.state.borrow().scroll);
}

/// A key that selects whole lines or the whole sheet in the pass of an arrow that extends the range leaves the sheet where
/// it is.
#[trial]
fn a_line_or_sheet_selection_replaces_an_arrow_extension_in_the_same_pass() {
    let start = CellAt::new(0, 0);
    for (key, modifiers, end) in [
        (Key::Space, Modifiers::SHIFT, CellAt::new(0, 99)),
        (Key::Space, Modifiers::COMMAND, CellAt::new(199, 0)),
        (Key::A, Modifiers::COMMAND, CellAt::new(199, 99)),
    ] {
        let mut rig = rig_over(|| Short::new(200, 100), CellSelection::cell(start), 1.0, |grid| grid);
        let before = rig.state.borrow().scroll;
        assert!(!rig.shows(end), "the range end starts outside the viewport");
        rig.fixture.frame(vec![key_press(Key::ArrowRight, Modifiers::COMMAND | Modifiers::SHIFT), key_press(key, modifiers)]);
        assert_eq!(rig.active(), Some(start));
        let state = rig.state.borrow();
        assert_eq!(state.selection.current(), Some(&CellRange::cells(start, end)), "{key:?} with {modifiers:?}");
        assert_eq!(state.scroll, before, "{key:?} with {modifiers:?} keeps the viewport in place");
    }
}

/// The keys that select a whole row, a whole column or the whole sheet leave the sheet where it is while the active cell
/// stays.
#[trial]
fn a_key_that_selects_whole_lines_scrolls_to_no_end_of_them() {
    let (row, column) = (CellRange::cells(CellAt::new(0, 0), CellAt::new(0, 99)), CellRange::cells(CellAt::new(0, 0), CellAt::new(199, 0)));
    let all = CellRange::cells(CellAt::new(0, 0), CellAt::new(199, 99));
    for (key, modifiers, selected) in
        [(Key::Space, Modifiers::SHIFT, row), (Key::Space, Modifiers::COMMAND, column), (Key::A, Modifiers::COMMAND, all)]
    {
        let mut rig = rig_over(|| Short::new(200, 100), a1(), 1.0, |grid| grid);
        let before = rig.state.borrow().scroll;
        rig.press(key, modifiers);
        assert_eq!(rig.state.borrow().selection.ranges(), [selected], "{modifiers:?} {key:?}");
        assert_eq!(rig.state.borrow().scroll, before, "{modifiers:?} {key:?}");
    }
}

/// A click on a cell that the view cuts off scrolls the sheet by what shows it whole, and so does a click on the border of
/// the range there.
#[trial]
fn a_click_on_a_cut_off_cell_shows_it_whole() {
    for on_border in [false, true] {
        let mut rig = rig(None, a1(), 1.0);
        let cells = rig.geometry.borrow().as_ref().expect("the grid showed").cells();
        let before = (COLUMN / 2.0 - cells.width()).rem_euclid(COLUMN);
        rig.scroll_to(before, 0.0);
        let cut_off = CellAt::new(3, rig.cell_under(cells.right_top()).column);
        let corner = cells.left_top() + Vec2::new(cut_off.column as f32 * COLUMN - before, 3.0 * ROW);
        let at = corner + if on_border { Vec2::new(8.0, 1.0) } else { Vec2::new(8.0, ROW / 2.0) };
        if on_border {
            rig.state.borrow_mut().selection = CellSelection::cell(cut_off);
            rig.fixture.idle(2);
            assert!(rig.part_rect(PartKey::new("range_border").at(0)).contains(at), "premise: the border is there");
        }
        assert!(!rig.shows(cut_off), "premise: the view cuts {cut_off:?} off");
        rig.fixture.click_at(at).idle(2);
        assert_eq!(rig.active(), Some(cut_off), "on the border: {on_border}");
        let after = rig.state.borrow().scroll.x as f32;
        assert!(rig.shows(cut_off) && (after - before - COLUMN / 2.0).abs() < 0.5, "on the border {on_border}: from {before} to {after}");
    }
}

/// A click on the border over the last part of a merged cell, which shows, scrolls the sheet back to the first part, which
/// the view cuts off.
#[trial]
fn a_click_on_the_border_of_a_merged_cell_shows_it_whole() {
    let merge = CellRange::cells(CellAt::new(3, 10), CellAt::new(3, 12));
    let merges = vec![merge.clone()];
    let mut rig = rig_over(move || Short { merges: merges.clone(), ..Short::new(200, 100) }, CellSelection::range(merge), 1.0, |grid| grid);
    rig.scroll_to(11.0 * COLUMN, 0.0);
    let cells = rig.geometry.borrow().as_ref().expect("the grid showed").cells();
    let at = cells.left_top() + Vec2::new(1.5 * COLUMN, 3.0 * ROW + 1.0);
    assert!(rig.part_rect(PartKey::new("range_border").at(0)).contains(at), "premise: the border is there");
    assert!(rig.shows(CellAt::new(3, 12)) && !rig.shows(CellAt::new(3, 10)), "premise: the view cuts off the first part");
    rig.fixture.click_at(at).idle(2);
    assert_eq!(rig.active(), Some(CellAt::new(3, 10)));
    assert!((rig.state.borrow().scroll.x as f32 - 10.0 * COLUMN).abs() < 0.5, "{:?}", rig.state.borrow().scroll);
}

/// The platform's focus is on the grid while the row of the active cell is hidden.
#[trial]
fn the_focus_is_on_the_grid_while_the_active_row_is_hidden() {
    let model = || Short { rows: LineIndex::new(&BTreeMap::from([(1, 0.0)]), ROW, 6), ..Short::new(6, 5) };
    let mut rig = rig_over(model, a1(), 1.0, |grid| grid);
    assert_eq!(rig.focused(), Some((Role::GridCell, Some(0))), "premise: the focus starts on a cell that shows");
    rig.state.borrow_mut().selection = CellSelection::cell(CellAt::new(1, 0));
    rig.fixture.idle(2);
    assert_eq!(rig.focused(), Some((Role::Grid, None)));
}

/// Text composed in the open cell stands in the place of the selected text from its first character on, and cancelling
/// the composition does not bring the selected text back.
#[trial]
fn composed_text_replaces_the_selection_in_the_open_cell() {
    let cell = CellAt::new(5, 5);
    for (ends_with, written) in [("x", "5x"), ("", "5")] {
        let mut rig = rig(None, CellSelection::cell(cell), 1.0);
        // The cell holds "55".
        rig.press(Key::F2, Modifiers::NONE);
        rig.press(Key::ArrowLeft, Modifiers::SHIFT);
        let ime = |rig: &mut Rig, events: Vec<ImeEvent>| {
            rig.fixture.frame(events.into_iter().map(Event::Ime).collect());
            rig.fixture.idle(2);
        };
        let preedit = |text: &str| ImeEvent::Preedit { text: text.to_owned(), active_range_chars: None };
        ime(&mut rig, vec![preedit("x")]);
        let shown: Vec<_> = rig.fixture.texts().iter().map(|painted| painted.text.clone()).filter(|text| text.contains('x')).collect();
        assert_eq!(shown, ["5x"], "the cell while composing");
        ime(&mut rig, vec![preedit(""), ImeEvent::Commit(ends_with.to_owned())]);
        rig.press(Key::Enter, Modifiers::NONE);
        assert_eq!(rig.committed.borrow().last(), Some(&CellEdit::new(cell, written)), "ended with {ends_with:?}");
    }
}

/// How the cell or the window is left, for a message, and its events for a point in another cell.
type Leaving<'a> = (&'a str, fn(egui::Pos2) -> Vec<Event>);

/// Leaves the open cell with text composed over its last character by each of `endings`, the events of one frame for a
/// press at a point in another cell, and checks that the composed text is kept as typed, in the selection's place, and
/// goes into no other cell.
fn check_leaving_a_composition(endings: [Leaving; 2]) {
    let cell = CellAt::new(5, 5);
    for (how, ending) in endings {
        let mut rig = rig(None, CellSelection::cell(cell), 1.0);
        // The cell holds "55".
        rig.press(Key::F2, Modifiers::NONE);
        rig.press(Key::ArrowLeft, Modifiers::SHIFT);
        let other = rig.geometry.borrow().as_ref().expect("the grid showed").cell_rect(CellAt::new(2, 2)).center();
        rig.fixture.frame(vec![pointer::moved(other)]);
        rig.fixture.frame(vec![preedit("x")]);
        rig.fixture.idle(2);
        rig.fixture.frame(ending(other));
        rig.fixture.frame(vec![pointer::release(other), Event::WindowFocused(true)]);
        rig.fixture.idle(2);
        assert_eq!(rig.committed.borrow().is_empty(), how == "the window", "only the window being left keeps the cell open: {how}");
        // A second press elsewhere commits what is still open.
        rig.fixture.click_at(other + egui::vec2(COLUMN, 0.0)).idle(2);
        assert_eq!(*rig.committed.borrow(), [CellEdit::new(cell, "5x")], "left by {how}");
    }
}

#[trial]
fn text_composed_in_the_open_cell_is_kept_when_the_cell_or_the_window_is_left() {
    check_leaving_a_composition([
        ("a press", |at| vec![pointer::press(at)]),
        ("the window", |_| vec![Event::WindowFocused(false), Event::Ime(ImeEvent::Preedit { text: String::new(), active_range_chars: None })]),
    ]);
}

#[trial]
fn text_composed_in_the_open_cell_is_kept_when_the_cell_and_the_window_are_left_in_one_frame() {
    check_leaving_a_composition([
        ("a press, then the window", |at| vec![pointer::press(at), Event::WindowFocused(false)]),
        ("the window, then a press", |at| vec![Event::WindowFocused(false), pointer::press(at)]),
    ]);
}

fn preedit(text: &str) -> Event {
    Event::Ime(ImeEvent::Preedit { text: text.to_owned(), active_range_chars: None })
}

fn commit(text: &str) -> Event {
    Event::Ime(ImeEvent::Commit(text.to_owned()))
}

/// The frames for a point in the open cell and one in another cell, and the texts committed.
type EndsOnce<'a> = (fn(egui::Pos2, egui::Pos2) -> Vec<Vec<Event>>, &'a [&'a str]);

/// Sends each row's frames to the open cell, whose last character is selected: `frames` gives them for a point in the
/// open cell and one in another cell. Then checks that nothing opened a cell, and what is committed once a press
/// elsewhere closed what is still open.
fn check_ends_once(rows: &[EndsOnce]) {
    let cell = CellAt::new(5, 5);
    for (frames, committed) in rows {
        let mut rig = rig(None, CellSelection::cell(cell), 1.0);
        // The cell holds "55".
        rig.press(Key::F2, Modifiers::NONE);
        rig.press(Key::ArrowLeft, Modifiers::SHIFT);
        let centre = |at| rig.geometry.borrow().as_ref().expect("the grid showed").cell_rect(at).center();
        let other = centre(CellAt::new(2, 2));
        let frames = frames(centre(cell), other);
        rig.take_edits();
        for events in &frames {
            rig.fixture.frame(events.clone());
            rig.fixture.idle(1);
        }
        for event in frames.iter().flatten() {
            if let Event::PointerButton { pos, .. } = event {
                rig.fixture.frame(vec![pointer::release(*pos)]);
            }
        }
        rig.fixture.idle(2);
        let opened = rig.take_edits().into_iter().filter(|edit| matches!(edit, GridEdit::BeginEdit { .. })).count();
        assert_eq!(opened, 0, "a cell opened: {frames:?}");
        rig.fixture.click_at(other + egui::vec2(COLUMN, 0.0)).idle(2);
        let expected: Vec<_> = committed.iter().map(|text| CellEdit::new(cell, *text)).collect();
        assert_eq!(*rig.committed.borrow(), expected, "{frames:?}");
    }
}

/// A press ends the composition with its text kept: what the input method still sends for it goes into no cell.
#[trial]
fn a_late_commit_behind_a_press_goes_into_no_cell() {
    check_ends_once(&[
        (|_, other| vec![vec![preedit("x")], vec![pointer::moved(other), pointer::press(other), preedit(""), commit("x")]], &["5x"]),
        (|_, other| vec![vec![preedit("x")], vec![pointer::moved(other), pointer::press(other)], vec![preedit("")], vec![commit("x")]], &["5x"]),
    ]);
}

/// The same for a composition that starts in the press's own frame, on another cell and inside the open one.
#[trial]
fn a_late_commit_of_a_composition_started_beside_a_press_goes_into_no_cell() {
    check_ends_once(&[
        (|_, other| vec![vec![pointer::moved(other)], vec![preedit("x"), pointer::press(other)], vec![preedit(""), commit("x")]], &["5x"]),
        (|open, _| vec![vec![pointer::moved(open)], vec![preedit("x"), pointer::press(open)], vec![preedit(""), commit("x")]], &["5x"]),
    ]);
}

/// A commit in the frame of the key that closes the cell goes into that cell and opens none.
#[trial]
fn a_commit_beside_the_key_that_closes_the_cell_goes_into_that_cell() {
    check_ends_once(&[
        (|_, _| vec![vec![preedit("x")], vec![preedit(""), commit("x"), key_press(Key::Tab, Modifiers::NONE)]], &["5x"]),
        (|_, other| vec![vec![pointer::moved(other)], vec![preedit("x")], vec![preedit(""), commit("x"), pointer::press(other)]], &["5x"]),
    ]);
}

/// A press on another cell ends the composition for the input method too: text composed next goes into that cell, once.
#[trial]
fn text_composed_after_a_press_ended_a_composition_goes_into_the_pressed_cell() {
    let (cell, pressed) = (CellAt::new(5, 5), CellAt::new(2, 2));
    let mut rig = rig(None, CellSelection::cell(cell), 1.0);
    // The cell holds "55".
    rig.press(Key::F2, Modifiers::NONE);
    rig.press(Key::ArrowLeft, Modifiers::SHIFT);
    let other = rig.geometry.borrow().as_ref().expect("the grid showed").cell_rect(pressed).center();
    rig.fixture.frame(vec![pointer::moved(other)]);
    let mut reset = None;
    for events in [vec![preedit("x")], vec![pointer::press(other)], vec![pointer::release(other)], Vec::new()] {
        reset = rig.fixture.frame(events).ime().and_then(|ime| ime.reset).or(reset);
    }
    let request_id = reset.expect("the input method is asked to drop its composition");
    for events in [vec![Event::ImeResetCompleted { request_id }], vec![preedit("n")], vec![preedit(""), commit("n")]] {
        rig.fixture.frame(events);
    }
    // An Enter right behind a commit is taken for the key that confirmed it.
    rig.fixture.idle(2);
    rig.press(Key::Enter, Modifiers::NONE);
    assert_eq!(*rig.committed.borrow(), [CellEdit::new(cell, "5x"), CellEdit::new(pressed, "n")]);
}

/// Composing text counts as typed when an arrow asks whether a formula waits for a reference.
#[trial]
fn an_arrow_while_composing_in_a_formula_reads_the_text_as_shown() {
    let cell = CellAt::new(5, 5);
    // Whether F2 opens the cell and the last typed character is selected, what is typed and composed, the arrow, what is
    // typed behind it.
    for (edit, typed, composed, arrow, behind, written) in
        [(true, "=0", "7", Key::ArrowLeft, "9", "=97"), (false, "=", "7", Key::ArrowUp, "", "=7"), (false, "=1", "+", Key::ArrowUp, "", "=1+$F$5")]
    {
        let mut rig = rig(None, CellSelection::cell(cell), 1.0);
        if edit {
            // The cell holds "55".
            rig.press(Key::F2, Modifiers::NONE);
            rig.press(Key::Backspace, Modifiers::NONE);
            rig.press(Key::Backspace, Modifiers::NONE);
        }
        rig.fixture.type_text(typed).idle(2);
        if edit {
            rig.press(Key::ArrowLeft, Modifiers::SHIFT);
        }
        rig.fixture.frame(vec![preedit(composed)]);
        rig.fixture.idle(2);
        rig.press(arrow, Modifiers::NONE);
        rig.fixture.type_text(behind).idle(2);
        rig.press(Key::Enter, Modifiers::NONE);
        assert_eq!(*rig.committed.borrow(), [CellEdit::new(cell, written)], "{composed:?} composed in {typed:?}");
    }
}

/// A caret move or a selection while composing acts on the text as shown: the composition ends, its text in the cell once,
/// also when the input method ends it or goes on with it in the same frame.
#[trial]
fn a_caret_move_or_a_selection_while_composing_in_the_open_cell_keeps_its_text_once() {
    let cell = CellAt::new(5, 5);
    let key = |key, modifiers| move |_: &Rig| vec![key_press(key, modifiers)];
    let select = |anchor, focus| move |rig: &Rig| vec![rig.request_selection(anchor, focus)];
    let copy_and_left = |_: &Rig| vec![Event::Copy, key_press(Key::ArrowLeft, Modifiers::NONE)];
    let typed = |text: &'static str| move |_: &Rig| vec![Event::Text(text.to_owned())];
    let copy_and_type = |_: &Rig| vec![Event::Copy, Event::Text("a".to_owned())];
    let select_and_type = |rig: &Rig| vec![rig.request_selection(1, 0), Event::Text("a".to_owned())];
    let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    // What is composed behind the "55" of the cell, the move or selection, what the input method sends behind it in the same
    // frame, and in the next, and what the cell holds once "9" is typed.
    type Row<'a> = (&'a str, &'a dyn Fn(&Rig) -> Vec<Event>, Vec<Event>, Vec<Event>, &'a str);
    let rows: [Row; 18] = [
        ("x", &key(Key::ArrowLeft, shift), vec![], vec![], "559"),
        ("x", &key(Key::ArrowLeft, none), vec![], vec![], "559x"),
        ("x", &key(Key::ArrowLeft, none), vec![preedit(""), commit("x")], vec![], "559x"),
        ("x", &key(Key::ArrowLeft, none), vec![], vec![preedit(""), commit("x")], "559x"),
        ("x", &copy_and_left, vec![preedit(""), commit("x")], vec![], "559x"),
        ("x", &select(0, 0), vec![], vec![preedit(""), commit("x")], "955x"),
        ("x", &select(0, 0), vec![commit("x")], vec![], "955x"),
        ("x", &select(1, 0), vec![preedit(""), commit("x")], vec![], "95x"),
        ("x", &select(0, 0), vec![preedit("xy")], vec![preedit(""), commit("xy")], "955xy"),
        ("ka", &select(4, 4), vec![preedit(""), commit("か")], vec![], "55か9"),
        ("ka", &select(3, 3), vec![preedit(""), commit("か")], vec![], "55か9"),
        ("ka", &select(3, 1), vec![], vec![], "59a"),
        // A typed text takes the composing text's place, as the web sends the end of a composition. What comes behind it is
        // the next composition, unless something in front of it has ended this one.
        ("x", &typed("x"), vec![], vec![commit("")], "55x9"),
        ("x", &typed("a"), vec![preedit("xy")], vec![preedit(""), commit("xy")], "55axy9"),
        ("x", &typed("a"), vec![preedit(""), commit("xy")], vec![], "55axy9"),
        ("x", &copy_and_type, vec![preedit("xy")], vec![preedit(""), commit("xy")], "55axy9"),
        ("x", &select_and_type, vec![preedit(""), commit("x")], vec![], "a95x"),
        ("x", &select_and_type, vec![preedit("xy")], vec![preedit(""), commit("xy")], "a95xy"),
    ];
    for (row, (composed, acts, beside, behind, written)) in rows.into_iter().enumerate() {
        let mut rig = rig(None, CellSelection::cell(cell), 1.0);
        rig.press(Key::F2, Modifiers::NONE);
        rig.fixture.frame(vec![preedit(composed)]);
        rig.fixture.idle(2);
        let mut events = acts(&rig);
        events.extend(beside);
        rig.fixture.frame(events);
        rig.fixture.frame(behind);
        rig.fixture.idle(2);
        rig.fixture.type_text("9").idle(2);
        let other = rig.geometry.borrow().as_ref().expect("the grid showed").cell_rect(CellAt::new(2, 2)).center();
        rig.fixture.click_at(other).idle(2);
        assert_eq!(*rig.committed.borrow(), [CellEdit::new(cell, written)], "row {row}");
    }
}

/// A selection stays on its characters when the input method deletes text around the composing text in the same frame.
#[trial]
fn a_selection_beside_a_deletion_around_the_composing_text_stays_on_its_characters() {
    let cell = CellAt::new(5, 5);
    // "か" is composed between the two 5s of the cell and committed as "kana". The selection in the text as shown, how much
    // is deleted before and after it, and what the cell holds once "9" is typed.
    let rows = [
        ((1, 0), (0, 0), "9kana5"),
        ((1, 0), (1, 0), "9kana5"),
        ((1, 1), (1, 0), "9kana5"),
        ((0, 1), (0, 1), "9kana"),
        ((2, 2), (0, 1), "5kana9"),
        ((3, 2), (0, 1), "5kana9"),
        ((3, 2), (1, 0), "kana9"),
        ((3, 0), (1, 1), "9"),
    ];
    for ((anchor, focus), (before_chars, after_chars), written) in rows {
        let mut rig = rig(None, CellSelection::cell(cell), 1.0);
        rig.press(Key::F2, Modifiers::NONE);
        rig.press(Key::ArrowLeft, Modifiers::NONE);
        rig.fixture.frame(vec![preedit("か")]);
        rig.fixture.idle(2);
        let select = rig.request_selection(anchor, focus);
        let delete = Event::Ime(ImeEvent::DeleteSurrounding { before_chars, after_chars });
        rig.fixture.frame(vec![select, delete, preedit(""), commit("kana")]);
        rig.fixture.idle(2);
        rig.fixture.type_text("9").idle(2);
        let other = rig.geometry.borrow().as_ref().expect("the grid showed").cell_rect(CellAt::new(2, 2)).center();
        rig.fixture.click_at(other).idle(2);
        assert_eq!(*rig.committed.borrow(), [CellEdit::new(cell, written)], "{anchor}..{focus}, {before_chars} and {after_chars} deleted");
    }
}

/// An arrow that leaves the cell ends the composition in its own frame: its text stays in that cell, and nothing the input
/// method sends later goes into the next one.
#[trial]
fn an_arrow_that_leaves_the_cell_keeps_the_composed_text_in_it() {
    let cell = CellAt::new(5, 5);
    for typed in ["=", "=1", "7"] {
        for key in [Key::ArrowRight, Key::ArrowUp, Key::PageDown] {
            let mut rig = rig(None, CellSelection::cell(cell), 1.0);
            rig.fixture.type_text(typed).idle(2);
            rig.fixture.frame(vec![preedit("x")]);
            rig.take_edits();
            // Each in the very next frame.
            for event in [key_press(key, Modifiers::NONE), preedit(""), commit("x")] {
                rig.fixture.frame(vec![event]);
            }
            rig.fixture.idle(2);
            assert!(rig.take_edits().is_empty(), "no other cell opens: {typed:?}, {key:?}");
            assert_eq!(*rig.committed.borrow(), [CellEdit::new(cell, format!("{typed}x"))], "{typed:?}, {key:?}");
        }
    }
}

/// The column resizes among `edits`, as the column and the kind of event, in order.
fn resize_steps(edits: Vec<GridEdit>) -> Vec<(u32, &'static str)> {
    edits
        .into_iter()
        .filter_map(|edit| match edit {
            GridEdit::ResizeColumn { column, width, .. } => Some((
                column,
                match width {
                    EditEvent::Begin { .. } => "begin",
                    EditEvent::Update { .. } => "update",
                    EditEvent::Commit { .. } => "commit",
                    EditEvent::Cancel { .. } => "cancel",
                    _ => "other",
                },
            )),
            _ => None,
        })
        .collect()
}

/// With headings off and `ColumnEdges::Cells`, a column's end edge over the cells resizes it as one gesture that Esc
/// cancels; a press beside it selects the cell. With `ColumnEdges::Headers` the same drag only selects, and with
/// headings on the header edge resizes.
#[trial]
fn a_cell_edge_resizes_its_column_in_a_sheet_without_headings() {
    let edge = || PartKey::new("column_edge").at(1);
    let headless = |edges: ColumnEdges| rig_with(None, a1(), 1.0, move |grid| grid.headings(false).column_edges(edges));

    let mut cells = headless(ColumnEdges::Cells);
    let from = cells.part_rect(edge()).center();
    cells.drag_part(edge(), Vec2::X * 30.0);
    let steps = resize_steps(cells.take_edits());
    assert_eq!(steps.first(), Some(&(1, "begin")), "{steps:?}");
    assert_eq!(steps.last(), Some(&(1, "commit")), "{steps:?}");
    assert!(steps.contains(&(1, "update")) && steps.iter().all(|(column, _)| *column == 1), "{steps:?}");

    cells.fixture.drag_hold_at(from, Vec2::X * 30.0);
    cells.fixture.key(Key::Escape, Modifiers::NONE);
    cells.fixture.release_at(from + Vec2::X * 30.0);
    let steps = resize_steps(cells.take_edits());
    assert_eq!(steps.first(), Some(&(1, "begin")), "{steps:?}");
    assert!(steps.contains(&(1, "cancel")) && !steps.contains(&(1, "commit")), "Esc cancels the drag: {steps:?}");

    let beside = from - Vec2::X * (COLUMN / 2.0);
    cells.fixture.click_at(beside).idle(2);
    assert_eq!(cells.active(), Some(cells.cell_under(beside)), "a press beside the edge selects the cell");
    assert!(resize_steps(cells.take_edits()).is_empty(), "a press beside the edge resizes nothing");

    let mut headers = headless(ColumnEdges::Headers);
    headers.fixture.drag_at(from, Vec2::X * 30.0);
    assert!(resize_steps(headers.take_edits()).is_empty(), "no edge over the cells with ColumnEdges::Headers");
    assert_eq!(headers.active(), Some(headers.cell_under(from)), "the drag selects the cell instead");

    let mut with_headings = rig(None, a1(), 1.0);
    with_headings.drag_part(edge(), Vec2::X * 30.0);
    let steps = resize_steps(with_headings.take_edits());
    assert_eq!(steps.first(), Some(&(1, "begin")), "{steps:?}");
    assert_eq!(steps.last(), Some(&(1, "commit")), "{steps:?}");
}

/// A drag whose only move arrives in its release's frame still resizes: the drag starts where the pointer already is.
/// Esc on a running resize reports the width it started from.
#[trial]
fn an_edge_drag_moved_only_in_its_release_frame_resizes_and_esc_reports_the_start() {
    let mut rig = rig(None, a1(), 1.0);
    let from = rig.part_rect(PartKey::new("column_edge").at(1)).center();
    let to = from + Vec2::X * 30.0;
    rig.fixture.frame(vec![pointer::moved(from)]);
    rig.fixture.frame(vec![pointer::press(from)]);
    rig.fixture.frame(vec![pointer::moved(to), pointer::release(to)]);
    rig.fixture.idle(2);
    let widths = |edits: Vec<GridEdit>| {
        edits.into_iter().find_map(|edit| match edit {
            GridEdit::ResizeColumn { width: EditEvent::Commit { before: Mixed::Same(before), after, .. }, .. } => Some((before, after)),
            _ => None,
        })
    };
    let (before, after) = widths(rig.take_edits()).expect("the release commits a resize");
    assert!(after > before, "the column grew by the drag: {before} -> {after}");

    rig.fixture.drag_hold_at(from, Vec2::X * 30.0);
    rig.fixture.key(Key::Escape, Modifiers::NONE);
    rig.fixture.release_at(to);
    let cancelled = rig.take_edits().into_iter().find_map(|edit| match edit {
        GridEdit::ResizeColumn { width: EditEvent::Cancel { before, .. }, .. } => Some(before),
        _ => None,
    });
    assert_eq!(cancelled, Some(Some(Mixed::Same(before))), "the cancel names the width the drag started from (the sheet keeps its widths)");
}

/// A fill, a move or a resize by dragging is canceled when the sheet loses cells that it starts from or fills, or the line
/// that it resizes. It goes on when the sheet loses other cells.
#[trial]
fn a_drag_ends_when_the_sheet_loses_its_cells() {
    let fill = PartKey::new("fill_handle").into();
    let border = PartKey::new("range_border").at(0);
    let column = PartKey::new("column_edge").at(3);
    let row = PartKey::new("row_edge").at(3);
    let right = Vec2::new(COLUMN / 2.0, -ROW / 2.0);
    let drags = [
        (fill, Vec2::Y * ROW, (6, 3), true),
        (fill, Vec2::Y * ROW, (6, 4), false),
        (fill, right, (6, 4), true),
        (border, -Vec2::Y * ROW, (6, 3), true),
        (border, -Vec2::Y * ROW, (6, 4), false),
        (column, Vec2::X * 16.0, (6, 3), true),
        (column, Vec2::X * 16.0, (6, 4), false),
        (row, Vec2::Y * 16.0, (3, 5), true),
    ];
    let bounds = |edits: Vec<GridEdit>| -> Vec<EditEvent<Option<f32>>> {
        edits
            .into_iter()
            .filter_map(|edit| {
                let event = match edit {
                    GridEdit::Fill { range, .. } => range.map(|_| None),
                    GridEdit::MoveCells { to, .. } => to.map(|_| None),
                    GridEdit::ResizeColumn { column: 3, width, .. } => width.map(|_| None),
                    GridEdit::ResizeRow { row: 3, height, .. } => height.map(Some),
                    _ => return None,
                };
                (!matches!(event, EditEvent::Update { .. })).then_some(event)
            })
            .collect()
    };
    let first = CellAt::new(1, 1);
    for (part, by, smaller, canceled) in drags {
        let (mut rig, size) = resizable_rig(first);
        rig.state.borrow_mut().selection = CellSelection::range(CellRange::cells(first, CellAt::new(2, 3)));
        rig.fixture.idle(2);
        let from = rig.part_rect(part).center();
        let to = from + by;
        rig.fixture.frame(vec![pointer::moved(from)]);
        rig.fixture.frame(vec![pointer::press(from)]);
        rig.fixture.frame(vec![pointer::moved(to)]);
        let began = bounds(rig.take_edits());
        let [EditEvent::Begin { id, before, .. }] = began.as_slice() else { panic!("a drag began once on {part:?}: {began:?}") };

        size.set(smaller);
        let further = to + by * 0.5;
        rig.fixture.frame(vec![pointer::moved(further)]);
        rig.fixture.frame(vec![pointer::release(further)]);
        rig.fixture.idle(2);
        let ended = bounds(rig.take_edits());
        let as_expected = match ended.as_slice() {
            [EditEvent::Cancel { id: ended, reason: CancelReason::HostChanged, before: restored, .. }] => {
                canceled && ended == id && restored.as_ref() == Some(before)
            }
            [EditEvent::Commit { id: ended, .. }] => !canceled && ended == id,
            _ => false,
        };
        assert!(as_expected, "{part:?} in a sheet of {smaller:?}: {ended:?}");
    }
}

/// A drag over headers that extends the range from a line which the sheet loses goes on from the last line that is left.
#[trial]
fn a_drag_over_headers_goes_on_from_the_last_line_left() {
    for (header, step, smaller, lines) in [
        ("row_header", Vec2::Y * ROW, (4, 5), CellRange::cells(CellAt::new(2, 0), CellAt::new(3, 4))),
        ("column_header", Vec2::X * COLUMN, (6, 4), CellRange::cells(CellAt::new(0, 2), CellAt::new(5, 3))),
    ] {
        let (mut rig, size) = resizable_rig(CellAt::new(4, 4));
        let from = rig.part_rect(PartKey::new(header).at(1)).center();
        rig.fixture.hold(Modifiers::SHIFT).drag_hold_at(from, step * 2.0);
        size.set(smaller);
        rig.fixture.frame(vec![pointer::moved(from + step)]);
        rig.fixture.release_at(from + step).hold(Modifiers::NONE).idle(2);
        assert_eq!(rig.state.borrow().selection.ranges(), [lines], "a drag from the {header} 1 to 3 and back to 2");
    }
}

/// A drag that starts on a header of a sheet without cells selects nothing, also when the cells return before it ends.
#[trial]
fn a_header_drag_from_a_sheet_without_cells_selects_nothing() {
    for (header, step, empty) in [("row_header", Vec2::Y * ROW, (6, 0)), ("column_header", Vec2::X * COLUMN, (0, 5))] {
        let active = CellAt::new(4, 3);
        let (mut rig, size) = resizable_rig(active);
        size.set(empty);
        rig.fixture.idle(1);
        let from = rig.part_rect(PartKey::new(header).at(1)).center();
        rig.fixture.drag_hold_at(from, step);
        size.set((6, 5));
        rig.fixture.frame(vec![pointer::moved(from + step * 2.0)]);
        rig.fixture.release_at(from + step * 2.0).idle(2);
        assert_eq!(rig.state.borrow().selection, CellSelection::cell(active), "a drag from the {header} of a sheet of {empty:?}");
    }
}

/// A jump to a cell that the sheet does not have goes nowhere: neither the active cell nor the reference of an open
/// formula moves.
#[trial]
fn a_jump_past_the_sheet_goes_nowhere() {
    let first = CellAt::new(0, 0);
    for edge in [CellAt::new(0, 5), CellAt::new(6, 0)] {
        let mut rig = rig_over(move || Short { edge: Some(edge), ..Short::new(6, 5) }, CellSelection::cell(first), 1.0, |grid| grid);
        rig.press(Key::ArrowRight, Modifiers::COMMAND);
        assert_eq!(rig.active(), Some(first), "a jump to {edge:?}");
        rig.fixture.type_text("=");
        rig.fixture.idle(2);
        rig.press(Key::ArrowRight, Modifiers::NONE);
        rig.press(Key::ArrowRight, Modifiers::COMMAND);
        rig.press(Key::Enter, Modifiers::NONE);
        assert_eq!(rig.committed.borrow().as_slice(), [CellEdit::new(first, "=$B$1")], "a jump to {edge:?}");
    }
}

/// A range dragged by its border past the last row and column stops at the edge of the sheet as a whole. A release after
/// the sheet got smaller puts it at the edge of the smaller sheet.
#[trial]
fn a_moved_range_stays_whole_in_the_sheet() {
    let (block, row) = ((CellAt::new(1, 1), CellAt::new(2, 3)), (CellAt::new(1, 0), CellAt::new(1, 4)));
    for ((first, last), at_edge, size_at_release, to) in [
        (block, CellAt::new(4, 2), (6, 5), CellAt::new(4, 2)),
        (block, CellAt::new(4, 2), (4, 5), CellAt::new(2, 2)),
        (block, CellAt::new(4, 2), (6, 4), CellAt::new(4, 1)),
        (row, CellAt::new(5, 0), (6, 5), CellAt::new(5, 0)),
    ] {
        let (mut rig, size) = resizable_rig(first);
        rig.state.borrow_mut().selection = CellSelection::range(CellRange::cells(first, last));
        rig.fixture.idle(2);
        let (from, by) = (rig.part_rect(PartKey::new("range_border").at(0)).center(), Vec2::new(4.0 * COLUMN, 5.0 * ROW));
        rig.fixture.drag_hold_at(from, by);
        size.set(size_at_release);
        rig.fixture.release_at(from + by);
        rig.fixture.idle(2);
        let (mut targets, mut dropped) = (Vec::new(), Vec::new());
        for edit in rig.take_edits() {
            match edit {
                GridEdit::MoveCells { to: EditEvent::Update { value, .. }, .. } => targets.push(value),
                GridEdit::MoveCells { to: EditEvent::Commit { after, .. }, .. } => dropped.push(after),
                _ => {}
            }
        }
        let inside = |target: &CellAt<u32>| target.row <= at_edge.row && target.column <= at_edge.column;
        assert!(targets.iter().all(inside) && targets.last() == Some(&at_edge), "{first:?} to {last:?} went over {targets:?}");
        assert_eq!(dropped, [to], "{first:?} to {last:?} in a sheet of {size_at_release:?}");
        let end = CellAt::new(to.row + last.row - first.row, to.column + last.column - first.column);
        assert_eq!(rig.state.borrow().selection.ranges(), [CellRange::cells(to, end)], "the dropped range is selected");
    }
}

/// The test sheet, recording the rows whose cells it paints.
struct Painted {
    sheet: Sheet,
    rows: Rc<RefCell<BTreeSet<u32>>>,
}

impl GridModel for Painted {
    fn rows(&self) -> &LineIndex {
        self.sheet.rows()
    }

    fn columns(&self) -> &LineIndex {
        self.sheet.columns()
    }

    fn last_used(&self) -> CellAt<u32> {
        self.sheet.last_used()
    }

    fn paint_cell(&self, ui: &mut PaintUi<'_>, rect: Rect, cell: CellAt<u32>, zoom: f32) {
        self.rows.borrow_mut().insert(cell.row);
        self.sheet.paint_cell(ui, rect, cell, zoom);
    }

    fn cell_text(&self, cell: CellAt<u32>) -> String {
        self.sheet.cell_text(cell)
    }
}

/// A pass runs only the rows in view: a row holds no stops and its height is exact, so no row out of view needs to
/// run before it scrolls in.
#[trial]
fn a_pass_runs_only_the_rows_in_view() {
    const ROOM: Vec2 = Vec2::new(400.0, 300.0);
    let painted = Rc::new(RefCell::new(BTreeSet::new()));
    let rows = painted.clone();
    let state = RefCell::new(GridState::new(a1(), 1.0));
    let mut fixture = Fixture::new(move |ui| {
        let model = Painted { sheet: Sheet::new(None, Rc::new(Cell::new(1.0))), rows: rows.clone() };
        let mut shown = state.borrow().clone();
        CellGrid::new("Sheet", &model, &mut shown).show_sheet(ui);
        *state.borrow_mut() = shown;
    });
    fixture.room(ROOM).settle();
    painted.borrow_mut().clear();
    fixture.idle(1);
    let painted = painted.borrow();
    assert!(painted.contains(&0), "the first row is in view");
    let in_view = (ROOM.y / ROW).ceil() as u32;
    assert!(painted.iter().all(|&row| row < in_view), "rows past the view ran: {painted:?}");
}

/// A short sheet that records the rows it paints, and that is asked only about cells it has.
struct Short {
    rows: LineIndex,
    columns: LineIndex,
    /// The number of frozen rows and columns.
    frozen: (u32, u32),
    merges: Vec<CellRange<u32>>,
    /// The cell that `data_edge` names, also one that the sheet does not have. `None` names the edge of the sheet.
    edge: Option<CellAt<u32>>,
    painted: Rc<RefCell<BTreeSet<u32>>>,
}

impl Short {
    fn new(rows: u32, columns: u32) -> Self {
        Short {
            rows: LineIndex::uniform(ROW, rows),
            columns: LineIndex::uniform(COLUMN, columns),
            frozen: (0, 0),
            merges: Vec::new(),
            edge: None,
            painted: Rc::default(),
        }
    }

    fn check(&self, cell: CellAt<u32>) {
        assert!(cell.row < self.rows.count() && cell.column < self.columns.count(), "the sheet has no cell {cell:?}");
    }
}

impl GridModel for Short {
    fn rows(&self) -> &LineIndex {
        &self.rows
    }

    fn columns(&self) -> &LineIndex {
        &self.columns
    }

    fn frozen(&self) -> (u32, u32) {
        self.frozen
    }

    fn merges(&self) -> &[CellRange<u32>] {
        &self.merges
    }

    fn data_edge(&self, from: CellAt<u32>, direction: CellDirection) -> CellAt<u32> {
        self.check(from);
        if let Some(edge) = self.edge {
            return edge;
        }
        match direction {
            CellDirection::Up => CellAt::new(0, from.column),
            CellDirection::Down => CellAt::new(self.rows.count() - 1, from.column),
            CellDirection::Left => CellAt::new(from.row, 0),
            _ => CellAt::new(from.row, self.columns.count() - 1),
        }
    }

    fn last_used(&self) -> CellAt<u32> {
        self.check(CellAt::new(0, 0));
        CellAt::new(4, 1)
    }

    fn paint_cell(&self, ui: &mut PaintUi<'_>, rect: Rect, cell: CellAt<u32>, zoom: f32) {
        self.check(cell);
        let width = (self.columns.total() - self.columns.start(cell.column)) as f32 * zoom;
        let height = (self.rows.total() - self.rows.start(cell.row)) as f32 * zoom;
        assert!(rect.width() <= width + 0.5 && rect.height() <= height + 0.5, "cell {cell:?} paints past the sheet");
        self.painted.borrow_mut().insert(cell.row);
        ui.draw().text(rect, &TextRun::new(self.cell_text(cell)).elide());
    }

    fn cell_text(&self, cell: CellAt<u32>) -> String {
        self.check(cell);
        format!("{}", cell.row * 10 + cell.column)
    }
}

/// A sheet with the natural height shows every row, though its room holds fewer, and owns no scroll: a sheet inside a
/// scrolling dialog body (a chart's data) leaves the scrolling to the body.
#[trial]
fn a_sheet_with_the_natural_height_shows_every_row() {
    const ROOM: Vec2 = Vec2::new(400.0, ROW * 2.0);
    let painted = Rc::new(RefCell::new(BTreeSet::new()));
    let rows = painted.clone();
    let state = RefCell::new(GridState::new(a1(), 1.0));
    let mut fixture = Fixture::new(move |ui| {
        let model = Short { painted: rows.clone(), ..Short::new(5, 2) };
        let mut shown = state.borrow().clone();
        CellGrid::new("Sheet", &model, &mut shown).headings(false).natural_height(true).show_sheet(ui);
        *state.borrow_mut() = shown;
    });
    fixture.room(ROOM).settle();
    painted.borrow_mut().clear();
    fixture.idle(1);
    assert_eq!(painted.borrow().len(), 5, "every row is shown: {:?}", painted.borrow());
}

/// A header row higher than the shared one.
static TALL_HEADER: Adjust<CellGridStyle> = Adjust::new("test.tall-header", |style, _| style.sheet.column_header += 10.0);

/// A sheet sized from its rows grows with the header row, so an adjusted one takes no room from the cells.
#[trial]
fn a_natural_height_holds_an_adjusted_header_row() {
    let heights = Rc::new(Cell::new([0.0; 2]));
    let out = heights.clone();
    let states = RefCell::new([GridState::new(a1(), 1.0), GridState::new(a1(), 1.0)]);
    let mut fixture = Fixture::new(move |ui| {
        let model = Short::new(5, 2);
        let mut states = states.borrow_mut();
        let [plain, tall] = &mut *states;
        let sheet = |ui: &mut egui::Ui, name: &str, state: &mut GridState| {
            CellGrid::new(name.to_owned(), &model, state).natural_height(true).show_sheet(ui).collection.response.rect.height()
        };
        out.set([sheet(ui, "Plain", plain), with_env(ui, |scope| _ = scope.adjust(&TALL_HEADER), |ui| sheet(ui, "Tall", tall))]);
    });
    fixture.settle();
    let [plain, tall] = heights.get();
    assert!((tall - plain - 10.0).abs() < 0.5, "{tall} against {plain}");
}

/// The headers of a sheet are the padding of its style and count once in its size: a sheet in a room shorter or narrower
/// than its cells, above a list that shares its height, and in a row sized from its content.
#[trial]
fn a_sheets_headers_count_once_in_its_size() {
    use craft_ui::contract::{Props as _, ShowCollection as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::{Row, Stack};
    use craft_ui::list::{List, ListRow};
    use egui::{UiBuilder, pos2, vec2};

    #[derive(Clone, Copy, Debug)]
    enum Host {
        Stack,
        AboveList,
        ContentRow,
    }
    /// The room, the host, the sizing and the size of a sheet of five rows and four columns.
    const CASES: [(Vec2, Host, Sizing, Vec2); 5] = [
        (vec2(300.0, 110.0), Host::Stack, Sizing::Content, vec2(277.0, 110.0)),
        (vec2(300.0, 115.0), Host::Stack, Sizing::FillWidth, vec2(300.0, 115.0)),
        (vec2(300.0, 40.0), Host::AboveList, Sizing::Fill, vec2(300.0, 18.0)),
        (vec2(150.0, 300.0), Host::ContentRow, Sizing::Fill, vec2(171.0, 120.0)),
        (vec2(150.0, 300.0), Host::ContentRow, Sizing::FillWidth, vec2(171.0, 120.0)),
    ];
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shown = CASES.into_iter().enumerate().map(|(at, (room, host, sizing, _))| {
            let sheet = |ui: &mut egui::Ui| {
                let model = Short::new(5, 4);
                let mut state = GridState::new(a1(), 1.0);
                CellGrid::new("Sheet", &model, &mut state).sizing(sizing).show_sheet(ui).collection.response.rect.size()
            };
            let builder = UiBuilder::new().max_rect(Rect::from_min_size(pos2(0.0, at as f32 * 320.0), room)).id_salt(at);
            let size = ui.scope_builder(builder, |ui| match host {
                Host::Stack => Stack::new().fill().show(ui, |ui, _| sheet(ui)).inner,
                Host::ContentRow => Row::new().sizing(Sizing::Content).show(ui, |ui, _| sheet(ui)).inner,
                Host::AboveList => {
                    let both = |ui: &mut egui::Ui| {
                        let size = sheet(ui);
                        let keys = [0_usize, 1];
                        let rows = craft_behavior::keyed(&keys, |key: &usize| *key);
                        let _ = List::new("List").sizing(Sizing::Fill).show_items(ui, &rows, &mut |_, _| ListRow::new("Row"));
                        size
                    };
                    Stack::new().fill().show(ui, |ui, _| both(ui)).inner
                }
            });
            size.inner.expect("the sheet shows")
        });
        *seen.borrow_mut() = shown.collect();
    });
    fixture.room(vec2(400.0, 1700.0)).settle();
    for ((room, host, sizing, size), got) in CASES.into_iter().zip(out.borrow().iter()) {
        assert!((size - *got).abs().max_elem() < 0.01, "{sizing:?} in {room:?}, {host:?}: {got:?}, not {size:?}");
    }
}

/// A sheet with the natural height in a form's custom row is measured at its full size: every row shows and a button
/// under it stands inside the row, as in a chart's data dialog.
#[trial]
fn a_natural_height_sheet_in_a_custom_row_keeps_its_rows_and_what_follows() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    use craft_ui::layout_components::Stack;
    use craft_ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog};
    use std::sync::{Arc, Mutex};

    const ROWS: u32 = 5;
    let state = Arc::new(Mutex::new(GridState::new(a1(), 1.0)));
    let mut fixture = Fixture::new(move |ui| {
        let state = state.clone();
        let rows = vec![
            Param::custom("data", "Data", move |ui, _, _| {
                Stack::new()
                    .show(ui, |ui, _| {
                        let model = Short::new(ROWS, 4);
                        let mut state = state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        CellGrid::new("Sheet", &model, &mut state).headings(false).natural_height(true).show_sheet(ui);
                        Button::new("Add Row").show(ui);
                    })
                    .output
            })
            .full_width(),
        ];
        let mut fields = DialogFields::new();
        ParamDialog::new("chart", "Chart", rows).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.room(Vec2::new(1000.0, 800.0)).settle();
    let sheet = fixture.by_label("Sheet").expect("the sheet").rect;
    let add = fixture.by_label("Add Row").expect("the button").rect;
    assert!(sheet.height() >= ROW * ROWS as f32 && sheet.width() >= COLUMN * 4.0, "the sheet takes its full size: {sheet:?}");
    assert!(craft_ui::testing::relations::above(sheet, add), "the button stands under the sheet: {sheet:?} over {add:?}");
    let dialog = fixture.by_label("Chart").expect("the dialog").rect;
    assert!(craft_ui::testing::relations::inside(add, dialog), "the button is inside the dialog: {add:?} in {dialog:?}");
}

/// A dialog around a sheet that has the keys, with the first two rows selected.
struct SheetDialog {
    fixture: Fixture,
    state: Rc<RefCell<GridState>>,
    open: Rc<Cell<bool>>,
    /// Whether the mark of a copied range is drawn. An edit of the grid clears it.
    marked: Rc<Cell<bool>>,
}

impl SheetDialog {
    fn new(marked: bool) -> Self {
        use craft_ui::contract::{Bind, ShowContainer as _};
        use craft_ui::dialog::Dialog;

        let state = Rc::new(RefCell::new(GridState::new(a1(), 1.0)));
        let (open, marked) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(marked)));
        let (shown_state, shown_open, shown_marked) = (state.clone(), open.clone(), marked.clone());
        let mut fixture = Fixture::new(move |ui| {
            let model = Short::new(5, 4);
            let copied = [CellRange::cells(CellAt::new(0, 0), CellAt::new(1, 0))];
            let mark: &[CellRange<u32>] = if shown_marked.get() { &copied } else { &[] };
            let mut state = shown_state.borrow_mut();
            let mut opened = shown_open.get();
            let _ = Dialog::new("Data").collection_body().opened(Bind::bound(&mut opened)).show(ui, |ui, _| {
                let out = CellGrid::new("Sheet", &model, &mut state).copy_mark(mark).default_stop().show_sheet(ui);
                if out.edits.iter().any(|edit| matches!(edit, GridEdit::ClearCopyMark)) {
                    shown_marked.set(false);
                }
            });
            shown_open.set(opened);
        });
        fixture.room(Vec2::new(1000.0, 800.0)).settle();
        fixture.key(Key::ArrowDown, Modifiers::SHIFT).idle(2);
        let rows = state.borrow().selection.ranges().first().map(|range| range.rows());
        assert_eq!(rows, Some(0..=1), "the sheet has the keys");
        Self { fixture, state, open, marked }
    }
}

/// Escape first ends the edit of a cell, then removes the mark of a copied range. In a sheet at rest it closes the dialog
/// around it, and the sheet keeps its selection.
#[trial]
fn escape_in_a_sheet_at_rest_closes_the_dialog_around_it() {
    let SheetDialog { mut fixture, state, open, marked } = SheetDialog::new(true);
    let selected = state.borrow().selection.clone();
    fixture.key(Key::F2, Modifiers::NONE).idle(2);
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(open.get() && marked.get(), "the first Escape ends the edit of the cell");
    fixture.key(Key::Escape, Modifiers::SHIFT).idle(2);
    assert!(open.get() && marked.get(), "Shift+Escape leaves the dialog open while a copied range is marked");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(open.get() && !marked.get(), "the next Escape removes the mark");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert!(!open.get(), "Escape in the sheet at rest closes the dialog");
    assert_eq!(state.borrow().selection, selected, "the selection stays");
}

/// The Escape that ends End mode leaves the dialog around the sheet open, in a later frame than the End and in the same
/// one. The next Escape closes the dialog.
#[trial]
fn escape_in_end_mode_leaves_the_dialog_open_once() {
    for same_frame in [false, true] {
        let SheetDialog { mut fixture, open, .. } = SheetDialog::new(false);
        if same_frame {
            fixture.frame(vec![key_press(Key::End, Modifiers::NONE), key_press(Key::Escape, Modifiers::NONE)]);
            fixture.frame(vec![key_release(Key::End, Modifiers::NONE), key_release(Key::Escape, Modifiers::NONE)]).idle(2);
        } else {
            fixture.key(Key::End, Modifiers::NONE).idle(2);
            fixture.key(Key::Escape, Modifiers::NONE).idle(2);
        }
        assert!(open.get(), "Escape ends End mode, same frame: {same_frame}");
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);
        assert!(!open.get(), "the next Escape closes the dialog, same frame: {same_frame}");
    }
}

/// Alt+Enter and Ctrl+Enter open the active cell's editor, as F2 does.
#[trial]
fn alt_or_ctrl_enter_opens_the_active_cell() {
    for modifiers in [Modifiers::ALT, Modifiers::CTRL] {
        let mut rig = rig(None, a1(), 1.0);
        rig.press(Key::Enter, modifiers);
        assert!(rig.take_edits().iter().any(|edit| matches!(edit, GridEdit::BeginEdit { typed: None, .. })), "{modifiers:?}+Enter opens the editor");
        assert_eq!(rig.active(), Some(CellAt::new(0, 0)), "{modifiers:?}+Enter does not advance");
    }
}

/// Shift+click on a column header extends the current range from the anchor's column; Cmd+click adds the whole
/// column as a new range.
#[trial]
fn header_shift_click_extends_and_cmd_click_adds_a_whole_line() {
    let mut rig = rig(None, a1(), 1.0);
    let column = |at: u64| PartKey::new("column_header").at(at);
    rig.click_part(column(1), Modifiers::NONE);
    rig.click_part(column(3), Modifiers::SHIFT);
    let whole = (0..=SHEET_ROWS - 1, 1..=3);
    {
        let state = rig.state.borrow();
        let ranges = state.selection.ranges();
        assert_eq!(ranges.len(), 1, "Shift extends the one range: {ranges:?}");
        assert_eq!((ranges[0].rows(), ranges[0].column_span()), whole, "columns B to D, whole");
    }
    rig.click_part(column(5), Modifiers::COMMAND);
    let state = rig.state.borrow();
    let ranges = state.selection.ranges();
    assert_eq!(ranges.len(), 2, "Cmd adds a range: {ranges:?}");
    assert_eq!((ranges[0].rows(), ranges[0].column_span()), whole, "the first range stays");
    assert_eq!((ranges[1].rows(), ranges[1].column_span()), (0..=SHEET_ROWS - 1, 5..=5), "the new range is all of column F");
}

/// A pinch (Cmd/Ctrl with the wheel) over the grid zooms it about the pointer: the cell under the pointer stays there.
#[trial]
fn a_pinch_zooms_about_the_pointer() {
    let mut rig = rig(None, a1(), 1.0);
    let target = rig.fixture.node_of(rig.grid.get().expect("the grid showed")).expect("the grid has a node");
    let at = target.rect.center();
    let before = rig.cell_under(at);
    rig.fixture.frame(vec![pointer::moved(at)]);
    rig.fixture.frame(vec![pointer::zoom_wheel(40.0)]);
    rig.fixture.idle(3);
    let zoom = rig.state.borrow().zoom;
    assert!(zoom > 1.0 && zoom <= 4.0, "the zoom grew within the sheet's range: {zoom}");
    assert_eq!(rig.cell_under(at), before, "the cell under the pointer stays under it");
}

/// The cells a sheet painted, with the rect of each.
type PaintedCells = Rc<RefCell<Vec<(CellAt<u32>, Rect)>>>;

/// The test sheet with cells B3:C4 merged and the first row and column frozen, recording each cell it paints.
struct Merged {
    sheet: Sheet,
    merges: [CellRange<u32>; 1],
    painted: PaintedCells,
}

impl GridModel for Merged {
    fn rows(&self) -> &LineIndex {
        self.sheet.rows()
    }

    fn columns(&self) -> &LineIndex {
        self.sheet.columns()
    }

    fn last_used(&self) -> CellAt<u32> {
        self.sheet.last_used()
    }

    fn frozen(&self) -> (u32, u32) {
        (1, 1)
    }

    fn merges(&self) -> &[CellRange<u32>] {
        &self.merges
    }

    fn paint_cell(&self, ui: &mut PaintUi<'_>, rect: Rect, cell: CellAt<u32>, zoom: f32) {
        self.painted.borrow_mut().push((cell, rect));
        self.sheet.paint_cell(ui, rect, cell, zoom);
    }

    fn cell_text(&self, cell: CellAt<u32>) -> String {
        self.sheet.cell_text(cell)
    }
}

/// A merged cell paints once, over the whole of the rows and columns it spans, and none of the cells it covers paints.
#[trial]
fn a_merged_cell_paints_once_over_all_its_rows() {
    let painted = Rc::new(RefCell::new(Vec::new()));
    let seen = painted.clone();
    let state = RefCell::new(GridState::new(a1(), 1.0));
    let mut fixture = Fixture::new(move |ui| {
        let merges = [CellRange::cells(CellAt::new(2, 1), CellAt::new(3, 2))];
        let model = Merged { sheet: Sheet::new(None, Rc::new(Cell::new(1.0))), merges, painted: seen.clone() };
        let mut shown = state.borrow().clone();
        CellGrid::new("Sheet", &model, &mut shown).show_sheet(ui);
        *state.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    painted.borrow_mut().clear();
    fixture.idle(1);
    let painted = painted.borrow();
    let merged: Vec<Rect> = painted.iter().filter(|(cell, _)| *cell == CellAt::new(2, 1)).map(|(_, rect)| *rect).collect();
    let [rect] = merged.as_slice() else { panic!("the merged cell painted once, not {} times", merged.len()) };
    let one = painted.iter().find(|(cell, _)| *cell == CellAt::new(1, 1)).map(|(_, rect)| *rect).expect("B2 painted");
    assert!(rect.height() > one.height() * 1.5 && rect.width() > one.width() * 1.5, "the merged cell spans two rows and two columns");
    let covered = [CellAt::new(2, 2), CellAt::new(3, 1), CellAt::new(3, 2)];
    assert!(painted.iter().all(|(cell, _)| !covered.contains(cell)), "a covered cell painted: {painted:?}");
}

/// The filter buttons sit in their header cells, below the column letters, and the error tag stays out of the scroll
/// bar: a press on the track where the tag would reach still pages the rows.
#[trial]
fn chrome_sits_in_its_cells_and_clear_of_the_scroll_bar() {
    let geometry = Rc::new(RefCell::new(None));
    let grid = Rc::new(Cell::new(None));
    let state = Rc::new(RefCell::new(GridState::new(a1(), 1.0)));
    let (seen_geometry, seen_grid, shown_state) = (geometry.clone(), grid.clone(), state.clone());
    let mut fixture = Fixture::new(move |ui| {
        let model = Sheet::new(None, Rc::new(Cell::new(1.0)));
        let filters = [ColumnFilter::new(CellAt::new(0, 0)), ColumnFilter::new(CellAt::new(0, 1)).filtered(true)];
        let fixes = [Label::from("Ignore")];
        let mut shown = shown_state.borrow().clone();
        let out = CellGrid::new("Sheet", &model, &mut shown)
            .filters(&filters)
            .error_tag(CellProblem::new(CellAt::new(8, 3), "Number stored as text", &fixes))
            .show_sheet(ui);
        seen_grid.set(Some(out.collection.response.id));
        *seen_geometry.borrow_mut() = Some(out.geometry);
        *shown_state.borrow_mut() = shown;
    });
    fixture.room(Vec2::new(600.0, 300.0)).settle();
    let sheet = geometry.borrow().clone().expect("the grid showed");
    for column in [0, 1] {
        let name = format!("{column} (Showing All)");
        let filtered = format!("{column}: Filter applied");
        let button = fixture.by_label(&name).or_else(|| fixture.by_label(&filtered)).expect("the filter button shows");
        let cell = sheet.mirror_rect(sheet.cell_rect(CellAt::new(0, column)));
        assert!(cell.contains_rect(button.rect), "filter button {column} {:?} sits in its header cell {cell:?}", button.rect);
    }

    // Narrow the grid until the scroll bar's track runs over the middle of the tag.
    let id = grid.get().expect("the grid showed");
    let track = fixture.part_rect(id, PartKey::new("items_scroll")).expect("the rows scroll");
    let tag = fixture.by_label("Error checking options").expect("the tag shows in the wide grid").rect;
    let width = tag.center().x + track.width() / 2.0 - sheet.rect().left();
    fixture.room(Vec2::new(width, 300.0)).settle();
    let track = fixture.part_rect(id, PartKey::new("items_scroll")).expect("the rows scroll");
    assert!(track.contains(tag.center()), "the track {track:?} runs over the tag's centre {:?}", tag.center());
    let before = state.borrow().scroll;
    fixture.click_at(tag.center()).idle(2);
    assert!(state.borrow().scroll.y > before.y, "the press on the track paged the rows, the tag did not take it");
}

/// The row headers hold the digits of the last row the view shows: two at the top of a short view, whatever the data,
/// and wider once the view scrolls down to row 100.
#[trial]
fn row_headers_widen_for_the_rows_the_view_shows() {
    let mut rig = rig(None, a1(), 1.0);
    rig.fixture.room(Vec2::new(400.0, 200.0)).settle();
    let corner = PartKey::new("corner");
    let top = rig.part_rect(corner);
    rig.state.borrow_mut().scroll = ScrollPos { x: 0.0, y: f64::from(ROW) * 100.0 };
    rig.fixture.settle();
    let scrolled = rig.part_rect(corner);
    assert!(scrolled.width() > top.width(), "the header strip widens for three digits: {} > {}", scrolled.width(), top.width());
    let row = rig.cell_under(rig.geometry.borrow().as_ref().expect("the grid showed").cells().center());
    assert!(row.row >= 99, "the view shows row 100, not {row:?}");
}

/// Outline lanes wider than the shared ones.
static WIDE_LANES: Adjust<OutlineBandStyle> = Adjust::new("test.wide-lanes", |style, _| style.lane += 10.0);

/// The grid keeps the room its outline bands take from the bands' own style, so an adjustment of it moves the cells.
#[trial]
fn the_grid_makes_room_for_adjusted_outline_lanes() {
    let bands = |adjusted: bool| {
        let seen = Rc::new(Cell::new(Vec2::ZERO));
        let out = seen.clone();
        let state = RefCell::new(GridState::new(a1(), 1.0));
        let mut fixture = Fixture::new(move |ui| {
            let model = Sheet::new(None, Rc::new(Cell::new(1.0)));
            let (rows, columns) = (OutlineAxis::new(1, vec![OutlineGroup::new(1, 2, 1)]), OutlineAxis::default());
            let mut shown = state.borrow().clone();
            let grid = CellGrid::new("Sheet", &model, &mut shown).outline(&rows, &columns);
            let sheet = if adjusted { with_env(ui, |scope| _ = scope.adjust(&WIDE_LANES), |ui| grid.show_sheet(ui)) } else { grid.show_sheet(ui) };
            out.set(sheet.geometry.bands());
            *state.borrow_mut() = shown;
        });
        fixture.settle();
        seen.get()
    };
    let (plain, wide) = (bands(false), bands(true));
    assert!(plain.x > 0.0 && (wide.x - plain.x - 20.0).abs() < 0.01, "two lanes ten points wider each: {wide:?} against {plain:?}");
}

/// A slow drag smaller than slop resizes a column or a row at its edge by the drag, also from beside the edge, where a
/// click does nothing, a slow one included; a slow click on a column's heading selects the column.
#[trial]
fn a_slow_press_resizes_at_an_edge_and_selects_at_a_heading() {
    let mut rig = rig(None, a1(), 1.0);
    // The size a drag added to column 1 or row 1.
    let resized = |edits: Vec<GridEdit>| {
        edits.iter().find_map(|edit| match edit {
            GridEdit::ResizeColumn { column: 1, width: EditEvent::Commit { before: Mixed::Same(from), after, .. }, .. }
            | GridEdit::ResizeRow { row: 1, height: EditEvent::Commit { before: Mixed::Same(from), after, .. }, .. } => Some(after - from),
            _ => None,
        })
    };
    let mut still = Vec::new();
    for (edge, by) in [("column_edge", Vec2::X * 2.0), ("row_edge", Vec2::Y * 2.0)] {
        let at = rig.part_rect(PartKey::new(edge).at(1)).center();
        rig.fixture.drag_at(at, by).settle();
        assert!(rig.take_edits().is_empty(), "{edge}: a click changes nothing");
        rig.fixture.advance(1.0).drag_slowly_at(at, by).settle();
        let centred = resized(rig.take_edits());
        if !centred.is_some_and(|added| added > 0.0) {
            still.push(edge);
        }
        // The rig keeps the sizes the grid asks for, so the edge has moved with the drag.
        let beside = rig.part_rect(PartKey::new(edge).at(1)).center() + by;
        rig.fixture.advance(1.0).drag_slowly_at(beside, Vec2::ZERO).settle();
        assert!(rig.take_edits().is_empty(), "{edge}: a slow click changes nothing");
        rig.fixture.advance(1.0).drag_slowly_at(beside, by).settle();
        let again = resized(rig.take_edits());
        assert!(
            again.zip(centred).is_some_and(|(again, centred)| (again - centred).abs() < 0.01),
            "{edge}: it moves by the drag alone: {again:?} and {centred:?}"
        );
    }
    assert!(still.is_empty(), "a slow small drag resizes at each edge, not only at some: {still:?}");
    let heading = rig.part_rect(PartKey::new("column_header").at(2)).center();
    rig.fixture.drag_slowly_at(heading, Vec2::X * 2.0).settle();
    let state = rig.state.borrow();
    let range = state.selection.current().expect("a selection");
    assert_eq!(range.columns, 2..3, "a slow click selects the column alone");
}

const PLAIN: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;
/// The grid moves the caret by word with Cmd (Ctrl off macOS).
const SHIFT_WORD: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
/// A text delete by word is Option+Backspace on macOS and Ctrl+Backspace elsewhere.
const WORD: Modifiers = if cfg!(target_os = "macos") { Modifiers::ALT } else { Modifiers::COMMAND };

/// A cell's text, the keys pressed with the caret at its end, the letters typed then and the text committed.
type CellTyping<'a> = (&'a str, &'a [(Key, Modifiers)], &'a str, &'a str);

/// Runs each case in an open cell and checks what Enter commits.
fn check_cell_typing(cases: &[CellTyping<'_>]) {
    // A tiny window keeps the frames cheap. Each case opens the cell that the last Enter moved to.
    let mut rig = rig(None, a1(), 1.0);
    rig.fixture.room(Vec2::new(150.0, 80.0)).settle();
    for (row, &(text, keys, typed, expected)) in (0..).zip(cases) {
        // F2 opens the cell for caret keys; its own text goes first.
        rig.fixture.key(Key::F2, PLAIN).key(Key::Backspace, WORD).type_text(text);
        for &(key, modifiers) in keys {
            rig.fixture.key(key, modifiers);
        }
        if !typed.is_empty() {
            rig.fixture.type_text(typed);
        }
        rig.fixture.key(Key::Enter, PLAIN).idle(2);
        let written = rig.committed.borrow().last().cloned();
        assert_eq!(written, Some(CellEdit::new(CellAt::new(row, 0), expected)), "{text:?}, {keys:?}, then {typed:?}");
    }
}

/// Shift+arrows that end where they began select nothing, also after a delete has shortened the text.
#[trial]
fn a_delete_after_shift_arrows_came_back_takes_one_character() {
    use Key::{ArrowLeft, ArrowRight, Backspace};
    check_cell_typing(&[
        ("abcd", &[(ArrowRight, SHIFT), (Backspace, PLAIN)], "x", "abcx"),
        ("abcd", &[(ArrowLeft, SHIFT), (ArrowRight, SHIFT), (Backspace, PLAIN), (Backspace, PLAIN)], "", "ab"),
        ("abcd", &[(ArrowLeft, PLAIN), (ArrowRight, SHIFT), (ArrowLeft, SHIFT), (Backspace, PLAIN), (Backspace, PLAIN)], "", "ad"),
    ]);
}

#[trial]
fn word_and_forward_deletes_leave_no_selection_behind() {
    use Key::{ArrowLeft, ArrowRight, Backspace, Delete};
    check_cell_typing(&[
        ("ab cd", &[(ArrowLeft, SHIFT_WORD), (ArrowRight, SHIFT_WORD), (Backspace, PLAIN), (Backspace, PLAIN)], "", "ab "),
        ("ab cd", &[(ArrowLeft, SHIFT), (ArrowRight, SHIFT), (Backspace, WORD), (Delete, PLAIN)], "", "ab "),
        ("abcd", &[(ArrowLeft, PLAIN), (ArrowLeft, PLAIN), (ArrowLeft, SHIFT), (ArrowRight, SHIFT), (Delete, PLAIN), (Backspace, PLAIN)], "x", "axd"),
    ]);
}

#[trial]
fn a_selection_in_an_open_cell_is_deleted_whole() {
    use Key::{ArrowLeft, ArrowRight, Backspace, Delete};
    check_cell_typing(&[
        ("abcd", &[(ArrowLeft, SHIFT), (ArrowLeft, SHIFT), (Backspace, PLAIN), (Backspace, PLAIN)], "", "a"),
        ("abcd", &[(ArrowLeft, PLAIN), (ArrowLeft, PLAIN), (ArrowRight, SHIFT), (Delete, PLAIN)], "x", "abxd"),
    ]);
}
