//! DaVinci Resolve projects (`.drp`, File ▸ Export Project in Resolve), read into the neutral
//! [`Project`].
//!
//! A `.drp` is a ZIP archive (read with `craft-zip`) of XML documents that serialise Resolve's
//! project database: `project.xml` (the project), `MediaPool/**/MpFolder.xml` (bins, clips and
//! timelines) and `SeqContainer/<id>.xml` (the tracks and items of each timeline). Element names
//! are the database's class and field names (`Sm2MpFolder`, `Sm2Timeline`, `Sm2Sequence`,
//! `Sm2TiTrack`, `Sm2TiVideoClip`…); binary fields are hex (see `blob`). Blackmagic publishes
//! no specification: the layout was read off projects Resolve 19 and 20 exported, never from
//! Resolve itself. A single XML document (any of the above, or all of them concatenated under one
//! root) reads too.
//!
//! What is read:
//!
//! | Resolve | [`Project`] |
//! |---|---|
//! | Media Pool folders, clips and timelines | bins, media items (offline until linked) and sequences |
//! | Timeline frame rate, resolution, start timecode | sequence settings and start timecode |
//! | Video / audio tracks, their names | tracks |
//! | Video and audio clips: position, duration, source in (sub-frame exact) | clips (video and audio of one take linked) |
//! | Text titles (rich text) and Fusion Text+ titles | clips of an [`ItemKind::Uncarried`] `"title"` item with a [`TITLE`] effect: text, font, style, size and colour |
//! | Inspector ▸ Transform: zoom, position, rotation | [`fx::MOTION`]: scale (width), position, rotation |
//! | Inspector ▸ Volume | [`fx::VOLUME`] level |
//! | Fade handles (video and audio) | transitions from or to nothing |
//! | Cross Dissolve, Cross Fade ±3 dB / 0 dB and other transitions | the matching transition through the catalog, else Cross Dissolve / Constant Power (reported) |
//! | Compound clips | nested sequences (one inside itself, or nested deeper than `MAX_NESTING`, is a gap) |
//! | Multicam clips | flattened to the active angle's media |
//!
//! Not read, and reported: colour grades (each graded clip is counted), Fusion compositions,
//! other effects and generators (a generator without text becomes Transparent Video), other
//! special clips (a gap), retiming, keyframes and markers.
//!
//! The neutral model has no field for the audio track of the media a clip plays (Resolve's
//! `MediaTrackIdx`): an audio clip that plays another track than the first carries
//! `{"drp_media_track": n}` (0-based) as its `ext`.
//!
//! Resolve's `Start` is the timeline frame (counting from the timeline's start timecode, normally
//! 01:00:00:00); `In` is the source offset expressed in *timeline* frames, which is why media at
//! another rate has fractional values (`64|<double>`: 64 frames plus a fraction).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub(crate) mod blob;

use std::collections::{HashMap, HashSet};

use craft_xml::El;

use crate::build::{Builder, Imported, MAX_IMPORTED_TRACKS, MediaSpec, empty_sequence, kind_from_ext, settings_for, transition_effect};
use crate::fx;
use crate::interchange::{
    BinId, ClipId, EffectInstance, Error, Generator, ImportOptions, ItemId, ItemKind, Label, MediaKind, Param, ParamValue, Result, Sequence,
    TrackItem, TrackKind, Transition, TransitionAlign, TransitionId, Vec2,
};
use crate::path::{file_name, resolve_path};
use crate::rate::rate_from_f64;
use crate::rates::FrameRate;
use crate::report::Report;
use crate::time::{TICKS_PER_SECOND, Tick};

use blob::params as P;

/// The name errors give the format.
pub const FORMAT_NAME: &str = "DaVinci Resolve project";

/// The effect a title clip carries: `text` (text), `position` (point, pixels: the centre of the
/// frame, where the text is centred), `size` (float, pixels), and when known `font` and
/// `font_style` (text) and `color` (RGBA).
pub const TITLE: &str = "drp_title";

/// The `what` of the [`ItemKind::Uncarried`] items title clips show (one per frame size and rate).
pub const TITLE_ITEM: &str = "title";

/// Whether `bytes` are a DaVinci Resolve project archive (a ZIP holding `project.xml`,
/// `SeqContainer/` or `MediaPool/` documents).
pub fn sniff(bytes: &[u8]) -> bool {
    zip_like(bytes)
        && open_archive(bytes).is_ok_and(|a| a.names().any(|n| n == "project.xml" || n.starts_with("SeqContainer/") || n.starts_with("MediaPool/")))
}

/// Whether `bytes` are one loose document of a project archive (`project.xml`, an `MpFolder.xml`,
/// a `SeqContainer` document): Resolve's database class names as the root element.
pub fn sniff_document(bytes: &[u8]) -> bool {
    xml_root(bytes).is_some_and(|r| matches!(r, "SM_Project" | "Sm2MpFolder" | "Sm2SequenceContainer"))
}

/// The name of an XML document's root element: the first tag after the declaration, comments,
/// processing instructions and doctype, looked for in the first MiB only.
fn xml_root(bytes: &[u8]) -> Option<&str> {
    let b = bytes.get(..bytes.len().min(1 << 20))?;
    let mut p = 0;
    loop {
        p += b.get(p..)?.iter().position(|&c| c == b'<')?;
        let rest = b.get(p..)?;
        let skip_to = |end: &[u8]| rest.windows(end.len()).position(|w| w == end).map(|i| i + end.len());
        let skip = if rest.starts_with(b"<!--") {
            skip_to(b"-->")?
        } else if rest.starts_with(b"<?") {
            skip_to(b"?>")?
        } else if rest.starts_with(b"<!") {
            skip_to(b">")?
        } else {
            let name = rest.get(1..)?;
            let n = name.iter().position(|&c| c.is_ascii_whitespace() || c == b'>' || c == b'/').unwrap_or(name.len());
            return std::str::from_utf8(name.get(..n)?).ok().filter(|s| !s.is_empty());
        };
        p = p.checked_add(skip)?;
    }
}

/// Times beyond this many seconds are damage, not a timeline.
const MAX_SECONDS: i64 = 1_000_000;
/// Most objects (folders, media pool clips, timelines, sequences, tracks and timeline items) we
/// read from one project.
const MAX_OBJECTS: usize = 1_000_000;
/// Deepest compound-clip nesting we follow (real projects nest a handful).
const MAX_NESTING: usize = 64;
/// Largest archive entry we read (the XML of a large project is a few tens of MB).
const MAX_ENTRY: u64 = 512 << 20;
/// Most entries an archive may list.
const MAX_ENTRIES: u64 = 100_000;
/// Most bytes all the documents of one archive may expand to together.
const MAX_ARCHIVE: u64 = 1 << 30;

fn parse_error(message: impl Into<String>) -> Error {
    Error::Parse { format: FORMAT_NAME, message: message.into() }
}

/// Whether `bytes` start like a ZIP archive.
fn zip_like(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

fn open_archive(bytes: &[u8]) -> std::result::Result<craft_zip::Archive<'_>, craft_zip::Error> {
    craft_zip::Archive::open(bytes, craft_zip::Limits { max_entries: MAX_ENTRIES, max_total_bytes: MAX_ARCHIVE })
}

/// The XML documents of an archive, `Gallery.xml` left out: name and bytes.
fn archive_documents(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut archive = open_archive(bytes).map_err(|e| parse_error(e.to_string()))?;
    let mut out = Vec::new();
    for index in 0..archive.len() {
        let Some(name) = archive.entry_name(index).map_err(|e| parse_error(e.to_string()))? else { continue };
        let name = name.replace('\\', "/");
        if !name.to_ascii_lowercase().ends_with(".xml") || name.eq_ignore_ascii_case("Gallery.xml") {
            continue;
        }
        if let Some(data) = archive.read_index(index, MAX_ENTRY).map_err(|e| parse_error(format!("{name}: {e}")))? {
            out.push((name, data));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Document model (owned, read from the XML)
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Doc {
    /// Objects read so far, against [`MAX_OBJECTS`].
    objects: usize,
    project_name: Option<String>,
    folders: Vec<Folder>,
    pool: Vec<PoolItem>,
    timelines: Vec<TimelineDoc>,
    sequences: HashMap<String, SeqDoc>,
    tracks: Vec<TrackDoc>,
    /// Pool item id → index in `pool`, and sequence id → indices in `tracks` (see [`Doc::index`]).
    pool_ids: HashMap<String, usize>,
    seq_tracks: HashMap<String, Vec<usize>>,
}

impl Doc {
    /// Build the id lookups, once everything is read (a project can hold many thousands of each).
    fn index(&mut self) {
        for (i, p) in self.pool.iter().enumerate() {
            self.pool_ids.entry(p.id.clone()).or_insert(i);
        }
        for (i, t) in self.tracks.iter().enumerate() {
            self.seq_tracks.entry(t.sequence.clone()).or_default().push(i);
        }
    }

    fn pool_item(&self, id: &str) -> Option<&PoolItem> {
        self.pool.get(*self.pool_ids.get(id)?)
    }

    fn tracks_of<'d>(&'d self, seq_id: &str) -> impl Iterator<Item = &'d TrackDoc> {
        self.seq_tracks.get(seq_id).into_iter().flatten().filter_map(|&i| self.tracks.get(i))
    }
}

struct Folder {
    id: String,
    name: String,
    parent: Option<String>,
}

struct PoolItem {
    id: String,
    name: String,
    folder: Option<String>,
    class: String,
    path: Option<String>,
    /// The timeline inside a compound or multicam clip.
    sequence: Option<String>,
}

struct TimelineDoc {
    name: String,
    sequence: String,
    folder: Option<String>,
}

#[derive(Default, Clone)]
struct SeqDoc {
    rate: Option<f64>,
    size: Option<(u32, u32)>,
    start_seconds: Option<f64>,
}

struct TrackDoc {
    sequence: String,
    kind: TrackKind,
    index: usize,
    name: String,
    items: Vec<ItemDoc>,
}

#[derive(Clone)]
struct ItemDoc {
    class: String,
    name: String,
    start: Option<(i64, f64)>,
    duration: Option<(i64, f64)>,
    source_in: (i64, f64),
    media_ref: Option<String>,
    path: Option<String>,
    media_rate: Option<f64>,
    media_seconds: Option<f64>,
    effects: String,
    pretty_type: String,
    graded: bool,
    media_track: i64,
    /// `FieldsBlob` (a multicam clip's active angle).
    fields: String,
    /// A Fusion clip's composition (`CompositionBA`).
    composition: String,
}

// ---------------------------------------------------------------------------------------------
// XML (craft-xml, the bounded reader FCP7 XML and FCPXML are read with)
// ---------------------------------------------------------------------------------------------

/// Read one document as strictly as FCP7 XML and FCPXML are read: a declaration with an internal
/// subset is refused, and so is a reference to an entity XML does not define, so nothing in a
/// document can expand beyond its own size; craft-xml's default limits bound its depth, node
/// count and size.
fn parse(text: &str) -> std::result::Result<El, String> {
    let options = craft_xml::Options {
        doctype: craft_xml::Doctype::RejectInternalSubset,
        unknown_entity: craft_xml::UnknownEntity::Error,
        ..craft_xml::Options::default()
    }
    .strict()
    .with_limits(craft_xml::Limits::DEFAULT);
    options.parse(text.as_bytes()).map_err(|e| e.to_string())
}

/// The first child element named `name`.
fn child<'a>(n: &'a El, name: &str) -> Option<&'a El> {
    n.elements().find(|c| c.local() == name)
}

/// The text an element starts with, if it starts with text.
fn first_text(n: &El) -> Option<&str> {
    match n.children.first() {
        Some(craft_xml::Node::Text(t) | craft_xml::Node::CData(t)) => Some(t.as_str()),
        _ => None,
    }
}

/// The trimmed text of the first child element named `name` ("" when it has none).
fn child_text<'a>(n: &'a El, name: &str) -> Option<&'a str> {
    child(n, name).map(|c| first_text(c).map(str::trim).unwrap_or(""))
}

/// `n` and every element below it, in document order.
fn self_and_descendants(n: &El) -> impl Iterator<Item = &El> {
    std::iter::once(n).chain(n.descendants())
}

fn attr_id(n: &El) -> Option<String> {
    n.attr("DbId").map(str::to_string)
}

fn nonempty(s: Option<&str>) -> Option<String> {
    s.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// The nearest element named `tag` among `ancestors` (outermost first).
fn ancestor<'a>(ancestors: &[&'a El], tag: &str) -> Option<&'a El> {
    ancestors.iter().rev().find(|a| a.local() == tag).copied()
}

/// The objects of a vector element (`<Vec><Element><Obj/></Element>…</Vec>` or `<Vec><Obj/>…`).
fn vec_objects(v: &El) -> impl Iterator<Item = &El> {
    v.elements().filter_map(|e| if e.local() == "Element" { e.elements().next() } else { Some(e) })
}

/// The sequence a timeline or compound clip holds: an embedded `Sm2Sequence`'s id, or the id
/// written as the `Sequence` field's text.
fn sequence_ref(n: &El) -> Option<String> {
    let seq = child(n, "Sequence");
    seq.and_then(|s| s.elements().find(|e| e.local() == "Sm2Sequence").and_then(attr_id)).or_else(|| nonempty(seq.and_then(first_text)))
}

/// Resolve writes namespaced class names (`ListMgt::LmVersion`) as element names, which XML
/// parsers reject: rename `::` inside tag names to `__`.
fn fix_tag_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                in_tag = !matches!(chars.peek(), Some('!' | '?'));
                out.push(c);
            }
            ' ' | '\t' | '\r' | '\n' | '>' | '/' if in_tag && !(c == '/' && out.ends_with('<')) => {
                in_tag = false;
                out.push(c);
            }
            ':' if in_tag && chars.peek() == Some(&':') => {
                chars.next();
                out.push_str("__");
            }
            _ => out.push(c),
        }
    }
    out
}

impl Doc {
    /// Count `n` more objects against [`MAX_OBJECTS`].
    fn count(&mut self, n: usize) -> Result<()> {
        self.objects = self.objects.saturating_add(n);
        if self.objects > MAX_OBJECTS {
            return Err(parse_error("too many objects"));
        }
        Ok(())
    }

    fn read(&mut self, text: &str, report: &mut Report) -> Result<()> {
        let fixed = fix_tag_names(text.trim_start_matches('\u{feff}'));
        let root = parse(&fixed).map_err(parse_error)?;
        // Every element in document order, with the elements around it (craft-xml's tree has no
        // parent links). The reader bounds the depth, so both stacks stay small.
        let mut ancestors: Vec<&El> = Vec::new();
        let mut stack: Vec<(&El, usize)> = vec![(&root, 0)];
        while let Some((n, depth)) = stack.pop() {
            ancestors.truncate(depth);
            self.visit(n, &ancestors, report)?;
            ancestors.push(n);
            let first = stack.len();
            stack.extend(n.elements().map(|c| (c, depth + 1)));
            if let Some(added) = stack.get_mut(first..) {
                added.reverse();
            }
        }
        Ok(())
    }

    fn visit(&mut self, n: &El, ancestors: &[&El], report: &mut Report) -> Result<()> {
        let tag = n.local();
        match tag {
            "SM_Project" => {
                if self.project_name.is_none() {
                    self.project_name = nonempty(child_text(n, "ProjectName"));
                }
            }
            "Sm2MpFolder" => self.visit_folder(n, ancestors)?,
            "Sm2Timeline" => self.visit_timeline(n, ancestors)?,
            "Sm2Sequence" => {
                let Some(id) = attr_id(n) else { return Ok(()) };
                self.count(1)?;
                let s = SeqDoc {
                    rate: child_text(n, "FrameRate").and_then(blob::frame_rate),
                    size: child_text(n, "Resolution").and_then(blob::resolution),
                    start_seconds: child_text(n, "MediaExtents").and_then(blob::extents).map(|e| e.0),
                };
                self.sequences.insert(id, s);
            }
            "VideoTrackVec" | "AudioTrackVec" => {
                let kind = if tag == "VideoTrackVec" { TrackKind::Video } else { TrackKind::Audio };
                self.visit_tracks(n, kind, ancestors, report)?;
            }
            _ if tag.starts_with("Sm2Mp")
                && tag != "Sm2MpFolder"
                && tag != "Sm2MpSmartFolder"
                && child(n, "Name").is_some()
                && child(n, "MpFolder").is_some() =>
            {
                self.visit_pool_item(n, tag, ancestors)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn visit_folder(&mut self, n: &El, ancestors: &[&El]) -> Result<()> {
        let Some(id) = attr_id(n) else { return Ok(()) };
        self.count(1)?;
        let parent = nonempty(child_text(n, "MpFolder")).filter(|p| *p != id).or_else(|| ancestor(ancestors, "Sm2MpFolder").and_then(attr_id));
        self.folders.push(Folder { id, name: nonempty(child_text(n, "Name")).unwrap_or_else(|| "Bin".into()), parent });
        Ok(())
    }

    fn visit_timeline(&mut self, n: &El, ancestors: &[&El]) -> Result<()> {
        let Some(sequence) = sequence_ref(n) else { return Ok(()) };
        self.count(1)?;
        let holder = ancestor(ancestors, "Sm2MpTimelineClip");
        let folder = holder.and_then(|h| nonempty(child_text(h, "MpFolder"))).or_else(|| ancestor(ancestors, "Sm2MpFolder").and_then(attr_id));
        let name =
            nonempty(child_text(n, "Name")).or_else(|| holder.and_then(|h| nonempty(child_text(h, "Name")))).unwrap_or_else(|| "Timeline".into());
        self.timelines.push(TimelineDoc { name, sequence, folder });
        Ok(())
    }

    fn visit_tracks(&mut self, n: &El, kind: TrackKind, ancestors: &[&El], report: &mut Report) -> Result<()> {
        // tracks are numbered per timeline, in document order
        let mut next_index: HashMap<String, usize> = HashMap::new();
        for t in vec_objects(n).filter(|t| t.local() == "Sm2TiTrack") {
            let sequence = nonempty(child_text(t, "Sequence")).or_else(|| ancestor(ancestors, "Sm2Sequence").and_then(attr_id));
            let Some(sequence) = sequence else {
                report.warn("a track that belongs to no timeline was skipped");
                continue;
            };
            self.count(1)?;
            let counter = next_index.entry(sequence.clone()).or_default();
            let index = *counter;
            *counter += 1;
            let mut items = Vec::new();
            for it in child(t, "Items").into_iter().flat_map(vec_objects) {
                self.count(1)?;
                items.push(read_item(it));
            }
            self.tracks.push(TrackDoc { sequence, kind, index, name: nonempty(child_text(t, "UserDefinedName")).unwrap_or_default(), items });
        }
        Ok(())
    }

    fn visit_pool_item(&mut self, n: &El, tag: &str, ancestors: &[&El]) -> Result<()> {
        let Some(id) = attr_id(n) else { return Ok(()) };
        self.count(1)?;
        let path = self_and_descendants(n)
            .filter(|c| c.local() == "BtVideoInfo" || c.local() == "BtAudioInfo")
            .flat_map(|info| info.elements().filter(|c| c.local() == "Clip"))
            .find_map(|c| first_text(c).and_then(blob::clip_path));
        let folder = nonempty(child_text(n, "MpFolder")).or_else(|| ancestor(ancestors, "Sm2MpFolder").and_then(attr_id));
        self.pool.push(PoolItem {
            id,
            name: nonempty(child_text(n, "Name")).unwrap_or_else(|| "Clip".into()),
            folder,
            class: tag.to_string(),
            path,
            sequence: sequence_ref(n),
        });
        Ok(())
    }
}

fn read_item(n: &El) -> ItemDoc {
    let t = |name: &str| child_text(n, name).unwrap_or("");
    ItemDoc {
        class: n.local().to_string(),
        name: t("Name").to_string(),
        start: blob::frames(t("Start")),
        duration: blob::frames(t("Duration")),
        source_in: blob::frames(t("In")).unwrap_or((0, 0.0)),
        media_ref: nonempty(child_text(n, "MediaRef")),
        path: nonempty(child_text(n, "MediaFilePath")),
        media_rate: blob::frame_rate(t("MediaFrameRate")),
        media_seconds: blob::timemap_duration(t("MediaTimemapBA")),
        effects: t("EffectFiltersBA").to_string(),
        pretty_type: t("PrettyType").to_string(),
        graded: self_and_descendants(n)
            .any(|v| v.local() == "ListMgt__LmVersion" && child_text(v, "HasCorrection") == Some("true") && child_text(v, "VerType") == Some("0")),
        media_track: t("MediaTrackIdx").parse().unwrap_or(0),
        fields: t("FieldsBlob").to_string(),
        composition: self_and_descendants(n).find(|c| c.local() == "CompositionBA").and_then(first_text).unwrap_or("").to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------------------------

/// Read a `.drp` archive (or one of its XML documents).
pub fn import(bytes: &[u8], opts: &ImportOptions, report: &mut Report) -> Result<Imported> {
    blob::reset_budget();
    let mut doc = Doc::default();
    if zip_like(bytes) {
        let mut entries = archive_documents(bytes)?;
        if entries.is_empty() {
            return Err(parse_error("the archive holds no project documents"));
        }
        // project and media pool first, so timelines find their bins and clips
        let rank = |n: &str| {
            if n == "project.xml" {
                0
            } else if n.starts_with("MediaPool/") {
                1
            } else {
                2
            }
        };
        entries.sort_by_key(|e| rank(&e.0));
        for (_, data) in entries {
            doc.read(&String::from_utf8_lossy(&data), report)?;
        }
    } else {
        doc.read(&String::from_utf8_lossy(bytes), report)?;
    }
    if doc.timelines.is_empty() && doc.tracks.is_empty() && doc.pool.is_empty() {
        return Err(Error::Empty);
    }
    doc.index();
    let name = doc.project_name.clone().or_else(|| opts.name.map(str::to_string)).unwrap_or_else(|| "DaVinci Resolve Project".into());
    let mut imp = Imp {
        b: Builder::new(&name, opts.catalog),
        opts,
        report,
        bins: HashMap::new(),
        pool_media: HashMap::new(),
        title_items: HashMap::new(),
        graded: 0,
        seq_items: HashMap::new(),
        building: HashSet::new(),
    };
    imp.build_bins(&doc, &name);
    imp.build_pool(&doc);
    imp.build_timelines(&doc);
    if imp.graded > 0 {
        let n = imp.graded;
        imp.report.warn(format!("colour grades are not imported ({n} graded clip{})", if n == 1 { "" } else { "s" }));
    }
    let mut imported = imp.b.finish();
    if imported.project.items.is_empty() {
        return Err(Error::Empty);
    }
    imported.bound(report);
    Ok(imported)
}

/// The frame of the timeline being built: its rate and size.
#[derive(Clone, Copy)]
struct Frame {
    rate: FrameRate,
    size: (u32, u32),
}

impl Frame {
    /// Ticks of a Resolve frame count (whole frames and a fraction of one); `None` past
    /// [`MAX_SECONDS`].
    fn ticks(&self, (f, frac): (i64, f64)) -> Option<Tick> {
        let t = self.rate.tick_of(f) + Tick((self.rate.frame_duration().0 as f64 * frac).round() as i64);
        (t.0.unsigned_abs() <= (MAX_SECONDS * TICKS_PER_SECOND) as u64).then_some(t)
    }
}

/// Where a timeline item sits: its start (from the timeline's first frame) and length.
#[derive(Clone, Copy)]
struct Span {
    start: Tick,
    dur: Tick,
}

/// What a timeline item says about the media pool clip it uses: rate, length in seconds and path.
type MediaUse<'d> = (Option<f64>, Option<f64>, Option<&'d str>);

struct Imp<'o, 'r> {
    b: Builder<'o>,
    opts: &'o ImportOptions<'o>,
    report: &'r mut Report,
    /// Resolve folder id → bin.
    bins: HashMap<String, BinId>,
    /// Media pool clip id → media item.
    pool_media: HashMap<String, ItemId>,
    /// (width, height, rate) → the item titles show.
    title_items: HashMap<(u32, u32, FrameRate), ItemId>,
    graded: usize,
    /// Resolve sequence id → its sequence (each timeline is built once).
    seq_items: HashMap<String, ItemId>,
    /// Sequences being built (a compound clip inside itself is damage, not a loop).
    building: HashSet<String>,
}

impl Imp<'_, '_> {
    fn root_bin(&self) -> Option<BinId> {
        self.bins.get("").copied()
    }

    fn bin_of(&self, folder: Option<&String>) -> Option<BinId> {
        folder.and_then(|f| self.bins.get(f)).copied().or_else(|| self.root_bin())
    }

    /// One bin for the project; Resolve's Master folder is that bin, its sub-folders are bins in it.
    fn build_bins(&mut self, doc: &Doc, name: &str) {
        let root = self.b.bin(name, None);
        self.bins.insert(String::new(), root);
        let ids: HashSet<&str> = doc.folders.iter().map(|f| f.id.as_str()).collect();
        // Each folder's children, in document order.
        let mut children: HashMap<&str, Vec<&Folder>> = HashMap::new();
        let mut queue: std::collections::VecDeque<&str> = std::collections::VecDeque::new();
        for f in &doc.folders {
            match f.parent.as_deref().filter(|p| ids.contains(p)) {
                Some(p) => children.entry(p).or_default().push(f),
                // Masters: folders without a known parent.
                None => {
                    if !self.bins.contains_key(&f.id) {
                        self.bins.insert(f.id.clone(), root);
                        queue.push_back(&f.id);
                    }
                }
            }
        }
        // Children after their parents, each folder once: one pass over the folders however they
        // are ordered. A cycle is never reached from a master and leaves its folders under the root.
        while let Some(id) = queue.pop_front() {
            let Some(parent) = self.bins.get(id).copied() else { continue };
            for f in children.get(id).into_iter().flatten() {
                if self.bins.contains_key(&f.id) {
                    continue;
                }
                let b = self.b.bin(&f.name, Some(parent));
                self.bins.insert(f.id.clone(), b);
                queue.push_back(&f.id);
            }
        }
        for f in &doc.folders {
            self.bins.entry(f.id.clone()).or_insert(root);
        }
    }

    fn media_spec(path: &str, rate: Option<f64>, seconds: Option<f64>, size: (u32, u32)) -> MediaSpec {
        let kind = kind_from_ext(path);
        let rate = rate.map(rate_from_f64);
        MediaSpec {
            duration: seconds.filter(|s| *s < MAX_SECONDS as f64).map(Tick::from_seconds_f64),
            video: (kind != MediaKind::AudioOnly).then(|| (size.0, size.1, rate.unwrap_or(FrameRate::FPS_24))),
            audio: (kind != MediaKind::Still).then_some((48_000, 2)),
            start_tc: None,
            kind: Some(kind),
        }
    }

    fn file_item(&mut self, path: &str, name: &str, spec: &MediaSpec, bin: Option<BinId>) -> ItemId {
        let path = resolve_path(path, self.opts.base_dir);
        self.b.file_media(&path, name, &path, spec, bin)
    }

    fn build_pool(&mut self, doc: &Doc) {
        // Media rates and durations are on the timeline items that use a clip.
        let mut seen: HashMap<&str, MediaUse<'_>> = HashMap::new();
        for it in doc.tracks.iter().flat_map(|t| &t.items) {
            if let Some(r) = &it.media_ref {
                seen.entry(r.as_str()).or_insert((it.media_rate, it.media_seconds, it.path.as_deref()));
            }
        }
        let mut skipped: HashMap<&str, usize> = HashMap::new();
        for p in &doc.pool {
            match p.class.as_str() {
                "Sm2MpTimelineClip" => {}
                _ if p.sequence.is_some() => {}
                "Sm2MpVideoClip" | "Sm2MpAudioClip" => {
                    let used = seen.get(p.id.as_str());
                    let Some(path) = p.path.as_deref().or(used.and_then(|u| u.2)) else {
                        *skipped.entry("media pool clip without a file").or_default() += 1;
                        continue;
                    };
                    let spec = Self::media_spec(path, used.and_then(|u| u.0), used.and_then(|u| u.1), (1920, 1080));
                    let bin = self.bin_of(p.folder.as_ref());
                    let id = self.file_item(path, &p.name, &spec, bin);
                    self.pool_media.insert(p.id.clone(), id);
                }
                other => *skipped.entry(other.trim_start_matches("Sm2Mp")).or_default() += 1,
            }
        }
        let mut skipped: Vec<_> = skipped.into_iter().collect();
        skipped.sort();
        for (what, n) in skipped {
            self.report.warn(format!("{n} media pool item(s) of type {what} were not imported"));
        }
    }

    fn build_timelines(&mut self, doc: &Doc) {
        let mut timelines: Vec<(String, String, Option<String>)> =
            doc.timelines.iter().map(|t| (t.name.clone(), t.sequence.clone(), t.folder.clone())).collect();
        // Track sets whose timeline record is missing (a lone SeqContainer document).
        let known: HashSet<&str> =
            doc.timelines.iter().map(|t| t.sequence.as_str()).chain(doc.pool.iter().filter_map(|p| p.sequence.as_deref())).collect();
        let mut orphans: Vec<&str> = doc.tracks.iter().map(|t| t.sequence.as_str()).filter(|s| !known.contains(s)).collect();
        orphans.dedup();
        let mut orphan_seen = HashSet::new();
        for s in orphans {
            if orphan_seen.insert(s) {
                timelines.push((format!("Timeline {}", timelines.len() + 1), s.to_string(), None));
            }
        }
        for (name, seq_id, folder) in timelines {
            if self.seq_items.contains_key(&seq_id) {
                continue;
            }
            let bin = self.bin_of(folder.as_ref());
            if let Some(id) = self.timeline(doc, &seq_id, &name, bin, None) {
                self.b.top.push(id);
            }
        }
        // Compound clips no timeline uses still belong in their bins.
        for p in doc.pool.iter().filter(|p| p.class != "Sm2MpMulticamClip") {
            if let Some(seq_id) = &p.sequence
                && !self.seq_items.contains_key(seq_id)
            {
                let bin = self.bin_of(p.folder.as_ref());
                self.timeline(doc, seq_id, &p.name, bin, None);
            }
        }
    }

    /// The sequence of Resolve sequence `seq_id`, built on first use. `parent_rate` is the rate of
    /// the timeline a compound clip sits in (its own when it has none).
    fn timeline(&mut self, doc: &Doc, seq_id: &str, name: &str, bin: Option<BinId>, parent_rate: Option<FrameRate>) -> Option<ItemId> {
        // checked first: a sequence being built is already in `seq_items`
        if self.building.contains(seq_id) {
            self.report.warn(format!("\"{name}\" contains itself; the inner use was left as a gap"));
            return None;
        }
        if let Some(id) = self.seq_items.get(seq_id) {
            return Some(*id);
        }
        // each level is a few stack frames (timeline → build_sequence → timeline_clip)
        if self.building.len() >= MAX_NESTING {
            self.report.warn(format!("\"{name}\" is nested more than {MAX_NESTING} compound clips deep; the inner use was left as a gap"));
            return None;
        }
        self.building.insert(seq_id.to_string());
        let r = self.build_sequence(doc, seq_id, name, bin, parent_rate);
        self.building.remove(seq_id);
        r
    }

    /// The rate of a timeline that names none: the rate most of its clips have, else 24 fps.
    fn guess_rate(&mut self, tracks: &[&TrackDoc], name: &str) -> FrameRate {
        let mut counts: Vec<(FrameRate, usize)> = Vec::new();
        for r in tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.media_rate).map(rate_from_f64) {
            match counts.iter_mut().find(|c| c.0 == r) {
                Some(c) => c.1 += 1,
                None => counts.push((r, 1)),
            }
        }
        let rate = counts.iter().max_by_key(|c| c.1).map(|c| c.0).unwrap_or(FrameRate::FPS_24);
        self.report.warn(format!("timeline \"{name}\" has no frame rate; {} assumed", rate.label()));
        rate
    }

    fn build_sequence(&mut self, doc: &Doc, seq_id: &str, name: &str, bin: Option<BinId>, parent_rate: Option<FrameRate>) -> Option<ItemId> {
        let info = doc.sequences.get(seq_id).cloned().unwrap_or_default();
        let tracks: Vec<&TrackDoc> = doc.tracks_of(seq_id).collect();
        let rate = match info.rate.map(rate_from_f64).or(parent_rate) {
            Some(r) => r,
            None => self.guess_rate(&tracks, name),
        };
        let (w, h) = info.size.unwrap_or((1920, 1080));
        let frame = Frame { rate, size: (w, h) };
        let fps = rate.as_f64();
        let start_frames = info.start_seconds.filter(|s| (0.0..MAX_SECONDS as f64).contains(s)).map(|s| (s * fps).round() as i64);
        // Without extents, the earliest item is at or after the start timecode.
        let start_frames = start_frames.unwrap_or_else(|| {
            let first = tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.start.map(|s| s.0)).min().unwrap_or(0);
            let hour = (3600.0 * fps).round() as i64;
            if first >= hour { hour } else { 0 }
        });
        let id = self.b.reserve_sequence(name, settings_for(rate, w, h, false), bin);
        self.seq_items.insert(seq_id.to_string(), id);
        let mut seq = empty_sequence(settings_for(rate, w, h, false));
        seq.start_timecode = start_frames;
        let origin = rate.tick_of(start_frames);
        let mut ordered: Vec<&TrackDoc> = tracks.clone();
        ordered.sort_by_key(|t| (t.kind == TrackKind::Audio, t.index));
        for t in &ordered {
            self.b.ensure_tracks(&mut seq, t.kind, t.index.saturating_add(1).min(1000));
            if !t.name.is_empty()
                && let Some(tr) = seq.tracks_mut(t.kind).get_mut(t.index)
            {
                tr.name = t.name.clone();
            }
        }
        let mut unsupported: HashMap<String, usize> = HashMap::new();
        for t in &ordered {
            self.build_track(doc, &mut seq, t, frame, origin, &mut unsupported);
        }
        let mut unsupported: Vec<_> = unsupported.into_iter().collect();
        unsupported.sort();
        for (what, n) in unsupported {
            self.report.warn(format!("{n} timeline item(s) of type {what} in \"{name}\" are not supported and were left as gaps"));
        }
        self.link(&mut seq);
        self.b.put_sequence(id, seq);
        Some(id)
    }

    /// The clips, transitions and fades of one Resolve track.
    fn build_track(&mut self, doc: &Doc, seq: &mut Sequence, t: &TrackDoc, frame: Frame, origin: Tick, unsupported: &mut HashMap<String, usize>) {
        let ti = t.index.min(999);
        let mut transitions = Vec::new();
        for it in &t.items {
            let (Some(start), Some(dur)) = (it.start.and_then(|s| frame.ticks(s)), it.duration.and_then(|d| frame.ticks(d))) else {
                self.report.warn(format!("\"{}\" has no valid position and was skipped", it.name));
                continue;
            };
            let span = Span { start: start - origin, dur };
            if dur <= Tick::ZERO {
                continue;
            }
            if it.graded {
                self.graded += 1;
            }
            match it.class.as_str() {
                "Sm2TiTransition" => transitions.push((it, span)),
                "Sm2TiVideoClip" | "Sm2TiAudioClip" => {
                    if let Some(clip) = self.timeline_clip(doc, it, t.kind, span, frame) {
                        self.put(seq, t.kind, ti, clip);
                    }
                }
                "Sm2TiGenerator" if t.kind == TrackKind::Video => {
                    let clip = self.generator(it, span, frame);
                    self.put(seq, t.kind, ti, clip);
                }
                other => {
                    let what = if it.pretty_type.is_empty() { other.trim_start_matches("Sm2Ti").to_string() } else { it.pretty_type.clone() };
                    *unsupported.entry(what).or_default() += 1;
                }
            }
        }
        for (it, span) in transitions {
            self.transition(seq, t.kind, ti, &it.name, span);
        }
        self.fades(seq, t, frame, origin);
    }

    /// Place a clip on its track, or on the next free one if Resolve's layout overlaps there.
    fn put(&mut self, seq: &mut Sequence, kind: TrackKind, index: usize, item: TrackItem) {
        match self.b.place(seq, kind, index, item) {
            None => self.report.warn(format!("Resolve {kind:?} track exceeds the {MAX_IMPORTED_TRACKS}-track import limit; clip was skipped")),
            Some(placed) if placed != index => self.report.info("overlapping clips were moved to the next free track"),
            Some(_) => {}
        }
    }

    fn media_clip(&mut self, it: &ItemDoc, kind: TrackKind, span: Span, frame: Frame) -> Option<TrackItem> {
        let item = match it.media_ref.as_ref().and_then(|r| self.pool_media.get(r)).copied() {
            Some(m) => m,
            None => {
                let path = it.path.as_deref()?;
                let spec = Self::media_spec(path, it.media_rate, it.media_seconds, frame.size);
                let root = self.root_bin();
                self.file_item(path, file_name(path), &spec, root)
            }
        };
        let source_in = frame.ticks(it.source_in).unwrap_or(Tick::ZERO).max(Tick::ZERO);
        let name = if it.name.is_empty() { file_name(it.path.as_deref().unwrap_or("Clip")).to_string() } else { it.name.clone() };
        let mut ti = self.b.clip(item, kind, &name, span.start, span.dur, source_in);
        if kind == TrackKind::Audio {
            let track = usize::try_from(it.media_track).unwrap_or(0).min(64);
            if track > 0 {
                ti.ext = Some(format!("{{\"drp_media_track\":{track}}}"));
            }
        } else {
            // Resolve scales every clip to fit the timeline (Input Scaling: Scale entire image to fit).
            ti.scale_to_frame = true;
        }
        self.apply_effects(&mut ti, &it.effects, kind, frame.size);
        Some(ti)
    }

    /// A video or audio clip of a timeline: media, a compound clip (a nested sequence), a
    /// multicam clip (its active angle) or a Fusion clip (a title, else a placeholder).
    fn timeline_clip(&mut self, doc: &Doc, it: &ItemDoc, kind: TrackKind, span: Span, frame: Frame) -> Option<TrackItem> {
        let pool = it.media_ref.as_deref().and_then(|r| doc.pool_item(r));
        if let Some(p) = pool
            && let Some(seq_id) = &p.sequence
        {
            if p.class == "Sm2MpMulticamClip" {
                return self.multicam(doc, it, seq_id, kind, span, frame);
            }
            let bin = self.bin_of(p.folder.as_ref());
            let nested = self.timeline(doc, seq_id, &p.name, bin, Some(frame.rate))?;
            let source_in = frame.ticks(it.source_in).unwrap_or(Tick::ZERO).max(Tick::ZERO);
            let name = if it.name.is_empty() { p.name.clone() } else { it.name.clone() };
            let mut ti = self.b.clip(nested, kind, &name, span.start, span.dur, source_in);
            if kind == TrackKind::Video {
                ti.scale_to_frame = true;
            }
            self.apply_effects(&mut ti, &it.effects, kind, frame.size);
            return Some(ti);
        }
        if let Some(ti) = self.media_clip(it, kind, span, frame) {
            return Some(ti);
        }
        if kind == TrackKind::Video {
            return Some(self.generator(it, span, frame));
        }
        self.report.warn(format!("audio clip \"{}\" has no media file and was skipped", it.name));
        None
    }

    /// A multicam clip becomes a clip of its active angle's media (Resolve names the angle in the
    /// clip's `FieldsBlob`; the angles are the tracks of the multicam's own timeline).
    fn multicam(&mut self, doc: &Doc, it: &ItemDoc, seq_id: &str, kind: TrackKind, span: Span, frame: Frame) -> Option<TrackItem> {
        let info = doc.sequences.get(seq_id).cloned().unwrap_or_default();
        let inner_fps = info.rate.map(rate_from_f64).unwrap_or(frame.rate).as_f64();
        let fps = frame.rate.as_f64();
        let inner_start = info.start_seconds.filter(|s| (0.0..MAX_SECONDS as f64).contains(s)).unwrap_or(0.0);
        let mut angles: Vec<&TrackDoc> = doc.tracks_of(seq_id).filter(|t| t.kind == kind).collect();
        angles.sort_by_key(|t| t.index);
        if angles.is_empty() {
            self.report.warn(format!("multicam clip \"{}\" has no angles and was skipped", it.name));
            return None;
        }
        let names = blob::strings(&it.fields);
        let by_name = angles.iter().position(|t| !t.name.is_empty() && names.contains(&t.name));
        let by_number = || {
            names.iter().find_map(|n| {
                let k = n.strip_prefix("Camera ").or_else(|| n.strip_prefix("Angle "))?;
                k.trim().parse::<usize>().ok()?.checked_sub(1).filter(|k| *k < angles.len())
            })
        };
        let angle = match by_name.or_else(by_number) {
            Some(a) => a,
            None => {
                self.report.warn("a multicam clip names no angle; the first angle was used");
                0
            }
        };
        let secs = |(f, frac): (i64, f64), fps: f64| (f as f64 + frac) / fps;
        let pos = inner_start + secs(it.source_in, fps);
        let clip_like = |i: &&ItemDoc| matches!(i.class.as_str(), "Sm2TiVideoClip" | "Sm2TiAudioClip");
        let inner = angles.get(angle)?.items.iter().filter(clip_like).find(|i| {
            let (Some(s), Some(d)) = (i.start, i.duration) else { return false };
            let s = secs(s, inner_fps);
            s <= pos + 1e-6 && pos < s + secs(d, inner_fps)
        });
        let Some(inner) = inner else {
            self.report.warn(format!("multicam clip \"{}\": the active angle has no clip there; left as a gap", it.name));
            return None;
        };
        let inner_start_of_clip = secs(inner.start.unwrap_or((0, 0.0)), inner_fps);
        // the source position in the angle's media, in this timeline's frames
        let f = ((secs(inner.source_in, inner_fps) + pos - inner_start_of_clip) * fps).max(0.0);
        let (mut whole, mut frac) = (f.floor(), f - f.floor());
        if frac > 0.9999 {
            (whole, frac) = (whole + 1.0, 0.0);
        }
        let mut flat = inner.clone();
        flat.source_in = (whole as i64, frac);
        flat.effects = it.effects.clone();
        self.report.info("multicam clips were flattened to their active angle");
        self.media_clip(&flat, kind, span, frame)
    }

    /// The item title clips of one frame size and rate show.
    fn title_source(&mut self, (w, h): (u32, u32), rate: FrameRate) -> ItemId {
        if let Some(id) = self.title_items.get(&(w, h, rate)) {
            return *id;
        }
        let bin = self.root_bin();
        let kind = ItemKind::Uncarried { what: TITLE_ITEM.into(), width: w, height: h, rate, duration: Tick::ZERO };
        let id = self.b.p.add_item("Title", Label::Rose, kind, bin);
        self.title_items.insert((w, h, rate), id);
        id
    }

    fn generator(&mut self, it: &ItemDoc, span: Span, frame: Frame) -> TrackItem {
        let (w, h) = frame.size;
        let rate = frame.rate;
        let name = if it.name.is_empty() { "Title".to_string() } else { it.name.clone() };
        if let Some(t) = blob::title_text(&it.effects).or_else(|| blob::fusion_title(&it.composition)) {
            let src = self.title_source(frame.size, rate);
            let mut ti = self.b.clip(src, TrackKind::Video, &name, span.start, span.dur, Tick::ZERO);
            let size = t.size.map(|s| s * f64::from(w)).unwrap_or(f64::from(h) / 10.0).clamp(1.0, 2000.0);
            let mut title = EffectInstance { effect: TITLE.into(), enabled: true, params: Default::default(), ext: None };
            title.params.insert("text".into(), Param::new(ParamValue::Text(t.text)));
            title.params.insert("position".into(), Param::new(ParamValue::Vec2(Vec2::new(f64::from(w) / 2.0, f64::from(h) / 2.0))));
            title.params.insert("size".into(), Param::new(ParamValue::Float(size)));
            if let Some(f) = t.font {
                title.params.insert("font".into(), Param::new(ParamValue::Text(f)));
            }
            if let Some(s) = t.style {
                title.params.insert("font_style".into(), Param::new(ParamValue::Text(s)));
            }
            if let Some(c) = t.color {
                title.params.insert("color".into(), Param::new(ParamValue::Color(c)));
            }
            ti.effects.push(title);
            self.apply_effects(&mut ti, &it.effects, TrackKind::Video, frame.size);
            self.report.info("titles were imported as text graphics with their text, font and colour; animation and layout were not");
            return ti;
        }
        let what = if it.class == "Sm2TiGenerator" { "generator" } else { "Fusion clip" };
        self.report.warn(format!("{what} \"{name}\" has no text that can be used and was imported as Transparent Video"));
        // one placeholder per name and frame: the same name in a timeline of another size or rate is another item
        let key = format!("drp-generator:{name}:{w}x{h}@{}/{}", rate.num, rate.den);
        let spec = MediaSpec { duration: None, video: Some((w, h, rate)), audio: None, start_tc: None, kind: None };
        let root = self.root_bin();
        let item = self.b.generator_media(&key, &name, Generator::TransparentVideo, &spec, root);
        self.b.clip(item, TrackKind::Video, &name, span.start, span.dur, Tick::ZERO)
    }

    fn apply_effects(&mut self, ti: &mut TrackItem, hex_text: &str, kind: TrackKind, (w, h): (u32, u32)) {
        if hex_text.trim().is_empty() {
            return;
        }
        let effects = blob::effect_params(hex_text);
        let set = |ti: &mut TrackItem, effect: &str, p: &str, v: ParamValue| {
            if let Some(e) = ti.effect_mut(effect) {
                e.params.insert(p.to_string(), Param::new(v));
            }
        };
        if kind == TrackKind::Video
            && let Some(t) = effects.get(&P::TRANSFORM)
        {
            let zx = t.get(&P::ZOOM_X).copied().filter(|z| z.is_finite() && *z > 0.0 && *z < 100.0);
            let zy = t.get(&P::ZOOM_Y).copied().filter(|z| z.is_finite() && *z > 0.0 && *z < 100.0);
            match (zx, zy) {
                (Some(x), Some(y)) if (x - y).abs() > 1e-9 => {
                    set(ti, fx::MOTION, "uniform_scale", ParamValue::Bool(false));
                    set(ti, fx::MOTION, "scale", ParamValue::Float(y * 100.0));
                    set(ti, fx::MOTION, "scale_width", ParamValue::Float(x * 100.0));
                }
                (Some(z), _) | (None, Some(z)) => set(ti, fx::MOTION, "scale", ParamValue::Float(z * 100.0)),
                (None, None) => {}
            }
            let px = t.get(&P::POSITION_X).copied().filter(|v| v.is_finite() && v.abs() < 100.0);
            let py = t.get(&P::POSITION_Y).copied().filter(|v| v.is_finite() && v.abs() < 100.0);
            if px.is_some() || py.is_some() {
                // Resolve: offsets from the centre in frame widths / heights, Y up.
                let (fw, fh) = (f64::from(w), f64::from(h));
                let pos = Vec2::new(fw / 2.0 + px.unwrap_or(0.0) * fw, fh / 2.0 - py.unwrap_or(0.0) * fh);
                set(ti, fx::MOTION, "position", ParamValue::Vec2(pos));
            }
            if let Some(r) = t.get(&P::ROTATION).copied().filter(|v| v.is_finite() && v.abs() < 1e6) {
                // Resolve turns counter-clockwise for positive angles; the motion effect clockwise.
                set(ti, fx::MOTION, "rotation", ParamValue::Float(-r));
            }
        }
        if kind == TrackKind::Audio
            && let Some(v) = effects.get(&P::AUDIO).and_then(|a| a.get(&P::AUDIO_VOLUME_DB)).copied().filter(|v| v.is_finite())
        {
            set(ti, fx::VOLUME, "level", ParamValue::Float(v.clamp(-287.5, 15.0)));
        }
    }

    fn transition(&mut self, seq: &mut Sequence, kind: TrackKind, ti: usize, name: &str, span: Span) {
        let (s, e) = (span.start, span.start + span.dur);
        let audio = kind == TrackKind::Audio;
        let catalog = self.b.catalog;
        let n = name.trim().to_ascii_lowercase().replace(" db", "db");
        let effect = match n.as_str() {
            "additive dissolve" | "smooth cut" => {
                self.report.info(format!("transition \"{name}\" was imported as Cross Dissolve"));
                transition_effect(catalog, "Cross Dissolve", audio, self.report)
            }
            "cross fade +3db" => transition_effect(catalog, "cross fade (+3db)", true, self.report),
            "cross fade 0db" | "cross fade -3db" => transition_effect(catalog, "cross fade (0db)", true, self.report),
            "dip to color dissolve" => transition_effect(catalog, "dip to color dissolve", audio, self.report),
            _ => transition_effect(catalog, name, audio, self.report),
        };
        let Some(track) = seq.tracks_mut(kind).get_mut(ti) else { return };
        let mut from = track.items.iter().filter(|i| i.end() >= s && i.end() <= e).max_by_key(|i| i.end()).map(|i| (i.id, i.end()));
        let mut to = track.items.iter().filter(|i| i.start >= s && i.start <= e).min_by_key(|i| i.start).map(|i| (i.id, i.start));
        if let (Some((_, fe)), Some((_, ts))) = (from, to)
            && fe != ts
        {
            // Two edits inside one transition: keep the side nearer its centre.
            let mid = s + Tick((e - s).0 / 2);
            if (fe - mid).0.abs() <= (ts - mid).0.abs() { to = None } else { from = None }
        }
        let cut = match (from, to) {
            (Some((_, c)), _) | (None, Some((_, c))) => c,
            (None, None) => {
                self.report.warn(format!("transition \"{name}\" has no adjacent clip and was skipped"));
                return;
            }
        };
        let align = if cut == s {
            TransitionAlign::StartAtCut
        } else if cut == e {
            TransitionAlign::EndAtCut
        } else {
            TransitionAlign::CenterAtCut
        };
        let id = TransitionId(self.b.alloc());
        let Some(track) = seq.tracks_mut(kind).get_mut(ti) else { return };
        track.transitions.push(Transition {
            id,
            effect,
            start: s,
            duration: span.dur,
            from: from.map(|f| f.0),
            to: to.map(|t| t.0),
            align,
            reverse: false,
            ext: None,
        });
        track.sort();
    }

    /// Fade handles become transitions from or to nothing at the clip's edges (unless a
    /// transition is already there).
    fn fades(&mut self, seq: &mut Sequence, t: &TrackDoc, frame: Frame, origin: Tick) {
        let kind = t.kind;
        let ti = t.index.min(999);
        let (effect_id, fade_in, fade_out, name) = match kind {
            TrackKind::Video => (P::VIDEO_FADE, P::VIDEO_FADE_IN, P::VIDEO_FADE_OUT, "Cross Dissolve"),
            TrackKind::Audio => (P::AUDIO, P::AUDIO_FADE_IN, P::AUDIO_FADE_OUT, "cross fade (+3db)"),
        };
        let rate = seq.settings.frame_rate;
        let mut wanted: Vec<(Tick, Tick, bool)> = Vec::new();
        for it in &t.items {
            if it.effects.trim().is_empty() {
                continue;
            }
            let effects = blob::effect_params(&it.effects);
            let Some(f) = effects.get(&effect_id) else { continue };
            let (Some(start), Some(dur)) = (it.start.and_then(|s| frame.ticks(s)), it.duration.and_then(|d| frame.ticks(d))) else { continue };
            // as in the clip loop: an item without length is skipped, and so are its fades
            if dur <= Tick::ZERO {
                continue;
            }
            let start = start - origin;
            let frames = |id| f.get(&id).copied().filter(|v| v.is_finite() && *v >= 0.5 && *v < 1e6).map(|v| rate.tick_of(v.round() as i64).min(dur));
            if let Some(d) = frames(fade_in) {
                wanted.push((start, d, true));
            }
            if let Some(d) = frames(fade_out) {
                wanted.push((start + dur, d, false));
            }
        }
        for (edge, d, is_in) in wanted {
            let effect = transition_effect(self.b.catalog, name, kind == TrackKind::Audio, self.report);
            let id = TransitionId(self.b.alloc());
            let Some(track) = seq.tracks_mut(kind).get_mut(ti) else { return };
            let (s, clip): (Tick, Option<ClipId>) = if is_in {
                (edge, track.items.iter().find(|i| i.start == edge).map(|i| i.id))
            } else {
                (edge - d, track.items.iter().find(|i| i.end() == edge).map(|i| i.id))
            };
            let Some(clip) = clip else { continue };
            if track.transitions.iter().any(|x| x.start < s + d && s < x.end()) {
                continue;
            }
            let (from, to, align) =
                if is_in { (None, Some(clip), TransitionAlign::StartAtCut) } else { (Some(clip), None, TransitionAlign::EndAtCut) };
            track.transitions.push(Transition { id, effect, start: s, duration: d, from, to, align, reverse: false, ext: None });
            track.sort();
        }
    }

    /// Link the video and audio clips of one take: same media, position, length and source in.
    fn link(&mut self, seq: &mut Sequence) {
        let key = |i: &TrackItem| (i.item, i.start, i.duration, i.source_in);
        let videos: HashSet<_> = seq.video_tracks.iter().flat_map(|t| &t.items).map(key).collect();
        let mut groups: HashMap<(ItemId, Tick, Tick, Tick), u64> = HashMap::new();
        for t in &seq.audio_tracks {
            for i in &t.items {
                if videos.contains(&key(i)) && !groups.contains_key(&key(i)) {
                    groups.insert(key(i), self.b.link_id());
                }
            }
        }
        for t in seq.video_tracks.iter_mut().chain(seq.audio_tracks.iter_mut()) {
            for i in &mut t.items {
                if let Some(g) = groups.get(&key(i)) {
                    i.link = Some(*g);
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
