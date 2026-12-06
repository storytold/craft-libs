//! Permission ranges (Restrict Editing exceptions, ECMA-376-1:2016 §17.13.7.1–2) as a story is
//! read. The markers pair as the file pairs them ([`PermPairs`]), whatever the reader moves or
//! drops, and a range limited to table columns keeps its columns only while they authorise the
//! cells they authorise in the file ([`Reader::check_columns`]), so that what the reader moves and
//! drops doesn't make a range cover text or cells its pair of markers doesn't cover in the file.

use std::collections::{BTreeSet, HashMap, HashSet};

use craft_wordmodel::walk::{each_para, each_para_mut};

use super::{Arc, Block, Blocks, El, InlineObject, Reader, StoryCtx, Table, children_of_choice, looked};

/// Most permission markers one story's pairing takes in; later ones are dropped when read.
const MAX_MARKS: usize = 200_000;

/// Most model ids one read gives out: to starts, and to ends that close none. Later starts are
/// dropped, and so are later ends that close none.
const MAX_PERMS: u32 = 100_000;

/// Most cells one read looks at to check its column ranges ([`Reader::check_columns`]); a range
/// past them is dropped.
pub(crate) const MAX_COLUMN_CHECKS: usize = 1 << 24;

/// The file's own pairing of a story's permission markers, made before the story is read: in
/// document order, an end closes the latest start before it with its `w:id` that no end has
/// closed yet, as [`craft_wordmodel::Document::perm_ranges`] pairs a model's. A text box's markers
/// are its own story's; of alternate content, only the branch the reader reads counts. The ids are
/// compared as the file spells them: a permission's `w:id` is an `ST_String` (ECMA-376-1:2016
/// §17.13.7.2), so `"a "` and `"a"` are two ids, and so are an empty one and none at all.
///
/// The reader gives each start an id of its own, and an end the id of the start the file pairs it
/// with, or one no start has. So in the model an end closes no start but its own, however the
/// reader moved or dropped the markers around it.
#[derive(Default)]
pub struct PermPairs {
    /// Each marker's place in document order, by its element's address in the parsed part (the
    /// tree doesn't change while its story is read).
    places: HashMap<usize, u32>,
    marks: Vec<Mark>,
}

/// A permission marker in [`PermPairs`].
#[derive(Clone, Copy, Default)]
struct Mark {
    /// The marker the file pairs it with: a start's end, an end's start.
    partner: Option<u32>,
    /// A start read while another start with its `w:id` is open, or open while another is read.
    contested: bool,
    /// A start the reader read: the model id it gave it.
    id: Option<u32>,
    /// A start the reader kept (not dropped for naming no editor and no group).
    kept: bool,
    /// A start the reader dropped with its end.
    dropped: bool,
}

impl PermPairs {
    /// The pairing of the markers under `root`, the element whose blocks are the story's.
    pub fn of(root: &El) -> PermPairs {
        let mut pairs = PermPairs::default();
        pairs.walk(root, &mut HashMap::new(), 0);
        pairs
    }

    fn walk<'a>(&mut self, e: &'a El, open: &mut HashMap<Option<&'a str>, Vec<u32>>, depth: usize) {
        if depth > crate::xml::MAX_DEPTH {
            return;
        }
        for k in e.els() {
            match k.name.as_str() {
                "w:permStart" | "w:permEnd" => self.mark(k, open),
                "w:txbxContent" => {}
                "mc:AlternateContent" => {
                    if let Some(c) = children_of_choice(k) {
                        self.walk(c, open, depth + 1);
                    }
                }
                _ => self.walk(k, open, depth + 1),
            }
        }
    }

    fn mark<'a>(&mut self, e: &'a El, open: &mut HashMap<Option<&'a str>, Vec<u32>>) {
        let Some(at) = u32::try_from(self.marks.len()).ok().filter(|_| self.marks.len() < MAX_MARKS) else { return };
        let stack = open.entry(e.attr("w:id")).or_default();
        let mut mark = Mark::default();
        if e.name == "w:permStart" {
            // With two or more open, each is contested already.
            if let [only] = stack.as_slice()
                && let Some(m) = self.marks.get_mut(*only as usize)
            {
                m.contested = true;
            }
            mark.contested = !stack.is_empty();
            stack.push(at);
        } else if let Some(start) = stack.pop() {
            mark.partner = Some(start);
            if let Some(m) = self.marks.get_mut(start as usize) {
                m.partner = Some(at);
            }
        }
        self.places.insert(address(e), at);
        self.marks.push(mark);
    }

    fn place(&self, e: &El) -> Option<u32> {
        self.places.get(&address(e)).copied()
    }

    fn get(&self, at: u32) -> Option<Mark> {
        self.marks.get(at as usize).copied()
    }

    fn update(&mut self, at: u32, f: impl FnOnce(&mut Mark)) {
        if let Some(m) = self.marks.get_mut(at as usize) {
            f(m);
        }
    }
}

fn address(e: &El) -> usize {
    std::ptr::from_ref(e).addr()
}

/// A table being read (see [`StoryCtx::open_tables`]).
pub struct TableFrame {
    /// Its number among the story's tables.
    number: u32,
    /// Where the reader is among the rows the file gives it: `2k` before row `k` (between rows,
    /// or before the first), `2k + 1` in row `k`.
    pub at: usize,
    /// The column ranges started in it, by the model id of their start, in the order read: with
    /// any, its rows' grids are kept ([`RowGrid`]), and its own are all it checks.
    pub ranges: Vec<u32>,
    /// Its first cell has taken the markers waiting before it ([`Reader::hold_column_starts`]).
    pub opened: bool,
}

impl TableFrame {
    pub fn new(number: u32) -> TableFrame {
        TableFrame { number, at: 0, ranges: Vec::new(), opened: false }
    }
}

/// The starts of ranges limited to columns that a table has passed, each with any end of its own
/// read after it, waiting for the next paragraph at their own level (a story's, or a cell's): see
/// [`Reader::hold_column_starts`]. `starts`: their ids.
#[derive(Default)]
pub struct Held {
    markers: Vec<InlineObject>,
    starts: HashSet<u32>,
}

impl Held {
    pub fn is_empty(&self) -> bool {
        self.markers.is_empty()
    }

    /// The markers, for a paragraph to take.
    pub fn take(&mut self) -> Vec<InlineObject> {
        self.starts.clear();
        std::mem::take(&mut self.markers)
    }
}

/// A range limited to columns, as the file gives it: its columns, the table its start was read in
/// (none outside tables), and the first and last of that table's rows it covers.
pub struct ColumnRange {
    cols: [u32; 2],
    table: Option<u32>,
    /// The row its start was read in, or the row after it when read between rows.
    from: usize,
    /// When its end was read in that table: the row it was read in, or the row before it when
    /// read between rows (`None`: before the first row).
    to: Option<Option<usize>>,
}

/// A row of a table with a column range: as the file grids it, and as the reader keeps it.
pub struct RowGrid {
    /// Its place among the file's rows, and among the rows kept.
    pub file: usize,
    pub kept: usize,
    /// Each cell the reader takes in, by its place among the row's cells: the first grid column
    /// and the number of columns the file gives it.
    pub cells: Vec<(u64, u64)>,
    /// The file cell (its place in `cells`) of each cell kept.
    pub kept_cells: Vec<usize>,
}

/// The rows of a table with a column range, and the columns the file gives the table: its grid's,
/// or its widest row's.
#[derive(Default)]
pub struct Grids {
    pub rows: Vec<RowGrid>,
    pub file_cols: u64,
}

/// What becomes of a column range when its table is read.
enum Verdict {
    Keep,
    Cols([u32; 2]),
    Drop,
}

impl Reader<'_> {
    /// A `w:permStart`: it gets an id of its own. Dropped, so that nothing of it can widen what
    /// is editable:
    /// - one whose columns are there but aren't column numbers ([`perm_cols`]), and its end;
    /// - one read in a table's structure (`w:tbl`, `w:tr` or a wrapper there) that has no `w:id`
    ///   (the attribute is required: the file pairs it with nothing), that the file gives no end,
    ///   or that is read while another start with its `w:id` is open (which end closes which is
    ///   then unclear), and its end. Such starts were dropped before markers there were read.
    pub(super) fn perm_start(&mut self, sc: &mut StoryCtx, e: &El, structural: bool) -> Option<InlineObject> {
        let at = sc.pairs.place(e)?;
        let mark = sc.pairs.get(at)?;
        let file_id = e.attr("w:id");
        let cols = match perm_cols(e) {
            Ok(cols) if !structural || (file_id.is_some() && mark.partner.is_some() && !mark.contested) => cols,
            _ => {
                sc.pairs.update(at, |m| m.dropped = true);
                return None;
            }
        };
        if self.next_perm >= MAX_PERMS {
            return None;
        }
        let n = self.next_perm;
        self.next_perm += 1;
        self.perm_ids.insert(file_id.map(str::to_string));
        sc.pairs.update(at, |m| m.id = Some(n));
        let text = |a: &str| e.attr(a).filter(|v| v.len() <= 256).unwrap_or("").to_string();
        let (group, editor) = (text("w:edGrp"), text("w:ed"));
        if group.is_empty() && editor.is_empty() {
            return None;
        }
        sc.pairs.update(at, |m| m.kept = true);
        if structural {
            self.relocated_perms.insert(n);
        }
        if let Some(cols) = cols {
            let frame = sc.open_tables.last_mut();
            let (table, from) = frame.map_or((None, 0), |f| {
                f.ranges.push(n);
                (Some(f.number), f.at / 2)
            });
            sc.columns.insert(n, ColumnRange { cols, table, from, to: None });
        }
        Some(InlineObject::PermStart { id: n, group, editor, cols })
    }

    /// A `w:permEnd`: the id of the start the file pairs it with, when the reader read that start
    /// (and didn't drop it with its end); then it closes that start and no other. One that closes
    /// no start read: in a table's structure, where nothing was read before, it is dropped; in a
    /// paragraph or between blocks it is kept as before, when the reader has read a start with its
    /// `w:id`, but under an id no start has, so it can't close one. One in a table's structure
    /// without a `w:id` is dropped too: the file pairs it with nothing.
    pub(super) fn perm_end(&mut self, sc: &mut StoryCtx, e: &El, structural: bool) -> Option<InlineObject> {
        let at = sc.pairs.place(e)?;
        let file_id = e.attr("w:id");
        if structural && file_id.is_none() {
            return None;
        }
        let start = sc.pairs.get(at).and_then(|m| m.partner).and_then(|p| sc.pairs.get(p));
        match start {
            Some(Mark { dropped: true, .. }) => None,
            Some(Mark { id: Some(id), kept, .. }) if kept || !structural => {
                if let Some(range) = sc.columns.get_mut(&id) {
                    range.to = sc.open_tables.iter().find(|f| Some(f.number) == range.table).map(|f| (f.at / 2).checked_sub(1 - f.at % 2));
                }
                Some(InlineObject::PermEnd { id })
            }
            _ if structural || !self.perm_ids.contains(&file_id.map(str::to_string)) || self.next_perm >= MAX_PERMS => None,
            _ => {
                let n = self.next_perm;
                self.next_perm += 1;
                Some(InlineObject::PermEnd { id: n })
            }
        }
    }

    /// When the read ends, drop, start and end, the permission ranges [`Self::perm_start`] and
    /// [`Self::check_columns`] marked, and the starts the reader read in a table's structure or
    /// held past a table that no end after them in their story closes: in every story, the
    /// notes' separators and continuation notice among them.
    pub(crate) fn finish_perms(&mut self) {
        if self.relocated_perms.is_empty() && self.perms_dropped.is_empty() {
            return;
        }
        let mut closed = HashSet::new();
        let relocated = &self.relocated_perms;
        let mut visit = |blocks: &Blocks| {
            let mut started = HashSet::new();
            for b in blocks {
                each_para(b, 0, &mut |p| {
                    for o in &p.objects {
                        match o {
                            InlineObject::PermStart { id, .. } if relocated.contains(id) => {
                                started.insert(*id);
                            }
                            InlineObject::PermEnd { id } if started.contains(id) => {
                                closed.insert(*id);
                            }
                            _ => {}
                        }
                    }
                });
            }
        };
        visit(&self.doc.body);
        self.doc.parts.values().for_each(|part| visit(&part.blocks));
        self.doc.glossary.iter().for_each(|entry| visit(&entry.blocks));
        for seps in [&self.doc.footnote_separators, &self.doc.endnote_separators] {
            [&seps.separator, &seps.continuation_separator, &seps.continuation_notice].into_iter().flatten().for_each(&mut visit);
        }
        let mut gone = std::mem::take(&mut self.perms_dropped);
        gone.extend(self.relocated_perms.iter().filter(|id| !closed.contains(*id)));
        if gone.is_empty() {
            return;
        }
        let drop_in = |blocks: &mut Blocks| {
            for b in blocks.iter_mut() {
                let mut any = false;
                each_para(b, 0, &mut |p| any |= p.objects.iter().any(|o| is_perm_of(o, &gone)));
                if !any {
                    continue;
                }
                each_para_mut(Arc::make_mut(b), 0, &mut |p| {
                    let len = craft_wordmodel::para::OBJ.len_utf8();
                    let at: Vec<(usize, usize)> =
                        p.objects_with_offsets().filter(|(_, o)| is_perm_of(o, &gone)).map(|(off, _)| (off, off + len)).collect();
                    // All in one walk: deleting them one by one walks the text before each again.
                    let _ = p.delete_ranges(&at);
                });
            }
        };
        drop_in(&mut self.doc.body);
        self.doc.parts.values_mut().for_each(|part| drop_in(&mut part.blocks));
        self.doc.glossary.iter_mut().for_each(|entry| drop_in(&mut entry.blocks));
        for seps in [&mut self.doc.footnote_separators, &mut self.doc.endnote_separators] {
            [&mut seps.separator, &mut seps.continuation_separator, &mut seps.continuation_notice].into_iter().flatten().for_each(&drop_in);
        }
    }

    /// The first cell of a table is about to take the markers waiting before the table (at the
    /// table's own level). The starts of ranges limited to columns among them stay out of it: their
    /// columns name the table they were read in (or none, read before a table at a story's own
    /// level), not this one. They wait on, each with any end of its own read after it, for the
    /// next paragraph at their own level ([`StoryCtx::held`], which any end read later of a start
    /// it holds joins too); the other markers keep their place in the text, and the cell takes
    /// them. Each waiting marker is looked at once here, by the first table it reaches that keeps
    /// a cell: those held wait apart, and the cell takes the rest.
    pub(super) fn hold_column_starts(&mut self, sc: &mut StoryCtx) {
        looked("markers waiting before tables", sc.pending.len());
        if sc.pending.is_empty() {
            return;
        }
        let mut rest = Vec::with_capacity(sc.pending.len());
        for o in std::mem::take(&mut sc.pending) {
            let hold = match &o {
                InlineObject::PermStart { id, cols: Some(_), .. } => {
                    self.relocated_perms.insert(*id);
                    sc.held.starts.insert(*id);
                    true
                }
                InlineObject::PermEnd { id } => sc.held.starts.contains(id),
                _ => false,
            };
            if hold { sc.held.markers.push(o) } else { rest.push(o) }
        }
        sc.pending = rest;
    }

    /// When a table is read (`table`; `None` when it kept no row): each column range that started
    /// in it (`ids`, its [`TableFrame::ranges`]) keeps its columns only while they authorise, in
    /// the model, the cells they authorise in the file that the reader kept (see
    /// [`ColumnRange`]), in the same rows, and name columns the table has exactly when they did in
    /// the file. The reader cuts rows, cells and columns past its limits, and spans and
    /// `w:gridBefore` with them, which moves cells to other columns. Failing that, the range takes
    /// the columns that authorise exactly those cells, when there are such; otherwise it is
    /// dropped, start and end. It is dropped too when its start isn't in one of the table's own
    /// cells, or its end is in the table when it wasn't in the file, or the other way round, or
    /// before its start. One pass over the table finds the markers, and one gives the starts their
    /// new columns; the table's width is worked out once.
    pub(super) fn check_columns(&mut self, sc: &StoryCtx, ids: &[u32], table: Option<&mut Table>, grids: &Grids) {
        looked("column ranges checked", ids.len());
        if ids.is_empty() {
            return;
        }
        let Some(table) = table else {
            self.perms_dropped.extend(ids);
            return;
        };
        let wanted: HashSet<u32> = ids.iter().copied().collect();
        let found = markers_in(table, &wanted);
        looked("cells measured for a table's width", table.rows.iter().map(|r| r.cells.len() + 1).sum());
        let width = table.cols() as u64;
        let mut new_cols = HashMap::new();
        for &id in ids {
            let Some(range) = sc.columns.get(&id) else { continue };
            let [start, end] = found.get(&id).copied().unwrap_or([None, None]);
            match column_verdict(table, grids, width, range, start, end, &mut self.column_checks) {
                Verdict::Keep => {}
                Verdict::Cols(cols) => {
                    new_cols.insert(id, cols);
                }
                Verdict::Drop => {
                    self.perms_dropped.insert(id);
                }
            }
        }
        set_cols(table, &new_cols);
    }
}

fn is_perm_of(o: &InlineObject, ids: &HashSet<u32>) -> bool {
    matches!(o, InlineObject::PermStart { id, .. } | InlineObject::PermEnd { id } if ids.contains(id))
}

/// See [`Reader::check_columns`]. `width`: the table's columns in the model ([`Table::cols`]).
/// `start` and `end`: where the range's markers are in the table, as (row, place in document
/// order), the start in one of its cells' own paragraphs.
fn column_verdict(
    table: &Table,
    grids: &Grids,
    width: u64,
    range: &ColumnRange,
    start: Option<(usize, usize)>,
    end: Option<(usize, usize)>,
    budget: &mut usize,
) -> Verdict {
    let Some((start_row, start_at)) = start else { return Verdict::Drop };
    let (to, end_row) = match (range.to, end) {
        (None, None) => return Verdict::Keep,
        (Some(to), Some((end_row, end_at))) if end_at > start_at => (to, end_row),
        _ => return Verdict::Drop,
    };
    let want = match to {
        Some(to) if to >= range.from => file_cells(grids, range.from, to, range.cols, budget),
        _ => Some(BTreeSet::new()),
    };
    let (Some(want), Some(got)) = (want, model_cells(table, start_row, end_row, range.cols, budget)) else { return Verdict::Drop };
    let [a, b] = range.cols;
    let names = |cols: u64| a <= b && u64::from(b) < cols;
    if got == want && names(grids.file_cols) == names(width) {
        return Verdict::Keep;
    }
    let edges = want.iter().filter_map(|&(i, j)| {
        let c = table.rows.get(i)?.cells.get(j)?;
        let g = table.grid_col(i, j);
        Some((g, g + c.span() - 1))
    });
    let (Some(lo), Some(hi)) = edges
        .fold((None, None), |(lo, hi): (Option<usize>, Option<usize>), (g, e)| (Some(lo.map_or(g, |x| x.min(g))), Some(hi.map_or(e, |x| x.max(e)))))
    else {
        return Verdict::Drop;
    };
    let (Ok(lo), Ok(hi)) = (u32::try_from(lo), u32::try_from(hi)) else { return Verdict::Drop };
    match model_cells(table, start_row, end_row, [lo, hi], budget) {
        Some(got) if got == want => Verdict::Cols([lo, hi]),
        _ => Verdict::Drop,
    }
}

/// Whether a cell from grid column `g` over `span` columns is wholly inside columns `a` to `b`.
fn inside(g: u64, span: u64, [a, b]: [u32; 2]) -> bool {
    u64::from(a) <= g && g.saturating_add(span.max(1)) <= u64::from(b) + 1
}

/// The cells a range over columns `cols` authorises in the file's rows `from..=to`, as the file
/// grids them, that the reader kept: as (row, cell) in the model. `None` past the budget. The
/// rows are in the file's order, so only those from `from` to `to` are looked at.
fn file_cells(grids: &Grids, from: usize, to: usize, cols: [u32; 2], budget: &mut usize) -> Option<BTreeSet<(usize, usize)>> {
    let mut out = BTreeSet::new();
    let first = grids.rows.partition_point(|r| r.file < from);
    for row in grids.rows.get(first..).unwrap_or_default().iter().take_while(|r| r.file <= to) {
        looked("file rows checked", 1);
        *budget = budget.checked_sub(row.kept_cells.len())?;
        for (j, c) in row.kept_cells.iter().enumerate() {
            if row.cells.get(*c).is_some_and(|&(g, span)| inside(g, span, cols)) {
                out.insert((row.kept, j));
            }
        }
    }
    Some(out)
}

/// The cells a range over columns `cols` authorises in the model's rows `from..=to`, as the model
/// grids them, from the row of the start to the row of the end. `None` past the budget.
fn model_cells(table: &Table, from: usize, to: usize, cols: [u32; 2], budget: &mut usize) -> Option<BTreeSet<(usize, usize)>> {
    let mut out = BTreeSet::new();
    for (i, row) in table.rows.iter().enumerate().take(to.saturating_add(1)).skip(from) {
        *budget = budget.checked_sub(row.cells.len())?;
        let mut g = row.first_grid();
        for (j, c) in row.cells.iter().enumerate() {
            if inside(g as u64, c.span() as u64, cols) {
                out.insert((i, j));
            }
            g += c.span();
        }
    }
    Some(out)
}

/// Where the starts and ends of the ranges `ids` are in `table`: a start in one of its cells' own
/// paragraphs (not in a table inside a cell), an end anywhere in it; as (row, place in document
/// order).
fn markers_in(table: &Table, ids: &HashSet<u32>) -> HashMap<u32, [Option<(usize, usize)>; 2]> {
    let mut out: HashMap<u32, [Option<(usize, usize)>; 2]> = HashMap::new();
    let mut at = 0;
    for (i, row) in table.rows.iter().enumerate() {
        for b in row.cells.iter().flat_map(|c| c.blocks.iter()) {
            let own = matches!(**b, Block::Para(_));
            each_para(b, 0, &mut |p| {
                for o in &p.objects {
                    at += 1;
                    match o {
                        InlineObject::PermStart { id, .. } if own && ids.contains(id) => out.entry(*id).or_default()[0] = Some((i, at)),
                        InlineObject::PermEnd { id } if ids.contains(id) => out.entry(*id).or_default()[1] = Some((i, at)),
                        _ => {}
                    }
                }
            });
        }
    }
    out
}

/// Give each range in `new_cols` its new columns, at its start in one of `table`'s cells' own
/// paragraphs: one pass over them.
fn set_cols(table: &mut Table, new_cols: &HashMap<u32, [u32; 2]>) {
    if new_cols.is_empty() {
        return;
    }
    let mine = |o: &InlineObject| matches!(o, InlineObject::PermStart { id, .. } if new_cols.contains_key(id));
    for b in table.rows.iter_mut().flat_map(|r| r.cells.iter_mut()).flat_map(|c| c.blocks.iter_mut()) {
        looked("cell blocks searched for starts", 1);
        if !matches!(&**b, Block::Para(p) if p.objects.iter().any(mine)) {
            continue;
        }
        if let Block::Para(p) = Arc::make_mut(b) {
            for o in &mut p.objects {
                if let InlineObject::PermStart { id, cols, .. } = o
                    && let Some(new) = new_cols.get(id)
                {
                    *cols = Some(*new);
                }
            }
            p.touch();
        }
    }
}

/// Whether a permission marker waiting for the next paragraph is of a range limited to columns:
/// its start, or the end of one read.
pub(super) fn column_marker_waits(sc: &StoryCtx) -> bool {
    !sc.held.is_empty()
        || sc.pending.iter().any(|o| match o {
            InlineObject::PermStart { cols, .. } => cols.is_some(),
            InlineObject::PermEnd { id } => sc.columns.contains_key(id),
            _ => false,
        })
}

/// A permission range's table columns (`w:colFirst`, `w:colLast`, ECMA-376-1:2016 §17.13.7.2),
/// zero-based, as the file gives them, so a save writes the same ones back: a pair in the wrong
/// order or past the table's last column stays as it is, for the code that enforces the range.
/// One of the two alone limits the range to that one column. `Err` when either is there but isn't
/// a column number the model holds: `ST_DecimalNumber` is an `xsd:integer`, and a negative one, or
/// one past `u32::MAX`, names no column. The range is then dropped, rather than read as one without
/// columns (which, in a table, applies to the entire table), and the other value isn't used alone.
fn perm_cols(e: &El) -> Result<Option<[u32; 2]>, ()> {
    let col = |a: &str| match e.attr(a) {
        None => Ok(None),
        Some(v) => v.trim_matches([' ', '\t', '\r', '\n']).parse::<i64>().ok().and_then(|n| u32::try_from(n).ok()).map(Some).ok_or(()),
    };
    Ok(match (col("w:colFirst")?, col("w:colLast")?) {
        (Some(first), Some(last)) => Some([first, last]),
        (Some(one), None) | (None, Some(one)) => Some([one, one]),
        (None, None) => None,
    })
}

#[cfg(test)]
mod tests {
    //! What placing the range markers read in tables' structure and checking the ranges limited to
    //! columns look at ([`super::super::work`]) grows no faster than the file: each test reads a
    //! file of a shape that once made some of it grow with the square of its size, at two sizes,
    //! and doubling the shape may at most double each kind of work.

    use std::collections::BTreeMap;
    use std::io::Write;
    use std::sync::Arc;

    use super::super::work;

    const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

    /// A package whose body is `body`, with a comment (`w:id` 0) for comment markers to name.
    fn package(body: &str) -> Vec<u8> {
        let rels =
            |inner: &str| format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inner}</Relationships>"#);
        let rel = |ty: &str, target: &str| {
            format!(r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="{target}"/>"#)
        };
        let files = [
            ("_rels/.rels", rels(&rel("officeDocument", "word/document.xml"))),
            ("word/document.xml", format!("<w:document {W_NS}><w:body>{body}</w:body></w:document>")),
            ("word/_rels/document.xml.rels", rels(&rel("comments", "comments.xml"))),
            ("word/comments.xml", format!(r#"<w:comments {W_NS}><w:comment w:id="0" w:author="A"><w:p/></w:comment></w:comments>"#)),
        ];
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in files {
            zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zw.write_all(text.as_bytes()).unwrap();
        }
        zw.finish().unwrap().into_inner()
    }

    fn cell(word: &str) -> String {
        format!("<w:tc><w:p><w:r><w:t>{word}</w:t></w:r></w:p></w:tc>")
    }

    fn table(cols: usize, rows: &str) -> String {
        format!(r#"<w:tbl><w:tblPr/><w:tblGrid>{}</w:tblGrid>{rows}</w:tbl>"#, r#"<w:gridCol w:w="400"/>"#.repeat(cols))
    }

    /// A start of a range limited to column `col`.
    fn column_start(id: usize, col: usize) -> String {
        format!(r#"<w:permStart w:id="{id}" w:ed="e{id}" w:colFirst="{col}" w:colLast="{col}"/>"#)
    }

    /// What reading `body` looks at, by kind, and the permission ranges it reads.
    fn read(body: &str) -> (BTreeMap<&'static str, u64>, usize) {
        work::take();
        let d = crate::read(&package(body)).unwrap();
        (work::take(), d.perm_ranges().len())
    }

    /// Reads `shape(n)` for two sizes: it gives `ranges(n)` permission ranges, looks at no fewer
    /// than `n` of each of `kinds`, and doubling `n` at most doubles each kind of work.
    fn grows_linearly(shape: impl Fn(usize) -> String, ranges: impl Fn(usize) -> usize, kinds: &[&str]) {
        const N: usize = 300;
        let ((small, a), (big, b)) = (read(&shape(N)), read(&shape(2 * N)));
        eprintln!("looked at for {N}: {small:?}\nfor {}: {big:?}", 2 * N);
        assert_eq!((a, b), (ranges(N), ranges(2 * N)), "the ranges read");
        let mut problems = Vec::new();
        for kind in kinds {
            if small.get(kind).copied().unwrap_or(0) < N as u64 {
                problems.push(format!("{kind}: {:?} looked at for {N}, the shape no longer reaches it", small.get(kind)));
            }
        }
        for (kind, &n) in &big {
            let m = small.get(kind).copied().unwrap_or(0);
            if n > 2 * m + 16 {
                problems.push(format!("{kind}: {m} looked at for {N}, {n} for {}", 2 * N));
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// Comment starts between rows with no cells, after a waiting permission range.
    fn rows_with_no_cells(n: usize) -> String {
        let rows = r#"<w:commentRangeStart w:id="0"/><w:tr/>"#.repeat(n);
        let waiting = r#"<w:permStart w:id="9" w:ed="pair"/><w:permEnd w:id="9"/>"#;
        let rows = format!("<w:tr>{}</w:tr>{waiting}{rows}<w:tr>{}</w:tr>", cell("a"), cell("b"));
        format!(r#"{}<w:p><w:r><w:t>after</w:t></w:r><w:commentRangeEnd w:id="0"/></w:p>"#, table(1, &rows))
    }

    /// One table after another, each with a range limited to its column.
    fn tables_each_with_a_range(n: usize) -> String {
        (0..n).map(|i| table(1, &format!(r#"<w:tr>{}{}<w:permEnd w:id="{i}"/></w:tr>"#, column_start(i, 0), cell("x"))) + "<w:p/>").collect()
    }

    /// A range limited to the first column in each row of a table of eight.
    fn a_range_in_each_row(n: usize) -> String {
        let row = |i| {
            format!(r#"<w:tr>{}{}<w:permEnd w:id="{i}"/></w:tr>"#, column_start(i, 0), (0..8).map(|c| cell(&format!("c{c}"))).collect::<String>())
        };
        table(8, &(0..n).map(row).collect::<String>()) + "<w:p/>"
    }

    /// Rows whose one cell `w:gridBefore` moves from column 64 to 63, each with a range over it.
    fn cells_moved_by_grid_before(n: usize) -> String {
        let row =
            |i| format!(r#"<w:tr><w:trPr><w:gridBefore w:val="64"/></w:trPr>{}{}<w:permEnd w:id="{i}"/></w:tr>"#, column_start(i, 64), cell("x"));
        table(65, &(0..n).map(row).collect::<String>()) + "<w:p/>"
    }

    /// A range limited to columns that starts before many tables that keep no row, each after a
    /// comment start.
    fn tables_with_no_rows(n: usize) -> String {
        let empty = format!(r#"<w:commentRangeStart w:id="0"/>{}"#, table(1, ""));
        let last = table(1, &format!("<w:tr>{}</w:tr>", cell("kept")));
        format!(
            r#"{}{}{last}<w:p><w:r><w:t>after</w:t></w:r><w:permEnd w:id="1"/><w:commentRangeEnd w:id="0"/></w:p>"#,
            column_start(1, 0),
            empty.repeat(n)
        )
    }

    /// Ranges limited to a column whose starts wait before a table and whose ends are in its first
    /// cell: the table holds the starts, and the read drops every range.
    fn held_then_dropped(n: usize) -> String {
        let starts: String = (0..n).map(|i| column_start(i, 0)).collect();
        let ends: String = (0..n).map(|i| format!(r#"<w:permEnd w:id="{i}"/>"#)).collect();
        format!(r#"{starts}{}<w:p/>"#, table(1, &format!(r#"<w:tr><w:tc><w:p>{ends}<w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr>"#)))
    }

    /// Ranges limited to a column that start in a table's first row and end between its rows,
    /// before a last row.
    fn ends_between_rows(n: usize) -> String {
        let starts: String = (0..n).map(|i| column_start(i, 0)).collect();
        let ends: String = (0..n).map(|i| format!(r#"<w:permEnd w:id="{i}"/>"#)).collect();
        table(1, &format!(r#"<w:tr><w:tc><w:p>{starts}<w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr>{ends}<w:tr>{}</w:tr>"#, cell("y"))) + "<w:p/>"
    }

    /// Ranges limited to a column from a table's first row to its second, for a split between the
    /// rows to cut.
    fn cut_by_a_split(n: usize) -> String {
        let starts: String = (0..n).map(|i| column_start(i, 0)).collect();
        let ends: String = (0..n).rev().map(|i| format!(r#"<w:permEnd w:id="{i}"/>"#)).collect();
        let row = |markers: &str| format!(r#"<w:tr><w:tc><w:p>{markers}<w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr>"#);
        table(1, &(row(&starts) + &row(&ends))) + "<w:p/>"
    }

    /// Split the body's first table between its first two rows: each range it cuts has a pair in
    /// each table.
    fn split_first_table(d: &mut craft_wordmodel::Document) {
        let before = d.perm_ranges().len();
        let mut ids = d.free_perm_ids();
        let Some(craft_wordmodel::Block::Table(t)) = d.body.first_mut().map(Arc::make_mut) else { panic!("the body starts with a table") };
        let tail = t.split_off(1, &mut ids);
        d.body.insert(1, Arc::new(craft_wordmodel::Block::Table(tail)));
        assert!(before > 0 && d.perm_ranges().len() == 2 * before, "{before} ranges cut, {} after", d.perm_ranges().len());
    }

    /// The work reading `body`, and then `then` on what it reads, takes: everything the reader
    /// counts it looks at ([`work`]), every kind together, and the model's steps
    /// ([`craft_wordmodel::work`]).
    fn total_work(body: &str, then: impl FnOnce(&mut craft_wordmodel::Document)) -> u64 {
        let package = package(body);
        work::take();
        let steps = craft_wordmodel::work::count(|| then(&mut crate::read(&package).unwrap()));
        steps + work::take().values().sum::<u64>()
    }

    /// Comment starts between rows with no cells, after a waiting permission range: each row
    /// looks at the markers read since the row before, not at all those still waiting.
    #[test]
    fn markers_waiting_through_rows_with_no_cells_are_looked_at_once() {
        grows_linearly(rows_with_no_cells, |_| 1, &["markers waiting between rows"]);
    }

    /// One table after another, each with a range limited to its column: each checks its own.
    #[test]
    fn each_table_checks_only_its_own_column_ranges() {
        grows_linearly(tables_each_with_a_range, |n| n, &["column ranges checked"]);
    }

    /// A range limited to the first column in each row of a table of eight: the table's width is
    /// worked out once, and each range looks at its own rows.
    #[test]
    fn a_table_with_a_column_range_in_each_row_is_measured_once() {
        grows_linearly(a_range_in_each_row, |n| n, &["cells measured for a table's width", "file rows checked"]);
    }

    /// Rows whose one cell `w:gridBefore` moves from column 64 to 63, each with a range over it:
    /// every range takes column 63, in one pass over the table.
    #[test]
    fn column_ranges_moved_with_their_cells_are_rewritten_in_one_pass() {
        grows_linearly(cells_moved_by_grid_before, |n| n, &["cell blocks searched for starts"]);
        let d = crate::read(&package(&cells_moved_by_grid_before(3))).unwrap();
        let cols: Vec<_> = d.perm_ranges().iter().map(|r| r.cols).collect();
        assert_eq!(cols, [Some([63, 63]); 3], "each range follows its cell to column 63");
    }

    /// A range limited to columns that starts before many tables that keep no row, each after a
    /// comment start: the markers waiting before them are looked at once, by the table that keeps
    /// a cell.
    #[test]
    fn markers_waiting_past_tables_with_no_rows_are_looked_at_once() {
        grows_linearly(tables_with_no_rows, |_| 1, &["markers waiting before tables"]);
    }

    /// Every shape of file found to make placing range markers read in tables, checking ranges
    /// limited to columns, dropping the ranges a read can't keep or splitting a table grow with
    /// the square of its size, read (and split) at three sizes: the total of all the counted work
    /// at most doubles, give or take a sixteenth, each time the file doubles. A loop that walks a
    /// growing list again for each item fails here whenever one of these shapes reaches it and
    /// the reader's kinds or the model's steps count what it walks, with no counter of its own.
    #[test]
    fn reading_each_hostile_shape_takes_work_linear_in_the_file() {
        type Then = fn(&mut craft_wordmodel::Document);
        const N: usize = 150;
        let shapes: [(&str, fn(usize) -> String, Then); 8] = [
            ("rows with no cells after comment starts", rows_with_no_cells, |_| {}),
            ("tables each with a range", tables_each_with_a_range, |_| {}),
            ("a range in each row", a_range_in_each_row, |_| {}),
            ("cells moved by gridBefore", cells_moved_by_grid_before, |_| {}),
            ("tables with no rows", tables_with_no_rows, |_| {}),
            ("starts held, then dropped", held_then_dropped, |_| {}),
            ("ends between rows", ends_between_rows, |_| {}),
            ("ranges cut by a split", cut_by_a_split, split_first_table),
        ];
        let mut problems = Vec::new();
        for (name, shape, then) in shapes {
            let counted: Vec<u64> = [N, 2 * N, 4 * N].into_iter().map(|n| total_work(&shape(n), then)).collect();
            eprintln!("{name}: {counted:?} for {N}, {}, {}", 2 * N, 4 * N);
            if counted[0] < N as u64 {
                problems.push(format!("{name}: {} counted for {N}, too few to see each item", counted[0]));
            }
            if counted.windows(2).any(|w| w[1] > 2 * w[0] + w[0] / 16) {
                problems.push(format!("{name}: {counted:?} counted for {N}, {}, {}", 2 * N, 4 * N));
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
