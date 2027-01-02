//! The spreadsheet cell grid: addresses in A1 notation, the sheet's geometry and the grid component.
//!
//! The grid is a collection on `SheetLayout`: one item per visible row ([`GridRow`]), cells as parts of the row, the
//! cell selection and the cell rules of `craft_behavior`, and the in-cell editor on the editor contract. The column
//! header strip, the row headers, the corner, the header edges, the fill handle and the range border are the grid's own
//! parts and paint.

pub use craft_behavior::{CellAdvance, CellAt, CellDirection, CellRange, CellSelection, CellSpace, LineIndex, Positions, SHEET_ZOOM};
use craft_behavior::{DisplayOrder, EditEvent, Insets, ItemSource, Metrics, Mixed, ScrollPos, SheetLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, ContainerProps, ContextMenuRequest, Cx, Outcome,
    PaintUi, Props as _, Remember as _, Role, SelectMode, Sizing,
};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{EndKey, KeepKeys, KeyUse};
use craft_ui::style::{ComponentStyle, Stateful, StyleColor, StyleCx, SurfaceLook};
use egui::{Rect, Response, Vec2};

use super::filter::FilterButtonEvent;
use super::outline::{OutlineAction, OutlineAxis};

mod editor;
mod geometry;
mod input;
mod model;
mod paint;
mod reference;
pub(crate) mod row;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use geometry::{GridLayout, HEADER_MIN_ZOOM, SheetGeometry, SheetMetrics};
pub use model::{CellEdit, CellProblem, ColumnFilter, GridEdit, GridMenuTarget, GridModel, GridState};
pub use reference::{SHEET_COLUMNS, SHEET_ROWS, absolute_range_reference, absolute_reference, column_letters};
pub use row::{GridRow, GridRowStyle};

pub(crate) use geometry::{digits_of, header_insets, row_digits};
pub(crate) use reference::edges;

/// Where a column's resize edge is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColumnEdges {
    /// Only on the column headers.
    #[default]
    Headers,
    /// Also over the cell rows in view, with the header edge's drag, cursor and double press; a press beside the
    /// band selects the cell.
    Cells,
}

/// The rows of a sheet as the collection's source: one key per row, equal to its position.
struct SheetRows(Positions);

impl DisplayOrder<u32> for SheetRows {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> u32 {
        self.0.key(at)
    }

    fn index_of(&self, key: &u32) -> Option<usize> {
        self.0.index_of(key)
    }
}

impl ItemSource<u32> for SheetRows {}

/// What the grid returns.
#[non_exhaustive]
pub struct GridOutput {
    /// The collection's response and events.
    pub collection: CollectionResponse<u32, ()>,
    /// This pass's geometry, for the app's objects and overlays.
    pub geometry: SheetGeometry,
    /// What the grid asks of the app this pass, in order.
    pub edits: Vec<GridEdit>,
    /// The draft committed this pass, for the app to write into the cell.
    pub committed: Option<CellEdit>,
    /// The draft of the open cell, for the app's formula bar; `None` while no cell is open.
    pub draft: Option<String>,
    /// Whether Cmd/Ctrl was held at a fill commit this pass (copy and series swap).
    pub fill_swapped: bool,
    /// The filter button pressed this pass: its header cell and event.
    pub filter: Option<(CellAt<u32>, FilterButtonEvent)>,
    /// The fix chosen from the error tag's menu, by index.
    pub fix: Option<usize>,
    /// The outline buttons pressed this pass.
    pub outline: Vec<OutlineAction>,
}

impl Outcome for GridOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.collection.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.collection.story_facts()
    }
}

/// What one pass of the grid collected for its output.
#[derive(Default)]
pub(crate) struct PassOutput {
    pub(crate) edits: Vec<GridEdit>,
    pub(crate) committed: Option<CellEdit>,
    pub(crate) draft: Option<String>,
    pub(crate) fill_swapped: bool,
    pub(crate) filter: Option<(CellAt<u32>, FilterButtonEvent)>,
    pub(crate) fix: Option<usize>,
    pub(crate) outline: Vec<OutlineAction>,
}

/// The style of the grid: the sheet look, the header and selection colours and the sizes the geometry reads.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct CellGridStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the padding holds the headers and the outline bands, which `sheet` and `OutlineBandStyle` size")]
    metrics: Metrics,
    /// The sizes of the row and column headers at 100 % zoom.
    pub sheet: SheetMetrics,
    /// The room the outline bands take before the row headers (x) and above the column headers (y), in points at the shown zoom.
    #[style(closed = "the outline bands stand in this room; an `Adjust` of `OutlineBandStyle` changes both")]
    bands: Vec2,
    /// The fill of a merged cell: `GridRowStyle::background`.
    #[style(closed = "the rows paint every other cell by `GridRowStyle`; an `Adjust` of it changes both")]
    background: StyleColor,
    /// The fill of the row and column headers and their corner: `surface.chrome`, `state.selected` over a selection.
    pub header: Stateful<StyleColor>,
    /// The letters and numbers in the headers and the corner's mark: `text.muted`, `text.on_selected` over a selection.
    pub header_text: Stateful<StyleColor>,
    /// The line along the frozen panes' edge.
    pub freeze_line: StyleColor,
    /// The outlines of the selection and the active cell, the copy marks and the bar on a selected line's header:
    /// `accent.indicator`.
    pub accent: StyleColor,
    /// The thickness of the accent bar on a selected line's header edge.
    pub accent_bar: f32,
    /// The dashed outline of where a fill or a move of cells would land: `text.muted`.
    pub preview: StyleColor,
    /// The tint of a merged cell by its flags: `GridRowStyle::tint`.
    #[style(closed = "the rows paint every other cell by `GridRowStyle`; an `Adjust` of it changes both")]
    tint: Stateful<StyleColor>,
    /// The fill handle at the selection's corner: `accent.indicator`.
    pub handle_fill: StyleColor,
    /// The hairline around the fill handle: `surface.background`.
    pub handle_ring: StyleColor,
    /// The fill of the cell being edited: `surface.raised`.
    pub edit_fill: StyleColor,
    /// The outline and the caret of the cell being edited: `line.focus`.
    pub edit_edge: StyleColor,
    /// The side of the fill handle.
    pub handle: f32,
    /// The length of a dash, and of the gap after it, in the copy marks and the `preview` outline.
    pub mark: f32,
    /// Between the sides of the cell being edited and its text.
    pub pad: f32,
    /// How far either side of the selection's outline a press still drags the cells: `size.hit.slop`.
    pub border_reach: f32,
    /// The room between a filter button and its header cell's end edge, and between the error tag and its cell.
    pub inset: f32,
    /// How far from a header's edge the line that marks hidden lines stands, and the corner's mark from the corner's
    /// edges.
    pub gap: f32,
}

/// The cell grid: a sheet of cells with headers, frozen panes, merged cells, a selection of ranges, an in-cell editor,
/// a fill handle and copy marks.
///
/// - Pointer: click selects, drag extends with auto-scroll, Shift+click extends from the anchor, Cmd/Ctrl+click adds a
///   range on an unselected cell and removes a selected one; a header click selects the line, Shift+click extends the
///   current range to it, Cmd/Ctrl+click adds it as a range, a drag over headers several; the corner selects all. A
///   header edge drags a resize, a double-click autofits (or unhides a hidden line); with [`ColumnEdges::Cells`] a
///   column's edge over the cells does the same, with or without headings; the fill handle on the current
///   range's corner drags a [`GridEdit::Fill`], the range's border a [`GridEdit::MoveCells`] that keeps the whole range
///   in the sheet (Esc cancels either).
/// - Keys: arrows move (Shift extends; Cmd/Ctrl jumps to [`GridModel::data_edge`]), Page Up and Down a screen, Home the
///   row start, Cmd/Ctrl+Home the first cell after the frozen panes (the first row or column where all of them are
///   frozen), Cmd/Ctrl+End [`GridModel::last_used`], Enter and Tab advance inside a selection (Shift back), Cmd/Ctrl+A
///   selects all, Cmd/Ctrl+Space the column, Shift+Space the row, F2, Alt+Enter and Ctrl+Enter edit, Delete clears,
///   Backspace clears and edits, typed text starts an edit with it. Esc and Enter with a copy mark report
///   [`GridEdit::ClearCopyMark`] and [`GridEdit::PasteAtActive`]. An Esc that ends nothing in the sheet goes on to the
///   dialog around it.
/// - Scroll: a key that moves the active cell scrolls the sheet both ways until the cell shows beside the frozen panes,
///   and a key that extends the range does so for the end of the range that moves. A click on a cell that the view cuts
///   off shows it whole.
/// - The editor: typing opens the active cell in Enter mode (the arrows move to another cell and commit), F2 in Edit
///   mode (the arrows move the caret), `=` and an operator in point mode (the arrows move a reference cursor).
///
/// A pinch or Cmd/Ctrl+wheel over the grid zooms it within [`SHEET_ZOOM`] about the pointer, keeping the cell under
/// the pointer in place. The zoom and the scroll live in the [`GridState`].
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(collection)]
pub struct CellGrid<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    #[collection(natural_height)]
    items: CollectionProps,
    /// Whether the row and column headings show.
    #[style_key]
    #[prop]
    headings: bool,
    #[style_key]
    percent: u16,
    #[style_key]
    levels: (u8, u8),
    model: &'a dyn GridModel,
    selection: Bind<'a, CellSelection<u32>>,
    /// The selection as the app held it when the pass began, for the parts that declare before the item step runs.
    snapshot: CellSelection<u32>,
    /// The zoom this pass shows, clamped from the state's.
    zoom: f32,
    /// The state's zoom, which a pinch writes for the next pass.
    zoom_kept: &'a mut f32,
    scroll: Bind<'a, ScrollPos>,
    /// The scroll as the app held it when the pass began, which the row headers' digits read.
    scroll_at: ScrollPos,
    /// The ranges the copy marks surround.
    #[prop]
    copy_mark: &'a [CellRange<u32>],
    /// The header cells that show a filter button, with its state.
    #[prop]
    filters: &'a [ColumnFilter],
    /// The cell whose problem shows an error tag, with its fixes.
    #[prop]
    error_tag: Option<CellProblem<'a>>,
    /// Where a column's resize edge is drawn.
    #[prop]
    column_edges: ColumnEdges,
    outline: Option<(&'a OutlineAxis, &'a OutlineAxis)>,
    selectable: Box<dyn Fn(CellAt<u32>) -> bool + 'a>,
    frame: Option<paint::Frame>,
    /// The row and the column of the cell that the input of this pass scrolls into view.
    reveal: Option<u32>,
    reveal_column: Option<usize>,
    pass: PassOutput,
}

impl<'a> CellGrid<'a> {
    /// A grid named `label` over `model` that keeps its selection and zoom in `state`. A selection that reaches past the
    /// model's last row or column moves into the sheet ([`CellSelection::fit`]). Over a model with no rows or no columns
    /// the selection stays as it is, and no key or press changes it.
    pub fn new(label: impl Into<Label>, model: &'a dyn GridModel, state: &'a mut GridState) -> Self {
        let GridState { selection, zoom: zoom_kept, scroll } = state;
        let (rows, columns) = (model.rows().count(), model.columns().count());
        // The cell rules count one column at least, so they do not run for a sheet with none.
        let select = if rows > 0 && columns > 0 { SelectMode::Cells } else { SelectMode::None };
        if select == SelectMode::Cells {
            selection.fit(&CellSpace::new(&Positions::new(rows), columns).merges(model.merges()));
        }
        let zoom = if zoom_kept.is_finite() { zoom_kept.clamp(*SHEET_ZOOM.start(), *SHEET_ZOOM.end()) } else { 1.0 };
        CellGrid {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::Fill),
            // A sheet always has an active cell: Escape never clears it, and goes on from a sheet at rest to the dialog
            // around it.
            items: CollectionProps::new().select(select).escape_clears(false),
            headings: true,
            percent: (zoom * 100.0).round() as u16,
            levels: (0, 0),
            model,
            snapshot: if select == SelectMode::Cells { selection.clone() } else { CellSelection::default() },
            selection: Bind::bound(selection),
            zoom,
            zoom_kept,
            scroll_at: *scroll,
            scroll: Bind::bound(scroll),
            copy_mark: &[],
            filters: &[],
            error_tag: None,
            column_edges: ColumnEdges::default(),
            outline: None,
            selectable: Box::new(move |cell| model.selectable(cell)),
            frame: None,
            reveal: None,
            reveal_column: None,
            pass: PassOutput::default(),
        }
        .label(label)
    }

    /// Reserves the outline bands for the groups of `rows` and `columns` inside the grid's rect and shows one band over
    /// them. Zero levels reserve nothing.
    #[must_use]
    pub fn outline(mut self, rows: &'a OutlineAxis, columns: &'a OutlineAxis) -> Self {
        self.levels = (rows.levels, columns.levels);
        self.outline = Some((rows, columns));
        self
    }

    /// Shows the grid and reports what the user did. The rows are the model's, one item each, drawn by [`GridRow`].
    pub fn show_sheet(mut self, ui: &mut egui::Ui) -> GridOutput {
        self = self.with_changes(ui);
        use craft_ui::contract::ShowCollection as _;
        let model: &'a dyn GridModel = self.model;
        let rows = SheetRows(Positions::new(model.rows().count()));
        let zoom = self.zoom;
        self.show_items(ui, &rows, &mut |key, icx| GridRow::new(model, *key, zoom, icx.cells().to_vec()))
    }
}

impl craft_ui::contract::Component for CellGrid<'_> {
    const ROLE: Role = Role::GRID;
    const INPUT: craft_ui::contract::Input = craft_ui::contract::Input::Editor;
    const KEYS: KeyUse = KeyUse::of(craft_ui::contract::Input::Editor).with_keep(KeepKeys::None).with_end(EndKey::EndMode);
    type Style = CellGridStyle;
    type Output = GridOutput;

    fn style(cx: &StyleCx<'_>, key: CellGridStyleKey) -> CellGridStyle {
        paint::style(cx, key)
    }

    /// The headers and bands before the cells, the row headers wide enough for the last row a view of `rect` shows.
    fn padding(&self, rect: Rect, style: &CellGridStyle) -> Insets {
        header_insets(style.sheet, self.headings, self.zoom, self.digits_at(rect), style.bands)
    }

    /// What an adjusted `sheet` adds to the headers the style's padding holds.
    fn measure(&mut self, cx: &craft_ui::contract::MeasureCx<'_, Self>) -> Vec2 {
        let (style, held) = (cx.style, cx.style.metrics.padding);
        let headers = header_insets(style.sheet, self.headings, f32::from(self.percent) / 100.0, digits_of(0), style.bands);
        Vec2::new(headers.start - held.start, headers.top - held.top)
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        self.declare_parts(rect, cx);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.run_input(cx);
    }

    fn access(&self, access: &mut craft_ui::contract::Access, cx: &Cx<'_, Self>) {
        self.describe(access, cx);
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.paint_sheet(ui, cx);
    }

    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        Some(self.scroll.reborrow())
    }

    fn finish(mut self, mut cx: Cx<'_, Self>) -> GridOutput {
        let mut collection = cx.collection_response();
        let geometry = self.frame.as_ref().map(|frame| frame.geometry.clone());
        let mut pass = std::mem::take(&mut self.pass);
        if collection.events.iter().any(|event| matches!(event, CollectionEvent::Activate(_)))
            && let Some(cell) = cx.collection_selection().and_then(|selection| selection.active().copied()).filter(|cell| self.holds(*cell))
        {
            let state = cx.memory::<editor::EditState>();
            if state.mode == editor::Mode::Ready {
                state.open(cell, editor::Mode::Edit, &self.model.cell_text(cell));
                pass.draft = Some(state.draft.text().to_owned());
                pass.edits.push(GridEdit::BeginEdit { typed: None });
            }
        }
        collection.events.retain(|event| !matches!(event, CollectionEvent::Activate(_)));
        if let Some(geometry) = &geometry {
            for event in &collection.events {
                if let CollectionEvent::ContextMenu(ContextMenuRequest { at, .. }) = event {
                    let cell = geometry.cell_at(geometry.mirror_pos(*at));
                    pass.edits.push(GridEdit::ContextMenu {
                        anchor: geometry.mirror_rect(geometry.cell_rect(cell)),
                        pointer: Some(*at),
                        target: GridMenuTarget::Cells,
                    });
                }
            }
        }
        collection.events.retain(|event| !matches!(event, CollectionEvent::ContextMenu(_)));
        if let Some(geometry) = &geometry {
            for event in &collection.events {
                if let CollectionEvent::Zoom { factor, about, .. } = event {
                    self.zoom_about(geometry, *factor, *about, cx.resolved.label);
                }
            }
        }
        collection.events.retain(|event| !matches!(event, CollectionEvent::Zoom { .. }));
        let geometry = geometry.unwrap_or_else(|| {
            let layout = GridLayout::new(cx.rect, self.model.rows().clone(), self.model.columns().clone()).bands(cx.style.bands);
            SheetGeometry::new(layout, cx.style.sheet)
        });
        GridOutput {
            collection,
            geometry,
            edits: pass.edits,
            committed: pass.committed,
            draft: pass.draft,
            fill_swapped: pass.fill_swapped,
            filter: pass.filter,
            fix: pass.fix,
            outline: pass.outline,
        }
    }
}

impl Collection for CellGrid<'_> {
    type Key = u32;
    type ItemLayout = SheetLayout;
    type Selection = CellSelection<u32>;
    type Item<'r> = GridRow<'r>;
    type ItemEvent = ();

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, CellSelection<u32>>> {
        self.has_cells().then(|| self.selection.reborrow())
    }

    fn reveal(&self) -> Option<&u32> {
        self.reveal.as_ref()
    }

    fn reveal_column(&self) -> Option<usize> {
        self.reveal_column
    }

    fn zooms(&self) -> bool {
        true
    }

    fn cell_space<'s>(&'s self, space: CellSpace<'s, u32>) -> CellSpace<'s, u32> {
        space.merges(self.model.merges()).selectable(&*self.selectable)
    }

    /// Its columns at the zoom: under a body sized from its content (a chart's data in a dialog) the sheet is as wide as
    /// its cells, as it is as tall as its rows with the natural height.
    fn ideal_width(&self, _: Option<Vec2>, _: craft_ui::contract::Line, _: &StyleCx<'_>) -> f32 {
        self.model.columns().total() as f32 * self.zoom
    }

    /// The whole padding: it holds the headers and the outline bands, and the sheet's lines stand where they do in any room.
    fn padding_in_layout(&self, style: &CellGridStyle, _: &StyleCx<'_>) -> Insets {
        style.metrics.padding
    }

    fn item_layout(&self, _: &dyn ItemSource<u32>, _: f32, _: &StyleCx<'_>) -> SheetLayout {
        self.sheet_layout()
    }
}

impl CellGrid<'_> {
    /// Zooms by `factor` within [`SHEET_ZOOM`] about the screen point `about`: the state's zoom changes, and its scroll
    /// moves so the content under `about` stays there on the next pass (the offset is in points at the zoom).
    fn zoom_about(&mut self, geometry: &SheetGeometry, factor: f32, about: egui::Pos2, label: &str) {
        let (from, to) = (self.zoom, (self.zoom * factor).clamp(*SHEET_ZOOM.start(), *SHEET_ZOOM.end()));
        if !to.is_finite() || to == from {
            return;
        }
        (self.zoom, *self.zoom_kept) = (to, to);
        let Some(Mixed::Same(before)) = self.scroll.reborrow().get() else { return };
        // The pointer from where the scrolling cells begin; over the frozen panes or the headers the scroll stays.
        let past = (geometry.mirror_pos(about) - geometry.split()).max(Vec2::ZERO);
        let ratio = f64::from(to) / f64::from(from);
        let keep = |offset: f64, past: f32| ((offset + f64::from(past)) * ratio - f64::from(past)).max(0.0);
        let after = ScrollPos { x: keep(before.x, past.x), y: keep(before.y, past.y) };
        self.scroll.reborrow().apply(&EditEvent::set(Mixed::Same(before), after, std::sync::Arc::from(label), None));
    }

    /// Whether the sheet has `cell`.
    fn holds(&self, cell: CellAt<u32>) -> bool {
        cell.row < self.model.rows().count() && cell.column < self.model.columns().count()
    }

    /// Whether the sheet has rows and columns. One without them shows no selection and keeps the one in its state.
    fn has_cells(&self) -> bool {
        self.holds(CellAt::new(0, 0))
    }

    /// The layout of the sheet: its frozen lines say where Ctrl+Home lands.
    fn sheet_layout(&self) -> SheetLayout {
        let (rows, columns) = self.model.frozen();
        SheetLayout::lines(self.model.rows().clone(), self.model.columns().clone()).frozen(columns as usize).frozen_rows(rows).zoom(self.zoom)
    }
}

craft_ui::words! {
    /// The grid's words, English by default.
    #[non_exhaustive]
    pub struct CellGridWords {
        select: "cellGrid.select" = "Select Cells";
        resize_column: "cellGrid.resizeColumn" = "Resize Column";
        resize_row: "cellGrid.resizeRow" = "Resize Row";
        fill: "cellGrid.fill" = "Fill";
        move_cells: "cellGrid.moveCells" = "Move Cells";
        column_header: template "cellGrid.columnHeader" = "Column {name}";
        row_header: template "cellGrid.rowHeader" = "Row {n}";
        corner: "cellGrid.corner" = "Select All";
        outline: "cellGrid.outline" = "Outline";
    }
}
