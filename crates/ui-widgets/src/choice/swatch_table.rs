//! `SwatchTable`: a table of touching cells selected by index, for a colour table whose entries may repeat a colour.

use super::swatch::hexagon;
use super::{CellMarks, Swatch, SwatchShape};
use crate::contract::{
    ActivateOn, Bind, BindMut, Collection, CollectionEvent, CollectionProps, Common, Component, ContainerProps, Cx, LeadOnOpen, ListDrag, MeasureCx,
    Meta as _, NoValue, Outcome, Props, Remember as _, Role, SelectMode, ShowCollection as _, Sizing,
};
use crate::runtime::env::Label;
use crate::style::{ComponentStyle, FocusLook, StyleCx, SurfaceLook, resolve_style};
use craft_behavior::{
    Axis, DisplayOrder, IconId, ItemLayout, ItemSource, Metrics, NavShape, Preview, Proposal, ScrollPos, Selection, Sense, TileLayout,
};
use craft_theme::Srgba;
use egui::{Pos2, Rect, Response, Ui, Vec2};
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The entries of a colour table as an item source: keyed by index, named for type-ahead.
#[derive(Clone, Copy, Debug)]
pub struct SwatchRows<'a> {
    swatches: &'a [(Label, Srgba)],
    /// The name of the one cell after the entries, keyed `swatches.len()`.
    trailing: Option<&'a Label>,
}

impl<'a> SwatchRows<'a> {
    /// The entries of `swatches`.
    pub const fn new(swatches: &'a [(Label, Srgba)]) -> Self {
        SwatchRows { swatches, trailing: None }
    }

    /// The entries with one more cell named `label` after them, keyed `swatches.len()`.
    #[must_use]
    pub const fn trailing(mut self, label: &'a Label) -> Self {
        self.trailing = Some(label);
        self
    }
}

impl DisplayOrder<usize> for SwatchRows<'_> {
    fn len(&self) -> usize {
        self.swatches.len() + usize::from(self.trailing.is_some())
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        match self.swatches.get(at) {
            Some((name, _)) => Some(std::borrow::Cow::Borrowed(name.as_str())),
            None => self.trailing.filter(|_| at == self.swatches.len()).map(|name| std::borrow::Cow::Borrowed(name.as_str())),
        }
    }
}

impl ItemSource<usize> for SwatchRows<'_> {}

/// How the cells of a [`SwatchTable`] sit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SwatchSpacing {
    /// The cells touch.
    #[default]
    Touching,
    /// The theme's item gap (`space.gap.item`) lies between the cells.
    Spaced,
}

/// The marks of the cell of a key: `SwatchTable::marks`.
pub struct RowMarks<'a, K>(Box<dyn Fn(&K) -> CellMarks + 'a>);

impl<'a, K> RowMarks<'a, K> {
    /// The marks `marks` gives.
    pub fn new(marks: impl Fn(&K) -> CellMarks + 'a) -> Self {
        RowMarks(Box::new(marks))
    }

    /// The marks of the cell of `key`.
    pub fn of(&self, key: &K) -> CellMarks {
        (self.0)(key)
    }
}

/// The function of a [`RowDrawn`].
type DrawnFn<'a, K> = dyn Fn(&K) -> Option<Srgba> + 'a;

/// The color the cell of a key draws in place of its entry's: `SwatchTable::drawn`.
pub struct RowDrawn<'a, K>(Box<DrawnFn<'a, K>>);

impl<'a, K> RowDrawn<'a, K> {
    /// The colors `drawn` gives.
    pub fn new(drawn: impl Fn(&K) -> Option<Srgba> + 'a) -> Self {
        RowDrawn(Box::new(drawn))
    }

    /// The color the cell of `key` draws; `None` for its entry's.
    pub fn of(&self, key: &K) -> Option<Srgba> {
        (self.0)(key)
    }
}

/// What a [`SwatchTable`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the selection and the open request"]
pub struct SwatchTableOutput {
    /// The cells.
    pub response: Response,
    /// The entry a primary click, Space or a screen reader's click chose this pass, including re-picking the selected entry.
    pub selected: Option<usize>,
    /// The selected entries after the pass, in selection order.
    pub chosen: Vec<usize>,
    /// The entry a double click or Enter asked to edit this pass.
    pub open: Option<usize>,
    /// The item whose context menu is requested or open, keyed by its table index.
    pub context: Option<usize>,
    /// The keys Delete or Backspace deleted this pass (`CollectionEvent::Delete`).
    pub delete: Vec<usize>,
    /// What this pass did to the preview of the cell under the pointer: `Shows` in the pass the pointer moves onto a
    /// cell, `Ended` in the pass it leaves the last one. The keyboard lead previews nothing.
    pub preview: Preview<usize>,
}

/// The cell the table last reported as previewed, kept in its shown memory, so a pass reports a preview only when the
/// cell under the pointer changes and a second pass of a frame reports nothing.
#[derive(Clone, Copy, Debug, Default)]
struct Previewed(Option<usize>);

impl Previewed {
    /// Follows the cell under the pointer this pass and reports what changed.
    fn follow(&mut self, hovered: Option<usize>) -> Preview<usize> {
        let preview = match (hovered, self.0) {
            (Some(at), shown) if shown != Some(at) => Preview::Shows(at),
            (None, Some(_)) => Preview::Ended,
            _ => Preview::Unchanged,
        };
        self.0 = hovered;
        preview
    }
}

impl Outcome for SwatchTableOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// How a [`SwatchTable`] lays out its cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SwatchArrangement {
    /// Square cells in rows and columns.
    #[default]
    Grid,
    /// Touching hexagon cells; the arrows move between neighbours.
    Honeycomb,
}

/// The cells of a honeycomb: pointy-top hexagons, each row offset by half a cell from its neighbours and stacked at
/// three quarters of the cell height, so every cell touches its six neighbours. The rows grow from `n` cells to `2n - 1`
/// and shrink back, `n` being the smallest side whose full hexagon (`3n(n - 1) + 1` cells) holds the count. A row sits
/// where the full hexagon's row of that index sits, so a count short of a full hexagon leaves the last row short and
/// continuing the lattice from its left, never shifted by a whole cell.
///
/// Arrows: Left and Right step to the neighbour in the row. Down from column `c` goes to column `c` of the next row
/// while it is longer and to column `c - 1` (at least 0) while it is shorter; Up goes the same way, to `c - 1` while the
/// row above is shorter. Both are the lower-left neighbour of the two a hexagon has, as [`column_shift`] says.
///
/// [`column_shift`]: ItemLayout::column_shift
#[derive(Clone, Debug)]
pub struct HoneycombLayout {
    tile: Vec2,
    /// The cells of each row.
    lens: Vec<usize>,
    /// The index of each row's first cell.
    starts: Vec<usize>,
    /// The side of the full hexagon: its longest row has `2 * side - 1` cells.
    side: usize,
}

impl HoneycombLayout {
    /// `count` cells of width `cell`.
    fn new(count: usize, cell: f32) -> Self {
        let side = (1usize..).find(|&n| 3 * n * (n - 1) + 1 >= count).unwrap_or(1);
        let mut lens = Vec::new();
        let mut left = count;
        for row in 0..2 * side - 1 {
            let len = (side + row.min(2 * side - 2 - row)).min(left);
            if len == 0 {
                break;
            }
            lens.push(len);
            left -= len;
        }
        let starts = lens
            .iter()
            .scan(0, |start, len| {
                let first = *start;
                *start += len;
                Some(first)
            })
            .collect();
        HoneycombLayout { tile: Vec2::new(cell, cell * 2.0 / 3.0_f32.sqrt()), lens, starts, side }
    }

    /// The cells of the longest row of the full hexagon: the width of the table.
    fn columns(&self) -> usize {
        2 * self.side - 1
    }

    /// The cells of `row` in the full hexagon.
    fn full_len(&self, row: usize) -> usize {
        self.side + row.min((2 * self.side - 2).saturating_sub(row))
    }

    /// The space before `row`, in half cells.
    fn lead(&self, row: usize) -> usize {
        self.columns() - self.full_len(row)
    }

    /// The space before `row`'s first cell.
    fn left(&self, row: usize) -> f32 {
        self.lead(row) as f32 * self.tile.x / 2.0
    }

    /// The distance between the tops of two rows.
    fn pitch(&self) -> f32 {
        self.tile.y * 0.75
    }

    /// The cell `at` in content space.
    fn cell_rect(&self, at: usize) -> Option<Rect> {
        let row = self.starts.partition_point(|&start| start <= at).checked_sub(1)?;
        let column = at - self.starts[row];
        if column >= self.lens[row] {
            return None;
        }
        let left = self.left(row) + column as f32 * self.tile.x;
        Some(Rect::from_min_size(Pos2::new(left, row as f32 * self.pitch()), self.tile))
    }
}

/// Whether `point` is inside the convex `polygon`, its edge included.
fn inside(polygon: &[Pos2], point: Pos2) -> bool {
    let mut side = 0.0_f32;
    for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
        let cross = (b.x - a.x) * (point.y - a.y) - (b.y - a.y) * (point.x - a.x);
        if cross == 0.0 {
            continue;
        }
        if side == 0.0 {
            side = cross.signum();
        } else if side != cross.signum() {
            return false;
        }
    }
    true
}

impl ItemLayout for HoneycombLayout {
    fn content_size(&self) -> ScrollPos {
        let height = if self.lens.is_empty() { 0.0 } else { (self.lens.len() - 1) as f64 * f64::from(self.pitch()) + f64::from(self.tile.y) };
        ScrollPos { x: self.columns() as f64 * f64::from(self.tile.x), y: height }
    }

    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        for (row, (start, len)) in self.starts.iter().zip(&self.lens).enumerate() {
            let top = f64::from(row as f32 * self.pitch());
            if top + f64::from(self.tile.y) > offset.y && top < offset.y + f64::from(view.y) {
                out.extend(*start..start + len);
            }
        }
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        let rect = self.cell_rect(at).unwrap_or(Rect::ZERO);
        rect.translate(Vec2::new(-(offset.x as f32), -(offset.y as f32)))
    }

    /// The cell whose hexagon holds the point; the rows overlap in height, so the row of the point and the one above
    /// are tried.
    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let at = Pos2::new(point.x + offset.x as f32, point.y + offset.y as f32);
        if at.x < 0.0 || at.y < 0.0 {
            return None;
        }
        let row = ((at.y / self.pitch()) as usize).min(self.lens.len().checked_sub(1)?);
        [row, row.saturating_sub(1)].into_iter().find_map(|row| {
            let left = self.left(row);
            let column = ((at.x - left) / self.tile.x).floor();
            if column < 0.0 || column as usize >= self.lens[row] {
                return None;
            }
            let index = self.starts[row] + column as usize;
            self.cell_rect(index).filter(|rect| inside(&hexagon(*rect), at)).map(|_| index)
        })
    }

    fn nav(&self) -> NavShape {
        NavShape::RaggedGrid
    }

    fn row_len(&self, row: usize) -> Option<usize> {
        self.lens.get(row).copied()
    }

    /// Half a cell of offset per step between rows, rounded down: a row that starts later (shorter) puts the lower-left
    /// neighbour one column earlier, a row that starts earlier (longer) keeps the column.
    fn column_shift(&self, from: usize, to: usize) -> isize {
        (self.lead(from) as isize - self.lead(to) as isize).div_euclid(2)
    }
}

/// The geometry of a [`SwatchTable`], by its [`SwatchArrangement`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SwatchLayout {
    /// Square cells in rows and columns.
    Grid(TileLayout),
    /// Touching hexagon cells.
    Honeycomb(HoneycombLayout),
}

impl ItemLayout for SwatchLayout {
    fn content_size(&self) -> ScrollPos {
        match self {
            SwatchLayout::Grid(tiles) => tiles.content_size(),
            SwatchLayout::Honeycomb(cells) => cells.content_size(),
        }
    }

    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        match self {
            SwatchLayout::Grid(tiles) => tiles.visible(offset, view, out),
            SwatchLayout::Honeycomb(cells) => cells.visible(offset, view, out),
        }
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        match self {
            SwatchLayout::Grid(tiles) => tiles.rect(at, offset),
            SwatchLayout::Honeycomb(cells) => cells.rect(at, offset),
        }
    }

    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        match self {
            SwatchLayout::Grid(tiles) => tiles.hit(point, offset),
            SwatchLayout::Honeycomb(cells) => cells.hit(point, offset),
        }
    }

    fn nav(&self) -> NavShape {
        match self {
            SwatchLayout::Grid(tiles) => tiles.nav(),
            SwatchLayout::Honeycomb(cells) => cells.nav(),
        }
    }

    fn row_len(&self, row: usize) -> Option<usize> {
        match self {
            SwatchLayout::Grid(tiles) => tiles.row_len(row),
            SwatchLayout::Honeycomb(cells) => cells.row_len(row),
        }
    }

    fn column_shift(&self, from: usize, to: usize) -> isize {
        match self {
            SwatchLayout::Grid(tiles) => tiles.column_shift(from, to),
            SwatchLayout::Honeycomb(cells) => cells.column_shift(from, to),
        }
    }

    /// A cell past the row cap (`SwatchTable::max_rows`) has no place, so the keys do not reach it.
    fn shown(&self, at: usize) -> bool {
        match self {
            SwatchLayout::Grid(tiles) => at < tiles.count,
            SwatchLayout::Honeycomb(cells) => cells.shown(at),
        }
    }

    /// The cells past the row cap are no items.
    fn item_count(&self, len: usize) -> usize {
        match self {
            SwatchLayout::Grid(tiles) => tiles.count,
            SwatchLayout::Honeycomb(cells) => cells.item_count(len),
        }
    }
}

/// A table of touching colour cells, one per entry, wrapping to the width or to a fixed count per row. Entries are
/// told apart by index, so duplicates select one cell. With [`span`](Self::span) and a count per row, the cells share
/// the table's width edge to edge; [`marks`](Self::marks) gives each cell its marks.
///
/// - A primary click or Space chooses the cell (reporting `selected` even when it was already selected), while a
///   secondary click leaves the selection; a double click or Enter reports `open` and the Enter is the table's, so a
///   dialog around it does not also answer OK.
/// - The table is one Tab stop; the arrows move through the cells as a grid.
/// - The cell under the pointer is previewed ([`SwatchTableOutput::preview`]); the selection stays.
/// - AccessKit: a list box named by the label; each cell a list box option named by its entry, with the hex colour as
///   its value.
/// - A [`trailing`](Self::trailing) cell follows the entries at key `swatches.len()`: a well with a glyph, selected
///   and opened by that key as an entry is, with no colour value.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(collection)]
pub struct SwatchTable<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    // `max_rows` is the table's own prop below: it caps the cells, where the collection's scrolls the rows.
    #[collection(
        select,
        reorder,
        rename,
        rename_column,
        slow_click_rename,
        columns,
        sort,
        activate,
        striped,
        allow_empty,
        lead_on_open,
        hover_lead,
        arrows_select,
        arrows_wrap,
        type_ahead,
        rows_stamp,
        focus_on_press,
        empty,
        space,
        header,
        digit_keys,
        menu_on_click,
        item_keys,
        marquee,
        deletable,
        drag_count,
        natural_height,
        min_rows,
        row_height,
        notch,
        command_click,
        current,
        primary_picks
    )]
    items: CollectionProps,
    swatches: &'a [(Label, Srgba)],
    /// The selection the caller owns.
    #[prop]
    selection: Option<Bind<'a, Selection<usize>>>,
    /// A fixed number of cells to a row instead of as many as the width holds. A width too narrow for that many holds
    /// fewer and wraps the rest, unless the cells `span` it.
    #[prop]
    per_row: Option<usize>,
    /// With `per_row`, the cells of a row divide the table's width among them, at the cell height.
    #[prop]
    span: bool,
    /// Whether each cell's name is its tooltip.
    #[prop]
    tips: bool,
    /// Whether the cells are wells at the control height, as a palette's swatches are, instead of small touching cells.
    #[style_key]
    #[prop]
    wells: bool,
    /// Whether the table asks for the width of one cell, not of every cell in one row, where it takes its width from
    /// its content: in a host sized by its content (a floating panel) the host's other content sets the width and the
    /// cells wrap to it, so a list that grows (recent colors) adds rows instead of widening the host. A count
    /// `per_row` and a honeycomb ask for their own width.
    #[prop]
    follow_width: bool,
    /// How the cells sit: touching, or the theme's item gap apart.
    #[style_key]
    #[prop]
    spacing: SwatchSpacing,
    /// The marks of each cell, by index, given to the cell's `Swatch::marks`.
    #[prop(func = "Fn(&usize) -> CellMarks")]
    marks: Option<RowMarks<'a, usize>>,
    /// The color each shown cell draws, by index, given to the cell's `Swatch::drawn`; `None` draws the entry's own. It
    /// is not asked for the trailing cell. The names, the accessible values and the selection keep the entries' colors.
    #[prop(func = "Fn(&usize) -> Option<Srgba>")]
    drawn: Option<RowDrawn<'a, usize>>,
    /// Only the cells of the first `n` rows at the laid-out column count are items; the rest are not shown.
    #[prop]
    max_rows: Option<usize>,
    /// The number of cells the table keeps height for, so a list that fills up (recent colors) does not move what is
    /// under it or make its host taller until it holds more. 0, the default, keeps none. [`SwatchRoom`] takes the same
    /// height while the list is empty.
    #[prop]
    room_for: usize,
    /// How the cells lie: a square grid, or touching hexagons. A honeycomb ignores `per_row`, `span`, `wells`,
    /// `spacing`, `max_rows` and `room_for`: its rows follow the count of entries and its cells are `size.icon.md` wide.
    #[prop]
    arrangement: SwatchArrangement,
    /// The icon cell after the entries: its name and glyph.
    trailing: Option<(Label, IconId)>,
    /// Keys each entry for automation as `prefix` followed by its index (`menu.color5` for a prefix `menu.color`), so
    /// a script finds and picks a colour cell by key, as it does any other control.
    #[prop(into, must_use)]
    cell_keys: Option<std::sync::Arc<str>>,
}

impl<'a> SwatchTable<'a> {
    /// The side of a cell, which `SwatchStyle::side` sets.
    fn cell(&self, cx: &StyleCx<'_>) -> f32 {
        cell_side(self.wells, cx)
    }

    /// The style the table shows in under `cx`: its cells are placed with the spaces an app sets.
    fn shown_style(&self, cx: &StyleCx<'_>) -> Arc<SwatchTableStyle> {
        // From `cx`: while the table shows, its own adjustments are there and no longer in `self`.
        resolve_style(cx, self.style_key(), cx.frame_ctx(), Self::style)
    }

    /// A table named `label` of `swatches`, each a name and a colour.
    pub fn new(label: impl Into<Label>, swatches: &'a [(Label, Srgba)]) -> Self {
        SwatchTable {
            common: Common::new(),
            props: ContainerProps::new().sizing(Sizing::FillWidth),
            items: CollectionProps::new()
                .select(SelectMode::Single)
                .activate(ActivateOn::DoubleClick)
                .arrows_select(false)
                .lead_on_open(LeadOnOpen::First)
                .natural_height(true)
                .deletable(true)
                .primary_picks(true),
            swatches,
            selection: None,
            per_row: None,
            span: false,
            tips: false,
            wells: false,
            follow_width: false,
            spacing: SwatchSpacing::Touching,
            marks: None,
            drawn: None,
            max_rows: None,
            room_for: 0,
            arrangement: SwatchArrangement::default(),
            trailing: None,
            cell_keys: None,
        }
        .label(label)
    }

    /// Hands the drag of the cells to the host as `map` gives its payload, as `TileGrid::drag_payload` does.
    #[must_use]
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&ListDrag<usize>) -> Option<P> + Send + Sync + 'static) -> Self {
        self.items = self.items.drag_payload(map);
        self
    }

    /// One icon cell after the entries, at key `swatches.len()`, in the same Tab stop and arrow walk: the Other… cell
    /// of a palette.
    #[must_use]
    pub fn trailing(mut self, label: impl Into<Label>, icon: IconId) -> Self {
        self.trailing = Some((label.into(), icon));
        self
    }

    /// The number of cells: the entries and the trailing cell.
    fn cells(&self) -> usize {
        self.swatches.len() + usize::from(self.trailing.is_some())
    }

    /// The layout of the cells of `source` in `width`.
    fn tiles(&self, source: &dyn ItemSource<usize>, width: f32, cx: &StyleCx<'_>) -> TileLayout {
        let style = self.shown_style(cx);
        let (cell, gap) = (self.cell(cx), style.gap.max(0.0));
        let tiles = match self.per_row {
            Some(columns) => {
                let columns = columns.max(1);
                let spans = self.span && width.is_finite() && width > 0.0;
                if spans {
                    // A gap that would leave the cells no width takes half of it.
                    let gaps = (columns - 1) as f32;
                    let gap = if gap * gaps < width { gap } else { width / 2.0 / gaps };
                    let tile = Vec2::new((width - gap * gaps) / columns as f32, cell);
                    TileLayout::new(source, width, tile, gap).row_gap(style.row_gap).in_columns(columns)
                } else {
                    // Cells past the room's edge would be cut off and out of reach: a room for fewer takes more rows.
                    let tiles = TileLayout::new(source, width, Vec2::splat(cell), gap).row_gap(style.row_gap);
                    let fit = tiles.columns();
                    tiles.in_columns(columns.min(fit))
                }
            }
            None => TileLayout::new(source, width, Vec2::splat(cell), gap).row_gap(style.row_gap),
        };
        tiles.room_for(self.room_for)
    }

    /// Whether Shift or Cmd adds cells to the selection.
    #[must_use]
    pub fn multiple(mut self, on: bool) -> Self {
        self.items = self.items.select(if on { SelectMode::Multi } else { SelectMode::Single });
        self
    }

    /// Shows the table.
    pub fn show_all(mut self, ui: &mut Ui) -> SwatchTableOutput {
        self = self.with_changes(ui);
        let (swatches, tips, wells) = (self.swatches, self.tips, self.wells);
        let cell_keys = self.cell_keys.take();
        let shape = if self.arrangement == SwatchArrangement::Honeycomb { SwatchShape::Hexagon } else { SwatchShape::Square };
        let marks = self.marks.take();
        let drawn = self.drawn.take();
        // A clone, not a take: `ideal_width` reads the trailing cell while the table shows.
        let trailing = self.trailing.clone();
        let rows = match &trailing {
            Some((name, _)) => SwatchRows::new(swatches).trailing(name),
            None => SwatchRows::new(swatches),
        };
        self.show_items(ui, &rows, &mut |key, _| {
            let (name, cell) = match (swatches.get(*key), &trailing) {
                (Some((name, color)), _) => (name.clone(), Swatch::new(name.clone(), *color)),
                (None, Some((name, icon))) => (name.clone(), Swatch::icon(name.clone(), icon.clone())),
                // The rows name no key past the trailing cell; a mixed well keeps the closure total without a panic.
                (None, None) => (Label::Empty, Swatch::new(Label::Empty, craft_behavior::Mixed::<Srgba>::Mixed)),
            };
            let cell = cell.cell().shape(shape);
            let cell = if wells { cell.well() } else { cell };
            let cell = match &marks {
                Some(marks) => cell.marks(marks.of(key)),
                None => cell,
            };
            let cell = match &cell_keys {
                Some(prefix) if *key < swatches.len() => cell.automation_key(format!("{prefix}{key}")),
                _ => cell,
            };
            let cell = match drawn.as_ref().filter(|_| *key < swatches.len()).and_then(|drawn| drawn.of(key)) {
                Some(color) => cell.drawn(color),
                None => cell,
            };
            if tips { cell.tooltip(name) } else { cell }
        })
    }
}

/// The side of a table's cell, as the swatch in it has it: a well at the control height, or a small touching cell.
fn cell_side(wells: bool, cx: &StyleCx<'_>) -> f32 {
    let cell = Swatch::new(Label::Empty, Srgba::BLACK).cell();
    let cell = if wells { cell.well() } else { cell };
    resolve_style(cx, cell.style_key(), cx.frame_ctx(), Swatch::<()>::style).side
}

/// The gap between two of a table's cells.
fn cell_gap(spacing: SwatchSpacing, cx: &StyleCx<'_>) -> f32 {
    match spacing {
        SwatchSpacing::Spaced => cx.tokens.space.gap.item,
        SwatchSpacing::Touching => 0.0,
    }
}

/// The room a [`SwatchTable`] with the same cells keeps with the same [`room_for`](SwatchTable::room_for), for a host
/// whose list is still empty: it fills the width, is as tall as the rows of its cells at that width, draws nothing and
/// has no node in the accessibility tree.
#[must_use = "show the room with `show`"]
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(unregistered)]
pub struct SwatchRoom {
    #[common]
    common: Common,
    cells: usize,
    /// Whether the table's cells are wells at the control height, as [`SwatchTable::wells`].
    #[style_key]
    #[prop]
    wells: bool,
    /// How the table's cells sit, as [`SwatchTable::spacing`].
    #[style_key]
    #[prop]
    spacing: SwatchSpacing,
}

impl SwatchRoom {
    /// The room of `cells` small touching cells.
    pub fn new(cells: usize) -> Self {
        SwatchRoom { common: Common::new(), cells, wells: false, spacing: SwatchSpacing::Touching }
    }
}

/// The style of a [`SwatchRoom`]: the size of its cells, the gap between them and the padding around them.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SwatchRoomStyle {
    /// The padding around the cells and the least size, those of the table this keeps room for
    /// ([`SwatchTableStyle::metrics`]).
    #[style(metrics)]
    pub metrics: Metrics,
    /// The side of a cell: `size.icon.md`, or the control height for a room of wells.
    #[style(closed = "the table this keeps room for sizes its cells as `SwatchStyle::side`; an `Adjust` of it changes both")]
    cell: f32,
    /// The space between the cells of a row.
    #[style(closed = "it is the table's; an `Adjust` of `SwatchTableStyle::gap` changes both")]
    gap: f32,
    /// The space between the rows.
    #[style(closed = "it is the table's; an `Adjust` of `SwatchTableStyle::row_gap` changes both")]
    row_gap: f32,
}

impl Component for SwatchRoom {
    const ROLE: Role = Role::None;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = SwatchRoomStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: SwatchRoomStyleKey) -> SwatchRoomStyle {
        let table = SwatchTable::new(Label::Empty, &[]).spacing(key.spacing).wells(key.wells);
        let table = resolve_style(cx, table.style_key(), cx.frame_ctx(), SwatchTable::style);
        let metrics = Metrics::new().padding(table.metrics.padding).min_size(table.metrics.min_size);
        SwatchRoomStyle { metrics, cell: cell_side(key.wells, cx), gap: table.gap, row_gap: table.row_gap }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    fn height_follows_width(&self) -> bool {
        true
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let cell = cx.style.cell;
        let padding = cx.style.metrics.padding.start + cx.style.metrics.padding.end;
        let width = match cx.proposal {
            Proposal::Width(width) => width - padding,
            Proposal::Size(room) => room.x - padding,
            _ => cx.room.unwrap_or(cell),
        };
        let height = TileLayout::new(&SwatchRows::new(&[]), width, Vec2::splat(cell), cx.style.gap.max(0.0))
            .row_gap(cx.style.row_gap)
            .room_for(self.cells)
            .content_size()
            .y;
        Vec2::new(cell, height as f32)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The style of a table: the focus ring around the whole table, the surface an app gives it, and the space
/// between its cells, which are swatch faces (`SwatchStyle::side` sizes them).
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SwatchTableStyle {
    /// The padding around the cells, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// A surface under the whole table: a frame round it, a fill. The `metrics` padding keeps the cells off a frame.
    #[style(surface)]
    pub surface: Option<SurfaceLook>,
    /// The space between the cells of a row; at least 0.
    pub gap: f32,
    /// The space between the rows; at least 0.
    pub row_gap: f32,
}

impl Component for SwatchTable<'_> {
    const SINGLE_VALUE: bool = true;
    const ROLE: Role = Role::LIST_BOX;
    const PARTS: bool = false;
    type Style = SwatchTableStyle;
    type Output = SwatchTableOutput;

    fn style(cx: &StyleCx<'_>, key: SwatchTableStyleKey) -> SwatchTableStyle {
        let gap = cell_gap(key.spacing, cx);
        SwatchTableStyle { metrics: Metrics::new(), focus: cx.focus_look(), surface: None, gap, row_gap: gap }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> SwatchTableOutput {
        let selection = cx.collection_selection().cloned().unwrap_or_default();
        let response = cx.collection_response();
        let open = response.events.iter().find_map(|event| match event {
            CollectionEvent::Activate(key) => Some(*key),
            _ => None,
        });
        let changed = response.events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. }));
        let picked = response.events.iter().find_map(|event| match event {
            CollectionEvent::Picked { key, .. } => Some(*key),
            _ => None,
        });
        let delete = response
            .events
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Delete(keys) => Some(keys.iter().copied()),
                _ => None,
            })
            .flatten()
            .collect();
        let hovered = response.shown.iter().find(|row| row.hovered).map(|row| row.key);
        let preview = cx.memory::<Previewed>().follow(hovered);
        SwatchTableOutput {
            response: response.response,
            selected: selection.lead.filter(|_| changed).or(picked),
            chosen: selection.items,
            open,
            context: response.menu.map(|request| request.key),
            delete,
            preview,
        }
    }
}

impl Collection for SwatchTable<'_> {
    type Key = usize;
    type ItemLayout = SwatchLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Swatch;
    type ItemEvent = std::convert::Infallible;
    const MEMBERS: bool = true;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        self.selection.as_mut().map(Bind::reborrow)
    }

    /// Where the table takes its width from its content it asks for every cell in one row, or its count per row: the
    /// room it is offered then wraps the cells, as it does where it is given the width. With `follow_width` it asks
    /// for one cell and wraps to the width the host's other content sets.
    fn ideal_width(&self, _item: Option<Vec2>, _line: crate::contract::Line, cx: &StyleCx<'_>) -> f32 {
        let (cells, cell) = (self.cells(), self.cell(cx));
        if self.arrangement == SwatchArrangement::Honeycomb {
            return HoneycombLayout::new(cells, cell).columns() as f32 * cell + 0.5;
        }
        let wrapped = if self.follow_width { cells.min(1) } else { cells };
        let columns = self.per_row.map_or(wrapped, |columns| columns.max(1).min(cells));
        // Half a point over, so the division that counts the columns back never rounds below `columns`.
        columns as f32 * cell + columns.saturating_sub(1) as f32 * self.shown_style(cx).gap.max(0.0) + 0.5
    }

    /// Its cells have one size, which `ideal_width` reads from the style, so no cell is built to measure a width.
    fn width_from_items(&self) -> bool {
        false
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, cx: &StyleCx<'_>) -> SwatchLayout {
        if self.arrangement == SwatchArrangement::Honeycomb {
            return SwatchLayout::Honeycomb(HoneycombLayout::new(source.len(), self.cell(cx)));
        }
        let layout = self.tiles(source, width, cx);
        let Some(rows) = self.max_rows else { return SwatchLayout::Grid(layout) };
        // The cap is a count of the cells the room lays out in `rows` rows, so it follows the layout's columns.
        let keep = rows.saturating_mul(layout.columns()).min(self.swatches.len());
        SwatchLayout::Grid(self.tiles(&SwatchRows::new(&self.swatches[..keep]), width, cx))
    }
}
