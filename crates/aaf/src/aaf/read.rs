//! AAF objects → composition model.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use craft_timeline::{FrameRate, Tick};

use super::ids::{cls, ddef, def, pid};
use super::store::{self, Auid, Obj, Value, rational_of, utf16_len, utf16_of};
use crate::model::{CClip, CItem, CKind, CMarker, CTrack, CTransition, Composition, Document, Gain, MAX_TIME, Source, length_of, units_to_ticks};
use crate::names::Names;
use crate::{Error, Report, Result};

type MobId = [u8; 32];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DataKind {
    Picture,
    Sound,
    Timecode,
    Other,
}

pub(super) fn data_kind(o: &Obj) -> DataKind {
    match o.weak_key(pid::DATA_DEFINITION).and_then(|k| <Auid>::try_from(k).ok()) {
        Some(k) if k == ddef::PICTURE || k == ddef::LEGACY_PICTURE => DataKind::Picture,
        Some(k) if k == ddef::SOUND || k == ddef::LEGACY_SOUND => DataKind::Sound,
        Some(k) if k == ddef::TIMECODE || k == ddef::LEGACY_TIMECODE => DataKind::Timecode,
        Some(_) => DataKind::Other,
        None => DataKind::Other,
    }
}

fn len_of(o: &Obj) -> i64 {
    o.i64(pid::LENGTH).unwrap_or(0).max(0)
}

/// The value of an indirect property: (type id, bytes).
fn indirect(d: &[u8]) -> Option<(Auid, &[u8])> {
    if d.len() >= 17 && (d[0] == 0x4C || d[0] == 0x42) {
        return Some((d[1..17].try_into().ok()?, &d[17..]));
    }
    if d.len() >= 16 {
        return Some((d[..16].try_into().ok()?, &d[16..]));
    }
    None
}

fn tagged_values(o: &Obj, p: u16) -> Vec<(String, String)> {
    o.objs(p)
        .iter()
        .filter_map(|t| {
            let name = t.string(pid::TAG_NAME)?;
            let (ty, v) = indirect(t.data(pid::TAG_VALUE)?)?;
            let value = if ty == def::TYPE_STRING || v.len() % 2 == 0 { utf16_of(v) } else { String::new() };
            Some((name, value))
        })
        .collect()
}

fn indirect_f64(d: &[u8]) -> Option<f64> {
    let (_, v) = indirect(d)?;
    match v.len() {
        8 => rational_of(v).filter(|r| r.1 != 0).map(|(n, d)| n as f64 / d as f64),
        4 => Some(i32::from_le_bytes(v.try_into().ok()?) as f64),
        _ => None,
    }
}

/// Scaling every control point preserves both step and linear interpolation. The
/// product of two varying envelopes is not in general representable by one curve.
fn compose_gain(inner: &Gain, outer: &Gain) -> Option<Gain> {
    let (gain, scale) = match (inner, outer) {
        (gain, Gain::Constant(scale)) | (Gain::Constant(scale), gain) => (gain, scale),
        _ => return None,
    };
    let scaled = |value: f64| {
        let product = value * scale;
        product.is_finite().then_some(product)
    };
    match gain {
        Gain::Constant(value) => scaled(*value).map(Gain::Constant),
        Gain::Varying { linear, points } => {
            let points = points.iter().map(|(time, value)| Some((*time, scaled(*value)?))).collect::<Option<_>>()?;
            Some(Gain::Varying { linear: *linear, points })
        }
    }
}

struct R<'a> {
    report: &'a mut Report,
    options: super::ReadOptions,
    mobs: HashMap<MobId, &'a Obj>,
    essence: HashMap<MobId, &'a [u8]>,
    doc: Document,
    references: Option<&'a mut BTreeMap<usize, super::FileReference>>,
    /// (file mob id, slot id, master key) → source index
    sources: HashMap<(MobId, u32, String), usize>,
    /// Composition mobs read as nested compositions: their index in `doc.nested`.
    nests: HashMap<(MobId, Option<u32>), usize>,
    deferred: Option<&'a HashMap<MobId, usize>>,
    /// The sample rate in the header of a deferred essence stream that is a whole WAVE file, read
    /// from its first bytes, so a deferred read finds the rate an eager one does. Asked only for a
    /// source whose rate nothing else gives.
    deferred_rate: &'a dyn Fn(&MobId) -> Option<u32>,
    /// The compositions being read, outermost first.
    open: Vec<MobId>,
    /// Sources whose sample rate is only a picture-rate SampleRate's numerator, which says
    /// nothing of the media's rate, and nested compositions whose rate was assumed.
    picture_rated: HashSet<usize>,
    /// Nested compositions (their index in `doc.nested`) whose sample rate was assumed.
    assumed_rate: HashSet<usize>,
    /// (source index, master mob id) pairs whose markers were read, also when there were none.
    markers_read: HashSet<(usize, MobId)>,
    /// Sources whose markers did not fit in `marker_room`.
    markers_left_out: HashSet<usize>,
    /// The markers of each master mob that sources took them from.
    markers: HashMap<MobId, MobMarkers>,
    /// Bytes left for markers that are read again for a slot of another rate.
    marker_room: usize,
    /// The embedded audio of each file mob that sources took it from.
    audio: HashMap<MobId, EmbeddedAudio>,
    /// Room for the names and paths that several clips or sources can take from one object.
    names: Names,
}

/// The markers in the event slots of a master mob, read once for all sources of the mob.
struct MobMarkers {
    /// Whether every event slot with markers has a rate of its own. If one has none, its markers take the
    /// rate of the slot that leads to the source.
    own_rates: bool,
    /// The markers by the rate of the slot that leads to the source; `None` when that rate does not count.
    by_rate: HashMap<Option<(i64, i64)>, Arc<[CMarker]>>,
    /// The size of one of these lists with its texts.
    bytes: usize,
}

impl MobMarkers {
    fn new(mob: &Obj) -> MobMarkers {
        let own_rates = event_slots(mob)
            .all(|s| rate_of(s, pid::EVENT_EDIT_RATE).is_some() || s.strong(pid::SEGMENT).is_none_or(|g| marker_events(g).next().is_none()));
        MobMarkers { own_rates, by_rate: HashMap::new(), bytes: 0 }
    }
}

/// A rate, both parts above zero, as a fraction in lowest terms.
fn reduced((num, den): (i64, i64)) -> (i64, i64) {
    let (mut a, mut b) = (num, den);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (num / a, den / a)
}

/// Bytes of markers that one document may keep for the slots of other rates in mobs whose event slots
/// have no rate. Each mob's first list is free: it takes no more than the file stores.
const EXTRA_MARKER_BYTES: usize = 16 << 20;
/// Reported when such markers need more than what is left of [`EXTRA_MARKER_BYTES`].
pub(super) const MARKER_WARNING: &str = "AAF markers without a rate of their own are too many to import for every source (some sources have none)";

/// Embedded audio, which all sources of its file mob share.
#[derive(Clone)]
struct EmbeddedAudio {
    data: Arc<[u8]>,
    /// The channels, sample rate and bits in the header, when the essence is a whole WAVE file.
    format: Option<(u16, u32, u16)>,
}

struct NestClip<'a> {
    mob_id: MobId,
    slot_id: u32,
    rate: (i64, i64),
    kind: CKind,
    mob: &'a Obj,
}

/// Compositions nested deeper than this are read as gaps.
const MAX_NESTING: usize = 16;

/// Reported when the gap at the end of a component is cut to [`MAX_TIME`].
const GAP_WARNING: &str = "an AAF component is too long to import completely (the gap at its end is shorter)";
/// Reported when the length of a nested composition is cut to [`MAX_TIME`].
pub(super) const NEST_WARNING: &str = "a nested AAF composition is too long to import completely (its length is cut to the time limit)";

/// AAF stores the material number as an AUID in structured-storage order.
pub(super) fn package_umid(mut id: MobId) -> MobId {
    id[16..20].reverse();
    id[20..22].reverse();
    id[22..24].reverse();
    // ST 330 Annex D legacy material numbers have the registered prefix first.
    if id[11] == 0 && id[24..30] == [0x06, 0x0e, 0x2b, 0x34, 0x7f, 0x7f] {
        id[16..].rotate_left(8);
    }
    id
}

pub(crate) fn read(
    bytes: &[u8],
    options: &super::ReadOptions,
    report: &mut Report,
    references: Option<&mut BTreeMap<usize, super::FileReference>>,
) -> Result<Document> {
    let mut root = store::read(bytes).map_err(|e| Error::Parse { format: "AAF", message: e })?;
    super::classes::resolve(&mut root);
    document(&root, options, report, None, &|_| None, references, |_, _, _| {})
}

/// Visit the concrete file source behind each model source index, including nested edits.
pub(super) fn document(
    root: &Obj,
    options: &super::ReadOptions,
    report: &mut Report,
    deferred: Option<&HashMap<MobId, usize>>,
    deferred_rate: &dyn Fn(&MobId) -> Option<u32>,
    references: Option<&mut BTreeMap<usize, super::FileReference>>,
    mut file: impl FnMut(usize, MobId, &Obj),
) -> Result<Document> {
    let header = root.strong(pid::ROOT_HEADER).ok_or_else(|| Error::Parse { format: "AAF", message: "no header object".into() })?;
    let content = header.strong(pid::CONTENT).ok_or_else(|| Error::Parse { format: "AAF", message: "no content storage".into() })?;
    let mut mobs = HashMap::new();
    for m in content.objs(pid::MOBS) {
        if let Some(id) = m.mob_id(pid::MOB_ID) {
            mobs.insert(id, m);
        }
    }
    let mut essence = HashMap::new();
    for e in content.objs(pid::ESSENCE_DATA) {
        if let (Some(id), Some(d)) = (e.mob_id(pid::ESSENCE_MOB_ID), e.stream(pid::ESSENCE_STREAM)) {
            essence.insert(id, d);
        }
    }
    let mut r = R {
        report,
        deferred,
        deferred_rate,
        options: *options,
        mobs,
        essence,
        references,
        doc: Document::default(),
        sources: HashMap::new(),
        nests: HashMap::new(),
        open: Vec::new(),
        picture_rated: HashSet::new(),
        assumed_rate: HashSet::new(),
        markers_read: HashSet::new(),
        markers_left_out: HashSet::new(),
        markers: HashMap::new(),
        marker_room: EXTRA_MARKER_BYTES,
        audio: HashMap::new(),
        names: Names::new(data_bytes(root)),
    };
    // Top-level compositions: those no other composition uses, among the ones tagged top-level
    // when any are. (Premiere Pro tags a nested sequence's composition top-level too; it is still
    // only a nested sequence.) Compositions that only use each other in a circle all count. The
    // label older FilmCraft versions wrote for top-level counts as top-level too.
    let comps: Vec<&Obj> = content.objs(pid::MOBS).iter().filter(|m| m.class == cls::COMPOSITION_MOB).collect();
    let mut referenced = HashSet::new();
    for c in &comps {
        collect_refs(c, &mut referenced);
    }
    let is_top = |c: &&Obj| c.auid(pid::USAGE_CODE).is_some_and(|u| u == def::USAGE_TOP_LEVEL || u == def::USAGE_TOP_LEVEL_OLD);
    let tagged_top: Vec<&Obj> = comps.iter().copied().filter(is_top).collect();
    let pool = if tagged_top.is_empty() { comps } else { tagged_top };
    let unused: Vec<&Obj> = pool.iter().copied().filter(|c| c.mob_id(pid::MOB_ID).is_none_or(|id| !referenced.contains(&id))).collect();
    let top = if unused.is_empty() { pool } else { unused };
    for c in top {
        r.open.extend(c.mob_id(pid::MOB_ID));
        let (comp, _) = r.composition(c, None);
        r.open.clear();
        r.doc.compositions.push(comp);
    }
    if r.doc.compositions.is_empty() {
        return Err(Error::Empty);
    }
    for ((id, _, _), index) in &r.sources {
        if let Some(desc) = r.mobs.get(id).and_then(|mob| mob.strong(pid::ESSENCE_DESCRIPTION)) {
            file(*index, *id, desc);
        }
    }
    Ok(r.doc)
}

fn collect_refs(o: &Obj, out: &mut HashSet<MobId>) {
    if o.class == cls::SOURCE_CLIP
        && let Some(id) = o.mob_id(pid::SOURCE_ID)
    {
        out.insert(id);
    }
    for (_, v) in &o.props {
        match v {
            Value::Strong(c) => collect_refs(c, out),
            Value::StrongVec(v) | Value::StrongSet(v, _) => v.iter().for_each(|c| collect_refs(c, out)),
            _ => {}
        }
    }
}

/// The bytes of all plain values in `o` and the objects it holds. Names are plain values.
fn data_bytes(o: &Obj) -> usize {
    o.props.iter().fold(0, |total, (_, v)| {
        total.saturating_add(match v {
            Value::Data(d) => d.len(),
            Value::Strong(c) => data_bytes(c),
            Value::StrongVec(v) | Value::StrongSet(v, _) => v.iter().fold(0, |total, c| total.saturating_add(data_bytes(c))),
            _ => 0,
        })
    })
}

fn rate_of(o: &Obj, p: u16) -> Option<(i64, i64)> {
    o.rational(p).filter(|r| r.0 > 0 && r.1 > 0)
}

/// The slots of a mob that hold events, such as markers.
fn event_slots(mob: &Obj) -> impl Iterator<Item = &Obj> {
    mob.objs(pid::SLOTS).iter().filter(|s| s.class == cls::EVENT_MOB_SLOT)
}

impl R<'_> {
    /// The markers of the master mob `mob` for a source that a slot at `rate` leads to. `None`, with a
    /// warning, when they would have to be read again for this rate and do not fit.
    fn markers(&mut self, id: MobId, mob: &Obj, rate: (i64, i64)) -> Option<Arc<[CMarker]>> {
        let known = self.markers.entry(id).or_insert_with(|| MobMarkers::new(mob));
        let key = (!known.own_rates).then(|| reduced(rate));
        if let Some(markers) = known.by_rate.get(&key) {
            return Some(Arc::clone(markers));
        }
        if !known.by_rate.is_empty() {
            let Some(left) = self.marker_room.checked_sub(known.bytes) else {
                self.report.warn(MARKER_WARNING);
                return None;
            };
            self.marker_room = left;
        }
        let markers: Arc<[CMarker]> = event_slots(mob)
            .filter_map(|s| Some(markers_of(s.strong(pid::SEGMENT)?, rate_of(s, pid::EVENT_EDIT_RATE).unwrap_or(rate))))
            .flatten()
            .collect();
        known.bytes = markers.iter().fold(size_of_val(&markers[..]), |total, m| {
            total.saturating_add(m.name.len() + m.comment.len() + m.color.as_ref().map_or(0, String::len))
        });
        known.by_rate.insert(key, Arc::clone(&markers));
        Some(markers)
    }

    /// The audio embedded for the file mob `id`, if any.
    fn embedded_audio(&mut self, id: MobId) -> Option<EmbeddedAudio> {
        if let Some(known) = self.audio.get(&id) {
            return Some(known.clone());
        }
        let data = *self.essence.get(&id)?;
        // embedded essence may be a whole WAVE / AIFF file
        let wave = if self.options.permissive_pcm { craft_audio::essence_pcm::parse_wav(data) } else { crate::pcm::parse_wav(data) };
        let audio = match wave {
            Some((pcm, channels, sample_rate, bits)) => EmbeddedAudio { data: pcm.into(), format: Some((channels, sample_rate, bits)) },
            None => EmbeddedAudio { data: data.into(), format: None },
        };
        self.audio.insert(id, audio.clone());
        Some(audio)
    }

    /// A name or path in `o` that several clips or sources can take. It spends the length of its text
    /// from `names`; `None`, with a warning, when it does not fit.
    fn name(&mut self, o: &Obj, p: u16) -> Option<String> {
        let stored = o.data(p)?;
        // counted before the text is made, and no further than what is left
        let bytes = utf16_len(stored, self.names.left());
        self.names.take(bytes, self.report).then(|| utf16_of(stored))
    }

    /// The composition `c`, and whether its audio sample rate was found rather than assumed.
    fn composition(&mut self, c: &Obj, slot: Option<u32>) -> (Composition, bool) {
        let name = self.name(c, pid::MOB_NAME).unwrap_or_else(|| "Sequence".into());
        let slots = c.objs(pid::SLOTS);
        let primary_clock = if self.deferred.is_some() {
            slots
                .iter()
                .filter(|s| s.class == cls::TIMELINE_MOB_SLOT && s.strong(pid::SEGMENT).is_some_and(|seg| data_kind(seg) == DataKind::Timecode))
                .min_by_key(|s| s.u32(pid::PHYSICAL_TRACK_NUMBER) != Some(1))
        } else {
            None
        };
        let pic_rate = primary_clock
            .and_then(|s| rate_of(s, pid::EDIT_RATE))
            .or_else(|| {
                slots
                    .iter()
                    .filter(|s| s.class == cls::TIMELINE_MOB_SLOT)
                    .find(|s| s.strong(pid::SEGMENT).is_some_and(|g| matches!(data_kind(g), DataKind::Picture | DataKind::Timecode)))
                    .and_then(|s| rate_of(s, pid::EDIT_RATE))
            })
            .or_else(|| slots.iter().find_map(|s| rate_of(s, pid::EDIT_RATE)))
            .unwrap_or((25, 1));
        let rate = FrameRate::new(pic_rate.0, pic_rate.1);
        let tags = tagged_values(c, pid::MOB_USER_COMMENTS);
        let tag = |n: &str| tags.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        let (mut width, mut height) = tag("FilmCraft Frame Size")
            .and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?))))
            .unwrap_or((0, 0));
        let mut sample_rate = tag("FilmCraft Audio Sample Rate").and_then(|s| s.parse().ok()).unwrap_or(0u32);
        let mut comp = Composition {
            name,
            aaf_mob_id: c.mob_id(pid::MOB_ID).map(|id| hex(&id)),
            rate,
            sample_rate: 48_000,
            width: 1920,
            height: 1080,
            start_tc: 0,
            drop: false,
            tracks: Vec::new(),
            markers: Vec::new(),
        };
        let (mut nv, mut na) = (0, 0);
        for s in slots {
            if slot.is_some() && s.u32(pid::SLOT_ID) != slot && !primary_clock.is_some_and(|clock| std::ptr::eq(clock, s)) {
                continue;
            }
            let Some(seg) = s.strong(pid::SEGMENT) else { continue };
            if s.class == cls::EVENT_MOB_SLOT {
                let er = rate_of(s, pid::EVENT_EDIT_RATE).unwrap_or(pic_rate);
                comp.markers.extend(markers_of(seg, er));
                continue;
            }
            let er = rate_of(s, pid::EDIT_RATE).unwrap_or(pic_rate);
            let origin = s.i64(pid::ORIGIN).unwrap_or(0);
            match data_kind(seg) {
                DataKind::Timecode => {
                    if primary_clock.is_none_or(|clock| std::ptr::eq(clock, s))
                        && let Some(tc) = find_class(seg, cls::TIMECODE)
                    {
                        comp.start_tc = tc.i64(pid::TC_START).unwrap_or(0);
                        comp.drop = tc.u8(pid::TC_DROP).unwrap_or(0) != 0;
                    }
                }
                kind @ (DataKind::Picture | DataKind::Sound) => {
                    let ckind = if kind == DataKind::Picture { CKind::Picture } else { CKind::Sound };
                    // A whole rate may be stored unreduced, such as 88200/2, as on a descriptor.
                    let whole = (er.1 > 0 && er.0 % er.1 == 0).then(|| er.0 / er.1).and_then(|r| u32::try_from(r).ok());
                    if let Some(rate) = whole.filter(|r| ckind == CKind::Sound && sample_rate == 0 && *r >= MIN_AUDIO_RATE) {
                        sample_rate = rate;
                    }
                    // Premiere Pro writes every video track into one slot: a nested scope with a
                    // segment per track, the lowest track first. (A scope whose last segment
                    // refers to the others is an effect over layers: one track, as before.)
                    let layers: Vec<&Obj> = if ckind == CKind::Picture && seg.class == cls::NESTED_SCOPE && !refers_to_scope(seg, 0) {
                        seg.objs(pid::NESTED_SLOTS).iter().collect()
                    } else {
                        Vec::new()
                    };
                    let layered = !layers.is_empty();
                    let whole = units_to_ticks(len_of(seg), er.0, er.1);
                    for layer in if layered { layers } else { vec![seg] } {
                        let mut items = self.segment(layer, er, ckind, 0);
                        if layered {
                            fit(&mut items, whole, self.report);
                        }
                        if origin > 0 {
                            // material before the origin is not shown
                            trim_front(&mut items, units_to_ticks(origin, er.0, er.1));
                        }
                        let number = s.u32(pid::PHYSICAL_TRACK_NUMBER).unwrap_or(0);
                        let name = s.string(pid::SLOT_NAME).unwrap_or_default();
                        let channels = if ckind == CKind::Sound {
                            items
                                .iter()
                                .filter_map(|i| match i {
                                    CItem::Clip(c) => self.doc.sources.get(c.source).map(|s| s.channels),
                                    _ => None,
                                })
                                .max()
                                .unwrap_or(1)
                                .min(6)
                        } else {
                            0
                        };
                        let n = if ckind == CKind::Picture {
                            nv += 1;
                            nv
                        } else {
                            na += 1;
                            na
                        };
                        comp.tracks.push(CTrack { kind: ckind, name, number: if number > 0 && !layered { number } else { n }, channels, items });
                    }
                }
                DataKind::Other => self.report.info("a slot of an unsupported data kind was skipped"),
            }
        }
        if width == 0 {
            // no size in the file: that of the first picture this composition shows, else of any
            let own = comp.tracks.iter().filter(|t| t.kind == CKind::Picture).flat_map(|t| &t.items).find_map(|i| match i {
                CItem::Clip(c) => self.doc.sources.get(c.source).filter(|s| s.kind == CKind::Picture && s.width > 0 && s.nested.is_none()),
                _ => None,
            });
            let pic = own.or_else(|| self.doc.sources.iter().find(|s| s.kind == CKind::Picture && s.width > 0));
            (width, height) = pic.map_or((1920, 1080), |p| (p.width, p.height));
        }
        comp.width = width;
        comp.height = height;
        if sample_rate == 0 {
            // sound slots clocked at the picture rate: the rate of the media the clips play
            sample_rate = media_rate(&comp, &self.doc.sources, &self.picture_rated).unwrap_or(0);
        }
        if sample_rate > 0 {
            comp.sample_rate = sample_rate;
        } else if comp.tracks.iter().any(|t| t.kind == CKind::Sound) {
            self.report.info(format!("no audio sample rate found for \"{}\"; 48 kHz assumed", comp.name));
        }
        (comp, sample_rate > 0)
    }

    /// Items of a segment (a sequence or a single component).
    fn segment(&mut self, seg: &Obj, rate: (i64, i64), kind: CKind, depth: usize) -> Vec<CItem> {
        if depth > 32 {
            self.report.warn("segments nested too deeply were skipped");
            return vec![CItem::Filler(units_to_ticks(len_of(seg), rate.0, rate.1))];
        }
        if seg.class == cls::SEQUENCE {
            let mut out = Vec::new();
            for c in seg.objs(pid::COMPONENTS) {
                out.extend(self.component(c, rate, kind, depth + 1));
            }
            return out;
        }
        self.component(seg, rate, kind, depth + 1)
    }

    fn component(&mut self, c: &Obj, rate: (i64, i64), kind: CKind, depth: usize) -> Vec<CItem> {
        let len = units_to_ticks(len_of(c), rate.0, rate.1);
        match c.class {
            x if x == cls::FILLER => vec![CItem::Filler(len)],
            x if x == cls::SOURCE_CLIP => vec![self.clip(c, rate, kind, None)],
            x if x == cls::SEQUENCE => self.segment(c, rate, kind, depth),
            x if x == cls::TRANSITION => {
                let cut = units_to_ticks(c.i64(pid::CUT_POINT).unwrap_or(0), rate.0, rate.1);
                let og = c.strong(pid::OPERATION_GROUP);
                let effect = og
                    .and_then(|o| tagged_values(o, pid::COMPONENT_USER_COMMENTS).into_iter().find(|(k, _)| k == "FilmCraft Effect").map(|(_, v)| v))
                    .unwrap_or_else(|| {
                        let op = og.and_then(|o| o.weak_key(pid::OPERATION)).and_then(|k| <Auid>::try_from(k).ok());
                        match (kind, op) {
                            (CKind::Sound, _) => "constant_power".into(),
                            (_, Some(o)) if o == def::VIDEO_FADE_TO_BLACK => "dip_to_black".into(),
                            (_, Some(o)) if o == def::SMPTE_VIDEO_WIPE => "wipe".into(),
                            _ => "cross_dissolve".into(),
                        }
                    });
                vec![CItem::Transition(CTransition { len, cut: cut.clamp(Tick::ZERO, len), effect })]
            }
            x if x == cls::OPERATION_GROUP => {
                let op = c.weak_key(pid::OPERATION).and_then(|k| <Auid>::try_from(k).ok());
                let inputs = c.objs(pid::INPUT_SEGMENTS);
                let Some(input) = inputs.first() else {
                    self.report.info("an effect without input was imported as a gap");
                    return vec![CItem::Filler(len)];
                };
                // Older Craft writers used the MonoAudioPan ID for gain, with a single
                // Amplitude parameter. Real pan automation must never change clip gain.
                let parameters = c.objs(pid::PARAMETERS);
                let legacy_gain =
                    op == Some(def::MONO_AUDIO_PAN) && matches!(parameters, [p] if p.auid(pid::PARAMETER_DEFINITION) == Some(def::PARAM_AMPLITUDE));
                let gain = if op == Some(def::MONO_AUDIO_GAIN) || legacy_gain {
                    let gain = self.gain(c, len, rate);
                    if gain.is_none() {
                        self.report.warn("audio gain with an unreadable or missing amplitude was bypassed");
                    }
                    gain
                } else {
                    self.report.warn("effects other than audio gain are not imported (their first input is used)");
                    None
                };
                let mut items = self.segment(input, rate, kind, depth);
                // the operation's length rules
                fit(&mut items, len, self.report);
                if let Some(g) = gain {
                    match items.as_mut_slice() {
                        [CItem::Clip(cl)] => match &cl.gain {
                            None => cl.gain = Some(g),
                            Some(inner) => match compose_gain(inner, &g) {
                                Some(combined) => cl.gain = Some(combined),
                                None => self
                                    .report
                                    .warn("nested audio gains could not be combined; the inner gain was kept and the outer gain was bypassed"),
                            },
                        },
                        _ => self.report.warn("audio gain around several clips was not imported"),
                    }
                }
                items
            }
            x if x == cls::SELECTOR => {
                if self.options.report_flattening {
                    self.report.info("a selector was flattened to its selected input");
                }
                match c.strong(pid::SELECTED) {
                    Some(s) => {
                        let mut items = self.segment(s, rate, kind, depth);
                        fit(&mut items, len, self.report);
                        items
                    }
                    None => vec![CItem::Filler(len)],
                }
            }
            x if x == cls::NESTED_SCOPE => {
                if self.options.report_flattening {
                    self.report.info("a nested scope was flattened to its final input");
                }
                match c.objs(pid::NESTED_SLOTS).last() {
                    Some(s) => {
                        let mut items = self.segment(s, rate, kind, depth);
                        fit(&mut items, len, self.report);
                        items
                    }
                    None => vec![CItem::Filler(len)],
                }
            }
            _ => {
                self.report.info("an unsupported component was imported as a gap");
                vec![CItem::Filler(len)]
            }
        }
    }

    fn gain(&mut self, og: &Obj, len: Tick, _rate: (i64, i64)) -> Option<Gain> {
        let p = og.objs(pid::PARAMETERS).iter().find(|p| p.auid(pid::PARAMETER_DEFINITION) == Some(def::PARAM_AMPLITUDE))?;
        if p.class == cls::CONSTANT_VALUE {
            return p.data(pid::CONSTANT_VALUE).and_then(indirect_f64).map(Gain::Constant);
        }
        if p.class == cls::VARYING_VALUE {
            let linear = p.weak_key(pid::INTERPOLATION).and_then(|k| <Auid>::try_from(k).ok()) != Some(def::INTERP_CONSTANT);
            let points: Vec<(Tick, f64)> = p
                .objs(pid::POINT_LIST)
                .iter()
                .filter_map(|cp| {
                    let (n, d) = cp.rational(pid::CP_TIME).filter(|r| r.1 != 0)?;
                    let v = cp.data(pid::CP_VALUE).and_then(indirect_f64)?;
                    Some((Tick((len.0 as i128 * n as i128 / d as i128).clamp(-(1i128 << 56), 1i128 << 56) as i64), v))
                })
                .collect();
            return (!points.is_empty()).then_some(Gain::Varying { linear, points });
        }
        None
    }

    fn clip(&mut self, c: &Obj, rate: (i64, i64), kind: CKind, master_key: Option<String>) -> CItem {
        let len = units_to_ticks(len_of(c), rate.0, rate.1);
        let (Some(id), Some(slot)) = (c.mob_id(pid::SOURCE_ID), c.u32(pid::SOURCE_MOB_SLOT_ID)) else { return CItem::Filler(len) };
        if id == [0; 32] {
            return CItem::Filler(len);
        }
        if let Some(mob) = self.mobs.get(&id).copied().filter(|m| m.class == cls::COMPOSITION_MOB) {
            return self.nest_clip(c, NestClip { mob, mob_id: id, slot_id: slot, rate, kind });
        }
        let source_rate = self
            .mobs
            .get(&id)
            .and_then(|mob| mob.objs(pid::SLOTS).iter().find(|s| s.u32(pid::SLOT_ID) == Some(slot)))
            .and_then(|s| rate_of(s, pid::EDIT_RATE))
            .unwrap_or(rate);
        let source_rate = if self.options.source_slot_rate { source_rate } else { rate };
        let start = units_to_ticks(c.i64(pid::START_TIME).unwrap_or(0), source_rate.0, source_rate.1);
        let Some((source, start)) = self.resolve(id, slot, start, kind, master_key, 0) else { return CItem::Filler(len) };
        CItem::Clip(CClip { len, source, start, gain: None, name: self.clip_name(c, id) })
    }

    /// The name of the source clip `c`: its own, or that of the mob `id` it plays. It is asked for only
    /// when the clip is kept, since the name of the mob spends from `names`.
    fn clip_name(&mut self, c: &Obj, id: MobId) -> String {
        let own = tagged_values(c, pid::COMPONENT_USER_COMMENTS).into_iter().find(|(k, _)| k == "Clip Name").map(|(_, v)| v);
        let name = if own.is_none() && self.options.infer_clip_name {
            self.mobs.get(&id).copied().and_then(|mob| self.name(mob, pid::MOB_NAME))
        } else {
            own
        };
        name.unwrap_or_default()
    }

    /// A source clip that points at a composition: a nested sequence (Premiere Pro writes its
    /// nested sequences this way). The composition is read once, however many clips use it.
    fn nest_clip(&mut self, c: &Obj, clip: NestClip<'_>) -> CItem {
        let NestClip { mob, mob_id: id, slot_id, rate, kind } = clip;
        let len = units_to_ticks(len_of(c), rate.0, rate.1);
        // A seekable extraction must retain the referenced slot in a multi-track nest.
        // The editable whole-document reader still exposes the complete nested composition.
        let selected_slot = self.deferred.map(|_| slot_id);
        let nest_key = (id, selected_slot);
        let index = match self.nests.get(&nest_key) {
            Some(&i) => i,
            None => {
                if self.open.contains(&id) || self.open.len() >= MAX_NESTING {
                    self.report.warn("a composition nested in itself or nested too deeply was imported as a gap");
                    return CItem::Filler(len);
                }
                self.open.push(id);
                let (comp, rate_known) = self.composition(mob, selected_slot);
                self.open.pop();
                let i = self.doc.nested.len();
                self.doc.nested.push(comp);
                if !rate_known {
                    self.assumed_rate.insert(i);
                }
                self.nests.insert(nest_key, i);
                i
            }
        };
        // the start counts edit units of the slot the clip points at
        let slot_rate =
            mob.objs(pid::SLOTS).iter().find(|s| s.u32(pid::SLOT_ID) == Some(slot_id)).and_then(|s| rate_of(s, pid::EDIT_RATE)).unwrap_or(rate);
        let start = units_to_ticks(c.i64(pid::START_TIME).unwrap_or(0), slot_rate.0, slot_rate.1);
        let skey = (id, selected_slot.unwrap_or(if kind == CKind::Picture { 0 } else { 1 }), "composition".to_string());
        let source = match self.sources.get(&skey) {
            Some(&i) => i,
            None => {
                let Some(comp) = self.doc.nested.get(index) else { return CItem::Filler(len) };
                let total = comp.tracks.iter().map(|t| CItem::total(&t.items)).max().unwrap_or(0);
                if total > i128::from(MAX_TIME.0) {
                    self.report.warn(NEST_WARNING);
                }
                let length = length_of(total);
                let channels = if kind == CKind::Sound { 2 } else { 0 };
                // the picture and the sound of a composition are two sources, each with its name
                let name = if self.names.take(comp.name.len(), self.report) { comp.name.clone() } else { String::new() };
                let s = Source {
                    key: format!("composition:{}", hex(&id)),
                    name,
                    kind,
                    path: None,
                    channel: None,
                    channels,
                    file_channels: channels,
                    width: comp.width,
                    height: comp.height,
                    frame_rate: comp.rate,
                    sample_rate: comp.sample_rate,
                    bits: 16,
                    length,
                    offset: Tick::ZERO,
                    start_tc: None,
                    tc_rate: comp.rate,
                    embedded: None,
                    markers: Arc::default(),
                    nested: Some(index),
                };
                let i = self.doc.sources.len();
                self.doc.sources.push(s);
                self.sources.insert(skey, i);
                // An assumed rate says nothing of the media, so it doesn't vote in `media_rate`.
                if self.assumed_rate.contains(&index) {
                    self.picture_rated.insert(i);
                }
                i
            }
        };
        CItem::Clip(CClip { len, source, start, gain: None, name: self.clip_name(c, id) })
    }

    /// Follow a source reference to a file source mob: (source index, file time).
    fn resolve(&mut self, id: MobId, slot_id: u32, start: Tick, kind: CKind, master_key: Option<String>, depth: usize) -> Option<(usize, Tick)> {
        if depth > 16 {
            return None;
        }
        let Some(mob) = self.mobs.get(&id).copied() else {
            self.report.warn("a clip references a mob that is not in the file (imported as a gap)");
            return None;
        };
        let slot = mob.objs(pid::SLOTS).iter().find(|s| s.u32(pid::SLOT_ID) == Some(slot_id))?;
        let rate = rate_of(slot, pid::EDIT_RATE).unwrap_or((25, 1));
        let seg = slot.strong(pid::SEGMENT)?;
        if mob.class == cls::COMPOSITION_MOB {
            self.report.warn("nested compositions are not supported (imported as gaps)");
            return None;
        }
        if mob.class == cls::MASTER_MOB {
            let key = master_key.unwrap_or_else(|| hex(&id));
            let clip = first_clip(seg)?;
            let next = clip.mob_id(pid::SOURCE_ID)?;
            let next_slot = clip.u32(pid::SOURCE_MOB_SLOT_ID)?;
            let source_rate = self
                .mobs
                .get(&next)
                .and_then(|m| m.objs(pid::SLOTS).iter().find(|s| s.u32(pid::SLOT_ID) == Some(next_slot)))
                .and_then(|s| rate_of(s, pid::EDIT_RATE))
                .unwrap_or(rate);
            let source_rate = if self.options.source_slot_rate { source_rate } else { rate };
            let inner = units_to_ticks(clip.i64(pid::START_TIME).unwrap_or(0), source_rate.0, source_rate.1);
            if next == [0; 32] {
                return None;
            }
            let r = self.resolve(next, next_slot, start + inner, kind, Some(key), depth + 1)?;
            // looked up once per source, not for every clip that uses it
            if self.doc.sources[r.0].markers.is_empty() && !self.markers_left_out.contains(&r.0) && self.markers_read.insert((r.0, id)) {
                match self.markers(id, mob, rate) {
                    Some(markers) => self.doc.sources[r.0].markers = markers,
                    // the markers of a mob further out do not take their place
                    None => {
                        self.markers_left_out.insert(r.0);
                    }
                }
            }
            if self.doc.sources[r.0].name.is_empty()
                && let Some(n) = self.name(mob, pid::MOB_NAME)
            {
                self.doc.sources[r.0].name = n;
            }
            return Some(r);
        }
        // a source mob: file (has a file descriptor) or physical (tape / import)
        let desc = mob.strong(pid::ESSENCE_DESCRIPTION);
        let is_file = desc.is_some_and(|d| {
            d.get(pid::SAMPLE_RATE).is_some()
                || d.get(pid::LOCATOR).is_some()
                || self.essence.contains_key(&id)
                || self.deferred.is_some_and(|streams| streams.contains_key(&id))
        });
        if !is_file {
            return None;
        }
        let key = master_key.unwrap_or_else(|| hex(&id));
        let skey = (id, slot_id, key.clone());
        if let Some(&i) = self.sources.get(&skey) {
            return Some((i, start));
        }
        let d = desc?;
        let seg_kind = match data_kind(seg) {
            DataKind::Picture => CKind::Picture,
            DataKind::Sound => CKind::Sound,
            _ => kind,
        };
        let path = d
            .objs(pid::LOCATOR)
            .iter()
            .find(|l| l.data(pid::URL_STRING).is_some())
            .and_then(|l| self.name(l, pid::URL_STRING))
            .map(|u| if self.options.decode_relative_locator { locator_path(&u) } else { craft_timeline::path::file_url_to_path(&u) });
        let file_rate = rate_of(d, pid::SAMPLE_RATE).unwrap_or(rate);
        let length = d
            .i64(pid::FILE_LENGTH)
            .map(|l| units_to_ticks(l, file_rate.0, file_rate.1))
            .unwrap_or_else(|| units_to_ticks(len_of(seg), rate.0, rate.1));
        let sound_slots = mob.objs(pid::SLOTS).iter().filter(|s| s.strong(pid::SEGMENT).is_some_and(|g| data_kind(g) == DataKind::Sound)).count();
        let file_channels = d.u32(pid::CHANNELS).unwrap_or(1).max(1);
        let channel = (seg_kind == CKind::Sound && file_channels > 1 && sound_slots > 1)
            .then(|| slot.u32(pid::PHYSICAL_TRACK_NUMBER).unwrap_or(slot_id).saturating_sub(1).min(file_channels - 1));
        let mut layout = d.u8(pid::FRAME_LAYOUT).unwrap_or(0);
        if layout > 4 {
            layout = 0;
        }
        let stored_h = d.u32(pid::STORED_HEIGHT).unwrap_or(0);
        let fr = FrameRate::new(file_rate.0, file_rate.1);
        // timecode from the physical source mob
        let tc = first_clip(seg).and_then(|clip| {
            let tid = clip.mob_id(pid::SOURCE_ID)?;
            let tape = self.mobs.get(&tid)?;
            let tslot = tape.objs(pid::SLOTS).iter().find_map(|s| {
                let g = s.strong(pid::SEGMENT)?;
                let t = find_class(g, cls::TIMECODE)?;
                Some((t.i64(pid::TC_START).unwrap_or(0), t.u16(pid::TC_FPS).unwrap_or(25).max(1) as i64, rate_of(s, pid::EDIT_RATE)))
            })?;
            let off = units_to_ticks(clip.i64(pid::START_TIME).unwrap_or(0), rate.0, rate.1);
            let tcr = tslot.2.map(|r| FrameRate::new(r.0, r.1)).unwrap_or_else(|| FrameRate::new(tslot.1, 1));
            Some((tslot.0 + tcr.frame_at(off), tcr))
        });
        let audio_rate = d.rational(pid::AUDIO_SAMPLING_RATE).filter(|r| r.1 > 0 && r.0 > 0).map(|r| (r.0 / r.1) as u32).or_else(|| summary_rate(d));
        // A SampleRate that isn't a whole number a second is a picture rate, not the media's. A
        // whole one may be stored unreduced, such as 88200/2.
        let whole_rate = (file_rate.0 > 0 && file_rate.1 > 0 && file_rate.0 % file_rate.1 == 0).then(|| (file_rate.0 / file_rate.1) as u32);
        let mut rate_known = audio_rate.is_some() || whole_rate.is_some();
        let mut s = Source {
            key,
            name: self.name(mob, pid::MOB_NAME).unwrap_or_default(),
            kind: seg_kind,
            path,
            channel,
            channels: if channel.is_some() { 1 } else { file_channels },
            file_channels,
            width: d.u32(pid::STORED_WIDTH).unwrap_or(0),
            height: if matches!(layout, 1 | 3) { stored_h.saturating_mul(2) } else { stored_h },
            frame_rate: if seg_kind == CKind::Picture { fr } else { FrameRate::FPS_25 },
            sample_rate: audio_rate.or(whole_rate).unwrap_or(file_rate.0 as u32),
            bits: d.u32(pid::QUANTIZATION_BITS).unwrap_or(16).clamp(8, 32) as u16,
            length,
            offset: Tick::ZERO,
            start_tc: tc.map(|t| t.0),
            tc_rate: tc.map(|t| t.1).unwrap_or(fr),
            embedded: None,
            markers: Arc::default(),
            nested: None,
        };
        if s.kind == CKind::Sound {
            s.frame_rate = FrameRate::FPS_25;
            if let Some(audio) = self.embedded_audio(id) {
                s.embedded = Some(audio.data);
                if let Some((ch, sr, bits)) = audio.format {
                    let ch = u32::from(ch);
                    // The WAVE file can have fewer channels than the descriptor says.
                    s.channel = s.channel.filter(|_| ch > 1).map(|c| c.min(ch - 1));
                    s.file_channels = ch;
                    s.channels = if s.channel.is_some() { 1 } else { ch };
                    s.sample_rate = sr;
                    s.bits = bits;
                    rate_known = true;
                }
            } else if (!rate_known || s.sample_rate < MIN_AUDIO_RATE)
                && let Some(sr) = (self.deferred_rate)(&id)
            {
                s.sample_rate = sr;
                rate_known = true;
            }
        }
        if s.kind == CKind::Picture && s.width == 0 {
            s.width = 1920;
            s.height = 1080;
        }
        let i = self.doc.sources.len();
        if let Some(refs) = &mut self.references
            && mob.class == cls::SOURCE_MOB
            && id != [0; 32]
        {
            refs.insert(i, super::FileReference { file_package_umid: package_umid(id), source_slot: slot_id });
        }
        if !rate_known {
            self.picture_rated.insert(i);
        }
        self.doc.sources.push(s);
        self.sources.insert(skey, i);
        Some((i, start))
    }
}

/// Drop `t` from the front of a track's items (slot origin).
fn trim_front(items: &mut Vec<CItem>, mut t: Tick) {
    while t > Tick::ZERO && !items.is_empty() {
        let l = items[0].len();
        if matches!(items[0], CItem::Transition(_)) {
            items.remove(0);
            continue;
        }
        if l <= t {
            items.remove(0);
            t -= l;
        } else {
            match &mut items[0] {
                CItem::Filler(x) => *x -= t,
                CItem::Clip(c) => {
                    c.len -= t;
                    c.start += t;
                }
                CItem::Transition(_) => {}
            }
            t = Tick::ZERO;
        }
    }
}

/// Make the items exactly `len` long (an operation group / selector is as long as itself). A gap that
/// would be longer than [`MAX_TIME`] is cut to it, with a warning.
fn fit(items: &mut Vec<CItem>, len: Tick, report: &mut Report) {
    if items.is_empty() {
        items.push(CItem::Filler(len));
        return;
    }
    let mut excess = CItem::total(items) - i128::from(len.0);
    if excess < 0 {
        // transitions take off, so what is missing can be longer than the component
        if -excess > i128::from(MAX_TIME.0) {
            report.warn(GAP_WARNING);
        }
        items.push(CItem::Filler(length_of(-excess)));
        return;
    }
    while excess > 0 {
        match items.last_mut() {
            Some(CItem::Filler(x)) | Some(CItem::Clip(CClip { len: x, .. })) if i128::from(x.0) > excess => {
                *x = length_of(i128::from(x.0) - excess);
                excess = 0;
            }
            Some(CItem::Transition(t)) => {
                // without the transition, the items before it no longer lose its length
                excess += i128::from(t.len.0);
                items.pop();
            }
            Some(other) => {
                excess -= i128::from(other.len().0);
                items.pop();
            }
            None => break,
        }
    }
}

/// Whether anything inside `o` is a scope reference (a nested scope used as an effect's layers).
fn refers_to_scope(o: &Obj, depth: usize) -> bool {
    if o.class == cls::SCOPE_REFERENCE {
        return true;
    }
    if depth > 32 {
        return false;
    }
    o.props.iter().any(|(_, v)| match v {
        Value::Strong(c) => refers_to_scope(c, depth + 1),
        Value::StrongVec(v) | Value::StrongSet(v, _) => v.iter().any(|c| refers_to_scope(c, depth + 1)),
        _ => false,
    })
}

fn first_clip(seg: &Obj) -> Option<&Obj> {
    if seg.class == cls::SOURCE_CLIP {
        return Some(seg);
    }
    if seg.class == cls::SEQUENCE {
        return seg.objs(pid::COMPONENTS).iter().find_map(first_clip);
    }
    // essence group (choices 0x0501) / operation group inputs
    seg.objs(0x0501).iter().find_map(first_clip).or_else(|| seg.objs(pid::INPUT_SEGMENTS).iter().find_map(first_clip))
}

fn find_class(seg: &Obj, class: Auid) -> Option<&Obj> {
    if seg.class == class {
        return Some(seg);
    }
    seg.objs(pid::COMPONENTS).iter().find_map(|c| find_class(c, class))
}

/// The sample rate in a WAVE or AIFC descriptor's summary: the header of the media file, which
/// these descriptors carry instead of a sound descriptor's AudioSamplingRate. Only the format
/// chunk is read, since a summary may end there, before any sample data.
fn summary_rate(d: &Obj) -> Option<u32> {
    let rate = if d.class == cls::WAVE_DESCRIPTOR {
        wave_rate(d.data(pid::WAVE_SUMMARY)?)?
    } else if d.class == cls::AIFC_DESCRIPTOR {
        let comm = chunk(d.data(pid::AIFC_SUMMARY)?, b"FORM", &[b"AIFC", b"AIFF"], b"COMM", u32::from_be_bytes)?;
        extended_rate(comm.get(8..18)?.try_into().ok()?)?
    } else {
        return None;
    };
    Some(rate).filter(|r| *r > 0)
}

/// The sample rate in the `fmt ` chunk of a WAVE file's header, in a RIFF, RF64 or BW64 container.
pub(super) fn wave_rate(b: &[u8]) -> Option<u32> {
    let fmt = [b"RIFF", b"RF64", b"BW64"].iter().find_map(|c| chunk(b, c, &[b"WAVE"], b"fmt ", u32::from_le_bytes))?;
    Some(u32::from_le_bytes(fmt.get(4..8)?.try_into().ok()?)).filter(|r| *r > 0)
}

/// The body of the first `id` chunk of a RIFF or IFF file of one of the given forms.
fn chunk<'b>(b: &'b [u8], container: &[u8; 4], forms: &[&[u8; 4]], id: &[u8; 4], len_of: fn([u8; 4]) -> u32) -> Option<&'b [u8]> {
    if b.get(..4)? != container || !forms.iter().any(|f| b.get(8..12) == Some(&f[..])) {
        return None;
    }
    let mut at = 12usize;
    while let Some(head) = b.get(at..at.checked_add(8)?) {
        let len = len_of(head[4..8].try_into().ok()?) as usize;
        let start = at + 8;
        if &head[..4] == id {
            return b.get(start..start.saturating_add(len).min(b.len()));
        }
        at = start.checked_add(len)?.checked_add(len & 1)?;
    }
    None
}

/// A whole sample rate from the 80-bit extended float an AIFF COMM chunk stores it as.
fn extended_rate(b: [u8; 10]) -> Option<u32> {
    let exponent = i32::from(u16::from_be_bytes([b[0], b[1]]) & 0x7FFF) - 16383;
    let mantissa = u64::from_be_bytes(b[2..].try_into().ok()?);
    if b[0] & 0x80 != 0 || !(0..32).contains(&exponent) {
        return None;
    }
    u32::try_from(mantissa >> (63 - exponent)).ok()
}

/// The sample rate most of a composition's sound clips play at, when any is an audio rate.
/// Sources in `picture_rated` have no known rate and don't count.
fn media_rate(comp: &Composition, sources: &[Source], picture_rated: &HashSet<usize>) -> Option<u32> {
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for t in comp.tracks.iter().filter(|t| t.kind == CKind::Sound) {
        for item in &t.items {
            if let CItem::Clip(c) = item
                && !picture_rated.contains(&c.source)
                && let Some(s) = sources.get(c.source)
                && s.kind == CKind::Sound
                && s.sample_rate >= MIN_AUDIO_RATE
            {
                *counts.entry(s.sample_rate).or_default() += 1;
            }
        }
    }
    counts.into_iter().max_by_key(|&(rate, n)| (n, rate)).map(|(rate, _)| rate)
}

/// The lowest rate read as an audio sample rate rather than a picture edit rate.
const MIN_AUDIO_RATE: u32 = 8000;

/// The components of the segment of an event slot that are markers.
fn marker_events(seg: &Obj) -> impl Iterator<Item = &Obj> {
    let events = if seg.class == cls::SEQUENCE { seg.objs(pid::COMPONENTS) } else { std::slice::from_ref(seg) };
    #[cfg(test)]
    crate::growth_tests::count(size_of_val(events));
    events.iter().filter(|e| e.class == cls::COMMENT_MARKER || e.class == cls::DESCRIPTIVE_MARKER || e.get(pid::POSITION).is_some())
}

fn markers_of(seg: &Obj, rate: (i64, i64)) -> Vec<CMarker> {
    marker_events(seg)
        .map(|e| {
            let tags = tagged_values(e, pid::COMPONENT_USER_COMMENTS);
            let tag = |n: &str| tags.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
            let comment = e.string(pid::COMMENT).unwrap_or_default();
            let start = units_to_ticks(e.i64(pid::POSITION).unwrap_or(0), rate.0, rate.1);
            CMarker {
                start,
                duration: units_to_ticks(e.i64(pid::LENGTH).unwrap_or(0).max(0), rate.0, rate.1),
                name: tag("Name").unwrap_or_else(|| comment.clone()),
                comment: tag("Comment").unwrap_or_else(|| if tags.is_empty() { String::new() } else { comment.clone() }),
                color: tag("Color"),
            }
        })
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn locator_path(url: &str) -> String {
    if url.contains("://") { craft_timeline::path::file_url_to_path(url) } else { craft_timeline::path::decode_uri_path(url) }
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    fn transition(len: Tick) -> CItem {
        CItem::Transition(CTransition { len, cut: Tick::ZERO, effect: String::new() })
    }

    /// `items` after [`fit`] to `len`, and whether it warned of a gap that is too long.
    fn fitted(mut items: Vec<CItem>, len: i64) -> (Vec<CItem>, bool) {
        let mut report = Report::default();
        fit(&mut items, Tick(len), &mut report);
        (items, report.mentions(GAP_WARNING))
    }

    #[test]
    fn long_items_and_long_transitions_cancel_out() {
        // 129 items of the time limit are longer than an `i64` holds
        let mut items = vec![CItem::Filler(MAX_TIME); 129];
        items.extend(vec![transition(MAX_TIME); 129]);
        items.push(CItem::Filler(Tick(10)));
        assert_eq!(fitted(items.clone(), 10), (items.clone(), false));
        let mut longer = items.clone();
        longer.push(CItem::Filler(Tick(5)));
        assert_eq!(fitted(items, 15), (longer, false));
    }

    #[test]
    fn the_gap_after_long_transitions_stays_within_the_time_limit() {
        let items = vec![transition(MAX_TIME); 129];
        let mut expected = items.clone();
        expected.push(CItem::Filler(MAX_TIME));
        assert_eq!(fitted(items, 5), (expected, true));
    }

    #[test]
    fn items_cut_past_a_transition_have_the_length_of_the_component() {
        let [first, last] = [10, 8].map(|len| CItem::Filler(Tick(len)));
        let items = vec![first.clone(), transition(Tick(3)), last];
        assert_eq!(fitted(items.clone(), 5), (vec![CItem::Filler(Tick(5))], false));
        assert_eq!(fitted(items, 9), (vec![first, transition(Tick(3)), CItem::Filler(Tick(2))], false));
    }
}

#[cfg(test)]
mod locator_tests {
    use super::locator_path;

    #[test]
    fn decodes_relative_locator_escapes_without_losing_remote_authorities() {
        assert_eq!(locator_path("Audio%20Files/Di%C3%A1logo%20%231.wav"), "Audio Files/Diálogo #1.wav");
        assert_eq!(locator_path("file:///tmp/a%20b.wav"), "/tmp/a b.wav");
        assert_eq!(locator_path("file://server/share/a.wav"), "//server/share/a.wav");
        assert_eq!(locator_path("https://example.com/a%20b.wav"), "https://example.com/a%20b.wav");
    }
}
