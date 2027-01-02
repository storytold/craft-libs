//! Item geometry: where each item of a collection sits for a scroll offset and viewport.

use crate::columns::{ColumnKey, GridSection, GridView};
use crate::item_source::{DisplayOrder, ItemSource, SizeHint};
use crate::nav::NavShape;
use crate::scroll::ScrollPos;
use emath::{Pos2, Rect, Vec2};
use std::collections::BTreeMap;
use std::ops::{Range, RangeInclusive};
use std::sync::{Arc, Mutex, PoisonError};

/// Item geometry in content units. Offsets are `f64`, so a sheet of a million rows places its last row
/// exactly. Every rect and point the trait takes or returns is `f32` and relative to the viewport's top-left,
/// in logical coordinates: x runs from the start edge, as `ScrollPos.x` does. The item step maps rects, cells,
/// the grid view and the hit point through the collection's flow when `mirrors()` is true.
pub trait ItemLayout {
    /// False for a layout whose positions are document data (`FreeLayout`); the item step then leaves them as given.
    fn mirrors(&self) -> bool {
        true
    }

    /// Finite and non-negative.
    fn content_size(&self) -> ScrollPos;

    /// The indices of the items that intersect a viewport of size `view` scrolled to `offset`, ascending.
    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>);

    /// The rect of item `at`.
    fn rect(&self, at: usize, offset: ScrollPos) -> Rect;

    /// The item under `point`.
    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize>;

    /// The item whose drop area contains `point`. Layouts with visible gaps can include those in a drop area while
    /// leaving them out of ordinary pointer hits.
    fn drop_hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        self.hit(point, offset)
    }

    /// How arrow keys move through the items.
    fn nav(&self) -> NavShape;

    /// Whether a dragged item goes before or after another by that item's start and end halves; by its upper and lower
    /// halves where the items lie one below another.
    fn inserts_across(&self) -> bool {
        !matches!(self.nav(), NavShape::Flat | NavShape::Tree | NavShape::WrappedGrid { columns: 1, .. } | NavShape::BoundedGrid { columns: 1, .. })
    }

    /// `NavShape::RaggedGrid`: the number of items in `row`, rows holding consecutive items and a run of hidden items
    /// counting as a row of its own; `None` past the last row.
    fn row_len(&self, _row: usize) -> Option<usize> {
        None
    }

    /// `NavShape::RaggedGrid`: the columns a vertical move from row `from` to row `to` shifts the column by, when the rows
    /// are offset against each other; 0 when they line up.
    fn column_shift(&self, _from: usize, _to: usize) -> isize {
        0
    }

    /// Whether item `at` takes a place in the layout; a hidden item (in a closed group) cannot take the lead.
    fn shown(&self, _at: usize) -> bool {
        true
    }

    /// How many of the source's `len` entries, from the first, are items: fewer for a layout that cuts the rest off (a
    /// table with a row cap), whose `shown` is false for the rest. The keys move among these, and an item reports this
    /// number as the size of its set.
    fn item_count(&self, len: usize) -> usize {
        len
    }

    /// The cells of item `at`, with their rects.
    fn cells(&self, _at: usize, _offset: ScrollPos, _out: &mut Vec<(ColumnKey, Rect)>) {}

    /// Column virtualisation and sections of a sheet.
    fn grid(&self) -> Option<&GridView> {
        None
    }

    /// The height at the top of the view that item `at` must not paint into: the zoomed frozen-row band for a scrolled
    /// row, zero for a frozen row and for a layout without frozen rows.
    fn frozen_band(&self, _at: usize) -> f32 {
        0.0
    }

    /// The first item that is not frozen: where Ctrl or Cmd with Home goes. Zero for a layout without frozen rows.
    fn first_navigable(&self) -> usize {
        0
    }

    /// The column widths the collection resolved, from the start edge; layouts without columns ignore them.
    fn set_columns(&mut self, _columns: &[(ColumnKey, f32)]) {}

    /// A strip `lead` wide before the first column, outside every column (a table's label chips): the cells start
    /// past it and a point on it is in no column. Layouts without columns ignore it.
    fn set_column_lead(&mut self, _lead: f32) {}

    /// The number of columns of a table or sheet; 0 for a layout with none.
    fn column_count(&self) -> usize {
        0
    }

    /// Whether the column at position `index` is shown; a hidden column has no cell and the arrows skip it.
    fn column_shown(&self, _index: usize) -> bool {
        true
    }

    /// The key of the column at position `index`.
    fn column_key(&self, _index: usize) -> Option<ColumnKey> {
        None
    }

    /// The position of the column under `point`.
    fn column_at(&self, _point: Pos2, _offset: ScrollPos) -> Option<usize> {
        None
    }

    /// Where the column at position `index` starts and ends, from the start edge of the content. `None` for a hidden
    /// column, for a position past the last one and for a layout without columns.
    fn column_extent(&self, _index: usize) -> Option<Range<f64>> {
        None
    }

    /// How many columns, from the first, stay in view while the others scroll. Zero for a layout without frozen columns.
    fn frozen_columns(&self) -> usize {
        0
    }

    /// Whether item `at` is as tall as it measures itself.
    fn is_auto(&self, _at: usize) -> bool {
        false
    }

    /// Identifies the sizing settings that affect cached auto-item heights.
    fn height_cache_key(&self) -> Option<u64> {
        None
    }

    /// Takes the measured heights of the auto items: `heights(at)` is `None` before the item's first measure.
    fn measured(&mut self, _heights: &dyn Fn(usize) -> Option<f32>) {}

    /// Restores the measured heights by position for a layout with an indexed, all-auto source.
    /// Returns whether it accepted the measurements, and calls `heights` only if it needs them.
    fn measured_indexed(&mut self, _heights: &mut dyn FnMut() -> Vec<(usize, f32)>) -> bool {
        false
    }

    /// An auto item measured `height` in this pass; the items after it move.
    fn set_height(&mut self, _at: usize, _height: f32) {}

    /// Whether the items are as wide as they measure themselves. A layout that asks for widths places the items
    /// from their measured ideal and minimum widths (`set_width`), so every item must be built and measured: its
    /// `visible` lists all items, and the collection does not virtualise it. Its items sit side by side, so where the
    /// collection's width comes from its rows (a room that does not bound it) it is their ideal widths' sum.
    fn auto_widths(&self) -> bool {
        false
    }

    /// An auto-width item measured `ideal` and `min` width. The values of the previous pass arrive before
    /// placement and the current pass's during it; the items after it move.
    fn set_width(&mut self, _at: usize, _ideal: f32, _min: f32) {}

    /// The viewport and scroll offset the grid view describes. Layouts without a grid ignore it.
    fn set_view(&mut self, _viewport: Vec2, _offset: ScrollPos) {}

    /// Item `at` is as wide as it measured, `width` from the start edge, in a layout that gives every item one width;
    /// `None` gives it that width again. Its rect and its hit test take the width. Layouts of other widths ignore it.
    fn set_fit(&mut self, _at: usize, _width: Option<f32>) {}
}

/// Lines (rows or columns) with a default size, the lines whose size differs and their prefix sums, so the start
/// of a line and the line at a position are a binary search over the differing lines only: a sheet of 1,048,576
/// rows or 16,384 columns of which a few differ stores a few entries. Starts and sizes are `f64`, so the last of a
/// million rows places exactly. A size of `0.0` hides the line. Sizes are in points at 100 % zoom; the owner of a
/// zoom multiplies them.
///
/// An index may hold no line (`count() == 0`); `at` and `span` then find nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct LineIndex {
    default: f64,
    count: u32,
    /// (line, its start, its size), sorted by line.
    lines: Vec<(u32, f64, f64)>,
}

impl LineIndex {
    /// `count` lines of `size` each (negative or NaN sizes count as `0.0`).
    pub fn uniform(size: f32, count: u32) -> Self {
        Self::from_sorted(size, count, std::iter::empty())
    }

    /// `custom`: the lines whose size isn't `default` (`0.0` for a hidden line); `count` lines in all (1,048,576
    /// rows and 16,384 columns in Excel). Lines at or past `count` are ignored.
    pub fn new(custom: &BTreeMap<u32, f32>, default: f32, count: u32) -> Self {
        Self::from_sorted(default, count, custom.iter().map(|(&line, &size)| (line, size)))
    }

    /// One line per size, in order; the lines at `default` are not stored.
    fn from_sizes(sizes: impl IntoIterator<Item = f32>, default: f32) -> Self {
        let default_size = f64::from(default.max(0.0));
        let mut custom = Vec::new();
        let mut count = 0u32;
        for size in sizes {
            if f64::from(size.max(0.0)) != default_size {
                custom.push((count, size));
            }
            let Some(next) = count.checked_add(1) else { break };
            count = next;
        }
        Self::from_sorted(default, count, custom)
    }

    /// `custom` is sorted by line.
    fn from_sorted(default: f32, count: u32, custom: impl IntoIterator<Item = (u32, f32)>) -> Self {
        let mut index = Self { default: f64::from(default.max(0.0)), count, lines: Vec::new() };
        index.lines.extend(
            custom
                .into_iter()
                .take_while(|&(line, _)| line < count)
                .map(|(line, size)| (line, 0.0, f64::from(size.max(0.0))))
                .filter(|&(_, _, size)| size != index.default),
        );
        index.restart(0);
        index
    }

    /// Recomputes the starts of the stored lines from entry `from` on.
    fn restart(&mut self, from: usize) {
        let default = self.default;
        let mut before = from.checked_sub(1).and_then(|k| self.lines.get(k)).copied();
        for entry in self.lines.iter_mut().skip(from) {
            entry.1 = match before {
                Some((line, start, size)) => start + size + f64::from(entry.0 - line - 1) * default,
                None => f64::from(entry.0) * default,
            };
            before = Some(*entry);
        }
    }

    /// Gives `line` the size `size`; the lines after it move. A line at or past `count` is ignored.
    pub fn set(&mut self, line: u32, size: f32) {
        if line >= self.count {
            return;
        }
        let size = f64::from(size.max(0.0));
        let start = self.start(line);
        match self.lines.binary_search_by(|entry| entry.0.cmp(&line)) {
            Ok(i) if size == self.default => {
                self.lines.remove(i);
                self.restart(i);
            }
            Ok(i) => {
                self.lines[i].2 = size;
                self.restart(i + 1);
            }
            Err(_) if size == self.default => {}
            Err(i) => {
                self.lines.insert(i, (line, start, size));
                self.restart(i + 1);
            }
        }
    }

    /// `set` for many lines at once: one restart instead of one per line.
    fn set_all(&mut self, changes: &[(u32, f32)]) {
        let mut sizes: BTreeMap<u32, f64> = self.lines.iter().map(|&(line, _, size)| (line, size)).collect();
        for &(line, size) in changes.iter().filter(|(line, _)| *line < self.count) {
            sizes.insert(line, f64::from(size.max(0.0)));
        }
        let default = self.default;
        self.lines = sizes.into_iter().filter(|&(_, size)| size != default).map(|(line, size)| (line, 0.0, size)).collect();
        self.restart(0);
    }

    /// The start of `line`: the sum of the sizes before it. A line past the last one continues at the default size.
    pub fn start(&self, line: u32) -> f64 {
        match self.lines.binary_search_by(|entry| entry.0.cmp(&line)) {
            Ok(i) => self.lines.get(i).map_or(0.0, |entry| entry.1),
            Err(i) => match i.checked_sub(1).and_then(|k| self.lines.get(k)) {
                Some(&(before, start, size)) => start + size + f64::from(line - before - 1) * self.default,
                None => f64::from(line) * self.default,
            },
        }
    }

    /// The end of `line`: its start plus its size.
    pub fn end(&self, line: u32) -> f64 {
        self.start(line) + self.size(line)
    }

    /// The size of `line`; `0.0` for a hidden line, the default for a line with no custom size.
    pub fn size(&self, line: u32) -> f64 {
        match self.lines.binary_search_by(|entry| entry.0.cmp(&line)) {
            Ok(i) => self.lines.get(i).map_or(self.default, |entry| entry.2),
            Err(_) => self.default,
        }
    }

    /// Whether `line` exists and has a size above zero.
    pub fn shown(&self, line: u32) -> bool {
        line < self.count && self.size(line) > 0.0
    }

    /// The line holding `pos`: line 0 for a negative or NaN position, the last line past the end. A hidden line
    /// holds no position; the next shown line is returned instead.
    pub fn at(&self, pos: f64) -> u32 {
        if pos.is_nan() || pos <= 0.0 {
            return 0;
        }
        let last = self.count.saturating_sub(1);
        let after = self.lines.partition_point(|entry| entry.1 <= pos);
        let (first, first_start) = match after.checked_sub(1).and_then(|k| self.lines.get(k)) {
            Some(&(line, start, size)) if pos < start + size => return line.min(last),
            Some(&(line, start, size)) => (line + 1, start + size),
            None => (0, 0.0),
        };
        if self.default <= 0.0 {
            return first.min(last);
        }
        let line = f64::from(first) + ((pos - first_start) / self.default).floor();
        if line >= f64::from(self.count) { last } else { line as u32 }
    }

    /// The lines that intersect `from..to`, ascending. A hidden line inside the range is in the range and has no
    /// extent of its own; one at either end is not. Empty for an empty or reversed range and past the last line.
    pub fn span(&self, from: f64, to: f64) -> Range<u32> {
        if from.is_nan() || to.is_nan() || to <= from {
            return 0..0;
        }
        let from = from.max(0.0);
        if from >= self.total() {
            return 0..0;
        }
        let first = self.at(from);
        let last = self.starting_before(to);
        first..last.max(first)
    }

    /// The number of lines that start before `pos`.
    fn starting_before(&self, pos: f64) -> u32 {
        let after = self.lines.partition_point(|entry| entry.1 < pos);
        let (first, first_start) = match after.checked_sub(1).and_then(|k| self.lines.get(k)) {
            Some(&(line, start, size)) => (line + 1, start + size),
            None => (0, 0.0),
        };
        if first_start >= pos {
            return first;
        }
        let next = self.lines.get(after).map_or(self.count, |entry| entry.0);
        if self.default <= 0.0 {
            return next;
        }
        let between = ((pos - first_start) / self.default).ceil();
        (f64::from(first) + between).min(f64::from(next)) as u32
    }

    /// The number of lines.
    pub fn count(&self) -> u32 {
        self.count
    }

    /// The sum of all sizes: where the line after the last would start.
    pub fn total(&self) -> f64 {
        self.start(self.count)
    }
}

/// The line number of item `at`; items past `u32::MAX` clamp there.
fn line_of(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// The rows of a `SpanLayout::sized` layout: their extents, and which of them take their measured height.
#[derive(Clone, Debug)]
struct Sized {
    lines: LineIndex,
    /// Which rows are auto-height, or `None` for an indexed source with all auto-height rows.
    auto: Option<Vec<bool>>,
}

/// Rows of equal height, optionally split into columns: lists, popup lists, tab strips and timeline tracks.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SpanLayout {
    /// Height of one row.
    pub row_h: f32,
    /// Number of rows.
    pub count: usize,
    /// Width of one row.
    pub width: f32,
    /// The columns with their widths, from the start edge.
    pub columns: Vec<(ColumnKey, f32)>,
    /// Whether the rows form a tree: arrows expand, collapse and step to the parent.
    pub tree: bool,
    /// The strip before the first column, outside every column (`set_column_lead`).
    column_lead: f32,
    rows: Option<Sized>,
    /// The rows as wide as they measured (`set_fit`), by position.
    fits: BTreeMap<usize, f32>,
    /// Columns of fixed-width cells the rows flow into once the width holds two (`flow`).
    flow: Option<ColumnFlow>,
    /// Lines of fixed-width cells the rows wrap into under full-width heads once the width holds two (`wrap_under_heads`).
    wrap: Option<HeadWrap>,
    /// Counts the changes to the row heights and to `wrap`, so the cached lines know when they are stale.
    revision: u64,
    /// The lines the rows wrap into, as last worked out: a keyboard move asks for every line's length, and working
    /// them out reads every row's height.
    wrapped: WrapCache,
}

/// What the wrapped lines were worked out from: the public sizes and the revision of the heights and the wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WrapKey {
    count: usize,
    width: u32,
    row_h: u32,
    revision: u64,
}

/// The cached wrapped lines of a `SpanLayout`. A clone starts empty, so two layouts never share one.
#[derive(Debug, Default)]
struct WrapCache(Mutex<Option<(WrapKey, Option<Arc<Wrapping>>)>>);

impl Clone for WrapCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Rows that wrap into lines of fixed-width cells, a head taking a line of its own: what
/// `SpanLayout::wrap_under_heads` sets.
#[derive(Clone, Debug, PartialEq)]
struct HeadWrap {
    cell: f32,
    gap: f32,
    /// Per row: whether it is a head, which takes a whole line.
    heads: Vec<bool>,
}

/// Where a wrapping layout puts its rows: the cell pitch and width, and the first row of each line.
#[derive(Clone, Debug)]
struct Wrapping {
    pitch: f32,
    cell: f32,
    starts: Vec<usize>,
    /// The top of each line, and the bottom of the last after them.
    tops: Vec<f64>,
}

impl Wrapping {
    /// The line row `at` is on.
    fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|&start| start <= at).saturating_sub(1)
    }

    /// The rows of `line`.
    fn rows(&self, line: usize, count: usize) -> Range<usize> {
        let start = self.starts.get(line).copied().unwrap_or(count);
        start..self.starts.get(line + 1).copied().unwrap_or(count)
    }
}

/// Rows that flow into columns of fixed-width cells: what `SpanLayout::flow` sets.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ColumnFlow {
    cell: f32,
    gap: f32,
    view: f32,
    /// The most rows the view shows, whatever its height (`flow_rows`).
    most: Option<usize>,
}

/// Where a flowing layout puts its rows: rows per column, the row pitch and the column pitch.
#[derive(Clone, Copy, Debug)]
struct Flowing {
    rows: usize,
    row_h: f32,
    pitch: f32,
    cell: f32,
}

impl SpanLayout {
    /// One row of `row_h` per entry of `source`, `width` wide, with no columns.
    pub fn new<K>(source: &dyn DisplayOrder<K>, width: f32, row_h: f32) -> Self {
        Self {
            row_h,
            count: source.len(),
            width,
            columns: Vec::new(),
            tree: false,
            column_lead: 0.0,
            rows: None,
            fits: BTreeMap::new(),
            flow: None,
            wrap: None,
            revision: 0,
            wrapped: WrapCache::default(),
        }
    }

    /// Rows as tall as `source` says: `Height` and `Rect` are the app's, `Aspect` follows the width, and `Auto`
    /// rows take `row_h` until the item step feeds their measured height.
    pub fn sized<K>(source: &dyn ItemSource<K>, width: f32, row_h: f32) -> Self {
        if source.indexed_auto_rows() {
            let mut layout = Self::new(source, width, row_h);
            layout.rows = Some(Sized { lines: LineIndex::uniform(row_h, line_of(layout.count)), auto: None });
            return layout;
        }
        let hints: Vec<SizeHint> = (0..source.len()).map(|at| source.size_hint(at)).collect();
        let lines = LineIndex::from_sizes(
            hints.iter().map(|hint| match *hint {
                SizeHint::Height(height) => height,
                SizeHint::Rect(size) => size.y,
                SizeHint::Aspect(aspect) if aspect > 0.0 => width / aspect,
                _ => row_h,
            }),
            row_h,
        );
        let auto = hints.iter().map(|hint| matches!(hint, SizeHint::Auto)).collect();
        Self {
            row_h,
            count: hints.len(),
            width,
            columns: Vec::new(),
            tree: false,
            column_lead: 0.0,
            rows: Some(Sized { lines, auto: Some(auto) }),
            fits: BTreeMap::new(),
            flow: None,
            wrap: None,
            revision: 0,
            wrapped: WrapCache::default(),
        }
    }

    /// The width of row `at`: the rows', or less where it is as wide as it measured.
    fn width_of(&self, at: usize) -> f32 {
        self.fits.get(&at).map_or(self.width, |fit| fit.min(self.width))
    }

    fn top(&self, at: usize) -> f64 {
        match &self.rows {
            Some(rows) => rows.lines.start(line_of(at.min(self.count))),
            None => at as f64 * f64::from(self.row_h),
        }
    }

    fn height(&self, at: usize) -> f32 {
        match &self.rows {
            Some(rows) if at < self.count => rows.lines.size(line_of(at)) as f32,
            _ => self.row_h,
        }
    }

    /// The columns with their widths, from the start edge.
    #[must_use]
    pub fn columns(mut self, columns: Vec<(ColumnKey, f32)>) -> Self {
        ItemLayout::set_columns(&mut self, &columns);
        self
    }

    /// Rows that expand and collapse.
    #[must_use]
    pub fn tree(mut self) -> Self {
        self.tree = true;
        self
    }

    /// Rows that flow into columns of cells `cell` wide and `gap` apart once the width holds two of them, in a view
    /// `view_height` high. The rows fill a column top to bottom, then the next one to the right. A column holds the
    /// rows the view shows, or more where the columns the width holds would not hold every row then; the cells keep
    /// their width and the space after the last column stays empty. Narrower than two cells, or with no finite view
    /// height, the rows stack across the whole width as before. The rows are as tall as the first one.
    #[must_use]
    pub fn flow(mut self, cell: f32, gap: f32, view_height: f32) -> Self {
        let valid = cell.is_finite() && cell > 0.0 && gap.is_finite() && gap >= 0.0 && view_height.is_finite() && view_height >= 0.0;
        self.flow = valid.then_some(ColumnFlow { cell, gap, view: view_height, most: None });
        self
    }

    /// A flowing layout whose view shows at most `rows` rows, however high it is: its columns are as tall as the
    /// rows it shows, at the rows' own height. No effect on rows that do not `flow`.
    #[must_use]
    pub fn flow_rows(mut self, rows: usize) -> Self {
        if let Some(flow) = &mut self.flow {
            flow.most = Some(rows);
        }
        self
    }

    /// Rows that wrap into lines of cells `cell` wide and `gap` apart once the width holds two of them: the rows fill a
    /// line from the start edge, then the next line down, and a row `heads` marks (a group's head) takes a whole line
    /// of its own, so the rows under it start a new line. Narrower than two cells, the rows stack across the whole
    /// width as before. A line is as tall as its tallest row. Arrows move through the lines as a ragged grid, and a head
    /// with rows under it opens and closes as a tree's group does (`NavShape::RaggedTree`).
    #[must_use]
    pub fn wrap_under_heads(mut self, cell: f32, gap: f32, heads: Vec<bool>) -> Self {
        let valid = cell.is_finite() && cell > 0.0 && gap.is_finite() && gap >= 0.0;
        self.wrap = valid.then_some(HeadWrap { cell, gap, heads });
        self.revision += 1;
        self
    }

    /// The lines the rows wrap into, when they wrap: worked out once per change of the sizes, heights or wrap.
    fn wrapping(&self) -> Option<Arc<Wrapping>> {
        self.wrap.as_ref()?;
        let key = WrapKey { count: self.count, width: self.width.to_bits(), row_h: self.row_h.to_bits(), revision: self.revision };
        let mut cache = self.wrapped.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((cached, wrapping)) = cache.as_ref()
            && *cached == key
        {
            return wrapping.clone();
        }
        let wrapping = self.wrap_lines().map(Arc::new);
        *cache = Some((key, wrapping.clone()));
        wrapping
    }

    /// Works out the lines the rows wrap into, when they wrap.
    fn wrap_lines(&self) -> Option<Wrapping> {
        let wrap = self.wrap.as_ref()?;
        if self.count == 0 {
            return None;
        }
        let allowed = ((self.width + wrap.gap) / (wrap.cell + wrap.gap)).floor();
        if !allowed.is_finite() || allowed < 2.0 {
            return None;
        }
        let columns = allowed as usize;
        let head = |at: usize| wrap.heads.get(at).copied().unwrap_or(false);
        let (mut starts, mut tops) = (Vec::new(), vec![0.0]);
        let mut at = 0;
        while at < self.count {
            starts.push(at);
            let end =
                if head(at) { at + 1 } else { (at..self.count).take(columns).take_while(|&row| !head(row)).last().map_or(at + 1, |last| last + 1) };
            let tallest = (at..end).map(|row| self.height(row)).fold(0.0_f32, f32::max);
            tops.push(tops.last().copied().unwrap_or(0.0) + f64::from(tallest));
            at = end;
        }
        Some(Wrapping { pitch: wrap.cell + wrap.gap, cell: wrap.cell, starts, tops })
    }

    /// Whether row `at` is a head of a wrapping layout.
    fn is_head(&self, at: usize) -> bool {
        self.wrap.as_ref().is_some_and(|wrap| wrap.heads.get(at).copied().unwrap_or(false))
    }

    /// The columns the rows flow into, when they flow.
    fn flowing(&self) -> Option<Flowing> {
        let flow = self.flow?;
        if self.count == 0 {
            return None;
        }
        let allowed = ((self.width + flow.gap) / (flow.cell + flow.gap)).floor();
        if !allowed.is_finite() || allowed < 2.0 {
            return None;
        }
        let row_h = self.height(0);
        if row_h.is_nan() || row_h <= 0.0 {
            return None;
        }
        let fit = (flow.view / row_h).floor() as usize;
        let shown = flow.most.map_or(fit, |most| fit.min(most)).min(self.count).max(1);
        let rows = shown.max(self.count.div_ceil(allowed as usize));
        Some(Flowing { rows, row_h, pitch: flow.cell + flow.gap, cell: flow.cell })
    }
}

impl ItemLayout for SpanLayout {
    fn content_size(&self) -> ScrollPos {
        if let Some(wrap) = self.wrapping() {
            return ScrollPos { x: f64::from(self.width), y: wrap.tops.last().copied().unwrap_or(0.0) };
        }
        let height = self.flowing().map_or_else(|| self.top(self.count), |flow| flow.rows as f64 * f64::from(flow.row_h));
        ScrollPos { x: f64::from(self.width), y: height }
    }

    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        let bottom = offset.y + f64::from(view.y);
        if let Some(wrap) = self.wrapping() {
            for line in 0..wrap.starts.len() {
                if wrap.tops[line] < bottom && wrap.tops[line + 1] > offset.y {
                    out.extend(wrap.rows(line, self.count));
                }
            }
            return;
        }
        if let Some(flow) = self.flowing() {
            let h = f64::from(flow.row_h);
            let first = ((offset.y / h).floor().max(0.0) as usize).min(flow.rows);
            let last = ((bottom / h).ceil().max(0.0) as usize).min(flow.rows);
            for column in 0..self.count.div_ceil(flow.rows) {
                let start = column * flow.rows;
                out.extend((start + first..start + last).take_while(|&at| at < self.count));
            }
            return;
        }
        if let Some(rows) = &self.rows {
            let span = rows.lines.span(offset.y, bottom);
            out.extend(span.start as usize..(span.end as usize).min(self.count));
            return;
        }
        let h = f64::from(self.row_h);
        let first = (offset.y / h).floor().max(0.0) as usize;
        let last = ((bottom / h).ceil().max(0.0) as usize).min(self.count);
        out.extend(first..last);
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        if let Some(wrap) = self.wrapping() {
            let line = wrap.line_of(at);
            let top = (wrap.tops[line] - offset.y) as f32;
            let height = (wrap.tops[line + 1] - wrap.tops[line]) as f32;
            if self.is_head(at) {
                return Rect::from_min_size(Pos2::new(-(offset.x as f32), top), Vec2::new(self.width, height));
            }
            let column = at.saturating_sub(wrap.starts[line]);
            let left = (column as f64 * f64::from(wrap.pitch) - offset.x) as f32;
            return Rect::from_min_size(Pos2::new(left, top), Vec2::new(wrap.cell, height));
        }
        if let Some(flow) = self.flowing() {
            let (column, row) = (at / flow.rows, at % flow.rows);
            let top = (row as f64 * f64::from(flow.row_h) - offset.y) as f32;
            let left = (column as f64 * f64::from(flow.pitch) - offset.x) as f32;
            return Rect::from_min_size(Pos2::new(left, top), Vec2::new(flow.cell, flow.row_h));
        }
        let top = (self.top(at) - offset.y) as f32;
        Rect::from_min_size(Pos2::new(-(offset.x as f32), top), Vec2::new(self.width_of(at), self.height(at)))
    }

    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let y = f64::from(point.y) + offset.y;
        if let Some(wrap) = self.wrapping() {
            let x = f64::from(point.x) + offset.x;
            if x < 0.0 || y < 0.0 || x >= f64::from(self.width) {
                return None;
            }
            let line = wrap.tops.partition_point(|&top| top <= y).checked_sub(1).filter(|&line| line < wrap.starts.len())?;
            let rows = wrap.rows(line, self.count);
            if self.is_head(rows.start) {
                return Some(rows.start);
            }
            let column = (x / f64::from(wrap.pitch)).floor();
            let inside = x - column * f64::from(wrap.pitch) < f64::from(wrap.cell);
            let at = rows.start.checked_add(column as usize)?;
            return (inside && rows.contains(&at)).then_some(at);
        }
        if let Some(flow) = self.flowing() {
            let x = f64::from(point.x) + offset.x;
            if x < 0.0 || y < 0.0 {
                return None;
            }
            let column = (x / f64::from(flow.pitch)).floor();
            let row = (y / f64::from(flow.row_h)).floor() as usize;
            let inside = x - column * f64::from(flow.pitch) < f64::from(flow.cell) && row < flow.rows;
            let at = (column as usize).checked_mul(flow.rows).and_then(|start| start.checked_add(row));
            return at.filter(|&at| inside && at < self.count);
        }
        let at = match &self.rows {
            Some(rows) => (0.0..rows.lines.total()).contains(&y).then(|| rows.lines.at(y) as usize).filter(|&at| at < self.count),
            None => {
                let at = (y / f64::from(self.row_h)).floor();
                (at >= 0.0 && (at as usize) < self.count).then_some(at as usize)
            }
        };
        // A row as wide as it measured takes no point past its end.
        at.filter(|&at| !self.fits.contains_key(&at) || f64::from(point.x) + offset.x < f64::from(self.width_of(at)))
    }

    fn column_count(&self) -> usize {
        self.columns.len()
    }

    fn column_key(&self, index: usize) -> Option<ColumnKey> {
        self.columns.get(index).map(|(key, _)| key.clone())
    }

    fn column_at(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        column_under(self.columns.iter().map(|(_, width)| *width), f64::from(point.x) + offset.x - f64::from(self.column_lead))
    }

    fn column_extent(&self, index: usize) -> Option<Range<f64>> {
        let (_, width) = self.columns.get(index).filter(|(_, width)| *width > 0.0)?;
        let start = f64::from(self.column_lead) + self.columns[..index].iter().map(|(_, width)| f64::from(*width)).sum::<f64>();
        Some(start..start + f64::from(*width))
    }

    fn is_auto(&self, at: usize) -> bool {
        self.rows.as_ref().is_some_and(|rows| rows.auto.as_ref().map_or(at < self.count, |auto| auto.get(at).copied().unwrap_or(false)))
    }

    fn measured(&mut self, heights: &dyn Fn(usize) -> Option<f32>) {
        self.revision += 1;
        if let Some(rows) = &mut self.rows {
            let count = rows.auto.as_ref().map_or(self.count, Vec::len);
            let changes: Vec<(u32, f32)> = (0..count)
                .filter(|&at| rows.auto.as_ref().is_none_or(|auto| auto[at]))
                .filter_map(|at| heights(at).map(|height| (line_of(at), height)))
                .collect();
            rows.lines.set_all(&changes);
        }
    }

    fn measured_indexed(&mut self, heights: &mut dyn FnMut() -> Vec<(usize, f32)>) -> bool {
        let Some(rows) = self.rows.as_mut().filter(|rows| rows.auto.is_none()) else { return false };
        self.revision += 1;
        let mut heights = heights();
        heights.sort_unstable_by_key(|&(at, _)| at);
        rows.lines = LineIndex::from_sorted(self.row_h, line_of(self.count), heights.into_iter().map(|(at, height)| (line_of(at), height)));
        true
    }

    fn set_height(&mut self, at: usize, height: f32) {
        if self.is_auto(at)
            && let Some(rows) = &mut self.rows
        {
            rows.lines.set(line_of(at), height);
            self.revision += 1;
        }
    }

    fn set_fit(&mut self, at: usize, width: Option<f32>) {
        match width {
            Some(width) => self.fits.insert(at, width),
            None => self.fits.remove(&at),
        };
    }

    fn row_len(&self, row: usize) -> Option<usize> {
        let wrap = self.wrapping()?;
        (row < wrap.starts.len()).then(|| wrap.rows(row, self.count).len())
    }

    fn nav(&self) -> NavShape {
        if self.wrapping().is_some() {
            return NavShape::RaggedTree;
        }
        match self.flowing() {
            Some(flow) => NavShape::column_flow(flow.rows),
            None if self.tree => NavShape::Tree,
            None => NavShape::Flat,
        }
    }

    /// Rows are as wide as their columns where those together are wider than the rows: the collection scrolls sideways.
    fn set_columns(&mut self, columns: &[(ColumnKey, f32)]) {
        self.columns = columns.to_vec();
        self.width = self.width.max(self.column_lead + columns.iter().map(|(_, width)| width).sum::<f32>());
    }

    fn set_column_lead(&mut self, lead: f32) {
        self.column_lead = lead.max(0.0);
        self.width = self.width.max(self.column_lead + self.columns.iter().map(|(_, width)| width).sum::<f32>());
    }

    fn cells(&self, at: usize, offset: ScrollPos, out: &mut Vec<(ColumnKey, Rect)>) {
        let row = self.rect(at, offset);
        let mut along = self.column_lead;
        for (key, w) in &self.columns {
            let x = row.left() + along;
            out.push((key.clone(), Rect::from_min_size(Pos2::new(x, row.top()), Vec2::new(*w, row.height()))));
            along += w;
        }
    }
}

/// The position of the column holding content-x `x`, for columns of `widths` from the start edge.
fn column_under(widths: impl Iterator<Item = f32>, x: f64) -> Option<usize> {
    let mut left = 0.0;
    for (index, width) in widths.enumerate() {
        left += f64::from(width);
        if x < left {
            return (x >= 0.0).then_some(index);
        }
    }
    None
}

/// Equal tiles that wrap at the width: tile grids, preset grids, font cards and swatch grids.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct TileLayout {
    /// The size of one tile.
    pub tile: Vec2,
    /// The space between tiles, on both axes.
    pub gap: f32,
    /// The space between the rows of tiles where it is not `gap`.
    pub row_gap: Option<f32>,
    /// Number of tiles.
    pub count: usize,
    /// The width the tiles wrap in.
    pub width: f32,
    /// A column count the user set, which replaces the count the width allows.
    pub fixed_columns: Option<usize>,
    /// The number of tiles the content keeps height for, when there are fewer.
    pub room_for: usize,
    /// Where the arrows go at the row ends and at the first and last rows.
    pub nav: TileNav,
}

/// How the arrows move over a [`TileLayout`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TileNav {
    /// Left and Right wrap to the row before or after: tiles read as one flowing list.
    #[default]
    Wrapped,
    /// The arrows stop at the row ends and at the first and last rows: a fixed grid such as a pad bank.
    Bounded,
}

impl TileLayout {
    /// One tile of `tile` per entry of `source`, `gap` apart, wrapping at `width`.
    pub fn new<K>(source: &dyn DisplayOrder<K>, width: f32, tile: Vec2, gap: f32) -> Self {
        Self { tile, gap, row_gap: None, count: source.len(), width, fixed_columns: None, room_for: 0, nav: TileNav::Wrapped }
    }

    /// The rows of tiles `gap` apart (at least 0), whatever the space between the tiles of a row.
    pub fn row_gap(mut self, gap: f32) -> Self {
        self.row_gap = Some(gap.max(0.0));
        self
    }

    /// Keeps the content as tall as the rows of `tiles` tiles, so it does not grow while a shorter list fills up.
    pub fn room_for(mut self, tiles: usize) -> Self {
        self.room_for = tiles;
        self
    }

    /// Exactly `columns` tiles per row, whatever the width (a user setting; at least one).
    pub fn in_columns(mut self, columns: usize) -> Self {
        self.fixed_columns = Some(columns.max(1));
        self
    }

    /// How the arrows move over the tiles.
    pub fn nav(mut self, nav: TileNav) -> Self {
        self.nav = nav;
        self
    }

    /// Tiles per row: the user's count, else what the width allows; at least one.
    pub fn columns(&self) -> usize {
        if let Some(columns) = self.fixed_columns {
            return columns;
        }
        (((self.width + self.gap) / (self.tile.x + self.gap)).floor() as usize).max(1)
    }

    fn rows(&self) -> usize {
        self.count.div_ceil(self.columns())
    }

    fn pitch(&self) -> Vec2 {
        Vec2::new(self.tile.x + self.gap, self.tile.y + self.row_gap.unwrap_or(self.gap))
    }
}

impl ItemLayout for TileLayout {
    fn content_size(&self) -> ScrollPos {
        let rows = self.count.max(self.room_for).div_ceil(self.columns()) as f64;
        let height = if rows == 0.0 { 0.0 } else { rows * f64::from(self.pitch().y) - f64::from(self.row_gap.unwrap_or(self.gap)) };
        ScrollPos { x: f64::from(self.width), y: height }
    }

    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        let pitch = f64::from(self.pitch().y);
        let first = (offset.y / pitch).floor().max(0.0) as usize;
        let last = (((offset.y + f64::from(view.y)) / pitch).ceil().max(0.0) as usize).min(self.rows());
        let columns = self.columns();
        out.extend(first * columns..(last * columns).min(self.count));
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        let columns = self.columns();
        let pitch = self.pitch();
        let x = (at % columns) as f32 * pitch.x - offset.x as f32;
        let y = ((at / columns) as f64 * f64::from(pitch.y) - offset.y) as f32;
        Rect::from_min_size(Pos2::new(x, y), self.tile)
    }

    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let pitch = self.pitch();
        let (x, y) = (f64::from(point.x) + offset.x, f64::from(point.y) + offset.y);
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (column, row) = ((x / f64::from(pitch.x)) as usize, (y / f64::from(pitch.y)) as usize);
        let inside = x - column as f64 * f64::from(pitch.x) < f64::from(self.tile.x) && y - row as f64 * f64::from(pitch.y) < f64::from(self.tile.y);
        let at = row * self.columns() + column;
        (inside && column < self.columns() && at < self.count).then_some(at)
    }

    fn nav(&self) -> NavShape {
        match self.nav {
            TileNav::Wrapped => NavShape::wrapped_grid(self.columns()),
            TileNav::Bounded => NavShape::bounded_grid(self.columns()),
        }
    }
}

/// The least and greatest zoom of a sheet (10 %…400 %).
pub const SHEET_ZOOM: RangeInclusive<f32> = 0.1..=4.0;

/// Rows of a sheet: one position per row, each split into the sheet's columns, over one [`LineIndex`] for the rows
/// and one for the columns. A row or column has its own size at 100 %, and a size of `0.0` hides it. The first
/// rows and columns can stay in view while the others scroll, and everything is multiplied by the zoom
/// ([`SHEET_ZOOM`]). The line indexes are the only owner of line positions: a million rows by 16,384 columns place
/// and hit exactly, because rows and columns are computed in `f64` and only the lines in the viewport are visited.
///
/// The scroll offset is in zoomed content units and counts the frozen bands: a scrolled row or column with the
/// content position `p` sits at `p - offset`, so it slides under the frozen band when it passes it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SheetLayout {
    rows: LineIndex,
    columns: LineIndex,
    /// The keys of a sheet built with `new`; a sheet built with `lines` keys its columns by position.
    keys: Option<Vec<ColumnKey>>,
    frozen_columns: u32,
    frozen_rows: u32,
    zoom: f32,
    grid: Option<GridView>,
}

impl SheetLayout {
    /// A row of `row_h` per entry of `source`, split into `columns`, each with its key and width.
    pub fn new<K>(source: &dyn DisplayOrder<K>, row_h: f32, columns: Vec<(ColumnKey, f32)>) -> Self {
        let default = columns.first().map_or(0.0, |(_, width)| *width);
        let widths = LineIndex::from_sizes(columns.iter().map(|(_, width)| *width), default);
        let keys = columns.into_iter().map(|(key, _)| key).collect();
        let rows = LineIndex::uniform(row_h, line_of(source.len()));
        Self { rows, columns: widths, keys: Some(keys), frozen_columns: 0, frozen_rows: 0, zoom: 1.0, grid: None }
    }

    /// A sheet with the size of every row and column in `rows` and `columns`, at 100 % zoom. A column's key is
    /// [`ColumnKey::index`] of its position.
    pub fn lines(rows: LineIndex, columns: LineIndex) -> Self {
        Self { rows, columns, keys: None, frozen_columns: 0, frozen_rows: 0, zoom: 1.0, grid: None }
    }

    /// The first `count` columns stay in view while the others scroll.
    #[must_use]
    pub fn frozen(mut self, count: usize) -> Self {
        self.frozen_columns = line_of(count);
        self
    }

    /// The first `count` rows stay in view while the others scroll. Hidden rows among them take no room.
    #[must_use]
    pub fn frozen_rows(mut self, count: u32) -> Self {
        self.frozen_rows = count;
        self
    }

    /// Every row height and column width is multiplied by `zoom`, clamped to [`SHEET_ZOOM`].
    #[must_use]
    pub fn zoom(mut self, zoom: f32) -> Self {
        self.zoom = zoom.max(*SHEET_ZOOM.start()).min(*SHEET_ZOOM.end());
        self
    }

    /// The row extents at 100 %.
    pub fn rows(&self) -> &LineIndex {
        &self.rows
    }

    /// The column extents at 100 %.
    pub fn columns(&self) -> &LineIndex {
        &self.columns
    }

    fn zoom_factor(&self) -> f64 {
        f64::from(self.zoom)
    }

    /// The zoomed height of the frozen rows.
    fn band(&self) -> f64 {
        self.rows.start(self.frozen_rows.min(self.rows.count())) * self.zoom_factor()
    }

    /// The zoomed width of the frozen columns.
    fn frozen_width(&self) -> f64 {
        self.columns.start(self.frozen_columns.min(self.columns.count())) * self.zoom_factor()
    }

    /// The row at the zoomed content position `y`, if there is a shown one.
    fn row_at(&self, y: f64) -> Option<usize> {
        let at = y / self.zoom_factor();
        (0.0..self.rows.total()).contains(&at).then(|| self.rows.at(at)).filter(|&row| self.rows.shown(row)).map(|row| row as usize)
    }

    /// The sections of a viewport scrolled to `offset_x`: the frozen columns at the start edge, then the scrolling
    /// columns that intersect the rest of the viewport. Edges are viewport-relative x positions, for those columns
    /// only; a hidden column among them has the same edge on both sides.
    fn sections(&self, viewport: Vec2, offset_x: f64) -> GridView {
        let zoom = self.zoom_factor();
        let edge = |column: u32, shift: f64| (self.columns.start(column) * zoom - shift) as f32;
        let frozen = self.frozen_columns.min(self.columns.count());
        let frozen_w = edge(frozen, 0.0);
        let mut sections = Vec::new();
        if frozen > 0 {
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(frozen_w, viewport.y));
            sections.push(GridSection::new(rect, 0..frozen, (0..=frozen).map(|column| edge(column, 0.0)).collect()));
        }
        let span = self.columns.span((offset_x + f64::from(frozen_w)) / zoom, (offset_x + f64::from(viewport.x)) / zoom);
        let first = span.start.max(frozen);
        if first < span.end {
            let edges: Vec<f32> = (first..=span.end).map(|column| edge(column, offset_x)).collect();
            let (start, stop) = (edges[0].max(frozen_w), edges[edges.len() - 1].min(viewport.x));
            let rect = Rect::from_min_max(Pos2::new(start, 0.0), Pos2::new(stop.max(start), viewport.y));
            sections.push(GridSection::new(rect, first..span.end, edges));
        }
        GridView::new(sections)
    }
}

impl ItemLayout for SheetLayout {
    fn content_size(&self) -> ScrollPos {
        let zoom = self.zoom_factor();
        ScrollPos { x: self.columns.total() * zoom, y: self.rows.total() * zoom }
    }

    /// The shown frozen rows, then the shown scrolled rows that intersect the viewport below the frozen band.
    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        let frozen = self.frozen_rows.min(self.rows.count());
        out.extend((0..frozen).filter(|&row| self.rows.shown(row)).map(|row| row as usize));
        let zoom = self.zoom_factor();
        let span = self.rows.span((offset.y + self.band()) / zoom, (offset.y + f64::from(view.y)) / zoom);
        out.extend((span.start.max(frozen)..span.end).filter(|&row| self.rows.shown(row)).map(|row| row as usize));
    }

    /// A frozen row ignores `offset.y`; a scrolled row sits at its content position minus the offset.
    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        let (row, zoom) = (line_of(at), self.zoom_factor());
        let content = self.rows.start(row) * zoom;
        let top = if row < self.frozen_rows { content } else { content - offset.y };
        let height = (self.rows.size(row) * zoom) as f32;
        // A row spans the columns the view shows, from the view's left edge: a row as wide as the whole sheet (16,384
        // columns) is never a row's rect. Before a view is set the view is empty and the row has no width.
        let right = self.grid.as_ref().and_then(|grid| grid.sections.last()).and_then(|section| section.edges.last()).copied().unwrap_or(0.0);
        Rect::from_min_size(Pos2::new(0.0, top as f32), Vec2::new(right, height))
    }

    /// The frozen band is checked first: a point in it finds the frozen row under it, whatever the scroll.
    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let y = f64::from(point.y);
        self.row_at(if self.frozen_rows > 0 && y < self.band() { y } else { y + offset.y })
    }

    fn shown(&self, at: usize) -> bool {
        self.rows.shown(line_of(at))
    }

    fn nav(&self) -> NavShape {
        NavShape::Cell
    }

    /// The cells of the shown columns in the grid view; all shown columns before a view was set. A hidden column has
    /// no cell.
    fn cells(&self, at: usize, offset: ScrollPos, out: &mut Vec<(ColumnKey, Rect)>) {
        let row = self.rect(at, offset);
        let mut cell = |column: u32, left: f32, right: f32| {
            if self.columns.shown(column)
                && let Some(key) = self.column_key(column as usize)
            {
                out.push((key, Rect::from_min_max(Pos2::new(left, row.top()), Pos2::new(right, row.bottom()))));
            }
        };
        if let Some(grid) = &self.grid {
            for section in &grid.sections {
                for (edge, column) in section.columns.clone().enumerate() {
                    cell(column, section.edges[edge], section.edges[edge + 1]);
                }
            }
            return;
        }
        let zoom = self.zoom_factor();
        for column in 0..self.columns.count() {
            let (left, right) = (self.columns.start(column) * zoom, self.columns.end(column) * zoom);
            cell(column, row.left() + left as f32, row.left() + right as f32);
        }
    }

    fn grid(&self) -> Option<&GridView> {
        self.grid.as_ref()
    }

    fn first_navigable(&self) -> usize {
        (self.frozen_rows as usize).min(self.rows.count() as usize)
    }

    fn frozen_band(&self, at: usize) -> f32 {
        if at < self.frozen_rows as usize { 0.0 } else { self.band() as f32 }
    }

    fn set_view(&mut self, viewport: Vec2, offset: ScrollPos) {
        self.grid = Some(self.sections(viewport, offset.x));
    }

    fn column_count(&self) -> usize {
        self.columns.count() as usize
    }

    fn column_shown(&self, index: usize) -> bool {
        u32::try_from(index).is_ok_and(|index| self.columns.shown(index))
    }

    fn column_key(&self, index: usize) -> Option<ColumnKey> {
        match &self.keys {
            Some(keys) => keys.get(index).cloned(),
            None => (index < self.column_count()).then(|| ColumnKey::index(line_of(index))),
        }
    }

    fn column_at(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let x = if self.frozen_columns > 0 && f64::from(point.x) < self.frozen_width() { f64::from(point.x) } else { f64::from(point.x) + offset.x };
        let at = x / self.zoom_factor();
        (0.0..self.columns.total())
            .contains(&at)
            .then(|| self.columns.at(at))
            .filter(|&column| self.columns.shown(column))
            .map(|column| column as usize)
    }

    fn column_extent(&self, index: usize) -> Option<Range<f64>> {
        let column = u32::try_from(index).ok().filter(|&column| self.columns.shown(column))?;
        let zoom = self.zoom_factor();
        Some(self.columns.start(column) * zoom..self.columns.end(column) * zoom)
    }

    fn frozen_columns(&self) -> usize {
        self.frozen_columns.min(self.columns.count()) as usize
    }
}

/// Items at positions the document stores: a freeform bin or a node graph.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FreeLayout {
    /// One rect per item, in content coordinates.
    pub rects: Vec<Rect>,
}

impl FreeLayout {
    /// Items at `rects`, in content coordinates.
    pub fn new(rects: Vec<Rect>) -> Self {
        Self { rects }
    }
}

impl ItemLayout for FreeLayout {
    fn mirrors(&self) -> bool {
        false
    }

    fn content_size(&self) -> ScrollPos {
        let size = self.rects.iter().fold(Rect::NOTHING, |all, r| all.union(*r)).size();
        ScrollPos { x: f64::from(size.x.max(0.0)), y: f64::from(size.y.max(0.0)) }
    }

    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        let viewport = Rect::from_min_size(Pos2::ZERO, view);
        out.extend((0..self.rects.len()).filter(|&i| self.rect(i, offset).intersects(viewport)));
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        let shift = Vec2::new(-(offset.x as f32), -(offset.y as f32));
        self.rects.get(at).map_or(Rect::NOTHING, |r| r.translate(shift))
    }

    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        (0..self.rects.len()).rev().find(|&i| self.rect(i, offset).contains(point))
    }

    fn nav(&self) -> NavShape {
        NavShape::Spatial
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(rows: LineIndex, columns: LineIndex) -> SheetLayout {
        SheetLayout::lines(rows, columns)
    }

    #[test]
    fn a_full_size_sheet_with_a_tall_and_a_hidden_line_places_and_hits_its_last_cell_exactly() {
        let rows = LineIndex::new(&BTreeMap::from([(5, 60.0), (7, 0.0)]), 20.0, 1_048_576);
        let columns = LineIndex::new(&BTreeMap::from([(3, 0.0)]), 80.0, 16_384);
        let mut layout = sheet(rows, columns);
        let (total, view) = (layout.content_size(), Vec2::new(200.0, 100.0));
        assert_eq!((total.y, total.x), (20_971_540.0, 1_310_640.0));
        let offset = ScrollPos { x: total.x - 200.0, y: total.y - 100.0 };
        layout.set_view(view, offset);
        assert_eq!(layout.rect(1_048_575, offset).top(), 80.0);
        assert_eq!(layout.hit(Pos2::new(10.0, 90.0), offset), Some(1_048_575));
        assert_eq!(layout.column_at(Pos2::new(190.0, 90.0), offset), Some(16_383));
        let mut cells = Vec::new();
        layout.cells(1_048_575, offset, &mut cells);
        let last = cells.last().expect("the viewport holds cells");
        assert_eq!((last.0.clone(), last.1.left(), last.1.width()), (ColumnKey::index(16_383), 120.0, 80.0));
        let mut shown = Vec::new();
        layout.visible(offset, view, &mut shown);
        assert_eq!(shown, (1_048_571..1_048_576).collect::<Vec<_>>(), "only the viewport's rows");
        shown.clear();
        layout.visible(ScrollPos { x: 0.0, y: 170.0 }, Vec2::new(100.0, 30.0), &mut shown);
        assert_eq!(shown, vec![6, 8], "the hidden row takes no place");
        assert!(!layout.shown(7) && layout.shown(6));
        assert_eq!(layout.hit(Pos2::new(1.0, 5.0), ScrollPos { x: 0.0, y: 180.0 }), Some(8));
    }

    /// A column's extent is where the layout hits it, at any scroll and zoom: from its start up to its end, which is the
    /// start of the next shown column. A hidden column and one past the last have none.
    #[test]
    fn a_column_extent_is_where_its_cells_are_hit() {
        let keys = [0_u32, 1];
        let source = crate::item_source::keyed(&keys, |key| *key);
        let widths = [30.0, 0.0, 50.0, 20.0].into_iter().enumerate().map(|(at, width)| (ColumnKey::index(at as u32), width)).collect();
        let mut spans = SpanLayout::new(&source, 200.0, 24.0).columns(widths);
        spans.set_column_lead(16.0);
        let columns = LineIndex::new(&BTreeMap::from([(1, 0.0), (2, 50.0)]), 30.0, 4);
        let zoomed = sheet(LineIndex::uniform(20.0, 2), columns).frozen(1).zoom(2.0);
        let layouts: [(&dyn ItemLayout, usize); 2] = [(&spans, 0), (&zoomed, 1)];
        for (layout, frozen) in layouts {
            assert_eq!(layout.frozen_columns(), frozen);
            let extents: Vec<_> = (0..5).filter_map(|column| Some((column, layout.column_extent(column)?))).collect();
            assert_eq!(extents.iter().map(|(column, _)| *column).collect::<Vec<_>>(), [0, 2, 3]);
            for pair in extents.windows(2) {
                assert_eq!(pair[0].1.end, pair[1].1.start, "{pair:?}");
            }
            for (column, extent) in extents {
                // A frozen column is hit where it stands, the others where the scroll moved them.
                let scroll = if column < frozen { 0.0 } else { 7.0 };
                let hit = |x: f64| layout.column_at(Pos2::new((x - scroll) as f32, 5.0), ScrollPos { x: 7.0, y: 0.0 });
                assert_eq!((hit(extent.start + 8.0), hit(extent.end - 1.0)), (Some(column), Some(column)), "{extent:?}");
            }
        }
    }

    /// 21 rows of cells 191 wide, 1 apart, 24 high: under two cells and the gap the rows stack across the width; from
    /// there they keep the cell width and fill columns as tall as the view, more columns as the view gets shorter, and
    /// one narrow column when every row fits.
    #[test]
    fn span_rows_flow_into_fixed_columns_once_the_width_holds_two_cells() {
        let keys: Vec<u8> = (0..21).collect();
        let source = crate::item_source::keyed(&keys, |key| *key);
        let at = |layout: &SpanLayout, row: usize| layout.rect(row, ScrollPos::default());
        let flowing = |width: f32, shown: f32| SpanLayout::new(&source, width, 24.0).flow(191.0, 1.0, shown * 24.0);

        let narrow = flowing(381.0, 12.0);
        assert_eq!(at(&narrow, 0).width(), 381.0, "under two cells the rows fill the width");
        assert!(at(&narrow, 20).top() > at(&narrow, 0).top() && narrow.nav() == NavShape::Flat);

        let two = flowing(385.0, 12.0);
        let (first, beside, foot) = (at(&two, 0), at(&two, 12), at(&two, 11));
        assert!(first.width() < 385.0 / 2.0, "the cells keep their width: {first:?}");
        assert!(beside.top() == first.top() && beside.left() > first.right(), "row 13 heads the second column: {beside:?}");
        assert!(foot.left() == first.left() && foot.top() > first.top(), "row 12 closes the first column: {foot:?}");
        assert_eq!(two.hit(beside.center(), ScrollPos::default()), Some(12));
        assert_eq!(two.hit(Pos2::new(first.right() + 0.5, first.center().y), ScrollPos::default()), None, "the gap is no row");

        let short = flowing(749.0, 5.0);
        let heads: Vec<usize> = (0..21).filter(|&row| at(&short, row).top() == at(&short, 0).top()).collect();
        assert_eq!(heads, vec![0, 7, 14], "three columns of seven rows");
        assert!(short.content_size().y > 5.0 * 24.0, "the view scrolls to the columns' last rows");
        let mut shown = Vec::new();
        short.visible(ScrollPos::default(), Vec2::new(749.0, 5.0 * 24.0), &mut shown);
        assert!(shown.contains(&14) && !shown.contains(&6), "the view shows the top of every column: {shown:?}");

        let tall = flowing(749.0, 30.0);
        assert!(at(&tall, 0).width() < 749.0 / 2.0 && at(&tall, 20).left() == at(&tall, 0).left(), "one column at the cell width");

        let capped = flowing(749.0, 30.0).flow_rows(7);
        let heads: Vec<usize> = (0..21).filter(|&row| at(&capped, row).top() == at(&capped, 0).top()).collect();
        assert_eq!(heads, vec![0, 7, 14], "a view capped at seven rows flows into columns of seven, however tall");

        let few = crate::item_source::keyed(&keys[..3], |key| *key);
        let three = SpanLayout::new(&few, 749.0, 24.0).flow(191.0, 1.0, 30.0 * 24.0).flow_rows(7);
        let items = at(&three, 2).bottom() - at(&three, 0).top();
        assert!(three.content_size().y <= f64::from(items), "fewer rows than the cap take no more height than they need");
    }

    /// Two groups of rows under their heads, cells 191 wide and 1 apart: under two cells the rows stack as before; from
    /// there each head takes a line of its own and the rows under it wrap across as many cells as the width holds,
    /// the next head starting a new line. Hits, the visible rows and the arrows follow the lines.
    #[test]
    fn span_rows_wrap_under_their_heads_once_the_width_holds_two_cells() {
        // Head 0 with rows 1..=5, head 6 with rows 7..=8.
        let keys: Vec<u8> = (0..9).collect();
        let source = crate::item_source::keyed(&keys, |key| *key);
        let heads: Vec<bool> = keys.iter().map(|&key| key == 0 || key == 6).collect();
        let at = |layout: &SpanLayout, row: usize| layout.rect(row, ScrollPos::default());
        let wrapping = |width: f32| SpanLayout::new(&source, width, 24.0).wrap_under_heads(191.0, 1.0, heads.clone());

        let narrow = wrapping(381.0);
        assert_eq!(at(&narrow, 1).width(), 381.0, "under two cells the rows fill the width");
        assert!(at(&narrow, 2).top() > at(&narrow, 1).top() && narrow.nav() != NavShape::RaggedTree);

        let three = wrapping(576.0);
        let (head, first, beside, third, next) = (at(&three, 0), at(&three, 1), at(&three, 2), at(&three, 3), at(&three, 4));
        assert_eq!(head.width(), 576.0, "a head takes the whole line");
        assert!(first.top() > head.top() && first.width() == 191.0, "the rows start under their head, a cell wide");
        assert!(beside.top() == first.top() && beside.left() > first.right(), "the next row stands beside it");
        assert!(third.top() == first.top() && next.top() > first.top() && next.left() == first.left(), "three a line, then the next line");
        let (second_head, under) = (at(&three, 6), at(&three, 7));
        assert!(second_head.top() > at(&three, 5).top() && second_head.width() == 576.0, "the next head starts a new line");
        assert!(under.top() > second_head.top() && under.left() == first.left(), "its rows start a line of their own");
        assert_eq!(three.content_size().y, f64::from(at(&three, 8).bottom()), "the content ends with the last line");

        assert_eq!(three.hit(beside.center(), ScrollPos::default()), Some(2));
        assert_eq!(three.hit(Pos2::new(first.right() + 0.5, first.center().y), ScrollPos::default()), None, "the gap is no row");
        assert_eq!(three.hit(Pos2::new(500.0, head.center().y), ScrollPos::default()), Some(0), "a head takes its whole line");
        assert_eq!(three.hit(Pos2::new(500.0, at(&three, 4).center().y), ScrollPos::default()), None, "past a short line's last row");
        let mut shown = Vec::new();
        three.visible(ScrollPos { x: 0.0, y: f64::from(first.top()) }, Vec2::new(576.0, 24.0), &mut shown);
        assert_eq!(shown, vec![1, 2, 3], "one line in view shows its rows");
        assert_eq!(three.nav(), NavShape::RaggedTree);
        let lines: Vec<usize> = (0..).map_while(|line| three.row_len(line)).collect();
        assert_eq!(lines, vec![1, 3, 2, 1, 2], "the lines: a head, three rows, two, a head, two");
    }

    /// The wrapped lines are worked out once and kept: a row measured taller, or a new width, moves the lines at once.
    #[test]
    fn wrapped_lines_follow_a_measured_height_and_a_new_width() {
        let keys: Vec<u8> = (0..9).collect();
        let source = crate::item_source::keyed(&keys, |key| *key);
        let heads: Vec<bool> = keys.iter().map(|&key| key == 0 || key == 6).collect();
        let at = |layout: &SpanLayout, row: usize| layout.rect(row, ScrollPos::default());
        let mut layout = SpanLayout::sized(&source, 576.0, 24.0).wrap_under_heads(191.0, 1.0, heads);
        let (line, next) = (at(&layout, 1), at(&layout, 4));
        layout.set_height(2, 60.0);
        assert!(at(&layout, 1).height() > line.height(), "the line is as tall as its taller row now");
        assert!(at(&layout, 4).top() > next.top(), "and the next line moves down");
        let lines: Vec<usize> = (0..).map_while(|line| layout.row_len(line)).collect();
        layout.width = 767.0;
        let wider: Vec<usize> = (0..).map_while(|line| layout.row_len(line)).collect();
        assert_ne!(wider, lines, "a wider layout takes more rows a line");
    }

    /// A row as wide as it measured is that wide from the start edge and takes no point past its end; the rows around
    /// it keep the layout's width, and `None` gives it that width again.
    #[test]
    fn a_fitted_span_row_is_as_wide_as_it_measured_and_hit_only_inside() {
        let mut layout = SpanLayout::new(&crate::item_source::keyed(&[0_u8, 1, 2], |key| *key), 300.0, 20.0);
        layout.set_fit(1, Some(60.0));
        let (row, other) = (layout.rect(1, ScrollPos::default()), layout.rect(2, ScrollPos::default()));
        assert!(row.width() < other.width() && row.left() == other.left(), "the row is narrower from the start edge: {row:?} {other:?}");
        assert_eq!(layout.hit(Pos2::new(row.center().x, row.center().y), ScrollPos::default()), Some(1), "inside the row hits it");
        assert_eq!(layout.hit(Pos2::new(row.right() + 10.0, row.center().y), ScrollPos::default()), None, "past its end hits nothing");
        assert_eq!(layout.hit(Pos2::new(row.right() + 10.0, other.center().y), ScrollPos::default()), Some(2), "the next row keeps its width");
        layout.set_fit(1, None);
        assert_eq!(layout.rect(1, ScrollPos::default()).width(), other.width(), "None gives the row the layout's width again");
    }
}
