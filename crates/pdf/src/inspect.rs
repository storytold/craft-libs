//! What a PDF's pages paint, for checking an export: each painted path with its bounds, whether it
//! fills and strokes and whether that paint overprints (`/OP` and `/op` in the graphics state),
//! each text-showing operator's position and paint, and each clip path set by `W`/`W*`.
//!
//! It reads the content streams with the syntax layer alone (feature `read`), without an
//! interpreter, so an app can check its own export against what it meant to paint. The caller
//! opens the PDF (for example with [`crate::open_slice_with_options_and_cancel`]), and [`Limits`]
//! bound the whole call.
//!
//! Positions are in points on the page as a layout app places them: from the top-left corner of
//! the TrimBox (the CropBox when there is none), y down, with the page's `/Rotate` and `/UserUnit`
//! applied; rects are `[x, y, w, h]`. Bounds are those of the path's points and control points,
//! without the stroke width. Form XObjects are read through, with their matrix and resources;
//! their BBox clips what they draw. Text render modes that clip (4 to 7) add no clip.
//!
//! Each page also lists its annotations, with their destinations and actions, and each painted
//! entry says whether it is marked content tagged `/Artifact` and which MCID marks it, so a
//! test can match it to the structure tree that [`document`] reads.

use crate::syntax::Pdf;
use crate::syntax::content::TypedIter;
use crate::syntax::content::ops::TypedInstruction as Op;
use crate::syntax::object::dict::keys::{BBOX, FORM, MATRIX, MCID, OP, OP_NS, RESOURCES, SUBTYPE, TRIM_BOX};
use crate::syntax::object::{Dict, Name, Object, ObjectIdentifier, Rect as PdfRect, Stream};
use crate::syntax::page::{Resources, Rotation};
use std::collections::HashMap;
use std::rc::Rc;

mod document;
pub use document::{
    Action, Annotation, Destination, DestinationNameKind, Document, Event, Layer, LayerState, NamedDestination, StructElement, StructKid, Target,
    document,
};

/// Deepest nesting of Form XObjects read.
const MAX_FORM_DEPTH: usize = 12;
/// Deepest marked-content nesting.
const MAX_MARKS: usize = 1024;
/// Deepest graphics state stack: the `q` saves at once, plus one state for the page and one for
/// each form being drawn.
const MAX_SAVES: usize = 1024;

/// Bounds on one call to [`inspect`] or [`document`]. Each budget runs across the whole call: a
/// page gets what the pages before it left, and a page or document cut short by a spent budget is
/// reported `truncated`.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Most pages one call reads; a call that selects more fails with [`Error::Pages`].
    pub max_pages: usize,
    /// Most entries (paths, texts and clips together) returned.
    pub max_entries: usize,
    /// Most operators read, counting a form's operators each time it is drawn.
    pub max_ops: usize,
    /// Most bytes decoded: each page's content, and each Form XObject's content once.
    pub max_decoded_bytes: usize,
    /// Most decoded bytes read through: each page's content, and a form's content each time it is
    /// drawn.
    pub max_walked_bytes: usize,
    /// Most objects examined outside the content streams: structure tree entries, name tree nodes
    /// and entries, annotations, actions, action targets, layers and field parents, counting a
    /// shared object each time it is reached. The default leaves a large tagged file (a few hundred
    /// thousand structure elements) well inside it.
    pub max_objects: usize,
    /// Most bytes of strings and names decoded, counting a shared string each time it is read.
    pub max_text_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_pages: 1000,
            max_entries: 200_000,
            max_ops: 20_000_000,
            max_decoded_bytes: 256 << 20,
            max_walked_bytes: 1 << 30,
            max_objects: 1_000_000,
            max_text_bytes: 64 << 20,
        }
    }
}

/// `[x, y, w, h]` in points on the page.
pub type PageRect = [f64; 4];

/// What one page paints, in content order within each list.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PageContent {
    /// The page's width and height in points.
    pub size: [f64; 2],
    pub paths: Vec<PathPaint>,
    pub texts: Vec<TextPaint>,
    /// Each clip path set by `W` or `W*`, by its bounds.
    pub clips: Vec<PageRect>,
    /// The page's annotations, in `/Annots` order.
    pub annotations: Vec<Annotation>,
    /// Part of the page was not read: a [`Limits`] budget ran out on it, it nests forms, saves
    /// graphics states or nests marked content deeper than the reader follows, it has more
    /// annotations, actions or action targets than the reader follows, content could not be
    /// decoded or was cut short, or the file has more named destinations than the reader follows
    /// (so a name may not resolve).
    pub truncated: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PathPaint {
    /// The path's own bounds, before clipping.
    pub rect: PageRect,
    pub fill: bool,
    pub stroke: bool,
    /// The fill overprints (false when the path isn't filled).
    pub overprint_fill: bool,
    /// The stroke overprints (false when the path isn't stroked).
    pub overprint_stroke: bool,
    /// Intersection of the active clips' bounds, not the exact clip geometry.
    pub clip: Option<PageRect>,
    /// Inside marked content tagged `/Artifact`.
    pub artifact: bool,
    /// The MCID of the innermost marked content that gives one.
    pub mcid: Option<i64>,
    /// The form stream that defines `mcid`, if it is not defined on the page itself.
    pub mcid_stream: Option<i32>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TextPaint {
    /// The baseline origin at the operator, including text rise. Glyph advances are not applied,
    /// so operators that follow one another without moving the text position share it.
    pub at: [f64; 2],
    /// The text render mode fills and strokes the glyphs. Invisible text is not listed.
    pub fill: bool,
    pub stroke: bool,
    pub overprint_fill: bool,
    pub overprint_stroke: bool,
    pub clip: Option<PageRect>,
    pub artifact: bool,
    pub mcid: Option<i64>,
    /// The form stream that defines `mcid`, if it is not defined on the page itself.
    pub mcid_stream: Option<i32>,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("the PDF has {count} page(s); page {index} (from 0) is not one of them")]
    PageIndex { index: usize, count: usize },
    #[error("{count} page(s) selected, more than the {limit} one call reads")]
    Pages { count: usize, limit: usize },
}

/// The pages of `pdf`, or only page `page` (from 0), within `limits`.
pub fn inspect(pdf: &Pdf, page: Option<usize>, limits: Limits) -> Result<Vec<PageContent>, Error> {
    let pages = pdf.pages();
    if let Some(index) = page
        && index >= pages.len()
    {
        return Err(Error::PageIndex { index, count: pages.len() });
    }
    let count = if page.is_some() { 1 } else { pages.len() };
    if count > limits.max_pages {
        return Err(Error::Pages { count, limit: limits.max_pages });
    }
    let mut walker = Walker {
        space: PageSpace { trim: PdfRect::ZERO, quarter_turns: 0, unit: 1.0 },
        content: PageContent::default(),
        stack: Vec::new(),
        marks: Vec::new(),
        path: None,
        clip_next: false,
        entries: limits.max_entries,
        ops: limits.max_ops,
        decoded: limits.max_decoded_bytes,
        walked: limits.max_walked_bytes,
        forms: HashMap::new(),
    };
    let links = document::Links::new(pdf, &limits);
    let mut out = Vec::new();
    for (i, p) in pages.iter().enumerate() {
        if page.is_some_and(|n| n != i) {
            continue;
        }
        // A TrimBox without area is no TrimBox, as the page model reads MediaBox and CropBox.
        let trim = p.raw().get::<PdfRect>(TRIM_BOX).filter(|r| r.width().abs() > 0.0 && r.height().abs() > 0.0).unwrap_or_else(|| p.crop_box());
        let quarter_turns = match p.rotation() {
            Rotation::None => 0,
            Rotation::Horizontal => 1,
            Rotation::Flipped => 2,
            Rotation::FlippedHorizontal => 3,
        };
        walker.space = PageSpace { trim, quarter_turns, unit: f64::from(p.user_unit()) };
        walker.content = PageContent { size: walker.space.size(), ..PageContent::default() };
        (walker.stack, walker.path, walker.clip_next) = (vec![State::default()], None, false);
        // The content reader says when a stream failed to decode or was cut short; the page's
        // decoded stream would leave that out.
        let max = walker.decoded.min(walker.walked);
        // One byte over the budget tells content that fits exactly from content that goes on.
        let mut reader = p.content_reader_for_inspection(max.saturating_add(1));
        let mut data = Vec::new();
        let mut room = max.min(1 << 20);
        while room > 0 && reader.read_into(&mut data, room) > 0 {
            room = max.saturating_sub(data.len()).min(1 << 20);
        }
        // Content that fills the budget exactly is whole when nothing follows it. The probe comes
        // first: the reader learns that its last piece ended early only when asked for more.
        let more = data.len() >= max && reader.read_into(&mut Vec::new(), 1) > 0;
        let cut = more || reader.truncated();
        walker.decoded = walker.decoded.saturating_sub(data.len().max(reader.materialized_len()));
        walker.walked = walker.walked.saturating_sub(data.len());
        let body = if cut { whole_tokens(&data) } else { &data };
        walker.run(&mut TypedIter::new(body), p.resources(), pdf, 0, None);
        let (annotations, annots_cut) = document::annotations(p, &walker.space, &links);
        walker.content.annotations = annotations;
        walker.content.truncated |= cut || annots_cut || links.truncated();
        out.push(std::mem::take(&mut walker.content));
    }
    Ok(out)
}

/// `data` up to its last whitespace or delimiter byte (ISO 32000-2 §7.2.3), so that content cut
/// short ends on a whole token: a cut operator such as `BT` must not read as another (`B`).
fn whole_tokens(data: &[u8]) -> &[u8] {
    let end = data
        .iter()
        .rposition(|b| {
            matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'\0' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
        })
        .unwrap_or(0);
    &data[..end]
}

/// A PDF matrix `[a b c d e f]`, applied to row vectors as in ISO 32000.
#[derive(Clone, Copy)]
struct Matrix([f64; 6]);

impl Matrix {
    const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn apply(&self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + c * y + e, b * x + d * y + f]
    }
    /// `self`, then `next`.
    fn then(&self, next: &Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [na, nb, nc, nd, ne, nf] = next.0;
        Self([a * na + b * nc, a * nb + b * nd, c * na + d * nc, c * nb + d * nd, e * na + f * nc + ne, e * nb + f * nd + nf])
    }
}

/// Maps the page's user space to page points: from the TrimBox's top-left corner, y down, turned
/// as the page displays.
#[derive(Clone, Copy)]
struct PageSpace {
    trim: PdfRect,
    /// `/Rotate` in quarter turns clockwise.
    quarter_turns: u8,
    unit: f64,
}

impl PageSpace {
    fn unturned(&self) -> [f64; 2] {
        [(self.trim.x1 - self.trim.x0) * self.unit, (self.trim.y1 - self.trim.y0) * self.unit]
    }

    fn size(&self) -> [f64; 2] {
        let [w, h] = self.unturned();
        if self.quarter_turns % 2 == 1 { [h, w] } else { [w, h] }
    }

    fn point(&self, x: f64, y: f64) -> [f64; 2] {
        let [w, h] = self.unturned();
        let (u, v) = ((x - self.trim.x0) * self.unit, (self.trim.y1 - y) * self.unit);
        match self.quarter_turns {
            1 => [h - v, u],
            2 => [w - u, h - v],
            3 => [v, w - u],
            _ => [u, v],
        }
    }

    fn rect(&self, b: Bounds) -> PageRect {
        let ([x0, y0], [x1, y1]) = (self.point(b[0], b[1]), self.point(b[2], b[3]));
        [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()]
    }
}

/// Bounds in PDF user space of the page: `[x0, y0, x1, y1]`.
type Bounds = [f64; 4];

fn grow(b: &mut Option<Bounds>, [x, y]: [f64; 2]) {
    let r = b.get_or_insert([x, y, x, y]);
    *r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
}

fn intersect(a: Option<Bounds>, b: Bounds) -> Bounds {
    match a {
        None => b,
        Some(a) => {
            let r = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
            // Disjoint clips leave nothing: an empty rect at the left/bottom corner of the overlap.
            [r[0], r[1], r[2].max(r[0]), r[3].max(r[1])]
        }
    }
}

#[derive(Clone)]
struct State {
    ctm: Matrix,
    overprint_fill: bool,
    overprint_stroke: bool,
    clip: Option<Bounds>,
    /// Text matrix and text line matrix (inside BT … ET), and the leading.
    tm: Matrix,
    tlm: Matrix,
    leading: f64,
    rise: f64,
    render_mode: i64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            ctm: Matrix::IDENTITY,
            overprint_fill: false,
            overprint_stroke: false,
            clip: None,
            tm: Matrix::IDENTITY,
            tlm: Matrix::IDENTITY,
            leading: 0.0,
            rise: 0.0,
            render_mode: 0,
        }
    }
}

/// One level of marked content, with what it inherits from the levels around it.
#[derive(Clone, Copy, Default)]
struct Mark {
    artifact: bool,
    mcid: Option<i64>,
    mcid_stream: Option<i32>,
}

struct Walker {
    space: PageSpace,
    content: PageContent,
    stack: Vec<State>,
    /// The open marked-content levels, innermost last.
    marks: Vec<Mark>,
    /// Bounds of the path being built, in user space of the page.
    path: Option<Bounds>,
    /// `W`/`W*` was given: the path clips once it is painted or ended.
    clip_next: bool,
    /// What the call may still return, read, decode and read through ([`Limits`]).
    entries: usize,
    ops: usize,
    decoded: usize,
    walked: usize,
    /// Each form decoded so far: its content and whether it decoded whole, or `None` when it
    /// failed to decode.
    forms: HashMap<ObjectIdentifier, Option<FormContent>>,
}

/// A form's decoded content, and whether it decoded whole.
type FormContent = (Rc<[u8]>, bool);

impl Walker {
    fn state(&mut self) -> &mut State {
        // The stack never empties: `Q` keeps the bottom state.
        let last = self.stack.len() - 1;
        &mut self.stack[last]
    }

    fn page_rect(&self, b: Bounds) -> PageRect {
        self.space.rect(b)
    }

    fn mark(&self) -> Mark {
        self.marks.last().copied().unwrap_or_default()
    }

    /// `BMC` or `BDC` with tag `tag` and, for `BDC`, its properties.
    fn begin_mark(&mut self, tag: &Name<'_>, props: Option<Dict<'_>>, stream: Option<i32>) {
        if self.marks.len() >= MAX_MARKS {
            self.content.truncated = true;
            return;
        }
        let outer = self.mark();
        let own_mcid = props.and_then(|p| p.get::<i64>(MCID));
        let (mcid, mcid_stream) = own_mcid.map_or((outer.mcid, outer.mcid_stream), |mcid| (Some(mcid), stream));
        self.marks.push(Mark { artifact: outer.artifact || tag.as_ref() == b"Artifact", mcid, mcid_stream });
    }

    /// Takes one entry from the budget: false, and the page `truncated`, when none is left.
    fn take_entry(&mut self) -> bool {
        if self.entries == 0 {
            self.content.truncated = true;
        }
        if self.content.truncated {
            return false;
        }
        self.entries -= 1;
        true
    }

    fn point(&mut self, x: f64, y: f64) {
        let p = self.state().ctm.apply(x, y);
        grow(&mut self.path, p);
    }

    /// The path ends: painted with `fill`/`stroke`, or only ended (`n`).
    fn paint(&mut self, fill: bool, stroke: bool) {
        let path = self.path.take();
        if (fill || stroke)
            && let Some(b) = path
            && self.take_entry()
        {
            let s = self.stack.last().cloned().unwrap_or_default();
            let clip = s.clip.map(|c| self.page_rect(c));
            let mark = self.mark();
            self.content.paths.push(PathPaint {
                rect: self.page_rect(b),
                fill,
                stroke,
                overprint_fill: fill && s.overprint_fill,
                overprint_stroke: stroke && s.overprint_stroke,
                clip,
                artifact: mark.artifact,
                mcid: mark.mcid,
                mcid_stream: mark.mcid_stream,
            });
        }
        if std::mem::take(&mut self.clip_next)
            && let Some(b) = path
        {
            let s = self.state();
            s.clip = Some(intersect(s.clip, b));
            if self.take_entry() {
                let r = self.page_rect(b);
                self.content.clips.push(r);
            }
        }
    }

    fn text(&mut self) {
        let s = self.stack.last().cloned().unwrap_or_default();
        // ISO 32000-2 §9.3.6: 0 fill, 1 stroke, 2 both, 3 neither; 4 to 7 the same and clip.
        let (fill, stroke) = match s.render_mode.rem_euclid(4) {
            0 => (true, false),
            1 => (false, true),
            2 => (true, true),
            _ => (false, false),
        };
        if !(fill || stroke) || !self.take_entry() {
            return;
        }
        // ISO 32000-1:2008 §9.3.7: text rise moves the baseline in unscaled text space.
        let [x, y] = s.tm.then(&s.ctm).apply(0.0, s.rise);
        let clip = s.clip.map(|c| self.page_rect(c));
        let mark = self.mark();
        self.content.texts.push(TextPaint {
            at: self.space.point(x, y),
            fill,
            stroke,
            overprint_fill: fill && s.overprint_fill,
            overprint_stroke: stroke && s.overprint_stroke,
            clip,
            artifact: mark.artifact,
            mcid: mark.mcid,
            mcid_stream: mark.mcid_stream,
        });
    }

    fn next_line(&mut self, tx: f64, ty: f64) {
        let s = self.state();
        s.tlm = Matrix([1.0, 0.0, 0.0, 1.0, tx, ty]).then(&s.tlm);
        s.tm = s.tlm;
    }

    fn graphics_state(&mut self, gs: &Dict<'_>) {
        let stroke = gs.get::<bool>(OP);
        let fill = gs.get::<bool>(OP_NS).or(stroke);
        let s = self.state();
        if let Some(v) = stroke {
            s.overprint_stroke = v;
        }
        if let Some(v) = fill {
            s.overprint_fill = v;
        }
    }

    fn form<'a>(&mut self, stream: &Stream<'a>, resources: &Resources<'a>, pdf: &Pdf, depth: usize) {
        let dict = stream.dict();
        if dict.get::<Name<'_>>(SUBTYPE).as_deref() != Some(FORM) {
            return;
        }
        if depth >= MAX_FORM_DEPTH || self.stack.len() >= MAX_SAVES {
            self.content.truncated = true;
            return;
        }
        let Some((data, complete)) = self.decode_form(stream) else {
            self.content.truncated = true;
            return;
        };
        // A form that doesn't fit what is left to read through is skipped, not read in part.
        if data.len() > self.walked {
            self.content.truncated = true;
            return;
        }
        self.walked -= data.len();
        let matrix = Matrix(dict.get::<[f64; 6]>(MATRIX).unwrap_or(Matrix::IDENTITY.0));
        let own = dict.contains_key(RESOURCES).then(|| dict.get::<Dict<'_>>(RESOURCES).unwrap_or_default());
        let inner = Resources::for_form(own, resources.clone());
        let mut saved = self.stack.last().cloned().unwrap_or_default();
        saved.ctm = matrix.then(&saved.ctm);
        if let Some([x0, y0, x1, y1]) = dict.get::<[f64; 4]>(BBOX) {
            let mut b = None;
            for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
                grow(&mut b, saved.ctm.apply(x, y));
            }
            if let Some(b) = b {
                saved.clip = Some(intersect(saved.clip, b));
            }
        }
        self.stack.push(saved);
        let (path, clip_next) = (self.path.take(), std::mem::take(&mut self.clip_next));
        let body = if complete { &data[..] } else { whole_tokens(&data) };
        self.run(&mut TypedIter::new(body), &inner, pdf, depth + 1, Some(stream.obj_id().obj_number));
        self.stack.truncate(self.stack.len() - 1);
        (self.path, self.clip_next) = (path, clip_next);
        if !complete {
            self.content.truncated = true;
        }
    }

    /// The form's content and whether it decoded whole. Each form is decoded once per call and
    /// charged against the decode budget then; `None` when it does not decode.
    fn decode_form(&mut self, stream: &Stream<'_>) -> Option<FormContent> {
        let id = stream.dict().obj_id();
        if let Some(seen) = id.and_then(|id| self.forms.get(&id)) {
            return seen.clone();
        }
        // One byte over the budget tells a form that fits exactly from one that goes on.
        let decoded: Option<FormContent> = stream.decoded_content_within(self.decoded.saturating_add(1)).ok().map(|(data, complete)| {
            let fits = data.len() <= self.decoded;
            (Rc::from(&data[..data.len().min(self.decoded)]), complete && fits)
        });
        let len = decoded.as_ref().map_or(0, |(data, _)| data.len());
        self.decoded = self.decoded.saturating_sub(len);
        if let Some(id) = id {
            self.forms.insert(id, decoded.clone());
        }
        decoded
    }

    fn run<'a>(&mut self, ops: &mut TypedIter<'_>, resources: &Resources<'a>, pdf: &Pdf, depth: usize, stream: Option<i32>) {
        let base = self.stack.len();
        let marks_base = self.marks.len();
        while let Some(op) = ops.next() {
            if self.ops == 0 {
                self.content.truncated = true;
            }
            if self.content.truncated {
                break;
            }
            self.ops -= 1;
            match op {
                Op::SaveState(_) => {
                    if self.stack.len() >= MAX_SAVES {
                        self.content.truncated = true;
                        break;
                    }
                    let top = self.stack.last().cloned().unwrap_or_default();
                    self.stack.push(top);
                }
                Op::RestoreState(_) => {
                    if self.stack.len() > base {
                        self.stack.pop();
                    }
                }
                Op::Transform(t) => {
                    let m = Matrix([t.0.as_f64(), t.1.as_f64(), t.2.as_f64(), t.3.as_f64(), t.4.as_f64(), t.5.as_f64()]);
                    let s = self.state();
                    s.ctm = m.then(&s.ctm);
                }
                Op::SetGraphicsState(g) => {
                    if let Some(gs) = resources.get_ext_g_state(g.0) {
                        self.graphics_state(&gs);
                    }
                }
                Op::MoveTo(p) => self.point(p.0.as_f64(), p.1.as_f64()),
                Op::LineTo(p) => self.point(p.0.as_f64(), p.1.as_f64()),
                Op::CubicTo(c) => {
                    self.point(c.0.as_f64(), c.1.as_f64());
                    self.point(c.2.as_f64(), c.3.as_f64());
                    self.point(c.4.as_f64(), c.5.as_f64());
                }
                Op::CubicStartTo(c) => {
                    self.point(c.0.as_f64(), c.1.as_f64());
                    self.point(c.2.as_f64(), c.3.as_f64());
                }
                Op::CubicEndTo(c) => {
                    self.point(c.0.as_f64(), c.1.as_f64());
                    self.point(c.2.as_f64(), c.3.as_f64());
                }
                Op::RectPath(r) => {
                    let (x, y, w, h) = (r.0.as_f64(), r.1.as_f64(), r.2.as_f64(), r.3.as_f64());
                    for (px, py) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                        self.point(px, py);
                    }
                }
                Op::StrokePath(_) | Op::CloseAndStrokePath(_) => self.paint(false, true),
                Op::FillPathNonZero(_) | Op::FillPathNonZeroCompatibility(_) | Op::FillPathEvenOdd(_) => self.paint(true, false),
                Op::FillAndStrokeNonZero(_) | Op::FillAndStrokeEvenOdd(_) | Op::CloseFillAndStrokeNonZero(_) | Op::CloseFillAndStrokeEvenOdd(_) => {
                    self.paint(true, true)
                }
                Op::EndPath(_) => self.paint(false, false),
                Op::ClipNonZero(_) | Op::ClipEvenOdd(_) => self.clip_next = true,
                Op::XObject(x) => {
                    if let Some(stream) = resources.get_x_object(x.0) {
                        self.form(&stream, resources, pdf, depth);
                    }
                }
                Op::BeginMarkedContent(m) => self.begin_mark(m.0, None, stream),
                Op::BeginMarkedContentWithProperties(m) => {
                    let props = match m.1 {
                        Object::Dict(d) => Some(d.clone()),
                        Object::Name(n) => resources.properties.get::<Dict<'_>>(n.as_ref()),
                        _ => None,
                    };
                    self.begin_mark(m.0, props, stream);
                }
                Op::EndMarkedContent(_) => {
                    if self.marks.len() > marks_base {
                        self.marks.pop();
                    }
                }
                Op::BeginText(_) => {
                    let s = self.state();
                    (s.tm, s.tlm) = (Matrix::IDENTITY, Matrix::IDENTITY);
                }
                Op::SetTextMatrix(m) => {
                    let s = self.state();
                    s.tlm = Matrix([m.0.as_f64(), m.1.as_f64(), m.2.as_f64(), m.3.as_f64(), m.4.as_f64(), m.5.as_f64()]);
                    s.tm = s.tlm;
                }
                Op::TextLeading(l) => self.state().leading = l.0.as_f64(),
                Op::TextRise(r) => self.state().rise = r.0.as_f64(),
                Op::TextRenderingMode(m) => self.state().render_mode = m.0.as_f64() as i64,
                Op::NextLine(t) => self.next_line(t.0.as_f64(), t.1.as_f64()),
                Op::NextLineAndSetLeading(t) => {
                    self.state().leading = -t.1.as_f64();
                    self.next_line(t.0.as_f64(), t.1.as_f64());
                }
                Op::NextLineUsingLeading(_) => {
                    let l = self.state().leading;
                    self.next_line(0.0, -l);
                }
                Op::ShowText(_) | Op::ShowTexts(_) => self.text(),
                Op::NextLineAndShowText(_) | Op::ShowTextWithParameters(_) => {
                    let l = self.state().leading;
                    self.next_line(0.0, -l);
                    self.text();
                }
                _ => {}
            }
        }
        self.stack.truncate(base.max(1));
        self.marks.truncate(marks_base);
    }
}
