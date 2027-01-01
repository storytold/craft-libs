//! `ColumnGroup`: rows share the widest label per column key: the rows of a scope, or the cells of one `Grid` column.

use crate::runtime::layout_memory;
use crate::runtime::memory::sub;
use crate::runtime::pass_state;
use crate::runtime::replay;
use craft_behavior::ColumnKey;
use egui::{Context, Id, Ui, Vec2};
use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;
use std::sync::Arc;

/// The column the label step puts side labels in.
pub(crate) const LABELS: ColumnKey = ColumnKey::new("labels");

/// The most a row needs past a shared label column: its gap and its control's least width.
pub(crate) const LABEL_CONTROL: ColumnKey = ColumnKey::new("label_control");

/// The most a field needs past the label column, its gap and its control's least width, of the fields that the room
/// cannot fit beside the column. Zero while every field fits.
pub(crate) const LABEL_STACK: ColumnKey = ColumnKey::new("label_stack");

/// The lead slot before the beside labels of a group (`ContainerProps::lead`): the slot and its gap where one row of
/// the group has a lead, zero where none has.
pub(crate) const LEAD: ColumnKey = ColumnKey::new("lead");

/// The column the label step puts glyph labels (an icon or a short text such as "W") in.
pub(crate) const GLYPHS: ColumnKey = ColumnKey::new("glyphs");

/// What a row's report to an open group adds: its width in a column, or how far it reaches past a run of columns.
#[derive(Clone)]
enum Report {
    Width(ColumnKey, f32),
    Beyond(Vec<ColumnKey>, f32),
}

/// A row's report to the open frame `group` (a group, or a `Through` frame for a reach past columns), as a measuring
/// run hands it forward: a pass that takes a body's kept transcript makes it again, so the group's widths are what
/// the run would have found.
struct Reported {
    group: Id,
    report: Report,
}

impl layout_memory::Contribution for Reported {
    fn apply(&self, ctx: &Context) {
        add(ctx, self.group, self.report.clone());
    }

    fn report(&self) -> Option<(Id, f32)> {
        match &self.report {
            // A real run reports no width of 0 (`report_width`), so the measuring run's does not count either.
            Report::Width(column, width) if *width > 0.0 => Some((self.group.with(("width", column)), *width)),
            Report::Width(..) => None,
            // Only a measuring run reports how far a row reaches past the columns: the group's extent is a measure.
            Report::Beyond(..) => None,
        }
    }

    fn undo(&self, ctx: &Context) -> layout_memory::TakeBack {
        let (group, report) = (self.group, self.report.clone());
        let was = with_frame(ctx, group, |widest, beyond| match &report {
            Report::Width(column, _) => widest.and_then(|widest| widest.get(column).copied()),
            Report::Beyond(columns, _) => beyond.get(columns).copied(),
        });
        Box::new(move |ctx| {
            let Some(was) = was else { return };
            with_frame(ctx, group, |widest, beyond| match (&report, was) {
                (Report::Width(column, _), Some(width)) => drop(widest.map(|widest| widest.insert(column.clone(), width))),
                (Report::Width(column, _), None) => drop(widest.map(|widest| widest.remove(column))),
                (Report::Beyond(columns, _), Some(past)) => drop(beyond.insert(columns.clone(), past)),
                (Report::Beyond(columns, _), None) => drop(beyond.remove(columns)),
            });
        })
    }
}

/// A frame's widest width per column: a group's; `None` for a `Through` frame, which keeps none.
type Widths<'a> = Option<&'a mut Columns>;

/// Runs `f` on the widths and the reaches past columns of the innermost open frame `frame`; `None` when that frame is
/// not open.
fn with_frame<R>(ctx: &Context, frame: Id, f: impl FnOnce(Widths<'_>, &mut HashMap<Vec<ColumnKey>, f32>) -> R) -> Option<R> {
    pass_state::with::<Open, _>(ctx, |open| {
        let (widest, beyond) = open.0.iter_mut().rev().find_map(|open| match open {
            Frame::Group { id, widest, beyond, .. } if *id == frame => Some((Some(widest), beyond)),
            Frame::Through { id, beyond, .. } if *id == frame => Some((None, beyond)),
            _ => None,
        })?;
        Some(f(widest, beyond))
    })
}

/// Adds `report` to the innermost open frame `frame`; `None` when that frame is not open, or it keeps no widths.
fn add(ctx: &Context, frame: Id, report: Report) -> Option<f32> {
    with_frame(ctx, frame, |widest, beyond| match report {
        Report::Width(column, content) => {
            let widest = widest?.entry(column).or_insert(0.0);
            *widest = widest.max(content);
            Some(*widest)
        }
        Report::Beyond(columns, past) => {
            let widest = beyond.entry(columns).or_insert(0.0);
            *widest = widest.max(past);
            Some(*widest)
        }
    })
    .flatten()
}

/// Raises column `column` of the innermost open group `group` to `content`: the column's width now, and the measuring
/// runs open when the group opened; `None` when that group is not open.
fn widen(ctx: &Context, group: Id, column: &ColumnKey, content: f32) -> Option<(f32, usize)> {
    pass_state::with::<Open, _>(ctx, |open| {
        open.0.iter_mut().rev().find_map(|frame| match frame {
            Frame::Group { id, widest, depth, .. } if *id == group => {
                let width = match widest.get_mut(column) {
                    Some(width) => {
                        *width = width.max(content);
                        *width
                    }
                    None => *widest.entry(column.clone()).or_insert(content.max(0.0)),
                };
                Some((width, *depth))
            }
            _ => None,
        })
    })
}

/// Reports `content` in `column` to the open group `group` through layout memory, which hands the report forward from
/// a measuring run: the column's width now, and the measuring runs open when the group opened; `None` when the group
/// is not open. A width of zero or less (or NaN) counts as 0 and cannot widen the column.
fn report_width(ctx: &Context, group: Id, column: &ColumnKey, content: f32) -> Option<(f32, usize)> {
    let content = if content.is_nan() { 0.0 } else { content.max(0.0) };
    // A width of 0 only reads the column, except the first in a measuring run of a column the group has no entry for:
    // that one hands the entry forward, so a pass that takes the kept transcript sums the column into the group's
    // extent as the run did.
    if content == 0.0 {
        let first = crate::runtime::measure::active(ctx)
            && with_frame(ctx, group, |widest, _| widest.is_some_and(|widest| !widest.contains_key(column))).unwrap_or(false);
        if !first {
            return widen(ctx, group, column, 0.0);
        }
    }
    let reported = Reported { group, report: Report::Width(column.clone(), content) };
    let share = || -> Arc<dyn layout_memory::Contribution> { Arc::new(Reported { group, report: Report::Width(column.clone(), content) }) };
    layout_memory::contribute_by(ctx, &reported, || widen(ctx, group, column, content), share)
}

/// The groups open in this pass, innermost last.
#[derive(Default)]
pub(crate) struct Open(Vec<Frame>);

enum Frame {
    /// A group: rows report their widths and read the widest this pass found. `beyond` is, per run of columns a row
    /// sits after (in order from the start edge), the widest the row reaches past them (see [`report_beyond`]).
    /// `early`: per column, the narrowest width a row that shows at its measured width read in a measuring run: a
    /// label column read by a row of a `sized` Through frame inside, any other column read by any row.
    /// `stays`: per label column, the widest the column could be for every row that placed its label beside it in a
    /// measuring run to keep it there (`note_beside`).
    /// `opened`: the widths the group opened at, which the sweep before this one found (`settle_columns`), if there was
    /// one.
    /// `depth`: the measuring runs open when the group opened (`layout_memory::depth`).
    Group {
        id: Id,
        widest: Columns,
        beyond: HashMap<Vec<ColumnKey>, f32>,
        early: Columns,
        stays: Columns,
        opened: Option<Box<Columns>>,
        room: Option<f32>,
        depth: usize,
    },
    /// A plain container's body in the group around it: its rows read and report that group's widths, as the rows
    /// directly in the group do. Their reaches past the columns stay here, and the container hands them on to the
    /// frame around it (`Reached`). `room`: the width the container was offered. `sized`: the container shows at the
    /// width it measured (content-sized and not held by a content column), so a measure of it at a column narrower
    /// than the group's final one would stand in the real run; a held body shows across the column whatever it
    /// measured, and a body given its width takes the room.
    Through { id: Id, beyond: HashMap<Vec<ColumnKey>, f32>, room: f32, sized: bool },
    /// A labelled container's body, or a component's label step for a child: the field's control. Its labels stay
    /// its own, so rows inside read no label column; every other column (a content-sized number field's value and
    /// unit) they share with the group around.
    Field,
    /// No group: rows inside read none, whatever group is open outside.
    Barrier,
    /// A component in a cell of a grid: its rows read and report the group `group` of the cell's column, open further
    /// out (`ColumnGroup::grid`). `sized`: the cell shows at the width it measures (a `Content` column), as a `sized`
    /// `Through` frame's body does.
    Cell { group: Id, sized: bool },
}

/// Whether `column` is one the label step puts labels in, or the lead slot before them.
fn labels(column: &ColumnKey) -> bool {
    *column == LABELS || *column == GLYPHS || *column == LABEL_CONTROL || *column == LABEL_STACK || *column == LEAD
}

impl Open {
    /// The group a row in the innermost open frame reads `columns` from (a grid cell's: its column's), and the frame
    /// its reaches past them go to; `None` when no group is open, a barrier is, or a field's body is and `columns`
    /// holds a label column.
    fn innermost(&self, columns: &[ColumnKey]) -> Option<(Id, Id)> {
        let mut frame = None;
        for open in self.0.iter().rev() {
            match open {
                Frame::Group { id, .. } => return Some((*id, frame.unwrap_or(*id))),
                Frame::Through { id, .. } => {
                    frame.get_or_insert(*id);
                }
                Frame::Cell { group, .. } => return Some((*group, frame.unwrap_or(*group))),
                Frame::Field if columns.iter().any(labels) => return None,
                Frame::Field => {}
                Frame::Barrier => return None,
            }
        }
        None
    }
}

/// A width per column key.
pub(crate) type Columns = HashMap<ColumnKey, f32>;

/// The most sweeps of a group's rows in one measuring run (`settle_columns`). The label columns settle in three: the
/// first finds the widest label, the second the fields that stack under their labels beside it, and the third measures
/// every row at both.
const SWEEPS: usize = 4;

/// Runs `sweep`, a measuring sweep of a group's rows opened at the widths it is given, until every row measured at the
/// widths the group ends at. While one did not, `sweep` returns the widths it found beside its result and leaves nothing
/// behind (`contract::draft`), and the next sweep opens at them. The last of `SWEEPS` sweeps, the one given `true`, stands
/// whether the rows settled or not.
pub(crate) fn settle_columns<T, W>(mut sweep: impl FnMut(Option<W>, bool) -> (T, Option<W>)) -> T {
    let mut seed = None;
    for _ in 1..SWEEPS {
        let (swept, unsettled) = sweep(seed, false);
        let Some(widths) = unsettled else { return swept };
        seed = Some(widths);
    }
    sweep(seed, true).0
}

/// How far the rows of a plain container's body reached past the columns of the group around it, from a measuring
/// run of the body (`ColumnGroup::through`): per run of columns, the width those columns had when the body closed and
/// the most a row reached past them.
pub(crate) struct Reached(Vec<(Vec<ColumnKey>, f32, f32)>);

impl Reached {
    /// Hands the rows' reaches on to the frame open around the container, so the group measures its extent at its
    /// widest columns across the containers it holds. `past` gives, from the width a run of columns had and a row's
    /// reach past them, how far the container reaches past them.
    pub(crate) fn forward(&self, ctx: &Context, past: impl Fn(f32, f32) -> f32) {
        for (columns, width, reach) in &self.0 {
            report_beyond(ctx, columns, past(*width, *reach));
        }
    }
}

/// What a measuring run of a group's rows found (`ColumnGroup::scope_measured`).
#[derive(Default)]
pub(crate) struct Scoped {
    pub(crate) extent: Option<f32>,
    pub(crate) unsettled: Option<Columns>,
    /// The group's widest width per column.
    widths: Columns,
}

/// The group of column `column` of the `Grid` body `grid`.
fn column_group(grid: Id, column: usize) -> Id {
    sub(grid, ("labels", column))
}

/// Closes `frame`, a group a measuring run opened: records its widest width per column for the rows of the real run,
/// and returns what its rows found. Any other frame found nothing.
fn close(ctx: &Context, frame: Frame) -> Scoped {
    let Frame::Group { id, widest, beyond, early, stays, opened, .. } = frame else { return Scoped::default() };
    let (mut widths, mut unsettled) = (HashMap::new(), false);
    for (column, width) in widest {
        let found = column_width(ctx, id, &column).unwrap_or(0.0);
        let opened = opened.as_ref().and_then(|opened| opened.get(&column)).copied().unwrap_or(0.0);
        // A row whose record a later sweep reused reports nothing there, so the widest of the pass stands.
        let width = width.max(found);
        layout_memory::emit_record(ctx, sub(id, &column), layout_memory::Measured::new(Vec2::ZERO, Vec2::new(width, 0.0)));
        // A row measured beside a label column narrower than the group's final one stacks under the final column, and
        // its measure is of the other placement. A column this sweep did not widen had its final width for every row.
        let past = |most: Option<&f32>| most.is_some_and(|most| width > *most);
        unsettled |= width > opened.max(found) && (past(early.get(&column)) || past(stays.get(&column)));
        widths.insert(column, width);
    }
    let extent = beyond
        .iter()
        .filter_map(|(columns, past)| columns.iter().map(|column| widths.get(column).copied()).sum::<Option<f32>>().map(|sum| sum + past))
        .reduce(f32::max);
    Scoped { extent, unsettled: unsettled.then(|| widths.clone()), widths }
}

/// The widest content per column key of one scope, measured through the same `LayoutMemory` rule as a `Grid`
/// `Content` column.
pub struct ColumnGroup {
    id: Id,
    ctx: Context,
}

impl ColumnGroup {
    /// Runs `rows` with a group named `key` under `ui`. A measuring run records the widest width per column the rows
    /// reported, and a real run's rows read it.
    pub fn scope<R>(ui: &mut Ui, key: impl Hash + Debug, rows: impl FnOnce(&mut Ui, &mut ColumnGroup) -> R) -> R {
        Self::scope_measured(ui, key, None, rows).0
    }

    /// `scope`, with what a measuring run of the rows found once every row has reported. Only the end of the scope
    /// knows the widest columns, so a row that ran before the widest one measured against a narrower column than the
    /// real run gives it.
    /// - `extent`: for each run of columns rows reported reaching past, the sum of those columns' widest widths and the
    ///   most a row reaches past them.
    /// - `unsettled`: the group's widths, when a row of a body inside that shows at its measured width read a narrower
    ///   column: that body's measure is wrong at these widths, and the caller runs the rows again `seed`ed with them
    ///   (`settle_columns`).
    pub(crate) fn scope_measured<R>(
        ui: &mut Ui,
        key: impl Hash + Debug,
        seed: Option<Columns>,
        rows: impl FnOnce(&mut Ui, &mut ColumnGroup) -> R,
    ) -> (R, Scoped) {
        let mut group = Self::open_scope(ui.ctx(), sub(ui.scope_id(), key), seed);
        let result = rows(ui, &mut group);
        (result, group.close_scope())
    }

    /// Opens the group `id` at its `seed` widths. Its rows run in the caller, between this and `close_scope`.
    fn open_scope(ctx: &Context, id: Id, seed: Option<Columns>) -> ColumnGroup {
        let depth = layout_memory::depth(ctx);
        pass_state::with::<Open, _>(ctx, |open| {
            open.0.push(Frame::Group {
                id,
                widest: seed.clone().unwrap_or_default(),
                beyond: HashMap::new(),
                early: HashMap::new(),
                stays: HashMap::new(),
                opened: seed.map(Box::new),
                room: None,
                depth,
            });
        });
        ColumnGroup { id, ctx: ctx.clone() }
    }

    /// Closes the group `open_scope` opened: in a measuring run, what its rows found.
    fn close_scope(&self) -> Scoped {
        let frame = pass_state::with::<Open, _>(&self.ctx, |open| open.0.pop());
        match frame {
            Some(frame) if crate::runtime::measure::active(&self.ctx) => close(&self.ctx, frame),
            _ => Scoped::default(),
        }
    }

    /// Runs `cells`, the cells of the `Grid` body `grid` over `count` columns, with a group per column: the rows of a
    /// cell read the group of the cell's column (`cell`), so the labels of one column share a width and its controls
    /// start at one place. Code of the body outside a cell reads none. Each group opens at its `seed` widths. A
    /// measuring run returns the groups' widths when a cell that shows at its measured width read a column narrower
    /// than its group's final one: that cell's measure is wrong at these widths, and the caller runs the cells again
    /// seeded with them (`settle_columns`).
    pub(crate) fn grid<R>(
        ui: &mut Ui,
        grid: Id,
        count: usize,
        seed: Option<Vec<Columns>>,
        cells: impl FnOnce(&mut Ui) -> R,
    ) -> (R, Option<Vec<Columns>>) {
        let ctx = ui.ctx().clone();
        let depth = layout_memory::depth(&ctx);
        let mut seed = seed.unwrap_or_default().into_iter();
        pass_state::with::<Open, _>(&ctx, |open| {
            for column in 0..count {
                let opened = seed.next();
                open.0.push(Frame::Group {
                    id: column_group(grid, column),
                    widest: opened.clone().unwrap_or_default(),
                    beyond: HashMap::new(),
                    early: HashMap::new(),
                    stays: HashMap::new(),
                    opened: opened.map(Box::new),
                    room: None,
                    depth,
                });
            }
            open.0.push(Frame::Barrier);
        });
        let result = cells(ui);
        let groups = pass_state::with::<Open, _>(&ctx, |open| {
            open.0.pop();
            let at = open.0.len().saturating_sub(count);
            open.0.split_off(at)
        });
        if !crate::runtime::measure::active(&ctx) {
            return (result, None);
        }
        let scoped: Vec<Scoped> = groups.into_iter().map(|frame| close(&ctx, frame)).collect();
        let unsettled = scoped.iter().any(|scoped| scoped.unsettled.is_some());
        (result, unsettled.then(|| scoped.into_iter().map(|scoped| scoped.widths).collect()))
    }

    /// Runs `show`, a component shown in a cell of column `column` of the `Grid` body `grid`: its rows read the group
    /// of that column (`grid`). `sized`: the cell shows at the width it measures.
    pub(crate) fn cell<R>(ctx: &Context, grid: Id, column: usize, sized: bool, show: impl FnOnce() -> R) -> R {
        pass_state::with::<Open, _>(ctx, |open| open.0.push(Frame::Cell { group: column_group(grid, column), sized }));
        let result = show();
        pass_state::with::<Open, _>(ctx, |open| open.0.pop());
        result
    }

    /// Runs `rows` with no group open: a labelled row inside reads no column, whatever group is open outside. The
    /// bodies that lay out apart from the group run in one (`shared_labels`).
    pub fn barrier<R>(ui: &mut Ui, rows: impl FnOnce(&mut Ui) -> R) -> R {
        Self::framed(ui, Frame::Barrier, rows)
    }

    /// Measures a field's own content without reading or reporting shared column widths.
    pub(crate) fn own_content<R>(ctx: &Context, measure: impl FnOnce() -> R) -> R {
        pass_state::with::<Open, _>(ctx, |open| open.0.push(Frame::Barrier));
        let result = measure();
        pass_state::with::<Open, _>(ctx, |open| open.0.pop());
        result
    }

    /// Runs the `rows` of a labelled container's body, or a component's own label step for one of its children: they
    /// read no label column, and share every other column with the group around, so the values of content-sized
    /// fields line up across the group's fields.
    pub(crate) fn field<R>(ui: &mut Ui, rows: impl FnOnce(&mut Ui) -> R) -> R {
        Self::framed(ui, Frame::Field, rows)
    }

    fn framed<R>(ui: &mut Ui, frame: Frame, rows: impl FnOnce(&mut Ui) -> R) -> R {
        let ctx = ui.ctx().clone();
        pass_state::with::<Open, _>(&ctx, |open| open.0.push(frame));
        let result = rows(ui);
        pass_state::with::<Open, _>(&ctx, |open| open.0.pop());
        result
    }

    /// Runs the `rows` of a plain container's body, offered `room`: inside a group they read and report its widths, as
    /// the rows directly in it do, so the labelled rows of a section, a box or a row line up with the group's.
    /// Outside a group they read none. `sized`: the container shows at the width it measures (`Frame::Through`). A
    /// measuring run returns how far the rows reached past the columns.
    pub(crate) fn through<R>(ui: &mut Ui, id: Id, room: f32, sized: bool, rows: impl FnOnce(&mut Ui) -> R) -> (R, Option<Reached>) {
        let ctx = ui.ctx().clone();
        if !open_through(&ctx, id, room, sized) {
            return (Self::barrier(ui, rows), None);
        }
        let result = rows(ui);
        (result, close_through(&ctx))
    }

    /// Records the width the group's container was offered. A row that sits directly in the group decides whether
    /// its label stacks against that width, not against the width the container shrank to last pass, so a row that
    /// needs more than last pass's content widens it instead of stacking.
    pub(crate) fn offer(&mut self, width: f32) {
        let id = self.id;
        pass_state::with::<Open, _>(&self.ctx, |open| {
            if let Some(Frame::Group { room, .. }) =
                open.0.iter_mut().rev().find(|frame| matches!(frame, Frame::Group { id: group, .. } if *group == id))
            {
                *room = Some(width);
            }
        });
    }

    /// The width every row gives column `column`: the widest content this pass's measuring run found, or in that run
    /// the widest so far. `content` is this row's own width.
    pub fn width(&mut self, ui: &Ui, column: &ColumnKey, content: f32) -> f32 {
        debug_assert!(ui.ctx() == &self.ctx, "a column group is used in the context that opened it");
        shared_width(&self.ctx, self.id, column, content)
    }
}

/// The width of `column` in the group the innermost open frame reads, `None` when no group is open or a barrier is.
/// The row reports `content`.
#[doc(hidden)]
pub fn ambient_width(ctx: &Context, column: &ColumnKey, content: f32) -> Option<f32> {
    let (group, _) = pass_state::with::<Open, _>(ctx, |open| open.innermost(std::slice::from_ref(column)))?;
    let width = shared_width(ctx, group, column, content);
    // A row that shows at its measured width reads the column into that measure: the group notes how narrow, so its
    // scope can tell the measure from one at its final width. A row of a `sized` body is such a row, and so is every
    // reader of a column other than a label one: its own width holds the column (a field's value and unit).
    if crate::runtime::measure::active(ctx) {
        pass_state::with::<Open, _>(ctx, |open| {
            let mut sized = !labels(column);
            for frame in open.0.iter_mut().rev() {
                match frame {
                    Frame::Through { sized: through, .. } | Frame::Cell { sized: through, .. } => sized |= *through,
                    Frame::Group { id, early, .. } if *id == group => {
                        if sized {
                            let read = early.entry(column.clone()).or_insert(width);
                            *read = read.min(width);
                        }
                        break;
                    }
                    _ => {}
                }
            }
        });
    }
    Some(width)
}

/// Notes, in a measuring run, that a row of the group the innermost open frame reads placed its label beside column
/// `column`, and would stack its control under the label once the column is wider than `most`. When the group's final
/// width passes it, the row's measure is of the beside placement the real run does not give it, and the group's scope
/// returns its widths as unsettled. Nothing happens outside a measuring run or a group.
pub(crate) fn note_beside(ctx: &Context, column: &ColumnKey, most: f32) {
    if !crate::runtime::measure::active(ctx) {
        return;
    }
    let Some((group, _)) = pass_state::with::<Open, _>(ctx, |open| open.innermost(std::slice::from_ref(column))) else { return };
    pass_state::with::<Open, _>(ctx, |open| {
        if let Some(Frame::Group { stays, .. }) = open.0.iter_mut().rev().find(|frame| matches!(frame, Frame::Group { id, .. } if *id == group)) {
            let stays = stays.entry(column.clone()).or_insert(most);
            *stays = stays.min(most);
        }
    });
}

/// The width the innermost open frame's container was offered, `None` when no label group is open, a barrier or a
/// field's body is, or the container recorded none.
pub(crate) fn ambient_room(ctx: &Context) -> Option<f32> {
    pass_state::with::<Open, _>(ctx, |open| match open.0.last().filter(|_| open.innermost(std::slice::from_ref(&LABELS)).is_some()) {
        Some(Frame::Group { room, .. }) => *room,
        Some(Frame::Through { room, .. }) => Some(*room),
        _ => None,
    })
}

/// The offered width of the owning label group, through its plain containers, but not through a grid cell.
pub(crate) fn ambient_label_room(ctx: &Context) -> Option<f32> {
    pass_state::with::<Open, _>(ctx, |open| {
        for frame in open.0.iter().rev() {
            match frame {
                Frame::Group { room, .. } => return *room,
                Frame::Through { .. } => {}
                Frame::Cell { .. } | Frame::Field | Frame::Barrier => return None,
            }
        }
        None
    })
}

/// Reports that a row of the innermost open frame, in a content-sized column, sits after `columns` (in order from the
/// start edge: a label column, or a menu row's lead column) and reaches `past` beyond the last of them: for
/// a labelled row the gap and its control. The group's extent sums the columns' widest widths before `past`. Nothing
/// happens where no group is open or a barrier is, or outside a measuring run: only a group's measuring run reads the
/// reaches (`close`, `close_through`).
#[doc(hidden)]
pub fn report_beyond(ctx: &Context, columns: &[ColumnKey], past: f32) {
    if !crate::runtime::measure::active(ctx) {
        return;
    }
    if let Some((_, frame)) = pass_state::with::<Open, _>(ctx, |open| open.innermost(columns)) {
        layout_memory::contribute(ctx, Arc::new(Reported { group: frame, report: Report::Beyond(columns.to_vec(), past) }));
    }
}

fn shared_width(ctx: &Context, group: Id, column: &ColumnKey, content: f32) -> f32 {
    let (so_far, depth) = report_width(ctx, group, column, content).map_or((content, None), |(width, depth)| (width, Some(depth)));
    let width = column_width(ctx, group, column).map_or(so_far, |found| found.max(so_far));
    // A real run's read is an input of the memoized views around it: a view whose column has another width runs.
    // A measuring run reads widths still in flux, which its measure keys on instead.
    if !crate::runtime::measure::active(ctx) {
        replay::note_column(ctx, || replay::ColumnRead::new(sub(group, column), width));
    }
    // The rows' measures depend on the width as well as on their room: a sweep that has seen only some of the labels
    // gives a narrower one.
    match depth {
        Some(depth) => layout_memory::read_input(ctx, depth, sub(group, column), width),
        None => width,
    }
}

/// The width `column` of the open group `group` has now, without a report.
fn current_width(ctx: &Context, group: Id, column: &ColumnKey) -> f32 {
    let so_far = with_frame(ctx, group, |widest, _| widest.and_then(|widest| widest.get(column).copied())).flatten().unwrap_or(0.0);
    column_width(ctx, group, column).map_or(so_far, |found| found.max(so_far))
}

/// The widest width of `column` a measuring run of this pass recorded for `group`.
fn column_width(ctx: &Context, group: Id, column: &ColumnKey) -> Option<f32> {
    layout_memory::measured(ctx, sub(group, column)).map(|found| found.took.x)
}

/// Opens a `Frame::Through` for the rows of container `id` inside a group; `false` outside every group.
fn open_through(ctx: &Context, id: Id, room: f32, sized: bool) -> bool {
    if pass_state::with::<Open, _>(ctx, |open| open.innermost(&[])).is_none() {
        return false;
    }
    pass_state::with::<Open, _>(ctx, |open| open.0.push(Frame::Through { id, beyond: HashMap::new(), room, sized }));
    true
}

/// Closes the frame `open_through` opened: in a measuring run, how far its rows reached past the columns.
fn close_through(ctx: &Context) -> Option<Reached> {
    let Some(Frame::Through { beyond, .. }) = pass_state::with::<Open, _>(ctx, |open| open.0.pop()) else { return None };
    if !crate::runtime::measure::active(ctx) || beyond.is_empty() {
        return None;
    }
    let reached = beyond.into_iter().filter_map(|(columns, past)| {
        let (group, _) = pass_state::with::<Open, _>(ctx, |open| open.innermost(&columns))?;
        let width = columns.iter().map(|column| current_width(ctx, group, column)).sum();
        Some((columns, width, past))
    });
    Some(Reached(reached.collect()))
}
