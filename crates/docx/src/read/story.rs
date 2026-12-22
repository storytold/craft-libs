//! Stories: blocks, paragraphs, runs, fields, drawings, tables.

use std::sync::Arc;

use craft_wordmodel::connector::{ConnEnd, ShapeExtra};
use craft_wordmodel::control::{ContentControl, ControlWrap};
use craft_wordmodel::effects::{Glow, Shadow, ShapeEffects};
use craft_wordmodel::graphic::{Embedded, Graphic, GraphicItem, GraphicKind};
use craft_wordmodel::para::{AltText, Anchor, Float, FloatAlign, NoteKind, PTabAlign, PTabBase, ShapeKind, Wrap, WrapText, cap_alt};
use craft_wordmodel::props::{CharProps, NumChange, PropChange, Rgb, TextColor};
use craft_wordmodel::table::{Cell, MAX_COLS, MAX_ROWS, Row, Table};
use craft_wordmodel::{Block, Blocks, InlineObject, Paragraph, PartKind, RevisionKind, Run, para_block};

use super::Reader;
use super::props::{sectpr, tcpr, trpr};
use super::shape_style::{own_fill, preset_kind, shape_paint, vml_color, vml_fill, vml_fraction, vml_preset_kind};
use crate::package::{ContentTypes, Rels, rt};
use crate::units::{int, measure, u32_of};
use crate::xml::{El, Node};
use craft_wordmodel::wordart::TextWarp;

mod blocks;
mod drawing;
mod fields;
mod locked_canvas;
mod runs;
mod vml;

const INK_URI: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingInk";
const INK_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml";
/// The `a:graphicData` URI of an Office 2016 chart (`cx:chart`).
const CHARTEX_URI: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";

/// Deepest table nesting we build (deeper tables become plain paragraphs).
const MAX_TABLE_DEPTH: usize = 24;
/// Deepest field nesting we track.
const MAX_FIELD_DEPTH: usize = 32;
/// Deepest text-box-in-text-box nesting.
const MAX_STORY_DEPTH: usize = 4;
/// Deepest `v:group` nesting followed (hostile files).
const MAX_VML_GROUP_DEPTH: usize = 8;
/// Longest field code we keep (Zotero's citation codes embed item data as JSON).
const MAX_INSTR: usize = 2 * 1024 * 1024;
/// Longest legacy form field definition (`w:ffData`) we keep.
const MAX_FORM: usize = 64 * 1024;

/// Inherited run context (from `w:hyperlink`, `w:ins`, `w:del` wrappers).
#[derive(Clone, Default)]
pub struct RunCtx {
    link: Option<String>,
    link_location: Option<String>,
    link_tooltip: Option<std::sync::Arc<str>>,
    link_history: Option<craft_wordmodel::props::LinkHistory>,
    ins: Option<u32>,
    del: Option<u32>,
}

#[derive(PartialEq)]
enum Phase {
    Instr,
    Result,
}

/// A buffered piece of a field's result. Objects are boxed: an inline object is much larger than
/// a string.
enum Item {
    Text(String),
    Obj(Box<InlineObject>),
}

/// The pieces of a field's buffered result that one source run gave, with the run's `w:rsidRPr`
/// (`formatting`) and `w:rsidR` (`editing`).
struct BufferedRun {
    items: std::ops::Range<usize>,
    formatting: Option<String>,
    editing: Option<String>,
}

struct FieldState {
    instr: String,
    phase: Phase,
    spilled: bool,
    buf: Vec<(Item, CharProps)>,
    /// The source runs of `buf`, for a result that becomes ordinary text again.
    sources: Vec<BufferedRun>,
    props: CharProps,
    locked: bool,
    /// `w:dirty` from the begin marker: the result is stale, Word refreshes it on open.
    dirty: bool,
    /// Kept as a range field: its result flows into the document as ordinary content between
    /// `FieldStart` and `FieldEnd` markers instead of being buffered.
    range: bool,
    /// The font size of each piece of the code (where it starts in `instr`): an enclosure's
    /// style is the size of its symbol and text (see [`craft_wordmodel::eq`]).
    sizes: Vec<(usize, Option<f32>)>,
    /// A legacy form field's `w:ffData`, as raw XML.
    form: String,
}

/// The last paragraph of a block list: its last block, or inside a final table the last
/// paragraph of its last cell (nested tables to [`MAX_TABLE_DEPTH`]).
fn last_para_mut(out: &mut Blocks, depth: usize) -> Option<&mut Paragraph> {
    match Arc::make_mut(out.last_mut()?) {
        Block::Para(p) => Some(p),
        Block::Table(t) if depth < MAX_TABLE_DEPTH => last_para_mut(&mut t.rows.last_mut()?.cells.last_mut()?.blocks, depth + 1),
        Block::Table(_) => None,
    }
}

/// The field that buffers content now: the innermost one that isn't a range field, unless it
/// has spilled (then content goes straight into the paragraph).
fn sink(sc: &mut StoryCtx) -> Option<&mut FieldState> {
    match sc.fields.iter_mut().rev().find(|f| !f.range) {
        Some(f) if !f.spilled => Some(f),
        _ => None,
    }
}

/// The field that buffers content now (its index) and how many pieces it holds.
fn buffering(sc: &StoryCtx) -> Option<(usize, usize)> {
    let at = sc.fields.iter().rposition(|f| !f.range)?;
    sc.fields.get(at).filter(|f| !f.spilled).map(|f| (at, f.buf.len()))
}

/// Per-story parsing state (fields may span paragraphs; block-level markers wait for the next
/// paragraph).
#[derive(Default)]
pub struct StoryCtx {
    fields: Vec<FieldState>,
    ignored_begins: usize,
    pending: Vec<InlineObject>,
    /// Text-box nesting depth.
    pub story_depth: usize,
    /// Reading a header or footer (not a text box inside one): where Word keeps its watermark.
    pub in_hf: bool,
    /// Reading a table cell's paragraphs (not a text box inside one).
    in_cell: bool,
}

/// Paragraph content under construction.
#[derive(Default)]
struct PB {
    text: String,
    runs: Vec<Run>,
    objects: Vec<InlineObject>,
    run_boundaries: Vec<usize>,
    run_formatting_revisions: Vec<(usize, String)>,
    run_editing_revisions: Vec<(usize, String)>,
    /// The end of the last buffered field result put into `text`: the run that ends a field
    /// gave none of the text before it.
    flushed_to: usize,
}

impl PB {
    /// A source run gave `start..end` of the text.
    fn note_run(&mut self, start: usize, end: usize, formatting: Option<String>, editing: Option<String>) {
        self.run_boundaries.push(start);
        self.run_boundaries.push(end);
        if end > start {
            self.run_formatting_revisions.extend(formatting.map(|id| (start, id)));
            self.run_editing_revisions.extend(editing.map(|id| (start, id)));
        }
    }

    /// A buffered field result was put into the text, piece `i` at `at[i]` (and one more entry
    /// for its end): its source runs are the paragraph's.
    fn note_buffered_runs(&mut self, at: &[usize], sources: Vec<BufferedRun>) {
        for s in sources {
            if let (Some(&start), Some(&end)) = (at.get(s.items.start), at.get(s.items.end)) {
                self.note_run(start, end, s.formatting, s.editing);
            }
        }
        self.flushed_to = self.text.len();
    }

    fn push_text(&mut self, s: &str, props: &CharProps) {
        if s.is_empty() {
            return;
        }
        self.text.push_str(s);
        self.push_run(s.len(), props);
    }
    fn push_obj(&mut self, o: InlineObject, props: &CharProps) {
        self.text.push(craft_wordmodel::para::OBJ);
        self.objects.push(o);
        self.push_run(craft_wordmodel::para::OBJ.len_utf8(), props);
    }
    fn push_run(&mut self, len: usize, props: &CharProps) {
        match self.runs.last_mut() {
            Some(r) if r.props == *props => r.len += len,
            _ => self.runs.push(Run { len, props: props.clone() }),
        }
    }
}

/// Clean text from `w:t`: drop characters with special meaning in the model and control
/// characters XML producers shouldn't have put there.
fn clean_text(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\n' | '\r' => Some(' '),
            '\t' => Some('\t'),
            craft_wordmodel::para::OBJ => None,
            c if (c as u32) < 0x20 => None,
            c => Some(c),
        })
        .collect()
}

fn children_of_choice(ac: &El) -> Option<&El> {
    // Prefer a Choice whose requirements we understand; else the Fallback; else any Choice.
    // `m`: Office Math (a producer may guard an equation with a picture fallback, #1273).
    const KNOWN: &[&str] = &["wps", "wpg", "wpc", "wpi", "w14", "w15", "wp14", "a14", "w16se", "w16cid", "w16", "w16cex", "w16sdtdh", "v", "m"];
    let ok = |c: &El| c.attr("Requires").unwrap_or("").split_whitespace().all(|r| KNOWN.contains(&r));
    ac.children("mc:Choice").find(|c| ok(c)).or_else(|| ac.child("mc:Fallback")).or_else(|| ac.child("mc:Choice"))
}

/// Gather `name` children (rows, cells), looking through content controls, custom XML and the
/// selected alternate-content branch; each with the content controls that open before it and how
/// many close after it. `pending` holds controls opened but not yet given to an element.
fn collect<'a>(e: &'a El, name: &str, out: &mut Vec<(&'a El, ControlWrap)>, pending: &mut Vec<ContentControl>, depth: usize) {
    if depth > 8 {
        return;
    }
    for k in e.els() {
        if k.name == name {
            out.push((k, ControlWrap { open: std::mem::take(pending), close: 0 }));
        } else if k.name == "w:sdt" {
            if let Some(c) = k.child("w:sdtContent") {
                let mut ctl = super::sdt::sdt_pr(k.child("w:sdtPr"), true);
                ctl.end_pr_xml = super::sdt::sdt_end_pr(k.child("w:sdtEndPr"));
                let before = out.len();
                pending.push(ctl);
                collect(c, name, out, pending, depth + 1);
                let grew = out.len() > before;
                match out.last_mut() {
                    Some((_, w)) if grew => w.close = w.close.saturating_add(1),
                    // Nothing inside: the control goes (as before).
                    _ => {
                        pending.pop();
                    }
                }
            }
        } else if k.name == "w:customXml" {
            collect(k, name, out, pending, depth + 1);
        } else if k.name == "mc:AlternateContent"
            && let Some(branch) = children_of_choice(k)
        {
            collect(branch, name, out, pending, depth + 1);
        }
    }
}

/// Placeholder text as read from a control showing it: one line, bounded.
fn placeholder_of(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(craft_wordmodel::control::MAX_CONTROL_TEXT).collect::<String>().trim().to_string()
}

fn on_off_attr(e: &El, name: &str) -> bool {
    e.attr(name).is_some_and(|v| !crate::units::is_off_val(v))
}
