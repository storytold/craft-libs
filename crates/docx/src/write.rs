//! [`Document`] → DOCX.

mod bidi;
mod embed;
mod font_table;
mod glossary;
mod mail_merge;
pub(crate) use mail_merge::keep_rels as mail_merge_rels;
mod settings_merge;
pub(crate) use settings_merge::has_unowned as settings_has_unowned;
mod math;
mod props;
#[cfg(test)]
mod save_cost;
mod sdt;
mod story;
pub(crate) use story::written_toc_span;
mod watermark;
mod wordart;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use craft_wordmodel::ParaProps;
use craft_wordmodel::numbering::{Level, LevelSuffix};
use craft_wordmodel::props::VAlign;
use craft_wordmodel::styles::{Style, StyleKind, TablePart};
use craft_wordmodel::{Blocks, Document, InlineObject, PartKind};

use crate::package::{MAX_VBA_RELATED, VBA_PROJECT_PART, VBA_RELATED, rt, zip_entries};
use crate::xml::{self, W};
use crate::{DocxError, Flavor};

mod bibliography;
mod parts;
mod settings;
mod styles;

pub(crate) use bibliography::from_source_type;
pub(crate) use parts::write_parts;
use parts::{content_type_for, push_part, sniff};
use settings::note_id_base;
pub(crate) use settings::{ANONYMOUS_AUTHOR, ANONYMOUS_INITIALS, annotation_author, durable_id_ok};
use styles::{numbering_xml, styles_xml};

/// Relationships of one part.
#[derive(Default)]
pub struct PartRels {
    list: Vec<(String, String, String, bool)>,
    index: HashMap<(String, String, bool), String>,
}

impl PartRels {
    /// Add (or reuse) a relationship; returns its id.
    pub fn add(&mut self, kind: &str, target: &str, external: bool) -> String {
        let key = (kind.to_string(), target.to_string(), external);
        if let Some(id) = self.index.get(&key) {
            return id.clone();
        }
        let id = format!("rId{}", self.list.len() + 1);
        self.list.push((id.clone(), kind.to_string(), target.to_string(), external));
        self.index.insert(key, id.clone());
        id
    }
    /// Add a relationship with a given id (the id a kept part's markup uses); a repeated id is
    /// ignored. Not to be mixed with [`PartRels::add`] in one part.
    pub fn add_with_id(&mut self, id: &str, kind: &str, target: &str, external: bool) {
        if self.list.iter().any(|(i, ..)| i == id) {
            return;
        }
        self.list.push((id.to_string(), kind.to_string(), target.to_string(), external));
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
    pub(crate) fn xml(&self) -> Vec<u8> {
        let mut w = W::new();
        w.open("Relationships", &[("xmlns", "http://schemas.openxmlformats.org/package/2006/relationships")]);
        for (id, kind, target, external) in &self.list {
            if *external {
                w.empty("Relationship", &[("Id", id), ("Type", kind), ("Target", target), ("TargetMode", "External")]);
            } else {
                w.empty("Relationship", &[("Id", id), ("Type", kind), ("Target", target)]);
            }
        }
        w.close("Relationships");
        w.into_bytes()
    }
}

/// Where Word's stacking orders (`relativeHeight`) start for objects made in Word.
const FIRST_Z: u32 = 251_658_240;

/// The `relativeHeight` the objects of `doc` that have none count up from, and the `relativeHeight`
/// each stored order is written as when it isn't its own (wordcraft#2638). A stored order
/// ([`craft_wordmodel::para::Float::z`]) is one more than the file's, and the new objects go above
/// every stored one. When the stored orders leave no room for them below `u32::MAX` (a file using
/// values that high; `u32::MAX` itself would read back as the order below it), the stored ones are
/// numbered again from [`FIRST_Z`] in their order, so no two objects share an order and none goes
/// out of range.
pub(crate) fn stacking(doc: &Document) -> (u32, BTreeMap<u32, u32>) {
    let (orders, unset) = doc.stacking_orders();
    let top = orders.last().map_or(0, |z| z.saturating_sub(1)).max(FIRST_Z);
    if u32::try_from(unset).ok().and_then(|n| top.checked_add(n)).is_some_and(|last| last < u32::MAX) {
        return (top, BTreeMap::new());
    }
    let zmap: BTreeMap<u32, u32> = orders.iter().zip(FIRST_Z..=u32::MAX).map(|(&z, to)| (z, to)).collect();
    (zmap.values().last().copied().unwrap_or(FIRST_Z), zmap)
}

/// The annotations' `w:id`s (ISO/IEC 29500-1 §17.13.4–§17.13.6), one number space for every kind.
/// Comments keep the model's own ids, and so do editable ranges unless a comment has the same one.
/// Revisions, move ranges, bookmarks and those editable ranges get fresh ids from the numbers left
/// free, so no two annotations of different kinds share an id (#3307).
pub(crate) struct AnnotationIds {
    /// The ids the document's comments and editable ranges keep.
    kept: BTreeSet<u32>,
    /// The lowest number a fresh id may take; past `u32::MAX` when none is left.
    next: u64,
    /// Editable ranges' fresh ids, by model id, for those whose id a comment has.
    perms: BTreeMap<u32, u32>,
}

fn each_story_para(doc: &Document, f: &mut impl FnMut(&craft_wordmodel::Paragraph)) {
    let separators = [&doc.footnote_separators, &doc.endnote_separators]
        .into_iter()
        .flat_map(|s| [&s.separator, &s.continuation_separator, &s.continuation_notice])
        .flatten();
    let stories =
        std::iter::once(&doc.body).chain(doc.parts.values().map(|p| &p.blocks)).chain(separators).chain(doc.glossary.iter().map(|e| &e.blocks));
    for b in stories.flat_map(|blocks| blocks.iter()) {
        craft_wordmodel::walk::each_para(b, 0, f);
    }
}

struct StoryWalk<'a, F> {
    doc: &'a Document,
    txbx_links: &'a HashMap<u32, (u32, u32)>,
    seen_hf: HashSet<(u32, bool)>,
    seen_notes: HashSet<(bool, u32)>,
    seen_boxes: HashSet<u32>,
    boxes: craft_wordmodel::BoxBudget,
    footnotes: Vec<u32>,
    endnotes: Vec<u32>,
    f: F,
}

impl<'a, F: FnMut(&craft_wordmodel::Paragraph)> StoryWalk<'a, F> {
    fn enqueue_section(&mut self, s: &craft_wordmodel::SectionProps, hf: &mut Vec<&'a Blocks>) {
        for (set, footer) in [(&s.headers, false), (&s.footers, true)] {
            for id in [set.default, set.first, set.even].into_iter().flatten() {
                if let Some(part) = self.doc.parts.get(&id)
                    && matches!(part.kind, PartKind::Header | PartKind::Footer)
                    && self.seen_hf.insert((id, footer))
                {
                    hf.push(&part.blocks);
                }
            }
        }
    }

    fn walk_blocks(&mut self, blocks: &'a Blocks, depth: usize, record: bool) {
        if depth > story::MAX_DEPTH {
            return;
        }
        for b in blocks {
            match &**b {
                craft_wordmodel::Block::Para(p) => self.walk_para(p, depth, record),
                craft_wordmodel::Block::Table(t) => {
                    for r in t.rows.iter().filter(|r| !r.cells.is_empty()) {
                        for c in &r.cells {
                            self.walk_blocks(&c.blocks, depth + 1, record);
                        }
                    }
                }
            }
        }
    }

    fn walk_para(&mut self, p: &craft_wordmodel::Paragraph, depth: usize, record: bool) {
        if record {
            (self.f)(p);
        }
        for o in &p.objects {
            match o {
                InlineObject::NoteRef { kind, id, .. } => {
                    let foot = *kind == craft_wordmodel::para::NoteKind::Footnote;
                    if self.seen_notes.insert((foot, *id)) {
                        if foot {
                            self.footnotes.push(*id);
                        } else {
                            self.endnotes.push(*id);
                        }
                    }
                }
                InlineObject::Shape { story: Some(id), .. } => self.walk_shape_story(*id, depth, record),
                InlineObject::Group { children, .. } => {
                    let mut remaining = craft_wordmodel::para::MAX_GROUP_CHILDREN;
                    self.walk_group_members(children, depth, &mut remaining, record);
                }
                _ => {}
            }
        }
    }

    fn walk_shape_story(&mut self, id: u32, depth: usize, record: bool) {
        if let Some(part) = self.doc.parts.get(&id).filter(|p| p.kind == PartKind::TextBox)
            && !self.txbx_links.get(&id).is_some_and(|(_, seq)| *seq > 0)
            && self.boxes.enter(id)
        {
            if self.seen_boxes.insert(id) {
                self.walk_blocks(&part.blocks, depth + 1, record);
            }
            self.boxes.leave();
        }
    }

    fn walk_group_members(&mut self, children: &[craft_wordmodel::para::GroupChild], depth: usize, remaining: &mut usize, record: bool) {
        if depth > story::MAX_DEPTH {
            return;
        }
        for c in children {
            if *remaining == 0 {
                break;
            }
            *remaining -= 1;
            match &c.obj {
                InlineObject::Shape { story: Some(id), .. } => self.walk_shape_story(*id, depth, record),
                InlineObject::Group { children, .. } if depth < story::MAX_DEPTH => {
                    self.walk_group_members(children, depth + 1, remaining, record);
                }
                _ => {}
            }
        }
    }

    fn drain_notes(&mut self, foot: bool) {
        let mut k = 0;
        while let Some(id) = (if foot { &self.footnotes } else { &self.endnotes }).get(k).copied() {
            k += 1;
            if let Some(part) = self.doc.parts.get(&id) {
                self.walk_blocks(&part.blocks, 0, true);
            }
        }
    }
}

/// Visits every paragraph in the main-document stories that `write_parts` actually emits in
/// emission order (excluding retained glossary packages and unreferenced or budget-skipped headers,
/// footers, notes, or text boxes). Regenerated glossary entries are followed for note references
/// without recording comment markers into main-document reply anchors.
fn each_written_story_para(
    doc: &Document,
    txbx_links: &HashMap<u32, (u32, u32)>,
    regenerate_glossary: bool,
    f: impl FnMut(&craft_wordmodel::Paragraph),
) {
    let mut walk = StoryWalk {
        doc,
        txbx_links,
        seen_hf: HashSet::new(),
        seen_notes: HashSet::new(),
        seen_boxes: HashSet::new(),
        boxes: craft_wordmodel::BoxBudget::default(),
        footnotes: Vec::new(),
        endnotes: Vec::new(),
        f,
    };

    let mut hf = Vec::new();
    for b in &doc.body {
        if let craft_wordmodel::Block::Para(p) = &**b
            && let Some(s) = p.section.as_deref()
        {
            walk.enqueue_section(s, &mut hf);
        }
    }
    walk.enqueue_section(&doc.last_section, &mut hf);

    walk.walk_blocks(&doc.body, 0, true);
    for blocks in hf {
        walk.walk_blocks(blocks, 0, true);
    }
    if regenerate_glossary {
        for e in &doc.glossary {
            walk.walk_blocks(&e.blocks, 0, false);
        }
    }

    for foot in [true, false] {
        let seps = if foot { &doc.footnote_separators } else { &doc.endnote_separators };
        let has_notes = if foot { !walk.footnotes.is_empty() } else { !walk.endnotes.is_empty() };
        if !has_notes && seps.is_empty() {
            continue;
        }
        for b in [&seps.separator, &seps.continuation_separator, &seps.continuation_notice].into_iter().flatten() {
            walk.walk_blocks(b, 0, true);
        }
        walk.drain_notes(foot);
    }

    for c in doc.comments.values() {
        if let Some(part) = doc.parts.get(&c.part) {
            walk.walk_blocks(&part.blocks, 0, true);
        }
    }
}

/// Unanchored comment replies in regenerated main-document stories, grouped by the anchored
/// ancestor whose range they share. Retained passthrough glossary packages keep their own verbatim
/// markup and separate comment identifiers.
#[derive(Default)]
pub(crate) struct CommentReplyAnchors {
    pub(crate) starts: HashMap<u32, Vec<u32>>,
    pub(crate) ends: HashMap<u32, Vec<u32>>,
}

impl CommentReplyAnchors {
    pub(crate) fn new(doc: &Document, txbx_links: &HashMap<u32, (u32, u32)>, regenerate_glossary: bool) -> Self {
        if !doc.comments.values().any(|c| c.parent.is_some()) {
            return Self::default();
        }
        let mut has_start = HashSet::new();
        let mut has_end = HashSet::new();
        each_written_story_para(doc, txbx_links, regenerate_glossary, |p| {
            for o in &p.objects {
                match o {
                    InlineObject::CommentStart { id } => {
                        has_start.insert(*id);
                    }
                    InlineObject::CommentEnd { id } => {
                        has_end.insert(*id);
                    }
                    _ => {}
                }
            }
        });
        let mut out = Self::default();
        let mut resolved = HashMap::with_capacity(doc.comments.len());
        let mut path = Vec::new();
        for (&cid, c) in &doc.comments {
            if c.parent.is_none() || has_start.contains(&cid) || has_end.contains(&cid) {
                continue;
            }
            let anc = anchored_ancestor(doc, c.parent, &has_start, &has_end, &mut resolved, &mut path);
            resolved.insert(cid, anc);
            if let Some(anc) = anc {
                if has_start.contains(&anc) {
                    out.starts.entry(anc).or_default().push(cid);
                }
                if has_end.contains(&anc) {
                    out.ends.entry(anc).or_default().push(cid);
                }
            }
        }
        out
    }
}

fn anchored_ancestor(
    doc: &Document,
    mut parent: Option<u32>,
    has_start: &HashSet<u32>,
    has_end: &HashSet<u32>,
    resolved: &mut HashMap<u32, Option<u32>>,
    path: &mut Vec<u32>,
) -> Option<u32> {
    path.clear();
    let anc = loop {
        let Some(pid) = parent else {
            break None;
        };
        if has_start.contains(&pid) || has_end.contains(&pid) {
            break Some(pid);
        }
        if let Some(&cached) = resolved.get(&pid) {
            break cached;
        }
        // Mark visited before stepping so cycles terminate in O(1) and aggregate work stays O(N).
        resolved.insert(pid, None);
        path.push(pid);
        parent = doc.comments.get(&pid).and_then(|c| c.parent);
    };
    if let Some(anc) = anc {
        for &pid in path.iter() {
            resolved.insert(pid, Some(anc));
        }
    }
    anc
}

impl AnnotationIds {
    pub(crate) fn new(doc: &Document) -> Self {
        let comments: BTreeSet<u32> = doc.comments.keys().copied().collect();
        let mut kept = comments.clone();
        // Every story the writer writes: the body, the parts (headers, notes, comments, text
        // boxes), the note separators and the building blocks.
        let mut perms = BTreeSet::new();
        each_story_para(doc, &mut |p| {
            for o in &p.objects {
                if let InlineObject::PermStart { id, .. } | InlineObject::PermEnd { id } = o {
                    perms.insert(*id);
                }
            }
        });
        kept.extend(perms.iter().copied());
        // Fresh ids start at 1, where revisions were numbered before #3307.
        let mut ids = Self { kept, next: 1, perms: BTreeMap::new() };
        // Kept above, so no fresh id takes the number either kind has.
        let clashing: Vec<u32> = ids.kept.iter().copied().filter(|id| comments.contains(id) && perms.contains(id)).collect();
        for id in clashing {
            let fresh = ids.fresh();
            ids.perms.insert(id, fresh);
        }
        ids
    }

    /// The `w:id` an editable range is written with.
    pub(crate) fn perm(&self, id: u32) -> u32 {
        self.perms.get(&id).copied().unwrap_or(id)
    }

    /// A fresh id: the lowest number from 1 that no comment, editable range or earlier fresh id has. In the
    /// unreachable case of every `u32` being used, `u32::MAX` again rather than a wrapped id.
    pub(crate) fn fresh(&mut self) -> u32 {
        while let Ok(id) = u32::try_from(self.next) {
            self.next += 1;
            if !self.kept.contains(&id) {
                return id;
            }
        }
        u32::MAX
    }
}

/// Which runs can still supply the note's number. Use the same classification when looking
/// ahead and when writing: an insertion that was itself deleted belongs to neither view.
#[derive(Default)]
struct NoteMarks {
    unchanged: bool,
    inserted: bool,
    deleted: bool,
    transient: bool,
}

impl NoteMarks {
    fn slot(&mut self, props: &craft_wordmodel::props::CharProps) -> &mut bool {
        match (props.ins, props.del) {
            (None, None) => &mut self.unchanged,
            (Some(_), None) => &mut self.inserted,
            (None, Some(_)) => &mut self.deleted,
            (Some(_), Some(_)) => &mut self.transient,
        }
    }
}

pub(crate) struct Writer<'d> {
    doc: &'d Document,
    /// Numbered display equations written so far (automatic numbers are written as text).
    pub(crate) eq_number: u32,
    /// Media key → file name under `word/media/`.
    media_files: BTreeMap<String, String>,
    bookmarks: HashMap<String, u32>,
    /// The `w:id`s revisions, move ranges and bookmarks are given (see [`AnnotationIds`]).
    ids: AnnotationIds,
    /// Unanchored comment replies emitted alongside their anchored ancestor's range.
    comment_replies: CommentReplyAnchors,
    /// Move ranges open in the output: (revision, range `w:id`, destination?).
    open_moves: Vec<(u32, String, bool)>,
    docpr: u32,
    /// Shapes' own drawing ids written so far (connectors refer to them).
    shape_ids: std::collections::HashSet<u32>,
    /// The last stacking order (`relativeHeight`) given to an object that had none.
    z: u32,
    /// Stored stacking orders written as other `relativeHeight`s (see [`stacking`]); empty: each
    /// as its own.
    zmap: BTreeMap<u32, u32>,
    /// The `relativeHeight` the last `wp:anchor` was written with, which a shape's VML fallback
    /// gives as its `z-index`.
    anchor_z: u32,
    /// Note part id → file note id, in first-reference order.
    footnotes: Vec<u32>,
    endnotes: Vec<u32>,
    /// Notes (is footnote, part id) cited at least once by their automatic number.
    numbered_notes: std::collections::HashSet<(bool, u32)>,
    /// Header/footer part id → (file name, is footer).
    hf: Vec<(u32, String, bool)>,
    /// The headers each slot has so far in body order, with sections' empty slots linked to the
    /// ones before (as layout shows them): where a watermark needs a header of its own.
    linked_headers: craft_wordmodel::section::HeaderSet,
    /// The part id standing for a header written only to hold the watermark (no such part).
    wm_header: u32,
    /// The watermark shape to put at the start of the next top-level paragraph (a header's first).
    pending_watermark: Option<String>,
    /// Paragraphs that need a `w14:paraId` (last paragraph of each comment), by address.
    para_ids: HashMap<usize, String>,
    /// The `w14:paraId` for the paragraph added after a comment that doesn't end in one.
    trailing_para_id: Option<String>,
    /// A note reference mark to put at the start of the next paragraph.
    pending_mark: Option<&'static str>,
    /// The note being written (is footnote, part id) and its remaining reference marks.
    current_note: Option<(bool, u32)>,
    note_marks: NoteMarks,
    /// Writing a TOC heading: its TOC field is held back so the entries become the field's result.
    toc_hold_end: bool,
    /// The held TOC field and its run props, opened in the first entry as Word does.
    toc_field: Option<(String, bool, bool, String, craft_wordmodel::props::CharProps)>,
    /// Open the held TOC field at the start of the paragraph being written.
    toc_begin_here: bool,
    /// Close the open TOC field at the end of the paragraph being written.
    toc_end_here: bool,
    /// Byte offsets of the content control markers the next paragraph writes inline.
    inline_controls: Vec<usize>,
    /// Media keys actually referenced by a written drawing.
    used_media: std::collections::BTreeSet<String>,
    /// Bounds writing text boxes inside text boxes (as layout shows them).
    boxes: craft_wordmodel::BoxBudget,
    /// Text box stories already written: a story shown by many shapes is written once, the other
    /// shapes get an empty box, so the file doesn't grow as shapes × story size.
    written_boxes: std::collections::HashSet<u32>,
    /// Charts, diagrams and OLE objects kept from a file: the parts they need.
    embeds: embed::EmbedWriter<'d>,
    /// Linked text boxes: part id → (`wps:txbx`/`wps:linkedTxbx` id, seq; 0 for the box holding
    /// the text).
    txbx_links: HashMap<u32, (u32, u32)>,
    /// The deletion of the shape whose `wps:wsp` is written next: its text box goes with it, so
    /// the box's text is written deleted by the same revision. Taken by `wsp`.
    box_del: Option<u32>,
    /// The deletion of the group whose members are being written: a member shape's text box
    /// goes with the group, so `write_group_members` arms `box_del` from it before each member
    /// shape. Set by `write_group` for the duration of its member writing.
    group_del: Option<u32>,
}

const CT_WML: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";

/// Options for saving a Word Open XML document.
#[derive(Clone, Copy, Debug, Default)]
pub struct WriteOptions {
    /// Allows a save to drop unusable mail-merge settings and their source links.
    /// Leave this off unless the caller has obtained consent for that loss.
    pub discard_unusable_mail_merge: bool,
    /// Render ODT radio choices as locked text, losing group interactivity.
    /// The caller must warn the user about this loss and offer ODT to retain editable groups.
    pub flatten_radio_controls: bool,
}

/// Write a `.docx` package.
pub fn write(doc: &Document) -> Result<Vec<u8>, DocxError> {
    write_as(doc, Flavor::Document)
}

/// Write a package of the given flavour (`.docx`, `.docm`, `.dotx`, `.dotm`).
pub fn write_as(doc: &Document, flavor: Flavor) -> Result<Vec<u8>, DocxError> {
    write_as_with_options(doc, flavor, WriteOptions::default())
}

/// Write a Word Open XML package using explicit save options.
pub fn write_as_with_options(doc: &Document, flavor: Flavor, options: WriteOptions) -> Result<Vec<u8>, DocxError> {
    zip_entries(&write_parts(doc, flavor, options)?)
}

impl Writer<'_> {
    /// The document's styles, for writers that need the resolved style chain.
    pub(crate) fn styles(&self) -> &craft_wordmodel::styles::StyleSheet {
        &self.doc.styles
    }

    fn assign_media(&mut self) {
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        let svg_pictures = &self.doc.svg_pictures;
        let vectors: std::collections::HashSet<&String> = svg_pictures.values().collect();
        // The file of each media's bytes and content type, kept only for a document with vector
        // pictures: a fallback's key is its own, but pictures sharing one raster share one part.
        let mut files: std::collections::HashMap<(&[u8], &str), String> = std::collections::HashMap::new();
        // The same by allocation: keys that share one (a vector's fallback and its raster) are
        // matched without hashing its bytes again, so a raster is hashed once however many
        // pictures stand on it.
        let mut same: std::collections::HashMap<(*const Vec<u8>, &str), String> = std::collections::HashMap::new();
        let (fallbacks, own): (Vec<_>, Vec<_>) = self.doc.media.iter().partition(|(key, _)| svg_pictures.contains_key(*key));
        for (key, bytes) in own.into_iter().chain(fallbacks) {
            let clean: String = key.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).take(80).collect();
            let has_known_ext = clean.rsplit_once('.').is_some_and(|(s, _)| !s.is_empty()) && content_type_for(&clean) != "application/octet-stream";
            let mut base = if vectors.contains(key) && craft_svg::sniff::is_svg(bytes) && content_type_for(&clean) != "image/svg+xml" {
                // A picture's vector is an SVG part whatever its key says (`sniff` knows only
                // one that starts at its root or declaration).
                let stem = if has_known_ext { clean.rsplit_once('.').map_or("", |(s, _)| s) } else { clean.as_str() }.trim_matches('.');
                format!("{}.svg", if stem.is_empty() { "image" } else { stem })
            } else if has_known_ext && !clean.starts_with('.') {
                clean
            } else {
                let stem = clean.trim_matches('.');
                let stem = if stem.is_empty() { "image" } else { stem };
                format!("{stem}.{}", sniff(bytes))
            };
            // The part's type follows its name, so a fallback takes only a part of its own type.
            let shared = (bytes.as_slice(), content_type_for(&base));
            let allocation = (std::sync::Arc::as_ptr(bytes), shared.1);
            if svg_pictures.contains_key(key)
                && let Some(file) = same.get(&allocation).or_else(|| files.get(&shared)).cloned()
            {
                same.entry(allocation).or_insert_with(|| file.clone());
                self.media_files.insert(key.clone(), file);
                continue;
            }
            let (stem, ext) = base.rsplit_once('.').map(|(s, e)| (s.to_string(), e.to_string())).unwrap_or((base.clone(), "bin".into()));
            let mut i = 1;
            while used.contains(&base.to_ascii_lowercase()) {
                i += 1;
                base = format!("{stem}_{i}.{ext}");
            }
            used.insert(base.to_ascii_lowercase());
            if !svg_pictures.is_empty()
                && let std::collections::hash_map::Entry::Vacant(slot) = same.entry(allocation)
            {
                slot.insert(files.entry(shared).or_insert_with(|| base.clone()).clone());
            }
            self.media_files.insert(key.clone(), base);
        }
    }

    fn next_docpr(&mut self) -> String {
        self.docpr = self.docpr.saturating_add(1);
        self.docpr.to_string()
    }

    /// The drawing id of a shape: its own (once; a copy gets a fresh one), else a fresh one.
    fn shape_docpr(&mut self, own: u32) -> String {
        if own != 0 && self.shape_ids.insert(own) { own.to_string() } else { self.next_docpr() }
    }

    fn bookmark_id(&mut self, name: &str) -> String {
        if let Some(id) = self.bookmarks.get(name) {
            return id.to_string();
        }
        let id = self.ids.fresh();
        self.bookmarks.insert(name.to_string(), id);
        id.to_string()
    }

    fn note_id(&mut self, part: u32, foot: bool) -> String {
        let base = note_id_base(self.doc, foot);
        let list = if foot { &mut self.footnotes } else { &mut self.endnotes };
        let idx = match list.iter().position(|p| *p == part) {
            Some(i) => i,
            None => {
                list.push(part);
                list.len() - 1
            }
        };
        (idx + base).to_string()
    }

    fn hf_rel(&mut self, part: u32, footer: bool, rels: &mut PartRels) -> Option<String> {
        let kind = if part == self.wm_header && !footer { PartKind::Header } else { self.doc.parts.get(&part)?.kind };
        if !matches!(kind, PartKind::Header | PartKind::Footer) {
            return None;
        }
        let file = match self.hf.iter().find(|(p, _, f)| *p == part && *f == footer) {
            Some((_, f, _)) => f.clone(),
            None => {
                let n = self.hf.iter().filter(|(_, _, f)| *f == footer).count() + 1;
                let f = format!("{}{n}.xml", if footer { "footer" } else { "header" });
                self.hf.push((part, f.clone(), footer));
                f
            }
        };
        Some(rels.add(if footer { rt::FOOTER } else { rt::HEADER }, &file, false))
    }

    fn take_para_id(&self, p: &craft_wordmodel::Paragraph) -> Option<String> {
        self.para_ids.get(&(p as *const _ as usize)).cloned()
    }

    fn note_mark(foot: bool) -> &'static str {
        if foot { "w:footnoteRef" } else { "w:endnoteRef" }
    }

    /// Match the note's own references to their runs in one pass, including in table cells.
    fn find_note_marks(&mut self, p: &craft_wordmodel::Paragraph) {
        if self.note_marks.unchanged || p.objects.is_empty() {
            return;
        }
        let mut runs = p.run_ranges().peekable();
        for (at, o) in p.objects_with_offsets() {
            let craft_wordmodel::InlineObject::NoteRef { kind, id, .. } = o else { continue };
            if self.current_note != Some((*kind == craft_wordmodel::para::NoteKind::Footnote, *id)) {
                continue;
            }
            while runs.peek().is_some_and(|(r, _)| r.end <= at) {
                runs.next();
            }
            let Some((_, props)) = runs.peek() else { break };
            *self.note_marks.slot(props) = true;
            if self.note_marks.unchanged {
                break;
            }
        }
    }

    /// Whether the note being written is cited only with a custom mark, which its text holds as
    /// plain text.
    fn custom_marked_note(&self) -> bool {
        self.current_note.is_some_and(|note| !self.numbered_notes.contains(&note))
    }

    /// An unchanged mark serves both the original and final text. Otherwise keep the first
    /// deletion and insertion separately, so rejecting or accepting changes keeps the number
    /// in its paragraph. Keep a transient mark only if it is the only kind present.
    fn note_blocks(&mut self, w: &mut W, blocks: &Blocks, rels: &mut PartRels, foot: bool, part: u32) {
        self.current_note = Some((foot, part));
        for b in blocks {
            craft_wordmodel::walk::each_para(b, 0, &mut |p| self.find_note_marks(p));
        }
        let marks = &mut self.note_marks;
        if marks.unchanged {
            *marks = NoteMarks { unchanged: true, ..Default::default() };
        } else if marks.inserted || marks.deleted {
            marks.transient = false;
        } else if !marks.transient && !self.custom_marked_note() {
            self.pending_mark = Some(Self::note_mark(foot));
        }
        self.blocks(w, blocks, rels, false, 0);
        self.note_marks = NoteMarks::default();
        self.current_note = None;
        self.pending_mark = None;
    }
}
