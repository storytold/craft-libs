//! A [`Document`] onto craft-timeline's shared [`Project`](craft_timeline::interchange::Project),
//! the model its other interchange readers fill, so an app maps a Premiere project through the
//! path it already has for those formats.
//!
//! The mapping carries what the file states and leaves app policy to the app: no effect ranges or
//! clamping, no media probing or search on disk, no choice of which sequence to open. What the
//! shared model has no place for is reported, or kept under the `"prproj"` key of an `ext` field
//! (listed in `docs/prproj-format.md`).
//!
//! Ported from FilmCraft's Premiere import (storytold/filmcraft#4504, building on #2312).

use std::collections::{HashMap, HashSet};

use craft_timeline::build::{Builder, Imported, MediaSpec, gain_to_db, kind_from_ext, set_param, settings_for, transition_effect};
use craft_timeline::fx;
use craft_timeline::interchange::{
    Bin, BinEntry, BinId, ClipId, EffectKind, Ext, Generator, ImportOptions, Interpolation, ItemId, ItemKind, Keyframe as TlKeyframe, Label,
    Marker as TlMarker, MarkerId, MarkerKind as TlMarkerKind, MediaKind, Param as TlParam, ParamValue, Sequence as TlSequence, SequenceSettings,
    Track, TrackItem, TrackKind, Transition, TransitionAlign, TransitionId, Vec2,
};
use craft_timeline::path::file_name;
use craft_timeline::report::Report;
use craft_timeline::time::{FrameRate, Tick, TimeRange};

use crate::read::{Document, Item, Marker, MarkerKind, Param, ProjectEntry, Sequence, SourceTransition, SyntheticMedia, Value, level_db, read};
use crate::{Error, Result};

/// The key under which `ext` fields hold what the shared model has no place for.
const EXT_KEY: &str = "prproj";
/// The name a project gets when the options name none and it has no sequence.
const DEFAULT_NAME: &str = "Premiere project";
/// What adjustment layers and graphics are called in [`ItemKind::Uncarried`] and its reports.
const ADJUSTMENT_LAYER: &str = "Adjustment Layer";
const GRAPHIC: &str = "Graphic";

/// [`read`] a project and map it onto a shared interchange project.
///
/// `opts.base_dir` is the project's folder (relative media paths resolve against it),
/// `opts.name` the project's name (else its first top-level sequence's), and `opts.catalog` the
/// app's effects and generators. `opts.namespace` is not used.
pub fn import(bytes: &[u8], opts: &ImportOptions<'_>, report: &mut Report) -> Result<Imported> {
    import_with_report_limit(bytes, opts, report, None)
}

/// [`import`] with an optional limit on distinct report messages from the mapping.
pub fn import_with_report_limit(bytes: &[u8], opts: &ImportOptions<'_>, report: &mut Report, limit: Option<usize>) -> Result<Imported> {
    let document = read(bytes, opts.base_dir, report)?;
    map(&document, opts, report, limit)
}

/// Map a document [`read`] already returned. An app that wants what the shared model cannot hold
/// (caption tracks, the media path fallbacks) reads the document first, keeps it, and imports it
/// with this.
pub fn import_document(document: &Document, opts: &ImportOptions<'_>, report: &mut Report) -> Result<Imported> {
    map(document, opts, report, None)
}

fn map(document: &Document, opts: &ImportOptions<'_>, report: &mut Report, limit: Option<usize>) -> Result<Imported> {
    let top = top_level(document);
    let name = opts.name.map(str::to_string).or_else(|| top.first().map(|s| s.name.clone())).unwrap_or_else(|| DEFAULT_NAME.to_string());
    // A media path may have several panel masters. Preserve video if any of them has it.
    let mut video_media: HashMap<&str, bool> = HashMap::new();
    for entry in &document.items {
        if let Some(path) = entry.media_path.as_deref() {
            *video_media.entry(path).or_insert(false) |= entry.video;
        }
    }
    let mut imp = Imp {
        b: Builder::new(&name, opts.catalog),
        document,
        report: &mut *report,
        limit,
        sequences: HashMap::new(),
        placed: HashSet::new(),
        filed: HashMap::new(),
        video_media,
        missing_effects: HashSet::new(),
    };
    imp.reserve_sequences();
    for s in &document.sequences {
        imp.sequence(s);
    }
    imp.label_sequences();
    imp.panel();
    imp.file_bins();
    imp.b.top = top.iter().filter_map(|s| imp.sequences.get(s.object_uid.as_str()).copied()).collect();
    if imp.b.p.items.is_empty() && imp.b.p.root.children.is_empty() {
        return Err(Error::Empty);
    }
    let mut imported = imp.b.finish();
    imported.bound_with_report_limit(report, limit);
    Ok(imported)
}

/// The sequences no clip of another sequence plays, in document order; every sequence when each
/// is nested somewhere.
fn top_level(document: &Document) -> Vec<&Sequence> {
    let nested: HashSet<&str> = document
        .sequences
        .iter()
        .flat_map(|s| s.tracks.iter().flat_map(|t| &t.items).filter_map(|i| i.nested_sequence.as_deref()).filter(move |uid| *uid != s.object_uid))
        .collect();
    let top: Vec<&Sequence> = document.sequences.iter().filter(|s| !nested.contains(s.object_uid.as_str())).collect();
    if top.is_empty() { document.sequences.iter().collect() } else { top }
}

/// The clips of one source track: each with the track it landed on (none until a spill track
/// takes it, or when the track limit refused it), in the source track's order.
type Landed<'d> = (TrackKind, Vec<(Option<usize>, ClipId, &'d Item)>);

/// A clip that overlapped another on its own track, waiting for a spill track.
struct Spill {
    kind: TrackKind,
    /// The source track's (enabled, locked).
    state: (bool, bool),
    /// The source track's index.
    from: usize,
    clip: TrackItem,
    /// Where its landing is recorded: the source track's entry and the clip's slot in it.
    at: (usize, usize),
}

/// Whether a clip overlaps any item already on a track.
fn overlaps(track: &Track, clip: &TrackItem) -> bool {
    track.items.iter().any(|o| o.start < clip.end() && clip.start < o.end())
}

struct Imp<'d, 'c, 'r> {
    b: Builder<'c>,
    document: &'d Document,
    report: &'r mut Report,
    limit: Option<usize>,
    /// Sequence ObjectUID → its item.
    sequences: HashMap<&'d str, ItemId>,
    /// Items the project panel has listed: a later listing leaves them where they are.
    placed: HashSet<ItemId>,
    /// Item → the index in `Document::bins` of the bin the panel first lists it in. Items are
    /// made at the root and filed in one pass at the end ([`Imp::file_bins`]).
    filed: HashMap<ItemId, usize>,
    /// Media path → whether the panel says its master clip is video.
    video_media: HashMap<&'d str, bool>,
    /// Effects found missing from the catalog (each said once).
    missing_effects: HashSet<&'static str>,
}

impl<'d> Imp<'d, '_, '_> {
    fn warn(&mut self, message: impl Into<String>) {
        self.report.warn_limited(self.limit, message);
    }
    fn info(&mut self, message: impl Into<String>) {
        self.report.info_limited(self.limit, message);
    }

    /// Build the panel's bin tree in one pass, with each listed item in the bin that lists it
    /// first, in the order the items were made; child bins come before items. A parent that is
    /// not an earlier bin means the root. Filing item by item would search the tree each time.
    fn file_bins(&mut self) {
        let document = self.document;
        let n = document.bins.len();
        if n == 0 {
            return;
        }
        let ids: Vec<BinId> = (0..n).map(|_| BinId(self.b.alloc())).collect();
        let parent = |i: usize| document.bins[i].parent.filter(|p| *p < i);
        let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut top: Vec<usize> = Vec::new();
        for i in 0..n {
            match parent(i) {
                Some(p) => kids[p].push(i),
                None => top.push(i),
            }
        }
        let mut items: Vec<Vec<BinEntry>> = vec![Vec::new(); n];
        let mut root: Vec<BinEntry> = Vec::new();
        for entry in std::mem::take(&mut self.b.p.root.children) {
            match &entry {
                BinEntry::Item(id) if let Some(&i) = self.filed.get(id).filter(|i| **i < n) => items[i].push(entry),
                _ => root.push(entry),
            }
        }
        let mut built: Vec<Option<Bin>> = vec![None; n];
        for i in (0..n).rev() {
            let mut children: Vec<BinEntry> = kids[i].iter().filter_map(|&k| built[k].take().map(BinEntry::Bin)).collect();
            children.append(&mut items[i]);
            built[i] = Some(Bin { id: ids[i], name: document.bins[i].name.clone(), children });
        }
        let mut children: Vec<BinEntry> = top.iter().filter_map(|&i| built[i].take().map(BinEntry::Bin)).collect();
        children.append(&mut root);
        self.b.p.root.children = children;
    }

    /// One empty sequence item per sequence, in the bin its panel item names, so nested clips
    /// can refer to sequences not yet filled.
    fn reserve_sequences(&mut self) {
        let document: &'d Document = self.document;
        let mut listed: HashMap<&str, &ProjectEntry> = HashMap::new();
        for e in &document.items {
            if let Some(uid) = e.nested_sequence.as_deref() {
                listed.entry(uid).or_insert(e);
            }
        }
        for s in &document.sequences {
            let rate = s.frame_rate.unwrap_or_else(|| {
                self.report.warn_limited(self.limit, format!("sequence \"{}\" states no frame rate; {} fps was used", s.name, FrameRate::default()));
                FrameRate::default()
            });
            let mut settings = settings_for(rate, s.width, s.height, false);
            match s.sample_rate {
                Some(rate) => settings.sample_rate = rate,
                None => self
                    .report
                    .warn_limited(self.limit, format!("sequence \"{}\" states no audio sample rate; {} Hz was used", s.name, settings.sample_rate)),
            }
            let id = self.b.reserve_sequence(&s.name, settings, None);
            if let Some(entry) = listed.get(s.object_uid.as_str()) {
                self.placed.insert(id);
                if let Some(bin) = entry.bin {
                    self.filed.insert(id, bin);
                }
            }
            if s.work_out > Tick::ZERO
                && let Some(item) = self.b.p.item_mut(id)
            {
                item.ext = ext(serde_json::json!({ "work_out": s.work_out.0 }));
            }
            self.sequences.insert(&s.object_uid, id);
        }
    }

    /// Give each sequence the colour label of its first panel listing. This runs after every
    /// sequence is built: a clip without a label of its own copies the label its item has when
    /// the clip is built, and a clip that plays a sequence keeps the importer's default, as one
    /// that plays media does.
    fn label_sequences(&mut self) {
        let document: &'d Document = self.document;
        let mut listed: HashSet<&str> = HashSet::new();
        for entry in &document.items {
            let Some(uid) = entry.nested_sequence.as_deref() else { continue };
            if !listed.insert(uid) {
                continue;
            }
            if let Some(label) = label_of(entry.color_label)
                && let Some(&id) = self.sequences.get(uid)
                && let Some(item) = self.b.p.item_mut(id)
            {
                item.label = label;
            }
        }
    }

    fn settings(&self, s: &Sequence) -> SequenceSettings {
        self.sequences.get(s.object_uid.as_str()).and_then(|id| self.b.p.sequence(*id)).map(|q| q.settings.clone()).unwrap_or_default()
    }

    fn sequence(&mut self, s: &'d Sequence) {
        let Some(&id) = self.sequences.get(s.object_uid.as_str()) else { return };
        let settings = self.settings(s);
        let mut seq = TlSequence::new(settings.clone());
        seq.markers = self.markers(&s.markers);
        let mut links: HashMap<&str, u64> = HashMap::new();
        let mut spills: Vec<Spill> = Vec::new();
        let mut landed: Vec<Landed<'d>> = Vec::new();
        for track in &s.tracks {
            let kind = match track.kind.as_str() {
                "video" => TrackKind::Video,
                "audio" => TrackKind::Audio,
                "caption" => {
                    self.info(format!(
                        "caption track {} of sequence \"{}\" ({} captions) is not carried; read it from the document",
                        track.index.saturating_add(1),
                        s.name,
                        track.items.len()
                    ));
                    continue;
                }
                other => {
                    self.warn(format!("track kind \"{other}\" in sequence \"{}\" is not supported; skipped", s.name));
                    continue;
                }
            };
            if !self.b.ensure_tracks(&mut seq, kind, track.index.saturating_add(1)) {
                self.warn(format!("sequence \"{}\" has more tracks than are supported; track {} skipped", s.name, track.index.saturating_add(1)));
                continue;
            }
            let t = &mut seq.tracks_mut(kind)[track.index];
            if let Some(name) = &track.name {
                t.name.clone_from(name);
            }
            t.locked = track.locked;
            t.enabled = !track.muted;
            let state = (t.enabled, t.locked);
            let source = landed.len();
            let mut on_track: Vec<(Option<usize>, ClipId, &'d Item)> = Vec::new();
            let mut sorted_preferred_transitions = false;
            for item in &track.items {
                let Some(clip) = self.clip(&settings, kind, item, &mut links) else { continue };
                let clip_id = clip.id;
                // The preferred track already exists. Its items are sorted and nonoverlapping,
                // so a clip after the last item can be appended without a scan or an item sort.
                let preferred = &mut seq.tracks_mut(kind)[track.index];
                if preferred.items.last().is_none_or(|last| last.end() <= clip.start) {
                    if !sorted_preferred_transitions {
                        // The insert branch below sorts the track's transitions too; sort them here
                        // as well so both branches leave the same order. No transitions are added
                        // while placing this source track's clips.
                        preferred.transitions.sort_by_key(|transition| transition.start);
                        sorted_preferred_transitions = true;
                    }
                    preferred.items.push(clip);
                    on_track.push((Some(track.index), clip_id, item));
                } else if !overlaps(preferred, &clip) {
                    preferred.items.push(clip);
                    preferred.sort();
                    on_track.push((Some(track.index), clip_id, item));
                } else {
                    // Placed once every declared track exists, so no declared track's state reaches it.
                    spills.push(Spill { kind, state, from: track.index, clip, at: (source, on_track.len()) });
                    on_track.push((None, clip_id, item));
                }
            }
            landed.push((kind, on_track));
        }
        self.spill(s, &mut seq, spills, &mut landed);
        for (kind, on_track) in landed {
            let mut shared: HashMap<String, (usize, TransitionId)> = HashMap::new();
            for (i, clip_id, item) in on_track {
                let Some(i) = i else { continue };
                for t in &item.transitions {
                    self.transition(&mut seq, kind, (i, clip_id, item), t, &mut shared);
                }
            }
        }
        for kind in [TrackKind::Video, TrackKind::Audio] {
            self.b.ensure_tracks(&mut seq, kind, 1);
        }
        self.b.put_sequence(id, seq);
    }

    /// Place the clips that overlapped a clip on their own track. They go on spill tracks above
    /// every declared track of their kind, each spill track holding clips from tracks with the same
    /// mute and lock state, so a moved clip keeps its track's state and no declared track's state
    /// is applied to it.
    fn spill(&mut self, s: &Sequence, seq: &mut TlSequence, spills: Vec<Spill>, landed: &mut [Landed<'d>]) {
        let declared = [seq.tracks(TrackKind::Video).len(), seq.tracks(TrackKind::Audio).len()];
        for Spill { kind, state, from, clip, at: (source, slot) } in spills {
            let mut i = declared[usize::from(kind == TrackKind::Audio)];
            let placed = loop {
                if let Some(t) = seq.tracks_mut(kind).get_mut(i) {
                    if (t.enabled, t.locked) == state && !overlaps(t, &clip) {
                        t.items.push(clip);
                        t.sort();
                        break Some(i);
                    }
                    i += 1;
                    continue;
                }
                if !self.b.ensure_tracks(seq, kind, i + 1) {
                    break None;
                }
                let t = &mut seq.tracks_mut(kind)[i];
                (t.enabled, t.locked) = state;
                t.items.push(clip);
                break Some(i);
            };
            let Some(entry) = landed.get_mut(source).and_then(|(_, on_track)| on_track.get_mut(slot)) else { continue };
            let label = &entry.2.label;
            match placed {
                Some(i) => {
                    self.warn(format!(
                        "clip \"{label}\" in sequence \"{}\" overlaps another clip on track {}; moved to track {}",
                        s.name,
                        from.saturating_add(1),
                        i + 1
                    ));
                    entry.0 = Some(i);
                }
                None => self.warn(format!("clip \"{label}\" in sequence \"{}\" could not be placed under the track limit; skipped", s.name)),
            }
        }
    }

    /// A clip, or none when its source cannot be found.
    fn clip(&mut self, settings: &SequenceSettings, kind: TrackKind, item: &'d Item, links: &mut HashMap<&'d str, u64>) -> Option<TrackItem> {
        let duration = item.end - item.start;
        if duration <= Tick::ZERO {
            self.warn(format!("clip \"{}\" has no length; skipped", item.label));
            return None;
        }
        let source = self.source(settings, kind, item)?;
        let mut c = self.b.clip(source, kind, &item.label, item.start, duration, item.source_in);
        // The clip's own label, else the item's it was built with.
        if let Some(label) = label_of(item.color_label) {
            c.label = label;
        }
        c.speed = item.speed;
        self.cover(source, c.source_out());
        c.enabled = !item.disabled;
        if let Some(link) = item.link.as_deref() {
            let b = &mut self.b;
            c.link = Some(*links.entry(link).or_insert_with(|| b.link_id()));
        }
        if let Some(text) = &item.text {
            c.ext = ext(serde_json::json!({ "text": text }));
        }
        self.media_markers(source, &item.media_markers);
        self.motion(&mut c, item, settings);
        self.audio(&mut c, item);
        let first = c.effects.len();
        self.lumetri(&mut c, item);
        self.video_effects(&mut c, item, first);
        Some(c)
    }

    /// The item a clip plays: a sequence, an adjustment layer, a graphic, generated media or a
    /// file (offline when the document has no path for it).
    fn source(&mut self, settings: &SequenceSettings, kind: TrackKind, item: &Item) -> Option<ItemId> {
        if let Some(uid) = &item.nested_sequence {
            let found = self.sequences.get(uid.as_str()).copied();
            if found.is_none() {
                self.warn(format!("clip \"{}\" plays a sequence that is not in the project; skipped", item.label));
            }
            return found;
        }
        if let Some(master) = &item.adjustment_layer {
            return Some(self.adjustment_layer(master, &item.label, settings, item.source_out));
        }
        if item.graphic || item.text.is_some() {
            self.info("graphic clips are carried as placeholders; their layers are not imported");
            let duration = item.source_out.max(Tick(1));
            let uncarried = ItemKind::Uncarried {
                what: GRAPHIC.to_string(),
                width: settings.width,
                height: settings.height,
                rate: settings.frame_rate,
                duration,
            };
            return Some(self.b.p.add_item(&item.label, Label::Lavender, uncarried, None));
        }
        if let Some(synthetic) = &item.synthetic {
            return Some(self.generator(synthetic, &item.label, settings, Tick::ZERO));
        }
        if let Some(path) = &item.media_path {
            return Some(self.file(path, &item.label));
        }
        self.warn(format!("clip \"{}\" has no media path; imported offline", item.label));
        // One offline item per linked clip (its picture and sound share one source), else per clip.
        let key = match &item.link {
            Some(link) => format!("prproj-offline-link:{link}"),
            None => format!("prproj-offline:{}", item.object_id),
        };
        let spec = MediaSpec { kind: Some(if kind == TrackKind::Audio { MediaKind::AudioOnly } else { MediaKind::Movie }), ..MediaSpec::default() };
        let id = self.b.file_media(&key, &item.label, &item.label, &spec, None);
        if let Some(m) = self.b.p.item_mut(id).and_then(|i| i.as_media_mut()) {
            m.offline = true;
        }
        Some(id)
    }

    /// File media, one item per resolved path. Its kind comes from the file's extension, and a
    /// movie-like extension the panel says has no video is audio.
    fn file(&mut self, path: &str, fallback_name: &str) -> ItemId {
        let mut kind = kind_from_ext(path);
        if kind == MediaKind::Movie && self.video_media.get(path) == Some(&false) {
            kind = MediaKind::AudioOnly;
        }
        let name = match file_name(path) {
            "" => fallback_name,
            n => n,
        };
        let spec = MediaSpec { kind: Some(kind), ..MediaSpec::default() };
        self.b.file_media(&format!("prproj-file:{path}"), name, path, &spec, None)
    }

    /// Generated media, one item per `Media` object, at the sequence's frame.
    fn generator(&mut self, synthetic: &SyntheticMedia, name: &str, settings: &SequenceSettings, duration: Tick) -> ItemId {
        let key = format!("prproj-gen:{}:{}", synthetic.code, synthetic.media);
        let id = match self.b.find_media(&key) {
            Some(id) => id,
            None => {
                let (generator, sound) = match synthetic.code.as_str() {
                    "BLAK" => (Generator::BlackVideo, false),
                    "COLR" => {
                        self.warn(format!("colour matte \"{name}\": its colour is not read; imported black"));
                        (Generator::ColorMatte { color: [0.0, 0.0, 0.0, 1.0] }, false)
                    }
                    "TRNV" => (Generator::TransparentVideo, false),
                    "LEAD" => (Generator::CountingLeader, true),
                    "BARS" => (Generator::BarsAndTone, true),
                    code => match self.b.catalog.generator_by_name(code) {
                        Some(g) => (g, false),
                        None => {
                            self.warn(format!("generated media \"{name}\" ({code}) is not supported; imported as black video"));
                            (Generator::BlackVideo, false)
                        }
                    },
                };
                let spec = MediaSpec {
                    video: Some((settings.width, settings.height, settings.frame_rate)),
                    audio: sound.then_some((settings.sample_rate, 2)),
                    ..MediaSpec::default()
                };
                self.b.generator_media(&key, name, generator, &spec, None)
            }
        };
        if let Some(m) = self.b.p.item_mut(id).and_then(|i| i.as_media_mut())
            && m.info.duration < duration
        {
            m.info.duration = duration;
        }
        id
    }

    /// An adjustment layer, one item per master clip, long enough for every use.
    fn adjustment_layer(&mut self, master: &str, name: &str, settings: &SequenceSettings, needed: Tick) -> ItemId {
        let key = format!("prproj-adjustment:{master}");
        let needed = needed.max(Tick(1));
        let id = match self.b.find_media(&key) {
            Some(id) => id,
            None => {
                let uncarried = ItemKind::Uncarried {
                    what: ADJUSTMENT_LAYER.to_string(),
                    width: settings.width,
                    height: settings.height,
                    rate: settings.frame_rate,
                    duration: needed,
                };
                let id = self.b.p.add_item(name, Label::Lavender, uncarried, None);
                self.b.register_media(&key, id);
                id
            }
        };
        self.cover(id, needed);
        id
    }

    /// Grow an adjustment layer or graphic to cover a use ending at source tick `end`
    /// (`Builder::finish` grows media items only).
    fn cover(&mut self, id: ItemId, end: Tick) {
        if let Some(item) = self.b.p.item_mut(id)
            && let ItemKind::Uncarried { duration, .. } = &mut item.kind
            && *duration < end
        {
            *duration = end;
        }
    }

    /// A master clip's markers on its media item, unless it has some already.
    fn media_markers(&mut self, item: ItemId, markers: &[Marker]) {
        if markers.is_empty() || self.b.p.item(item).and_then(|i| i.as_media()).is_none_or(|m| !m.markers.is_empty()) {
            return;
        }
        let markers = self.markers(markers);
        if let Some(m) = self.b.p.item_mut(item).and_then(|i| i.as_media_mut()) {
            m.markers = markers;
        }
    }

    fn markers(&mut self, markers: &[Marker]) -> Vec<TlMarker> {
        let mut out: Vec<TlMarker> = markers
            .iter()
            .map(|m| TlMarker {
                id: MarkerId(self.b.alloc()),
                start: m.start,
                duration: m.duration,
                name: m.name.clone(),
                comment: m.comment.clone(),
                kind: match m.kind {
                    MarkerKind::Comment => TlMarkerKind::Comment,
                    MarkerKind::Chapter => TlMarkerKind::Chapter,
                    MarkerKind::Segmentation => TlMarkerKind::Segmentation,
                    MarkerKind::WebLink => TlMarkerKind::WebLink,
                    MarkerKind::FlashCue => TlMarkerKind::FlashCue,
                },
                // The shared model's colours are the sixteen labels; which label a colour is
                // nearest to is the app's choice, so the exact colour goes in `ext`.
                color: Label::Green,
                url: m.url.clone(),
                author: String::new(),
                ext: m.color.and_then(|[r, g, b]| ext(serde_json::json!({ "color": format!("#{r:02x}{g:02x}{b:02x}") }))),
            })
            .collect();
        out.sort_by_key(|m| m.start);
        out
    }

    /// Motion's Position (normalised to the frame, as pixels from its top left), Scale (percent)
    /// and Rotation (degrees), where animated or away from the default.
    fn motion(&mut self, c: &mut TrackItem, item: &Item, settings: &SequenceSettings) {
        let (w, h) = (settings.width, settings.height);
        for (key, raw) in &item.motion {
            if item.motion_keys.contains_key(key) {
                continue;
            }
            let parsed = match key.as_str() {
                "Position" => raw
                    .split_once(':')
                    .and_then(|(x, y)| Some((number(x)?, number(y)?)))
                    .map(|(x, y)| ((x, y) != (0.5, 0.5)).then(|| ("position", ParamValue::Vec2(Vec2::new(x * f64::from(w), y * f64::from(h)))))),
                "Scale" => number(raw).filter(|v| (0.0..=10_000.0).contains(v)).map(|v| (v != 100.0).then_some(("scale", ParamValue::Float(v)))),
                "Rotation" => number(raw).filter(|v| v.abs() <= 1_000_000.0).map(|v| (v != 0.0).then_some(("rotation", ParamValue::Float(v)))),
                _ => continue,
            };
            match parsed {
                Some(Some((param, value))) => self.set(c, fx::MOTION, param, TlParam::new(value)),
                Some(None) => {}
                None => self.warn(format!("clip \"{}\": Motion {key} value \"{raw}\" is not usable; ignored", item.label)),
            }
        }
        for (key, p) in &item.motion_keys {
            let (param, p) = match key.as_str() {
                "Position" => ("position", p.clone().in_pixels(w, h)),
                "Scale" => ("scale", p.clone()),
                "Rotation" => ("rotation", p.clone()),
                _ => continue,
            };
            self.set(c, fx::MOTION, param, param_of(&p, value_of));
        }
    }

    /// Set an intrinsic control, saying once per effect when the catalog lacks it.
    fn set(&mut self, c: &mut TrackItem, effect: &'static str, param: &str, value: TlParam) {
        if c.effect(effect).is_none() && self.b.catalog.effect(effect).is_none() {
            if self.missing_effects.insert(effect) {
                self.warn(format!("effect \"{effect}\" is not among the application's effects; its settings were not imported"));
            }
            return;
        }
        set_param(self.b.catalog, c, effect, param, value);
    }

    /// Volume level and channel levels, in dB.
    fn audio(&mut self, c: &mut TrackItem, item: &Item) {
        for (key, p) in &item.audio {
            let (effect, param) = match key.as_str() {
                "volume.level" => (fx::VOLUME, "level"),
                "channel_volume.left" => (fx::CHANNEL_VOLUME, "left"),
                "channel_volume.right" => (fx::CHANNEL_VOLUME, "right"),
                _ => continue,
            };
            self.set(c, effect, param, param_of(p, |v| ParamValue::Float(v.as_f64().map_or(silence(), db))));
        }
    }

    /// Lumetri components as the catalog's Lumetri effect, controls matched by id.
    fn lumetri(&mut self, c: &mut TrackItem, item: &Item) {
        if item.color.is_empty() {
            return;
        }
        let catalog = self.b.catalog;
        let def =
            catalog.effect_by_name("Lumetri Color").or_else(|| catalog.effect("lumetri")).filter(|d| !d.intrinsic && d.kind == EffectKind::Video);
        let Some(def) = def else {
            if self.missing_effects.insert("Lumetri Color") {
                self.warn("Lumetri Color is not among the application's effects; its settings were not imported");
            }
            return;
        };
        for component in &item.color {
            let mut instance = def.instance();
            instance.enabled = component.enabled;
            for (name, p) in &component.params {
                let Some(pd) = def.param(name) else {
                    self.warn(format!("Lumetri Color control {name} is not in the application's effect; skipped"));
                    continue;
                };
                let param = match pd.default {
                    ParamValue::Float(_) => param_of(p, |v| match v {
                        Value::Bool(b) => ParamValue::Float(if b { 1.0 } else { 0.0 }),
                        v => value_of(v),
                    }),
                    ParamValue::Bool(_) => param_of(p, |v| match v {
                        Value::Float(f) => ParamValue::Bool(f != 0.0),
                        v => value_of(v),
                    }),
                    _ => {
                        self.warn(format!("Lumetri Color control {name} has a type the document does not store; skipped"));
                        continue;
                    }
                };
                instance.params.insert(pd.id.clone(), param);
            }
            c.effects.push(instance);
        }
    }

    /// The standard effects as the catalog's, in chain order among the Lumetri components, which
    /// start at `first` when the catalog has their effect.
    fn video_effects(&mut self, c: &mut TrackItem, item: &Item, first: usize) {
        let colors = c.effects.len().saturating_sub(first);
        let mut added = 0;
        for component in &item.video_effects {
            let Some(def) = self.b.catalog.effect(&component.effect).filter(|d| !d.intrinsic && d.kind == EffectKind::Video) else {
                self.warn(format!("{} is not among the application's effects; its settings were not imported", component.effect));
                continue;
            };
            let mut instance = def.instance();
            instance.enabled = component.enabled;
            for (name, p) in &component.params {
                let Some(pd) = def.param(name) else {
                    self.warn(format!("{} control {name} is not in the application's effect; skipped", component.effect));
                    continue;
                };
                let param = param_of(p, |v| match (&pd.default, v) {
                    // The reader bounds a popup's place to its options.
                    (ParamValue::Choice(_), Value::Float(f)) => ParamValue::Choice(f as u32),
                    (_, v) => value_of(v),
                });
                if std::mem::discriminant(&param.value) != std::mem::discriminant(&pd.default) {
                    self.warn(format!("{} control {name} has another type in the application's effect; skipped", component.effect));
                    continue;
                }
                instance.params.insert(pd.id.clone(), param);
            }
            c.effects.insert(first + component.after_color.min(colors) + added, instance);
            added += 1;
        }
    }

    /// A head or tail transition of a clip on track `track`. Both clips of a cut name the same
    /// transition, which is added once, joining them.
    fn transition(
        &mut self,
        seq: &mut TlSequence,
        kind: TrackKind,
        (track, clip, item): (usize, ClipId, &Item),
        t: &SourceTransition,
        shared: &mut HashMap<String, (usize, TransitionId)>,
    ) {
        let (mut start, end) = match (t.start, t.end) {
            (Some(s), Some(e)) => (s, e),
            _ => {
                let d = t.duration.min(item.end - item.start);
                if t.head { (item.start, item.start + d) } else { (item.end - d, item.end) }
            }
        };
        if end <= start {
            return;
        }
        if start < Tick::ZERO {
            if end <= Tick::ZERO {
                self.info(format!("transition \"{}\" ends before the sequence starts; skipped", t.name));
                return;
            }
            self.info(format!("transition \"{}\" starts before the sequence; it starts at 0", t.name));
            start = Tick::ZERO;
        }
        let key = match (&t.start, &t.end) {
            _ if !t.object_id.is_empty() => Some(format!("id:{}", t.object_id)),
            (Some(s), Some(e)) => Some(format!("at:{}:{}", s.0, e.0)),
            _ => None,
        };
        let cut = if t.head { item.start } else { item.end };
        if let Some(&(other, id)) = key.as_ref().and_then(|k| shared.get(k)) {
            if other == track {
                if let Some(existing) = seq.tracks_mut(kind).get_mut(track).and_then(|x| x.transitions.iter_mut().find(|x| x.id == id)) {
                    if t.head {
                        existing.to = Some(clip);
                    } else {
                        existing.from = Some(clip);
                    }
                }
                return;
            }
            self.warn(format!("transition \"{}\" joins clips that were placed on different tracks; imported as a fade on each", t.name));
        }
        let mut temporary = Report::default();
        let effect = transition_effect(self.b.catalog, &t.name, kind == TrackKind::Audio, &mut temporary);
        let id = TransitionId(self.b.alloc());
        let align = if cut == start {
            TransitionAlign::StartAtCut
        } else if cut == end {
            TransitionAlign::EndAtCut
        } else {
            TransitionAlign::CenterAtCut
        };
        let (from, to) = if t.head { (None, Some(clip)) } else { (Some(clip), None) };
        if let Some(target) = seq.tracks_mut(kind).get_mut(track) {
            target.transitions.push(Transition { id, effect, start, duration: end - start, from, to, align, reverse: false, ext: None });
        }
        if let Some(key) = key {
            shared.entry(key).or_insert((track, id));
        }
        for e in temporary.entries {
            for _ in 0..e.count {
                self.warn(e.message.clone());
            }
        }
    }

    /// The project panel: each entry's item filed in its bin.
    fn panel(&mut self) {
        let document: &'d Document = self.document;
        let default = document.sequences.first().map(|s| self.settings(s)).unwrap_or_default();
        for entry in &document.items {
            let bin = entry.bin;
            if entry.nested_sequence.is_some() {
                // Filed when it was reserved.
                continue;
            }
            if let Some(range) = &entry.subclip {
                self.subclip(entry, range.start, range.end, range.hard, bin, &default);
                continue;
            }
            let id = if let Some(master) = &entry.adjustment_layer {
                self.adjustment_layer(master, &entry.name, &default, entry.duration.unwrap_or(Tick::ZERO))
            } else if let Some(synthetic) = &entry.synthetic {
                self.generator(synthetic, &entry.name, &default, entry.duration.unwrap_or(Tick::ZERO))
            } else if let Some(path) = &entry.media_path {
                self.file(path, &entry.name)
            } else {
                self.warn(format!("project item \"{}\" has no source; skipped", entry.name));
                continue;
            };
            if self.placed.contains(&id)
                && let Some(first) = self.b.p.item(id).map(|i| i.name.clone())
            {
                self.info(format!("project item \"{}\" has the same source as \"{first}\"; imported as one item", entry.name));
            }
            self.file_in(id, bin, &entry.name, entry.color_label);
            self.media_markers(id, &entry.markers);
        }
    }

    /// A subclip: a range of its media's item.
    fn subclip(&mut self, entry: &ProjectEntry, start: Tick, end: Tick, hard: bool, bin: Option<usize>, settings: &SequenceSettings) {
        if end <= start {
            self.warn(format!("subclip \"{}\" has an empty range; skipped", entry.name));
            return;
        }
        let parent = if let Some(synthetic) = &entry.synthetic {
            self.generator(synthetic, &entry.name, settings, end)
        } else if let Some(path) = &entry.media_path {
            self.file(path, &entry.name)
        } else {
            self.warn(format!("subclip \"{}\" has no source; skipped", entry.name));
            return;
        };
        let label = label_of(entry.color_label).unwrap_or(Label::Iris);
        let id = self.b.p.add_item(&entry.name, label, ItemKind::Subclip { parent, range: TimeRange::from_bounds(start, end) }, None);
        if let Some(bin) = bin {
            self.filed.insert(id, bin);
        }
        if hard && let Some(item) = self.b.p.item_mut(id) {
            item.ext = ext(serde_json::json!({ "hard_subclip": true }));
        }
        if let Some(m) = self.b.p.item_mut(parent).and_then(|i| i.as_media_mut())
            && m.info.duration < end
        {
            m.info.duration = end;
        }
    }

    /// File an item in bin `bin` (an index into `Document::bins`) under the panel's name and colour
    /// label, the first time the panel lists it.
    fn file_in(&mut self, id: ItemId, bin: Option<usize>, name: &str, label: Option<u8>) {
        if !self.placed.insert(id) {
            return;
        }
        if let Some(bin) = bin {
            self.filed.insert(id, bin);
        }
        if let Some(item) = self.b.p.item_mut(id) {
            name.clone_into(&mut item.name);
            if let Some(label) = label_of(label) {
                item.label = label;
            }
        }
    }
}

/// The shared label for a panel label index; none (the item keeps the importer's default) when
/// the item stores none or one past the sixteen labels.
fn label_of(index: Option<u8>) -> Option<Label> {
    Label::ALL.get(usize::from(index?)).copied()
}

/// `{"prproj": value}` as `ext` text.
fn ext(value: serde_json::Value) -> Ext {
    let mut outer = serde_json::Map::new();
    outer.insert(EXT_KEY.to_string(), value);
    Some(serde_json::Value::Object(outer).to_string())
}

/// A finite number from a stored Motion value.
fn number(raw: &str) -> Option<f64> {
    raw.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn value_of(v: Value) -> ParamValue {
    match v {
        Value::Float(f) => ParamValue::Float(f),
        Value::Point { x, y } => ParamValue::Vec2(Vec2::new(x, y)),
        Value::Bool(b) => ParamValue::Bool(b),
        Value::Color(c) => ParamValue::Color(c),
    }
}

/// A control with its value and each keyframe's converted; hold keyframes stay held.
fn param_of(p: &Param, convert: impl Fn(Value) -> ParamValue) -> TlParam {
    let mut keyframes: Vec<TlKeyframe> = p
        .keyframes
        .iter()
        .map(|k| {
            let mut key = TlKeyframe::new(k.time, convert(k.value));
            if k.hold {
                key.interp = Interpolation::Hold;
            }
            key
        })
        .collect();
    keyframes.sort_by_key(|k| k.time);
    TlParam { value: convert(p.value), keyframes }
}

/// The shared model's silence, in dB.
fn silence() -> f64 {
    gain_to_db(0.0)
}

/// A stored normalised level in dB, silence at or below zero.
fn db(normalized: f64) -> f64 {
    if normalized <= 0.0 { silence() } else { level_db(normalized).max(silence()) }
}
