//! Paragraphs in a text frame (Word's `w:framePr`: a page number set at the margin of a footer, an
//! address placed on a letter) as text boxes, for formats that place text only in those
//! ([`super::FlowOpts::frames`]).

use super::types::{BoxLook, FBlock, Inline, MAX_DEPTH, Para};
use craft_wordmodel::para::{Anchor, Float, FloatAlign, ShapeKind, Wrap};
use craft_wordmodel::props::TextFrame;
use craft_wordmodel::{Block, Document, Paragraph};

/// The frames read since the last paragraph outside one, which holds them: Word places a frame by
/// the paragraph after it.
#[derive(Default)]
pub(super) struct TextFrames(Vec<(TextFrame, Vec<FBlock>)>);

impl TextFrames {
    /// Block `b` was read as the flow blocks `out[from..]`: they move to the frame it is in, or
    /// it holds the frames before it.
    pub(super) fn place(&mut self, doc: &Document, b: &Block, from: usize, out: &mut Vec<FBlock>) {
        if let Some(f) = frame_of(doc, b).filter(|_| out.get(from..).is_some_and(|b| boxable(b, 0))) {
            let blocks = out.drain(from.min(out.len())..);
            // Blocks in a row with the same frame are in it together.
            match self.0.last_mut().filter(|(last, _)| *last == f) {
                Some((_, text)) => text.extend(blocks),
                None => self.0.push((f, blocks.collect())),
            }
        } else if let Some(FBlock::Para(holder)) = out.get_mut(from) {
            self.put_in(holder);
        } else {
            // A table can't hold them.
            let rest = out.split_off(from.min(out.len()));
            self.close(out);
            out.extend(rest);
        }
    }

    /// Nothing follows: an empty paragraph holds the frames still waiting for one.
    pub(super) fn close(&mut self, out: &mut Vec<FBlock>) {
        if !self.0.is_empty() {
            let mut holder = Para::default();
            self.put_in(&mut holder);
            out.push(FBlock::Para(holder));
        }
    }

    fn put_in(&mut self, holder: &mut Para) {
        if self.0.is_empty() {
            return;
        }
        // Its markup as read is without them.
        holder.kept = None;
        holder.inlines.splice(0..0, self.0.drain(..).map(|(f, blocks)| text_box(&f, blocks)));
    }
}

/// Whether `blocks` can be a text box's text: one holds no text box, group, note or comment (see
/// `drawing_inline`), so a framed paragraph with one stays in the text instead of losing it.
fn boxable(blocks: &[FBlock], depth: usize) -> bool {
    let held = |i: &Inline| {
        matches!(i, Inline::Shape { kind: ShapeKind::TextBox, .. } | Inline::Group { .. } | Inline::Note { .. } | Inline::Comment { .. })
            || matches!(i, Inline::CommentEnd(_))
    };
    depth <= MAX_DEPTH
        && blocks.iter().all(|b| match b {
            FBlock::Para(p) => !p.inlines.iter().any(held),
            FBlock::Table(t) => t.rows.iter().flatten().all(|c| boxable(&c.blocks, depth + 1)),
        })
}

/// The text frame `b` is in: a paragraph's own or its style's, or the one that every paragraph
/// of a table is in. A paragraph ending a section stays in the text, and so does
/// one whose frame places it nowhere.
fn frame_of(doc: &Document, b: &Block) -> Option<TextFrame> {
    let own = |p: &Paragraph| doc.styles.resolve_para(&p.props).frame.filter(|f| f.x != 0.0 || f.x_align.is_some() || !level_with_text(f));
    match b {
        Block::Para(p) => own(p).filter(|_| p.section.is_none()),
        Block::Table(t) => {
            let mut cells = t.rows.iter().flat_map(|r| &r.cells).flat_map(|c| c.blocks.iter()).map(|b| b.as_para().and_then(own));
            cells.next()?.filter(|f| cells.all(|c| c.as_ref() == Some(f)))
        }
    }
}

/// Whether `f` is as far down as its text: Word's vertical offset 0 is "in line", whatever the
/// anchor (it writes 1 twentieth of a point for an offset of 0).
fn level_with_text(f: &TextFrame) -> bool {
    f.y == 0.0 && f.y_align.is_none()
}

/// Frame `f` with the paragraphs `blocks` as a text box: without margins, fill or line of its own,
/// growing to its text unless its height is exact, and as wide as its text (width 0) when the
/// frame states no width.
fn text_box(f: &TextFrame, blocks: Vec<FBlock>) -> Inline {
    let anchor = |name: &str, text: Anchor| match name {
        "margin" => Anchor::Margin,
        "page" => Anchor::Page,
        _ => text,
    };
    let align = |name: &Option<String>| {
        Some(match name.as_deref()? {
            "left" | "top" => FloatAlign::Start,
            "center" => FloatAlign::Center,
            "right" | "bottom" => FloatAlign::End,
            "inside" => FloatAlign::Inside,
            "outside" => FloatAlign::Outside,
            _ => return None,
        })
    };
    let float = Float {
        // As WordCraft lays frames out.
        wrap: match f.wrap.as_str() {
            "notBeside" => Wrap::TopAndBottom,
            "none" => Wrap::InFrontOfText,
            "tight" => Wrap::Tight,
            "through" => Wrap::Through,
            _ => Wrap::Square,
        },
        h_rel: anchor(&f.h_anchor, Anchor::Column),
        v_rel: if level_with_text(f) { Anchor::Paragraph } else { anchor(&f.v_anchor, Anchor::Paragraph) },
        x: f.x,
        y: f.y,
        h_align: align(&f.x_align),
        // A frame placed by its paragraph has no vertical alignment.
        v_align: align(&f.y_align).filter(|_| f.v_anchor != "text"),
        dist: f.h_space,
        dist_top: f.v_space,
        dist_bottom: f.v_space,
        ..Float::default()
    };
    let look = BoxLook { fill: None, line: None, inset: Some([0.0; 4]), auto_fit: f.h.is_none() || !f.h_exact, ..BoxLook::default() };
    Inline::Shape {
        kind: ShapeKind::TextBox,
        w: f.w.unwrap_or(0.0),
        h: f.h.unwrap_or(0.0),
        float: Some(Box::new(float)),
        blocks,
        look,
        path: None,
        link: None,
    }
}
