//! AAF objects → composition model.

use std::collections::{BTreeMap, HashMap, HashSet};

use craft_timeline::{FrameRate, Tick};

use super::ids::{cls, ddef, def, pid};
use super::store::{self, Auid, Obj, Value, rational_of, utf16_of};
use crate::model::{CClip, CItem, CKind, CMarker, CTrack, CTransition, Composition, Document, Gain, Source, TrackMix, units_to_ticks};
use crate::{Error, Report, Result};

type MobId = [u8; 32];

const FIRST_INPUT: &str = "effects other than audio gain are not imported (their first input is used)";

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
pub(super) fn compose_gain(inner: &Gain, outer: &Gain) -> Option<Gain> {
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

/// The gain an audio gain operation `len` long applies, when it can be read.
pub(super) fn amplitude(og: &Obj, len: Tick) -> Option<Gain> {
    parameter(og, len, def::PARAM_AMPLITUDE)
}

/// The position a pan operation `len` long gives, when it can be read and lies between left and right.
pub(super) fn pan(og: &Obj, len: Tick) -> Option<Gain> {
    let inside = |v: f64| (0.0..=1.0).contains(&v);
    parameter(og, len, def::PARAM_PAN).filter(|pan| match pan {
        Gain::Constant(v) => inside(*v),
        Gain::Varying { points, .. } => points.iter().all(|p| inside(p.1)),
    })
}

fn parameter(og: &Obj, len: Tick, id: Auid) -> Option<Gain> {
    let p = og.objs(pid::PARAMETERS).iter().find(|p| p.auid(pid::PARAMETER_DEFINITION) == Some(id))?;
    if p.class == cls::CONSTANT_VALUE {
        return p.data(pid::CONSTANT_VALUE).and_then(indirect_f64).map(Gain::Constant);
    }
    if p.class == cls::VARYING_VALUE {
        let linear = p.weak_key(pid::INTERPOLATION).and_then(|k| <Auid>::try_from(k).ok()) != Some(def::INTERP_CONSTANT);
        let points: Vec<(Tick, f64)> = p
            .objs(pid::POINT_LIST)
            .iter()
            .filter_map(|cp| {
                let ((n, d), v) = control_point(cp)?;
                Some((Tick((len.0 as i128 * n as i128 / d as i128).clamp(-(1i128 << 56), 1i128 << 56) as i64), v))
            })
            .collect();
        return (!points.is_empty()).then_some(Gain::Varying { linear, points });
    }
    None
}

/// Whether [`amplitude`] or [`pan`] follows an operation as stored: each point can be read, and the shape between
/// them is one that [`Gain`] has.
pub(super) fn follows_lines(og: &Obj) -> bool {
    let lines = og.objs(pid::PARAMETERS).iter().filter(|p| p.class == cls::VARYING_VALUE);
    lines.filter(|p| matches!(p.auid(pid::PARAMETER_DEFINITION), Some(def::PARAM_AMPLITUDE | def::PARAM_PAN))).all(|p| {
        let shape = p.weak_key(pid::INTERPOLATION).and_then(|k| <Auid>::try_from(k).ok());
        matches!(shape, Some(def::INTERP_LINEAR | def::INTERP_CONSTANT)) && p.objs(pid::POINT_LIST).iter().all(|cp| control_point(cp).is_some())
    })
}

/// A control point's time, as a fraction of its line, and value.
fn control_point(cp: &Obj) -> Option<((i64, i64), f64)> {
    let time = cp.rational(pid::CP_TIME).filter(|r| r.1 != 0)?;
    Some((time, cp.data(pid::CP_VALUE).and_then(indirect_f64)?))
}

/// The effect name a Craft app stored on a transition's operation.
pub(super) fn stored_effect(og: &Obj) -> Option<String> {
    tagged_values(og, pid::COMPONENT_USER_COMMENTS).into_iter().find(|(k, _)| k == "FilmCraft Effect").map(|(_, v)| v)
}

/// Whether an operation applies gain. Older Craft writers used the MonoAudioPan ID for it, with a
/// single Amplitude parameter. Real pan automation must never change clip gain.
pub(super) fn is_gain(og: &Obj) -> bool {
    let op = og.weak_key(pid::OPERATION).and_then(|k| <Auid>::try_from(k).ok());
    let legacy = matches!(og.objs(pid::PARAMETERS), [p] if p.auid(pid::PARAMETER_DEFINITION) == Some(def::PARAM_AMPLITUDE));
    op == Some(def::MONO_AUDIO_GAIN) || (op == Some(def::MONO_AUDIO_PAN) && legacy)
}

/// Whether an operation pans.
pub(super) fn is_pan(og: &Obj) -> bool {
    og.weak_key(pid::OPERATION).and_then(|k| <Auid>::try_from(k).ok()) == Some(def::MONO_AUDIO_PAN) && !is_gain(og)
}

/// Whether a sequence of one operation holds, further in, a sequence of several components. The
/// operations between are then around the whole track too.
pub(super) fn wraps_track(seq: &Obj) -> bool {
    let mut item = seq;
    for _ in 0..32 {
        let inner = if item.class == cls::SEQUENCE { item.objs(pid::COMPONENTS) } else { item.objs(pid::INPUT_SEGMENTS) };
        item = match inner {
            [one] if item.class == cls::SEQUENCE && one.class != cls::OPERATION_GROUP => return false,
            _ if item.class == cls::SEQUENCE && inner.len() != 1 => return true,
            [first, ..] => first,
            [] => return false,
        };
        if item.class != cls::SEQUENCE && item.class != cls::OPERATION_GROUP {
            return false;
        }
    }
    false
}

/// A gain with every level a number of 0 or more.
pub(super) fn usable(gain: Gain) -> Option<Gain> {
    let level = |g: f64| g.is_finite() && g >= 0.0;
    match &gain {
        Gain::Constant(g) => level(*g),
        Gain::Varying { points, .. } => points.iter().all(|p| level(p.1)),
    }
    .then_some(gain)
}

/// The two inputs of an operation that joins a left and a right channel, both as long as it is.
fn channel_pair(og: &Obj) -> Option<[&Obj; 2]> {
    let op = og.weak_key(pid::OPERATION).and_then(|k| <Auid>::try_from(k).ok());
    match og.objs(pid::INPUT_SEGMENTS) {
        [left, right] if op == Some(def::CHANNEL_COMBINER) && [left, right].iter().all(|i| len_of(i) == len_of(og)) => Some([left, right]),
        _ => None,
    }
}

/// The right channel of each sound track that joins two mono channels, by its composition and its
/// place in it.
pub(super) type RightChannels = HashMap<(usize, usize), CTrack>;

/// Each sound track's own gain and pan, by its composition and its place in it.
pub(super) type TrackMixes = HashMap<(usize, usize), TrackMix>;

struct R<'a> {
    /// Set to read the tracks' own gain and pan apart from their clips'.
    track_mixes: Option<&'a mut TrackMixes>,
    /// Set to read both channels of the tracks that join two.
    right_channels: Option<&'a mut RightChannels>,
    /// The input of a joined pair being read: 0 is the left one.
    side: usize,
    /// The number of joined pairs met in the track so far.
    pairs: u32,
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
}

struct NestClip<'a> {
    mob_id: MobId,
    slot_id: u32,
    rate: (i64, i64),
    kind: CKind,
    name: String,
    mob: &'a Obj,
}

/// Compositions nested deeper than this are read as gaps.
const MAX_NESTING: usize = 16;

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
    document(&root, options, report, None, &|_| None, Extras { references, ..Default::default() }, |_, _, _| {})
}

/// What [`document`] fills in beside the document, when it is given.
#[derive(Default)]
pub(super) struct Extras<'a> {
    pub references: Option<&'a mut BTreeMap<usize, super::FileReference>>,
    pub track_mixes: Option<&'a mut TrackMixes>,
    pub right_channels: Option<&'a mut RightChannels>,
}

/// Visit the concrete file source behind each model source index, including nested edits.
pub(super) fn document(
    root: &Obj,
    options: &super::ReadOptions,
    report: &mut Report,
    deferred: Option<&HashMap<MobId, usize>>,
    deferred_rate: &dyn Fn(&MobId) -> Option<u32>,
    extras: Extras<'_>,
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
        track_mixes: extras.track_mixes,
        right_channels: extras.right_channels,
        side: 0,
        pairs: 0,
        report,
        deferred,
        deferred_rate,
        options: *options,
        mobs,
        essence,
        references: extras.references,
        doc: Document::default(),
        sources: HashMap::new(),
        nests: HashMap::new(),
        open: Vec::new(),
        picture_rated: HashSet::new(),
        assumed_rate: HashSet::new(),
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

fn rate_of(o: &Obj, p: u16) -> Option<(i64, i64)> {
    o.rational(p).filter(|r| r.0 > 0 && r.1 > 0)
}

impl R<'_> {
    /// The composition `c`, and whether its audio sample rate was found rather than assumed.
    fn composition(&mut self, c: &Obj, slot: Option<u32>) -> (Composition, bool) {
        let name = c.string(pid::MOB_NAME).unwrap_or_else(|| "Sequence".into());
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
                    // A nested composition's tracks are read as its clips play them.
                    let own = ckind == CKind::Sound && slot.is_none() && self.open.len() <= 1;
                    let seg = if own { self.track_mix(seg, whole, units_to_ticks(origin.max(0), er.0, er.1), comp.tracks.len()) } else { seg };
                    for layer in if layered { layers } else { vec![seg] } {
                        // A nested composition is read in the middle of the track that plays it, whose count goes on after.
                        let outer = std::mem::take(&mut self.pairs);
                        let mut items = self.segment(layer, er, ckind, 0);
                        let right = if own && self.pairs > 0 { self.right_channel(layer, er, &items) } else { None };
                        self.pairs = outer;
                        if layered {
                            fit(&mut items, whole);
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
                        let number = if number > 0 && !layered { number } else { n };
                        if let (Some(mut items), Some(rights)) = (right, self.right_channels.as_deref_mut()) {
                            if origin > 0 {
                                trim_front(&mut items, units_to_ticks(origin, er.0, er.1));
                            }
                            let track = CTrack { kind: ckind, name: name.clone(), number, channels, items };
                            rights.insert((self.doc.compositions.len(), comp.tracks.len()), track);
                        }
                        comp.tracks.push(CTrack { kind: ckind, name, number, channels, items });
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
                let effect = og.and_then(stored_effect).unwrap_or_else(|| {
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
                let inputs = c.objs(pid::INPUT_SEGMENTS);
                let Some(input) = inputs.first() else {
                    self.report.info("an effect without input was imported as a gap");
                    return vec![CItem::Filler(len)];
                };
                let wanted = self.right_channels.is_some() && kind == CKind::Sound && self.open.len() <= 1;
                let pair = if wanted { channel_pair(c) } else { None };
                let gain = if is_gain(c) {
                    let gain = amplitude(c, len);
                    if gain.is_none() {
                        self.report.warn("audio gain with an unreadable or missing amplitude was bypassed");
                    }
                    gain
                } else {
                    if pair.is_some() {
                        self.pairs = self.pairs.saturating_add(1);
                    } else {
                        self.report.warn(FIRST_INPUT);
                    }
                    None
                };
                let mut items = self.segment(pair.map_or(input, |p| p[self.side]), rate, kind, depth);
                // the operation's length rules
                fit(&mut items, len);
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
                        // Silence has no level to lose.
                        items if !items.iter().any(|i| matches!(i, CItem::Clip(_))) => {}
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
                        fit(&mut items, len);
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
                        fit(&mut items, len);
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

    /// The right channel of a track whose left one gave `left`, both of mono sources. Where only
    /// one side has a clip, the other has a gap.
    fn right_channel(&mut self, seg: &Obj, rate: (i64, i64), left: &[CItem]) -> Option<Vec<CItem>> {
        let pairs = self.pairs;
        let before = std::mem::take(self.report);
        self.side = 1;
        let items = self.segment(seg, rate, CKind::Sound, 0);
        self.side = 0;
        // Both reads go through what the channels share, so only what is new is added.
        let found = std::mem::replace(self.report, before);
        for e in found.entries {
            if !self.report.entries.iter().any(|b| b.level == e.level && b.message == e.message) {
                self.report.entries.push(e);
            }
        }
        let mono = |i: &CItem| match i {
            CItem::Clip(c) => self.doc.sources.get(c.source).is_some_and(|s| s.channels == 1),
            _ => true,
        };
        if left.iter().chain(&items).all(mono) {
            return Some(items);
        }
        for _ in 0..pairs {
            self.report.warn(FIRST_INPUT);
        }
        None
    }

    /// The track under the gain and pan operations around the whole of it, which are kept apart.
    /// `track` is its place in the composition, and what lies before `origin` isn't shown.
    fn track_mix<'o>(&mut self, mut seg: &'o Obj, whole: Tick, origin: Tick, track: usize) -> &'o Obj {
        if self.track_mixes.is_none() {
            return seg;
        }
        let mut mix = TrackMix::default();
        let mut panned = false;
        while seg.class == cls::OPERATION_GROUP
            && (is_gain(seg) || is_pan(seg))
            && let [input] = seg.objs(pid::INPUT_SEGMENTS)
            && len_of(input) == len_of(seg)
        {
            if !follows_lines(seg) {
                self.report.warn("a track's gain or pan line was read as straight between the points that could be read");
            }
            if is_gain(seg) {
                match (amplitude(seg, whole).and_then(usable), &mix.gain) {
                    (None, _) => self.report.warn("track gain with an unreadable or missing amplitude was bypassed"),
                    (gain, None) => mix.gain = gain,
                    (Some(inner), Some(outer)) => match compose_gain(&inner, outer) {
                        Some(both) => mix.gain = Some(both),
                        None => {
                            self.report.warn("nested track gains could not be combined; the inner gain was kept");
                            mix.gain = Some(inner);
                        }
                    },
                }
            } else {
                match pan(seg, whole) {
                    // The Edit Protocol: pans aren't nested, and the top-level one applies.
                    _ if panned => self.report.warn("a track pan inside another was bypassed"),
                    None => self.report.warn("track pan with an unreadable or missing position was bypassed"),
                    pan => mix.pan = pan,
                }
                panned = true;
            }
            seg = match input.objs(pid::COMPONENTS) {
                [one] if input.class == cls::SEQUENCE && len_of(one) == len_of(input) && wraps_track(input) => one,
                _ => input,
            };
        }
        for line in [&mut mix.gain, &mut mix.pan] {
            if let Some(Gain::Varying { points, .. }) = line {
                points.iter_mut().for_each(|p| p.0 = Tick(p.0.0.saturating_sub(origin.0)));
            }
        }
        if mix != TrackMix::default()
            && let Some(mixes) = self.track_mixes.as_deref_mut()
        {
            mixes.insert((self.doc.compositions.len(), track), mix);
        }
        seg
    }

    fn clip(&mut self, c: &Obj, rate: (i64, i64), kind: CKind, master_key: Option<String>) -> CItem {
        let len = units_to_ticks(len_of(c), rate.0, rate.1);
        let tagged_name = tagged_values(c, pid::COMPONENT_USER_COMMENTS).into_iter().find(|(k, _)| k == "Clip Name").map(|(_, v)| v);
        let (Some(id), Some(slot)) = (c.mob_id(pid::SOURCE_ID), c.u32(pid::SOURCE_MOB_SLOT_ID)) else { return CItem::Filler(len) };
        let name = if self.options.infer_clip_name {
            tagged_name.or_else(|| self.mobs.get(&id).and_then(|mob| mob.string(pid::MOB_NAME)))
        } else {
            tagged_name
        }
        .unwrap_or_default();
        if id == [0; 32] {
            return CItem::Filler(len);
        }
        if let Some(mob) = self.mobs.get(&id).copied().filter(|m| m.class == cls::COMPOSITION_MOB) {
            return self.nest_clip(c, NestClip { mob, mob_id: id, slot_id: slot, rate, kind, name });
        }
        let source_rate = self
            .mobs
            .get(&id)
            .and_then(|mob| mob.objs(pid::SLOTS).iter().find(|s| s.u32(pid::SLOT_ID) == Some(slot)))
            .and_then(|s| rate_of(s, pid::EDIT_RATE))
            .unwrap_or(rate);
        let source_rate = if self.options.source_slot_rate { source_rate } else { rate };
        let start = units_to_ticks(c.i64(pid::START_TIME).unwrap_or(0), source_rate.0, source_rate.1);
        match self.resolve(id, slot, start, kind, master_key, 0) {
            Some((source, t)) => CItem::Clip(CClip { len, source, start: t, gain: None, name }),
            None => CItem::Filler(len),
        }
    }

    /// A source clip that points at a composition: a nested sequence (Premiere Pro writes its
    /// nested sequences this way). The composition is read once, however many clips use it.
    fn nest_clip(&mut self, c: &Obj, clip: NestClip<'_>) -> CItem {
        let NestClip { mob, mob_id: id, slot_id, rate, kind, name } = clip;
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
                let length = comp
                    .tracks
                    .iter()
                    .map(|t| {
                        Tick(t.items.iter().fold(0i64, |a, i| {
                            if matches!(i, CItem::Transition(_)) { a.saturating_sub(i.len().0) } else { a.saturating_add(i.len().0) }
                        }))
                    })
                    .max()
                    .unwrap_or(Tick::ZERO);
                let channels = if kind == CKind::Sound { 2 } else { 0 };
                let s = Source {
                    key: format!("composition:{}", hex(&id)),
                    name: comp.name.clone(),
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
                    markers: Vec::new(),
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
        CItem::Clip(CClip { len, source, start, gain: None, name })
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
            let markers = mob
                .objs(pid::SLOTS)
                .iter()
                .filter(|s| s.class == cls::EVENT_MOB_SLOT)
                .flat_map(|s| s.strong(pid::SEGMENT).map(|g| markers_of(g, rate_of(s, pid::EVENT_EDIT_RATE).unwrap_or(rate))).unwrap_or_default())
                .collect::<Vec<_>>();
            let r = self.resolve(next, next_slot, start + inner, kind, Some(key), depth + 1)?;
            let src = &mut self.doc.sources[r.0];
            if src.markers.is_empty() {
                src.markers = markers;
            }
            if src.name.is_empty()
                && let Some(n) = mob.string(pid::MOB_NAME)
            {
                src.name = n;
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
            .find_map(|l| l.string(pid::URL_STRING))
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
            name: mob.string(pid::MOB_NAME).unwrap_or_default(),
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
            markers: Vec::new(),
            nested: None,
        };
        if s.kind == CKind::Sound {
            s.frame_rate = FrameRate::FPS_25;
            if let Some(data) = self.essence.get(&id) {
                s.embedded = Some(data.to_vec());
                // embedded essence may be a whole WAVE / AIFF file
                let pcm = if self.options.permissive_pcm { craft_audio::essence_pcm::parse_wav(data) } else { crate::pcm::parse_wav(data) };
                if let Some((pcm, ch, sr, bits)) = pcm {
                    s.embedded = Some(pcm);
                    s.file_channels = ch as u32;
                    s.channels = if s.channel.is_some() { 1 } else { ch as u32 };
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

/// Make the items exactly `len` long (an operation group / selector is as long as itself).
fn fit(items: &mut Vec<CItem>, len: Tick) {
    let total = Tick(
        items.iter().fold(0i64, |a, i| if matches!(i, CItem::Transition(_)) { a.saturating_sub(i.len().0) } else { a.saturating_add(i.len().0) }),
    );
    if total == len || items.is_empty() {
        if items.is_empty() {
            items.push(CItem::Filler(len));
        }
        return;
    }
    if total < len {
        items.push(CItem::Filler(len - total));
        return;
    }
    let mut excess = total - len;
    while excess > Tick::ZERO {
        match items.last_mut() {
            Some(CItem::Filler(x)) | Some(CItem::Clip(CClip { len: x, .. })) if *x > excess => {
                *x -= excess;
                excess = Tick::ZERO;
            }
            Some(CItem::Transition(_)) => {
                items.pop();
            }
            Some(other) => {
                excess -= other.len();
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

pub(super) fn markers_of(seg: &Obj, rate: (i64, i64)) -> Vec<CMarker> {
    let events: Vec<&Obj> = if seg.class == cls::SEQUENCE { seg.objs(pid::COMPONENTS).iter().collect() } else { vec![seg] };
    events
        .into_iter()
        .filter(|e| e.class == cls::COMMENT_MARKER || e.class == cls::DESCRIPTIVE_MARKER || e.get(pid::POSITION).is_some())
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
