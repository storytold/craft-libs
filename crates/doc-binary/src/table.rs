//! Tables: the table sprms (sgc 5) carried by a row-end (TTP) mark's grpprl, and the
//! assembly of cell-ended paragraphs into [`Table`] blocks ([MS-DOC] §2.6.3, §2.4.3).

use std::sync::Arc;

use craft_wordmodel::Rgb;
use craft_wordmodel::para::Paragraph;
use craft_wordmodel::props::{Align, Borders, CellProps, HeightRule, PropChange, RowProps, TableProps, VAlign, VMerge};
use craft_wordmodel::table::{Cell, Row, Table};
use craft_wordmodel::{Block, Blocks, para_block};

use crate::fmt;
use crate::rmark::{self, PropRMark, Revisions};
use crate::sprm::{self, Prl};

// Paragraph sprms for table membership.
const P_IN_TABLE: u16 = 0x2416;
const P_TTP: u16 = 0x2417;
/// `sprmPItap`: table depth (we only model depth 1; deeper rows fall back to paragraphs).
const P_ITAP: u16 = 0x6649;

// Table sprms ([MS-DOC] §2.6.3).
const T_JC: u16 = 0x5400;
const T_JC_90: u16 = 0x548A;
const T_DXA_LEFT: u16 = 0x9601;
const T_DXA_GAP_HALF: u16 = 0x9602;
const T_TABLE_HEADER: u16 = 0x3404;
const T_TABLE_BORDERS_80: u16 = 0xD605;
const T_ROW_HEIGHT: u16 = 0x9407;
const T_DEF_TABLE: u16 = 0xD608;
const T_DEF_TABLE_SHD_80: u16 = 0xD609;
/// `sprmTDefTableShd` / `Shd2nd` / `Shd3rd`: 10-byte `Shd`s for cells 0-21, 22-43, 44-62.
const T_DEF_TABLE_SHD: u16 = 0xD612;
/// `sprmTTableWidth`: the table's preferred width, an `FtsWWidth_Table`.
const T_TABLE_WIDTH: u16 = 0xF614;
const T_DEF_TABLE_SHD_2ND: u16 = 0xD616;
const T_DEF_TABLE_SHD_3RD: u16 = 0xD60C;
/// `sprmTDefTableShdRaw` / `Raw2nd` / `Raw3rd`: the same `Shd` arrays over the same cell
/// ranges, which Word 2007+ writes next to the above.
const T_DEF_TABLE_SHD_RAW: u16 = 0xD670;
const T_DEF_TABLE_SHD_RAW_2ND: u16 = 0xD671;
const T_DEF_TABLE_SHD_RAW_3RD: u16 = 0xD672;
const T_CANT_SPLIT_90: u16 = 0x3403;
const T_MERGE: u16 = 0x5624;
const T_VERT_MERGE: u16 = 0xD62B;
const T_VERT_ALIGN: u16 = 0xD62C;
const T_SET_SHD: u16 = 0xD62D;
const T_CANT_SPLIT: u16 = 0x3466;
const T_CELL_WIDTH: u16 = 0xD635;
/// `sprmTWidthIndent`: the table's preferred indent, an `FtsWWidth_Indent`.
const T_WIDTH_INDENT: u16 = 0xF661;

/// `Fts` units of a preferred width ([MS-DOC] Fts): fiftieths of a percent, and twips. Nil (0)
/// and automatic (1) state no size.
const FTS_PERCENT: u8 = 2;
const FTS_DXA: u8 = 3;
/// A TC80 is 20 bytes: `tcgrf`, `wWidth`, then four Brc80s ([MS-DOC] TC80).
const TC80_LEN: usize = 20;

/// A preferred width a table or cell asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Preferred {
    Points(f32),
    Percent(f32),
}

/// Most grid columns we build from a `sprmTDefTable` (the model's own cap is 63; one more
/// edge is fine but merged rows can sum spans slightly over, so clamp when assembling).
const MAX_COLS: usize = 63;

/// What a paragraph mark says about its table context, from its PAPX.
#[derive(Clone, Default)]
pub(crate) struct RowInfo {
    pub(crate) in_table: bool,
    pub(crate) ttp: bool,
    /// The mark itself was 0x07 (a cell end), set by the walker.
    pub(crate) cell_mark: bool,
    /// Table depth from `sprmPItap` (0 or 1 supported; deeper tables degrade to paragraphs).
    pub(crate) depth: u32,
    /// Cell-edge positions (points) from `sprmTDefTable` — [MS-DOC] defines them per row,
    /// so each row keeps its own; ascending in well-formed rows, the first edge usually 0
    /// (the row origin). Rows without a `sprmTDefTable` keep this empty.
    pub(crate) edges: Vec<f32>,
    height: Option<f32>,
    height_rule: HeightRule,
    header: bool,
    cant_split: bool,
    align: Option<Align>,
    indent: Option<f32>,
    /// The table's preferred width from `sprmTTableWidth`.
    width: Option<Preferred>,
    borders: Option<Borders>,
    /// Horizontal merges: (itcFirst, itcLim) cell-index ranges.
    merges: Vec<(u8, u8)>,
    /// Per-cell overrides keyed by (pre-merge) cell index.
    vmerge: Vec<(u8, VMerge)>,
    /// Later entries win: the `Shd` arrays override the `Shd80` fallback before them, and an
    /// automatic `Shd` (`None`) clears it.
    shading: Vec<(u8, Option<Rgb>)>,
    widths: Vec<(u8, f32)>,
    width_pcts: Vec<(u8, f32)>,
    valign: Vec<(u8, VAlign)>,
    fmt_rev: Option<u32>,
    old: Option<Box<RowInfo>>,
}

/// Read the table context out of a paragraph mark's PAPX grpprl.
impl RowInfo {
    /// Does the mark belong to a table: inside one, ending a row, or ending a cell?
    pub(crate) fn is_table(&self) -> bool {
        self.in_table || self.ttp || self.cell_mark
    }

    /// The row height from `sprmTDyaRowHeight`, for tests.
    #[cfg(test)]
    pub(crate) fn height(&self) -> Option<f32> {
        self.height
    }

    /// The fill cell `i` ends up with (the last shading entry for it wins), for tests.
    #[cfg(test)]
    pub(crate) fn shading_of(&self, i: u8) -> Option<Rgb> {
        self.shading.iter().rfind(|(k, _)| *k == i).and_then(|(_, s)| *s)
    }

    /// The width cell `i` ends up with, for tests.
    #[cfg(test)]
    pub(crate) fn width_of(&self, i: u8) -> Option<f32> {
        self.widths.iter().rfind(|(k, _)| *k == i).map(|(_, w)| *w)
    }

    /// How many per-cell overrides the row keeps, for tests.
    #[cfg(test)]
    pub(crate) fn overrides(&self) -> usize {
        self.vmerge.len() + self.shading.len() + self.widths.len() + self.width_pcts.len() + self.valign.len() + self.merges.len()
    }

    /// The width percentage cell `i` ends up with, for tests.
    #[cfg(test)]
    pub(crate) fn width_pct_of(&self, i: u8) -> Option<f32> {
        self.width_pcts.iter().rfind(|(k, _)| *k == i).map(|(_, w)| *w)
    }
}

impl RowInfo {
    /// Take the row's cells from a `sprmTDefTable` operand: their edges, and the preferred
    /// width each TC80 states, which a `sprmTCellWidth` after it overrides.
    fn define(&mut self, operand: &[u8]) {
        self.edges = def_table_edges(operand);
        for (c, w) in def_table_widths(operand) {
            self.set_width(c, w);
        }
    }

    /// Give cell `c` the preferred width `w`. A cell has one preferred width, so a width in the
    /// other unit from an earlier sprm goes: the later sprm wins whole.
    fn set_width(&mut self, c: u8, w: Preferred) {
        match w {
            Preferred::Points(w) => {
                set(&mut self.widths, c, w);
                self.width_pcts.retain(|(k, _)| *k != c);
            }
            Preferred::Percent(pct) => {
                set(&mut self.width_pcts, c, pct);
                self.widths.retain(|(k, _)| *k != c);
            }
        }
    }
}

/// The table's indent: the one `sprmTWidthIndent` states, else the Word 97 origin, which is
/// `sprmTDxaLeft` less `sprmTDxaGapHalf`.
fn indent_of(dxa_left: Option<i16>, gap_half: Option<i16>, width_indent: Option<f32>) -> Option<f32> {
    let origin = dxa_left.map(|l| ((l as f32 / 20.0) - gap_half.unwrap_or(0) as f32 / 20.0).clamp(-1584.0, 1584.0));
    width_indent.or(origin)
}

/// The preferred width a `sprmTTableWidth` operand states (`FtsWWidth_Table`: ftsWidth,
/// wWidth). A table's percentage may pass 100 (to 600).
fn table_width(operand: &[u8]) -> Option<Preferred> {
    match operand {
        [fts, w0, w1, ..] => preferred(*fts, [*w0, *w1], 600.0),
        _ => None,
    }
}

/// The indent a `sprmTWidthIndent` operand states (`FtsWWidth_Indent`: ftsWidth, wWidth), in
/// points; only twips state one.
fn stated_indent(operand: &[u8]) -> Option<f32> {
    match operand {
        [FTS_DXA, w0, w1, ..] => Some((i16::from_le_bytes([*w0, *w1]) as f32 / 20.0).clamp(-1584.0, 1584.0)),
        _ => None,
    }
}

/// Set cell `c`'s override to `v`, replacing an earlier one: one slot per cell, however often
/// a PAPX repeats the sprm, so a shared PAPX can't pile up copies on every paragraph mark.
fn set<T>(slots: &mut Vec<(u8, T)>, c: u8, v: T) {
    match slots.iter_mut().find(|(k, _)| *k == c) {
        Some(slot) => slot.1 = v,
        None => slots.push((c, v)),
    }
}

#[cfg(test)]
pub(crate) fn decode(papx: &[u8]) -> RowInfo {
    decode_with_revs(papx, None)
}

pub(crate) fn decode_with_revs(papx: &[u8], revs: Option<&Revisions>) -> RowInfo {
    let mut r = RowInfo::default();
    let mut gap_half: Option<i16> = None;
    let mut dxa_left: Option<i16> = None;
    // `sprmTWidthIndent` states the indent Word 2000 and later lay the table out by, so it wins
    // over the Word 97 origin (`sprmTDxaLeft` less `sprmTDxaGapHalf`) wherever it stands.
    let mut width_indent: Option<f32> = None;
    let mut old_snap: Option<Box<RowInfo>> = None;
    let mut prop_rmark = PropRMark::default();
    for prl in sprm::iter(papx) {
        // The membership sprms are paragraph sprms (sgc 1); the rest here are table sprms
        // (sgc 5), so match opcodes directly.
        match prl.op {
            rmark::T_WALL => {
                old_snap = if rmark::wall_on(prl.operand) {
                    let mut snap = r.clone();
                    if let Some(indent) = indent_of(dxa_left, gap_half, width_indent) {
                        snap.indent = Some(indent);
                    }
                    Some(Box::new(snap))
                } else {
                    None
                };
            }
            rmark::T_PROP_RMARK => prop_rmark.apply(prl.operand),
            P_IN_TABLE => r.in_table = prl.operand.first().copied().unwrap_or(0) != 0,
            P_TTP => r.ttp = prl.operand.first().copied().unwrap_or(0) != 0,
            P_ITAP => r.depth = i32_of(&prl).unwrap_or(0).max(0) as u32,
            T_DEF_TABLE => r.define(prl.operand),
            T_TABLE_WIDTH => r.width = table_width(prl.operand),
            T_WIDTH_INDENT => width_indent = stated_indent(prl.operand).or(width_indent),
            T_TABLE_HEADER => r.header = prl.operand.first().copied().unwrap_or(0) != 0,
            T_CANT_SPLIT | T_CANT_SPLIT_90 => r.cant_split = prl.operand.first().copied().unwrap_or(0) != 0,
            T_ROW_HEIGHT => {
                if let Some(v) = s16(&prl) {
                    if v < 0 {
                        r.height_rule = HeightRule::Exact;
                        r.height = Some((-(v as f32) / 20.0).clamp(0.0, 1584.0));
                    } else {
                        r.height_rule = HeightRule::AtLeast;
                        r.height = Some((v as f32 / 20.0).clamp(0.0, 1584.0));
                    }
                }
            }
            T_JC | T_JC_90 => {
                r.align = match u16_of(&prl).unwrap_or(0) {
                    1 => Some(Align::Center),
                    2 => Some(Align::Right),
                    _ => Some(Align::Left),
                };
            }
            T_DXA_LEFT => dxa_left = s16(&prl),
            T_DXA_GAP_HALF => gap_half = s16(&prl),
            T_TABLE_BORDERS_80 => r.borders = table_borders(prl.operand),
            T_MERGE => {
                // Rows apply only the first MAX_COLS merges.
                if let [a, b, ..] = prl.operand
                    && b > a
                    && r.merges.len() < MAX_COLS
                {
                    r.merges.push((*a, *b));
                }
            }
            T_VERT_MERGE => {
                // cb, itc, flag: 1 = continues the merge from above, 3 = restarts it.
                if let [_, itc, flag, ..] = prl.operand {
                    let m = match flag {
                        3 => VMerge::Restart,
                        1 => VMerge::Continue,
                        _ => VMerge::None,
                    };
                    // The first override for a cell wins.
                    if m != VMerge::None && !r.vmerge.iter().any(|(k, _)| k == itc) {
                        r.vmerge.push((*itc, m));
                    }
                }
            }
            T_SET_SHD => {
                if let Some(rgb) = prl.operand.get(3..).and_then(shd_rgb)
                    && let [a, b, ..] = prl.operand.get(1..3).unwrap_or(&[])
                {
                    for c in *a..(*b).min(MAX_COLS as u8) {
                        set(&mut r.shading, c, Some(rgb));
                    }
                }
            }
            T_DEF_TABLE_SHD_80 => {
                let cells = prl.operand.get(1..).unwrap_or(&[]);
                for (i, b) in cells.as_chunks::<2>().0.iter().take(MAX_COLS).enumerate() {
                    if let Some(rgb) = shd80_rgb(b) {
                        set(&mut r.shading, i as u8, Some(rgb));
                    }
                }
            }
            T_DEF_TABLE_SHD | T_DEF_TABLE_SHD_RAW | T_DEF_TABLE_SHD_2ND | T_DEF_TABLE_SHD_RAW_2ND | T_DEF_TABLE_SHD_3RD | T_DEF_TABLE_SHD_RAW_3RD => {
                // Each array covers its own cell range (0-21, 22-43, 44-62); extra entries
                // are ignored so an over-long array can't override the next range.
                let (first, lim) = match prl.op {
                    T_DEF_TABLE_SHD_2ND | T_DEF_TABLE_SHD_RAW_2ND => (22, 44),
                    T_DEF_TABLE_SHD_3RD | T_DEF_TABLE_SHD_RAW_3RD => (44, MAX_COLS),
                    _ => (0, 22),
                };
                let cells = prl.operand.get(1..).unwrap_or(&[]);
                let raw = matches!(prl.op, T_DEF_TABLE_SHD_RAW | T_DEF_TABLE_SHD_RAW_2ND | T_DEF_TABLE_SHD_RAW_3RD);
                for (i, b) in cells.as_chunks::<10>().0.iter().take(lim - first).enumerate() {
                    // In the Raw arrays a nil Shd (ipat 0xFFFF) means "as the table style
                    // shades it", so it leaves any earlier fill alone.
                    if raw && b.get(8..10) == Some(&[0xFF, 0xFF]) {
                        continue;
                    }
                    set(&mut r.shading, (first + i) as u8, shd_rgb(b));
                }
            }
            T_CELL_WIDTH => {
                // Operand: cb (1 byte), itcFirst (1 byte), itcLim (1 byte), ftsWidth (1 byte), wWidth (2 bytes).
                // [MS-DOC] §2.9.290 sprmTCellWidth (0xD635).
                // ftsWidth: 3 = twips (dxa), 2 = percentage (50ths of a percent).
                if let [_, a, b, fts, w0, w1, ..] = prl.operand {
                    if *fts == 3 {
                        let w = (i16::from_le_bytes([*w0, *w1]) as f32 / 20.0).clamp(0.0, 1584.0);
                        for c in *a..(*b).min(MAX_COLS as u8) {
                            r.set_width(c, Preferred::Points(w));
                        }
                    } else if *fts == 2 {
                        let pct = (u16::from_le_bytes([*w0, *w1]) as f32 / 50.0).clamp(0.0, 100.0);
                        for c in *a..(*b).min(MAX_COLS as u8) {
                            r.set_width(c, Preferred::Percent(pct));
                        }
                    }
                }
            }
            T_VERT_ALIGN => {
                if let [_, a, b, va, ..] = prl.operand {
                    let v = match va {
                        1 => VAlign::Center,
                        2 => VAlign::Bottom,
                        _ => VAlign::Top,
                    };
                    for c in *a..(*b).min(MAX_COLS as u8) {
                        set(&mut r.valign, c, v);
                    }
                }
            }
            _ => {}
        }
    }
    // The table indent is its stated one, else the row origin minus half the cell gap.
    if let Some(indent) = indent_of(dxa_left, gap_half, width_indent) {
        r.indent = Some(indent);
    }
    if r.is_table()
        && let Some(snap) = old_snap
        && let Some(revs) = revs
        && let Some(rev) = prop_rmark.revision(revs)
    {
        r.fmt_rev = Some(rev);
        r.old = Some(snap);
    }
    r
}

/// A finished paragraph plus the bookkeeping the block assembly needs.
pub(crate) struct ParaOut {
    pub(crate) para: Paragraph,
    /// CP just past the terminating mark.
    pub(crate) end_cp: u32,
    /// Table context from the mark's PAPX; `None` for a paragraph outside a table.
    pub(crate) row: Option<Box<RowInfo>>,
}

/// Group consecutive in-table paragraphs into [`Table`] blocks; the rest pass through.
/// Rows that never close (or tables nested deeper than we model) degrade to paragraphs so
/// no text is lost.
pub(crate) fn assemble(paras: Vec<ParaOut>) -> Blocks {
    let mut out: Blocks = Vec::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut cells: Vec<Cell> = Vec::new();
    let mut cell: Blocks = Vec::new();
    let mut grid: Vec<f32> = Vec::new();
    let mut props = TableProps::default();
    let mut tbl_rev: Option<u32> = None;
    let mut old_borders: Option<Option<Borders>> = None;
    let mut old_align: Option<Option<Align>> = None;
    let mut old_indent: Option<Option<f32>> = None;
    let mut open = false;
    let mut depth_seen = 0u32;

    fn flush_cell(cells: &mut Vec<Cell>, cell: &mut Blocks) {
        let mut blocks = std::mem::take(cell);
        if blocks.is_empty() {
            blocks.push(para_block(Paragraph::new()));
        }
        cells.push(Cell { props: CellProps { span: 1, ..Default::default() }, blocks, controls: Default::default() });
    }
    fn apply_cell_props(props: &mut CellProps, i: u8, info: &RowInfo) {
        if let Some((_, m)) = info.vmerge.iter().find(|(k, _)| *k == i) {
            props.vmerge = *m;
        }
        if let Some((_, w)) = info.widths.iter().rfind(|(k, _)| *k == i) {
            props.width = Some(*w);
        }
        if let Some((_, pct)) = info.width_pcts.iter().rfind(|(k, _)| *k == i) {
            props.width_pct = Some(*pct);
        }
        if let Some((_, s)) = info.shading.iter().rfind(|(k, _)| *k == i) {
            props.shading = *s;
        }
        if let Some((_, v)) = info.valign.iter().rfind(|(k, _)| *k == i) {
            props.valign = Some(*v);
        }
    }
    fn row_props_of(info: &RowInfo) -> RowProps {
        RowProps { height: info.height, height_rule: info.height_rule, header: info.header, cant_split: info.cant_split, ..Default::default() }
    }
    fn finalize_table_change(
        props: &mut TableProps,
        tbl_rev: Option<u32>,
        old_borders: Option<Option<Borders>>,
        old_align: Option<Option<Align>>,
        old_indent: Option<Option<f32>>,
    ) {
        if let Some(rev) = tbl_rev {
            let mut old_tp = props.clone();
            old_tp.fmt_change = None;
            if let Some(b) = old_borders {
                old_tp.borders = b;
            }
            if let Some(a) = old_align {
                old_tp.align = a;
            }
            if let Some(ind) = old_indent {
                old_tp.indent = ind;
            }
            props.fmt_change = PropChange::boxed(rev, old_tp);
        }
    }
    fn edge_width(edges: &[f32], idx: u8) -> Option<f32> {
        edges.windows(2).nth(idx as usize).map(|w| (w[1] - w[0]).max(0.0))
    }
    fn build_row(mut cells: Vec<Cell>, info: &RowInfo) -> Row {
        // Per-cell overrides first (sprm cell indices count pre-merge cells), then merges.
        for (i, c) in cells.iter_mut().enumerate() {
            let idx = i as u8;
            apply_cell_props(&mut c.props, idx, info);
            if let (Some(rev), Some(old_info)) = (info.fmt_rev, info.old.as_deref()) {
                let mut old_props = CellProps { span: 1, ..Default::default() };
                apply_cell_props(&mut old_props, idx, old_info);
                if let Some(&(a, b)) = old_info.merges.iter().take(MAX_COLS).find(|&&(a, b)| a == idx && b > a) {
                    old_props.span = (u32::from(b - a)).min(63);
                }
                let mut new_compare = c.props.clone();
                if let Some(&(a, b)) = info.merges.iter().take(MAX_COLS).find(|&&(a, b)| a == idx && b > a) {
                    new_compare.span = (u32::from(b - a)).min(63);
                }
                let old_override = old_props.width.is_some();
                let new_override = new_compare.width.is_some();
                let old_resolved = old_props.width.or_else(|| edge_width(&old_info.edges, idx));
                let new_resolved = new_compare.width.or_else(|| edge_width(&info.edges, idx));
                let width_differs = old_override != new_override || old_resolved != new_resolved;
                if width_differs {
                    old_props.width = old_resolved;
                    if !old_override && !new_override {
                        new_compare.width = new_resolved;
                    }
                }
                if width_differs || old_props != new_compare {
                    c.props.fmt_change = PropChange::boxed(rev, old_props);
                }
            }
        }
        for &(a, b) in info.merges.iter().take(MAX_COLS) {
            let a = a as usize;
            let b = (b as usize).min(cells.len());
            if a < b && b <= cells.len() && b - a > 1 {
                // The merged cell is as wide as its parts together; a part without a width
                // leaves that to the grid.
                let parts = cells.get(a..b).unwrap_or(&[]);
                let width = parts.iter().map(|c| c.props.width).sum::<Option<f32>>();
                let width_pct = parts.iter().map(|c| c.props.width_pct).sum::<Option<f32>>();
                let removed: Vec<Cell> = cells.drain(a + 1..b).collect();
                if let Some(first) = cells.get_mut(a) {
                    first.props.span = ((b - a) as u32).min(63);
                    first.props.width = width;
                    first.props.width_pct = width_pct;
                    for c in removed {
                        first.blocks.extend(c.blocks.into_iter().filter(|x| x.as_para().is_none_or(|p| !p.is_empty())));
                    }
                    if first.blocks.len() > 1 && first.blocks.first().and_then(|x| x.as_para()).is_some_and(Paragraph::is_empty) {
                        first.blocks.remove(0);
                    }
                }
            }
        }
        let mut row_props = row_props_of(info);
        if let (Some(rev), Some(old_info)) = (info.fmt_rev, info.old.as_deref()) {
            let old_rp = row_props_of(old_info);
            if old_rp != row_props {
                row_props.fmt_change = PropChange::boxed(rev, old_rp);
            }
        }
        Row { props: row_props, cells, controls: Default::default() }
    }
    fn flush_table(out: &mut Blocks, rows: &mut Vec<Row>, cells: &mut Vec<Cell>, cell: &mut Blocks, grid: &[f32], props: &TableProps, nested: bool) {
        if !cells.is_empty() || !cell.is_empty() {
            flush_cell(cells, cell);
            // A stray trailing row (no TTP of its own): size its cells from the grid.
            let mut stray = build_row(std::mem::take(cells), &RowInfo::default());
            for (i, c) in stray.cells.iter_mut().enumerate() {
                if c.props.width.is_none() && c.props.span == 1 {
                    c.props.width = grid.get(i).copied();
                }
            }
            rows.push(stray);
        }
        if rows.is_empty() {
            return;
        }
        if nested {
            // Unclosed or nested deeper than we model: keep the text, drop the table shape.
            for r in rows.iter() {
                for c in &r.cells {
                    out.extend(c.blocks.iter().cloned());
                }
            }
        } else {
            out.push(Arc::new(Block::Table(Table {
                props: props.clone(),
                grid: grid.to_vec(),
                rows: std::mem::take(rows),
                controls: Default::default(),
            })));
        }
        rows.clear();
    }

    for p in paras {
        let Some(info) = p.row else {
            if open {
                finalize_table_change(&mut props, tbl_rev.take(), old_borders.take(), old_align.take(), old_indent.take());
                flush_table(&mut out, &mut rows, &mut cells, &mut cell, &grid, &props, depth_seen > 1);
                grid.clear();
                // Table props are per-table (first row carrying the sprm wins within the
                // table): reset the accumulator so one table's borders, align, indent and
                // cell margins never leak into the next (the repro's first table wrote
                // Word's default 108-twip gap, and every later table — including the
                // change history with its own 40-twip gap — inherited 5.4 pt margins).
                props = TableProps::default();
                open = false;
                depth_seen = 0;
            }
            out.push(para_block(p.para));
            continue;
        };
        if !open {
            open = true;
        }
        depth_seen = depth_seen.max(info.depth);
        if grid.is_empty() {
            // Column widths from the table's first `sprmTDefTable`.
            grid = info.edges.windows(2).take(MAX_COLS).map(|w| (w[1] - w[0]).max(0.0)).collect();
        }
        if info.borders.is_some() && props.borders.is_none() {
            props.borders = info.borders;
            if let (Some(rev), Some(old_info)) = (info.fmt_rev, info.old.as_deref())
                && old_info.borders != info.borders
                && *tbl_rev.get_or_insert(rev) == rev
            {
                old_borders.get_or_insert(old_info.borders);
            }
        }
        if info.align.is_some() && props.align.is_none() {
            props.align = info.align;
            if let (Some(rev), Some(old_info)) = (info.fmt_rev, info.old.as_deref())
                && old_info.align != info.align
                && *tbl_rev.get_or_insert(rev) == rev
            {
                old_align.get_or_insert(old_info.align);
            }
        }
        if info.indent.is_some() && props.indent.is_none() {
            props.indent = info.indent;
            if let (Some(rev), Some(old_info)) = (info.fmt_rev, info.old.as_deref())
                && old_info.indent != info.indent
                && *tbl_rev.get_or_insert(rev) == rev
            {
                old_indent.get_or_insert(old_info.indent);
            }
        }
        // The preferred width is the table's too: the first row stating one gives it.
        if props.width.is_none() && props.width_pct.is_none() {
            match info.width {
                Some(Preferred::Points(w)) => props.width = Some(w),
                Some(Preferred::Percent(pct)) => props.width_pct = Some(pct),
                None => {}
            }
        }
        if info.cell_mark {
            // A row-end (TTP) mark terminates the row. Word writes rows as N content
            // cells each ended by their own cell mark, followed by an empty row-end mark
            // that carries the row's TDefTable (the 3GPP change history: 8 content marks
            // + an empty TTP whose TDefTable defines itcMac = 8). When that mark ends no
            // content of its own and the TDefTable already has a column per flushed cell,
            // it is a pure row terminator, not the end of a phantom (N+1)th cell — such a
            // cell has no column (width None) and shifts every real cell's span one grid
            // column over. A TTP mark with content, or one short of the TDefTable's
            // columns, still ends a real cell (rows without a TDefTable keep today's
            // shape: the count is unknowable, so the mark always flushes).
            let row_end_only = info.ttp && p.para.text.is_empty() && cell.is_empty() && !info.edges.is_empty() && cells.len() + 1 >= info.edges.len();
            // ...but a row-end mark with no cells before it still makes a (one-cell) row.
            let row_end_only = row_end_only && !cells.is_empty();
            if !p.para.text.is_empty() {
                cell.push(para_block(p.para));
            }
            if !row_end_only {
                flush_cell(&mut cells, &mut cell);
            }
            if info.ttp {
                let row = build_row(std::mem::take(&mut cells), &info);
                rows.push(row);
            }
        } else {
            cell.push(para_block(p.para));
        }
    }
    if open {
        finalize_table_change(&mut props, tbl_rev, old_borders, old_align, old_indent);
        flush_table(&mut out, &mut rows, &mut cells, &mut cell, &grid, &props, depth_seen > 1);
    }
    out
}

/// Cell-edge positions (points) from a `sprmTDefTable` operand: cb u16, itcMac u8, then
/// itcMac+1 twip boundaries followed by the TC80s (skipped). Edges are returned as stored:
/// per-row, in operand order; sorting and capping happen when the table grid is assembled.
fn def_table_edges(operand: &[u8]) -> Vec<f32> {
    let itc = operand.get(2).copied().unwrap_or(0) as usize;
    if itc == 0 {
        return Vec::new();
    }
    // itcMac is a u8, so this allocation stays tiny; the loop stops at the operand's end.
    let mut edges = Vec::with_capacity((itc + 1).min(256));
    for i in 0..=itc {
        match operand.get(3 + i * 2..3 + i * 2 + 2) {
            Some(b) => edges.push(i16::from_le_bytes([b[0], b[1]]) as f32 / 20.0),
            None => break,
        }
    }
    edges
}

/// The preferred widths the TC80s of a `sprmTDefTable` operand state, by cell index: `wWidth`
/// in the unit of `tcgrf.ftsWidth` (bits 9-11; [MS-DOC] TC80, TCGRF). The TC80s follow the
/// `itcMac + 1` edges; cells without one, or with a nil or automatic width, state none (Word 97
/// leaves the unit bits zero).
fn def_table_widths(operand: &[u8]) -> Vec<(u8, Preferred)> {
    let itc = operand.get(2).copied().unwrap_or(0) as usize;
    let tcs = operand.get(3 + (itc + 1) * 2..).unwrap_or(&[]);
    let mut out = Vec::new();
    for (i, tc) in tcs.as_chunks::<TC80_LEN>().0.iter().take(itc.min(MAX_COLS)).enumerate() {
        if let [g0, g1, w0, w1, ..] = tc
            && let Some(w) = preferred((u16::from_le_bytes([*g0, *g1]) >> 9) as u8 & 7, [*w0, *w1], 100.0)
        {
            out.push((i as u8, w));
        }
    }
    out
}

/// A preferred width from its `Fts` unit and `wWidth`: twips or fiftieths of a percent (at most
/// `max_pct`). Zero asks for nothing, as do the other units.
fn preferred(fts: u8, w: [u8; 2], max_pct: f32) -> Option<Preferred> {
    match fts {
        FTS_DXA => Some(Preferred::Points((i16::from_le_bytes(w) as f32 / 20.0).clamp(0.0, 1584.0))),
        FTS_PERCENT => Some(Preferred::Percent((u16::from_le_bytes(w) as f32 / 50.0).clamp(0.0, max_pct))),
        _ => None,
    }
    .filter(|p| !matches!(p, Preferred::Points(w) | Preferred::Percent(w) if *w <= 0.0))
}

/// Table borders from `sprmTTableBorders80`: cb (0x18) then six Brc80s in the order top,
/// left, bottom, right, inside-horizontal, inside-vertical, read as paragraph borders are.
fn table_borders(operand: &[u8]) -> Option<Borders> {
    let b = |i: usize| operand.get(1 + i * 4..1 + i * 4 + 4).and_then(fmt::brc80);
    Some(Borders { top: b(0), left: b(1), bottom: b(2), right: b(3), between: b(4), inside_v: b(5) })
}

/// Background colour from a 10-byte `Shd`: cvFore, cvBack (COLORREFs), ipat. Solid patterns
/// show the foreground; clear (0) and the other patterns show the background (Word writes a
/// plain cell fill as clear with cvBack); nil (0xFFFF) and automatic colours are no fill.
fn shd_rgb(b: &[u8]) -> Option<Rgb> {
    let cv = |b: &[u8]| -> Option<Rgb> {
        match b {
            [_, _, _, 0xFF] => None, // fAuto
            [r, g, bl, _] => Some(Rgb(*r, *g, *bl)),
            _ => None,
        }
    };
    let ipat = b.get(8..10).map(|x| u16::from_le_bytes([x[0], x[1]]))?;
    match ipat {
        0xFFFF => None,
        1 => cv(b.get(0..4)?),
        _ => cv(b.get(4..8)?),
    }
}

/// Background colour from a 2-byte `Shd80` (icoFore, icoBack, ipat bit-fields). As in
/// [`shd_rgb`], solid shows the foreground and clear (0) the background, which is how Word
/// 97 writes a plain fill; ico 0 is automatic (no fill).
fn shd80_rgb(b: &[u8]) -> Option<Rgb> {
    let v = u16::from_le_bytes([*b.first()?, *b.get(1)?]);
    let fore = v & 0x1F;
    let back = (v >> 5) & 0x1F;
    let ipat = v >> 10;
    if fore == 0x1F && back == 0x1F {
        return None;
    }
    fmt::ico(if ipat == 1 { fore as u8 } else { back as u8 })
}

fn u16_of(p: &Prl) -> Option<u16> {
    match p.operand {
        [b0, b1, ..] => Some(u16::from_le_bytes([*b0, *b1])),
        _ => None,
    }
}

fn s16(p: &Prl) -> Option<i16> {
    u16_of(p).map(|v| v as i16)
}

fn i32_of(p: &Prl) -> Option<i32> {
    match p.operand {
        [b0, b1, b2, b3, ..] => Some(i32::from_le_bytes([*b0, *b1, *b2, *b3])),
        _ => None,
    }
}
