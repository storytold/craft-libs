//! `CellGrid`: End mode, the fill handle, point mode, the rows a pass runs and the chrome over the cells.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use craft_behavior::{CellSelection, EditEvent, Mixed, PartKey, PartRef, ScrollPos};
use craft_table::ui::{
    CellAt, CellEdit, CellGrid, CellProblem, CellRange, ColumnEdges, ColumnFilter, GridEdit, GridModel, GridState, LineIndex, SHEET_COLUMNS,
    SHEET_ROWS, SheetGeometry,
};
use craft_ui::contract::PaintUi;
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::Label;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Rect, Vec2};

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
    let state = Rc::new(RefCell::new(GridState::new(selection, zoom)));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let committed = Rc::new(RefCell::new(Vec::new()));
    let seen_zoom = Rc::new(Cell::new(0.0));
    let (shown_state, shown_edits, shown_zoom) = (state.clone(), edits.clone(), seen_zoom.clone());
    let shown_committed = committed.clone();
    let grid = Rc::new(Cell::new(None));
    let shown_grid = grid.clone();
    let geometry = Rc::new(RefCell::new(None));
    let shown_geometry = geometry.clone();
    let mut fixture = Fixture::new(move |ui| {
        let model = Sheet::new(hidden_column, shown_zoom.clone());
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

    /// The rect of a pointer-only part, as the sensing step recorded it.
    fn part_rect(&self, part: impl Into<PartRef>) -> Rect {
        let id = self.grid.get().expect("the grid showed");
        self.fixture.part_rect(id, part).expect("the part was sensed")
    }

    /// A click at the centre of `part` with `modifiers` held.
    fn click_part(&mut self, part: impl Into<PartRef>, modifiers: Modifiers) {
        let at = self.part_rect(part).center();
        self.fixture.hold(modifiers).click_at(at).hold(Modifiers::NONE).idle(2);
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

/// A short sheet, five rows of two columns, that records the rows it paints.
struct Short {
    rows: LineIndex,
    columns: LineIndex,
    painted: Rc<RefCell<BTreeSet<u32>>>,
}

impl GridModel for Short {
    fn rows(&self) -> &LineIndex {
        &self.rows
    }

    fn columns(&self) -> &LineIndex {
        &self.columns
    }

    fn last_used(&self) -> CellAt<u32> {
        CellAt::new(4, 1)
    }

    fn paint_cell(&self, ui: &mut PaintUi<'_>, rect: Rect, cell: CellAt<u32>, _zoom: f32) {
        self.painted.borrow_mut().insert(cell.row);
        ui.draw().text(rect, &TextRun::new(self.cell_text(cell)).elide());
    }

    fn cell_text(&self, cell: CellAt<u32>) -> String {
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
        let model = Short { rows: LineIndex::uniform(ROW, 5), columns: LineIndex::uniform(COLUMN, 2), painted: rows.clone() };
        let mut shown = state.borrow().clone();
        CellGrid::new("Sheet", &model, &mut shown).headings(false).natural_height(true).show_sheet(ui);
        *state.borrow_mut() = shown;
    });
    fixture.room(ROOM).settle();
    painted.borrow_mut().clear();
    fixture.idle(1);
    assert_eq!(painted.borrow().len(), 5, "every row is shown: {:?}", painted.borrow());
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
                        let model = Short { rows: LineIndex::uniform(ROW, ROWS), columns: LineIndex::uniform(COLUMN, 4), painted: Rc::default() };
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
