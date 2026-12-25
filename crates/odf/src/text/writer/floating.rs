//! Floating tables written: each in the text box of a frame that sits where the table does,
//! anchored to the paragraph after it.

use super::{FBlock, FTable, Inline, Para, Writer, drawing, index_at, model, pt};
use crate::text::frames;
use crate::text::xml::{Ev, events_at};
use craft_wordmodel::para::{Anchor, FloatAlign, ShapeKind};

/// The markup of a paragraph (after any drawings kept with it) with the frames `anchored` put
/// first in it. `None` when it has no paragraph.
pub(super) fn anchoring(xml: &str, anchored: &str) -> Option<String> {
    let (mut depth, mut tag_end) = (0usize, None);
    events_at(xml.as_bytes(), |ev, (_, end)| match ev {
        Ev::Start(q, _) => {
            if depth == 0 && matches!(q.as_str(), "text:p" | "text:h") {
                tag_end.get_or_insert((end, q));
            }
            depth += 1;
        }
        Ev::End(_) => depth = depth.saturating_sub(1),
        Ev::Text(_) => {}
    });
    let (end, name) = tag_end?;
    let (tag, rest) = (xml.get(..end)?, xml.get(end..)?);
    Some(match tag.strip_suffix("/>") {
        Some(tag) => format!("{tag}>{anchored}</{name}>{rest}"),
        None => format!("{tag}{anchored}{rest}"),
    })
}

/// Whether the paragraph at `blocks[i]` can anchor the frames before it: not one that begins an
/// index or a run kept as read, which are written whole.
fn anchors(blocks: &[FBlock], i: usize) -> bool {
    matches!(blocks.get(i), Some(FBlock::Para(p)) if p.index.is_none()) && index_at(blocks, i).is_none()
}

/// Whether table `t` holds a note, a comment or a text box, which aren't read back from a frame's
/// text.
fn holds_stories(t: &FTable, depth: usize) -> bool {
    depth < model::MAX_DEPTH
        && t.rows.iter().flatten().flat_map(|cell| &cell.blocks).any(|b| match b {
            FBlock::Para(p) => p.inlines.iter().any(|i| is_story(i, 0)),
            FBlock::Table(t) => holds_stories(t, depth + 1),
        })
}

fn is_story(inline: &Inline, depth: usize) -> bool {
    match inline {
        Inline::Note { .. } | Inline::Comment { .. } => true,
        // A text box is lost without text too, with its line and fill.
        Inline::Shape { kind, blocks, .. } => *kind == ShapeKind::TextBox || !blocks.is_empty(),
        Inline::Group { members, .. } => depth < model::MAX_GROUP_DEPTH && members.iter().any(|m| is_story(&m.inline, depth + 1)),
        _ => false,
    }
}

impl Writer {
    /// Whether table `t` is written in a frame of its own: it floats, nothing in it would be lost
    /// there, and it isn't in a note or another frame's text, where a frame's text isn't read back.
    pub(super) fn floats(&self, t: &FTable, depth: usize) -> bool {
        depth < model::MAX_DEPTH
            && self.note_parent.is_none()
            && !self.in_box
            && t.extra.as_ref().is_some_and(|x| x.float.is_some())
            && !holds_stories(t, depth)
    }

    /// The floating table `t` at `blocks[i]`: its frame goes in the paragraph after it, or in an
    /// empty one of its own when none can hold it.
    pub(super) fn floating_table(&mut self, t: &FTable, blocks: &[FBlock], i: usize, out: &mut String, depth: usize) {
        self.close_ins(out);
        let wrap = t.wrap.as_deref().filter(|_| self.wraps_at(depth));
        let skipped = self.open_wrap(wrap, out);
        // The page it starts is its paragraph's to start.
        let (master, before) = (self.master.take(), std::mem::take(&mut self.anchored));
        let frame = self.table_frame(t, depth);
        (self.master, self.anchored) = (master, before + &frame);
        let ends_section = wrap.is_some_and(|w| w.1 > skipped);
        let held = anchors(blocks, i + 1) || matches!(blocks.get(i + 1), Some(FBlock::Table(t)) if self.floats(t, depth));
        if ends_section || !held {
            self.para_in(&Para::default(), None, out);
            out.push('\n');
        } else if depth == 0 {
            self.pending_start = self.master.take();
        }
        self.close_wrap(wrap, skipped, out);
    }

    /// The frame of the floating table `t`, as read while it is what was read.
    fn table_frame(&mut self, t: &FTable, depth: usize) -> String {
        let mut out = String::new();
        if t.kept.as_ref().is_some_and(|xml| self.kept_markup(xml, &mut out)) {
            return out;
        }
        let Some((extra, float)) = t.extra.as_deref().and_then(|x| Some((x, x.float?))) else { return out };
        let in_box = std::mem::replace(&mut self.in_box, true);
        let n = self.tables.len();
        let mut body = String::new();
        self.table(t, &mut body, depth);
        self.in_box = in_box;
        // It fills its frame, which has its relative width.
        if let Some((_, width_pct)) = self.table_looks.get_mut(n) {
            *width_pct = None;
        }
        let width: f32 = self.tables.get(n).map_or(0.0, |columns| columns.iter().sum());
        let share = extra
            .width_pct
            .filter(|p| p.is_finite() && *p > 0.0)
            .map(|p| format!(" style:rel-width=\"{}%\"", (p.min(100.0) * 100.0).round() / 100.0));
        let (place, xy) = frames::frame_of_table(&float);
        // In a cell it is measured from the cell, not the page.
        let flow = if depth > 0 { " style:flow-with-text=\"true\"" } else { "" };
        let of_text = if share.is_some() { " loext:rel-width-rel=\"paragraph\"" } else { "" };
        let bare = model::BoxLook { fill: None, line: None, inset: Some([0.0; 4]), ..Default::default() };
        let look = drawing::box_look_attrs(&bare, &mut self.draw_defs, self.prefix);
        let style = self.graphic_style(format!("{}{place}{look}{flow}{of_text}", super::FRAME_PARENT));
        // At the foot of the page there is nowhere to go on from: a reader would try for ever.
        let at_foot = float.v_rel != Anchor::Paragraph && matches!(float.v_align, Some(FloatAlign::End | FloatAlign::Outside));
        let breaks = if at_foot { "" } else { " loext:may-break-between-pages=\"true\"" };
        self.boxes += 1;
        out.push_str(&format!(
            "<draw:frame draw:name=\"{}Frame{}\" draw:style-name=\"{style}\" text:anchor-type=\"paragraph\" svg:width=\"{}\"{}{xy} draw:z-index=\"{}\"{breaks}><draw:text-box fo:min-height=\"0pt\">{body}</draw:text-box></draw:frame>",
            self.prefix,
            self.boxes,
            pt(width),
            share.unwrap_or_default(),
            frames::z_index(None, self.stacking),
        ));
        out
    }
}
