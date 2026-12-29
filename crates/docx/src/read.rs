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
use craft_wordmodel::graphic::{Graphic, GraphicKind};
use craft_wordmodel::numbering::{AbstractNum, Level, LevelSuffix, Num};
use craft_wordmodel::para::NoteKind;
use craft_wordmodel::para::OBJ;
use craft_wordmodel::props::Rgb;
use craft_wordmodel::props::VAlign;
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::styles::{PartFormat, Style, StyleKind, StyleSheet, TablePart, TableStyleParts};
use craft_wordmodel::{
    Block, Blocks, Comment, Document, InlineObject, MissingPicture, MissingPictureReason, PagePicture, Paragraph, PartKind, Revision, RevisionKind,
    Zoom, ZoomFit, para_block,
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
    /// Names already in `doc.skipped_parts`, including the paths through nested chunks.
    reported_parts: HashSet<String>,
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
        reported_parts: HashSet::new(),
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

    if let Some(bg) = root.child("w:background").and_then(|b| b.attr("w:color")).and_then(Rgb::parse) {
        r.doc.settings.page_color = Some(bg);
    }
    // A picture or texture fill: `w:background/v:background/v:fill` with a relationship id.
    if let Some(fill) = root.child("w:background").and_then(|b| b.child("v:background")).and_then(|b| b.child("v:fill")) {
        let rid = fill.attr("r:id").or_else(|| fill.attr("r:embed")).or_else(|| fill.attr("o:relid"));
        if let Some(media) = rid.and_then(|id| r.media_for(&rels, id)) {
            r.doc.settings.page_picture = Some(PagePicture {
                media,
                fill_type: fill.attr("type").unwrap_or("").chars().take(32).collect(),
                title: fill.attr("o:title").unwrap_or("").chars().take(255).collect(),
            });
        }
    }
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
    for name in pkg.skipped() {
        r.report_skipped_part(name.clone());
    }
    let mut doc = r.doc;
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

#[cfg(test)]
mod tests {
    use super::{Blocks, ChunkState, Comment, Document, InlineObject, NoteKind, Package, Paragraph, PartKind, para_block, read_opened_in};
    use craft_wordmodel::{Pos, StoryRef};

    fn text(s: &str) -> Blocks {
        vec![para_block(Paragraph::with_text(s, Default::default()))]
    }

    fn comment_citing(footnotes: &[&str]) -> Document {
        let mut doc = Document::from_text("Body");
        let mut p = Paragraph::new();
        for note in footnotes {
            let id = doc.add_part(PartKind::Footnote, text(note));
            let reference = InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() };
            p.insert_object(p.len(), reference, &Default::default()).unwrap();
        }
        let part = doc.add_part(PartKind::Comment, vec![para_block(p)]);
        doc.comments.insert(0, Comment { part, ..Default::default() });
        doc
    }

    fn open_with_limit(pkg: &Package, max_parts: usize) -> Document {
        read_opened_in(pkg, ChunkState { max_parts, ..ChunkState::new(None) }).unwrap().0
    }

    #[test]
    fn opening_reports_the_stories_that_did_not_fit_after_a_comment_and_its_note() {
        let mut doc = comment_citing(&["Note"]);
        let header = doc.add_part(PartKind::Header, text("Header"));
        doc.last_section.headers.default = Some(header);
        doc.last_section.headers.first = Some(header);
        doc.last_section.footers.default = Some(doc.add_part(PartKind::Footer, text("Footer")));

        let pkg = Package::open(&crate::write(&doc).unwrap()).unwrap();
        let full = open_with_limit(&pkg, 4);
        assert!(full.skipped_parts.is_empty());
        assert!(full.last_section.headers.default.is_some() && full.last_section.footers.default.is_some());
        assert_eq!(full.last_section.headers.first, full.last_section.headers.default);

        // The comment and its footnote take the last two slots. Report both missing stories
        // before the caller saves again, and the shared header only once.
        let short = open_with_limit(&pkg, 2);
        assert!(short.parts.values().any(|p| p.kind == PartKind::Footnote));
        assert!(short.last_section.headers.default.is_none() && short.last_section.footers.default.is_none());
        let mut skipped = short.skipped_parts;
        skipped.sort();
        assert_eq!(skipped, ["word/footer1.xml", "word/header1.xml"]);

        // The default header took the last slot. Its first-page alias needs no new part.
        let shared = open_with_limit(&pkg, 3);
        let header = shared.last_section.headers.default.unwrap();
        assert_eq!(shared.last_section.headers.first, Some(header));
        assert!(shared.last_section.footers.default.is_none());
        assert_eq!(shared.skipped_parts, ["word/footer1.xml"]);
        assert!(open_with_limit(&pkg, 1).skipped_parts.iter().any(|p| p == "word/footnotes.xml"));
        assert!(open_with_limit(&pkg, 0).skipped_parts.iter().any(|p| p == "word/comments.xml"));
    }

    #[test]
    fn opening_reports_a_part_even_if_its_first_footnote_fit() {
        let doc = comment_citing(&["First", "Second"]);
        let pkg = Package::open(&crate::write(&doc).unwrap()).unwrap();
        let short = open_with_limit(&pkg, 2);
        let notes = short.parts.iter().filter(|(_, p)| p.kind == PartKind::Footnote);
        assert_eq!(notes.map(|(id, _)| short.plain_text(StoryRef::Part(*id))).collect::<Vec<_>>(), ["First"]);
        assert_eq!(short.skipped_parts, ["word/footnotes.xml"]);
    }

    pub(super) fn comment_footnote_and_body_endnote() -> Vec<u8> {
        let mut doc = comment_citing(&["Footnote"]);
        let id = doc.add_part(PartKind::Endnote, text("Endnote"));
        let reference = InlineObject::NoteRef { kind: NoteKind::Endnote, id, custom: String::new() };
        doc.insert_object(&Pos::body(0, 4), reference, &Default::default()).unwrap();
        crate::write(&doc).unwrap()
    }

    #[test]
    fn opening_reports_a_body_endnote_when_a_comment_and_its_footnote_fill_the_limit() {
        let pkg = Package::open(&comment_footnote_and_body_endnote()).unwrap();
        let full = open_with_limit(&pkg, 3);
        assert!(full.skipped_parts.is_empty());
        assert!(full.parts.values().any(|p| p.kind == PartKind::Endnote));
        let short = open_with_limit(&pkg, 2);
        assert!(!short.parts.values().any(|p| p.kind == PartKind::Endnote));
        assert_eq!(short.skipped_parts, ["word/endnotes.xml"]);
    }
}
