//! `BodyLayout` and the layout of a body: the physical egui layout, the measured placement of `Row` End and
//! Center and of each row child on the row's line, and the cursors of `Grid` and of a `Row` that spreads its children.

use super::column_group::{ColumnGroup, Columns};
use crate::contract::InBar;
use crate::runtime::access::scope;
use crate::runtime::egui::{alloc, child, pass};
use crate::runtime::env::{ColumnSweep, Env, RowLine, Scoped, Shrink, ViewCell, ViewLine};
use crate::runtime::frame::{PerViewport, Stamped, Stored};
use crate::runtime::layout_memory;
use crate::runtime::lazy::AskedWidth;
use crate::runtime::measure;
use crate::runtime::memory::sub;
use crate::runtime::pass_state;
use craft_behavior::layout_memory::measure_tolerance;
use craft_behavior::{Axis, ColumnWidth, Flow, GridCursor, GridMeasure};
use egui::{Id, IdMap, Rect, Ui, Vec2};
use std::borrow::Cow;

/// How a body lays out its children, in reading order: mirrored under a right-to-left direction.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum BodyLayout {
    /// Children one under another.
    Stack,
    /// Children side by side. `wrap` continues on a new line; `align` places the block along the row.
    #[non_exhaustive]
    Row {
        /// Whether children continue on a new line.
        wrap: bool,
        /// Where the block of children sits along the row.
        align: RowAlign,
    },
    /// Children side by side from the reading start, on one line as tall as the room the body is given: a child as tall
    /// as the room starts at its top, a child that fills its line fills the room, and a shorter one sits on its middle.
    TopRow,
    /// Children row-major over `columns`: a child in flow takes the next cell.
    #[non_exhaustive]
    Grid {
        /// The width rule of each column.
        columns: Cow<'static, [ColumnWidth]>,
        /// What the grid does when its columns do not fit beside each other.
        fit: GridFit,
        /// Where a cell shorter than its row stands in it.
        cells: CellAlign,
    },
}

/// Where a `Grid` sets a cell that is shorter than its row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CellAlign {
    /// In the row's middle: a form's label beside a taller control.
    #[default]
    Center,
    /// At the row's top: panels of different heights side by side whose first lines stand level (the Color Picker's
    /// field groups, its buttons beside its compare block).
    Top,
}

/// What a `Grid` does when the least widths of its columns do not fit beside each other in its room. For `Stack`, a
/// column's least is what its cells take at their least, and no less than the least the app declared for it
/// (`ColumnWidth::fill_at_least`). A `Fixed` column counts at its width and a column that gives way
/// (`ColumnWidth::giving_way`) at its declared least, whatever their cells take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GridFit {
    /// The cells go one under another across the room, so no column is cut: a form that reflows in a narrow panel.
    #[default]
    Stack,
    /// The columns stay beside each other and are no narrower than their cells' own widths (a `Fixed` column keeps
    /// the width the app gave it). The grid overflows its room when the columns need more. Use this for a component
    /// whose arrangement a narrow room must not change, such as the Color Picker's channel groups.
    Fixed,
}

/// Where a `Row` places its block of children along the row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RowAlign {
    /// At the start edge.
    #[default]
    Start,
    /// Centred.
    Center,
    /// At the end edge.
    End,
    /// Align each line of wrapping component slots to the end edge in reading order.
    EndEachLine,
    /// Spread over the row: the first child at the start edge, the last at the end edge, and the room left shared
    /// equally between the children (a footer's leading slot and its buttons). One child sits at the start edge. A row
    /// that wraps spreads its children the same way while they fit one line; once they take more lines, each line
    /// starts at the start edge. In a row that does not wrap and is too short for its children, but fits them at their
    /// least widths, blank room goes first (a field's length past its text), then texts that elide or wrap and links
    /// that elide narrow, and only then a button's label is cut.
    SpaceBetween,
}

impl BodyLayout {
    /// Children one under another.
    pub const fn stack() -> Self {
        BodyLayout::Stack
    }

    /// Children side by side from the start edge, with no wrap.
    pub const fn row() -> Self {
        BodyLayout::Row { wrap: false, align: RowAlign::Start }
    }

    /// Children row-major over `columns`: a `'static` slice, or columns built in the pass. The cells are the body's
    /// craft children: an egui container shown in the body is no cell, and egui places it below the cells placed so
    /// far. The rows after it are placed over it: show it as the last child, or put it in a craft body (`Row`), which
    /// takes a cell.
    pub fn grid(columns: impl Into<Cow<'static, [ColumnWidth]>>) -> Self {
        BodyLayout::Grid { columns: columns.into(), fit: GridFit::Stack, cells: CellAlign::Center }
    }

    /// A `Grid` with `fit`; any other layout is unchanged.
    pub fn fit(self, fit: GridFit) -> Self {
        match self {
            BodyLayout::Grid { columns, cells, .. } => BodyLayout::Grid { columns, fit, cells },
            other => other,
        }
    }

    /// A `Grid` with `cells`; any other layout is unchanged.
    pub fn cells(self, cells: CellAlign) -> Self {
        match self {
            BodyLayout::Grid { columns, fit, .. } => BodyLayout::Grid { columns, fit, cells },
            other => other,
        }
    }

    /// A `Row` that wraps; any other layout is unchanged. In a bar, a row placed from its start that is too long for one
    /// line first narrows its selects and elidable text to fit it, from the end, as a bar's row that does not wrap does,
    /// and continues on a new line only when they do not fit it even at their least.
    pub fn wrap(self, on: bool) -> Self {
        match self {
            BodyLayout::Row { align, .. } => BodyLayout::Row { wrap: on, align },
            other => other,
        }
    }

    /// A `Row` with `align`; any other layout is unchanged.
    pub fn align(self, align: RowAlign) -> Self {
        match self {
            BodyLayout::Row { wrap, .. } => BodyLayout::Row { wrap, align },
            other => other,
        }
    }
}

/// The cursors of the `Grid` and spread `Row` bodies running this pass, by body id.
#[derive(Default)]
pub(crate) struct Cursors(IdMap<Cursor>);

/// The sum of the weights of the children that fill the main axis of each `Stack` or `Row` body measured this pass, by
/// body id.
#[derive(Default)]
pub(crate) struct FillCounts(pub(crate) IdMap<(f32, u32)>);

/// The children that carry a rank (`ContainerProps::fit_rank`) of each `Stack` body in the first sweep of its measuring
/// run, in order, by body id: an entry is open only while that sweep runs (`report_stack_rank`).
#[derive(Default)]
pub(crate) struct StackRanks(IdMap<Vec<StackRanked>>);

/// A child of a `Stack` that carries a rank, as the stack's first sweep found it.
#[derive(Clone, Copy)]
struct StackRanked {
    id: Id,
    /// Its extent down the stack.
    extent: f32,
    rank: u8,
}

/// The axis and the number of children that fill it of each `Stack` or `Row` body in the first sweep of its measuring
/// run, counted at any room, by body id (`content_fills`).
#[derive(Default)]
pub(crate) struct ContentFills(IdMap<(Axis, u32)>);

/// The memoized views running this pass whose content holds a direct child that fills the axis the body around the
/// view shares (`Scoped::fill_view`), by view id, with that axis and the weight of each such child, by child id.
#[derive(Default)]
pub(crate) struct ViewFills(IdMap<(Axis, IdMap<f32>)>);

/// Memoized views whose direct content fills their surrounding body's measuring axis.
#[derive(Default)]
pub(crate) struct ViewContentFills(IdMap<Axis>);

/// What the direct children of each memoized view's content run under way did so far (`count_view_child`).
#[derive(Default)]
pub(crate) struct ViewChildren(IdMap<ViewChildCount>);

/// What the direct children of one memoized view's content did so far.
#[derive(Clone, Copy, Default)]
struct ViewChildCount {
    facts: crate::runtime::lazy::ContentFacts,
    /// The tallest slot a child took.
    height: f32,
    /// The widest child, at its slot or at the content that ran past it (`report_overhang`).
    width: f32,
    /// The tallest child at its own height, without the height of the line it took.
    own: f32,
    /// Whether a child was counted.
    counted: bool,
    /// The width of the next child's content, where that child fills the content column the view is in
    /// (`fills_next_cell`).
    next_fills: Option<f32>,
}

/// What makes a child of a content-sized `Stack` column a held child: it measures at its own width while the column
/// settles its width from the others, and the column's second sweep gives it the settled width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeldKind {
    /// A fill-width child: it shows across the width the column settles on.
    Fill,
    /// A picture whose height follows from its width that took its least for want of room
    /// (`MeasureCx::picture_size`): it shows at the width it sizes at in the column's width, which may be narrower than
    /// the column.
    Picture,
    /// A fill-width container whose least width decides its width, its body a content-sized `Stack` column
    /// (`BodyHooks::plan_regions` reports it): it shows across the column's width, and laid out across it its own fill
    /// children take that width where its content-sized measure left them at their measures. Whatever width it
    /// measured at, the column sweeps again.
    Column,
}

/// The held children of each content-sized `Stack` column in its measuring run, by column id: each child's kind and
/// the narrowest width it measured at in the column's first sweep, by child id.
#[derive(Default)]
pub(crate) struct HeldWidths(IdMap<IdMap<(HeldKind, f32)>>);

/// Reports a held child `child` of the content-sized column `column` in its first sweep: its kind and the `width` it
/// measured at. A column with no first sweep open takes no report.
pub(crate) fn report_held(ctx: &egui::Context, column: Id, child: Id, kind: HeldKind, width: f32) {
    pass_state::with::<HeldWidths, _>(ctx, |held| {
        if let Some(children) = held.0.get_mut(&column) {
            let entry = children.entry(child).or_insert((kind, width));
            // A container that lays its content out as a column reports its kind once its own body ran, after the
            // width `place_root` reported for it in flow: the kind of the two is its own.
            if kind == HeldKind::Column {
                entry.0 = HeldKind::Column;
            }
            entry.1 = entry.1.min(width);
        }
    });
}

/// The kind of the held child `child` of the column `column`, as the column's first sweep reported it, while the
/// column's measuring run runs.
pub(crate) fn held_kind(ctx: &egui::Context, column: Id, child: Id) -> Option<HeldKind> {
    pass_state::with::<HeldWidths, _>(ctx, |held| held.0.get(&column).and_then(|children| children.get(&child)).map(|(kind, _)| *kind))
}

/// How a paragraph or a wrapping row lays its lines out in a content-sized column that other content made wider than
/// the line length (`ContainerProps::wrap_width`). An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum ParagraphSpan {
    /// At the line length: a paragraph keeps its lines that long and a spread wrapping row spreads over that length.
    #[default]
    LineLength,
    /// Across the width the column settles on: the line length bounds what the text adds to the column's width, not
    /// the width it shows at, and the column sweeps again across its width (`layout::LineBreaks`). FilmCraft's.
    Column,
}

/// How a row given its width counts a unit that is a body (a column, a captioned field, a nested row) in its counting
/// sweep, before its shrink step gives the unit its width. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum RowUnitCount {
    /// In the room the row has left of its line: the unit measures as it then runs, a picture in it at the width it
    /// shows and a label beside or above its control as it stands there. A unit that carries a rank
    /// (`ContainerProps::fit_rank`) counts as under `Asked`.
    #[default]
    Room,
    /// At the width it asks for, in a room unbounded along x, and narrowed to the width the row gives it after: a
    /// narrow footer moves its trailing actions below its leading controls rather than past the room's end. FilmCraft's.
    Asked,
}

/// Whether a body placed under `scoped` is a unit of a row given its width that the row counts at the width it asks
/// for, in no room: every unit under `RowUnitCount::Asked`, and under any count one that carries a rank (`ranked`). A
/// ranked unit leaves the row whole when the row does not fit at that width, so it never narrows to what is left of
/// the line.
pub(crate) fn counts_in_no_room(scoped: &Scoped, ranked: bool) -> bool {
    let counted = matches!(scoped.shrink, Some(Shrink::Count(_))) && !scoped.content.0;
    counted && (ranked || scoped.values.get::<RowUnitCount>() == RowUnitCount::Asked)
}

/// The content-sized `Stack` columns under a line length for paragraphs (`Scoped::measure`) whose first sweep runs
/// now, innermost last, each with whether a paragraph or a wrapping row in it, at any depth, broke its lines at that
/// length (`report_line_break`). Such a column that settles wider than the line length sweeps again with its width
/// as the line length, so the text spans the column as the real run shows it.
#[derive(Default)]
pub(crate) struct LineBreaks(Vec<(Id, bool)>);

/// A paragraph's or a wrapping row's report that it broke its lines at the line length, as a measuring run hands it
/// forward: a pass that takes a body's kept transcript makes it again, so every column open around it learns it.
struct LineBroke;

impl layout_memory::Contribution for LineBroke {
    fn apply(&self, ctx: &egui::Context) {
        pass_state::with::<LineBreaks, _>(ctx, |open| open.0.iter_mut().for_each(|(_, broke)| *broke = true));
    }

    fn report(&self) -> Option<(Id, f32)> {
        None
    }

    fn undo(&self, ctx: &egui::Context) -> layout_memory::TakeBack {
        let was = pass_state::with::<LineBreaks, _>(ctx, |open| open.0.clone());
        Box::new(move |ctx| {
            pass_state::with::<LineBreaks, _>(ctx, |open| {
                for (column, broke) in &mut open.0 {
                    if let Some((_, before)) = was.iter().find(|(id, _)| id == column) {
                        *broke = *before;
                    }
                }
            });
        })
    }
}

/// Reports, in a measuring run, that a paragraph or a wrapping row broke its lines at the line length of its scope:
/// it would take more of a column that settles wider. Outside the first sweep of such a column it does nothing.
pub(crate) fn report_line_break(ctx: &egui::Context) {
    if measure::active(ctx) && pass_state::with::<LineBreaks, _>(ctx, |open| !open.0.is_empty()) {
        layout_memory::contribute(ctx, std::sync::Arc::new(LineBroke));
    }
}

/// The unwrapped `Row` bodies whose counting sweep runs now, innermost last, each with whether a content-sized `Stack`
/// column in one of its units, at any depth, ran in no room (`report_column_in_no_room`). Such a row sweeps its units
/// again at the widths its shrink step gave them, so the column runs in that width and its held children (a picture,
/// a child that fills the width) measure as they show.
#[derive(Default)]
pub(crate) struct CountedRows(Vec<(Id, bool)>);

fn counting_row<R>(ctx: &egui::Context, id: Id, sweep: impl FnOnce() -> R) -> (R, bool) {
    struct CountingRow<'a> {
        ctx: &'a egui::Context,
        depth: usize,
    }

    impl Drop for CountingRow<'_> {
        fn drop(&mut self) {
            pass_state::with::<CountedRows, _>(self.ctx, |open| open.0.truncate(self.depth));
        }
    }

    let depth = pass_state::with::<CountedRows, _>(ctx, |open| {
        let depth = open.0.len();
        open.0.push((id, false));
        depth
    });
    let _row = CountingRow { ctx, depth };
    let inner = sweep();
    let no_room = depth == 0 && pass_state::with::<CountedRows, _>(ctx, |open| open.0.last().is_some_and(|(_, no_room)| *no_room));
    (inner, no_room)
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn counting_row_unwind_leaves_the_context_ready_for_another_row() {
    use crate::runtime::memory;

    let ctx = egui::Context::default();
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        counting_row(&ctx, memory::unique("interrupted row"), || std::panic::resume_unwind(Box::new("row measurement interrupted")));
    }));
    assert!(failed.is_err());

    let (_, no_room) = counting_row(&ctx, memory::unique("next row"), || {
        layout_memory::Contribution::apply(&ColumnInNoRoom, &ctx);
    });
    assert!(no_room);
}

/// A content-sized column's report that it ran in no room in a row's counting sweep, as a measuring run hands it
/// forward: a pass that takes a body's kept transcript makes it again, so every row counting around it learns it.
struct ColumnInNoRoom;

impl layout_memory::Contribution for ColumnInNoRoom {
    fn apply(&self, ctx: &egui::Context) {
        pass_state::with::<CountedRows, _>(ctx, |open| open.0.iter_mut().for_each(|(_, no_room)| *no_room = true));
    }

    fn report(&self) -> Option<(Id, f32)> {
        None
    }

    fn undo(&self, ctx: &egui::Context) -> layout_memory::TakeBack {
        let was = pass_state::with::<CountedRows, _>(ctx, |open| open.0.clone());
        Box::new(move |ctx| {
            pass_state::with::<CountedRows, _>(ctx, |open| {
                for (row, no_room) in &mut open.0 {
                    if let Some((_, before)) = was.iter().find(|(id, _)| id == row) {
                        *no_room = *before;
                    }
                }
            });
        })
    }
}

/// Reports, in a measuring run, that a content-sized column ran in no room: its held children kept the widths they
/// measured at, which a row's counting sweep does not show them at. Outside a row's counting sweep it does nothing.
fn report_column_in_no_room(ctx: &egui::Context) {
    if measure::active(ctx) && pass_state::with::<CountedRows, _>(ctx, |open| !open.0.is_empty()) {
        layout_memory::contribute(ctx, std::sync::Arc::new(ColumnInNoRoom));
    }
}

/// The containers in a measuring run now and the `SpaceBetween` rows whose sweep places its children now, innermost
/// last, each with what its bodies, at any depth, show less of than their whole content (`report_cut`). A body cut in
/// its room may take less than all of it, since a cut line ends where its last whole character does: a row with a cut
/// label in it is short all the same, and a cut container measures again in a wider room (`Measured::cut`).
#[derive(Default)]
pub(crate) struct CutLabels(Vec<CutFrame>);

#[derive(Clone, Copy)]
struct CutFrame {
    id: Id,
    /// A `SpaceBetween` row, not a container.
    row: bool,
    /// Something was narrowed below its whole width.
    any: bool,
    /// A label was cut.
    label: bool,
}

/// Opens the frame of container `id`, whose measuring run begins. [`close_cuts`] closes it.
pub(crate) fn open_cuts(ctx: &egui::Context, id: Id) {
    pass_state::with::<CutLabels, _>(ctx, |open| open.0.push(CutFrame { id, row: false, any: false, label: false }));
}

/// Closes the frame [`open_cuts`] opened for `id` and returns whether anything in the container was cut in its run.
pub(crate) fn close_cuts(ctx: &egui::Context, id: Id) -> bool {
    pass_state::with::<CutLabels, _>(ctx, |open| {
        let at = open.0.iter().rposition(|frame| frame.id == id && !frame.row);
        at.is_some_and(|at| open.0.drain(at..).next().is_some_and(|frame| frame.any))
    })
}

/// Runs `sweep`, a sweep of the `SpaceBetween` row `id` that places its children, and returns whether a label in one of
/// its bodies was cut in it.
fn finding_cut_labels<R>(ctx: &egui::Context, id: Id, sweep: impl FnOnce() -> R) -> (R, bool) {
    struct Finding<'a> {
        ctx: &'a egui::Context,
        depth: usize,
    }

    impl Drop for Finding<'_> {
        fn drop(&mut self) {
            pass_state::with::<CutLabels, _>(self.ctx, |open| open.0.truncate(self.depth));
        }
    }

    let depth = pass_state::with::<CutLabels, _>(ctx, |open| {
        let depth = open.0.len();
        open.0.push(CutFrame { id, row: true, any: false, label: false });
        depth
    });
    let _finding = Finding { ctx, depth };
    let inner = sweep();
    let cut = pass_state::with::<CutLabels, _>(ctx, |open| open.0.get(depth).is_some_and(|frame| frame.label));
    (inner, cut)
}

/// The report that a leaf is cut, as a measuring run hands it forward: a pass that takes a body's kept transcript makes
/// it again, so every frame open around it learns it.
struct Cut {
    label: bool,
}

impl layout_memory::Contribution for Cut {
    fn apply(&self, ctx: &egui::Context) {
        pass_state::with::<CutLabels, _>(ctx, |open| {
            for frame in &mut open.0 {
                frame.any = true;
                frame.label |= self.label;
            }
        });
    }

    fn report(&self) -> Option<(Id, f32)> {
        None
    }

    fn undo(&self, ctx: &egui::Context) -> layout_memory::TakeBack {
        let was = pass_state::with::<CutLabels, _>(ctx, |open| open.0.clone());
        Box::new(move |ctx| {
            pass_state::with::<CutLabels, _>(ctx, |open| {
                for frame in &mut open.0 {
                    if let Some(before) = was.iter().find(|was| was.id == frame.id && was.row == frame.row) {
                        *frame = *before;
                    }
                }
            });
        })
    }
}

/// Whether a measuring sweep of a `SpaceBetween` row places its children now, which a cut label is reported to.
pub(crate) fn finds_cut_labels(ctx: &egui::Context) -> bool {
    measure::active(ctx) && pass_state::with::<CutLabels, _>(ctx, |open| open.0.iter().any(|frame| frame.row))
}

/// Reports, in a measuring run, that a leaf shows less than its whole content, and with `label` that it loses a part of
/// its label by it.
pub(crate) fn report_cut(ctx: &egui::Context, label: bool) {
    if measure::active(ctx) && pass_state::with::<CutLabels, _>(ctx, |open| !open.0.is_empty()) {
        layout_memory::contribute(ctx, std::sync::Arc::new(Cut { label }));
    }
}

/// Reports what a row cut of its leaves: each leaf of `cuts` that shows less than its whole content, with whether it
/// loses a part of its label.
fn report_cuts(ctx: &egui::Context, cuts: impl Iterator<Item = bool>) {
    if let Some(label) = cuts.reduce(|a, b| a | b) {
        report_cut(ctx, label);
    }
}

/// The width the labelled rows of each content-sized `Stack` column take at their label group's widest label, from
/// the column's first sweep in its measuring run, by column id (`report_rows_extent`).
#[derive(Default)]
pub(crate) struct RowsExtents(IdMap<f32>);

/// Reports `extent`, the width the rows of the body laid out as the column `column` take at the widest label of their
/// own group (`ColumnGroup::scope_measured`). A column with no first sweep open takes no report.
pub(crate) fn report_rows_extent(ctx: &egui::Context, column: Id, extent: f32) {
    pass_state::with::<RowsExtents, _>(ctx, |extents| {
        if let Some(widest) = extents.0.get_mut(&column) {
            *widest = widest.max(extent);
        }
    });
}

/// What the first child a measuring sweep placed in flow in each open target reported (`Scoped::first_line`): the y
/// of its first line's centre, or `None` for a child with no line of its own. A container's measuring sweep opens and
/// closes its header's and body's targets; a body's sweep starts its own target afresh.
#[derive(Default)]
pub(crate) struct FirstLines(IdMap<Option<f32>>);

/// What the children of each unwrapped `Row` body took in the sweep of a measuring run running now, by body id.
#[derive(Default)]
pub(crate) struct RowLines(IdMap<LineTook>);

/// What the children of a row took about its line.
#[derive(Clone, Copy, Default)]
pub(crate) struct LineTook {
    /// The lowest centre among the one-line children, from their tops.
    centre: Option<f32>,
    /// How far the one-line children reach below their centre, at most.
    below: f32,
    /// The height of the tallest child of more than one line, or with no line of its own.
    block: f32,
    /// Number of children that contributed to this row's line.
    items: u32,
    /// Whether a non-filling child requested a shrink cap during a tracked shortcut pass.
    shrinks: bool,
}

impl LineTook {
    fn add(&mut self, first: Option<f32>, height: f32) {
        if first.is_some() || height > 0.0 {
            self.items += 1;
        }
        match first {
            Some(first) => {
                self.centre = Some(self.centre.map_or(first, |centre| centre.max(first)));
                self.below = self.below.max(height - first);
            }
            None => self.block = self.block.max(height),
        }
    }

    /// The height of the row once every child sits on the line.
    fn height(self) -> f32 {
        self.centre.map_or(0.0, |centre| centre + self.below).max(self.block)
    }
}

/// The children of each wrapping `Row` body in the sweep or run under way, by body id.
#[derive(Default)]
pub(crate) struct WrapRows(IdMap<WrapTook>);

/// What the children of a wrapping row took so far, and the lines the real run sets them on.
#[derive(Default)]
struct WrapTook {
    /// Each child placed so far: its line, counted from the row's first, and its height.
    children: Vec<(usize, f32)>,
    /// What the children took about a line, as an unwrapped row's children do (`RowLines`): the line a real run that
    /// spreads them on one line sets them on.
    line: LineTook,
    /// The top of the last child's slot.
    top: Option<f32>,
    /// The widths of the children's slots, added up.
    widths: f32,
    /// Each measured line's extent from the flow's start edge.
    ends: Option<Vec<f32>>,
    /// Each planned line's extent, for a real run that aligns lines to the end.
    planned_ends: Option<Vec<f32>>,
    /// In a real run, each child's line and that line's height in this pass's measuring run, while every child so far
    /// went on the line it went on there: `None` in a measuring run, without one, and once a child did not.
    planned: Option<Vec<(usize, f32)>>,
}

/// Starts the children of the wrapping `Row` body `id` afresh; a real run reads the lines this pass's measuring run
/// found for them.
fn open_wraps(ctx: &egui::Context, sizing: bool, id: Id, end_each_line: bool) {
    let count = this_pass(ctx, sizing, sub(id, "wraps")).map_or(0, |count| count.x as usize);
    let planned =
        (count > 0).then(|| (0..count).map(|i| this_pass(ctx, sizing, sub(id, ("wrap", i))).map(|at| (at.x as usize, at.y))).collect()).flatten();
    let planned_ends = if end_each_line && !sizing {
        this_pass(ctx, false, sub(id, "wrap_end_count"))
            .and_then(|count| (0..count.x as usize).map(|line| this_pass(ctx, false, sub(id, ("wrap_end", line))).map(|end| end.x)).collect())
    } else {
        None
    };
    let ends = (end_each_line && sizing).then(Vec::new);
    pass_state::with::<WrapRows, _>(ctx, |rows| rows.0.insert(id, WrapTook { planned, ends, planned_ends, ..WrapTook::default() }));
}

/// Ends the children of the wrapping `Row` body `id`, `room` wide; a measuring run records each child's line and the
/// height of its tallest child. A measuring run returns how many children the row placed and what they took about a
/// line when every one of them sits on its first line and the row's `content`, the size of everything in it (direct
/// egui allocations included), is no taller than its tallest child and no wider than the children with `gap` between
/// them: egui sets anything it wraps below the first line, and a row whose line also holds a direct allocation keeps
/// it in sequence with the children.
fn close_wraps(ctx: &egui::Context, sizing: bool, id: Id, room: Vec2, (content, gap): (Vec2, f32)) -> Option<(usize, LineTook)> {
    let took = pass_state::with::<WrapRows, _>(ctx, |rows| rows.0.remove(&id)).unwrap_or_default();
    if !sizing {
        return None;
    }
    let mut heights: Vec<f32> = Vec::new();
    for &(line, height) in &took.children {
        heights.resize(heights.len().max(line + 1), 0.0);
        if let Some(tallest) = heights.get_mut(line) {
            *tallest = tallest.max(height);
        }
    }
    found(ctx, true, sub(id, "wraps"), room, Vec2::new(took.children.len() as f32, 0.0));
    for (i, &(line, _)) in took.children.iter().enumerate() {
        found(ctx, true, sub(id, ("wrap", i)), room, Vec2::new(line as f32, heights.get(line).copied().unwrap_or_default()));
    }
    if let Some(ends) = took.ends {
        found(ctx, true, sub(id, "wrap_end_count"), room, Vec2::new(ends.len() as f32, 0.0));
        for (line, end) in ends.into_iter().enumerate() {
            found(ctx, true, sub(id, ("wrap_end", line)), room, Vec2::new(end, 0.0));
        }
    }
    let first = heights.first().copied().unwrap_or_default();
    let children = took.widths + took.children.len().saturating_sub(1) as f32 * gap;
    (heights.len() <= 1 && content.y <= first + ONE_LINE_SLACK && content.x <= children + ONE_LINE_SLACK).then_some((took.children.len(), took.line))
}

/// Whether egui puts the next child `width` wide in `ui`, a wrapping row's block, on a new line (`Layout::next_frame`):
/// the line holds something already and the child does not fit the rest of it.
fn wraps(ui: &Ui, width: f32) -> bool {
    let (cursor, max) = (ui.cursor(), ui.max_rect());
    let begun = if ui.layout().main_dir() == egui::Direction::RightToLeft { cursor.right() < max.right() } else { max.left() < cursor.left() };
    begun && ui.available_rect_before_wrap().width() < width
}

/// Counts the next child of `size` placed in `ui`, the block of the wrapping `Row` body that places the children under
/// `env`, on its line: the line egui sets it on, or a line another allocation started. `first` is how far below its
/// top the child's first line's centre lies, as a child of an unwrapped row reports it. Returns the height of that line
/// in this pass's measuring run while each child so far went on the line it went on there; `None` outside a wrapping
/// row, in a measuring run, and once the lines differ.
fn wrap_line(ui: &Ui, env: &Env, size: Vec2, first: Option<f32>) -> Option<f32> {
    wrap_line_on(ui, env, size, first, wraps(ui, size.x))
}

/// `wrap_line` for a child that `starts` a new line when egui put it on one.
fn wrap_line_on(ui: &Ui, env: &Env, size: Vec2, first: Option<f32>, starts: bool) -> Option<f32> {
    let body = env.flow_body.filter(|_| ui.layout().main_wrap)?;
    let top = ui.cursor().top();
    pass_state::with::<WrapRows, _>(ui.ctx(), |rows| {
        let took = rows.0.get_mut(&body)?;
        let line = took.next_line(top, starts);
        let i = took.children.len();
        took.children.push((line, size.y));
        took.line.add(first, size.y);
        let planned = took.planned.as_ref().and_then(|planned| planned.get(i)).filter(|(at, _)| *at == line).map(|(_, height)| *height);
        if planned.is_none() {
            took.planned = None;
        }
        planned
    })
}

impl WrapTook {
    /// The line the next child goes on, whose slot's top is `top`: the line after the last child's when the child
    /// `starts` a new line or sits below the last child's slot, else the last child's.
    fn next_line(&self, top: f32, starts: bool) -> usize {
        match (self.children.last(), self.top) {
            (Some(&(last, _)), Some(was)) if starts || top > was + ONE_LINE_SLACK => last + 1,
            (Some(&(last, _)), _) => last,
            (None, _) => 0,
        }
    }
}

/// The height, in this pass's measuring run, of the line of `ui`, the block of the wrapping `Row` body that places the
/// children under `env`, that a memoized view goes on when its extent is `width` wide: the next line when it does not
/// fit the rest of the line (`wrapped_region`). The view's direct children take that height, at its middle when they
/// are one line, as they do shown without the view (`place_in_cell`). `None` where `wrap_line` would give none: outside
/// a wrapping row, in a measuring run, and once a child went on another line than there. The row counts nothing.
fn view_wrap_line(ui: &Ui, env: &Env, width: f32) -> Option<f32> {
    if env.grid.is_some() {
        return None;
    }
    let body = env.flow_body.filter(|_| ui.layout().main_wrap)?;
    let (top, starts) = (ui.cursor().top(), wraps(ui, width));
    pass_state::with::<WrapRows, _>(ui.ctx(), |rows| {
        let took = rows.0.get(&body)?;
        let line = took.next_line(top, starts);
        took.planned.as_ref()?.get(took.children.len()).filter(|(at, _)| *at == line).map(|(_, height)| *height)
    })
}

/// The region of the next line of `ui`, the block of the wrapping `Row` body that places the children under `env`, when
/// the next child, `width` wide, does not fit the rest of its line: from the line's start edge, the item spacing below
/// what the block holds, as egui sets a child it allocates there (`Layout::next_frame`). A memoized view, whose content
/// runs in a room of its own, takes that region, and the flow goes on past it on that line (`take_view_in_flow`).
/// `None` when the child fits the line, and outside a wrapping row.
pub(crate) fn wrapped_region(ui: &Ui, env: &Env, width: f32) -> Option<Rect> {
    if env.grid.is_some() || env.flow_body.is_none() || !ui.layout().main_wrap || !wraps(ui, width) {
        return None;
    }
    let (max, top) = (ui.max_rect(), ui.min_rect().bottom() + ui.spacing().item_spacing.y);
    Some(Rect::from_min_max(egui::pos2(max.left(), top), egui::pos2(max.right(), max.bottom().max(top))))
}

/// End alignment for a memoized view, which places its contents before taking the slot in the surrounding row.
pub(crate) fn view_wrap_offset(ui: &Ui, env: &Env, width: f32) -> Vec2 {
    let Some(body) = env.flow_body.filter(|_| env.grid.is_none() && ui.layout().main_wrap) else { return Vec2::ZERO };
    let offset = pass_state::with::<WrapRows, _>(ui.ctx(), |rows| {
        let took = rows.0.get(&body)?;
        let line = took.next_line(ui.cursor().top(), wraps(ui, width));
        took.planned.as_ref()?.get(took.children.len()).filter(|(at, _)| *at == line)?;
        took.planned_ends.as_ref()?.get(line).map(|end| wrap_end_offset(ui, *end))
    });
    Vec2::new(offset.unwrap_or_default(), 0.0)
}

/// Horizontal space between the last measured child and the flow's end edge.
fn wrap_end_offset(ui: &Ui, end: f32) -> f32 {
    let width = ui.max_rect().width();
    let spare = if width.is_finite() { (width - end - ONE_LINE_SLACK).max(0.0) } else { 0.0 };
    if ui.layout().main_dir() == egui::Direction::RightToLeft { -spare } else { spare }
}

/// Records a wrapping component's allocated slot and returns any end alignment for its line. The allocation
/// stays in reading order so focus order and which children fit a line stay the same.
fn wrap_took(ui: &Ui, env: &Env, slot: Rect) -> f32 {
    let Some(body) = env.flow_body.filter(|_| ui.layout().main_wrap) else { return 0.0 };
    pass_state::with::<WrapRows, _>(ui.ctx(), |rows| {
        let Some(took) = rows.0.get_mut(&body) else { return 0.0 };
        took.top = Some(slot.top());
        took.widths += slot.width();
        let Some(&(line, _)) = took.children.last() else { return 0.0 };
        let room = ui.max_rect();
        let rtl = ui.layout().main_dir() == egui::Direction::RightToLeft;
        if let Some(ends) = &mut took.ends {
            ends.resize(ends.len().max(line + 1), 0.0);
            ends[line] = if rtl { room.right() - slot.left() } else { slot.right() - room.left() };
        }
        if took.planned.is_some()
            && let Some(end) = took.planned_ends.as_ref().and_then(|ends| ends.get(line))
        {
            return wrap_end_offset(ui, *end);
        }
        0.0
    })
}

/// Opens the first-line targets `targets` of a container's measuring sweep (`Scoped::first_line`).
pub(crate) fn open_first_lines(ctx: &egui::Context, targets: &[Id]) {
    pass_state::with::<FirstLines, _>(ctx, |lines| {
        for target in targets {
            lines.0.remove(target);
        }
    });
}

/// Closes `target`: what the first child placed in flow there reported, `None` when nothing was.
pub(crate) fn close_first_line(ctx: &egui::Context, target: Id) -> Option<Option<f32>> {
    pass_state::with::<FirstLines, _>(ctx, |lines| lines.0.remove(&target))
}

/// Reports a child's first line `at` to `target`, unless an earlier child of the sweep did.
fn report_first_line(ctx: &egui::Context, target: Id, at: Option<f32>) {
    pass_state::with::<FirstLines, _>(ctx, |lines| {
        lines.0.entry(target).or_insert(at);
    });
}

/// The bodies whose flow has placed nothing yet in the sweep or run under way, by body id, each with whether a rule
/// precedes the body's start (`Scoped::after_rule`).
#[derive(Default)]
pub(crate) struct FlowStarts(IdMap<bool>);

/// Where the next child placed in flow under `env` starts: `Some(edge)` while the body that places it has placed
/// nothing yet in this sweep or run, with `after_rule` when a rule precedes that body's start (`Scoped::after_rule`);
/// `None` once a child took room there, and outside a body. The children of a memoized view's content read the flow
/// they go on with (`Scoped::flow_of`).
pub(crate) fn flow_start(ctx: &egui::Context, env: &Env) -> Option<bool> {
    let body = env.flow_of()?;
    pass_state::with::<FlowStarts, _>(ctx, |starts| starts.0.get(&body).copied())
}

/// Opens the flow of the content of the memoized view `view`, which is placed in flow under `env`, and returns its id
/// (`Scoped::view_flow`); `None` when no flow places the view. The content's first child starts that flow when the
/// view starts the flow it stands in, after a rule when the view is; otherwise something precedes it there.
pub(crate) fn open_view_flow(ctx: &egui::Context, env: &Env, view: Id) -> Option<Id> {
    env.flow_of()?;
    let flow = sub(view, "flow");
    let start = flow_start(ctx, env);
    pass_state::with::<FlowStarts, _>(ctx, |starts| match start {
        Some(after_rule) => {
            starts.0.insert(flow, after_rule);
        }
        None => {
            starts.0.remove(&flow);
        }
    });
    Some(flow)
}

/// Whether the next child placed in flow under `env` starts its body's flow (`flow_start`).
pub(crate) fn at_flow_start(ctx: &egui::Context, env: &Env) -> bool {
    flow_start(ctx, env).is_some()
}

/// A child took room in the flow of the body that places the children under `env`: its flow start closes.
pub(crate) fn close_flow_start(ctx: &egui::Context, env: &Env) {
    if let Some(body) = env.flow_of() {
        pass_state::with::<FlowStarts, _>(ctx, |starts| starts.0.remove(&body));
    }
}

/// What the labelled rows of a bracketed `Row` (`ContainerProps::bracket`) reported of their controls in the sweep or
/// run under way, and the rect of the row's last child in flow, by the row's layout id.
#[derive(Default)]
pub(crate) struct Brackets(IdMap<BracketTook>);

/// The controls of a bracket's rows and the child after them.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BracketTook {
    /// The centre line of the first row's control.
    pub(crate) first: Option<f32>,
    /// The centre line of the last row's control.
    pub(crate) last: Option<f32>,
    /// How far the rows' controls reach toward the row's end edge, at most: right, or left under right-to-left.
    pub(crate) end: Option<f32>,
    /// The rect of the row's last child placed in flow: the control in the bracket's middle.
    pub(crate) middle: Option<Rect>,
}

impl BracketTook {
    /// The centre line between the first and the last row's controls, once two rows reported.
    pub(crate) fn centre(&self) -> Option<f32> {
        self.first.zip(self.last).filter(|(first, last)| last > first).map(|(first, last)| (first + last) / 2.0)
    }
}

/// Reports the `control` rect of a labelled row to the bracketed row `row`, its end edge `rtl`-aware.
pub(crate) fn report_bracket_control(ctx: &egui::Context, row: Id, control: Rect, rtl: bool) {
    pass_state::with::<Brackets, _>(ctx, |brackets| {
        if let Some(took) = brackets.0.get_mut(&row) {
            let centre = control.center().y;
            took.first.get_or_insert(centre);
            took.last = Some(centre);
            let end = if rtl { -control.min.x } else { control.max.x };
            took.end = Some(took.end.map_or(end, |was: f32| was.max(end)));
        }
    });
}

/// What the rows of the bracketed row `row` reported in the run that just ended; `None` outside a bracketed row.
pub(crate) fn take_bracket(ctx: &egui::Context, row: Id) -> Option<BracketTook> {
    pass_state::with::<Brackets, _>(ctx, |brackets| brackets.0.remove(&row))
}

/// How a child that fills the main axis of the body it sits in sizes along it.
enum MainFill {
    /// The body is being measured: the child takes no room along the axis and is counted.
    Measuring,
    /// The room it takes along the axis, and the child's least along it.
    Share(f32, f32),
    /// Not a child that shares: it takes the room as before; the child's least along the axis.
    Room(f32),
}

/// The size the child `id` of `ui`'s body takes along `axis`: one fill rule for leaves, containers and the
/// collection's fill width and height. On a bounded axis `Room(least)` gives `least.max(offered)` and
/// `Share(s, least)` gives `least.max(s)`; on an axis the body scrolls or sizes from its content it is `measured`
/// (`measured.max(share)` in a scrolled share); a fill child along y in a content-height row line takes
/// `measured.max(line)`.
///
/// `given` is the caller's own fact: whether the child is given `axis` (a leaf where its body does not size from its
/// content, a container given the axis or held across its column, a collection where it fills). `offered` is the room
/// the flow offers it along `axis`, `measured` what it measured. `env` is the env `ui`'s children are placed under.
/// `weight` is the child's `weight_of`: a share `s` is the share of one weight, which the child takes `weight` times.
#[allow(clippy::too_many_arguments, reason = "the child's place and the facts of its one axis, each from a different caller-side source")]
pub(crate) fn fill_size(ui: &Ui, env: &Env, id: Id, axis: Axis, measured: f32, offered: f32, given: bool, weight: f32) -> f32 {
    count_content_fill(ui.ctx(), env, Some(axis));
    // Across an unwrapped row's content-height line a child that fills is shown across the line the row settled on in
    // its measuring run, where the child measured at its own size.
    if axis == Axis::Y
        && env.content.1
        && let Some(line) = env.row_line.and_then(|line| line.height)
    {
        return measured.max(line);
    }
    if !given {
        return measured;
    }
    note_view_fill(ui.ctx(), env, id, axis, weight);
    // In a body that shares the axis and scrolls along it, a share never cuts the child's content: what is past the
    // view scrolls.
    if env.fill_body.is_some_and(|(_, along)| along == axis) && view_room(ui, env, axis).is_some() {
        return match main_fill(ui, env, id, axis, weight) {
            MainFill::Measuring => 0.0,
            MainFill::Share(share, _) => measured.max(share * weight),
            MainFill::Room(_) => measured,
        };
    }
    // A direct child of a memoized view's content in a body that shares the axis is one of that body's children that
    // fill it, though the view's own room is unbounded: it is counted, then takes its share, as shown without the view.
    // A least-width probe counts it no more than one shown directly.
    let in_view = env.fill_view.is_some_and(|(_, along)| along == axis) && env.fill_body.is_some_and(|(_, along)| along == axis);
    if !offered.is_finite() && (!in_view || env.least) {
        return measured;
    }
    // Down the height, across its body, inside a view that scrolls along y, a fill never cuts the child's content
    // either: a row of mixer strips there is the view's height or the strips' need, whichever is taller, and what is
    // past the view scrolls. Across the width a measured width is a leaf's ideal, not its need, so a fill there keeps
    // the room (a long label still elides).
    let across = env.fill_body.is_none_or(|(_, along)| along != axis);
    // A height set inside the view ends that rule. A fader inside a bounded strip, for example, must
    // fit its row even when the bank around it scrolls. A share of the view still allows overflow.
    let view_scrolls = (env.unbounded.1 || env.room_from_scroll_y) && env.lazy.as_ref().is_some_and(|view| view.axes.1);
    if axis == Axis::Y && across && view_scrolls {
        return measured.max(offered);
    }
    match main_fill(ui, env, id, axis, weight) {
        MainFill::Measuring => 0.0,
        MainFill::Share(share, least) => least.max(share * weight),
        MainFill::Room(_) if !offered.is_finite() => measured,
        MainFill::Room(least) => least.max(offered),
    }
}

/// The weight a component that fills the main axis of its body takes shares of the room by (`Props::fill_weight`):
/// 1 when unset, and a non-finite or non-positive weight counts as 1, so a share is never negative or empty.
pub(crate) fn weight_of(common: &crate::contract::Common) -> f32 {
    common.fill_weight.filter(|weight| weight.is_finite() && *weight > 0.0).unwrap_or(1.0)
}

/// What the child `id` of `ui`'s body that fills along `axis` takes there, with its least along it
/// (`layout_memory::fill_least`). Called once per such child and run.
fn main_fill(ui: &Ui, env: &Env, id: Id, axis: Axis, weight: f32) -> MainFill {
    let Some((body, _)) = env.fill_body.filter(|(_, along)| *along == axis) else { return MainFill::Room(0.0) };
    layout_memory::leaf_fill(ui.ctx(), id, body, axis);
    if let Some(share) = env.fill_share {
        let least = layout_memory::fill_least(ui.ctx(), id, axis);
        if measure::active(ui.ctx()) {
            pass_state::with::<FillCounts, _>(ui.ctx(), |counts| {
                if let Some(entry) = counts.0.get_mut(&sub(body, "least")) {
                    entry.0 = entry.0.max(least);
                }
            });
        }
        return MainFill::Share(share, least);
    }
    if measure::active(ui.ctx()) {
        count_fill(ui.ctx(), body, weight);
        return MainFill::Measuring;
    }
    let tracked = track_fill(ui.ctx(), body, weight);
    let least = if tracked {
        let tag = if axis == Axis::X { "least_x" } else { "least_y" };
        pass_state::with::<FillCounts, _>(ui.ctx(), |counts| counts.0.remove(&sub(id, tag)))
            .map_or_else(|| layout_memory::fill_least(ui.ctx(), id, axis), |(least, _)| least)
    } else {
        layout_memory::fill_least(ui.ctx(), id, axis)
    };
    MainFill::Room(least)
}

/// Notes a direct child or memoized view placed under `env` that fills `axis`, for the first measuring sweep of its
/// body and for the memoized view whose content it belongs to; `None` notes nothing. A replay reports the same fact as
/// a run.
pub(crate) fn count_content_fill(ctx: &egui::Context, env: &Env, axis: Option<Axis>) {
    let Some(axis) = axis else { return };
    if let Some(body) = env.flow_body.filter(|_| measure::active(ctx)) {
        pass_state::with::<ContentFills, _>(ctx, |counts| {
            if let Some((along, count)) = counts.0.get_mut(&body)
                && *along == axis
            {
                *count += 1;
            }
        });
    }
    if let Some((view, along)) = env.content_fill_view.filter(|(_, along)| *along == axis) {
        pass_state::with::<ViewContentFills, _>(ctx, |fills| fills.0.insert(view, along));
    }
}

/// The axis a memoized view's direct content reports filling while its body measures from content. A nested view
/// keeps the axis the outer view reports.
pub(crate) fn view_fill_axis(ctx: &egui::Context, env: &Env) -> Option<Axis> {
    env.flow_body
        .and_then(|body| pass_state::with::<ContentFills, _>(ctx, |counts| counts.0.get(&body).map(|(axis, _)| *axis)))
        .or_else(|| env.content_fill_view.map(|(_, axis)| axis))
}

/// Adds `weight` to `body`'s active real-pass `FillCounts` entry, returning `false` if `run_sharing` is not tracking
/// fills for `body`.
fn track_fill(ctx: &egui::Context, body: Id, weight: f32) -> bool {
    pass_state::with::<FillCounts, _>(ctx, |counts| {
        let Some(count) = counts.0.get_mut(&body) else { return false };
        count.0 += weight;
        count.1 += 1;
        true
    })
}

/// Counts one child that fills the main axis of the sharing body `body` with its weight, in the first sweep of its
/// measuring run.
fn count_fill(ctx: &egui::Context, body: Id, weight: f32) {
    pass_state::with::<FillCounts, _>(ctx, |counts| {
        let entry = counts.0.entry(body).or_insert((0.0, 0));
        entry.0 += weight;
        entry.1 += 1;
    });
}

/// Counts the memoized view whose content fills the main axis of the sharing body that places children under `env` as
/// one child that fills it with `weight`, the weight its filling content recorded (`take_view_fill`), in the first
/// sweep of the body's measuring run (`counting_fills`), as a child shown there directly is counted.
pub(crate) fn count_fill_view(ctx: &egui::Context, env: &Env, weight: f32) {
    if let Some((body, _)) = env.fill_body {
        count_fill(ctx, body, weight);
    }
}

/// How many fill counts the measuring sweeps of this pass left open (`FillCounts`).
#[cfg(feature = "testing")]
pub(crate) fn open_fill_counts(ctx: &egui::Context) -> usize {
    pass_state::with::<FillCounts, _>(ctx, |counts| counts.0.len())
}

/// Notes the child `id` placed under `env` that fills `axis` with `weight` for the memoized view whose content it is a
/// direct child of (`Scoped::fill_view`), when that view's body shares `axis`. A memoized view in that content notes the
/// sum of its own filling children, so the outer view counts them when it replays.
pub(crate) fn note_view_fill(ctx: &egui::Context, env: &Env, id: Id, axis: Axis, weight: f32) {
    if let Some((view, along)) = env.fill_view.filter(|(_, along)| *along == axis) {
        pass_state::with::<ViewFills, _>(ctx, |fills| fills.0.entry(view).or_insert_with(|| (along, IdMap::default())).1.insert(id, weight));
    }
}

/// Opens the record of whether the content of the memoized view `view` fills the axis its body shares, before its run.
pub(crate) fn open_view_fill(ctx: &egui::Context, view: Id) {
    pass_state::with::<ViewFills, _>(ctx, |fills| fills.0.remove(&view));
    pass_state::with::<ViewContentFills, _>(ctx, |fills| fills.0.remove(&view));
}

/// The axis the content of the memoized view `view` filled in the run that just ended, with the sum of the weights of
/// the children that filled it, as `fill_size` noted them; closes the record. The view is counted with that sum, as
/// its filling children shown without the view would be.
pub(crate) fn take_view_fill(ctx: &egui::Context, view: Id) -> Option<(Axis, f32)> {
    pass_state::with::<ViewFills, _>(ctx, |fills| fills.0.remove(&view)).map(|(axis, weights)| (axis, weights.values().sum()))
}

/// Closes a memoized view's content-fill record and reports it to the surrounding body or view.
pub(crate) fn take_view_content_fill(ctx: &egui::Context, env: &Env, view: Id, memo: bool) -> Option<Axis> {
    let axis = memo.then(|| pass_state::with::<ViewContentFills, _>(ctx, |fills| fills.0.remove(&view))).flatten();
    count_content_fill(ctx, env, axis);
    axis
}

/// Tracks a memoized view whose content fills the sharing body's main axis when `run_sharing` skipped measurement
/// (`fixed_extent` shortcut) and has no `share` record yet: counts it in `FillCounts` so a lone filling view runs in
/// one pass, while `>= 2` fills or an overflowing sibling trigger a measured re-run.
pub(crate) fn ask_fill_share(ctx: &egui::Context, env: &Env, axis: Axis, weight: f32) {
    if !shares_along(env, axis) {
        return;
    }
    if let Some((body, _)) = env.fill_body.filter(|(_, along)| *along == axis)
        && !track_fill(ctx, body, weight)
    {
        layout_memory::ask_discard(ctx);
        pass_state::with::<FillCounts, _>(ctx, |counts| counts.0.insert(sub(body, "needs_share"), (0.0, 1)));
    }
}

/// The share of one weight a child placed under `env` that fills its body along `axis` takes there, once its body knows
/// it: a child of weight `w` is measured and shown in `w` times it along that axis, in the measuring run's second sweep
/// and in the real run alike.
pub(crate) fn fill_share(env: &Env, axis: Axis) -> Option<f32> {
    env.fill_body.filter(|(_, along)| *along == axis).and(env.fill_share)
}

/// Whether a real-pass leaf filling `axis` inside `env` needs its live `Proposal::Min` recorded for `main_fill`
/// because `run_sharing` is tracking fills without a `share` record (`fixed_extent` shortcut).
pub(crate) fn needs_fill_least(ctx: &egui::Context, env: &Env, axis: Axis) -> bool {
    !measure::active(ctx)
        && shares_along(env, axis)
        && env.fill_body.is_some_and(|(body, along)| {
            along == axis && env.fill_share.is_none() && pass_state::with::<FillCounts, _>(ctx, |counts| counts.0.contains_key(&body))
        })
}

/// Records the live `Proposal::Min` extent of leaf `id` along `axis` for `main_fill` under `fixed_extent`.
pub(crate) fn note_leaf_least(ctx: &egui::Context, id: Id, axis: Axis, least: f32) {
    let tag = if axis == Axis::X { "least_x" } else { "least_y" };
    pass_state::with::<FillCounts, _>(ctx, |counts| {
        counts.0.insert(sub(id, tag), (least, 0));
    });
}

/// Whether the children placed under `env` run in the first sweep of a measuring run of a body that shares its main
/// axis: a child that fills along `axis` is only counted there, and its contents run in the second sweep, at its share.
pub(crate) fn counting_fills(ctx: &egui::Context, env: &Env, axis: Axis) -> bool {
    measure::active(ctx) && env.fill_body.is_some_and(|(_, along)| along == axis) && env.fill_share.is_none()
}

/// How the content of a unit of a short row gives way once every unit has given its blank room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GivesWay {
    /// Before the labels, and out of the row where it does not fit at its least: its content is made to be cut
    /// (`Component::cut_first`).
    Cut,
    /// Before the labels: a text that breaks onto more lines shows whole at its least.
    Wraps,
    /// After the others: narrowing it cuts a label.
    Last,
}

/// What a unit of a shrinking row reported in the first sweep: its id, the width it took there, the width it asks for
/// in no room, the least at which its content shows whole and the least it shrinks to, and how it gives way. A body unit reports what it took as all three; the row asks it for its
/// least (`Shrink::Least`) only when the row is short. A levelled unit (`levelled_unit`) reports its width at each of
/// its levels, widest first, in `levels`; a continuous unit leaves it empty.
#[derive(Clone)]
struct Reported {
    leaf: Id,
    took: f32,
    widths: ShrinkUnit,
    whole: f32,
    body: bool,
    gives: GivesWay,
    /// The rank by which the unit leaves whole before the cut-first drops; `None` never leaves by rank.
    rank: Option<u8>,
    /// Whether this unit can narrow or drop via `shrink_cap` (`false` for fill bodies that only report a floor for others).
    shrinks: bool,
    levels: Vec<f32>,
    /// How far past the end of the row's view the unit starts, when it was skipped there (`report_past_view`).
    past_view: Option<f32>,
    /// The units of the shrinking rows directly inside this unit (a ranked group's row), when one of them, at any
    /// depth, carries a rank: the row around this unit orders them by rank with its own (`rank_drops`).
    nested: Vec<NestedUnit>,
}

/// A unit of a shrinking row that is itself a unit of an outer shrinking row, as the outer row's rank step sees it.
#[derive(Clone)]
struct NestedUnit {
    /// The nested row the unit belongs to: its records are kept under that row's id (`shrink_key`).
    row: Id,
    /// The gap between that row's units: what the unit's leaving frees beside its own width.
    gap: f32,
    unit: Reported,
}

/// The units each nested shrinking row reported in its counting sweep, by the outer row it is a direct unit of
/// (`Shrink::Count(outer)` in the nested row's own env), waiting for the outer row's next unit report: the report of
/// the unit around the nested row, which a body makes right after its content ran (`report_shrink`). Taken as read and
/// empty at the start of every pass.
#[derive(Default)]
struct NestedUnits(IdMap<Vec<NestedUnit>>);

impl Stored for NestedUnits {}

/// The nested units an outer row's rank step dropped in this pass, by their record key (`shrink_key(row, leaf)`): the
/// nested row's own shrink step, in the outer row's later sweeps of the same measuring run, keeps them dropped instead
/// of writing its own widths over the outer row's drop, and so does every later run of the nested row's body in the
/// pass (a body measures again in the real run). Each entry names the row whose step dropped the unit: that row takes
/// its own entries out before it counts its units anew, in what may be another room, and its latest rank step rewrites
/// those of its nested units. Empty at the start of every pass.
#[derive(Default)]
struct RankDropped(IdMap<Id>);

impl Stored for RankDropped {}

fn with_nested<R>(ctx: &egui::Context, f: impl FnOnce(&mut NestedUnits) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Stamped<NestedUnits>>::with_pass(ctx, viewport, pass::pass_nr(ctx, viewport), |nested, _| nested.0.clear(), f)
}

fn with_rank_dropped<R>(ctx: &egui::Context, f: impl FnOnce(&mut RankDropped) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Stamped<RankDropped>>::with_pass(ctx, viewport, pass::pass_nr(ctx, viewport), |dropped, _| dropped.0.clear(), f)
}

/// Whether `unit` or a unit nested in it, at any depth, carries a rank.
fn ranked_within(unit: &Reported) -> bool {
    unit.rank.is_some() || unit.nested.iter().any(|nested| ranked_within(&nested.unit))
}

/// The unit `leaf` of the row `row` as that row's step left it: without the units nested in it that left, at any depth,
/// and narrower by their widths and gaps; `None` when the unit itself left.
fn kept_unit(ctx: &egui::Context, row: Id, leaf: &Reported) -> Option<Reported> {
    if shrink_cap(ctx, row, leaf.leaf).is_some_and(|cap| cap.dropped) {
        return None;
    }
    let mut unit = leaf.clone();
    let mut freed = (0.0, 0.0);
    unit.nested = Vec::with_capacity(leaf.nested.len());
    for nested in &leaf.nested {
        let widths = nested.unit.widths;
        match kept_unit(ctx, nested.row, &nested.unit) {
            Some(kept) => {
                freed.0 += widths.ideal - kept.widths.ideal;
                freed.1 += widths.least - kept.widths.least;
                unit.nested.push(NestedUnit { row: nested.row, gap: nested.gap, unit: kept });
            }
            None => {
                freed.0 += widths.ideal + nested.gap;
                freed.1 += widths.least + nested.gap;
            }
        }
    }
    let ideal = (leaf.widths.ideal - freed.0).max(0.0);
    let least = (leaf.widths.least - freed.1).clamp(0.0, ideal);
    unit.widths = ShrinkUnit { ideal, least };
    unit.whole = (leaf.whole - freed.0).clamp(least, ideal);
    Some(unit)
}

/// Adds the record keys (`shrink_key` of their rows) of the units `nested` in a unit, at any depth.
fn nested_keys(nested: &[NestedUnit], keys: &mut Vec<Id>) {
    for unit in nested {
        keys.push(shrink_key(unit.row, unit.unit.leaf));
        nested_keys(&unit.unit.nested, keys);
    }
}

/// The widths of a unit of a row that shrinks to fit: the width it asks for and the least it narrows to.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ShrinkUnit {
    /// The width the unit takes where the row has room.
    pub ideal: f32,
    /// The least width the unit narrows to.
    pub least: f32,
}

impl ShrinkUnit {
    /// A unit that asks for `ideal` and narrows to `least`.
    pub const fn new(ideal: f32, least: f32) -> Self {
        ShrinkUnit { ideal, least }
    }
}

/// The units each `Row` body counting this pass reported, in order, by body id.
#[derive(Default)]
pub(crate) struct ShrinkReports(IdMap<Vec<Reported>>);

/// The least widths the body units of each `Row` body asking for them this pass reported, by row id.
#[derive(Default)]
pub(crate) struct LeastReports(IdMap<IdMap<f32>>);

/// How much the leaves that fill each `Row` body under a label need at their least beyond what they took in its first
/// sweep (less where they took more), by row id: the row adds it to its units' least widths as the least its label
/// leaves it.
#[derive(Default)]
pub(crate) struct FillLeasts(IdMap<f32>);

/// How far the units of each `Row` body asked for one this pass reach past the row's room at their ideal widths, by
/// row id: `None` for a row whose units fit.
#[derive(Default)]
pub(crate) struct RowShortfalls(IdMap<Option<f32>>);

/// Asks the `Row` body `row` for its shortfall in this pass's measuring run (`take_shortfall`).
pub(crate) fn ask_shortfall(ctx: &egui::Context, row: Id) {
    pass_state::with::<RowShortfalls, _>(ctx, |asked| asked.0.insert(row, None));
}

/// How far the units of the `Row` body `row` reached past its room at their ideal widths in the measuring run since
/// `ask_shortfall`: `None` when they fit or the row did not run.
pub(crate) fn take_shortfall(ctx: &egui::Context, row: Id) -> Option<f32> {
    pass_state::with::<RowShortfalls, _>(ctx, |asked| asked.0.remove(&row).flatten())
}

/// Records `leaf` in `ShrinkReports` for `row`, with `shrinks` indicating whether the unit itself can narrow or drop.
fn push_shrink(
    ctx: &egui::Context,
    row: Id,
    leaf: Id,
    took: f32,
    ideal: f32,
    whole_least: Option<(f32, f32)>,
    (gives, rank, shrinks): (GivesWay, Option<u8>, bool),
) {
    let (whole, least) = whole_least.map_or((ideal, ideal), |(whole, least)| (whole.min(ideal), least.min(ideal)));
    let widths = ShrinkUnit { ideal, least: least.min(whole) };
    let nested = with_nested(ctx, |nested| nested.0.remove(&row)).unwrap_or_default();
    let leaf = Reported { leaf, took, widths, whole, body: whole_least.is_none(), gives, rank, shrinks, levels: Vec::new(), past_view: None, nested };
    pass_state::with::<ShrinkReports, _>(ctx, |reports| reports.0.entry(row).or_default().push(leaf));
}

/// Reports the widths of the unit `leaf` of the row `row` that counts them: a leaf's whole and least widths, or `None`
/// for a body, and how it leaves a row too narrow for it: how its content gives way, and its rank.
///
/// The report takes the units a nested row inside the unit handed to `row` (`NestedUnits`): a body reports right after
/// its content ran, so the nested rows that handed units to `row` since its last report are this unit's.
pub(crate) fn report_shrink(
    ctx: &egui::Context,
    row: Id,
    leaf: Id,
    took: f32,
    ideal: f32,
    whole_least: Option<(f32, f32)>,
    (gives, rank): (GivesWay, Option<u8>),
) {
    push_shrink(ctx, row, leaf, took, ideal, whole_least, (gives, rank, true));
}

/// Reports that the unit `row` counted last was skipped out of view, `past` beyond the view's end: it took the extent
/// it is remembered by, and is not known to narrow. A unit before the view is none: narrowing only moves units back.
pub(crate) fn report_past_view(ctx: &egui::Context, row: Id, past: f32) {
    pass_state::with::<ShrinkReports, _>(ctx, |reports| {
        if let Some(leaf) = reports.0.get_mut(&row).and_then(|leaves| leaves.last_mut()) {
            leaf.past_view = Some(past).filter(|past| *past >= 0.0);
        }
    });
}

/// How far past its view the row `row` has to count for its shrink step to hold every unit in view: what the units
/// before the last skipped unit it brings into view gave up, at the widths the step gave `leaves`; 0 when it brings
/// none into view.
fn reach_of(ctx: &egui::Context, row: Id, leaves: &[Reported]) -> f32 {
    let (mut given, mut reach) = (0.0_f32, 0.0_f32);
    for leaf in leaves {
        if leaf.past_view.is_some_and(|past| past < given) {
            reach = given;
        }
        let width = layout_memory::shrink(ctx, shrink_key(row, leaf.leaf)).map_or(leaf.took, |(found, _)| found.took.x);
        given += leaf.took - width;
    }
    reach
}

/// Reports the floor width a fill body or fill view needs in `row` so other shrinkable units leave room for it; the
/// fill unit itself ignores `shrink_cap` and does not make the row shrink-dependent on its own.
pub(crate) fn report_shrink_floor(ctx: &egui::Context, row: Id, leaf: Id, took: f32, content: f32, rank: Option<u8>) {
    push_shrink(ctx, row, leaf, took, content, Some((content, content)), (GivesWay::Last, rank, false));
}

/// Reports the widths of the levelled unit `unit` of the row `row` that counts them, one per level, widest first. The
/// unit took the first (widest) in the counting sweep.
fn report_levels(ctx: &egui::Context, row: Id, unit: Id, levels: Vec<f32>) {
    let ideal = levels.first().copied().unwrap_or_default();
    let least = levels.last().copied().unwrap_or_default().min(ideal);
    // A levelled unit has no rank and keeps its content whole at each level: what a row inside it handed on is this
    // unit's, and goes with this report so no later unit takes it.
    drop(with_nested(ctx, |nested| nested.0.remove(&row)));
    let leaf = Reported {
        leaf: unit,
        took: ideal,
        widths: ShrinkUnit { ideal, least },
        whole: ideal,
        body: false,
        gives: GivesWay::Last,
        rank: None,
        shrinks: true,
        levels,
        past_view: None,
        nested: Vec::new(),
    };
    pass_state::with::<ShrinkReports, _>(ctx, |reports| reports.0.entry(row).or_default().push(leaf));
}

/// The level of each unit of a row whose units show in discrete levels, for `room`. `units` holds each unit's width
/// at each of its levels, widest (level 0) first. The units give way from the end: first each steps down to its level
/// 1, then each to its level 2, and so on, stopping as soon as the row fits. Then, from the start, each unit takes back
/// a level while the row still fits: stepping a wide unit down can free room an earlier unit no longer needed to give
/// up. A unit with fewer levels stays at its last. A width that is not a number never fits, so it gives nothing back.
///
/// Worked through for units `[300, 250, 60]`, `[500, 500, 60]`, `[60]`, `[60]` in 800: the total 920 does not fit;
/// stepping to level 1 from the end leaves 870, still too wide; stepping to level 2 from the end reaches the second
/// unit (60), and the row fits at 430. Giving back from the start: the first unit takes level 0 (480); the second
/// cannot (920 > 800). The levels are `[0, 2, 0, 0]`.
pub fn plan_levels(units: &[Vec<f32>], room: f32) -> Vec<usize> {
    let width = |unit: &[f32], level: usize| unit.get(level).or(unit.last()).copied().unwrap_or_default();
    let deepest = units.iter().map(|unit| unit.len().saturating_sub(1)).max().unwrap_or_default();
    let mut levels = vec![0; units.len()];
    let mut total: f32 = units.iter().map(|unit| width(unit, 0)).sum();
    for target in 1..=deepest {
        for (unit, level) in units.iter().zip(levels.iter_mut()).rev() {
            if total <= room {
                break;
            }
            if target < unit.len() {
                total += width(unit, target) - width(unit, *level);
                *level = target;
            }
        }
    }
    for (unit, level) in units.iter().zip(levels.iter_mut()) {
        while *level > 0 {
            let next = total + width(unit, *level - 1) - width(unit, *level);
            if !next.is_finite() || next > room {
                break;
            }
            total = next;
            *level -= 1;
        }
    }
    levels
}

/// Shows `show`, one unit of the unwrapped `Row` body around it that fits in discrete levels (a ribbon group: full,
/// compact, collapsed), at the level the row's shrink step gave it. `levels` is how many levels the unit has; `show`
/// shows it at a level from 0 (the widest) to `levels - 1`, and must be free of side effects in a measuring run, as
/// every row body is: the row's counting sweep runs it once per level to measure each, in an invisible sizing pass.
/// `key` names the unit within its row and stays the same in every pass.
///
/// The row gives its levelled units their levels before its continuous units narrow (`plan_levels`, in the room the
/// continuous units leave at their least), and the continuous units narrow by their own rule in what is left. The level
/// is kept with the row's measuring run, so a pass without one (nothing the row measures changed) shows each unit once,
/// at its kept level. Outside a shrinking row the unit shows at level 0.
///
/// The unit shows on the row's line: a child of it that fills its height takes the line's height, as a direct child of
/// the row does (`fill_size`). Its children are placed in the unit's own flow, not on slots of the line, and report no
/// line to the row: a unit of two controls stays one line high. At its level it runs in the width the shrink step gave
/// that level, a bounded room even in a row that scrolls, so its content lays out as in any room of that width: a
/// centred row in it centres across its column, not in the view the row scrolls in.
pub fn levelled_unit(ui: &mut Ui, key: Id, levels: usize, mut show: impl FnMut(&mut Ui, usize)) {
    let ctx = ui.ctx().clone();
    let env = Env::of(ui);
    let shrink = env.shrink;
    let rtl = env.direction.is_rtl();
    // The unit's content is no unit of the row: it runs in a room of its own, on the row's line only to fill it. Its
    // children take no slots on the line and report nothing to the row: the unit's block is what stands in the row.
    let line = env.row_line.map(|line| RowLine { places: false, ..line });
    let own_room = env.derive_local(|scoped| {
        scoped.start_room();
        scoped.row_line = line;
    });
    match shrink {
        Some(Shrink::Count(row)) => {
            let mut widths = Vec::with_capacity(levels);
            let mut widest = Vec2::ZERO;
            // Each level measures at what it takes in no room: unbounded along x, in a region as wide as the row's,
            // and off the row's line, which a probe is not placed on. An infinite egui region would put
            // right-to-left content's start edge at infinity.
            let no_room = own_room.derive_local(|scoped| {
                scoped.unbounded.0 = true;
                scoped.row_line = None;
            });
            let width = ui.max_rect().width();
            for level in 0..levels.max(1) {
                // Every level shows the same bodies under the same ids: each measures as a probe, so no level reuses a
                // record another level left, and none serves the sweep at the levels given, which records its own.
                let (_, took) = layout_memory::probing(&ctx, || {
                    crate::runtime::egui::sizing::run_sized(ui, width, child::column_layout(rtl), |ui| {
                        Env::run_in(ui, no_room.clone(), |ui| show(ui, level))
                    })
                });
                if level == 0 {
                    widest = took;
                }
                widths.push(took.x);
            }
            // The counting sweep places the unit at its widest; the row sweeps again at the levels it gives.
            alloc::space(ui, widest);
            report_levels(&ctx, row, key, widths);
        }
        // The probe for the leasts of body units asks nothing of a levelled unit: its least is its last level.
        Some(Shrink::Least(_)) => {}
        Some(Shrink::Apply(row)) => {
            let (level, width) = level_of(&ctx, row, key);
            let level = level.min(levels.saturating_sub(1));
            match width {
                Some(width) => {
                    let bounded = own_room.derive_local(|scoped| scoped.unbounded.0 = false);
                    // Half a pixel past the width the level measured at, as a bounded re-run of a measured body is given:
                    // content that took exactly that width lays out the same here, never wrapping on a rounding.
                    let width = width + measure_tolerance(crate::runtime::egui::scale::pixels_per_point(&ctx));
                    let rect = Flow::new(ui.available_rect_before_wrap(), rtl).span(0.0, width);
                    child::block(ui, Some(rect), child::column_layout(rtl), |ui| {
                        let installed = Env::install_for(ui, bounded);
                        show(ui, level);
                        Env::restore(&ctx, installed);
                    });
                }
                None => {
                    if !measure::active(&ctx) {
                        pass_state::with::<RowLines, _>(&ctx, |rows| {
                            if let Some(took) = rows.0.get_mut(&row) {
                                took.shrinks = true;
                            }
                        });
                    }
                    let installed = Env::install_for(ui, own_room);
                    show(ui, level);
                    Env::restore(&ctx, installed);
                }
            }
        }
        Some(Shrink::Fit) | None => {
            let installed = Env::install_for(ui, own_room);
            show(ui, 0);
            Env::restore(&ctx, installed);
        }
    }
}

/// Whether `show`'s content fits the width of the room `ui` offers when it takes the width it asks for in no room: a
/// line of groups that keeps them side by side while they fit, and arranges them another way when they do not. `key`
/// names the line and stays the same in every pass.
///
/// The answer is found in the measuring run of the body around the line, where `show` runs once as a probe, unbounded
/// along x, and is kept with that run: a pass without one (nothing the body measures changed) reads the kept answer
/// and runs nothing. A line no measuring run has met yet fits. `show` must be free of side effects in a measuring run,
/// as every body is.
pub fn fits_one_line(ui: &mut Ui, key: Id, mut show: impl FnMut(&mut Ui)) -> bool {
    fits_line(ui, sub(key, "one_line"), false, &mut show)
}

/// Whether `show`'s content fits the width of the room `ui` offers with every control that can narrow at its least
/// width: a `Row` that narrows its controls to stay on one line, and wraps where they do not fit even at their least.
/// `key` names the line and stays the same in every pass.
///
/// The answer is found and kept as [`fits_one_line`]'s is, and `show` must be free of side effects in the same way. A
/// line that does not fit beside its label tells the label its least width, so the label goes above it before the line
/// wraps. Where a row asks for the least width of what holds the line, the line does not fit: it wraps, and is as
/// narrow as its widest control.
pub fn fits_one_line_narrowed(ui: &mut Ui, key: Id, mut show: impl FnMut(&mut Ui)) -> bool {
    fits_line(ui, sub(key, "one_line_narrowed"), true, &mut show)
}

/// `fits_one_line` under the record key `key`, with every leaf at its least width when `least` is set.
fn fits_line(ui: &mut Ui, key: Id, least: bool, show: &mut dyn FnMut(&mut Ui)) -> bool {
    let ctx = ui.ctx().clone();
    if !measure::active(&ctx) {
        return layout_memory::measured(&ctx, key).is_none_or(|found| found.took.x > 0.0);
    }
    let room = ui.available_width();
    let env = Env::of(ui);
    if least && env.least {
        return false;
    }
    let rtl = env.direction.is_rtl();
    let no_room = env.derive_local(|scoped| {
        scoped.start_room();
        scoped.unbounded.0 = true;
        scoped.least |= least;
        scoped.row_line = None;
    });
    let width = ui.max_rect().width();
    let (_, took) = layout_memory::probing(&ctx, || {
        crate::runtime::egui::sizing::run_sized(ui, width, child::column_layout(rtl), |ui| Env::run_in(ui, no_room.clone(), |ui| show(ui)))
    });
    let fits = !room.is_finite() || took.x <= room + ONE_LINE_SLACK;
    // The unwrapped row shown for a line that fits reports its own least to the label (`measure_shrinking`).
    if least
        && !fits
        && let Some(container) = scope::label_awaiting_min(&ctx)
    {
        scope::record_row_min(&ctx, container, took.x);
    }
    found(&ctx, true, key, Vec2::new(room, 0.0), Vec2::new(if fits { 1.0 } else { 0.0 }, 0.0));
    fits
}

/// The level the shrink step of the row `row` gave its levelled unit `unit`, with the unit's width at that level: 0 and
/// no width without a record. The record keeps the level as the measure's height, which a row's shrink record has no
/// other use for.
fn level_of(ctx: &egui::Context, row: Id, unit: Id) -> (usize, Option<f32>) {
    // A level is a small whole number written as `level as f32`: the cast back is exact.
    layout_memory::shrink(ctx, shrink_key(row, unit))
        .map_or((0, None), |(found, _)| (found.took.y.max(0.0) as usize, Some(found.took.x).filter(|width| width.is_finite() && *width > 0.0)))
}

/// Reports the least width `least` of the leaf `leaf` that fills the row `row`, which took `took` in the row's first
/// sweep, to a row that sums its controls' least widths for its label (`FillLeasts`).
pub(crate) fn report_fill_least(ctx: &egui::Context, row: Id, took: f32, least: f32) {
    pass_state::with::<FillLeasts, _>(ctx, |reports| {
        if let Some(sum) = reports.0.get_mut(&row) {
            *sum += least - took;
        }
    });
}

/// Reports the least width of the body unit `body` of the row `row` that asks for it.
pub(crate) fn report_least(ctx: &egui::Context, row: Id, body: Id, least: f32) {
    pass_state::with::<LeastReports, _>(ctx, |reports| {
        if let Some(leasts) = reports.0.get_mut(&row) {
            leasts.insert(body, least);
        }
    });
}

/// What the shrink step of a row gave one of its units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShrinkCap {
    /// The width the unit shows at most.
    pub width: f32,
    /// The unit dropped out of the row (`shrink_or_drop`): it shows nothing and takes no place.
    pub dropped: bool,
    /// The row gave the unit less than it asks for in no room, or dropped it: what the unit shows depends on the row's
    /// room. A unit the row did not narrow shows as in no room.
    pub narrowed: bool,
}

/// What the shrink step of the row `row` gave its unit `leaf` in this pass's measuring run.
pub(crate) fn shrink_cap(ctx: &egui::Context, row: Id, leaf: Id) -> Option<ShrinkCap> {
    if !measure::active(ctx) {
        pass_state::with::<RowLines, _>(ctx, |rows| {
            if let Some(took) = rows.0.get_mut(&row) {
                took.shrinks = true;
            }
        });
    }
    layout_memory::shrink(ctx, shrink_key(row, leaf)).map(|(found, given)| ShrinkCap {
        width: found.took.x,
        dropped: given.dropped,
        narrowed: given.narrowed,
    })
}

fn shrink_key(row: Id, leaf: Id) -> Id {
    sub(row, ("shrink", leaf))
}

/// Which units of a row too long for its room give way first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShrinkOrder {
    /// Every unit gives the same share of what it can give, so all reach their least together.
    #[default]
    Even,
    /// The last unit in reading order goes to its least before the one before it gives anything: a bar gives way from
    /// its end, where the members that matter least sit.
    FromEnd,
}

/// The widths of the units of a row whose units, with `fixed` (its other children and gaps), ask for more than `room`:
/// the shortfall comes off the units in `order`, never past the least each reports (its ideal less what it can give).
/// A row that fits gives each unit its ideal, and so does a row that does not fit even with every unit at its least:
/// it overflows (or its body scrolls) at its natural widths, instead of cutting its units to their least and
/// overflowing all the same.
pub fn shrink_widths(units: &[ShrinkUnit], fixed: f32, room: f32, order: ShrinkOrder) -> Vec<f32> {
    let short = fixed + units.iter().map(|unit| unit.ideal).sum::<f32>() - room;
    let slack: f32 = units.iter().map(|unit| unit.ideal - unit.least).sum();
    // Half a point: less than a pixel shows at any scale the box runs.
    let fits_at_least = short - slack < 0.5;
    if short <= 0.0 || slack <= 0.0 || !fits_at_least {
        return units.iter().map(|unit| unit.ideal).collect();
    }
    match order {
        ShrinkOrder::Even => {
            let share = (short / slack).min(1.0);
            units.iter().map(|unit| unit.ideal - (unit.ideal - unit.least) * share).collect()
        }
        ShrinkOrder::FromEnd => {
            let mut left = short;
            let mut widths: Vec<f32> = units
                .iter()
                .rev()
                .map(|unit| {
                    let given = (unit.ideal - unit.least).min(left);
                    left -= given;
                    unit.ideal - given
                })
                .collect();
            widths.reverse();
            widths
        }
    }
}

/// The widths of the units of a row too long for its room, in turns. First every unit gives the room it holds beyond
/// its content, down to its `whole` width, in `order`: a field gives its blank length before a readout beside it
/// wraps. Only when that does not cover the shortfall does content give way, from the whole widths: the units whose
/// content is made to be cut or breaks onto more lines (`first`) give what they can, and the others only the rest. A
/// row that does not fit even with every unit at its least keeps the natural widths, as `shrink_widths` does.
fn shrink_in_turns(units: &[ShrinkUnit], whole: &[f32], first: &[bool], fixed: f32, room: f32, order: ShrinkOrder) -> Vec<f32> {
    let at_whole: Vec<ShrinkUnit> =
        units.iter().zip(whole).map(|(unit, whole)| ShrinkUnit { ideal: unit.ideal, least: whole.max(unit.least).min(unit.ideal) }).collect();
    let slack = |units: &[ShrinkUnit]| units.iter().map(|unit| unit.ideal - unit.least).sum::<f32>();
    let short = fixed + units.iter().map(|unit| unit.ideal).sum::<f32>() - room;
    // Half a point: less than a pixel shows at any scale the box runs.
    if short - slack(&at_whole) < 0.5 {
        return shrink_widths(&at_whole, fixed, room, order);
    }
    let cut: Vec<ShrinkUnit> = at_whole.iter().zip(units).map(|(whole, unit)| ShrinkUnit { ideal: whole.least, least: unit.least }).collect();
    if short - slack(&at_whole) - slack(&cut) >= 0.5 {
        return units.iter().map(|unit| unit.ideal).collect();
    }
    shrink_widths_in_turn(&cut, first, fixed, room, order)
}

/// What `shrink_or_drop` reads of each unit: how its content gives way, its rank, the units of the rows nested in it,
/// and whether an outer row dropped it.
type UnitMarks<'a> = (&'a [GivesWay], &'a [Option<u8>], &'a [&'a [NestedUnit]], &'a [bool]);

/// A row's sweep: runs the body through one shrink step and returns what the body returned.
type ShrinkSweep<'a, R> = dyn FnMut(&mut Ui, Shrink, &mut dyn FnMut(&mut Ui) -> R) -> R + 'a;

/// The widths of the units of a row too long for its room, as `shrink_in_turns` gives them, in a row that `drops`
/// (one whose body does not scroll): when the units do not fit even at their least, the units whose content is made
/// to be cut (`GivesWay::Cut` in `gives`) drop out from the end, each with one `gap`, until the rest fits at their least. A unit that
/// drops gets no width and takes no place, so nothing overflows into a neighbour; controls never drop. A row that
/// scrolls keeps every unit and scrolls instead.
///
/// Before those drops, the units that carry a rank (`ranks`, and the ranks of the units of the rows nested in a unit,
/// `nested`) leave whole, scrolling row or not, until the kept units fit at their ideal widths in `rank_room` (at most
/// `room`), as `rank_drops` orders them. The units `gone` (an outer row dropped them by rank) leave first. Returns the
/// caps of the units with the record keys of the nested units that left.
fn shrink_or_drop(
    asked: &[ShrinkUnit],
    whole: &[f32],
    (gives, ranks, nested, gone): UnitMarks<'_>,
    (fixed, gap): (f32, f32),
    (room, rank_room): (f32, f32),
    order: ShrinkOrder,
    drops: bool,
) -> (Vec<ShrinkCap>, Vec<Id>) {
    let Ranked { mut kept, units, whole, mut fixed, nested_dropped } =
        rank_drops(asked, whole, (ranks, nested, gone), (fixed, gap), rank_room.min(room));
    // Half a point: less than a pixel shows at any scale the box runs.
    let fits =
        |kept: &[bool], fixed: f32| fixed + units.iter().zip(kept).filter(|(_, kept)| **kept).map(|(unit, _)| unit.least).sum::<f32>() - room < 0.5;
    while drops && !fits(&kept, fixed) {
        let Some(at) = (0..units.len()).rev().find(|at| kept[*at] && gives[*at] == GivesWay::Cut) else { break };
        kept[at] = false;
        fixed -= gap;
    }
    let pick = |all: &[f32]| -> Vec<f32> { all.iter().zip(&kept).filter(|(_, kept)| **kept).map(|(value, _)| *value).collect() };
    let shown: Vec<ShrinkUnit> = units.iter().zip(&kept).filter(|(_, kept)| **kept).map(|(unit, _)| *unit).collect();
    let shown_first: Vec<bool> = gives.iter().zip(&kept).filter(|(_, kept)| **kept).map(|(gives, _)| *gives != GivesWay::Last).collect();
    // Bars retain their natural widths when even their leasts overflow; other scrolling rows keep narrowing.
    let room = if !drops && matches!(order, ShrinkOrder::Even) { room.max(fixed + shown.iter().map(|unit| unit.least).sum::<f32>()) } else { room };
    let mut widths = shrink_in_turns(&shown, &pick(&whole), &shown_first, fixed, room, order).into_iter();
    // A unit narrowed when it shows less than it asks for in no room: a group whose nested units left did.
    let caps = kept
        .iter()
        .zip(asked)
        .map(|(kept, unit)| match kept {
            true => {
                let width = widths.next().unwrap_or_default();
                ShrinkCap { width, dropped: false, narrowed: unit.ideal - width >= 0.5 }
            }
            false => ShrinkCap { width: 0.0, dropped: true, narrowed: true },
        })
        .collect();
    (caps, nested_dropped)
}

/// What the rank step left of a row's units: which stay, their widths once the nested units that left are taken out
/// of the groups they were in, the row's other width less the gaps of the units that left, and the record keys of the
/// nested units that left.
struct Ranked {
    kept: Vec<bool>,
    units: Vec<ShrinkUnit>,
    whole: Vec<f32>,
    fixed: f32,
    nested_dropped: Vec<Id>,
}

/// One unit the rank step may drop, in a list that holds each unit of the row followed by the units nested in it,
/// depth first, so a unit's place in the list is its place in the row for the tie order, after its group.
struct RankNode {
    /// The unit this one is nested in, earlier in the list; `None` for a unit of the row.
    parent: Option<usize>,
    rank: Option<u8>,
    ideal: f32,
    least: f32,
    /// The gap beside the unit in its own row, which its leaving frees too.
    gap: f32,
    /// The record key of a nested unit (`shrink_key` of its row); `None` for a unit of the row.
    key: Option<Id>,
}

/// Adds the units `nested` in the unit at `parent`, each followed by the units nested in it.
fn push_nested(nodes: &mut Vec<RankNode>, parent: usize, nested: &[NestedUnit]) {
    for unit in nested {
        let at = nodes.len();
        let widths = unit.unit.widths;
        let key = Some(shrink_key(unit.row, unit.unit.leaf));
        nodes.push(RankNode { parent: Some(parent), rank: unit.unit.rank, ideal: widths.ideal, least: widths.least, gap: unit.gap, key });
        push_nested(nodes, at, &unit.unit.nested);
    }
}

/// The rank step of a row: its units and the units of the rows nested in them leave whole, by rank, until the kept
/// units of the row fit at their ideal widths in `room`. The lowest rank leaves first, across nesting levels; of one
/// rank, the last in the row leaves first, a nested unit standing at its group's place, after the group. A unit that
/// leaves takes the units nested in it, and a nested unit's leaving narrows each group around it by its width and its
/// gap. A unit with no rank never leaves by rank, though it leaves with its group. The units `gone` leave before any.
///
/// Worked through for units A (rank 2), G (rank 3) holding n1 (rank 1) and n2 (no rank), and B (no rank), with the
/// row too long until all three ranked units are gone: the list is A, G, n1, n2, B; n1 leaves first and G narrows by it,
/// then A, then G with n2. B stays. With no nested ranks the list is the row's units alone, and the step drops the
/// lowest rank, the last of it first, as a row of flat units always did.
fn rank_drops(
    units: &[ShrinkUnit],
    whole: &[f32],
    (ranks, nested, gone): (&[Option<u8>], &[&[NestedUnit]], &[bool]),
    (fixed, gap): (f32, f32),
    room: f32,
) -> Ranked {
    let mut nodes: Vec<RankNode> = Vec::new();
    let mut tops = Vec::with_capacity(units.len());
    for (at, unit) in units.iter().enumerate() {
        let here = nodes.len();
        tops.push(here);
        nodes.push(RankNode { parent: None, rank: ranks.get(at).copied().flatten(), ideal: unit.ideal, least: unit.least, gap, key: None });
        push_nested(&mut nodes, here, nested.get(at).copied().unwrap_or_default());
    }
    let mut dropped = vec![false; nodes.len()];
    let mut fixed = fixed;
    for (at, top) in tops.iter().enumerate() {
        if gone.get(at).copied().unwrap_or(false) {
            dropped[*top] = true;
            fixed -= gap;
        }
    }
    // What the nested units that left took out of each unit: of its ideal width and of its least; `lost` marks the
    // units that lost one, so the others keep their widths exactly.
    let mut freed = vec![(0.0_f32, 0.0_f32); nodes.len()];
    let mut lost = vec![false; nodes.len()];
    // A unit is gone once it or a unit it is nested in left; a parent comes before its nested units in the list.
    let gone_of = |dropped: &[bool]| {
        let mut gone = vec![false; nodes.len()];
        for at in 0..nodes.len() {
            let inherited = nodes[at].parent.is_some_and(|parent| gone[parent]);
            gone[at] = dropped[at] || inherited;
        }
        gone
    };
    loop {
        let gone = gone_of(&dropped);
        let width = fixed + tops.iter().filter(|top| !gone[**top]).map(|top| nodes[*top].ideal - freed[*top].0).sum::<f32>();
        // Half a point: less than a pixel shows at any scale the box runs.
        if width - room < 0.5 {
            break;
        }
        let Some(rank) = (0..nodes.len()).filter(|at| !gone[*at]).filter_map(|at| nodes[at].rank).min() else { break };
        let Some(at) = (0..nodes.len()).rev().find(|at| !gone[*at] && nodes[*at].rank == Some(rank)) else { break };
        dropped[at] = true;
        let node = &nodes[at];
        if node.parent.is_none() {
            fixed -= gap;
            continue;
        }
        let free = (node.ideal - freed[at].0 + node.gap, node.least - freed[at].1 + node.gap);
        let mut up = node.parent;
        while let Some(parent) = up {
            freed[parent].0 += free.0;
            freed[parent].1 += free.1;
            lost[parent] = true;
            up = nodes[parent].parent;
        }
    }
    let gone = gone_of(&dropped);
    let kept = tops.iter().map(|top| !gone[*top]).collect();
    let mut narrowed_units = Vec::with_capacity(units.len());
    let mut narrowed_whole = Vec::with_capacity(units.len());
    for ((unit, whole), top) in units.iter().zip(whole).zip(&tops) {
        let (ideal_freed, least_freed) = freed[*top];
        if !lost[*top] {
            narrowed_units.push(*unit);
            narrowed_whole.push(*whole);
            continue;
        }
        let ideal = (unit.ideal - ideal_freed).max(0.0);
        let least = (unit.least - least_freed).max(0.0).min(ideal);
        narrowed_units.push(ShrinkUnit { ideal, least });
        narrowed_whole.push((whole - ideal_freed).max(least).min(ideal));
    }
    let nested_dropped = nodes.iter().zip(&gone).filter(|(_, gone)| **gone).filter_map(|(node, _)| node.key).collect();
    Ranked { kept, units: narrowed_units, whole: narrowed_whole, fixed, nested_dropped }
}

/// `shrink_widths` in two turns: the units whose content gives way without losing a label (`first`) give what they can
/// of the shortfall, and the others give only the rest. A non-scrolling row that does not fit even with every unit at its
/// least keeps the natural widths, as `shrink_widths` does.
fn shrink_widths_in_turn(units: &[ShrinkUnit], first: &[bool], fixed: f32, room: f32, order: ShrinkOrder) -> Vec<f32> {
    let pick = |turn: bool| -> Vec<ShrinkUnit> { units.iter().zip(first).filter(|(_, first)| **first == turn).map(|(unit, _)| *unit).collect() };
    let (cut, rest) = (pick(true), pick(false));
    let slack = |units: &[ShrinkUnit]| units.iter().map(|unit| unit.ideal - unit.least).sum::<f32>();
    let short = fixed + units.iter().map(|unit| unit.ideal).sum::<f32>() - room;
    // Half a point: less than a pixel shows at any scale the box runs.
    if short <= 0.0 || slack(&cut) <= 0.0 || short - slack(&cut) - slack(&rest) >= 0.5 {
        return shrink_widths(units, fixed, room, order);
    }
    let ideal = |units: &[ShrinkUnit]| units.iter().map(|unit| unit.ideal).sum::<f32>();
    // The cut units take the shortfall against the others at their ideal, down to their least.
    let cut_widths =
        if short >= slack(&cut) { cut.iter().map(|unit| unit.least).collect() } else { shrink_widths(&cut, fixed + ideal(&rest), room, order) };
    let rest_widths = shrink_widths(&rest, fixed + cut_widths.iter().sum::<f32>(), room, order);
    let (mut cut_widths, mut rest_widths) = (cut_widths.into_iter(), rest_widths.into_iter());
    first.iter().map(|first| if *first { cut_widths.next() } else { rest_widths.next() }.unwrap_or_default()).collect()
}

/// Runs `body`, the children of the unwrapped `Row` body `id`, in `ui`, the block they are placed in, with the row's
/// shrink step: a row fits its room by narrowing its units, first by the room they hold beyond their content (a leaf's
/// measure past its whole width), then by their content, never past the least each reports, evenly or, in a bar, from
/// its end. A scrolling row narrows its units to their leasts before scrolling; a non-scrolling row that cannot fit
/// at its units' leasts first drops units made to be cut, from the end, then keeps natural widths (`shrink_or_drop`). A unit is a leaf that
/// can shrink (elidable text, fields, selects), whose least is its `Proposal::Min`, or a body that does not fill the
/// row (a captioned field, a nested row), whose least is what its content takes unbounded with every leaf at its least.
///
/// A measuring run sweeps the children once in a child that takes no room, each unit reporting its widths. When the
/// units ask for more than the room and a body is among them, it sweeps them again as a probe (`Shrink::Least`) for
/// the bodies' leasts. It records the width `shrink_in_turns` gives each unit for the rest of the pass, and when a unit
/// took another width there, or the row probed, it sweeps them again at those widths. The real run shows each unit at
/// most at its width. In a row that scrolls, the units past the view at their first widths are skipped (`Lazy`) and
/// counted at a fixed extent; where narrowing the others brings one into view, the row counts again that much further
/// (`reach_of`), so no unit shows at its ideal among narrowed ones. Every sweep runs in a child of `ui` with its
/// layout, so the children get the same ids in each, and the records a measuring run leaves are the ones the real
/// run's children read and check. `place` is the env installed for `ui`.
fn run_shrinking<R>(ui: &mut Ui, place: &Env, id: Id, mut body: impl FnMut(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let layout = *ui.layout();
    let mut env = place.clone();
    let inherited = (env.unbounded.0, env.least);
    let view = env.lazy;
    let reach = std::cell::Cell::new(0.0_f32);
    let mut sweep = |ui: &mut Ui, shrink: Shrink, body: &mut dyn FnMut(&mut Ui) -> R| {
        let scoped = env.local_mut();
        scoped.rank_short = None;
        scoped.shrink_unit_of = None;
        scoped.shrink = Some(shrink);
        let least = matches!(shrink, Shrink::Least(_));
        let counts = least || matches!(shrink, Shrink::Count(_));
        scoped.lazy = view.map(|view| crate::runtime::lazy::View { reach: if counts { view.reach.max(reach.get()) } else { view.reach }, ..view });
        scoped.unbounded.0 = inherited.0 || least;
        scoped.least = inherited.1 || least;
        let installed = Env::install_for(ui, env.clone());
        let inner = body(ui);
        Env::restore(&ctx, installed);
        inner
    };
    if !measure::active(&ctx) {
        return child::block(ui, None, layout, |ui| sweep(ui, Shrink::Apply(id), &mut body)).0;
    }
    measure_shrinking(ui, place, id, &reach, &mut sweep, &mut body)
}

/// `run_shrinking`'s measuring run: its counting sweep, the probe for the bodies' leasts and the sweep at the widths
/// given, each run through `sweep` with the shrink step it takes. `reach` is how far past the view its counting sweeps
/// run the units, which it widens where narrowing brings one in.
// The measuring run's locals, which opt-level 2 would merge into `run_shrinking`, on the stack of the real run's children.
#[inline(never)]
fn measure_shrinking<R>(
    ui: &mut Ui,
    place: &Env,
    id: Id,
    reach: &std::cell::Cell<f32>,
    sweep: &mut ShrinkSweep<'_, R>,
    body: &mut dyn FnMut(&mut Ui) -> R,
) -> R {
    let ctx = ui.ctx().clone();
    let layout = *ui.layout();
    // Only in a row that scrolls does narrowing bring skipped units into view.
    let scrolls = place.lazy.is_some();
    let rank_short = place.rank_short;
    // The outer row this row is a unit of, while that row counts its units: directly, or as the body of a container
    // that row counts (`Scoped::shrink_unit_of`).
    let nested_in = match place.shrink {
        Some(Shrink::Count(outer)) => Some(outer),
        _ => place.shrink_unit_of,
    };
    let room = shrink_room(ui, place);
    let order = if place.values.get::<InBar>().0 { ShrinkOrder::FromEnd } else { ShrinkOrder::Even };
    let (drops, gap) = (view_room(ui, place, Axis::X).is_none(), ui.spacing().item_spacing.x);
    let settle = |leaves: &[Reported], fixed: f32| settle_shrink(&ctx, id, (leaves, fixed), (room, gap), (rank_short, order, drops));
    // A row that is the first control under a label holds every control the label's placement must leave room for.
    let labelled = scope::label_awaiting_min(&ctx);
    let mut rounds = 0_usize;
    // The units of the first count, skipped ones included, and so the most rounds: each one counts at least one more
    // unit that count skipped. Taken once, for a body that adds units as it is counted would raise it every round, and
    // each round can also run the leasts' probe.
    let mut most_rounds = None;
    let (inner, rect, leaves, fixed, fills, again, no_room) = loop {
        let (inner, rect, mut leaves, fixed, fills, probe, again, no_room, counted) = crate::contract::keeping_ids(&ctx, || {
            let mut first = laid_out_child(ui, layout);
            pass_state::with::<ShrinkReports, _>(&ctx, |reports| reports.0.insert(id, Vec::new()));
            if labelled.is_some() {
                pass_state::with::<FillLeasts, _>(&ctx, |reports| reports.0.insert(id, 0.0));
            }
            // This row decides again which nested units leave: its drops of an earlier measuring run, in another room, end.
            with_rank_dropped(&ctx, |dropped| dropped.0.retain(|_, by| *by != id));
            let (inner, no_room) = counting_row(&ctx, id, || sweep(&mut first, Shrink::Count(id), &mut *body));
            let leaves = pass_state::with::<ShrinkReports, _>(&ctx, |reports| reports.0.remove(&id)).unwrap_or_default();
            let fills = pass_state::with::<FillLeasts, _>(&ctx, |reports| reports.0.remove(&id)).unwrap_or_default();
            let rect = first.min_rect();
            let fixed = rect.width() - leaves.iter().map(|leaf| leaf.took).sum::<f32>();
            let shortfall = fixed + leaves.iter().map(|leaf| leaf.widths.ideal).sum::<f32>() - room;
            let short = shortfall >= 0.5;
            if short {
                pass_state::with::<RowShortfalls, _>(&ctx, |asked| asked.0.get_mut(&id).map(|slot| *slot = Some(shortfall)));
            }
            // A row under a label asks its bodies for their least whatever its room: the label's placement needs it.
            let probe = (labelled.is_some() || (room.is_finite() && short)) && leaves.iter().any(|leaf| leaf.body);
            let again = !probe && settle(&leaves, fixed);
            // Without a probe the step is settled here, so whether the row counts again further is known: a sweep it
            // counts again only for that gives its ids back for the next round's. One the round cap stops at is kept.
            let counted = (!probe).then(|| if scrolls { reach_of(&ctx, id, &leaves) } else { 0.0 });
            let recounts = counted.is_some_and(|further| further > reach.get() && rounds < *most_rounds.get_or_insert(leaves.len()));
            ((inner, rect, leaves, fixed, fills, probe, again, no_room, counted), probe || again || no_room || recounts)
        });
        // An enclosing row's counting sweep also receives the report and will sweep its units at their assigned widths.
        // The outermost counting row repeats the sweep even at the ideal width so its columns can measure held children.
        let again = again || probe || no_room;
        if probe {
            #[cfg(feature = "testing")]
            measure::count_least(&ctx, id);
            pass_state::with::<LeastReports, _>(&ctx, |reports| reports.0.insert(id, IdMap::default()));
            crate::contract::keeping_ids(&ctx, || {
                layout_memory::probing(&ctx, || {
                    let mut least = laid_out_child(ui, layout);
                    sweep(&mut least, Shrink::Least(id), &mut *body);
                });
                ((), true)
            });
            let leasts = pass_state::with::<LeastReports, _>(&ctx, |reports| reports.0.remove(&id)).unwrap_or_default();
            for leaf in leaves.iter_mut().filter(|leaf| leaf.body) {
                if let Some(least) = leasts.get(&leaf.leaf) {
                    leaf.widths.least = least.min(leaf.widths.ideal);
                }
            }
            settle(&leaves, fixed);
        }
        let further = counted.unwrap_or_else(|| if scrolls { reach_of(&ctx, id, &leaves) } else { 0.0 });
        if further <= reach.get() {
            break (inner, rect, leaves, fixed, fills, again, no_room);
        }
        // The cap is for a row whose units report other widths, or whose body adds units, each round: it shows the last
        // round's widths, where an unbounded loop would hang the app.
        rounds += 1;
        let most = *most_rounds.get_or_insert(leaves.len());
        if rounds > most {
            debug_assert!(false, "the row {id:?} still counts further ({further} past its view) after {rounds} rounds of {most} units");
            break (inner, rect, leaves, fixed, fills, again, no_room);
        }
        reach.set(further);
    };
    // A row that is a direct unit of an outer shrinking row (the outer row's counting sweep runs it) hands its units on
    // to the outer row's rank step, with their leasts as its probe found them, when one of them carries a rank: the
    // outer row then drops them by rank among its own. A row with no ranked unit inside hands nothing, so the outer row
    // ranks as it would without it.
    // A row that runs more than once in the sweep (its container's measuring run, then its placing) hands its latest units.
    // In a room of its own (a bar sized from its content, `counts_in_no_room`) the row may have dropped a unit in the
    // step above: the width its container reports is without that unit, so it hands only the units it kept. The outer
    // step would take a dropped one's width out again and keep the group as a sliver.
    if let Some(outer) = nested_in
        && leaves.iter().any(ranked_within)
    {
        let handed: Vec<NestedUnit> =
            leaves.iter().filter_map(|leaf| kept_unit(&ctx, id, leaf)).map(|unit| NestedUnit { row: id, gap, unit }).collect();
        with_nested(&ctx, |nested| {
            let units = nested.0.entry(outer).or_default();
            units.retain(|unit| unit.row != id);
            units.extend(handed);
        });
    }
    if let Some(container) = labelled {
        scope::record_row_min(&ctx, container, fixed + fills + leaves.iter().map(|leaf| leaf.widths.least).sum::<f32>());
    }
    let shrinkable = leaves.iter().filter(|leaf| leaf.shrinks).count();
    if shrinkable > 0 {
        found(&ctx, true, sub(id, "row_shrink"), Vec2::ZERO, Vec2::new(shrinkable as f32, 0.0));
    }
    if no_room {
        // The counting sweep counted the row's children that fill; this sweep shows the same children again, so the
        // row's counts stand as that sweep left them.
        let counts = (
            pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.get(&id).copied()),
            pass_state::with::<ContentFills, _>(&ctx, |counts| counts.0.get(&id).copied()),
        );
        let inner = layout_memory::measuring_afresh(&ctx, || child::block(ui, None, layout, |ui| sweep(ui, Shrink::Apply(id), &mut *body)).0);
        if let Some(fills) = counts.0 {
            pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.insert(id, fills));
        }
        if let Some(fills) = counts.1 {
            pass_state::with::<ContentFills, _>(&ctx, |counts| counts.0.insert(id, fills));
        }
        inner
    } else if again {
        child::block(ui, None, layout, |ui| sweep(ui, Shrink::Apply(id), &mut *body)).0
    } else {
        ui.advance_cursor_after_rect(rect);
        inner
    }
}

/// Records the width each unit of the row `id` gets from the shrink step, for `leaves` with `fixed` (the row's other
/// children and gaps) in `room` with `gap` between units, and returns whether one took another width in the first
/// sweep. The levelled units take their levels first, in the room the continuous units leave at their least; the
/// continuous units then narrow by their own rule with the levelled units' widths held. A row without levelled units
/// holds nothing more. `rank_short`, `order` and `drops` are as `run_shrinking` gives them.
fn settle_shrink(
    ctx: &egui::Context,
    id: Id,
    (leaves, fixed): (&[Reported], f32),
    (room, gap): (f32, f32),
    (rank_short, order, drops): (Option<f32>, ShrinkOrder, bool),
) -> bool {
    let (levelled, continuous): (Vec<&Reported>, Vec<&Reported>) = leaves.iter().partition(|leaf| !leaf.levels.is_empty());
    let units: Vec<ShrinkUnit> = continuous.iter().map(|leaf| leaf.widths).collect();
    let whole: Vec<f32> = continuous.iter().map(|leaf| leaf.whole).collect();
    let gives: Vec<GivesWay> = continuous.iter().map(|leaf| leaf.gives).collect();
    let ranks: Vec<Option<u8>> = continuous.iter().map(|leaf| leaf.rank).collect();
    let nested: Vec<&[NestedUnit]> = continuous.iter().map(|leaf| leaf.nested.as_slice()).collect();
    // The units an outer row dropped by rank stay dropped here (`RankDropped`), in every run of this row in the pass.
    let gone: Vec<bool> =
        with_rank_dropped(ctx, |dropped| continuous.iter().map(|leaf| dropped.0.contains_key(&shrink_key(id, leaf.leaf))).collect());
    let level_widths: Vec<Vec<f32>> = levelled.iter().map(|leaf| leaf.levels.clone()).collect();
    let levels = if room.is_finite() {
        plan_levels(&level_widths, room - fixed - units.iter().map(|unit| unit.least).sum::<f32>())
    } else {
        vec![0; levelled.len()]
    };
    let width_at = |leaf: &Reported, level: usize| leaf.levels.get(level).copied().unwrap_or_default();
    let held: f32 = levelled.iter().zip(&levels).map(|(leaf, level)| width_at(leaf, *level)).sum();
    // The ranked units give up `rank_short` of the row's ideal width; a row offered no bound (a content-sized row's
    // measuring run) still drops them for it.
    let ideal = fixed + held + units.iter().map(|unit| unit.ideal).sum::<f32>();
    let rank_room = rank_short.map_or(f32::INFINITY, |short| ideal - short);
    let (widths, nested_dropped) = if room.is_finite() || rank_room.is_finite() || gone.contains(&true) {
        shrink_or_drop(&units, &whole, (&gives, &ranks, &nested, &gone), (fixed + held, gap), (room, rank_room), order, drops)
    } else {
        (units.iter().map(|unit| ShrinkCap { width: unit.ideal, dropped: false, narrowed: false }).collect(), Vec::new())
    };
    // A levelled unit took no place of its own content in the first sweep (it measured each level apart), so the
    // records its content's run leaves for the real run come from a sweep at the levels given.
    let mut again = !levelled.is_empty();
    // A nested unit the rank step dropped shows nothing, as a unit of this row it dropped does: the record is its own
    // row's, which keeps the drop through every later run of the nested row in this pass (`RankDropped`), however
    // often its body measures. This row's latest step decides for all its nested units: one it kept is no longer
    // dropped. The sweep at the widths given runs the nested row again with it dropped.
    let mut nested_all = Vec::new();
    for leaf in &continuous {
        nested_keys(&leaf.nested, &mut nested_all);
    }
    if !nested_all.is_empty() {
        with_rank_dropped(ctx, |dropped| {
            for key in &nested_all {
                dropped.0.remove(key);
            }
            dropped.0.extend(nested_dropped.iter().map(|key| (*key, id)));
        });
    }
    if !nested_dropped.is_empty() {
        let given = layout_memory::ShrinkGiven { dropped: true, narrowed: true };
        for key in &nested_dropped {
            layout_memory::emit_shrink(ctx, *key, layout_memory::Measured::new(Vec2::new(room, 0.0), Vec2::ZERO), given);
        }
        again = true;
    }
    // Units that do not fit even at their least keep their widths, and the row's room cuts them. A row that scrolls
    // shows them past its view instead.
    let taken = fixed + held + widths.iter().map(|cap| if cap.dropped { -gap } else { cap.width }).sum::<f32>();
    // Half a point: less than a pixel shows at any scale the box runs.
    let over = drops && taken - room >= 0.5;
    // A unit that left the row, or shows at a lower level, is no cut label, and still shows more in a wider room.
    let cut = |(leaf, cap): &(&&Reported, &ShrinkCap)| cap.dropped || !leaf.body && (over || leaf.whole - cap.width >= 0.5);
    let cuts = continuous.iter().zip(&widths).filter(cut).map(|(leaf, cap)| !cap.dropped && leaf.gives == GivesWay::Last);
    let less = !nested_dropped.is_empty() || levels.iter().any(|level| *level > 0);
    report_cuts(ctx, cuts.chain(less.then_some(false)));
    for (leaf, cap) in continuous.iter().zip(widths) {
        let measured = layout_memory::Measured::new(Vec2::new(room, 0.0), Vec2::new(cap.width, 0.0));
        let given = layout_memory::ShrinkGiven { dropped: cap.dropped, narrowed: cap.narrowed };
        layout_memory::emit_shrink(ctx, shrink_key(id, leaf.leaf), measured, given);
        // Half a point: less than a pixel shows at any scale the box runs.
        again |= (leaf.took - cap.width).abs() >= 0.5;
    }
    for (leaf, level) in levelled.iter().zip(levels) {
        // The level travels as the record's height (`level_of`).
        let measured = layout_memory::Measured::new(Vec2::new(room, 0.0), Vec2::new(width_at(leaf, level), level as f32));
        let given = layout_memory::ShrinkGiven { dropped: false, narrowed: level > 0 };
        layout_memory::emit_shrink(ctx, shrink_key(id, leaf.leaf), measured, given);
    }
    again
}

/// In a body that scrolls along `axis`, what its view shows along it from the start of the rest of `ui`'s layout: along
/// x the width a row there shrinks to fit and a child that fills its width fills, along y the height the children that
/// fill a `Stack` there share. `None` outside such a body, and along x in a unit its row counts in no room
/// (`counts_in_no_room`).
#[doc(hidden)]
pub fn view_room(ui: &Ui, env: &Env, axis: Axis) -> Option<f32> {
    let scrolls = |view: &crate::runtime::lazy::View| {
        if axis == Axis::X { env.unbounded.0 && view.axes.0 && !view.no_room_x } else { env.unbounded.1 && view.axes.1 }
    };
    env.lazy.filter(scrolls).map(|view| {
        let start = view.start_of(ui.available_rect_before_wrap());
        let (length, at) = if axis == Axis::X { (view.rect.width(), start.x) } else { (view.rect.height(), start.y) };
        (length - at).max(0.0)
    })
}

/// The width the leaves of a row in `ui` shrink to fit: the row's flow room, except in a body that scrolls along x,
/// where it is what the view shows from the row's start. There the leaves narrow to their least before the body
/// scrolls, and when even their least does not fit they keep their natural widths and the body scrolls.
fn shrink_room(ui: &Ui, env: &Env) -> f32 {
    view_room(ui, env, Axis::X).unwrap_or_else(|| flow_room(ui, env).x)
}

/// Runs `body` as the content of the `Stack` (along y) or unwrapped `Row` (along x) body `id` in `ui`, the block
/// it is placed in, when the body is given that axis. A measuring run is `measure_sharing`'s; the real run gives each
/// child that fills the share its record holds. `body` gets the env installed for the `Ui` it runs in.
fn run_sharing<R>(ui: &mut Ui, env: &Env, id: Id, axis: Axis, layout: egui::Layout, mut body: impl FnMut(&mut Ui, &Env) -> R) -> R {
    let ctx = ui.ctx().clone();
    if measure::active(&ctx) {
        let (inner, rect) = measure_sharing(ui, env, id, axis, layout, &mut body);
        ui.advance_cursor_after_rect(rect);
        return inner;
    }
    if !shares_along(env, axis) {
        return child::block(ui, None, layout, |ui| Env::run_in(ui, env.clone(), |ui| body(ui, env))).0;
    }
    let key = sub(id, "share");
    child::block(ui, None, layout, |ui| {
        let room = share_room(ui, env, axis);
        let measured = layout_memory::measured(&ctx, key);
        let share = measured.filter(|found| found.took.y > 0.0 && room.is_finite()).map(|found| ((room - found.took.x) / found.took.y).max(0.0));
        let track_fills = measured.is_none();
        if track_fills {
            pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.insert(id, (0.0, 0)));
        }
        let inner = share_sweep(ui, &mut env.clone(), id, axis, share, &mut body);
        if track_fills {
            let (_, hits) = pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.remove(&id)).unwrap_or((0.0, 0));
            let took = if axis == Axis::Y { ui.min_rect().height() } else { ui.min_rect().width() };
            let overflowed = hits == 1 && room.is_finite() && took > room + 0.5;
            if hits >= 2 || overflowed {
                layout_memory::ask_discard(&ctx);
                pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.insert(sub(id, "needs_share"), (0.0, hits)));
            }
        }
        inner
    })
    .0
}

/// A child of `ui` with `layout`, built outside the generic sweeps that run a body in it, on the heap: the body's
/// children run in it.
// Not inlined: opt-level 2 would build the `Ui` in the caller's frame before boxing it, and keep that room there while
// the children run.
#[inline(never)]
fn laid_out_child(ui: &mut Ui, layout: egui::Layout) -> Box<Ui> {
    Box::new(ui.new_child(egui::UiBuilder::new().layout(layout)))
}

/// Whether a body given `axis` shares it among the children that fill it.
fn shares_along(env: &Env, axis: Axis) -> bool {
    if axis == Axis::Y { !env.content.1 } else { !env.content.0 }
}

/// The room along `axis` the children that fill a body in `ui` share. In a body that scrolls along the axis they share
/// what the view shows: shorter than the view, the content leaves them its rest; longer, they take their least and the
/// body scrolls (`MainFill::Share`).
fn share_room(ui: &Ui, env: &Env, axis: Axis) -> f32 {
    view_room(ui, env, axis).unwrap_or_else(|| {
        let size = ui.available_rect_before_wrap().size();
        if axis == Axis::Y { size.y } else { size.x }
    })
}

/// The `Stack` body that places a child under `place` and shares its height, when the child carries `rank`.
fn ranking_stack(place: &Env, rank: Option<u8>) -> Option<Id> {
    rank.and(place.fill_body).filter(|(_, along)| *along == Axis::Y).map(|(body, _)| body)
}

/// Notes the child `id` placed under `place`, with `rank` and its `extent` down the stack, for the `Stack` body that
/// places it while that body counts its children (the first sweep of its measuring run).
pub(crate) fn report_stack_rank(ctx: &egui::Context, place: &Env, id: Id, extent: f32, rank: Option<u8>) {
    let (Some(body), Some(rank)) = (ranking_stack(place, rank), rank) else { return };
    pass_state::with::<StackRanks, _>(ctx, |ranks| {
        if let Some(children) = ranks.0.get_mut(&body) {
            children.push(StackRanked { id, extent, rank });
        }
    });
}

/// Whether the `Stack` body that places the child `id` under `place` left it out by its `rank` this pass
/// (`stack_rank_drops`): never while that body counts its children, which measures every child whole.
pub(crate) fn stack_dropped(ctx: &egui::Context, place: &Env, id: Id, rank: Option<u8>) -> bool {
    let Some(body) = ranking_stack(place, rank) else { return false };
    let counting = pass_state::with::<StackRanks, _>(ctx, |ranks| ranks.0.contains_key(&body));
    !counting && layout_memory::measured(ctx, stack_drop_key(body, id)).is_some_and(|found| found.took.x > 0.0)
}

/// Whether the `Stack` body `body` held a child that carries a rank in its measuring run of this pass.
pub(crate) fn stack_ranked(ctx: &egui::Context, body: Id) -> bool {
    layout_memory::measured(ctx, sub(body, "ranked")).is_some()
}

fn stack_drop_key(body: Id, child: Id) -> Id {
    sub(body, ("rank drop", child))
}

/// Records, for each ranked child of the stack `body`, whether it leaves the stack (`dropped`, indexes into `ranked`),
/// so that every later sweep and the real run of this pass read the same.
fn mark_stack_drops(ctx: &egui::Context, body: Id, ranked: &[StackRanked], dropped: &[usize]) {
    for (at, child) in ranked.iter().enumerate() {
        let gone = if dropped.contains(&at) { 1.0 } else { 0.0 };
        layout_memory::emit_record(ctx, stack_drop_key(body, child.id), layout_memory::Measured::new(Vec2::ZERO, Vec2::new(gone, 0.0)));
    }
}

/// The ranked children (indexes into `ranked`) that leave a stack `short` too long for its room, its children `gap`
/// apart: the lowest rank first and, of one rank, the last first, until what they free (each its extent and a gap)
/// covers the shortfall, or every ranked child is gone.
fn stack_rank_drops(ranked: &[StackRanked], gap: f32, short: f32) -> Vec<usize> {
    let mut order: Vec<usize> = (0..ranked.len()).collect();
    order.sort_by_key(|at| (ranked[*at].rank, std::cmp::Reverse(*at)));
    let mut freed = 0.0;
    let mut dropped = Vec::new();
    for at in order {
        // Half a point: less than a pixel shows at any scale the box runs.
        if short - freed < 0.5 {
            break;
        }
        freed += ranked[at].extent + gap;
        dropped.push(at);
    }
    dropped
}

/// One sweep of the children of the sharing body `id` in `ui`, each child that fills `axis` given `share`.
fn share_sweep<R>(ui: &mut Ui, env: &mut Env, id: Id, axis: Axis, share: Option<f32>, body: &mut dyn FnMut(&mut Ui, &Env) -> R) -> R {
    let scoped = env.local_mut();
    scoped.fill_body = Some((id, axis));
    scoped.fill_share = share;
    let installed = Env::install_for(ui, env.clone());
    let inner = body(ui, env);
    Env::restore(ui.ctx(), installed);
    inner
}

/// `run_sharing`'s measuring run: its sweeps, each in a child of `ui` that takes no room, under the ids the real run
/// gives the children. Returns the last sweep's result and the rect it took, which the caller places.
///
/// The first sweep counts the children that fill at no extent and records what the others and the gaps took with the
/// sum of the weights of those that fill. With a child that fills, a second sweep replaces it under the same ids: the
/// others reuse what the first recorded, and each child that fills is measured once, at the rest divided by that sum
/// times its own weight.
///
/// A `Stack` whose children that carry a rank (`ContainerProps::fit_rank`) came out longer than its room, its children
/// that fill at their least, leaves ranked children out (`stack_rank_drops`) and sweeps once more without them, the
/// children that fill sharing the room they freed. The first sweep always measures every child whole.
fn measure_sharing<R>(ui: &mut Ui, env: &Env, id: Id, axis: Axis, layout: egui::Layout, body: &mut dyn FnMut(&mut Ui, &Env) -> R) -> (R, Rect) {
    let ctx = ui.ctx().clone();
    let in_child = |ui: &mut Ui, body: &mut dyn FnMut(&mut Ui, &Env) -> R| {
        let mut child = laid_out_child(ui, layout);
        let inner = Env::run_in(&mut child, env.clone(), |ui| body(ui, env));
        (inner, child.min_rect())
    };
    if !shares_along(env, axis) {
        return counting_content_fills(&ctx, id, axis, || in_child(ui, body));
    }
    let key = sub(id, "share");
    let along = |size: Vec2| if axis == Axis::Y { size.y } else { size.x };
    let mut sweep_env = env.clone();
    if axis == Axis::Y {
        pass_state::with::<StackRanks, _>(&ctx, |ranks| ranks.0.insert(id, Vec::new()));
    }
    let first = crate::contract::keeping_ids(&ctx, || {
        let (inner, rect, room) = counting_content_fills(&ctx, id, axis, || {
            let mut first = laid_out_child(ui, layout);
            let room = share_room(&first, env, axis);
            pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.insert(id, (0.0, 0)));
            let inner = share_sweep(&mut first, &mut sweep_env, id, axis, None, body);
            (inner, first.min_rect(), room)
        });
        let (fills, hits) = pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.remove(&id)).unwrap_or((0.0, 0));
        let fixed = along(rect.size());
        layout_memory::emit_record(&ctx, key, layout_memory::Measured::new(Vec2::ZERO, Vec2::new(fixed, fills)));
        layout_memory::emit_record(&ctx, sub(id, "share_hits"), layout_memory::Measured::new(Vec2::ZERO, Vec2::new(hits as f32, 0.0)));
        let share = (fills > 0.0 && room.is_finite()).then(|| ((room - fixed) / fills).max(0.0));
        // The ranked children leave in a sweep that replaces this one, under its ids, when it is the last and too long.
        let ranked = pass_state::with::<StackRanks, _>(&ctx, |ranks| ranks.0.remove(&id)).unwrap_or_default();
        let dropping = share.is_none() && !stack_rank_drops(&ranked, 0.0, fixed - room).is_empty();
        ((inner, rect, share, (fixed, fills, room), ranked), share.is_some() || dropping)
    });
    let (first_inner, first_rect, share, (fixed, fills, room), ranked) = first;
    if !ranked.is_empty() {
        layout_memory::emit_record(&ctx, sub(id, "ranked"), layout_memory::Measured::new(Vec2::ZERO, Vec2::new(ranked.len() as f32, 0.0)));
    }
    mark_stack_drops(&ctx, id, &ranked, &[]);
    let mut shared = |ui: &mut Ui, share: Option<f32>| {
        pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.insert(sub(id, "least"), (0.0, 0)));
        let out = in_child(ui, &mut |ui, _| share_sweep(ui, &mut sweep_env, id, axis, share, body));
        let least = pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.remove(&sub(id, "least"))).map_or(0.0, |(l, _)| l);
        layout_memory::emit_record(&ctx, sub(id, "share_least"), layout_memory::Measured::new(Vec2::ZERO, Vec2::new(least, 0.0)));
        out
    };
    let gap = env.stack_gap.filter(|(body, _)| *body == id).map_or(0.0, |(_, gap)| gap);
    // A room offered no bound (a content-sized stack's) never drops: its stack is as long as its children.
    let drops = |rect: Rect| if room.is_finite() { stack_rank_drops(&ranked, gap, along(rect.size()) - room) } else { Vec::new() };
    let ((inner, rect), dropped) = match share {
        Some(share) => crate::contract::keeping_ids(&ctx, || {
            let out = shared(ui, Some(share));
            let dropped = drops(out.1);
            let again = !dropped.is_empty();
            ((out, dropped), again)
        }),
        None => {
            let dropped = drops(first_rect);
            ((first_inner, first_rect), dropped)
        }
    };
    if dropped.is_empty() {
        return (inner, rect);
    }
    mark_stack_drops(&ctx, id, &ranked, &dropped);
    let fixed = fixed - dropped.iter().map(|at| ranked[*at].extent + gap).sum::<f32>();
    layout_memory::emit_record(&ctx, key, layout_memory::Measured::new(Vec2::ZERO, Vec2::new(fixed, fills)));
    shared(ui, (fills > 0.0).then(|| ((room - fixed) / fills).max(0.0)))
}

/// Runs `sweep`, the first sweep of a measuring run of the body `id`, counting the children that fill `axis` there
/// (`fill_size`), and records the count for `content_fills`.
fn counting_content_fills<T>(ctx: &egui::Context, id: Id, axis: Axis, sweep: impl FnOnce() -> T) -> T {
    let outer = pass_state::with::<ContentFills, _>(ctx, |counts| counts.0.insert(id, (axis, 0)));
    let swept = sweep();
    let counted = pass_state::with::<ContentFills, _>(ctx, |counts| match outer {
        Some(outer) => counts.0.insert(id, outer),
        None => counts.0.remove(&id),
    });
    let fills = counted.map_or(0, |(_, count)| count);
    layout_memory::emit_record(ctx, sub(id, "content fills"), layout_memory::Measured::new(Vec2::ZERO, Vec2::splat(fills as f32)));
    swept
}

/// How many children fill the main axis of the `Stack` or `Row` body `id`, as its last measuring run of this pass
/// counted them; `None` when it ran none.
pub(crate) fn content_fills(ctx: &egui::Context, id: Id) -> Option<u32> {
    layout_memory::measured(ctx, sub(id, "content fills")).map(|found| found.took.x as u32)
}

/// Runs `body` as the content of the content-sized `Stack` column `id` in `ui`, the block it is placed in, whose width
/// is bounded: each sweep is `run_sharing`'s, with the column's sweep (`ColumnSweep`) in its children's env. It adds no
/// `Ui` of its own, so the children have the ids `run_sharing` gives them when the column's width is not bounded.
///
/// A held child (`HeldKind`: a fill-width child, a picture that took its least for want of room, or a container that
/// lays its content out as a column) measures at its own width while the column settles its width from the others, so
/// it may measure narrower than it shows. A measuring run sweeps the children once, each held child reporting the width
/// it measured at (`report_held`). When one of them measured narrower than the column settled on, or lays its content
/// out as a column (whose fill children take the column's width where its content-sized measure left them at their
/// measures, whatever it measured at), it sweeps them again with that width, at which the held children measure in the
/// column's width and the others reuse their records; else the first sweep stands, and each held child keeps the record
/// it made at its own width, which is the column's. It records which (`sub(id, "column")`): the real run gives the held
/// children the width the column shows at only after a second sweep, so each shows as its records were made.
///
/// The column's width counts the rows' label group (`report_rows_extent`): a row that ran before the widest label
/// measured beside a narrower label column, so the column is as wide as the rows take at the widest one. It counts
/// the least width its container shows it at too (`Scoped::shown_least`): a dialog wider than its rows shows them
/// across its own width. It is swept again at that width when it is wider than the first sweep found. A row swept at
/// the narrower width would wrap, or a multi-line field there grow taller, where the real run, at the container's
/// width, gives it fewer lines.
///
/// A kept transcript that gave this pass the column's record with a second sweep gave it the held children's records
/// from that sweep, at the column's width, and a held child that reuses one in the first sweep reports no width
/// narrower than the column. The column then sweeps again as the transcript did.
// PLAN: the second sweep's need is decided once for the column, not per held container at body/hooks.rs's reuse
// rule: a container that reused its content-sized record there would be laid out across in the real run under records
// not made across.
fn run_column<R>(ui: &mut Ui, env: &Env, id: Id, layout: egui::Layout, mut body: impl FnMut(&mut Ui, &Env) -> R) -> R {
    let ctx = ui.ctx().clone();
    let key = sub(id, "column");
    // Under `ParagraphSpan::Column`, once the column settled its width, its paragraphs and wrapping rows, at any depth,
    // break their lines across it where it is wider than the line length: the line length bounds what they add to the
    // column's width, not the width they show at. Under `ParagraphSpan::LineLength` (the default) they keep to it.
    let line = if env.get::<ParagraphSpan>() == ParagraphSpan::Column { env.measure } else { None };
    let column_env = |column: Option<ColumnSweep>| {
        env.derive_local(|scoped| {
            scoped.column = column;
            if line.is_some()
                && let Some(ColumnSweep::Column(_, width)) = column
            {
                scoped.measure = scoped.measure.map(|line| line.max(width));
            }
        })
    };
    let sweep = |ui: &mut Ui, column: Option<ColumnSweep>, body: &mut dyn FnMut(&mut Ui, &Env) -> R| {
        let env = column_env(column);
        let installed = Env::install_for(ui, env.clone());
        let inner = run_sharing(ui, &env, id, Axis::Y, layout, body);
        Env::restore(&ctx, installed);
        inner
    };
    if !measure::active(&ctx) {
        let across = this_pass(&ctx, false, key).is_some_and(|took| took.y > 0.0);
        let column = across.then(|| ColumnSweep::Column(id, flow_room(ui, env).x));
        return sweep(ui, column, &mut body);
    }
    let kept_again = layout_memory::kept_measured(&ctx, key).is_some_and(|kept| kept.took.y > 0.0);
    let (inner, rect, again, column) = crate::contract::keeping_ids(&ctx, || {
        pass_state::with::<HeldWidths, _>(&ctx, |held| held.0.insert(id, IdMap::default()));
        pass_state::with::<RowsExtents, _>(&ctx, |extents| extents.0.insert(id, 0.0));
        if line.is_some() {
            pass_state::with::<LineBreaks, _>(&ctx, |open| open.0.push((id, false)));
        }
        let env = column_env(Some(ColumnSweep::Count(id)));
        let installed = Env::install_for(ui, env.clone());
        let (inner, rect) = measure_sharing(ui, &env, id, Axis::Y, layout, &mut body);
        Env::restore(&ctx, installed);
        let broke = line.is_some() && pass_state::with::<LineBreaks, _>(&ctx, |open| open.0.pop()).is_some_and(|(_, broke)| broke);
        let extent = pass_state::with::<RowsExtents, _>(&ctx, |extents| extents.0.remove(&id)).unwrap_or(0.0);
        let (narrowest, laid_out) = pass_state::with::<HeldWidths, _>(&ctx, |held| {
            held.0.get(&id).map_or((f32::INFINITY, false), |children| {
                children
                    .values()
                    .fold((f32::INFINITY, false), |(least, laid_out), (kind, width)| (least.min(*width), laid_out || *kind == HeldKind::Column))
            })
        });
        // Half a point: less than a pixel shows at any scale the box runs. A held child that lays its content out as a
        // column is swept again whatever it measured at: across the column's width its fill children take it. A text
        // that broke its lines at the line length is swept again across a column wider than that length.
        // The widest label and widest control may be in different rows. The first sweep receives their combined
        // width through report_rows_extent, independently of the body's returned natural Row width.
        // Settle the column at that extent before sweeping held children and wrapping content across it.
        let natural = rect.width().max(extent).max(env.shown_least.unwrap_or(0.0));
        // Natural minimums may exceed this column's room. Held children must retain the height and wrapping
        // measured at the width the real run can give them, while an unbounded column keeps its natural width.
        let column = natural.min(flow_room(ui, &env).x.max(0.0));
        let wider = line.is_some_and(|line| broke && column > line + 0.5);
        let again = narrowest < column - 0.5 || laid_out || (column - rect.width()).abs() > 0.5 || wider || kept_again;
        ((inner, rect, again, column), again)
    });
    // 0 when the first sweep stands, so nothing an earlier run of the pass left is read; with nothing left, no record,
    // so a run in a bounded room records what one in an unbounded room does (which runs no column) and a kept
    // transcript's hole compares the same (`layout_memory::check_hole`).
    if again || this_pass(&ctx, false, key).is_some() {
        // Keep the width for transcript comparisons; the separate flag also represents a zero-width sweep.
        found(&ctx, true, key, Vec2::ZERO, Vec2::new(if again { column } else { 0.0 }, f32::from(u8::from(again))));
    }
    // The second sweep reads the held children's kinds (`held_kind`); the column's record closes after it.
    let inner = if again {
        sweep(ui, Some(ColumnSweep::Column(id, column)), &mut body)
    } else {
        ui.advance_cursor_after_rect(rect);
        inner
    };
    pass_state::with::<HeldWidths, _>(&ctx, |held| held.0.remove(&id));
    inner
}

/// What places the children in flow of a body that places them itself.
enum Cursor {
    Grid(Box<GridCursor>),
    Spread(Spread),
}

impl Cursor {
    /// The cell of the next child, whose measured size is `size`, and what it takes of the `Ui` it is placed in
    /// (`GridCursor::taken`).
    fn cell(&mut self, size: Vec2) -> (Rect, Rect) {
        match self {
            Cursor::Grid(grid) => {
                let cell = grid.cell(size);
                (cell, grid.taken(cell))
            }
            Cursor::Spread(row) => {
                let cell = row.cell(size);
                (cell, cell)
            }
        }
    }

    fn room(&self) -> Vec2 {
        match self {
            Cursor::Grid(grid) => grid.room(),
            Cursor::Spread(row) => row.room(),
        }
    }

    fn region(&self) -> Rect {
        match self {
            Cursor::Grid(grid) => grid.region(),
            Cursor::Spread(row) => row.region(),
        }
    }

    fn fill_room(&self) -> Vec2 {
        match self {
            Cursor::Grid(grid) => grid.fill_room(),
            Cursor::Spread(row) => row.room(),
        }
    }

    fn in_content_column(&self) -> bool {
        matches!(self, Cursor::Grid(grid) if grid.in_content_column())
    }

    /// The grid column the next child goes in; `None` for a spread row.
    fn grid_column(&self) -> Option<usize> {
        match self {
            Cursor::Grid(grid) => Some(grid.column()),
            Cursor::Spread(_) => None,
        }
    }
}

/// The cursor of a `SpaceBetween` row: each child in flow takes the next place along the row, and the room the
/// children left in the measuring run is shared between them. It places from this pass's measuring run, as `End` and `Center` do.
struct Spread {
    flow: Flow,
    gap: f32,
    /// The space between two children: the gap and the share of the room left.
    between: f32,
    /// How far from the start edge the last child placed ends.
    at: f32,
    /// The width of the last child placed.
    last: f32,
    /// What the children took this pass at the gap alone: their widths and the gaps between them.
    natural: f32,
    count: usize,
    /// What each child placed took and asked for, in order.
    children: Vec<SpreadChild>,
    /// What the next child told the row before it takes its place (`note_spread_child`).
    noted: Option<SpreadNote>,
    /// A child of the row showed less than it asks for because its room ended (`note_spread_cut`).
    cut: bool,
    /// Whether the last leaf whose content was cut lost a part of its label.
    cut_leaf: Option<bool>,
    /// How the row gives its children room.
    rooms: SpreadRooms,
    sweep: SpreadSweep,
}

/// How a `SpaceBetween` row gives each child its room.
enum SpreadRooms {
    /// A row that fits: each child may take the rest of the row.
    Rest,
    /// A short row's measuring run: a child's room leaves the widths held for the children after it, by index
    /// (`spread_widths`). Where the row shared its width, `asks` has the most room each child gets: the width it asks
    /// for, or no limit in a row with room for all they ask for. What the children before a child left over widens its
    /// room up to that, and the spaces between the children beyond it.
    Held { widths: Vec<f32>, asks: Option<Vec<f32>> },
    /// A short row's real run: the rooms its measuring run gave, by index. What a text that wrapped left over widens the
    /// spaces between the children there, and no child's room.
    Given(Vec<SpreadRoom>),
}

/// The room a `SpaceBetween` row gives a child.
#[derive(Clone, Copy, Debug)]
struct SpreadRoom {
    width: f32,
    /// The row shared its width between its children (`spread_widths`), so a leaf shows no wider than its room.
    caps: bool,
}

/// What a sweep of a `SpaceBetween` row offers its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpreadSweep {
    /// The room each child is placed in.
    Place,
    /// Unbounded room, every leaf at its least.
    Least,
    /// Unbounded room, every child at the width it asks for.
    Asks,
}

/// What a leaf of a `SpaceBetween` row tells the row in the sweep that asks what its children ask for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SpreadNote {
    /// The least width at which its content shows whole.
    pub whole: f32,
    /// It narrows without losing a label (`GivesWay`): its content is made to be cut, or breaks onto more lines.
    pub first: bool,
}

/// A child a `SpaceBetween` row placed.
#[derive(Clone, Copy, Debug)]
struct SpreadChild {
    width: f32,
    /// Whether the child told the row what it asks for, as a leaf does in the sweep that asks.
    leaf: bool,
    /// `width`, and `false` in `first`, for a child that told the row nothing: a body, a view.
    note: SpreadNote,
    room: SpreadRoom,
}

impl Spread {
    /// A cursor over `flow` with `gap` between children, spreading by `last` (the natural width and the number of the
    /// children the measuring run found), each child in the room `rooms` gives it.
    fn new(flow: Flow, gap: f32, last: Option<Vec2>, rooms: SpreadRooms, sweep: SpreadSweep) -> Self {
        let width = flow.rect().width();
        let between = last.filter(|last| last.y >= 2.0 && last.x < width).map_or(gap, |last| gap + (width - last.x) / (last.y - 1.0));
        Spread {
            flow,
            gap,
            between,
            at: 0.0,
            last: 0.0,
            natural: 0.0,
            count: 0,
            children: Vec::new(),
            noted: None,
            cut: false,
            cut_leaf: None,
            rooms,
            sweep,
        }
    }

    fn start(&self) -> f32 {
        if self.count == 0 { 0.0 } else { self.at + self.between }
    }

    fn cell(&mut self, size: Vec2) -> Rect {
        let (start, room) = (self.start(), self.next_room());
        let span = self.flow.span(start, size.x);
        self.natural += size.x + if self.count == 0 { 0.0 } else { self.gap };
        (self.at, self.last, self.count) = (start + size.x, size.x, self.count + 1);
        let noted = self.noted.take();
        let note = noted.unwrap_or(SpreadNote { whole: size.x, first: false });
        self.children.push(SpreadChild { width: size.x, leaf: noted.is_some(), note, room });
        Rect::from_min_size(span.min, Vec2::new(span.width(), size.y))
    }

    /// The room of the next child (index `count`): the one the measuring run gave it, else the rest of the row less the
    /// width held for each child after it, with the gap before it. Where the row shared its width and still has the room
    /// it held for the child, the room is no wider than the child asks for, and it caps the child.
    fn next_room(&self) -> SpreadRoom {
        let (held, asks) = match &self.rooms {
            SpreadRooms::Given(rooms) if let Some(room) = rooms.get(self.count) => return *room,
            SpreadRooms::Held { widths, asks } => (widths.as_slice(), asks.as_deref()),
            SpreadRooms::Rest | SpreadRooms::Given(_) => (&[][..], None),
        };
        let after: f32 = held.iter().skip(self.count + 1).map(|held| held + self.gap).sum();
        let rest = (self.flow.rect().width() - self.start() - after).max(0.0);
        match held.get(self.count).zip(asks.and_then(|asks| asks.get(self.count))) {
            // The sums can round to a hair less than the width held for the child, which would cut its label.
            Some((held, asked)) if rest + ONE_LINE_SLACK >= *held => SpreadRoom { width: rest.min(*asked).max(*held), caps: true },
            _ => SpreadRoom { width: rest, caps: false },
        }
    }

    fn room(&self) -> Vec2 {
        let height = self.flow.rect().height();
        Vec2::new(if self.sweep == SpreadSweep::Place { self.next_room().width } else { f32::INFINITY }, height)
    }

    fn region(&self) -> Rect {
        self.flow.span(self.start(), self.next_room().width)
    }

    /// What `new` spreads by next pass.
    fn measured(&self) -> Vec2 {
        Vec2::new(self.natural, self.count as f32)
    }
}

/// The sweep of the `SpaceBetween` row that places the children shown under `env`, in a measuring run: `Some(true)` in
/// the sweep that asks what they ask for, `Some(false)` where it places them. `None` in the sweep for their leasts and
/// outside such a row.
pub(crate) fn spread_asks(ctx: &egui::Context, env: &Env) -> Option<bool> {
    let row = env.grid.filter(|_| measure::active(ctx))?;
    pass_state::with::<Cursors, _>(ctx, |cursors| match cursors.0.get(&row) {
        Some(Cursor::Spread(Spread { sweep: SpreadSweep::Asks, .. })) => Some(true),
        Some(Cursor::Spread(Spread { sweep: SpreadSweep::Place, .. })) => Some(false),
        _ => None,
    })
}

/// Tells the `SpaceBetween` row that places the next child under `env` what the child asks for.
pub(crate) fn note_spread_child(ctx: &egui::Context, env: &Env, note: SpreadNote) {
    with_spread(ctx, env, |spread| spread.noted = Some(note));
}

/// Tells the `SpaceBetween` row under `env` that its next child takes less than it asks for. For a leaf whose content
/// is cut, `leaf` is `Some` with whether it lost part of its label. For other children and cuts to blank width, it is `None`.
pub(crate) fn note_spread_cut(ctx: &egui::Context, env: &Env, leaf: Option<bool>) {
    with_spread(ctx, env, |spread| {
        spread.cut = true;
        spread.cut_leaf = leaf.or(spread.cut_leaf);
    });
}

/// The most width the next child placed under `env` shows at in a short `SpaceBetween` row that shared its width between
/// its children (`spread_widths`): a leaf whose measure does not follow its room shows no wider. `None` in a row that
/// fits, in one that only holds the leasts, and outside such a row.
pub(crate) fn spread_cap(ctx: &egui::Context, env: &Env) -> Option<f32> {
    with_spread(ctx, env, |spread| spread.next_room()).filter(|room| room.caps).map(|room| room.width)
}

/// The width a child placed under `env` takes alone in the `SpaceBetween` row that places it, as `row_alone_room` says it
/// for the other rows: the row's, unbounded in a sweep that offers unbounded room. `None` outside such a row.
pub(crate) fn spread_alone_room(ctx: &egui::Context, env: &Env) -> Option<f32> {
    with_spread(ctx, env, |spread| if spread.sweep == SpreadSweep::Place { spread.flow.rect().width() } else { f32::INFINITY })
}

/// Whether the `SpaceBetween` row that places the next child under `env` holds widths based on its children's leasts
/// (`spread_widths`).
pub(crate) fn spread_holds(ctx: &egui::Context, env: &Env) -> bool {
    with_spread(ctx, env, |spread| matches!(&spread.rooms, SpreadRooms::Held { .. })).unwrap_or(false)
}

fn with_spread<R>(ctx: &egui::Context, env: &Env, f: impl FnOnce(&mut Spread) -> R) -> Option<R> {
    let row = env.grid?;
    pass_state::with::<Cursors, _>(ctx, |cursors| match cursors.0.get_mut(&row) {
        Some(Cursor::Spread(spread)) => Some(f(spread)),
        _ => None,
    })
}

/// The widths a `SpaceBetween` row `room` wide holds for its children, from what they `asked` for in no room and their
/// `leasts`, with `gap` between them: blank room goes first, then the children that narrow without losing a label,
/// then the others, each turn from the row's end (`shrink_in_turns`). A row that does not fit its children at their
/// least, has a different child count in the two sweeps, or has a child asking for non-finite width holds the leasts
/// without caps where its children `overflow` it. Where they took no more than the row, it holds nothing: the leasts
/// would only take width from the first children, whose content would run over the next.
fn spread_widths(asked: &[SpreadChild], leasts: Vec<f32>, gap: f32, (room, overflow): (f32, bool)) -> SpreadRooms {
    let fixed = gap * asked.len().saturating_sub(1) as f32;
    let fits = fixed + leasts.iter().sum::<f32>() - room < 0.5;
    if asked.len() != leasts.len() || !fits || !asked.iter().all(|child| child.width.is_finite()) {
        // No widths give the rooms of `Rest`, and the leasts still join the row's transcript (`spread_holds`).
        return SpreadRooms::Held { widths: if overflow { leasts } else { Vec::new() }, asks: None };
    }
    let units: Vec<ShrinkUnit> =
        asked.iter().zip(&leasts).map(|(child, least)| ShrinkUnit { ideal: child.width, least: least.min(child.width) }).collect();
    let whole: Vec<f32> = asked.iter().map(|child| child.note.whole).collect();
    let first: Vec<bool> = asked.iter().map(|child| child.note.first).collect();
    let widths = shrink_in_turns(&units, &whole, &first, fixed, room, ShrinkOrder::FromEnd);
    // Where the row has room for all they ask for, a child that takes the room it is given (a field or a picture that
    // fills) takes what is left.
    let spare = fixed + units.iter().map(|unit| unit.ideal).sum::<f32>() < room;
    let asks = units.iter().map(|unit| if spare { f32::INFINITY } else { unit.ideal }).collect();
    SpreadRooms::Held { widths, asks: Some(asks) }
}

/// Whether the children `took` found in a `SpaceBetween` row `room` wide fit it, each at the width it `asked` for in no
/// room.
fn took_whole(took: &Spread, asked: &[SpreadChild], room: f32) -> bool {
    // Only what sums round off: a text elides once it is half a pixel short, which is less than half a point at 2x.
    let whole = took.children.iter().zip(asked).all(|(took, asked)| asked.width <= took.width + MEASURE_ROUNDING);
    whole && took.children.len() == asked.len() && took.natural <= room + MEASURE_ROUNDING
}

/// Runs `body`, the children of the `SpaceBetween` row `id` with `gap` between them, in `ui`, the block they are
/// placed in, under the row's env. Returns what `body` returned and the width the children take at the gap alone.
///
/// A measuring run sweeps the children once. When they may not fit the row (two or more children wider than it, one that
/// takes less than it asks for, a body that takes the rest of the row, or a body with a cut label in it), it sweeps them
/// again in unbounded room at the width they ask for. A row whose children took all of that fits (`took_whole`), and its children are swept once more
/// as in the first sweep. Any other row sweeps them in unbounded room at their least too (`Scoped::least`), finds the
/// widths to hold (`spread_widths`), and sweeps them once more: each child measures in the room the widths held for the
/// children after it leave, so a text that elides or wraps leaves the others their place. It records the natural width
/// and count, and the room it gave each child (none for a row that fits). The real run, including one a kept transcript
/// serves, gives each child that room.
/// Every sweep runs in a child of `ui` with its layout, so the children get the same ids in each.
/// `env` is the row's env, installed for `ui`. `fits` is the natural width and count of the children of a wrapping row
/// that fit its first line in this pass's measuring run (`one_line_spread`): the real run spreads them from it, each
/// child in the rest of the row.
fn run_spread<R>(
    ui: &mut Ui,
    env: &Env,
    (id, fits): (Id, Option<Vec2>),
    gap: f32,
    rtl: bool,
    body: &mut dyn FnMut(&mut Ui) -> R,
) -> (R, Option<f32>) {
    let ctx = ui.ctx().clone();
    let layout = child::row_layout(rtl, false);
    let run = |ui: &mut Ui, env: &Env, (last, rooms): (Option<Vec2>, SpreadRooms), sweep: SpreadSweep, body: &mut dyn FnMut(&mut Ui) -> R| {
        let flow = Flow::new(ui.available_rect_before_wrap(), rtl);
        pass_state::with::<Cursors, _>(&ctx, |cursors| cursors.0.insert(id, Cursor::Spread(Spread::new(flow, gap, last, rooms, sweep))));
        // The children run in the sweep's own `Ui`: the row's env is installed for it, so they are its direct children.
        let sweep_children = || Env::run_in(ui, env.clone(), body);
        // Every sweep that places the children listens: a body's transcript kept from one sweep may serve another.
        let listens = sweep == SpreadSweep::Place && measure::active(&ctx);
        let (inner, cut) = if listens { finding_cut_labels(&ctx, id, sweep_children) } else { (sweep_children(), false) };
        let spread = match pass_state::with::<Cursors, _>(&ctx, |cursors| cursors.0.remove(&id)) {
            Some(Cursor::Spread(mut spread)) => {
                spread.cut |= cut;
                Some(spread)
            }
            _ => None,
        };
        (inner, spread)
    };
    let natural = |spread: &Option<Spread>| spread.as_ref().map(|spread| spread.measured().x);
    let rooms_id = sub(id, "rooms");
    if let Some(fits) = fits.filter(|_| !measure::active(&ctx)) {
        let (inner, spread) = child::block(ui, None, layout, |ui| run(ui, env, (Some(fits), SpreadRooms::Rest), SpreadSweep::Place, body)).0;
        return (inner, natural(&spread));
    }
    if !measure::active(&ctx) {
        let count = this_pass(&ctx, false, rooms_id).map_or(0, |count| count.x as usize);
        // The record holds the room's width, and whether it caps the child as 1 or 0.
        let given = |i: usize| this_pass(&ctx, false, sub(id, ("room", i))).map(|room| SpreadRoom { width: room.x, caps: room.y > 0.5 });
        let rooms = SpreadRooms::Given((0..count).map_while(given).collect());
        let last = this_pass(&ctx, false, id);
        let (inner, spread) = child::block(ui, None, layout, |ui| run(ui, env, (last, rooms), SpreadSweep::Place, body)).0;
        return (inner, natural(&spread));
    }
    let room = ui.available_rect_before_wrap().size();
    // Half a point: less than a pixel shows at any scale the box runs.
    let overflows = |spread: &Spread| spread.natural > room.x + 0.5;
    // A draft: another sweep replaces it in a short row, and what this one cut is then nothing the row shows.
    let first = || {
        let mut first = laid_out_child(ui, layout);
        let (inner, spread) = run(&mut first, env, (None, SpreadRooms::Rest), SpreadSweep::Place, body);
        let short = spread.as_ref().is_some_and(|spread| spread.count >= 2 && room.x.is_finite() && (spread.cut || overflows(spread)));
        ((inner, spread), first.min_rect(), short)
    };
    let (((inner, spread), rect, short), _) = crate::contract::draft(&ctx, first, |(_, _, short)| !short);
    let (inner, spread, short) = if short {
        let probe = |ui: &mut Ui, body: &mut dyn FnMut(&mut Ui) -> R, sweep: SpreadSweep| {
            let env = env.derive_local(|scoped| {
                scoped.unbounded.0 = true;
                scoped.least |= sweep == SpreadSweep::Least;
            });
            crate::contract::keeping_ids(&ctx, || {
                let children = layout_memory::probing(&ctx, || {
                    let mut probed = laid_out_child(ui, layout);
                    let (_, spread) = run(&mut probed, &env, (None, SpreadRooms::Rest), sweep, &mut *body);
                    spread.map_or_else(Vec::new, |spread| spread.children)
                });
                (children, true)
            })
        };
        let asked = probe(ui, body, SpreadSweep::Asks);
        let overflow = spread.as_ref().is_some_and(overflows);
        // A body that takes exactly the rest of the row is noted as cut, and may still show all it asks for.
        let whole = spread.as_ref().is_some_and(|spread| took_whole(spread, &asked, room.x));
        let held = if whole {
            SpreadRooms::Rest
        } else {
            #[cfg(feature = "testing")]
            measure::count_least(&ctx, id);
            let leasts = probe(ui, body, SpreadSweep::Least).into_iter().map(|child| child.width).collect();
            spread_widths(&asked, leasts, gap, (room.x, overflow))
        };
        let (inner, spread) = child::block(ui, None, layout, |ui| run(ui, env, (None, held), SpreadSweep::Place, body)).0;
        // A row inside another one tells it of the labels it could not keep whole; a body in it told them itself.
        // Where this sweep placed other children than the one that asked, the row knows only of the last leaf cut.
        if let Some(spread) = &spread {
            let paired = spread.children.len() == asked.len();
            let cut = |(took, asked): &(&SpreadChild, &SpreadChild)| paired && asked.leaf && asked.note.whole - took.width >= 0.5;
            let cuts = spread.children.iter().zip(&asked).filter(cut).map(|(_, asked)| !asked.note.first);
            report_cuts(&ctx, cuts.chain(spread.cut_leaf.filter(|_| !paired)));
        }
        (inner, spread, !whole)
    } else {
        // A row with one child has nothing to share.
        if let Some(label) = spread.as_ref().and_then(|spread| spread.cut_leaf) {
            report_cut(&ctx, label);
        }
        ui.advance_cursor_after_rect(rect);
        (inner, spread, false)
    };
    if let Some(spread) = &spread {
        found(&ctx, true, id, room, spread.measured());
    }
    // Recorded for a row that fits too, so the real run reads no rooms an earlier run of the pass left.
    let given = spread.as_ref().filter(|_| short).map_or(&[][..], |spread| spread.children.as_slice());
    found(&ctx, true, rooms_id, room, Vec2::new(given.len() as f32, 0.0));
    for (i, SpreadChild { room: given, .. }) in given.iter().enumerate() {
        found(&ctx, true, sub(id, ("room", i)), room, Vec2::new(given.width, if given.caps { 1.0 } else { 0.0 }));
    }
    (inner, natural(&spread))
}

/// What a child shown in flow is, for where it sits in the height of its slot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct InFlow {
    /// Whether the child fills its cell's height in a `Grid` (declares `Sizing::Fill`).
    pub fill: bool,
    /// How far below the child's top the centre of its first line lies: half a control's height, a container's
    /// first child's first line, a `Row` body's line. `None` for a child with no line of its own: a collection whose
    /// rows run along Y, or a container whose first child is one. The child is one line when that centre lies at
    /// half its height (`one_line`).
    pub first: Option<f32>,
    /// `first` is the line of the child's own unwrapped `Row` body, of the control of a labelled control's row, or of
    /// the first control of a container labelled above its body: the child sits on a row's line by it even when it is
    /// more than one line (a nested row with a child of two lines, a check box whose label has a detail line under it,
    /// a control or a field under its label).
    pub line: bool,
}

/// How far a one-line child's first-line centre may lie from half its height: half a pixel at the scales the box runs.
const ONE_LINE_SLACK: f32 = 0.5;

/// Slack for rounding in comparisons of measured widths.
const MEASURE_ROUNDING: f32 = 0.01;

/// The centre of the line of a child `height` tall whose first line's centre lies `first` below its top, when the
/// child is one line: a control, a row of one-line children, a container around one line (a field with its label
/// beside its control). A child of more than one line (a column, a field with a help line below) has its first line
/// above its middle.
fn one_line(first: Option<f32>, height: f32) -> Option<f32> {
    first.filter(|first| (2.0 * first - height).abs() <= ONE_LINE_SLACK)
}

/// The rect a child of measured `size` takes in flow in `ui`: the next cell of the `Grid` or spread `Row` body that
/// encloses it directly, else the next allocation of `ui`'s layout. A direct child of an unwrapped `Row` that is one
/// line sits with its centre on the row's line; a child of more than one line (a column, a field with a help line)
/// sits at the row's top. A direct child of a wrapping `Row` takes the height of its line, at the line's middle when it
/// is one line, else at its top. In a `Grid` cell a child that `fill`s takes the
/// cell's whole height from the cell's top, so the cards of one row share their top and bottom edges; any other child
/// sits at the vertical centre of its cell.
#[doc(hidden)]
pub fn place_in_flow(ui: &mut Ui, size: Vec2) -> Rect {
    let env = Env::of(ui);
    place_in_cell(ui, &env, size, InFlow { fill: false, first: Some(size.y / 2.0), line: false })
}

/// Returns the flow room for child `id` with `sizing`: the next cell of the `Grid` or spread `Row` body that encloses
/// `ui` directly, else the rest of `ui`'s layout. A shrinking row caps the width unless the child has a role's width or
/// fills a finite width that the row gives it.
#[doc(hidden)]
pub fn room_in_flow(ui: &Ui, id: Id, sizing: crate::contract::Sizing) -> Vec2 {
    let env = Env::of(ui);
    let room = flow_room(ui, &env);
    let given = sizing.role_width().is_some() || (sizing.fills_width() && env.gives_width());
    let fills = given && room.x.is_finite();
    let cap = match env.shrink {
        Some(Shrink::Apply(row)) if !fills => shrink_cap(ui.ctx(), row, id).map(|cap| cap.width),
        _ => None,
    };
    Vec2::new(cap.map_or(room.x, |cap| room.x.min(cap)), room.y)
}

/// `place_in_flow` for a child that is `child`. In a measuring run the child reports its line to the row around it
/// and its first line to the container whose header or body it starts. `env` is the env `ui`'s children are placed under.
pub(crate) fn place_in_cell(ui: &mut Ui, env: &Env, size: Vec2, child: InFlow) -> Rect {
    let (line, target) = (env.row_line.filter(|line| line.places), env.first_line);
    let child = InFlow { first: if child.line { child.first } else { one_line(child.first, size.y) }, ..child };
    // A one-line child of a bracketed row sits with its centre on the bracket's middle, between the controls its
    // rows reported before it.
    let bracket = line.filter(|line| env.bracket == Some(line.body)).and_then(|line| {
        let took = pass_state::with::<Brackets, _>(ui.ctx(), |brackets| brackets.0.get(&line.body).copied())?;
        Some((line.body, took.centre().map(|centre| centre - ui.available_rect_before_wrap().top())))
    });
    let centre = bracket.and_then(|(_, centre)| centre).or_else(|| line.and_then(|line| line.centre));
    let above = centre.zip(child.first).map_or(0.0, |(centre, first)| (centre - first).max(0.0));
    // A child of a wrapping row takes the height of its line; a one-line child sits at its middle. A direct child of a
    // memoized view's content takes the height of the line the view goes on (`Scoped::view_line`).
    let wrapped = if line.is_none() {
        wrap_line(ui, env, size, child.first).or(env.view_line.filter(|_| env.flow_body.is_none()).and_then(|line| line.height))
    } else {
        None
    };
    let height = line.and_then(|line| line.height).or(wrapped);
    let slot = Vec2::new(size.x, height.map_or(above + size.y, |height| height.max(above + size.y)));
    let (rect, in_cell) = take_in_flow(ui, env, slot);
    let centers_on_line = one_line(child.first, size.y).is_some();
    let centered = centers_on_line.then_some(crate::runtime::lazy::CenteredChildren { x: egui::Rangef::new(0.0, rect.width()), height: size.y });
    count_view_child(ui, env, rect, above + size.y, (child.fill, centered));
    let end_offset = wrap_took(ui, env, rect);
    let placed = if child.fill && in_cell {
        rect
    } else if child.fill
        && env.flow_body.is_none()
        && let Some(row) = env.view_cell.and_then(|cell| cell.row)
        && (rect.top() - ui.max_rect().top()).abs() <= ONE_LINE_SLACK
        && !ui.is_sizing_pass()
        && !measure::active(ui.ctx())
    {
        // Paint a direct Fill child across the settled row. Its own allocation above still records
        // the measured height so a row can shrink when another cell becomes shorter.
        Rect::from_x_y_ranges(rect.x_range(), row)
    } else {
        let spare = (rect.height() - size.y).max(0.0);
        let (above, below) = match line {
            Some(_) => (above, (rect.height() - above - size.y).max(0.0)),
            None => {
                let top = if wrapped.is_some() { !centers_on_line } else { env.grid_top };
                if top { (0.0, spare) } else { (spare / 2.0, spare / 2.0) }
            }
        };
        Rect::from_min_max(egui::pos2(rect.min.x, rect.min.y + above), egui::pos2(rect.max.x, rect.max.y - below))
    };
    let placed = placed.translate(Vec2::new(end_offset, 0.0));
    if let Some((row, _)) = bracket {
        pass_state::with::<Brackets, _>(ui.ctx(), |brackets| brackets.0.get_mut(&row).map(|took| took.middle = Some(placed)));
    }
    if let Some(line) = line {
        pass_state::with::<RowLines, _>(ui.ctx(), |rows| {
            if let Some(took) = rows.0.get_mut(&line.body) {
                took.add(child.first, size.y);
            }
        });
    }
    if measure::active(ui.ctx())
        && let Some(target) = target
    {
        report_first_line(ui.ctx(), target, child.first.map(|first| placed.min.y + first));
    }
    placed
}

/// Takes `size` in flow in `ui`, whose children are placed under `env`: the next cell of the `Grid` or spread `Row` body
/// that encloses it directly, else the next allocation of `ui`'s layout; the body's flow start closes. Returns the rect
/// taken and whether it is a cell.
pub(crate) fn take_in_flow(ui: &mut Ui, env: &Env, size: Vec2) -> (Rect, bool) {
    close_flow_start(ui.ctx(), env);
    match cell_in(ui, env.grid, size) {
        Some(cell) => (cell, true),
        None => {
            let rect = alloc::space(ui, size);
            (across_view_cell(ui, env, rect), false)
        }
    }
}

/// Moves the flow of `ui` past `rect`, the extent of a memoized view placed in flow under `env` outside a cell of a `Grid`
/// or spread `Row` body; the body's flow start closes. In a wrapping `Row` the view counts on its line as a child `rect`
/// tall with no line of its own, so the line is as tall as the view, as it is as tall as the same content shown without
/// the view (`place_in_cell`). It counts on the line it was placed on (`wrapped_region`): a new one when `rect` lies
/// below the line the flow is on. A memoized view whose content holds this one counts it `own` tall, the height it
/// reports to the layout memory (`lazy::ContentFacts::line_extent`).
pub(crate) fn take_view_in_flow(ui: &mut Ui, env: &Env, rect: Rect, own: f32, centered: Option<crate::runtime::lazy::CenteredChildren>) {
    let starts = rect.top() > ui.cursor().top() + ONE_LINE_SLACK;
    wrap_line_on(ui, env, rect.size(), None, starts);
    close_flow_start(ui.ctx(), env);
    alloc::advance_past(ui, rect);
    count_view_child(ui, env, rect, own, (false, centered));
    wrap_took(ui, env, rect);
}

/// Counts a memoized view `height` tall, whose tallest one-line child is `children` tall, on the line of the unwrapped
/// `Row` body that places it under `env`: the row's line lies at least as low as the view's middle, as for a one-line
/// child shown without the view (`place_in_cell`). A row that holds only such views has a line of its own, by which the
/// row around it places it. A view taller than its one-line children holds a taller block and reports no line.
pub(crate) fn report_view_line(ctx: &egui::Context, env: &Env, height: f32, children: f32) {
    let one_line = (height - children).abs() <= ONE_LINE_SLACK;
    let Some(line) = env.row_line.filter(|line| line.places && one_line) else { return };
    pass_state::with::<RowLines, _>(ctx, |rows| {
        if let Some(took) = rows.0.get_mut(&line.body) {
            took.add(Some(height / 2.0), height);
        }
    });
}

/// `rect`, which a child placed under `env` took in flow in `ui`, across the width of the `Grid` cell a memoized view
/// takes when the child is a direct child of that view's content (`Scoped::view_cell`), from `ui`'s start edge: the
/// rect the same child takes shown in the cell, while the view's extent stays what the child took. Any other rect stays
/// as it is. A content column keeps at least the child's width; fixed and fill columns keep their resolved width.
fn across_view_cell(ui: &Ui, env: &Env, rect: Rect) -> Rect {
    let Some(cell) = env.view_cell.filter(|_| env.flow_body.is_none()) else {
        return rect;
    };
    let width = if cell.content { cell.width.max(rect.width()) } else { cell.width };
    let region = ui.max_rect();
    let x = if ui.layout().prefer_right_to_left() {
        egui::Rangef::new(region.max.x - width, region.max.x)
    } else {
        egui::Rangef::new(region.min.x, region.min.x + width)
    };
    Rect::from_x_y_ranges(x, rect.y_range())
}

/// The cell the next child of measured `size` placed under `env` takes, when the body that places it is a `Grid`;
/// `None` elsewhere. The grid's cursor does not move.
pub(crate) fn next_grid_cell(ctx: &egui::Context, env: &Env, size: Vec2) -> Option<Rect> {
    let grid = env.grid?;
    pass_state::with::<Cursors, _>(ctx, |cursors| match cursors.0.get(&grid)? {
        Cursor::Grid(cursor) => Some(cursor.next_cell(size)),
        Cursor::Spread(_) => None,
    })
}

/// The vertical span of the row of the cell the next child placed under `env` takes, when the body that places it is a
/// `Grid` and a pass measured that row; `None` elsewhere. The grid's cursor does not move.
pub(crate) fn next_grid_row(ctx: &egui::Context, env: &Env) -> Option<egui::Rangef> {
    next_grid_cell(ctx, env, Vec2::ZERO).filter(|cell| cell.height() > 0.0).map(|cell| cell.y_range())
}

/// The width, content sizing, and row of the `Grid` cell the memoized view `id` takes at the extent its last run
/// took (`lazy::last_extent`), at no extent before a run measured it or where its content fills the column; a view that
/// is a direct child of the content of a view in a cell takes that view's (`Scoped::view_cell`). `None` outside a grid.
pub(crate) fn view_cell(ui: &Ui, env: &Env, id: Id) -> Option<ViewCell> {
    if env.grid.is_none() && env.view_cell.is_none() {
        return None;
    }
    let ctx = ui.ctx();
    let mut size = crate::runtime::lazy::last_extent(ctx, id).unwrap_or(Vec2::ZERO);
    let facts = crate::runtime::lazy::content_facts(ctx, id, ui.is_sizing_pass());
    let settled = env.grid.is_some_and(|grid| cells_settled(ctx, grid));
    if facts.fills_cell.is_some() || settled {
        // Content that fills its column takes the column's width and does not widen it (`flow_fill_room`), and no
        // content widens a column that settled: the extent may be of a wider column.
        size.x = 0.0;
    }
    next_grid_cell(ctx, env, size)
        .map(|cell| {
            let fill = facts.single_grid_fill;
            let row = fill.then(|| next_grid_row(ctx, env)).flatten();
            let shares = env.grid.is_some_and(|grid| {
                pass_state::with::<Cursors, _>(ctx, |cursors| matches!(cursors.0.get(&grid), Some(Cursor::Grid(cursor)) if cursor.in_fill_column()))
            });
            ViewCell { view: id, width: cell.width(), content: in_grid_content_column(ctx, env), shares, settled, fill, row }
        })
        .or_else(|| env.view_cell.filter(|_| env.flow_body.is_none()).map(|cell| ViewCell { view: id, fill: false, row: None, ..cell }))
}

/// The line of the wrapping `Row` body placing the children under `env` that the memoized view `id` goes on, at the
/// extent its last run took (`view_wrap_line`); a view that is a direct child of the content of a view on such a line
/// takes that view's line (`Scoped::view_line`). The line's height is set while every direct child of the view's
/// content stayed on the content's first line according to `lazy::content_facts`, which prefers this pass's selected
/// sizing result in a real run. `None` outside a wrapping row.
pub(crate) fn view_line(ui: &Ui, env: &Env, id: Id) -> Option<ViewLine> {
    let inherited = env.view_line.filter(|_| env.flow_body.is_none());
    if inherited.is_none() && (env.flow_body.is_none() || !ui.layout().main_wrap || env.grid.is_some()) {
        return None;
    }
    let width = crate::runtime::lazy::last_extent(ui.ctx(), id).map_or(0.0, |size| size.x);
    let height = if inherited.is_some() { inherited.and_then(|line| line.height) } else { view_wrap_line(ui, env, width) };
    let one_line = crate::runtime::lazy::content_facts(ui.ctx(), id, ui.is_sizing_pass()).one_line;
    Some(ViewLine { height: height.filter(|_| one_line) })
}

/// Opens the count of the direct children of the memoized view `view`'s content, before the content runs.
pub(crate) fn open_view_children(ctx: &egui::Context, view: Id) {
    pass_state::with::<ViewChildren, _>(ctx, |children| children.0.insert(view, Default::default()));
}

/// Closes the count of the direct children of the memoized view `view`'s content, after the content ran, and returns
/// what they did, which the run's measure keeps (`lazy::Measured::content_facts`). `content` is the content's extent on
/// a wrapping row's line, and `stretched` whether its direct children took that line's height.
pub(crate) fn close_view_children(
    ctx: &egui::Context,
    view: Id,
    content: Rect,
    placed_height: Option<f32>,
    stretched: bool,
) -> crate::runtime::lazy::ContentFacts {
    let ViewChildCount { mut facts, height, width, own, counted, .. } =
        pass_state::with::<ViewChildren, _>(ctx, |children| children.0.remove(&view)).unwrap_or_default();
    // A direct egui allocation wider than every child and than what the children need is content that does not fill the
    // column: an ordinary cell.
    facts.fills_cell = facts.fills_cell.filter(|fills| content.width() <= width.max(*fills) + ONE_LINE_SLACK);
    // A direct egui allocation can wrap without placing a tracked child on another line.
    if counted {
        facts.one_line &= placed_height.unwrap_or_else(|| content.height()) <= height + ONE_LINE_SLACK;
        facts.single_grid_fill &= facts.one_line;
    }
    facts.own_height = (counted && stretched && facts.one_line).then_some(own);
    facts.centered = facts.centered.filter(|_| facts.one_line).map(|mut centered| {
        centered.x = egui::Rangef::new(centered.x.min - content.left(), centered.x.max - content.left());
        centered
    });
    facts
}

/// Counts a child placed under `env` whose slot is `rect` in `ui`, `own` tall at its own height, when it is a direct
/// child of the content of a memoized view on a wrapping row's line (`Scoped::view_line`): a child whose slot starts
/// below the content's first line takes the line's height from the view no longer.
fn count_view_child(ui: &Ui, env: &Env, rect: Rect, own: f32, (fill, centered): (bool, Option<crate::runtime::lazy::CenteredChildren>)) {
    let Some(view) = env.memo_child_owner.filter(|_| env.flow_body.is_none()) else { return };
    let cell = env.view_cell.map(|cell| cell.view);
    pass_state::with::<ViewChildren, _>(ui.ctx(), |children| {
        if let Some(count) = children.0.get_mut(&view) {
            count.facts.single_grid_fill = cell == Some(view) && !count.counted && fill;
            if let Some(mut centered) = centered {
                centered.x = egui::Rangef::new(centered.x.min + rect.left(), centered.x.max + rect.left());
                if let Some(previous) = count.facts.centered {
                    centered.x = egui::Rangef::new(centered.x.min.min(previous.x.min), centered.x.max.max(previous.x.max));
                    centered.height = centered.height.max(previous.height);
                }
                count.facts.centered = Some(centered);
            }
            // One child that does not fill the column makes the view an ordinary cell.
            let fills = count.next_fills.take();
            count.facts.fills_cell = if count.counted { count.facts.fills_cell.zip(fills).map(|(before, width)| before.max(width)) } else { fills };
            count.counted = true;
            count.facts.one_line &= rect.top() <= ui.max_rect().top() + ONE_LINE_SLACK;
            count.height = count.height.max(rect.height());
            count.width = count.width.max(rect.width());
            count.own = count.own.max(own.min(rect.height()));
        }
    });
}

/// Leaves the next cell of the `Grid` body that encloses `ui` directly empty: the next child takes the cell after it.
/// A row of a grid whose first column holds a control in some rows (a radio) leaves it empty in the others, so the
/// cells after it stay in their columns. Outside a grid it does nothing.
pub fn empty_cell(ui: &mut Ui) {
    let env = Env::of(ui);
    let grid = env.grid.filter(|body| pass_state::with::<Cursors, _>(ui.ctx(), |cursors| matches!(cursors.0.get(body), Some(Cursor::Grid(_)))));
    if grid.is_some() {
        take_in_flow(ui, &env, Vec2::ZERO);
    }
}

/// Takes the next cell of the `Grid` or spread `Row` body that encloses `ui` directly for a child of `size`, and returns
/// it; `None`, taking nothing, outside such a body. `env` is the env `ui`'s children are placed under.
pub(crate) fn take_cell(ui: &mut Ui, env: &Env, size: Vec2) -> Option<Rect> {
    let cell = cell_in(ui, env.grid, size);
    if cell.is_some() {
        close_flow_start(ui.ctx(), env);
    }
    cell
}

fn cell_in(ui: &mut Ui, grid: Option<Id>, size: Vec2) -> Option<Rect> {
    let (cell, taken) =
        grid.and_then(|body| pass_state::with::<Cursors, _>(ui.ctx(), |cursors| cursors.0.get_mut(&body).map(|cursor| cursor.cell(size))))?;
    alloc::advance_past(ui, taken);
    Some(cell)
}

/// The region the next child shown in flow in `ui` measures and is placed in: that of the next cell of the `Grid` or
/// spread `Row` body that encloses `ui` directly, else the rest of `ui`'s layout. `env` is the env `ui`'s children are
/// placed under, as for every helper here that takes one.
pub(crate) fn flow_region(ui: &Ui, env: &Env) -> Rect {
    let cell = env.grid.and_then(|body| pass_state::with::<Cursors, _>(ui.ctx(), |cursors| cursors.0.get(&body).map(Cursor::region)));
    cell.unwrap_or_else(|| ui.available_rect_before_wrap())
}

/// `room` moved by `offset`, edge by edge: `Rect::translate` adds the width to the left edge, which is NaN for a room
/// open to the left (`alloc::corner_of`).
pub(crate) fn room_moved(room: Rect, offset: Vec2) -> Rect {
    Rect::from_min_max(room.min + offset, room.max + offset)
}

/// Fresh Grid sweeps measure rows at a provisional origin. A lazy cell can still use the heights
/// of earlier rows to decide whether it reaches the scroll viewport.
pub(crate) fn grid_cull_offset(ui: &Ui, env: &Env) -> f32 {
    env.grid.map_or(0.0, |body| {
        pass_state::with::<Cursors, _>(ui.ctx(), |cursors| match cursors.0.get(&body) {
            Some(Cursor::Grid(grid)) => grid.next_cull_offset(),
            _ => 0.0,
        })
    })
}

/// The original Grid track a lazy cell is measuring before the final layout is chosen.
pub(crate) fn grid_width_track(ctx: &egui::Context, env: &Env) -> Option<crate::runtime::lazy::GridWidthTrack> {
    let grid = env.grid?;
    pass_state::with::<Cursors, _>(ctx, |cursors| match cursors.0.get(&grid) {
        Some(Cursor::Grid(cursor)) => {
            cursor.intrinsic_width_cell().map(|(column, columns)| crate::runtime::lazy::GridWidthTrack { grid, column, columns, style: env.key })
        }
        _ => None,
    })
}

/// The width a child placed under `env` takes alone in the `Row` body that places it: the room the row is offered,
/// whatever its earlier children took, unbounded in a body that scrolls along x. `None` outside such a row.
pub(crate) fn row_alone_room(env: &Env) -> Option<f32> {
    env.row_room.map(|room| if env.unbounded.0 { f32::INFINITY } else { room })
}

/// The room a child shown in flow in `ui` measures and sizes in: the room of the next cell of the `Grid` or spread
/// `Row` body that encloses `ui` directly, else the rest of `ui`'s layout.
pub(crate) fn flow_room(ui: &Ui, env: &Env) -> Vec2 {
    let cell = env.grid.and_then(|body| pass_state::with::<Cursors, _>(ui.ctx(), |cursors| cursors.0.get(&body).map(Cursor::room)));
    cell.unwrap_or_else(|| open_room(ui, env))
}

/// The rest of `ui`'s layout (the room offered to the container, less the earlier siblings and gaps; a whole line in a row
/// that wraps); unbounded along the axes of the scrolling body that encloses it, whose region is only as large as egui
/// can make it.
fn open_room(ui: &Ui, env: &Env) -> Vec2 {
    let (x, y) = env.unbounded;
    let mut room = ui.available_size_before_wrap();
    // In a row that wraps, a child that does not fit the rest of the line goes on the next one: its room is a line.
    let layout = ui.layout();
    if layout.main_wrap && layout.is_horizontal() {
        room.x = ui.max_rect().width();
    }
    // A body sized from its content offers its children the width it was offered, and a row body that placed its
    // block behind a lead the width of its band; either less what they took. An offer without a bound stays without
    // one: less an unbounded region it would be NaN.
    if let Some(offered) = env.offered.or(env.row_room) {
        room.x = if offered.is_finite() { room.x + (offered - ui.max_rect().width()) } else { offered };
    }
    Vec2::new(if x { f32::INFINITY } else { room.x }, if y { f32::INFINITY } else { room.y })
}

/// The room a child that fills its width fills in `ui`: `flow_room`, except that in a `Content` column of a `Grid` it
/// is the column's width, so the child never measures as the room and pushes the next column out of it. A direct child of
/// a memoized view in such a column takes the same width.
pub(crate) fn flow_fill_room(ui: &Ui, env: &Env) -> Vec2 {
    let cell = env.grid.and_then(|body| pass_state::with::<Cursors, _>(ui.ctx(), |cursors| cursors.0.get(&body).map(Cursor::fill_room)));
    cell.unwrap_or_else(|| {
        let room = open_room(ui, env);
        view_content_cell(env).map_or(room, |cell| Vec2::new(cell.width, room.y))
    })
}

/// The cell of a `Content` column that a memoized view takes, when the next child placed under `env` is a direct child
/// of the view's content.
fn view_content_cell(env: &Env) -> Option<ViewCell> {
    env.view_cell.filter(|cell| cell.content && env.grid.is_none() && env.flow_body.is_none())
}

/// The cell a memoized view takes in a column `in_grid_sized_column` names, when the next child placed under `env` is a
/// direct child of the view's content.
fn view_sized_cell(env: &Env) -> Option<ViewCell> {
    env.view_cell.filter(|cell| (cell.content || (cell.shares && env.content.0)) && env.grid.is_none() && env.flow_body.is_none())
}

/// The `Grid` body that places the next child under `env` and the column the child goes in, when it is a column
/// `in_grid_sized_column` names.
fn grid_sized_cell(ctx: &egui::Context, env: &Env) -> Option<(Id, usize)> {
    let grid = env.grid?;
    pass_state::with::<Cursors, _>(ctx, |cursors| match cursors.0.get(&grid)? {
        Cursor::Grid(cursor) => (cursor.in_content_column() || (env.content.0 && cursor.in_fill_column())).then(|| (grid, cursor.column())),
        Cursor::Spread(_) => None,
    })
}

/// Whether the next child placed under `env` goes in a `Grid` column whose width comes from the grid's cells: a
/// `Content` or `Even` column, or a `Fill` column of a grid sized from its content. A child that fills such a column
/// measures at its own width before the column has its width. A direct child of a memoized view in such a column goes
/// in it too.
pub(crate) fn in_grid_sized_column(ctx: &egui::Context, env: &Env) -> bool {
    view_sized_cell(env).is_some() || grid_sized_cell(ctx, env).is_some()
}

/// `flow_fill_room` for a leaf that fills: along x in a body that scrolls along x it is what the view shows from the
/// leaf's start, so the leaf fills the view and what is past it scrolls; along y the same in a `Stack` body that
/// scrolls along y, whose children that fill share it.
pub(crate) fn leaf_fill_room(ui: &Ui, env: &Env) -> Vec2 {
    let room = flow_fill_room(ui, env);
    let x = view_room(ui, env, Axis::X).filter(|_| room.x.is_infinite());
    let y = view_room(ui, env, Axis::Y).filter(|_| room.y.is_infinite() && shares_y(env));
    Vec2::new(x.unwrap_or(room.x), y.unwrap_or(room.y))
}

/// Whether the children placed under `env` are the children of a `Stack` body that shares its height among those that
/// fill.
pub(crate) fn shares_y(env: &Env) -> bool {
    env.fill_body.is_some_and(|(_, along)| along == Axis::Y)
}

/// Whether the next child placed under `env` goes in a `Content` column of the `Grid` body that places it: like a
/// content-sized column, a child that fills its width is placed at its measured width there. A direct child of a memoized
/// view in such a column goes in it too.
pub(crate) fn in_grid_content_column(ctx: &egui::Context, env: &Env) -> bool {
    view_content_cell(env).is_some()
        || env.grid.is_some_and(|body| pass_state::with::<Cursors, _>(ctx, |cursors| cursors.0.get(&body).is_some_and(Cursor::in_content_column)))
}

/// Tells the `Grid` body that places the next child under `env` that the child fills its `Content` column and that its
/// content is `width` wide (`GridCursor::fills_next`). A direct child of a memoized view in such a column tells the view,
/// which fills its cell once every such child does (`lazy::ContentFacts::fills_cell`).
pub(crate) fn fills_next_cell(ctx: &egui::Context, env: &Env, width: f32) {
    if let Some(view) = view_content_cell(env).and(env.memo_child_owner) {
        pass_state::with::<ViewChildren, _>(ctx, |children| {
            if let Some(count) = children.0.get_mut(&view) {
                count.next_fills = Some(width);
            }
        });
        return;
    }
    let Some(grid) = env.grid else { return };
    pass_state::with::<Cursors, _>(ctx, |cursors| {
        if let Some(Cursor::Grid(cursor)) = cursors.0.get_mut(&grid) {
            cursor.fills_next(width);
        }
    });
}

/// The active cell sweeps by grid id.
#[derive(Default)]
pub(crate) struct HeldCells(IdMap<HeldSweep>);

/// One measuring sweep of a `Grid`'s cells.
#[derive(Default)]
struct HeldSweep {
    /// Whether the columns are at the widths they settled on, so a collection, or a container that holds one, measures
    /// across its column.
    settled: bool,
    /// The widths collections, and containers that hold one, measure at in each column.
    widths: Vec<egui::Rangef>,
}

/// Runs a cell sweep and returns the range of collection widths in each column.
fn holding_cells<T>(ctx: &egui::Context, grid: Id, settled: bool, sweep: impl FnOnce() -> T) -> (T, Vec<egui::Rangef>) {
    pass_state::with::<HeldCells, _>(ctx, |held| held.0.insert(grid, HeldSweep { settled, widths: Vec::new() }));
    let swept = sweep();
    let held = pass_state::with::<HeldCells, _>(ctx, |held| held.0.remove(&grid)).unwrap_or_default();
    (swept, held.widths)
}

/// Whether the sweep under way of the grid `grid` has its columns at the widths they settled on.
fn cells_settled(ctx: &egui::Context, grid: Id) -> bool {
    pass_state::with::<HeldCells, _>(ctx, |held| held.0.get(&grid).is_some_and(|sweep| sweep.settled))
}

/// The width of the cell the next child placed under `env` takes in a column `in_grid_sized_column` names. A direct
/// child of a memoized view in such a column takes the width of the view's cell.
fn sized_cell_width(ui: &Ui, env: &Env) -> f32 {
    view_sized_cell(env).map_or_else(|| flow_fill_room(ui, env).x, |cell| cell.width)
}

/// The width the next child placed under `env` shows across when it fills a column `in_grid_sized_column` names, in the
/// measuring sweep that has the columns at the widths they settled on; `None` in any other sweep and place.
pub(crate) fn settled_cell_width(ui: &Ui, env: &Env) -> Option<f32> {
    let settled = match view_sized_cell(env) {
        Some(cell) => cell.settled,
        None => grid_sized_cell(ui.ctx(), env).is_some_and(|(grid, _)| cells_settled(ui.ctx(), grid)),
    };
    settled.then(|| sized_cell_width(ui, env)).filter(|width| width.is_finite())
}

/// Reports that the collection `id`, which fills the next cell under `env` in a column `in_grid_sized_column` names,
/// laid its rows out `width` wide in a measuring run, and records that width for the real run (`held_cell_width`).
pub(crate) fn report_held_cell(ctx: &egui::Context, env: &Env, id: Id, width: f32) {
    keep_cell_width(ctx, id, Some(width));
    report_view_held_cell(ctx, env, egui::Rangef::new(width, width));
}

/// Records for the real run whether `id` measured across its grid column (`held_cell_width`): `width` is the width it
/// measured at, `None` for a container that keeps the width it asks for.
pub(crate) fn keep_cell_width(ctx: &egui::Context, id: Id, width: Option<f32>) {
    // Writing nothing would leave the record of an earlier run of the pass. A width below zero stands for `None`, as a
    // collection can measure no width.
    layout_memory::emit_width(ctx, sub(id, "held cell"), width.unwrap_or(-1.0));
}

/// Whether the measuring run under way is a child's own, in the real run of the bodies around it: no measuring run
/// encloses it and no `Grid` is sweeping its cells.
pub(crate) fn measures_in_real_run(ctx: &egui::Context) -> bool {
    measure::outermost(ctx) && pass_state::with::<HeldCells, _>(ctx, |held| held.0.is_empty())
}

/// The width of the grid column that `id` lays its content out across in a real run, when its measure did
/// (`keep_cell_width`), after the width it measured at. The measuring run a container starts from its real run takes
/// the same widths.
pub(crate) fn held_cell_width(ui: &Ui, env: &Env, id: Id) -> Option<(f32, f32)> {
    if (ui.is_sizing_pass() || measure::active(ui.ctx())) && !measures_in_real_run(ui.ctx()) {
        return None;
    }
    layout_memory::width(ui.ctx(), sub(id, "held cell")).filter(|width| *width >= 0.0).map(|width| (width, sized_cell_width(ui, env)))
}

/// Whether the body `id` holds a collection that fills its width, at any depth, as its measuring run of this pass or a
/// kept transcript found (`report_view_held_cell`).
pub(crate) fn holds_collection(ctx: &egui::Context, id: Id) -> bool {
    layout_memory::width(ctx, sub(id, "holds collection")).is_some()
}

/// Whether a container in the body `id` measured its collection narrower than itself, or a header,
/// footer or end region of the body's container holds a collection, which can be narrower than the container.
pub(crate) fn holds_narrow_collection(ctx: &egui::Context, id: Id) -> bool {
    layout_memory::width(ctx, sub(id, "holds narrow collection")).is_some()
}

/// Reports a collection that fills its width, or a container that holds one, in the next place under `env`. A memoized
/// view passes the report on, and the body around records it in a measuring run (`holds_collection`). A `Grid` that
/// takes the width of the column from its cells learns the `widths` the child measured at; `Rangef::NOTHING` reports
/// none. A minimum of negative infinity marks a collection narrower than its container.
pub(crate) fn report_view_held_cell(ctx: &egui::Context, env: &Env, widths: egui::Rangef) {
    if let Some(view) = env.memo_child_owner.filter(|_| env.grid.is_none() && env.flow_body.is_none()) {
        pass_state::with::<ViewChildren, _>(ctx, |children| {
            if let Some(count) = children.0.get_mut(&view) {
                count.facts.held_widths = Some(count.facts.held_widths.map_or(widths, |held| held.union(widths)));
            }
        });
        return;
    }
    if let Some(body) = env.flow_body.or(env.region_of).filter(|_| measure::active(ctx)) {
        layout_memory::emit_width(ctx, sub(body, "holds collection"), 1.0);
        // A `Stack` body sweeps its children again across the widest of them. A header, footer or end region does not, so
        // a collection there can be narrower than its region, also where the region is as wide as the container.
        if widths.min == f32::NEG_INFINITY || env.flow_body.is_none() {
            layout_memory::emit_width(ctx, sub(body, "holds narrow collection"), 1.0);
        }
    }
    let Some((grid, column)) = grid_sized_cell(ctx, env) else { return };
    let was = pass_state::with::<HeldCells, _>(ctx, |held| {
        let sweep = held.0.get_mut(&grid)?;
        if sweep.widths.len() <= column {
            sweep.widths.resize(column + 1, egui::Rangef::NOTHING);
        }
        let was = sweep.widths[column];
        sweep.widths[column] = was.union(widths);
        Some(was)
    });
    // A measuring run that is taken back (`layout_memory::draft`) told the sweep of a width nothing shows at.
    if let Some(was) = was.filter(|_| layout_memory::drafting(ctx)) {
        let undo = move |ctx: &egui::Context| {
            pass_state::with::<HeldCells, _>(ctx, |held| {
                if let Some(width) = held.0.get_mut(&grid).and_then(|sweep| sweep.widths.get_mut(column)) {
                    *width = was;
                }
            });
        };
        layout_memory::note_undo(ctx, Box::new(undo));
    }
}

/// Whether one of the `widths` that collections measured at differs from the `width` of their column. A fraction of a
/// point can put one more item on a line, so only rounding is left out.
pub(crate) fn width_differs(widths: egui::Rangef, width: f32) -> bool {
    widths.min < width - MEASURE_ROUNDING || widths.max > width + MEASURE_ROUNDING
}

/// Whether any collection, or container that holds one, measures at a different width than its settled column. A column
/// sized from its cells settles on what they `took` and at least on its `least`, and any other on its width in
/// `settled`.
fn held_widths_differ(columns: &[ColumnWidth], least: &[f32], (took, settled): (&[f32], &[f32]), held: &[egui::Rangef]) -> bool {
    columns.iter().zip(took).zip(held).enumerate().any(|(i, ((kind, took), held))| {
        if kind.from_cells() {
            return width_differs(*held, took.max(least.get(i).copied().unwrap_or(0.0)));
        }
        let width = settled.get(i).copied().unwrap_or(*took);
        width.is_finite() && width_differs(*held, width)
    })
}

/// The cell the next child placed under `env` takes, when the body that places it is a `Grid`: the grid's body, the
/// cell's column and whether the column is a `Content` one.
pub(crate) fn grid_cell(ctx: &egui::Context, env: &Env) -> Option<(Id, usize, bool)> {
    let grid = env.grid?;
    pass_state::with::<Cursors, _>(ctx, |cursors| {
        let cursor = cursors.0.get(&grid)?;
        Some((grid, cursor.grid_column()?, cursor.in_content_column()))
    })
}

/// The child last placed under `env` ran past its cell of the `Grid` body that placed it: `content` is the cell's rect
/// widened to where the child's content ends. Returns whether the grid counts it (`GridCursor::overhang`), so the `Ui` the
/// child was placed in must not; false outside a grid. A direct child of a memoized view's content counts there at
/// `content`, so the view tells it from an ordinary egui allocation (`close_view_children`).
pub(crate) fn report_overhang(ctx: &egui::Context, env: &Env, content: Rect) -> bool {
    if let Some(view) = env.memo_child_owner.filter(|_| env.flow_body.is_none() && env.grid.is_none()) {
        pass_state::with::<ViewChildren, _>(ctx, |children| {
            if let Some(count) = children.0.get_mut(&view) {
                count.width = count.width.max(content.width());
            }
        });
    }
    env.grid.is_some_and(|grid| {
        pass_state::with::<Cursors, _>(ctx, |cursors| match cursors.0.get_mut(&grid) {
            Some(Cursor::Grid(cursor)) => cursor.overhang(content),
            _ => false,
        })
    })
}

/// What the children of each `Stack` or `Row` body asked for past their room in the body's sweep under way, by body id.
/// A body none of whose children asked for more has no entry.
#[derive(Default)]
pub(crate) struct AskedWidths(IdMap<AskedWidth>);

/// How much wider than it is the body `id`, laid out as `layout`, would be with each child at the width it asked for in
/// the measuring sweep that just ended: the most one child of a column or a wrapping row asked for, or what the children
/// of an unwrapped row asked for together.
pub(crate) fn take_asked_width(ctx: &egui::Context, id: Id, layout: &BodyLayout) -> f32 {
    let asked = pass_state::with::<AskedWidths, _>(ctx, |bodies| bodies.0.remove(&id)).unwrap_or_default();
    match layout {
        BodyLayout::Row { wrap: false, .. } | BodyLayout::TopRow => asked.past_in_row,
        _ => asked.past,
    }
}

/// Reports what the child just placed under `env` asked for past its room. A grid counts the full width when checking
/// whether its columns fit (`GridCursor::asks`). A `Stack` or `Row` body keeps what the child asked for past the width
/// it took, for its container's own request (`take_asked_width`), and a memoized view the requests of its direct
/// children. Ignores a request that is not finite or not above zero.
pub(crate) fn report_asked_width(ctx: &egui::Context, env: &Env, asked: AskedWidth) {
    if !asked.asks() {
        return;
    }
    if let Some(grid) = env.grid {
        let counted = pass_state::with::<Cursors, _>(ctx, |cursors| match cursors.0.get_mut(&grid) {
            Some(Cursor::Grid(cursor)) => {
                cursor.asks(asked.whole);
                true
            }
            _ => false,
        });
        if counted {
            return;
        }
    }
    if let Some(body) = env.flow_body {
        if asked.past_in_row > 0.0 && measure::active(ctx) {
            pass_state::with::<AskedWidths, _>(ctx, |bodies| bodies.0.entry(body).or_default().join(asked));
        }
    } else if let Some(view) = env.memo_child_owner {
        pass_state::with::<ViewChildren, _>(ctx, |children| {
            if let Some(count) = children.0.get_mut(&view) {
                count.facts.asked_width.join(asked);
            }
        });
    }
}

fn column_id(grid: Id, index: usize) -> Id {
    sub(grid, ("column", index))
}

fn row_id(grid: Id, index: usize) -> Id {
    sub(grid, ("row", index))
}

fn least_id(grid: Id, index: usize) -> Id {
    sub(grid, ("least", index))
}

/// What the grid measured in this pass's measuring run.
fn measured_tracks(ctx: &egui::Context, sizing: bool, grid: Id, columns: usize) -> GridMeasure {
    let rows = this_pass(ctx, sizing, sub(grid, "rows")).map_or(0, |count| count.x as usize);
    let least: Vec<f32> = (0..columns).map_while(|i| this_pass(ctx, sizing, least_id(grid, i)).map(|size| size.x)).collect();
    GridMeasure::new(
        (0..columns).map(|i| this_pass(ctx, sizing, column_id(grid, i)).map_or(0.0, |size| size.x)).collect(),
        (0..rows).map(|i| this_pass(ctx, sizing, row_id(grid, i)).map_or(0.0, |size| size.y)).collect(),
    )
    .with_least(least)
}

/// The one column a grid lays its cells in, one under another, when its columns do not fit beside each other.
const STACKED: &[ColumnWidth] = &[ColumnWidth::fill(1.0)];

/// Runs `body`, the cells of the `Grid` body `id` over `columns`, in `ui`. Each column is a column group
/// (`ColumnGroup::grid`): the labels beside the controls of one column share a width.
///
/// A `GridFit::Fixed` grid finds its cells' own widths in a probe with unbounded room. The probe runs again when its
/// column groups have to settle. Its placement sweep runs once and overflows the room only when the columns need
/// more width.
///
/// With any other fit, a measuring run sweeps the cells once, each `Content` column in the room the others leave at
/// their least (`GridCursor::each_alone`). When the columns do not fit beside each other (`GridCursor::short`), it
/// sweeps them again as a probe, every leaf at its least and no column bounded, and then once more:
/// each column keeps at least its least, a `Content` column measuring in the room the others leave at theirs. When
/// the leasts do not fit beside each other, that last sweep lays the cells out one under another across the room
/// instead, so no column is cut. Under a body sized from its content, a grid whose width shared by weight would lay
/// a fill column out narrower than its cells took (`squeezes`) sweeps the probe and the last sweep as a short grid
/// does, so the real run keeps each column at its least. When the first sweep of a grid that is not short, or the
/// last sweep, leaves a fill, content, or even column less room than a cell of it took (`GridCursor::narrows`), the
/// cells sweep again at the settled widths, as they do when a collection measures at a different width from its
/// column. Each sweep but the least-width probe repeats when its column groups need to settle (`settle_groups`).
///
/// The rows take their heights from the kept sweep. The real run places the cells from the widths, leasts and layout
/// the measuring run recorded.
#[inline(never)]
fn run_grid<R>(
    ui: &mut Ui,
    env: &Env,
    id: Id,
    (columns, fit, cells): (&[ColumnWidth], GridFit, CellAlign),
    gap: Vec2,
    mut body: impl FnMut(&mut Ui) -> R,
) -> R {
    let ctx = ui.ctx().clone();
    let rtl = env.direction.is_rtl();
    let layout = child::column_layout(rtl);
    // The grid knows the control height of its scope: `Controls` and `Toggle` columns become fixed widths from it, as
    // a table's columns do. Columns with neither are used as given.
    let resolved: Cow<[ColumnWidth]> = if columns.iter().any(|width| matches!(width, ColumnWidth::Controls(_) | ColumnWidth::Toggle)) {
        let control = env.control(env.size);
        Cow::Owned(
            (columns.iter())
                .map(
                    |&width| {
                        if width == ColumnWidth::Toggle { ColumnWidth::Fixed(control.height + control.gap) } else { width.in_unit(control.height) }
                    },
                )
                .collect(),
        )
    } else {
        Cow::Borrowed(columns)
    };
    let columns = &resolved[..];
    // One sweep of the cells in `ui` over `columns`, with the cursor `make` given the flow of `ui`'s layout and the
    // column groups opened at `seed`; returns what the cursor measured, and from a measuring sweep the groups' widths
    // when they have to settle (`ColumnGroup::grid`).
    let mut sweep = |ui: &mut Ui, scoped: &Env, seed: Option<Vec<Columns>>, columns: &[ColumnWidth], make: &dyn Fn(Flow) -> GridCursor| {
        let top = ui.available_rect_before_wrap().top();
        let cursor = make(Flow::new(ui.available_rect_before_wrap(), rtl));
        let count = columns.len();
        pass_state::with::<Cursors, _>(&ctx, |cursors| cursors.0.insert(id, Cursor::Grid(Box::new(cursor))));
        let installed = Env::install_for(
            ui,
            scoped.derive_local(|scoped| {
                scoped.grid = Some(id);
                scoped.grid_top = cells == CellAlign::Top;
                scoped.flow_body = Some(id);
            }),
        );
        let (inner, unsettled) = ColumnGroup::grid(ui, id, count, seed, &mut body);
        Env::restore(&ctx, installed);
        let cursor = match pass_state::with::<Cursors, _>(&ctx, |cursors| cursors.0.remove(&id)) {
            Some(Cursor::Grid(cursor)) => Some(*cursor),
            _ => None,
        };
        let short = cursor.as_ref().is_some_and(GridCursor::short);
        // The cells of a sweep that sizes the grid took no width of `ui`: they count by where the real run ends them.
        if let Some(end) = cursor.as_ref().and_then(GridCursor::settled_end) {
            ui.expand_to_include_x(end);
        }
        let measured = cursor.map(|cursor| cursor.measured().clone()).unwrap_or_default();
        // Cells place from last pass's rows, so a measuring run's rows all start at the top: the grid reaches as far
        // down as the rows this pass measured, whichever pass it is.
        let rows = measured.rows.iter().sum::<f32>() + gap.y * measured.rows.len().saturating_sub(1) as f32;
        alloc::reach_down_to(ui, top + rows);
        (inner, measured, short, unsettled)
    };
    if !measure::active(&ctx) {
        let stacked = this_pass(&ctx, false, sub(id, "stacked")).is_some_and(|stacked| stacked.x > 0.0);
        let columns = if stacked { STACKED } else { columns };
        let last = measured_tracks(&ctx, false, id, columns.len());
        // A fixed grid lays its cells out over a room at least as wide as its columns, whatever room it was given.
        let at = (fit == GridFit::Fixed).then(|| fixed_room(ui, &last.columns, gap.x, rtl));
        return child::block(ui, at, layout, |ui| sweep(ui, env, None, columns, &|flow| GridCursor::new(flow, columns, gap, &last)).0).0;
    }
    // A fixed grid's columns are its cells' own widths, never their leasts, also inside a parent's probe for its least:
    // a probe in unbounded room finds them, settled across the cells' column groups, and the grid lays its cells out
    // over a room at least that wide, so it neither stacks nor squeezes them and its least width is its width. The room
    // then clips or scrolls it.
    if fit == GridFit::Fixed {
        let natural = env.derive_local(|scoped| {
            scoped.unbounded.0 = true;
            scoped.least = false;
        });
        let mut probe = |ui: &mut Ui, seed: Option<Vec<Columns>>| {
            crate::contract::keeping_ids(&ctx, || {
                let found = layout_memory::probing(&ctx, || {
                    let mut probe = laid_out_child(ui, layout);
                    let (_, measured, _, unsettled) = sweep(&mut probe, &natural, seed, columns, &|flow| GridCursor::unbounded(flow, columns, gap));
                    (measured.columns, unsettled)
                });
                (found, true)
            })
        };
        let (mut widths, settled) = probe(ui, None);
        if let Some(seed) = settled.clone() {
            widths = probe(ui, Some(seed)).0;
        }
        let at = fixed_room(ui, &widths, gap.x, rtl);
        let own = env.derive_local(|scoped| scoped.least = false);
        let last = GridMeasure::default().with_least(widths.clone());
        let ((inner, measured, ..), _) = holding_cells(&ctx, id, true, || {
            child::block(ui, Some(at), layout, |ui| sweep(ui, &own, settled, columns, &|flow| GridCursor::new(flow, columns, gap, &last))).0
        });
        let room = ui.available_rect_before_wrap().size();
        for (i, width) in measured.columns.iter().enumerate() {
            found(&ctx, true, column_id(id, i), room, Vec2::new(*width, 0.0));
        }
        for (i, width) in widths.iter().enumerate() {
            found(&ctx, true, least_id(id, i), room, Vec2::new(*width, 0.0));
        }
        for (i, height) in measured.rows.iter().enumerate() {
            found(&ctx, true, row_id(id, i), room, Vec2::new(0.0, *height));
        }
        found(&ctx, true, sub(id, "rows"), room, Vec2::new(measured.rows.len() as f32, 0.0));
        found(&ctx, true, sub(id, "stacked"), room, Vec2::ZERO);
        return inner;
    }
    // A measuring run under a body sized from its content gives each fill column the width its cells take, as a
    // content column: the room it would share is not the body's to claim.
    let content_run = env.content.0;
    let cursor = |columns: &[ColumnWidth], last: &GridMeasure, flow: Flow| match content_run {
        true => GridCursor::sized_by_content(flow, columns, gap, last),
        false => GridCursor::new(flow, columns, gap, last),
    };
    // Where the real run lays the cells out and what places them there, when it leaves a column less room than its cells
    // took at `measured`, or gives a collection a different width (`held_widths_differ`). A body sized from
    // its content is as wide as the columns, or as what it holds outside its cells where that is wider (`took` is the
    // width the sweep reached), at least the width its container shows it at (`Scoped::shown_least`) and at most its
    // room. Any other body has its room. Cells under one another (`stacked`) take that whole width, so only the width
    // of a collection counts there. An enclosing probe reads widths alone.
    let room = ui.available_rect_before_wrap();
    let resized = |(columns, stacked): (&[ColumnWidth], bool), least: &[f32], (size, held): (&GridMeasure, &[egui::Rangef]), took: f32| {
        if env.least {
            return None;
        }
        let width = if content_run {
            let minimum = |i: usize| least.get(i).copied().unwrap_or_else(|| columns[i].least());
            let tracks = tracks_width(columns, &size.columns, gap.x, minimum);
            tracks.max(took).max(env.shown_least.unwrap_or(0.0)).min(room.width())
        } else {
            room.width()
        };
        let at = from_start(room, width, rtl);
        let placed = GridMeasure::new(size.columns.clone(), Vec::new()).with_least(least.to_vec());
        let next = GridCursor::new(Flow::new(at, rtl), columns, gap, &placed);
        let again = (!stacked && next.narrows(&size.columns)) || held_widths_differ(columns, least, (&size.columns, next.widths()), held);
        again.then_some((at, placed))
    };
    let none = GridMeasure::default();
    // The first sweep, each column alone. It is taken back when another sweep replaces it, so no cell of that sweep
    // takes a record this one left.
    let (inner, measured, rect, short, again) = settle_groups(|seed, retry| {
        let ((swept, unsettled), _) = crate::contract::draft(
            &ctx,
            || {
                let mut first = laid_out_child(ui, layout);
                let ((inner, measured, short, unsettled), held) = holding_cells(&ctx, id, false, || {
                    sweep(&mut first, env, seed, columns, &|flow| cursor(columns, &none, flow).each_alone().settling())
                });
                let rect = first.min_rect();
                // Under a body sized from its content, a grid whose width shared by weight would lay a fill column out
                // narrower than its cells took asks its columns for their least as a short grid does, unless every leaf
                // already measures at its least inside an enclosing probe.
                let short = short || (content_run && !env.least && craft_behavior::grid::squeezes(columns, &measured.columns));
                let again = if short { None } else { resized((columns, false), &[], (&measured, &held), rect.width()) };
                ((inner, measured, rect, short, again), unsettled)
            },
            |((.., short, again), unsettled)| !short && again.is_none() && (retry || unsettled.is_none()),
        );
        (swept, unsettled)
    });
    let record = |measured: &GridMeasure, least: &[f32], stacked: bool, room: Vec2| {
        for (i, width) in measured.columns.iter().enumerate() {
            found(&ctx, true, column_id(id, i), room, Vec2::new(*width, 0.0));
        }
        for (i, width) in least.iter().enumerate() {
            found(&ctx, true, least_id(id, i), room, Vec2::new(*width, 0.0));
        }
        for (i, height) in measured.rows.iter().enumerate() {
            found(&ctx, true, row_id(id, i), room, Vec2::new(0.0, *height));
        }
        found(&ctx, true, sub(id, "rows"), room, Vec2::new(measured.rows.len() as f32, 0.0));
        found(&ctx, true, sub(id, "stacked"), room, Vec2::new(f32::from(u8::from(stacked)), 0.0));
    };
    if !short && again.is_none() {
        // The first rows were placed before a later row widened a column, so the cells of this sweep reach less far
        // than the columns they are placed in: the grid takes its columns' widths, or its last column is cut. A fixed
        // column is as wide as the app made it (`rect` holds what runs past it), and any other no narrower than the
        // app's least for it.
        let width = tracks_width(columns, &measured.columns, gap.x, |i| columns[i].least());
        let mut rect = rect;
        match rtl {
            true => rect.min.x = rect.min.x.min(rect.max.x - width),
            false => rect.max.x = rect.max.x.max(rect.min.x + width),
        }
        ui.advance_cursor_after_rect(rect);
        record(&measured, &[], false, ui.available_rect_before_wrap().size());
        return inner;
    }
    let (columns, least, stacked, (mut inner, mut measured, mut rect, again)) = if short {
        #[cfg(feature = "testing")]
        measure::count_least(&ctx, id);
        let probe = env.derive_local(|scoped| {
            scoped.unbounded.0 = true;
            scoped.least = true;
        });
        let least = crate::contract::keeping_ids(&ctx, || {
            let least = layout_memory::probing(&ctx, || {
                let mut least = laid_out_child(ui, layout);
                sweep(&mut least, &probe, None, columns, &|flow| GridCursor::unbounded(flow, columns, gap).with_cull_rows(&measured.rows)).1.columns
            });
            (least, true)
        });
        // A fixed column is as wide as the app made it, whatever its cells take, a column that gives way goes down to
        // the app's least for it, and any other column keeps its cells' least and the app's.
        let least: Vec<f32> = (columns.iter().enumerate())
            .map(|(i, kind)| match kind {
                ColumnWidth::Fixed(width) => *width,
                kind if kind.gives_way() => kind.least(),
                kind => least.get(i).copied().unwrap_or(0.0).max(kind.least()),
            })
            .collect();
        let gaps = gap.x * columns.len().saturating_sub(1) as f32;
        let stacked = least.iter().sum::<f32>() + gaps > room.width() + 0.5;
        let (columns, last) = match stacked {
            true => (STACKED, GridMeasure::default()),
            false => (columns, GridMeasure::default().with_least(least)),
        };
        let swept = settle_groups(|seed, retry| {
            let ((swept, unsettled), _) = crate::contract::draft(
                &ctx,
                || {
                    let mut child = laid_out_child(ui, layout);
                    let ((inner, measured, _, unsettled), held) =
                        holding_cells(&ctx, id, false, || sweep(&mut child, env, seed, columns, &|flow| cursor(columns, &last, flow).settling()));
                    let rect = child.min_rect();
                    let again = resized((columns, stacked), &last.least, (&measured, &held), rect.width());
                    ((inner, measured, rect, again), unsettled)
                },
                |((.., again), unsettled)| again.is_none() && (retry || unsettled.is_none()),
            );
            (swept, unsettled)
        });
        (columns, last.least, stacked, swept)
    } else {
        (columns, Vec::new(), false, (inner, measured, rect, again))
    };
    if let Some((at, placed)) = again {
        let (swept, rows, reach) = settle_groups(|seed, retry| {
            let ((swept, unsettled), _) = crate::contract::draft(
                &ctx,
                || {
                    let mut child = alloc::child(ui, egui::UiBuilder::new().layout(layout).max_rect(at));
                    let ((inner, measured, _, unsettled), _) = holding_cells(&ctx, id, true, || {
                        sweep(&mut child, env, seed, columns, &|flow| GridCursor::new(flow, columns, gap, &placed).settling())
                    });
                    // The body takes the width these heights were measured at.
                    if content_run {
                        child.expand_to_include_x(if rtl { at.left() } else { at.right() });
                    }
                    ((inner, measured.rows, child.min_rect()), unsettled)
                },
                |(_, unsettled)| retry || unsettled.is_none(),
            );
            (swept, unsettled)
        });
        (inner, rect) = (swept, reach);
        // The real run shares the room out from the widths that gave these heights.
        measured = GridMeasure::new(placed.columns, rows);
    }
    ui.advance_cursor_after_rect(rect);
    record(&measured, &least, stacked, ui.available_rect_before_wrap().size());
    inner
}

/// Runs `sweep` with fresh column groups. If a cell read a column narrower than its group settled on, `sweep` returns
/// the groups' widths alongside its result. Runs `sweep` once more with those widths and returns its result. The
/// caller's draft can still take back that retry.
fn settle_groups<T>(mut sweep: impl FnMut(Option<Vec<Columns>>, bool) -> (T, Option<Vec<Columns>>)) -> T {
    let (swept, unsettled) = sweep(None, false);
    let Some(widths) = unsettled else { return swept };
    sweep(Some(widths), true).0
}

/// The room a fixed grid of columns `widths` lays its cells out over in `ui`: the room `ui` offers, widened to the
/// columns and the gaps between them at the reading start.
fn fixed_room(ui: &Ui, widths: &[f32], gap: f32, rtl: bool) -> Rect {
    let room = ui.available_rect_before_wrap();
    let width = room.width().max(widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32);
    from_start(room, width, rtl)
}

/// The width of `columns`, whose cells took `took`, and the gaps between them: a fixed column is as wide as the app made
/// it, and any other no narrower than its `least`.
fn tracks_width(columns: &[ColumnWidth], took: &[f32], gap: f32, least: impl Fn(usize) -> f32) -> f32 {
    let tracks = took.iter().zip(columns).enumerate().map(|(i, (took, kind))| match kind {
        ColumnWidth::Fixed(width) => *width,
        _ => took.max(least(i)),
    });
    tracks.sum::<f32>() + gap * took.len().saturating_sub(1) as f32
}

/// `room` made `width` wide at the reading start.
fn from_start(room: Rect, width: f32, rtl: bool) -> Rect {
    if rtl {
        Rect::from_min_max(egui::pos2(room.max.x - width, room.min.y), room.max)
    } else {
        Rect::from_min_size(room.min, Vec2::new(width, room.height()))
    }
}

/// What this pass's measuring run found under `id`. A measuring run itself reads nothing.
fn this_pass(ctx: &egui::Context, sizing: bool, id: Id) -> Option<Vec2> {
    if sizing { None } else { layout_memory::measured(ctx, id).map(|found| found.took) }
}

/// The line of the unwrapped `Row` body `id` in this pass's measuring run, with the line it shares already in it: how
/// far below its top the line's centre lies, and the row's height once its children sit on it. A line measured while
/// the row shared another line (a row centred in another height) is not this pass's.
fn row_line(ctx: &egui::Context, sizing: bool, id: Id, shared: Option<f32>) -> Option<(f32, f32)> {
    let found = if sizing { None } else { layout_memory::measured(ctx, sub(id, "line")) }?;
    let same = (found.room.y - shared.unwrap_or(0.0)).abs() <= ONE_LINE_SLACK;
    Some((found.took.x, found.took.y)).filter(|(_, height)| same && *height > 0.0)
}

/// The line the members of the unwrapped `Row` body `body` sit on in this pass's measuring run, with the line it shares
/// with its container's regions already in it: what the container's end region sets its children on, so the end
/// content meets the members' line as the members meet each other. `None` for any other body.
pub(crate) fn members_line(ctx: &egui::Context, body: Id) -> Option<RowLine> {
    layout_memory::measured(ctx, sub(body, "line")).map(|found| found.took).filter(|took| took.y > 0.0).map(|took| RowLine {
        body,
        centre: Some(took.x),
        height: Some(took.y),
        settled: true,
        places: true,
    })
}

/// The line a row's children `took` give it, as (centre, height): `None` when they took no height. A row whose
/// children are all blocks (none of one line) has no centre of its own; with a line `shared` with its container it
/// centres on that line's middle, so the line it shares adds nothing to its height.
fn own_line(took: LineTook, shared: Option<f32>) -> Option<(f32, f32)> {
    let centre = took.centre.or_else(|| shared.map(|shared| shared / 2.0)).unwrap_or(0.0);
    (took.height() > 0.0).then(|| (centre, took.height()))
}

/// The line the unwrapped `Row` body `body` sets its children on: its own (`centre`, `height`), or the line `shared`
/// high it shares with its container's inline header or end region, centred, when that centre is lower. Only its own
/// line, which this pass's measuring run recorded, is settled.
fn on_line(body: Id, own: Option<(f32, f32)>, shared: Option<f32>) -> RowLine {
    let (centre, height) = match (own, shared) {
        (Some((centre, height)), Some(shared)) => {
            let line = centre.max(shared / 2.0);
            (Some(line), Some((height + line - centre).max(shared)))
        }
        (Some((centre, height)), None) => (Some(centre), Some(height)),
        (None, Some(shared)) => (Some(shared / 2.0), Some(shared)),
        (None, None) => (None, None),
    };
    RowLine { body, centre, height, settled: own.is_some(), places: true }
}

/// Starts a sweep of a body's children in a measuring run: the body's first-line `target` and, for the unwrapped
/// `Row` body `row`, its line start afresh, `least` high at least (`ContainerProps::least_height`).
fn open_sweep(ctx: &egui::Context, target: Option<Id>, row: Option<Id>, least: f32) {
    if let Some(target) = target {
        open_first_lines(ctx, &[target]);
    }
    if let Some(row) = row {
        // The least height counts as a child of more than one line that high.
        let mut took = LineTook::default();
        took.add(None, least.max(0.0));
        pass_state::with::<RowLines, _>(ctx, |rows| rows.0.insert(row, took));
    }
}

/// Records the line of the unwrapped `Row` body `id` from what its children took in `ui`, the block they ran in,
/// with the line `shared` it shares with its container's regions; a real run records nothing. The last sweep of a
/// measuring run gives the line. The block takes the row's height once its children sit on the line, and the row
/// reports its line to `target`, the container its body reports a first line to.
fn record_line(ui: &mut Ui, sizing: bool, id: Id, shared: Option<f32>, target: Option<Id>) {
    if !sizing {
        return;
    }
    let ctx = ui.ctx().clone();
    let took = pass_state::with::<RowLines, _>(&ctx, |rows| rows.0.remove(&id)).unwrap_or_default();
    let own = own_line(took, shared);
    let line = on_line(id, own, shared);
    // What a child took without reporting its line still counts toward the row's height.
    let height = line.height.unwrap_or(0.0).max(ui.min_rect().height());
    let centre = line.centre.unwrap_or(0.0);
    // The record keeps the line it shared, which `row_line` matches.
    found(&ctx, sizing, sub(id, "line"), Vec2::new(0.0, shared.unwrap_or(0.0)), if height > 0.0 { Vec2::new(centre, height) } else { Vec2::ZERO });
    found(&ctx, sizing, sub(id, "row_deps"), Vec2::ZERO, Vec2::new(took.items as f32, 0.0));
    if height <= 0.0 {
        return;
    }
    let top = ui.max_rect().top();
    alloc::reach_down_to(ui, top + height);
    if let Some(target) = target {
        report_first_line(&ctx, target, took.centre.map(|_| top + centre));
    }
}

/// Records what a measuring run found under `id`; a real run records nothing.
fn found(ctx: &egui::Context, sizing: bool, id: Id, room: Vec2, took: Vec2) {
    if sizing {
        layout_memory::emit_record(ctx, id, layout_memory::Measured::new(room, took));
    }
}

/// Runs `body` in a child `Ui` laid out by `layout` under `id`, in the direction of `ui`'s env. `gap` is the
/// space between the cells of a `Grid`.
///
/// Placement comes from this pass's measuring run: `Row` with `End` or `Center` places its block from the size the
/// run found, `SpaceBetween` shares the room its children left there between them, and `Grid` places its cells from
/// the widest child per column and tallest per row there. Without a measuring run they place as `Start`, spread at
/// the gap and size columns from the cells as they come.
#[cfg(feature = "testing")]
pub(crate) fn run_body<R>(ui: &mut Ui, env: &Env, id: Id, layout: &BodyLayout, gap: Vec2, body: impl FnMut(&mut Ui) -> R) -> R {
    run_body_measured(ui, env, id, layout, gap, BodyLine::default(), body).0
}

/// What an unwrapped `Row` body's line starts from besides its children: the line `shared` with its container's inline
/// header or end region, which the children are centred on, and the `least` height of the line
/// (`ContainerProps::least_height`), which counts as a child of more than one line that high.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BodyLine {
    pub(crate) shared: Option<f32>,
    pub(crate) least: f32,
}

/// `run_body`, with the width the children take at the gap alone for a `Row` that places its block itself (`End`,
/// `Center`, `SpaceBetween`): the width the body asks for, where the room it is placed in spans wider. `line` is what
/// an unwrapped `Row` body's line starts from: the line it shares with its container's inline header or end region,
/// which it sets its children on, and its least height.
pub(crate) fn run_body_measured<R>(
    ui: &mut Ui,
    env: &Env,
    id: Id,
    layout: &BodyLayout,
    gap: Vec2,
    line: BodyLine,
    mut body: impl FnMut(&mut Ui) -> R,
) -> (R, Option<f32>) {
    let BodyLine { shared, least } = line;
    let rtl = env.direction.is_rtl();
    let ctx = ui.ctx().clone();
    let sizing = measure::active(&ctx);
    // Each sweep of a measuring run finds the body's first line and an unwrapped row's line afresh.
    let target = env.first_line.filter(|_| sizing);
    let row = (sizing && matches!(layout, BodyLayout::Row { wrap: false, .. })).then_some(id);
    // Each sweep and the real run start the body's flow, and a bracketed row's reports, afresh.
    let (after_rule, bracket) = (env.after_rule, env.bracket == Some(id));
    let mut body = |ui: &mut Ui| {
        open_sweep(&ctx, target, row, least);
        pass_state::with::<FlowStarts, _>(&ctx, |starts| starts.0.insert(id, after_rule));
        if bracket {
            pass_state::with::<Brackets, _>(&ctx, |brackets| brackets.0.insert(id, BracketTook::default()));
        }
        if sizing {
            pass_state::with::<AskedWidths, _>(&ctx, |bodies| bodies.0.remove(&id));
        }
        body(ui)
    };
    // Each layout runs in its own function, so a body nested in bodies keeps only its own layout's frame on the stack.
    // They borrow `body`: passed by value, it has a copy in this frame for each layout of an unoptimized build.
    let body = &mut body;
    let line = RowIn { id, gap, shared, sizing, rtl };
    let fits =
        matches!(layout, BodyLayout::Row { wrap: true, align: RowAlign::SpaceBetween }).then(|| one_line_spread(ui, env, sizing, id)).flatten();
    match layout {
        BodyLayout::Stack => (run_stack(ui, env, &line, body), None),
        BodyLayout::Row { wrap: false, align: RowAlign::SpaceBetween } => run_spread_row(ui, env, &line, None, body),
        BodyLayout::Row { wrap: true, align: RowAlign::SpaceBetween } if fits.is_some() => run_spread_row(ui, env, &line, fits, body),
        BodyLayout::Row { wrap: false, align: RowAlign::Start } => (run_start_row(ui, env, &line, false, body), None),
        BodyLayout::TopRow => (run_start_row(ui, env, &line, true, body), None),
        BodyLayout::Row { wrap, align } => run_row(ui, env, &line, (*wrap, *align), body),
        BodyLayout::Grid { columns, fit, cells } => (run_grid(ui, env, id, (&columns[..], *fit, *cells), gap, body), None),
    }
}

/// What the layouts of `run_body_measured` read besides the env.
#[derive(Clone, Copy)]
struct RowIn {
    id: Id,
    gap: Vec2,
    /// The line the body shares with its container's inline header or end region.
    shared: Option<f32>,
    sizing: bool,
    rtl: bool,
}

/// A `Stack` body: each leaf shows at most the stack's room, never below its least.
// Each layout keeps its own frame: opt-level 2 inlines them all into `run_body_measured`, whose frame every child of the
// body runs under. The same holds for the layouts below.
#[inline(never)]
fn run_stack<R>(ui: &mut Ui, env: &Env, at: &RowIn, body: impl FnMut(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let env = env.derive_local(|scoped| {
        scoped.shrink = Some(Shrink::Fit);
        scoped.flow_body = Some(at.id);
        scoped.stack_gap = Some((at.id, at.gap.y));
    });
    let installed = Env::install_for(ui, env.clone());
    let mut body = body;
    let body = move |ui: &mut Ui, _: &Env| body(ui);
    // A held child of a column whose own room is unbounded keeps the width it measured at. A row counting the unit
    // around such a column (outside a least measure) sweeps it again in the width it gives the unit.
    let inner = if env.content_column && flow_room(ui, &env).x.is_finite() {
        run_column(ui, &env, at.id, child::column_layout(at.rtl), body)
    } else {
        if env.content_column && !env.least {
            report_column_in_no_room(&ctx);
        }
        run_sharing(ui, &env, at.id, Axis::Y, child::column_layout(at.rtl), body)
    };
    Env::restore(&ctx, installed);
    inner
}

/// The rect a wrapping `Start` or `SpaceBetween` row lays its lines in, when its container sets a line length for
/// paragraphs (`Scoped::measure`, a dialog's) narrower than the room `ui` offers: the row wraps at that length, as the
/// paragraphs beside it do, so a dialog sized from its content stays as wide as its text and a row of radios that
/// would not fit there takes a second line instead of widening the dialog. A room unbounded at its end edge (a
/// measuring run's) is cut from its start edge. `None` where the row takes the room `ui` offers.
fn wrap_rect(ui: &Ui, env: &Env, rtl: bool) -> Option<Rect> {
    let room = ui.available_rect_before_wrap();
    env.measure.filter(|measure| *measure < room.width() && (!rtl || room.right().is_finite())).map(|measure| Flow::new(room, rtl).span(0.0, measure))
}

/// The natural width and count of the children of the wrapping `SpaceBetween` row `id` in a real run, when this pass's
/// measuring run set two or more of them on its first line and they fit the rect the row wraps in (`wrap_rect`): the
/// row then spreads them over that rect as an unwrapped row does over its room. `None` in a measuring run, and for a
/// row that wraps.
fn one_line_spread(ui: &Ui, env: &Env, sizing: bool, id: Id) -> Option<Vec2> {
    let fits = this_pass(ui.ctx(), sizing, sub(id, "one_line"))?;
    let room = wrap_rect(ui, env, env.direction.is_rtl()).unwrap_or_else(|| ui.available_rect_before_wrap()).width();
    // Half a point: less than a pixel shows at any scale the box runs.
    (fits.y >= 2.0 && room.is_finite() && fits.x <= room + 0.5).then_some(fits)
}

/// An unwrapped `Row` that spreads its children over its room, or a wrapping one whose children `fits` one line
/// (`one_line_spread`), spread over the rect it wraps in (`wrap_rect`).
#[inline(never)]
fn run_spread_row<R>(ui: &mut Ui, env: &Env, at: &RowIn, fits: Option<Vec2>, mut body: impl FnMut(&mut Ui) -> R) -> (R, Option<f32>) {
    let ctx = ui.ctx().clone();
    let RowIn { id, gap, shared, sizing, rtl } = *at;
    let rect = fits.and_then(|_| wrap_rect(ui, env, rtl));
    let (inner, _) = child::block(ui, rect, child::row_layout(rtl, false), |ui| {
        let line = on_line(id, row_line(&ctx, sizing, id, shared), shared);
        let row = env.derive_local(|scoped| {
            scoped.grid = Some(id);
            scoped.grid_top = false;
            scoped.row_line = Some(line);
            scoped.first_line = None;
            scoped.flow_body = Some(id);
        });
        let installed = Env::install_for(ui, row.clone());
        let inner = run_spread(ui, &row, (id, fits), gap.x, rtl, &mut body);
        Env::restore(&ctx, installed);
        record_line(ui, sizing, id, shared, env.first_line);
        inner
    });
    inner
}

/// The line of a `TopRow` given the room `room`: as tall as the room, its centre at the room's middle, settled from the
/// start, so a child that fills its line fills the room and one-line children sit on its middle. `None` while the room
/// has no height to give (a body measured for its content) and in a body that scrolls along y (`unbounded`), whose
/// room is the scroll extent, not a view: there the children start at the top.
fn room_line(body: Id, room: Rect, unbounded: bool) -> Option<RowLine> {
    let height = room.height();
    (!unbounded && height.is_finite() && height > 0.0).then_some(RowLine {
        body,
        centre: Some(height / 2.0),
        height: Some(height),
        settled: true,
        places: true,
    })
}

/// An unwrapped `Row` placed from its start, whose children share and shrink to its room. A `TopRow` (`top`) stands its
/// children on a line as tall as its room instead of the line they measure.
#[inline(never)]
fn run_start_row<R>(ui: &mut Ui, env: &Env, at: &RowIn, top: bool, mut body: impl FnMut(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let RowIn { id, shared, sizing, rtl, .. } = *at;
    let room = ui.available_rect_before_wrap();
    let line = if top { room_line(id, room, env.unbounded.1) } else { Some(on_line(id, row_line(&ctx, sizing, id, shared), shared)) };
    let track_row = !sizing && layout_memory::measured(&ctx, sub(id, "row_deps")).is_none();
    if track_row {
        pass_state::with::<RowLines, _>(&ctx, |rows| rows.0.insert(id, LineTook::default()));
    }
    let mut row_height = 0.0_f32;
    let inner = run_sharing(ui, env, id, Axis::X, child::row_layout(rtl, false), |ui, sweep| {
        let row = sweep.derive_local(|scoped| {
            scoped.row_room = Some(room.width());
            scoped.row_line = line;
            if line.is_some() {
                scoped.first_line = None;
            }
            scoped.flow_body = Some(id);
        });
        let installed = Env::install_for(ui, row.clone());
        let inner = run_shrinking(ui, &row, id, &mut body);
        Env::restore(&ctx, installed);
        if top {
            // A `TopRow` records no line of its own, only that it was measured, so its real runs stop asking for one.
            found(&ctx, sizing, sub(id, "row_deps"), Vec2::ZERO, Vec2::ZERO);
        } else {
            record_line(ui, sizing, id, shared, env.first_line);
        }
        row_height = ui.min_rect().height();
        inner
    });
    if track_row {
        let took = pass_state::with::<RowLines, _>(&ctx, |rows| rows.0.remove(&id)).unwrap_or_default();
        let own = own_line(took, shared);
        let measured_line = on_line(id, own, shared);
        let measured_height = measured_line.height.unwrap_or(0.0);
        let line_changed = line.is_some_and(|line| {
            !top && line.settled
                && ((measured_line.centre.unwrap_or(0.0) - line.centre.unwrap_or(0.0)).abs() > ONE_LINE_SLACK
                    || (measured_height - line.height.unwrap_or(0.0)).abs() > ONE_LINE_SLACK
                    || row_height > line.height.unwrap_or(0.0) + ONE_LINE_SLACK)
        });
        if took.items >= 2 || took.shrinks || line_changed {
            layout_memory::ask_discard(&ctx);
            pass_state::with::<FillCounts, _>(&ctx, |counts| counts.0.insert(sub(id, "needs_share"), (0.0, took.items)));
        }
    }
    inner
}

/// A wrapped `Row`, or one that places its block at its center or end: the width its children take at the gap alone
/// is what the body asks for.
#[inline(never)]
fn run_row<R>(ui: &mut Ui, env: &Env, at: &RowIn, (wrap, align): (bool, RowAlign), mut body: impl FnMut(&mut Ui) -> R) -> (R, Option<f32>) {
    let ctx = ui.ctx().clone();
    let RowIn { id, shared, sizing, rtl, .. } = *at;
    let room = ui.available_rect_before_wrap();
    let rect = match align {
        RowAlign::Start | RowAlign::SpaceBetween if wrap => wrap_rect(ui, env, rtl),
        RowAlign::Start | RowAlign::SpaceBetween => None,
        RowAlign::Center | RowAlign::End | RowAlign::EndEachLine => {
            let last = this_pass(&ctx, sizing, id);
            // In a body that scrolls along x the band is the width its view shows, not the scroll region.
            let band = if env.unbounded.0 { shrink_room(ui, env) } else { room.width() };
            // Without a measuring run, or in a band without an end, the block is placed as `Start`.
            last.filter(|last| band.is_finite() && last.x > 0.0 && last.x < band).map(|last| {
                let spare = band - last.x;
                let lead = if align == RowAlign::Center { spare / 2.0 } else { spare };
                let mut block = Flow::new(room, rtl).take_start(lead).1.rect();
                // At the end the block is as wide as its children measured, a width taken back out of the band: a
                // wrapping row gives its end edge half a pixel more, so that rounding does not leave the last child a
                // hair short of room and send it to a line the row's parent does not show (photocraft#23800).
                if wrap {
                    if rtl {
                        block.min.x -= ONE_LINE_SLACK;
                    } else {
                        block.max.x += ONE_LINE_SLACK;
                    }
                }
                block
            })
        }
    };
    let wrap_at_line = wrap && rect.is_some() && matches!(align, RowAlign::Start | RowAlign::SpaceBetween);
    // A wrapped row has a line per wrap, whose height this pass's measuring run finds (`wrap_line`), and its first
    // child gives its first line.
    let line = (!wrap).then(|| on_line(id, row_line(&ctx, sizing, id, shared), shared));
    let lines = wrap && !env.least;
    // Where its least is asked, a wrapping row is as narrow as its widest child at its least: every child on a
    // line of its own.
    let block_layout = if wrap && env.least { child::column_layout(rtl) } else { child::row_layout(rtl, wrap) };
    let mut one_line = None;
    // The children of a wrapping `SpaceBetween` row report their first line to the row, which reports the line they
    // sit on when the real run spreads them on one line, and the first child's otherwise.
    let spreads = lines && align == RowAlign::SpaceBetween;
    let first_target = env.first_line.filter(|_| spreads && sizing).map(|target| (target, sub(id, "first_line")));
    let (inner, took) = child::block(ui, rect, block_layout, |ui| {
        let row = env.derive_local(|scoped| {
            scoped.row_room = Some(room.width());
            scoped.row_line = line;
            scoped.flow_body = Some(id);
            if line.is_some() {
                scoped.first_line = None;
            }
            if let Some((_, own)) = first_target {
                scoped.first_line = Some(own);
            }
            // A leaf wider than a whole line takes the line, never below its least, as in a stack.
            if wrap {
                scoped.shrink = Some(Shrink::Fit);
            }
        });
        let installed = Env::install_for(ui, row.clone());
        if lines {
            open_wraps(&ctx, sizing, id, align == RowAlign::EndEachLine);
        }
        if let Some((_, own)) = first_target {
            open_first_lines(&ctx, &[own]);
        }
        // The size of the row's content, direct egui allocations included, which the children's lines (`close_wraps`)
        // do not count, and the gap egui leaves after each allocation.
        let mut content = (Vec2::ZERO, 0.0);
        let inner = if lines && align == RowAlign::Start && row.values.get::<InBar>().0 {
            run_wrap_start(ui, &row, (id, sizing, rtl), &mut body)
        } else if wrap {
            // A wrapped row runs its body in a child, as `run_shrinking` and the spread row (`run_spread`) do: its
            // children take the same ids on the frame the row starts or stops wrapping and keep their focus and state.
            let layout = *ui.layout();
            child::block(ui, None, layout, |ui| {
                let top = ui.max_rect().top();
                let inner = Env::run_in(ui, row.clone(), &mut body);
                let size = Vec2::new(ui.min_rect().width(), (ui.min_rect().bottom() - top).max(0.0));
                content = (size, ui.spacing().item_spacing.x);
                inner
            })
            .0
        } else {
            run_shrinking(ui, &row, id, &mut body)
        };
        if lines {
            one_line = close_wraps(&ctx, sizing, id, room.size(), content);
            // Its lines break at the width it is given: a label step measures it again where that width changes.
            if sizing {
                scope::record_control_wraps(&ctx);
            }
            // A row that wrapped at the line length would take more of a column that settles wider.
            if sizing && wrap_at_line && one_line.is_none() {
                report_line_break(&ctx);
            }
            // Children that the real run may spread on one line sit on the line they take there, as an unwrapped
            // row's do: the block takes that line's height, which may be more than its tallest child's (a check box
            // with a detail line under its label sits its first line on the line).
            let spread = one_line.filter(|(count, _)| align == RowAlign::SpaceBetween && *count >= 2);
            let top = ui.max_rect().top();
            let line = spread.and_then(|(_, took)| spread_line(id, took, shared));
            if let Some(line) = line {
                alloc::reach_down_to(ui, top + line.y);
            }
            // The row's first line is the line the real run spreads its children on, as `record_line` reports an
            // unwrapped row's, else the first child's.
            if let Some((target, own)) = first_target {
                let child = close_first_line(&ctx, own);
                if let Some(line) = line {
                    report_first_line(&ctx, target, Some(top + line.x));
                } else if let Some(at) = child {
                    report_first_line(&ctx, target, at);
                }
            }
        }
        Env::restore(&ctx, installed);
        if !wrap {
            record_line(ui, sizing, id, shared, env.first_line);
        }
        inner
    });
    if align != RowAlign::Start {
        found(&ctx, sizing, id, room.size(), took.size());
    }
    if wrap && align == RowAlign::SpaceBetween {
        // Children that all fit the first line are spread over the row by the real run (`one_line_spread`): their
        // width at the gap alone and their count, and the line they sit on (`spread_line`), as `record_line` records
        // an unwrapped row's. A row that wraps records no count and no line, so it wraps again.
        let count = one_line.map_or(0, |(count, _)| count);
        found(&ctx, sizing, sub(id, "one_line"), room.size(), Vec2::new(took.width(), count as f32));
        let line = one_line.and_then(|(_, took)| spread_line(id, took, shared)).unwrap_or(Vec2::ZERO);
        found(&ctx, sizing, sub(id, "line"), Vec2::new(0.0, shared.unwrap_or(0.0)), line);
    }
    (inner, (align != RowAlign::Start).then(|| took.width()))
}

/// Runs `body`, the children of the wrapping `Row` body `id` of a bar placed from its start, in `ui`, the block they
/// wrap in, under `row`. Children too wide for one line first narrow to fit it by the shrink step of an unwrapped bar
/// row (`settle_shrink`, from the end); they go on new lines only when they do not fit it even at their least. A measuring run decides
/// which from a counting sweep it takes back (`narrows_to_line`) and records the widths, and the real run reads its
/// decision. Either way the children run in a child of `ui` with its wrapping layout, so they keep their ids and
/// their lines' alignment.
fn run_wrap_start<R>(ui: &mut Ui, row: &Env, (id, sizing, rtl): (Id, bool, bool), body: &mut impl FnMut(&mut Ui) -> R) -> R {
    let ctx = ui.ctx().clone();
    let key = sub(id, "narrows");
    let room = ui.available_rect_before_wrap().width();
    let narrows = if sizing {
        let counted = if room.is_finite() { narrows_to_line(ui, row, id, (child::row_layout(rtl, false), room), body) } else { None };
        if let Some((leaves, fixed)) = &counted {
            settle_shrink(&ctx, id, (leaves, *fixed), (room, ui.spacing().item_spacing.x), (None, ShrinkOrder::FromEnd, false));
        }
        found(&ctx, true, key, Vec2::new(room, 0.0), Vec2::new(if counted.is_some() { 1.0 } else { 0.0 }, 0.0));
        counted.is_some()
    } else {
        this_pass(&ctx, false, key).is_some_and(|took| took.x > 0.5)
    };
    // In a child with the block's layout, as the counting sweep runs in one: the children take the same ids in the
    // counting sweep and here, whether they narrow or wrap.
    let shown = if narrows { row.derive_local(|scoped| scoped.shrink = Some(Shrink::Apply(id))) } else { row.clone() };
    let layout = *ui.layout();
    child::block(ui, None, layout, |ui| Env::run_in(ui, shown, &mut *body)).0
}

/// The units of the row `id`, counted in a sweep of `body` laid out on one `line` and taken back, with the width its
/// other children and gaps take, when they are too wide for `room` at their natural widths and fit it at their least;
/// `None` otherwise. A body among them counts at its natural width, and no unit carries a rank.
fn narrows_to_line<R>(
    ui: &mut Ui,
    row: &Env,
    id: Id,
    (line, room): (egui::Layout, f32),
    body: &mut impl FnMut(&mut Ui) -> R,
) -> Option<(Vec<Reported>, f32)> {
    let ctx = ui.ctx().clone();
    let count = row.derive_local(|scoped| {
        scoped.rank_short = None;
        scoped.shrink = Some(Shrink::Count(id));
    });
    let (counted, _) = crate::contract::draft(
        &ctx,
        || {
            pass_state::with::<ShrinkReports, _>(&ctx, |reports| reports.0.insert(id, Vec::new()));
            let mut sweep = laid_out_child(ui, line);
            let _ = Env::run_in(&mut sweep, count.clone(), &mut *body);
            let mut leaves = pass_state::with::<ShrinkReports, _>(&ctx, |reports| reports.0.remove(&id)).unwrap_or_default();
            // A wrapping row keeps every member: none leaves by rank, which would bring it back on a new line once
            // the row is too narrow to narrow.
            for leaf in &mut leaves {
                leaf.rank = None;
            }
            let fixed = sweep.min_rect().width() - leaves.iter().map(|leaf| leaf.took).sum::<f32>();
            let short = |width: fn(&Reported) -> f32| fixed + leaves.iter().map(width).sum::<f32>() - room;
            // Half a point: less than a pixel shows at any scale the box runs.
            (short(|leaf| leaf.widths.ideal) >= 0.5 && short(|leaf| leaf.widths.least) < 0.5).then_some((leaves, fixed))
        },
        |_| false,
    );
    counted
}

/// The line the children of the wrapping `SpaceBetween` row `id` sit on when they `took` one line, with the line
/// `shared` it shares with its container's inline header or end region: how far below the row's top the line's centre
/// lies, and the row's height once every child sits on it, as `record_line` finds an unwrapped row's. `None` when the
/// line has no height.
fn spread_line(id: Id, took: LineTook, shared: Option<f32>) -> Option<Vec2> {
    let own = own_line(took, shared);
    let line = on_line(id, own, shared);
    line.centre.zip(line.height).filter(|(_, height)| *height > 0.0).map(|(centre, height)| Vec2::new(centre, height))
}
