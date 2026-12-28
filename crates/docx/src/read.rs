//! DOCX → [`Document`].

pub(crate) mod chart;
mod chunk;
pub(crate) mod diagram;
mod drawing_color;
mod embed;
mod freeform;
mod glossary;
pub(crate) mod math;
mod props;
mod sdt;
mod shape_style;
mod story;
mod wordart;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use craft_wordmodel::control::{ControlEvent, ControlKind, control_events, pair_events};
use craft_wordmodel::fill::{Fill, Gradient, GradientFlip, GradientKind, PathShape};
use craft_wordmodel::graphic::{Graphic, GraphicKind};
use craft_wordmodel::numbering::{AbstractNum, Level, LevelSuffix, Num};
use craft_wordmodel::para::NoteKind;
use craft_wordmodel::para::OBJ;
use craft_wordmodel::pattern::PagePattern;
use craft_wordmodel::props::Rgb;
use craft_wordmodel::props::VAlign;
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::styles::{PartFormat, Style, StyleKind, StyleSheet, TablePart, TableStyleParts};
use craft_wordmodel::wordart::{GradStop, MAX_STOPS};
use craft_wordmodel::{
    Block, Blocks, Comment, Document, InlineObject, MAX_FILL_EXTRA_ATTRS, MAX_FILL_EXTRA_CHILDREN, MAX_FILL_EXTRA_VALUE, MissingPicture,
    MissingPictureReason, PageFillExtra, PagePicture, Paragraph, PartKind, Revision, RevisionKind, Zoom, ZoomFit, para_block,
};

use crate::DocxError;
use crate::bibliography::{MAX_SOURCES, Seen};
use crate::package::{ContentTypes, EMBEDDED_PARTS, EmbeddedManifest, MAX_VBA_RELATED, Package, Rels, VBA_PROJECT_PART, VBA_RELATED, rel_is, rt};
use crate::units::{flag, int, on_off, tw, u32_of};
use crate::xml::El;
pub(crate) use props::PropCtx;
use story::StoryCtx;

mod meta;
mod parts;
mod styles;
mod toc;

pub(crate) use meta::PROTECTION_HASH_ATTRS;
pub(crate) use styles::LOWER_NAMES;
use toc::{is_toc, toc_control_to_toc, toc_field_to_heading, unstyle_toc_links};

use chunk::ChunkState;
pub use chunk::{AltChunk, ChunkImporter, ReadOptions};
pub use props::lang_script;

/// Most fonts read from a font table, and the longest name (hostile files).
const MAX_TABLE_FONTS: usize = 2000;
const MAX_FONT_NAME: usize = 256;

/// Most parts (headers, notes, comments, text boxes) we create from one file.
const MAX_PARTS: usize = 50_000;
/// Deepest chain of headers/footers whose own sections reference further headers/footers.
const MAX_HF_DEPTH: usize = 4;
/// Most graphic work (items plus path segments, see `story::graphic_work`) built for one file's
/// charts and diagrams; later ones are left empty.
const MAX_GRAPHIC_WORK: usize = 2_000_000;
/// Custom XML parts looked at for bibliography sources.
const MAX_BIBLIOGRAPHY_PARTS: usize = 64;

/// Longest VML fill type kept for a page picture (`tile`, `frame`…).
const MAX_FILL_TYPE: usize = 32;
/// Longest `o:title` kept for a page picture.
const MAX_FILL_TITLE: usize = 255;
/// Longest pattern preset name or label kept (a file's own, when it isn't a known preset).
const MAX_PATTERN_NAME: usize = 64;
/// Most characters of a VML `colors` gradient list looked at (hostile files).
const MAX_COLOR_LIST: usize = 4096;

/// Longest attached-template path we keep (bytes); a longer one is not a real path.
const MAX_TEMPLATE_PATH: usize = 32 * 1024;

pub(crate) struct Reader<'p> {
    pkg: &'p Package,
    file_orders: craft_wordmodel::para::FileOrders,
    pub doc: Document,
    pub pc: PropCtx,
    revs: HashMap<(u8, String, String, Option<String>, Option<String>), u32>,
    /// Move ranges (`w:moveFromRangeStart` …) seen so far.
    pub moves: MoveCtx,
    /// Bytes of drawing hyperlink targets copied into this document.
    drawing_link_bytes: usize,
    media_by_path: HashMap<String, String>,
    hf_by_path: HashMap<String, u32>,
    /// Header/footer parts being read right now (see [`MAX_HF_DEPTH`]).
    hf_depth: usize,
    pub footnotes: HashMap<i64, u32>,
    pub endnotes: HashMap<i64, u32>,
    /// The note being read (kind, part id): its `w:footnoteRef` / `w:endnoteRef` mark is a
    /// reference to itself.
    current_note: Option<(NoteKind, u32)>,
    /// Reading a footnote or endnote separator or continuation notice (where the `w:separator`
    /// and `w:continuationSeparator` run elements belong).
    in_note_sep: bool,
    pub comment_map: HashMap<String, u32>,
    pub comments_ended: HashSet<u32>,
    pub bookmarks: HashMap<String, String>,
    /// Restrict Editing exception ranges (`w:permStart`): the file's id → ours.
    pub perms: HashMap<String, u32>,
    /// The next permission range id to give out (chunks' ranges take theirs from it too).
    pub next_perm: u32,
    /// Chart and diagram parts by path, parsed once.
    graphic_parts: HashMap<String, Option<Arc<El>>>,
    /// Charts and diagrams by (kind, part path, width bits, height bits), built once.
    graphics: HashMap<(GraphicKind, String, u32, u32), Arc<Graphic>>,
    /// Drawing ids connectors are glued to (`a:stCxn`, `a:endCxn`), and whether any shape's id
    /// was kept while reading (those not glued to are dropped at the end).
    pub glued: HashSet<u32>,
    pub shape_ids: bool,
    /// The main document part's name.
    main: String,
    /// The part being read (`word/header2.xml`), for naming where a dropped picture was.
    story: Arc<str>,
    /// The package's content types, read when first needed.
    content_types: Option<ContentTypes>,
    /// Parts kept for charts, diagrams and OLE objects (see `embed`).
    embedded: EmbeddedManifest,
    /// What alternative format chunks may still bring in, and how (see [`chunk`]).
    chunks: ChunkState<'p>,
    /// Linked text boxes as read: (`wps:txbx/@id` or `wps:linkedTxbx/@id`, `seq` (0 for the box
    /// holding the text), text box part). See [`link_text_boxes`].
    pub txbx_links: Vec<(u32, u32, u32)>,
    /// The theme's fill styles, which shapes' style references point to.
    pub theme_fills: shape_style::ThemeFills,
    /// The fill of the group being read (what its members' `a:grpFill` stands for).
    pub group_fill: Option<craft_wordmodel::fill::Fill>,
    /// The package has no default table style (no styles part, or none marked `w:default`):
    /// Word then gives tables no cell margins rather than its Normal Table's 0.08". Set by
    /// `read_styles`, which runs before any story with tables is read.
    pub no_default_table_style: bool,
}

/// The package path that internal relationship `id` points at, if it has type `kind` (an `rt`
/// constant): a crafted id can't make a chart of some other, possibly huge, part.
fn part_of(rels: &Rels, id: &str, kind: &str) -> Option<String> {
    rels.by_id(id).filter(|r| !r.external && rel_is(&r.kind, kind)).map(|r| r.target.clone())
}

/// Read a `.docx` package.
pub fn read(bytes: &[u8]) -> Result<Document, DocxError> {
    // A password-protected document is a compound file, not a zip: say so rather than failing
    // as a broken zip (`read_with_password` opens it).
    if crate::is_encrypted(bytes) {
        return crate::read_with_password(bytes, None);
    }
    read_package(bytes, None)
}

/// [`read`] for bytes known not to be an encrypted package; `chunks` imports alternative format
/// chunks in formats other than WordprocessingML.
pub(crate) fn read_package(bytes: &[u8], chunks: Option<ChunkImporter>) -> Result<Document, DocxError> {
    read_opened(&Package::open(bytes)?, chunks)
}

/// Read a package whose parts are already unpacked (from a zip, a Flat OPC file or a converted
/// Word 2003 XML document).
pub(crate) fn read_opened(pkg: &Package, chunks: Option<ChunkImporter>) -> Result<Document, DocxError> {
    read_opened_in(pkg, ChunkState::new(chunks)).map(|(doc, ..)| doc)
}

/// [`read_opened`] with what chunks may still bring in; also gives the chunks, chunk bytes,
/// graphic work and XML elements left of that.
fn read_opened_in(pkg: &Package, chunks: ChunkState) -> Result<(Document, usize, u64, usize, usize), DocxError> {
    // The budget is per read, so a package read twice (tests, a Flat OPC conversion) starts over.
    pkg.reset_budget();
    let root_rels = pkg.rels("");
    let main = root_rels.by_type(rt::OFFICE_DOC).filter(|r| !r.external).map(|r| r.target.clone()).unwrap_or_else(|| "word/document.xml".to_string());
    let Some(root) = pkg.xml_strict(&main)? else {
        return Err(DocxError::MissingPart(main));
    };
    if root.name != "w:document" {
        return Err(DocxError::NotWord(format!("root element is {}", root.name)));
    }
    let rels = pkg.rels(&main);
    let mut doc = Document::new();
    doc.body.clear();
    let file_orders = pkg.file_orders()?;
    let mut r = Reader {
        file_orders,
        pkg,
        doc,
        pc: PropCtx::default(),
        revs: HashMap::new(),
        moves: MoveCtx::default(),
        drawing_link_bytes: 0,
        media_by_path: HashMap::new(),
        hf_by_path: HashMap::new(),
        hf_depth: 0,
        footnotes: HashMap::new(),
        endnotes: HashMap::new(),
        current_note: None,
        in_note_sep: false,
        comment_map: HashMap::new(),
        comments_ended: HashSet::new(),
        bookmarks: HashMap::new(),
        perms: HashMap::new(),
        next_perm: 0,
        graphic_parts: HashMap::new(),
        graphics: HashMap::new(),
        glued: HashSet::new(),
        shape_ids: false,
        main: main.clone(),
        story: main.as_str().into(),
        content_types: None,
        embedded: EmbeddedManifest::default(),
        txbx_links: Vec::new(),
        theme_fills: Default::default(),
        group_fill: None,
        chunks,
        no_default_table_style: true,
    };
    r.doc.missing_pictures.main = main.clone();
    r.pc.major_font = r.doc.settings.major_font.clone();
    r.pc.minor_font = r.doc.settings.minor_font.clone();
    let part = |t: &str| {
        let related = rels.by_type(t).filter(|x| !x.external).map(|x| x.target.clone()).filter(|p| pkg.get(p).is_some());
        related.or_else(|| {
            // Older DesignCraft imports read these two conventional parts directly. Keep opening
            // those files when a producer omitted the document relationship; the bounded package
            // reader still applies the same entry and XML limits. An explicit usable relationship
            // always wins, including when it points outside the conventional `word/` paths.
            if !main.eq_ignore_ascii_case("word/document.xml") {
                return None;
            }
            let fallback = match t {
                rt::STYLES => "word/styles.xml",
                rt::NUMBERING => "word/numbering.xml",
                rt::FOOTNOTES => "word/footnotes.xml",
                rt::ENDNOTES => "word/endnotes.xml",
                _ => return None,
            };
            pkg.get(fallback).map(|_| fallback.to_string())
        })
    };

    // The font table and the fonts embedded through it ride along as opaque parts.
    if let Some(p) = part(rt::FONT_TABLE) {
        r.keep_part_tree(&p);
        r.read_font_families(&p);
    }
    if let Some(p) = part(rt::THEME) {
        r.read_theme(&p);
    }
    // Secondary parts are optional: a broken one is skipped (logged), not fatal.
    let lenient = |what: &str, res: Result<(), DocxError>| {
        if let Err(e) = res {
            log::warn!("docx: ignoring unreadable {what}: {e}");
        }
    };
    // Styles come before settings, but their theme colours already follow its colour mapping, and
    // their `…Bidi` theme fonts its theme font language.
    if let Some(p) = part(rt::SETTINGS) {
        r.read_color_mapping(&p);
    }
    if let Some(p) = part(rt::STYLES) {
        lenient("styles", r.read_styles(&p));
    }
    if let Some(p) = part(rt::NUMBERING) {
        lenient("numbering", r.read_numbering(&p));
    }
    // Without a stated mode (or settings at all) Word lays a document out as Word 2007 did.
    // Retain `compat_mode` as `None` when omitted from the source file to preserve XML fidelity on save (#3308).
    r.doc.settings.compat_mode = None;
    if let Some(p) = part(rt::SETTINGS) {
        lenient("settings", r.read_settings(&p));
    }
    // Comments before notes: a comment range inside a footnote or endnote resolves its id against
    // the comments already read, and was dropped when the notes came first.
    if let Some(p) = part(rt::COMMENTS) {
        let ex = part(rt::COMMENTS_EX);
        let ids = part(rt::COMMENTS_IDS);
        let cex = part(rt::COMMENTS_EXTENSIBLE);
        r.story = p.as_str().into();
        lenient("comments", r.read_comments(&p, ex.as_deref(), ids.as_deref(), cex.as_deref()));
    }
    if let Some(p) = part(rt::FOOTNOTES) {
        r.story = p.as_str().into();
        lenient("footnotes", r.read_notes(&p, true));
    }
    if let Some(p) = part(rt::ENDNOTES) {
        r.story = p.as_str().into();
        lenient("endnotes", r.read_notes(&p, false));
    }
    r.story = main.as_str().into();
    // Bibliography sources live in a custom XML data store (`b:Sources`), related from the
    // package root or the main part; Word's own files sometimes leave the relationship out, so
    // the conventional `customXml/itemN.xml` names are tried too. Each part is read at most once.
    let mut bib_parts: Vec<String> = Vec::new();
    for rel in root_rels.list.iter().chain(rels.list.iter()) {
        if rel_is(&rel.kind, rt::CUSTOM_XML) && !rel.external && !bib_parts.contains(&rel.target) {
            bib_parts.push(rel.target.clone());
            if bib_parts.len() >= MAX_BIBLIOGRAPHY_PARTS {
                break;
            }
        }
    }
    for i in 1..=16 {
        let path = format!("customXml/item{i}.xml");
        if bib_parts.len() < MAX_BIBLIOGRAPHY_PARTS && pkg.get(&path).is_some() && !bib_parts.contains(&path) {
            bib_parts.push(path);
        }
    }
    let mut seen_sources = Seen::default();
    for path in &bib_parts {
        if r.doc.sources.len() >= MAX_SOURCES {
            break;
        }
        lenient("customXml bibliography", r.read_bibliography(path, &mut seen_sources));
    }

    read_page_background(&mut r, &root, &rels);
    if let Some(body) = root.child("w:body") {
        let mut sc = StoryCtx::default();
        let mut blocks = Blocks::new();
        r.read_blocks(&mut sc, body, &rels, &mut blocks, r.chunks.depth);
        r.flush_pending(&mut sc, &mut blocks);
        r.doc.body = blocks;
        unstyle_toc_links(&mut r.doc);
        toc_control_to_toc(&mut r.doc.body);
        toc_field_to_heading(&mut r.doc.body);
        if let Some(s) = body.child("w:sectPr") {
            r.doc.last_section = r.read_section(s, &rels);
        }
    }
    // A watermark in the box Word's Design › Watermark gives it for the page keeps no box of its
    // own: it follows the page, as when it was made.
    let (pw, ph) = (r.doc.last_section.page_w, r.doc.last_section.page_h);
    if let Some(wm) = r.doc.settings.watermark.as_mut()
        && let Some([w, h]) = wm.size
    {
        let [dw, dh] = craft_wordmodel::Watermark { size: None, ..wm.clone() }.frame(pw, ph);
        if (w - dw).abs() < 0.06 && (h - dh).abs() < 0.06 {
            wm.size = None;
        }
    }

    let core = root_rels.by_type(rt::CORE).map(|x| x.target.clone()).unwrap_or_else(|| "docProps/core.xml".into());
    r.read_core(&core);
    if let Some(app) = root_rels.by_type(rt::APP).map(|x| x.target.clone()) {
        r.read_app(&app);
    }
    if let Some(c) = root_rels.by_type(rt::CUSTOM)
        && let Ok(Some(x)) = r.xml(&c.target)
    {
        r.doc.custom_props = crate::custom::read(&x);
    }
    // A macro project and every part it relates to (VBA data, signatures…) ride along as opaque
    // bytes, never parsed or run, so a .docm/.dotm saved again carries exactly what the file had.
    // Only the relationships and content types are read.
    if let Some(v) = part(rt::VBA_PROJECT)
        && let Some(b) = pkg.get_shared(&v).filter(|b| !b.is_empty())
    {
        r.doc.passthrough.insert(VBA_PROJECT_PART.into(), b.clone());
        r.read_vba_related(&v);
    }
    r.read_glossary(&rels);
    r.keep_custom_xml(&root_rels, &rels);
    r.keep_unmodelled(&root, &root_rels, &rels);
    if !r.embedded.parts.is_empty() {
        let manifest = r.embedded.to_bytes();
        r.doc.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(manifest));
    }
    r.finish_moves();
    let links = std::mem::take(&mut r.txbx_links);
    link_text_boxes(&mut r.doc, links);
    if r.shape_ids {
        keep_glued_ids(&mut r.doc, &r.glued);
    }
    let (left, bytes, graphic, elements) = (r.chunks.left, r.chunks.bytes, r.chunks.graphic, pkg.elements_left());
    let mut doc = r.doc;
    doc.skipped_parts.extend(pkg.skipped().iter().cloned());
    doc.ensure_nonempty();
    Ok((doc, left, bytes, graphic, elements))
}

/// Most move ranges open at once, and most move names tracked, per file.
const MAX_OPEN_MOVES: usize = 64;
const MAX_MOVES: usize = 100_000;

/// The move ranges of a file (ECMA-376 §17.13.5.22–27): a `w:moveFrom` / `w:moveTo` is one end
/// of a move when it sits inside a range of that kind; the range's name links both ends.
#[derive(Default)]
pub(crate) struct MoveCtx {
    /// Open source and destination ranges: (`w:id`, `w:name`).
    open: [Vec<(String, String)>; 2],
    /// Per name: a source range started / ended, a destination range started / ended (bits 0–3).
    seen: HashMap<String, u8>,
    /// The range of each kind that ended last in the paragraph being read (for its mark).
    pub closed_here: [Option<String>; 2],
}

impl Reader<'_> {
    /// A `w:moveFromRangeStart/End` or `w:moveToRangeStart/End`.
    pub fn move_range(&mut self, e: &El) {
        let (side, start) = match e.name.as_str() {
            "w:moveFromRangeStart" => (0, true),
            "w:moveFromRangeEnd" => (0, false),
            "w:moveToRangeStart" => (1, true),
            "w:moveToRangeEnd" => (1, false),
            _ => return,
        };
        let id = e.attr("w:id").unwrap_or("").chars().take(64).collect::<String>();
        let m = &mut self.moves;
        let Some(open) = m.open.get_mut(side) else { return };
        if start {
            let name = e.attr("w:name").unwrap_or("").chars().take(256).collect::<String>();
            if name.is_empty() || open.len() >= MAX_OPEN_MOVES || (m.seen.len() >= MAX_MOVES && !m.seen.contains_key(&name)) {
                return;
            }
            *m.seen.entry(name.clone()).or_default() |= 1 << (side * 2);
            open.push((id, name));
        } else if let Some(i) = open.iter().rposition(|(x, _)| *x == id) {
            let (_, name) = open.remove(i);
            *m.seen.entry(name.clone()).or_default() |= 2 << (side * 2);
            if let Some(c) = m.closed_here.get_mut(side) {
                *c = Some(name);
            }
        }
    }

    /// The revision of a `w:moveFrom` (`to` false) or `w:moveTo`: one end of the innermost open
    /// range of its kind, else (no range) a plain deletion or insertion.
    pub fn move_revision(&mut self, to: bool, e: &El, mark: bool) -> u32 {
        let side = usize::from(to);
        let open = self.moves.open.get(side).and_then(|o| o.last()).map(|(_, n)| n.clone());
        // A paragraph mark comes after its paragraph's text: a range that ended in it counts.
        let name = if mark { open.or_else(|| self.moves.closed_here.get(side).cloned().flatten()) } else { open };
        let kind = if to { RevisionKind::Insert } else { RevisionKind::Delete };
        self.revision_named(kind, e, name)
    }

    /// Moves missing an end (a source or destination range, or its text) are plain deletions
    /// and insertions.
    fn finish_moves(&mut self) {
        let mut ends: HashMap<&str, u8> = HashMap::new();
        for r in &self.doc.revisions {
            if let Some(n) = r.move_name.as_deref() {
                *ends.entry(n).or_default() |= if r.kind == RevisionKind::Delete { 1 } else { 2 };
            }
        }
        let ok: HashSet<String> =
            ends.into_iter().filter(|(n, e)| *e == 3 && self.moves.seen.get(*n) == Some(&0b1111)).map(|(n, _)| n.to_string()).collect();
        for r in &mut self.doc.revisions {
            if r.move_name.as_ref().is_some_and(|n| !ok.contains(n)) {
                r.move_name = None;
            }
        }
    }
}

/// Link the text boxes read as (id, seq, part) into chains (see [`Reader::txbx_links`]): each
/// id's boxes in `seq` order after the box holding the text. A repeated seq, a chain without its
/// first box or more than [`craft_wordmodel::MAX_LINKED_BOXES`] boxes: the extra boxes stay apart.
fn link_text_boxes(doc: &mut Document, mut links: Vec<(u32, u32, u32)>) {
    links.sort_by_key(|l| (l.0, l.1));
    links.dedup_by_key(|l| (l.0, l.1));
    for group in links.chunk_by(|a, b| a.0 == b.0) {
        if group.first().is_none_or(|l| l.1 != 0) {
            continue;
        }
        let chain: Vec<u32> = group.iter().take(craft_wordmodel::MAX_LINKED_BOXES).map(|l| l.2).collect();
        for pair in chain.windows(2) {
            if let [a, b] = pair
                && let Some(p) = doc.parts.get_mut(a)
            {
                p.body.next = Some(*b);
            }
        }
    }
}

/// The page background: `w:background/@w:color`, then its VML fill (`v:background/v:fill`):
/// a picture or texture, a gradient or a pattern (ECMA-376 Part 4 §2.2.1 and VML §6.1.2.5).
///
/// Word inks a pattern's set bits with the `v:background/@fillcolor`, the rest with
/// `v:fill/@color2`, and names the preset by its label in `v:fill/@o:title`; a pattern whose
/// label this build doesn't know keeps the file's own tile picture (a `media` key) so a save
/// writes it back as it was.
fn read_page_background(r: &mut Reader<'_>, root: &El, rels: &Rels) {
    let Some(background) = root.child("w:background") else { return };
    let bg_color = background.attr("w:color").and_then(Rgb::parse);
    let Some(vbg) = background.child("v:background") else {
        r.doc.settings.page_color = bg_color;
        return;
    };
    let off = |v: Option<&str>| {
        v.is_some_and(|v| {
            let t = v.trim();
            t.eq_ignore_ascii_case("f") || t.eq_ignore_ascii_case("false") || t == "0"
        })
    };
    // A disabled parent's `fillcolor` is not an active page colour; only a separately authored
    // `w:background/@w:color` stays active.
    let parent_disabled = off(vbg.attr("filled"));
    let fill_color = vbg.attr("fillcolor").and_then(shape_style::vml_color);
    let page_color = || if parent_disabled { bg_color } else { bg_color.or(fill_color) };
    let Some(fill) = vbg.child("v:fill") else {
        r.doc.settings.page_color = page_color();
        return;
    };
    // A disabled fill (`v:fill/@on` or the parent's `filled`) is not an active page fill; its
    // markup is still kept as extras so a DOCX save can write the disabled fill back.
    let disabled = off(fill.attr("on")) || off(fill.attr("filled")) || parent_disabled;
    // What the fill says beyond this model goes back on a save: its other attributes and its
    // child elements (Office's `o:fill` and a producer's own, [MS-ODRAWXML] §2.2). A relationship
    // attribute is not kept: its id names this file's relationships, and a save allocates its
    // own, so an id kept verbatim would dangle or name another part.
    let extra = &mut r.doc.settings.page_fill_extra;
    if disabled {
        // The canonical marker is kept first and a child's own `on` is ignored: a full attribute
        // store cannot drop it, and a child's `on="t"` cannot override the parent's `filled="f"`.
        extra.push_attr("on", "f");
    }
    for (name, value) in &fill.attrs {
        if disabled && name == "on" {
            continue;
        }
        if !crate::xml::is_rel_attr(&fill.name, name) && (disabled || !crate::page_vml::MODELED_FILL_ATTRS.contains(&name.as_str())) {
            extra.push_attr(name, value);
        }
    }
    // `push_child` takes only what it can keep, within the limits: a child `push_child` would
    // refuse (a name it cannot write) does not use up the child limit; its relationship attributes
    // go the way of the fill's own; and an attribute `push_child` would refuse (a name it cannot
    // write, an oversized value) does not use up the attribute limit.
    for child in fill.els().filter(|c| PageFillExtra::writable_name(&c.name)).take(MAX_FILL_EXTRA_CHILDREN) {
        let attrs: Vec<(String, String)> = child
            .attrs
            .iter()
            .filter(|(k, v)| !crate::xml::is_rel_attr(&child.name, k) && PageFillExtra::writable_name(k) && v.len() <= MAX_FILL_EXTRA_VALUE)
            .take(MAX_FILL_EXTRA_ATTRS)
            .cloned()
            .collect();
        extra.push_child(&child.name, &attrs);
    }
    if disabled {
        r.doc.settings.page_color = page_color();
        return;
    }
    let kind = fill.attr("type").unwrap_or("").trim();
    let is_gradient = kind.eq_ignore_ascii_case("gradient") || kind.eq_ignore_ascii_case("gradientradial");
    if is_gradient {
        match read_page_gradient(fill, kind.eq_ignore_ascii_case("gradientradial"), fill_color.or(bg_color)) {
            Some(Fill::Gradient(g)) => {
                r.doc.settings.page_gradient = Some((*g).clone());
                // A gradient's `w:color` and `fillcolor` are its fallback for older readers, not
                // the page's own colour: keeping it would show a solid colour when the fill goes.
                r.doc.settings.page_color = None;
            }
            Some(Fill::Solid { color, .. }) => r.doc.settings.page_color = Some(color),
            _ => r.doc.settings.page_color = page_color(),
        }
        return;
    }
    if kind.eq_ignore_ascii_case("pattern") {
        let label = fill.attr("o:title").unwrap_or("").trim();
        let preset = match PagePattern::preset_named(label) {
            Some(name) => name.to_string(),
            None => label.chars().take(MAX_PATTERN_NAME).collect(),
        };
        let known = PagePattern::known(&preset);
        // `o:title` names the picture; it does not prove the picture is the preset's own, so a
        // fill that relates a tile keeps it whether or not the label is one this build knows.
        let media = fill
            .attr("r:id")
            .or_else(|| fill.attr("r:embed"))
            .or_else(|| fill.attr("o:relid"))
            .and_then(|id| r.media_for(rels, id))
            .unwrap_or_default();
        if known || !media.is_empty() {
            r.doc.settings.page_pattern = Some(PagePattern {
                preset,
                // VML's `v:fill/@color` overrides the parent `v:background/@fillcolor`.
                fore: fill.attr("color").and_then(shape_style::vml_color).or(fill_color).or(bg_color).unwrap_or(Rgb::BLACK),
                back: fill.attr("color2").and_then(shape_style::vml_color).unwrap_or(Rgb::WHITE),
                transparency: transparency_percent(fill.attr("opacity")),
                media,
            });
            // The pattern's own colours are its fallback for older readers, not the page's.
            r.doc.settings.page_color = None;
            return;
        }
    }
    // VML's `v:fill/@color` overrides the parent `v:background/@fillcolor`; no fill colour falls
    // back to the page's own.
    let color = fill.attr("color").and_then(shape_style::vml_color).or_else(page_color);
    // A picture or texture: `v:fill` with a relationship id.
    if let Some(media) = fill.attr("r:id").or_else(|| fill.attr("r:embed")).or_else(|| fill.attr("o:relid")).and_then(|id| r.media_for(rels, id)) {
        r.doc.settings.page_picture = Some(PagePicture {
            media,
            fill_type: kind.chars().take(MAX_FILL_TYPE).collect(),
            title: fill.attr("o:title").unwrap_or("").chars().take(MAX_FILL_TITLE).collect(),
            transparency: transparency_percent(fill.attr("opacity")),
        });
        r.doc.settings.page_color = color;
        return;
    }
    // A transparent solid fill has no page colour able to carry its opacity: keep it as two equal
    // stops that can. An opaque fill's colour overrides the page's own.
    let transparency = transparency_percent(fill.attr("opacity"));
    if transparency > 0.0
        && let Some(color) = color
    {
        let stops = vec![GradStop { pos: 0.0, color, transparency }, GradStop { pos: 100.0, color, transparency }];
        r.doc.settings.page_gradient = Some(Gradient {
            stops,
            kind: GradientKind::Linear { angle: 90.0, scaled: false },
            tile: None,
            rot_with_shape: false,
            flip: GradientFlip::None,
        });
        r.doc.settings.page_color = None;
    } else {
        r.doc.settings.page_color = color;
    }
}

/// A gradient page fill from its VML `v:fill`, or the solid fill it comes to with one stop.
///
/// VML's `angle` is the gradient vector's counter-clockwise rotation from left to right, and the
/// blend runs perpendicular to it: 0° runs from `color` at the bottom to `color2` at the top
/// (this crate's 270°), 90° from right to left (180°), while this crate's angle is clockwise
/// from left to right. A radial fill runs from `color2` at the centre to `color` at the edge.
/// `focus` bends a two-colour gradient into one that returns to its first colour; `colors` adds
/// stops as `position colour` pairs (VML §6.1.2.5). `opacity` and `o:opacity2` are the ends'
/// transparency ([MS-ODRAWXML] §2.2); interior stops share the first's.
fn read_page_gradient(fill: &El, radial: bool, first: Option<Rgb>) -> Option<Fill> {
    let c1 = fill.attr("color").and_then(|v| gradient_color(v, first.unwrap_or(Rgb::WHITE))).or(first).unwrap_or(Rgb::WHITE);
    let c2 = fill.attr("color2").and_then(|v| gradient_color(v, c1)).unwrap_or(Rgb::WHITE);
    let t1 = transparency_percent(fill.attr("opacity"));
    let t2 = transparency_percent(fill.attr("o:opacity2"));
    let stop = |pos: f32, (color, transparency): (Rgb, f32)| GradStop { pos, color, transparency };
    let ending = [(c1, t1), (c2, t2)];
    let middle = fill.attr("focus").and_then(shape_style::vml_fraction).map(|f| f.clamp(-1.0, 1.0) * 100.0).unwrap_or(0.0);
    let marked_stops = fill.attr("wc:stops").is_some_and(|v| v.eq_ignore_ascii_case("all"));
    let (listed, crate_stops): (Vec<GradStop>, bool) = match fill.attr("colors") {
        Some(raw) => {
            // A crate-written list carries an `o:wordcraftStops="all"` marker; a VML file's
            // `colors` lists only intermediate stops between `color` (0%) and `color2`.
            // A hostile list is cut before it is split.
            let list: String = raw.chars().take(MAX_COLOR_LIST).collect();
            let entries = split_color_list(&list);
            let one = |s: &&str| {
                let (pos, c) = s.trim().split_once(char::is_whitespace)?;
                Some(stop(shape_style::vml_fraction(pos)? * 100.0, (gradient_color(c, c1)?, t1)))
            };
            let mut stops: Vec<GradStop> = entries.iter().take(MAX_STOPS).filter_map(one).collect();
            // A 100% end that lies past the cap still ends the gradient: it is kept, and the
            // room for it comes from the interior stops below.
            if entries.len() > MAX_STOPS
                && !stops.last().is_some_and(|s| s.pos >= 100.0)
                && let Some(last) = entries.last().and_then(one)
                && last.pos >= 100.0
            {
                stops.push(last);
            }
            (stops, marked_stops)
        }
        None => (Vec::new(), false),
    };
    // VML's `colors` holds only the stops between `Color` (0%) and `Color2` (100%); a crate-written
    // list (marked with `o:wordcraftStops`) holds every stop. A VML list's two ends are added below.
    let from_colors = !listed.is_empty();
    let every_stop = crate_stops
        && listed.len() >= 2
        && listed.len() <= MAX_STOPS
        && listed.first().is_some_and(|s| s.color == c1)
        && listed.last().is_some_and(|s| s.color == c2);
    let mut stops = if every_stop {
        listed
    } else if from_colors {
        let mut stops = listed;
        // The ends the list itself holds stay; the room for the ones it does not carry comes
        // from the stops in between, so an end is never dropped for an intermediate.
        let holds_start = stops.first().is_some_and(|s| s.pos <= 0.0);
        let holds_end = stops.last().is_some_and(|s| s.pos >= 100.0);
        let interior = stops.len().saturating_sub(usize::from(holds_start) + usize::from(holds_end));
        let excess = interior.saturating_sub(MAX_STOPS.saturating_sub(2));
        if excess > 0 {
            let end = stops.len() - usize::from(holds_end);
            stops.drain(end - excess..end);
        }
        if !holds_start {
            stops.insert(0, stop(0.0, ending[0]));
        }
        if !holds_end {
            stops.push(stop(100.0, ending[1]));
        }
        stops
    } else {
        // No list: `focus` bends the two-colour gradient (or it runs from end to end).
        // VML: `100%` and `-100%` both reverse the blend (Color and Color2 swap).
        if middle <= -100.0 || middle >= 100.0 {
            vec![stop(0.0, ending[1]), stop(100.0, ending[0])]
        } else if middle == 0.0 {
            vec![stop(0.0, ending[0]), stop(100.0, ending[1])]
        } else if middle > 0.0 {
            vec![stop(0.0, ending[0]), stop(middle, ending[1]), stop(100.0, ending[0])]
        } else {
            vec![stop(0.0, ending[1]), stop(-middle, ending[0]), stop(100.0, ending[1])]
        }
    };
    // A `colors` list's entries have positions but no opacity of their own: its two ends carry
    // VML's own opacities. A focus-derived fallback already paired each colour with its opacity.
    if from_colors {
        if let [.., last] = stops.as_mut_slice() {
            last.transparency = t2;
        }
        if let Some(first) = stops.first_mut() {
            first.transparency = t1;
        }
    }
    // VML's radial gradient runs from `color2` at the centre (100%) to `color` at the edge (0%);
    // the model's path stops run from the focus (0%) out to the edge (100%).
    if radial {
        for stop in &mut stops {
            stop.pos = 100.0 - stop.pos;
        }
        stops.reverse();
    }
    let kind = if radial {
        // `focusposition` is the inner rectangle's centre, as fractions of the page; the model's
        // focus is its insets from the edges (ECMA-376 §20.1.8.33's `a:fillToRect`).
        let pair = |name: &str| {
            let v = fill.attr(name)?;
            let (x, y) = v.split_once(',')?;
            Some([shape_style::vml_fraction(x)? * 100.0, shape_style::vml_fraction(y)? * 100.0])
        };
        // VML's default center is `0,0` (a centred fill states `50%,50%` explicitly).
        let [x, y] = pair("focusposition").unwrap_or([0.0, 0.0]);
        // `focussize` is the inner rectangle's width and height; without it the focus is a point.
        let [w, h] = pair("focussize").unwrap_or([0.0, 0.0]);
        GradientKind::Path { shape: PathShape::Circle, focus: [x - w / 2.0, y - h / 2.0, 100.0 - x - w / 2.0, 100.0 - y - h / 2.0] }
    } else {
        let vml = fill.attr("angle").and_then(|a| a.trim().parse::<f32>().ok()).filter(|a| a.is_finite()).unwrap_or(0.0);
        GradientKind::Linear { angle: (270.0 - vml).rem_euclid(360.0), scaled: false }
    };
    let gradient = Gradient {
        stops,
        kind,
        tile: None,
        rot_with_shape: fill.attr("rotate").is_some_and(|v| v.eq_ignore_ascii_case("t") || v.eq_ignore_ascii_case("true")),
        flip: GradientFlip::None,
    };
    Fill::Gradient(Arc::new(gradient)).sanitized()
}

/// A VML gradient colour: a hex or named colour, or Office's `fill darken(n)` / `fill lighten(n)`
/// — each encoded channel scaled by `n`/256 (MS-OE376 Part 4 §6.2.3.5 f) — which Word writes for
/// a one-colour gradient ([MS-ODRAWXML] §2.2).
fn gradient_color(value: &str, base: Rgb) -> Option<Rgb> {
    let v = value.trim();
    let Some(rest) = v.strip_prefix("fill").map(str::trim) else { return shape_style::vml_color(v) };
    let share = |s: &str| s.trim_end_matches(')').trim().parse::<f32>().ok().map(|n| (n / 256.0).clamp(0.0, 1.0));
    if let Some(k) = rest.strip_prefix("darken(").and_then(share) {
        return Some(shade(base, k, false));
    }
    if let Some(k) = rest.strip_prefix("lighten(").and_then(share) {
        return Some(shade(base, k, true));
    }
    Some(base)
}

/// `c` scaled towards black by `k` (towards white for a tint), on the encoded 0–255 channels.
fn shade(c: Rgb, k: f32, tint: bool) -> Rgb {
    let channel = |v: u8| {
        let v = f32::from(v);
        let out = if tint { 255.0 - (255.0 - v) * k } else { v * k };
        out.round().clamp(0.0, 255.0) as u8
    };
    Rgb(channel(c.0), channel(c.1), channel(c.2))
}

/// The entries of a VML `colors` gradient list: `position colour`, separated by `;` (as Word
/// writes them) or by `,` (VML §6.1.2.5), except a comma inside a colour's `rgb(…)`.
fn split_color_list(list: &str) -> Vec<&str> {
    let by_semicolon = list.contains(';');
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, c) in list.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                out.push(&list[start..i]);
                start = i + c.len_utf8();
            }
            ',' if depth == 0 && !by_semicolon => {
                out.push(&list[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&list[start..]);
    // A trailing separator leaves an empty entry; it is not a stop.
    out.into_iter().filter(|s| !s.trim().is_empty()).collect()
}

/// VML `opacity` as percent transparent: `"0.75"`, `"75%"` and its 1/65536ths form (`"49152f"`)
/// are three quarters opaque (a quarter transparent), `"1"` (or nothing) fully opaque and `"0"`
/// fully transparent. A bare number above 1 is a percentage, as some writers give it; a
/// suffixed form (`%` or `f`) is a fraction and is clamped to opaque/transparent, so `"150%"`
/// and `"98304f"` are fully opaque.
fn transparency_percent(v: Option<&str>) -> f32 {
    let Some(raw) = v.map(str::trim) else { return 0.0 };
    let Some(n) = shape_style::vml_fraction(raw).filter(|n| n.is_finite()) else { return 0.0 };
    let fraction = if !raw.ends_with('%') && !raw.ends_with('f') && n > 1.0 { (n / 100.0).clamp(0.0, 1.0) } else { n.clamp(0.0, 1.0) };
    (100.0 * (1.0 - fraction)).clamp(0.0, 100.0)
}

/// Drop the drawing ids read with shapes, except those connectors are glued to (so a shape
/// without connectors reads back as it was written).
fn keep_glued_ids(doc: &mut Document, glued: &HashSet<u32>) {
    let has_id = |o: &InlineObject| match o {
        InlineObject::Shape { extra, .. } => extra.id != 0,
        InlineObject::Group { children, .. } => children.iter().any(|c| matches!(&c.obj, InlineObject::Shape { extra, .. } if extra.id != 0)),
        _ => false,
    };
    let clear = |o: &mut InlineObject| {
        if let InlineObject::Shape { extra, .. } = o
            && !glued.contains(&extra.id)
        {
            extra.id = 0;
        }
    };
    doc.objects_mut(&has_id, &mut |o| match o {
        InlineObject::Group { children, .. } => children.iter_mut().for_each(|c| clear(&mut c.obj)),
        o => clear(o),
    });
}
