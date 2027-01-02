//! Floating tables read: ODF has no floating table, only a frame whose text box holds the table.

use super::{Attrs, Body, FBlock, FTable, Kind, Para, get, model};
use crate::text::frames::{Graphic, table_float};
use crate::text::styles::Styles;
use craft_wordmodel::para::{Anchor, Float};
use craft_wordmodel::props::{TableFloat, TextVert};

/// How far a table's width may be from its frame's for the two to be the same, points: lengths
/// are written rounded.
const SAME_WIDTH: f32 = 1.0;

/// The least height a table row that states none is taken to have, points: a line of text.
const ROW_HEIGHT: f32 = 12.0;

/// An open frame placed where a floating table can be.
pub(in crate::text) struct TableFrame {
    float: TableFloat,
    /// Its width as a share of the text's (`style:rel-width`), percent.
    width_pct: Option<f32>,
    /// Where its markup starts in [`Body::raw`].
    from: usize,
}

/// A floating table read from a frame in a paragraph, and where the frame's markup is in
/// [`Body::raw`].
pub(in crate::text) struct AnchoredTable {
    pub(in crate::text) table: FTable,
    markup: std::ops::Range<usize>,
}

/// Whether a frame looks as a floating table does: nothing drawn or kept free around its text,
/// which it grows to and which runs across and doesn't go on in another box.
fn is_bare(look: &model::BoxLook) -> bool {
    look.line.is_none()
        && look.fill.is_none()
        && look.inset.is_none_or(|inset| inset == [0.0; 4])
        && look.auto_fit
        && look.vert == TextVert::Horz
        && look.chain.as_deref().is_none_or(|c| c.next.is_none())
}

/// Whether paragraph `p` shows nothing: no text, list mark, line or shading.
fn is_blank(p: &Para) -> bool {
    let shaded = p.extra.as_ref().is_some_and(|x| x.shading.is_some());
    p.inlines.is_empty() && p.list.is_none() && p.kind != Kind::Rule && p.borders.is_none() && !p.page_break && !shaded
}

/// The room a paragraph leaves around its text, by its own formatting, its styles or its list.
#[derive(Clone, Copy, Default)]
pub(in crate::text) struct ParaRoom {
    /// Its text area is not the text column's.
    indented: bool,
    /// It has space above or below it, other than every paragraph of the document has.
    spaced: bool,
}

impl ParaRoom {
    pub(in crate::text) fn of(styles: &Styles, style: Option<&str>, in_list: bool) -> ParaRoom {
        let is_set = |length: Option<f32>| length.is_some_and(|l| l != 0.0);
        let (own, usual) = (styles.shown_spacing(style), styles.doc_spacing());
        ParaRoom {
            indented: in_list || is_set(own.left) || is_set(own.right),
            spaced: (is_set(own.before) && own.before != usual.before) || (is_set(own.after) && own.after != usual.after),
        }
    }
}

/// The least height of table `t`, points: its rows' own heights, or a line of text each.
fn least_height_of(t: &FTable) -> f32 {
    let heights = t.extra.as_ref().map_or(&[][..], |x| &x.heights);
    let of_row = |row: usize| match heights.get(row).copied().flatten() {
        Some((height, true)) => height,
        Some((height, false)) => height.max(ROW_HEIGHT),
        None => ROW_HEIGHT,
    };
    (0..t.rows.len()).map(of_row).sum()
}

/// The table `blocks` are, alone or before an empty paragraph, which leaves the room `last`.
fn only_table(blocks: &mut [FBlock], last: ParaRoom) -> Option<&mut FTable> {
    match blocks {
        [FBlock::Table(t)] => Some(t),
        [FBlock::Table(t), FBlock::Para(p)] if is_blank(p) && !last.spaced => Some(t),
        _ => None,
    }
}

impl Body<'_> {
    /// The frame starting (`a`, placed as `f` in graphic style `g`) as a floating table's, when it
    /// is in a paragraph, outside a link, and placed as a table can be.
    pub(in crate::text) fn table_frame_of(&self, a: &Attrs, f: &Float, g: &Graphic) -> Option<TableFrame> {
        // A floating table is placed from the column, never from an indented paragraph's text area.
        let from_text_area = f.h_rel == Anchor::Column;
        let moved = from_text_area && self.para_rooms.last().is_some_and(|room| room.indented);
        let in_paragraph = self.para.is_some() && self.group_at.is_none() && !moved;
        let float = table_float(a, f, g).filter(|_| in_paragraph && self.cur_fmt().link.is_none())?;
        let width_pct =
            get(a, "style:rel-width").and_then(|v| v.trim().strip_suffix('%')?.trim().parse::<f32>().ok()).filter(|p| p.is_finite() && *p > 0.0);
        Some(TableFrame { float, width_pct, from: self.tag_start })
    }

    /// The open frame ends: true when it was a floating table's, which now waits for the end of
    /// the paragraph it is anchored to. A frame with anything a floating table can't keep (other
    /// text, a line or fill, a description, room beside or below the table) stays a text box.
    pub(in crate::text) fn end_table_frame(&mut self) -> bool {
        let Some(open) = self.table_frame.take() else { return false };
        let Some((Some(width), least_height, _, description, ..)) = &self.frame else { return false };
        let (width, least_height) = (*width, least_height.unwrap_or(0.0));
        if !is_bare(&self.frame_look) || !description.trim().is_empty() {
            return false;
        }
        let Some(table) = self.frame_box.as_mut().and_then(|blocks| only_table(blocks, self.para_room)) else { return false };
        if least_height > least_height_of(table) {
            return false;
        }
        let (columns, stated) = (table.cols().max(1), table.widths.iter().sum::<f32>());
        let fills = table.extra.as_ref().is_some_and(|x| x.width_pct == Some(100.0));
        if table.widths.is_empty() {
            table.widths = vec![width / columns as f32; columns];
        } else if fills && stated > 0.0 {
            table.widths.iter_mut().for_each(|w| *w *= width / stated);
        } else if (stated - width).abs() > SAME_WIDTH {
            return false;
        }
        let mut table = std::mem::take(table);
        let extra = table.extra.get_or_insert_default();
        extra.float = Some(open.float);
        (extra.width, extra.width_pct) = if open.width_pct.is_some() { (None, open.width_pct) } else { (Some(width), None) };
        self.anchored.push(AnchoredTable { table, markup: open.from..self.tag_end });
        (self.frame, self.frame_box, self.frame_float) = (None, None, None);
        self.frame_look = model::BoxLook::default();
        true
    }

    /// The markup `xml` of the paragraph being read, which starts at `from` in [`Body::raw`],
    /// without the frames of the tables floating at it: each table keeps its own frame's, so
    /// either is written as read whatever becomes of the other.
    pub(in crate::text) fn without_anchored(&mut self, xml: &str, from: usize) -> Option<String> {
        let mut rest = String::with_capacity(xml.len());
        let mut done = 0;
        for a in &mut self.anchored {
            let (start, end) = (a.markup.start.checked_sub(from)?, a.markup.end.checked_sub(from)?);
            rest.push_str(xml.get(done..start)?);
            a.table.kept = Some(std::sync::Arc::from(xml.get(start..end)?));
            done = end;
        }
        rest.push_str(xml.get(done..)?);
        Some(rest)
    }
}
