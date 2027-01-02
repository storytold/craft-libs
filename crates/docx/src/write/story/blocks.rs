use super::toc::written_toc_span;
use super::{Block, Blocks, CharProps, MAX_DEPTH, PartRels, Table, W, Writer, empty_change, tblpr, tcpr, trpr, twips};
use crate::write::props::TableChanges;

impl Writer<'_> {
    fn write_trailing_para(&mut self, w: &mut W, depth: usize) {
        // A header with no paragraph of its own before: the watermark goes in this one.
        if depth == 0
            && let Some(run) = self.pending_watermark.take()
        {
            w.raw("<w:p>");
            w.raw(&run);
            w.raw("</w:p>");
        } else if depth == 0
            && let Some(id) = self.trailing_para_id.take()
        {
            w.empty("w:p", &[("w14:paraId", id.as_str()), ("w14:textId", "77777777")]);
        } else {
            w.raw("<w:p/>");
        }
    }

    /// Write a block list. `top` = body level (sections allowed).
    pub fn blocks(&mut self, w: &mut W, bl: &Blocks, rels: &mut PartRels, top: bool, depth: usize) {
        self.blocks_inner(w, bl, rels, top, depth, true);
    }

    /// CT_HdrFtr permits a footer to end in a table. A synthetic trailing paragraph would
    /// increase the footer's intrinsic height and move that table up after reopening.
    pub fn footer_blocks(&mut self, w: &mut W, bl: &Blocks, rels: &mut PartRels) {
        self.blocks_inner(w, bl, rels, false, 0, false);
    }

    /// Serialize blocks and balance their ranges, optionally adding a paragraph after a final table.
    fn blocks_inner(&mut self, w: &mut W, bl: &Blocks, rels: &mut PartRels, top: bool, depth: usize, trailing_after_table: bool) {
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
            match &**b {
                Block::Para(p) => {
                    self.inline_controls = plan.inline_in(i);
                    self.para(w, p, rels, top, depth);
                }
                Block::Table(t) => self.table(w, t, rels, depth),
            }
            self.update_toc_after_block(i, toc, &mut toc_field_open, w);
            for _ in 0..plan.closes.get(i).copied().unwrap_or(0) {
                crate::write::sdt::close(w);
            }
        }
        if depth == 0 {
            self.move_ranges(w, &[]);
        }
        // Tables without writable rows are skipped; an otherwise empty story still needs a block.
        let no_written_blocks = bl.iter().all(|b| match &**b {
            Block::Para(_) => false,
            Block::Table(t) => t.rows.iter().all(|r| r.cells.is_empty()),
        });
        if no_written_blocks || (trailing_after_table && bl.last().is_some_and(|b| matches!(**b, Block::Table(_)))) {
            self.write_trailing_para(w, depth);
        }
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

    fn table(&mut self, w: &mut W, t: &Table, rels: &mut PartRels, depth: usize) {
        let rows: Vec<_> = t.rows.iter().filter(|r| !r.cells.is_empty()).collect();
        if rows.is_empty() {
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
        for r in rows {
            for c in &r.controls.open {
                crate::write::sdt::open(w, c);
                open_rows += 1;
            }
            w.open("w:tr", &[]);
            let row_changes = self.table_changes(
                r.props.ins,
                r.props.del,
                r.props.fmt_change.as_ref().map(|ch| ch.rev),
                r.props.exceptions.as_ref().and_then(|x| x.fmt_change.as_ref()).map(|ch| ch.rev),
            );
            trpr(w, &r.props, &row_changes);
            let mut open_cells = 0u32;
            for c in &r.cells {
                for ctl in &c.controls.open {
                    crate::write::sdt::open(w, ctl);
                    open_cells += 1;
                }
                w.open("w:tc", &[]);
                let cell_changes = self.table_changes(c.props.ins, c.props.del, c.props.fmt_change.as_ref().map(|ch| ch.rev), None);
                let merge = c.props.merge_change.map(|m| self.change_attrs(m.rev));
                tcpr(w, &c.props, &cell_changes, merge.as_ref());
                self.blocks(w, &c.blocks, rels, false, depth + 1);
                w.close("w:tc");
                let n = c.controls.close.min(open_cells);
                for _ in 0..n {
                    crate::write::sdt::close(w);
                }
                open_cells -= n;
            }
            for _ in 0..open_cells {
                crate::write::sdt::close(w);
            }
            w.close("w:tr");
            let n = r.controls.close.min(open_rows);
            for _ in 0..n {
                crate::write::sdt::close(w);
            }
            open_rows -= n;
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
