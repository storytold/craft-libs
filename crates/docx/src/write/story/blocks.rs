use craft_wordmodel::bookmark::{BookmarkContainer, BookmarkPlace};
use craft_wordmodel::para::OBJ;

use super::toc::written_toc_span;
use super::{Block, Blocks, CharProps, InlineObject, MAX_DEPTH, Paragraph, PartRels, Table, W, Writer, empty_change, tblpr, tcpr, trpr, twips};
use crate::write::props::TableChanges;

/// The path is relative to the block list whose boundary is being inspected.
struct Edge<'a> {
    paragraph: &'a Paragraph,
    tables: u8,
    path: Vec<usize>,
}

fn edge_para(mut blocks: &[std::sync::Arc<Block>], after: bool, depth: usize) -> Option<Edge<'_>> {
    let edge_index = |len: usize| if after { len.checked_sub(1) } else { (len > 0).then_some(0) };
    let mut path = Vec::new();
    let mut tables = 0;
    loop {
        let i = edge_index(blocks.len())?;
        path.push(i);
        match &*blocks[i] {
            Block::Para(paragraph) => return Some(Edge { paragraph, tables, path }),
            Block::Table(t) if depth + usize::from(tables) < MAX_DEPTH => {
                let row = if after { t.rows.iter().rposition(|r| !r.cells.is_empty()) } else { t.rows.iter().position(|r| !r.cells.is_empty()) }?;
                let cell = edge_index(t.rows[row].cells.len())?;
                path.extend([row, cell]);
                blocks = &t.rows[row].cells[cell].blocks;
                tables += 1;
            }
            Block::Table(_) => return None,
        }
    }
}

struct LiftedBookmark {
    name: String,
    end: bool,
    control_depth: u8,
}

/// Return only contiguous marker objects at the requested paragraph edge.
fn edge_markers(p: &Paragraph, after: bool) -> &[InlineObject] {
    let count = if after { p.text.chars().rev().take_while(|c| *c == OBJ).count() } else { p.text.chars().take_while(|c| *c == OBJ).count() };
    let count = count.min(p.objects.len());
    // A visible object is content too: a marker moved behind a picture stays inline.
    if after {
        let suffix = p.objects.get(p.objects.len() - count..).unwrap_or(&[]);
        let n = suffix.iter().rev().take_while(|o| o.is_marker()).count();
        suffix.get(suffix.len() - n..).unwrap_or(&[])
    } else {
        let prefix = p.objects.get(..count).unwrap_or(&[]);
        let n = prefix.iter().take_while(|o| o.is_marker()).count();
        prefix.get(..n).unwrap_or(&[])
    }
}

impl Writer<'_> {
    /// Write the required trailing paragraph, including a pending watermark when applicable.
    fn write_trailing_para(&mut self, w: &mut W, depth: usize) {
        // A header with no paragraph of its own before: the watermark goes in this one.
        if depth == 0
            && let Some(run) = self.pending_watermark.take()
        {
            w.raw("<w:p>");
            w.raw(&run);
            w.raw("</w:p>");
        } else {
            w.raw("<w:p/>");
        }
    }

    /// Write a block list. `top` = body level (sections allowed).
    pub fn blocks(&mut self, w: &mut W, bl: &Blocks, rels: &mut PartRels, top: bool, depth: usize) {
        if depth > MAX_DEPTH {
            w.raw("<w:p/>");
            return;
        }
        let plan = crate::write::sdt::plan(bl);
        let toc = if top { written_toc_span(bl) } else { None };
        // Whether the heading's TOC field was written and still needs its end.
        let mut toc_field_open = false;
        for (i, b) in bl.iter().enumerate() {
            for c in plan.opens.get(i).into_iter().flatten() {
                crate::write::sdt::open(w, c);
            }
            self.update_toc_before_block(i, toc, toc_field_open, w);
            self.block_path.push(i);
            let one = std::slice::from_ref(b);
            let before = self.lift_bookmarks(one, BookmarkContainer::Block, false, depth);
            let after = self.lift_bookmarks(one, BookmarkContainer::Block, true, depth);
            self.write_bookmarks(w, &before);
            match &**b {
                Block::Para(p) => {
                    self.inline_controls = plan.inline_in(i);
                    self.para(w, p, rels, top, depth);
                    self.lifted_bookmarks.remove(self.block_path.as_slice());
                }
                Block::Table(t) => self.table(w, t, rels, depth),
            }
            self.block_path.pop();
            self.write_bookmarks(w, &after);
            self.update_toc_after_block(i, toc, &mut toc_field_open, w);
            for _ in 0..plan.closes.get(i).copied().unwrap_or(0) {
                crate::write::sdt::close(w);
            }
        }
        if depth == 0 {
            self.move_ranges(w, &[]);
        }
        if bl.last().is_none_or(|b| matches!(**b, Block::Table(_))) {
            self.write_trailing_para(w, depth);
        }
    }

    /// Select markers still at their source boundary and suppress their later inline copy.
    fn lift_bookmarks(&mut self, blocks: &[std::sync::Arc<Block>], container: BookmarkContainer, after: bool, depth: usize) -> Vec<LiftedBookmark> {
        if self.doc.bookmark_attrs.is_empty() {
            return Vec::new();
        }
        let Some(edge) = edge_para(blocks, after, depth) else { return Vec::new() };
        let place = Some(BookmarkPlace { container, after, tables: edge.tables });
        let markers = edge_markers(edge.paragraph, after);
        let offset = if after { edge.paragraph.objects.len() - markers.len() } else { 0 };
        let mut out = Vec::new();
        for (i, o) in markers.iter().enumerate() {
            let (name, end) = match o {
                InlineObject::BookmarkStart { name } => (name, false),
                InlineObject::BookmarkEnd { name } => (name, true),
                _ => continue,
            };
            let Some(attrs) = self.doc.bookmark_attrs.get(name) else { continue };
            if (if end { attrs.end } else { attrs.start }) == place {
                let mut path = self.block_path.clone();
                // For a block, the first index refers to a one-element slice of the current block.
                let skip = usize::from(container == BookmarkContainer::Block);
                path.extend_from_slice(&edge.path[skip..]);
                self.lifted_bookmarks.entry(path).or_default().insert(offset + i);
                let control_depth = if end { attrs.end_control_depth } else { attrs.start_control_depth };
                out.push(LiftedBookmark { name: name.clone(), end, control_depth });
            }
        }
        out
    }

    /// Emit the structural markers previously matched to their source boundary.
    fn write_bookmarks(&mut self, w: &mut W, marks: &[LiftedBookmark]) {
        for mark in marks {
            self.bookmark(w, &mark.name, mark.end, true);
        }
    }

    /// Interleave marks with the control boundaries that open before a physical row or cell.
    fn open_controls(&mut self, w: &mut W, controls: &craft_wordmodel::control::ControlWrap, open: &mut u32, marks: &[LiftedBookmark]) {
        let mut controls = controls.open.iter();
        for mark in marks {
            for c in controls.by_ref().take(u32::from(mark.control_depth).saturating_sub(*open) as usize) {
                crate::write::sdt::open(w, c);
                *open += 1;
            }
            self.bookmark(w, &mark.name, mark.end, true);
        }
        for c in controls {
            crate::write::sdt::open(w, c);
            *open += 1;
        }
    }

    /// Close only controls belonging to this boundary, emitting inner marks first.
    fn close_controls(&mut self, w: &mut W, close: u32, open: &mut u32, marks: &[LiftedBookmark]) {
        let remaining = open.saturating_sub(close);
        for mark in marks {
            while *open > remaining.max(u32::from(mark.control_depth)) {
                crate::write::sdt::close(w);
                *open -= 1;
            }
            self.bookmark(w, &mark.name, mark.end, true);
        }
        for _ in remaining..*open {
            crate::write::sdt::close(w);
        }
        *open = remaining;
    }

    fn row_bookmarks(&mut self, row: &craft_wordmodel::Row, after: bool, depth: usize) -> Vec<LiftedBookmark> {
        let i = if after { row.cells.len().saturating_sub(1) } else { 0 };
        let Some(cell) = row.cells.get(i) else { return Vec::new() };
        self.block_path.push(i);
        let marks = self.lift_bookmarks(&cell.blocks, BookmarkContainer::Row, after, depth);
        self.block_path.pop();
        marks
    }

    /// The moves (revision, destination?) in `props`.
    pub(super) fn moves_of(&self, props: &CharProps) -> Vec<(u32, bool)> {
        [(props.del, false), (props.ins, true)]
            .into_iter()
            .filter_map(|(r, to)| r.filter(|r| self.doc.move_name(Some(*r)).is_some()).map(|r| (r, to)))
            .collect()
    }

    /// Bring the open move ranges to `want` (ECMA-376 §17.13.5.22–27): end the ranges of moves
    /// that stop here, start those that begin. A range is written around each stretch of a
    /// move's text (and paragraph marks), with the move's name, author and date.
    pub(super) fn move_ranges(&mut self, w: &mut W, want: &[(u32, bool)]) {
        let mut k = 0;
        while k < self.open_moves.len() {
            match self.open_moves.get(k) {
                Some((rev, id, to)) if !want.contains(&(*rev, *to)) => {
                    w.empty(if *to { "w:moveToRangeEnd" } else { "w:moveFromRangeEnd" }, &[("w:id", id)]);
                    self.open_moves.remove(k);
                }
                _ => k += 1,
            }
        }
        for &(rev, to) in want {
            if self.open_moves.iter().any(|(r, _, t)| *r == rev && *t == to) {
                continue;
            }
            let name = self.doc.move_name(Some(rev)).unwrap_or("").to_string();
            let mut a = self.change_attrs(rev);
            let id = a.first().map(|(_, id)| id.clone()).unwrap_or_default();
            a.insert(1, ("w:name", name));
            let tag = if to { "w:moveToRangeStart" } else { "w:moveFromRangeStart" };
            empty_change(w, tag, &a);
            self.open_moves.push((rev, id, to));
        }
    }

    /// Write a table and its row/cell bookmark boundaries in source order.
    fn table(&mut self, w: &mut W, t: &Table, rels: &mut PartRels, depth: usize) {
        if t.rows.iter().all(|r| r.cells.is_empty()) {
            return;
        }
        w.open("w:tbl", &[]);
        let chg = t.props.fmt_change.as_ref().map(|c| self.change_attrs(c.rev));
        tblpr(w, &t.props, chg.as_ref());
        w.open("w:tblGrid", &[]);
        let cols = t.cols().clamp(1, 63);
        for g in 0..cols {
            let gw = t.grid.get(g).copied().unwrap_or(72.0);
            w.empty("w:gridCol", &[("w:w", &twips(gw.max(0.0)))]);
        }
        w.close("w:tblGrid");
        // Controls around rows and cells (repeating sections): opens and closes balanced
        // whatever editing left, the ones still open closed at the end.
        let mut open_rows = 0u32;
        for (ri, r) in t.rows.iter().enumerate().filter(|(_, row)| !row.cells.is_empty()) {
            self.block_path.push(ri);
            let before = self.row_bookmarks(r, false, depth);
            let after = self.row_bookmarks(r, true, depth);
            self.open_controls(w, &r.controls, &mut open_rows, &before);
            w.open("w:tr", &[]);
            let row_changes = self.table_changes(
                r.props.ins,
                r.props.del,
                r.props.fmt_change.as_ref().map(|ch| ch.rev),
                r.props.exceptions.as_ref().and_then(|x| x.fmt_change.as_ref()).map(|ch| ch.rev),
            );
            trpr(w, &r.props, &row_changes);
            let mut open_cells = 0u32;
            for (ci, c) in r.cells.iter().enumerate() {
                self.block_path.push(ci);
                let before = self.lift_bookmarks(&c.blocks, BookmarkContainer::Cell, false, depth);
                let after = self.lift_bookmarks(&c.blocks, BookmarkContainer::Cell, true, depth);
                self.open_controls(w, &c.controls, &mut open_cells, &before);
                w.open("w:tc", &[]);
                let cell_changes = self.table_changes(c.props.ins, c.props.del, c.props.fmt_change.as_ref().map(|ch| ch.rev), None);
                tcpr(w, &c.props, &cell_changes);
                self.blocks(w, &c.blocks, rels, false, depth + 1);
                w.close("w:tc");
                self.close_controls(w, c.controls.close, &mut open_cells, &after);
                self.block_path.pop();
            }
            for _ in 0..open_cells {
                crate::write::sdt::close(w);
            }
            w.close("w:tr");
            self.close_controls(w, r.controls.close, &mut open_rows, &after);
            self.block_path.pop();
        }
        for _ in 0..open_rows {
            crate::write::sdt::close(w);
        }
        w.close("w:tbl");
    }

    fn table_changes(&mut self, ins: Option<u32>, del: Option<u32>, format: Option<u32>, exception: Option<u32>) -> TableChanges {
        TableChanges {
            exception: exception.map(|id| self.change_attrs(id)),
            ins: ins.map(|id| self.change_attrs(id)),
            del: del.map(|id| self.change_attrs(id)),
            format: format.map(|id| self.change_attrs(id)),
        }
    }
}
