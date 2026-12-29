//! OMF 2.0 objects (Bento) → composition model.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use craft_timeline::{FrameRate, Tick};

use super::bento::{Container, MAX_VALUE_BYTES, Seg, Text, text};
use crate::model::{
    CClip, CItem, CKind, CTrack, CTransition, Composition, Document, Gain, MAX_TIME, Source, apply_gain, length_of, ticks_to_units, units_to_ticks,
};
use crate::names::{NAME_WARNING, Names};
use crate::{Error, Report, Result};

type Uid = [u8; 12];

const MAX_REFERENCE_VISITS: usize = 65_536;

/// The most ticks that rounding moves a time that was added up on the way through the mobs of a source clip.
/// It is less than an edit unit at every rate that a file can have.
const MAX_ROUNDING: Tick = Tick(16);

/// A source-clip search stopped at its work limit.
#[derive(Clone, Copy, Debug)]
struct SearchLimit;

/// A nested scope during a source-clip search. Each visit to a scope makes a new one, so a scope and a slot
/// also stand for all the scopes around them.
struct SearchScope {
    /// Different for each visit.
    visit: usize,
    object: u32,
    slots: Vec<Option<u32>>,
    /// The scope around this one, and its slot that this one is in. `None` when a reference in here cannot
    /// name a slot there.
    outer: Option<SearchPlace>,
}

/// A scope, and the slot in it that a source-clip search is in.
type SearchPlace = (Rc<SearchScope>, usize);

/// A component that a source-clip search has not visited yet.
struct SearchEntry {
    /// `None` for a reference that is not resolved.
    component: Option<u32>,
    /// The place of the innermost scope whose slots a reference in the component can name.
    place: Option<SearchPlace>,
    /// Whether the component is in an effect.
    in_effect: bool,
    /// Where the component starts in the slot that is searched, in edit units. `None` when that is not known,
    /// and in a search for the first clip.
    start: Option<i128>,
}

/// The time that a source-clip search is for, in edit units from the start of the searched slot.
#[derive(Default)]
struct SearchWindow {
    /// `None` for the first clip, wherever it starts.
    at: Option<i128>,
    /// The search has the same outcome for each time from here...
    from: i128,
    /// ...up to here. `None` when there is no end.
    until: Option<i128>,
    /// Where the innermost component around the one that is visited says that it ends.
    around: Option<i128>,
    /// Where the last transition ends that starts at or before `from`. `None` when there is none.
    transition_end: Option<i128>,
}

impl SearchWindow {
    /// Leaves only the times from `from` up to `until` in the window.
    fn narrow(&mut self, from: i128, until: Option<i128>) {
        self.from = self.from.max(from);
        self.until = [self.until, until].into_iter().flatten().min();
    }
}

/// Where the components of a sequence are, for searches for one time. Times are in edit units from the start of
/// the sequence.
#[derive(Default)]
struct SequenceParts {
    /// The components whose start is known, without the transitions. Each one ends where the next one starts, and
    /// the last one has no end.
    known: Vec<SequencePart>,
    /// The components after one whose length cannot be read.
    rest: Vec<Option<u32>>,
}

struct SequencePart {
    component: Option<u32>,
    start: i64,
    /// Where the component is the one that plays: later than `start` when the one before it starts later still.
    from: i64,
    /// Where the last transition before it ends, also when a short component is in between. `None` when there is none.
    transition_end: Option<i64>,
}

impl SequenceParts {
    /// Queues the component that `sequence` has at the time of `window`. The time of `rest` is not known, so it is
    /// queued after the last component. As in [`R::queue_sequence`], only a component at the start gets a place.
    fn queue(&self, sequence: &SearchEntry, (at, origin): (i128, i128), window: &mut SearchWindow, todo: &mut Vec<SearchEntry>) {
        let in_effect = sequence.in_effect;
        let next = self.known.partition_point(|part| origin + i128::from(part.from) <= at);
        if next == self.known.len() {
            todo.extend(self.rest.iter().rev().map(|&component| SearchEntry { component, place: None, in_effect, start: None }));
        }
        if let Some(part) = next.checked_sub(1).map(|last| &self.known[last]) {
            let until = self.known.get(next).map(|next| origin + i128::from(next.from));
            window.narrow(origin + i128::from(part.from), until);
            window.transition_end = window.transition_end.max(part.transition_end.map(|end| origin + i128::from(end)));
            let place = sequence.place.as_ref().filter(|_| part.start == 0).cloned();
            todo.push(SearchEntry { component: part.component, place, in_effect, start: Some(origin + i128::from(part.start)) });
        }
    }
}

/// Most components that [`R::sequences`] keeps: many sequences can name one long list, stored once in the file.
const MAX_INDEXED_COMPONENTS: usize = 1 << 20;

/// A source clip that a search found.
#[derive(Clone, Copy)]
struct FoundClip {
    clip: u32,
    /// Where it starts in the searched slot, in edit units. Zero when that is not known.
    start: i128,
    /// Whether it is in an effect.
    in_effect: bool,
}

/// What the slot of a master mob has at one time.
#[derive(Clone, Copy)]
struct MasterPiece {
    found: std::result::Result<Option<FoundClip>, SearchLimit>,
    /// Where something else follows, in edit units from the start of the slot.
    until: Option<i128>,
    /// Up to where a transition would play there. `None` when there is none.
    transition_end: Option<i128>,
}

/// Counts one more reference of a source-clip search.
fn spend(queued: &mut usize, max_pending: usize) -> std::result::Result<(), SearchLimit> {
    *queued = queued.saturating_add(1);
    if *queued > max_pending { Err(SearchLimit) } else { Ok(()) }
}

struct R<'a, 'b> {
    c: &'b Container<'a>,
    report: &'b mut Report,
    /// big-endian values ("MM"); "II" files are little-endian
    be: bool,
    mobs: HashMap<Uid, u32>,
    /// Where the embedded audio of each file mob is in the file.
    media: HashMap<Uid, &'b [Seg]>,
    /// The audio that sources took from `media`, by its place, or the warning when it was left out:
    /// many media objects can name the same bytes.
    audio: HashMap<&'b [Seg], std::result::Result<EmbeddedAudio, &'static str>>,
    /// Bytes of embedded audio left to read.
    audio_room: usize,
    /// The channels, sample rate and bits in each `WAVD` or `AIFD` summary that sources use, by its place.
    summaries: HashMap<&'b [Seg], Option<(u32, u32, u16)>>,
    doc: Document,
    sources: HashMap<(Uid, u32, String), usize>,
    /// Composition, slot, and component visits left for the document.
    budget: usize,
    /// Effect slots and gain points left for the document. A visit to an effect spends one unit of
    /// `budget`, whatever the length of its lists.
    effect_budget: usize,
    /// Outcome of the source-clip search under each segment: deterministic, so it is made once.
    clip_search: HashMap<u32, std::result::Result<Option<u32>, SearchLimit>>,
    /// The parts of the segments of master mobs that clips use, by their start.
    master_pieces: HashMap<u32, BTreeMap<i128, MasterPiece>>,
    /// The sequences in master mobs that clips use, so their lists are not read for every part.
    sequences: HashMap<u32, Rc<SequenceParts>>,
    /// Components kept in all of `sequences`.
    components_kept: usize,
    /// Visits and queued references left for source-clip searches over the whole document:
    /// distinct roots over one shared graph would otherwise each search it in full.
    search_budget: usize,
    /// Visited and listed components left for timecode searches over the whole document.
    timecode_budget: usize,
    slots: SlotIndex,
    /// Slots left to read from the slot lists of the mobs clips refer to. The index can drop a mob, and
    /// its list is then read again.
    slot_budget: usize,
    /// The timecode of each tape mob that sources refer to, `None` for one without a timecode: many sources
    /// can share one tape, whose slot list is read once.
    tape_timecodes: HashMap<u32, Option<TapeTimecode>>,
    /// References left to read from the lists that show which mobs a composition uses, and from the
    /// locator lists of media.
    reference_budget: usize,
    names: Names,
    /// The (source index, master mob) pairs whose name was read, also when there was none, with the
    /// smallest depth at which that was.
    names_read: HashMap<(usize, u32), usize>,
    /// For each source with the name of a master mob, how deep that mob is in the chain from the clip, and
    /// the mob.
    named_at: HashMap<usize, (usize, u32)>,
    /// Whether any reference failed to resolve to an existing object.
    unresolved: Cell<bool>,
    /// How long the clip that is resolved can be. [`R::resolve`] makes it shorter when something else follows in
    /// a master mob.
    room: Tick,
    /// The nested scopes around the component that is read, the outermost first.
    scopes: Vec<Scope>,
}

/// A nested scope (`NEST`) while one of its slots is read.
struct Scope {
    slots: Vec<Option<u32>>,
    /// The slot that is read. A scope reference in it can name the slots before it.
    at: usize,
    /// Where the component that is read starts in that slot, in edit units: the sum of rounded times can miss zero.
    /// `None` when that is not known.
    start: Option<i64>,
}

/// Embedded PCM, which all sources of the same bytes share.
#[derive(Clone)]
struct EmbeddedAudio {
    pcm: Arc<[u8]>,
    channels: u16,
    sample_rate: u32,
    bits: u16,
}

/// Bytes of embedded audio one document may read beyond the length of its file. Audio at the same
/// place is read once, so only values that overlap in part can need more than the length.
const EXTRA_AUDIO_BYTES: usize = 16 << 20;
/// Reported when such values need more than what is left.
pub(super) const AUDIO_WARNING: &str = "embedded OMF audio overlaps too much to import completely (some of it was skipped)";
/// Reported when the bytes of embedded audio cannot be read.
const UNREADABLE_AUDIO_WARNING: &str = "embedded OMF audio that is over 16 MiB or lies outside the file was skipped";

/// The timecode of a tape, before the offset of the source on it.
#[derive(Clone, Copy)]
struct TapeTimecode {
    /// The frame the tape starts at.
    start: i64,
    fps: u16,
    /// The edit rate of the timecode's slot, which goes before `fps` when it is valid.
    edit_rate: Option<(i64, i64)>,
}

/// The slots of the mobs clips refer to, by track id, so a mob's slot list is not read for every clip.
#[derive(Default)]
struct SlotIndex {
    mobs: HashMap<u32, MobSlots>,
    /// Slots kept in all of `mobs`.
    kept: usize,
}

struct MobSlots {
    /// The first slot of each track id.
    by_track: HashMap<u32, u32>,
    /// How many slots of a source mob have sound, also those without a track id of their own. Zero for
    /// other mobs, which do not need it.
    sound: usize,
}

/// Most slots the index keeps: many mobs can name one long slot list, stored once in the file.
const MAX_INDEXED_SLOTS: usize = 1 << 20;

impl SlotIndex {
    /// Keeps `slots` for `mob`. The mobs before it are dropped when they would not fit together.
    fn insert(&mut self, mob: u32, slots: MobSlots) {
        if self.kept.saturating_add(slots.by_track.len()) > MAX_INDEXED_SLOTS {
            *self = SlotIndex::default();
        }
        self.kept += slots.by_track.len();
        self.mobs.insert(mob, slots);
    }
}

/// Slots one document may read for the mobs its clips refer to.
const MAX_SLOT_READS: usize = 4_000_000;
/// Reported when a slot list is longer than what is left of [`MAX_SLOT_READS`].
const SLOT_WARNING: &str =
    "OMF clips refer to mobs with too many slots to read them all (some clips are imported as gaps or without their source timecode)";

/// References one document may read from the lists of [`R::reference_budget`]: many objects can name one
/// long list, stored once in the file.
const MAX_REFERENCE_READS: usize = 4_000_000;
/// Reported when such a list is longer than what is left of [`MAX_REFERENCE_READS`].
const REFERENCE_WARNING: &str =
    "OMF objects refer to too many others to read them all (a nested composition can be imported as one of its own, or audio without its file path)";

/// Bytes read of a text that is compared with the names of the specification. All of them are shorter.
const MAX_KEYWORD: usize = 64;

/// Components one document may expand into timeline items; a small file can reference the same
/// sequence from many places and would otherwise multiply without bound.
const MAX_COMPONENT_VISITS: usize = 1_000_000;

/// Reported when the shared component budget runs out.
const BUDGET_WARNING: &str = "OMF composition is too large to import completely (the remaining components are dropped)";
const FADES_WARNING: &str = "clip fades were not imported";
/// Effect slots and gain points one document may read; the same effect can be named from many places.
const MAX_EFFECT_ENTRIES: usize = 4_000_000;
/// Reported when an effect or its gain needs more than what is left of [`MAX_EFFECT_ENTRIES`].
const EFFECT_WARNING: &str = "OMF effects have too many slots or gain points to import completely (some of them are left out)";
/// Reported when the gap at the end of a sequence is cut to [`MAX_TIME`].
const GAP_WARNING: &str = "an OMF sequence is too long to import completely (the gap at its end is shorter)";
/// Most components inside each other that are read.
const MAX_COMPONENT_DEPTH: usize = 32;
/// Reported when a component lies deeper than [`MAX_COMPONENT_DEPTH`].
const DEPTH_WARNING: &str = "OMF components that are nested too deeply were imported as gaps";
/// Reported when a component has a class that the reader does not know.
const CLASS_WARNING: &str = "an unsupported OMF component was imported as a gap";
/// Reported when an effect does not say what it changes.
const INPUT_WARNING: &str = "an OMF effect without an input was imported as a gap";
/// Reported when the slot that a scope reference names cannot be used in its place.
const SCOPE_WARNING: &str = "an OMF scope reference that cannot be followed was imported as a gap";
/// Most visited components, and most queued references, one source-clip search may spend.
const MAX_CLIP_SEARCH_VISITS: usize = 100_000;
const MAX_CLIP_SEARCH_PENDING: usize = 1_000_000;
/// Work all source-clip searches in one document may spend together.
const MAX_DOCUMENT_SEARCH_WORK: usize = 2_000_000;
/// Work all timecode searches in one document may spend together.
const MAX_TIMECODE_SEARCH_WORK: usize = 1_000_000;

pub(crate) fn read(bytes: &[u8], report: &mut Report) -> Result<Document> {
    read_with_budget(bytes, report, MAX_COMPONENT_VISITS)
}

fn read_with_budget(bytes: &[u8], report: &mut Report, budget: usize) -> Result<Document> {
    let perr = |m: String| Error::Parse { format: "OMF", message: m };
    let c = Container::open(bytes).map_err(perr)?;
    let class_of = |o: u32| c.field::<4>(o, "OMFI:OOBJ:ObjClass");
    let head = c.objects.keys().copied().find(|&o| class_of(o) == Some(*b"HEAD")).ok_or_else(|| perr("no OMF header object".into()))?;
    let be = match c.get(head, "OMFI:HEAD:ByteOrder").as_deref() {
        Some(b"II") => false,
        Some(b"MM") => true,
        _ => c.is_big_endian(),
    };
    let mut r = R::new(&c, report, be, budget);
    let mob_list = r.refs(head, "OMFI:HEAD:Mobs");
    let mob_list = if mob_list.is_empty() {
        c.objects.keys().copied().filter(|&o| matches!(class_of(o).as_ref(), Some(b"CMOB" | b"MMOB" | b"SMOB"))).collect()
    } else {
        mob_list
    };
    for &m in &mob_list {
        if let Some(id) = r.uid(m, "OMFI:MOBJ:MobID") {
            r.mobs.insert(id, m);
        }
    }
    let md = r.refs(head, "OMFI:HEAD:MediaData");
    let md =
        if md.is_empty() { c.objects.keys().copied().filter(|&o| matches!(class_of(o).as_ref(), Some(b"WAVE" | b"AIFC"))).collect() } else { md };
    for m in md {
        let Some(id) = r.uid(m, "OMFI:MDAT:MobID") else { continue };
        // earlier versions of this crate wrote `Data`
        let names = ["OMFI:WAVE:Data", "OMFI:AIFC:Data", "OMFI:WAVE:AudioData", "OMFI:AIFC:AudioData"];
        if let Some(value) = names.into_iter().find_map(|name| c.readable(m, name)) {
            r.media.insert(id, value);
        } else if names.into_iter().any(|name| c.has(m, name)) {
            r.report.warn(UNREADABLE_AUDIO_WARNING);
        }
    }
    let cmobs: Vec<u32> = mob_list.iter().copied().filter(|&m| class_of(m) == Some(*b"CMOB")).collect();
    let primary: Vec<u32> = r.refs(head, "OMFI:HEAD:PrimaryMobs").into_iter().filter(|m| cmobs.contains(m)).collect();
    let top: Vec<u32> = if !primary.is_empty() {
        primary
    } else {
        let mut referenced = HashSet::new();
        let mut visited = HashSet::new();
        let mut visits = 0;
        for &m in &cmobs {
            r.collect_refs(m, &mut referenced, &mut visited, &mut visits, 0);
        }
        cmobs.iter().copied().filter(|m| r.uid(*m, "OMFI:MOBJ:MobID").is_none_or(|id| !referenced.contains(&id))).collect()
    };
    for m in top {
        // every composition spends from the budget too: a list of up to 65,535 repeated entries must not yield that many
        if r.budget == 0 && !r.doc.compositions.is_empty() {
            r.report.warn(BUDGET_WARNING);
            break;
        }
        let comp = r.composition(m);
        r.doc.compositions.push(comp);
        r.budget = r.budget.saturating_sub(1);
    }
    if r.unresolved.get() {
        r.report.warn("the OMF file has references to objects it does not list (what they stand for is left out)");
    }
    if r.doc.compositions.is_empty() {
        return Err(Error::Empty);
    }
    Ok(r.doc)
}

impl<'a, 'b> R<'a, 'b> {
    /// A reader of `c`, big-endian when `be`, that may visit `budget` components.
    fn new(c: &'b Container<'a>, report: &'b mut Report, be: bool, budget: usize) -> Self {
        R {
            c,
            report,
            be,
            mobs: HashMap::new(),
            media: HashMap::new(),
            audio: HashMap::new(),
            audio_room: c.file_len().saturating_add(EXTRA_AUDIO_BYTES),
            summaries: HashMap::new(),
            doc: Document::default(),
            sources: HashMap::new(),
            budget,
            effect_budget: MAX_EFFECT_ENTRIES,
            clip_search: HashMap::new(),
            master_pieces: HashMap::new(),
            sequences: HashMap::new(),
            components_kept: 0,
            search_budget: MAX_DOCUMENT_SEARCH_WORK,
            timecode_budget: MAX_TIMECODE_SEARCH_WORK,
            slots: SlotIndex::default(),
            slot_budget: MAX_SLOT_READS,
            tape_timecodes: HashMap::new(),
            reference_budget: MAX_REFERENCE_READS,
            names: Names::new(c.file_len()),
            names_read: HashMap::new(),
            named_at: HashMap::new(),
            unresolved: Cell::new(false),
            room: Tick::ZERO,
            scopes: Vec::new(),
        }
    }

    /// The embedded audio at `value`, or the warning that says why there is none.
    fn embedded_audio(&mut self, value: &'b [Seg]) -> std::result::Result<EmbeddedAudio, &'static str> {
        if let Some(known) = self.audio.get(value) {
            return known.clone();
        }
        let audio = self.read_audio(value);
        self.audio.insert(value, audio.clone());
        audio
    }

    fn read_audio(&mut self, value: &[Seg]) -> std::result::Result<EmbeddedAudio, &'static str> {
        // counted before a value of several parts is put together
        let len = Container::value_len(value).map_err(|_| UNREADABLE_AUDIO_WARNING)?;
        self.audio_room = self.audio_room.checked_sub(len).ok_or(AUDIO_WARNING)?;
        let bytes = self.c.bytes(value).map_err(|_| UNREADABLE_AUDIO_WARNING)?;
        let (pcm, channels, sample_rate, bits) = craft_audio::essence_pcm::parse_wav(&bytes)
            .or_else(|| craft_audio::essence_pcm::parse_aiff(&bytes))
            .ok_or("embedded OMF audio in an unsupported format was skipped")?;
        Ok(EmbeddedAudio { pcm: pcm.into(), channels, sample_rate, bits })
    }

    /// The channels, sample rate and bits in the `WAVD` or `AIFD` summary at `value`.
    fn summary_format(&mut self, value: &'b [Seg]) -> Option<(u32, u32, u16)> {
        if let Some(&known) = self.summaries.get(value) {
            return known;
        }
        let format = self.c.bytes(value).ok().and_then(|summary| {
            craft_audio::essence_pcm::parse_wav(&summary)
                .or_else(|| craft_audio::essence_pcm::parse_aiff(&summary))
                .map(|(_, channels, sample_rate, bits)| (channels.into(), sample_rate, bits))
        });
        self.summaries.insert(value, format);
        format
    }
}

impl R<'_, '_> {
    fn class(&self, o: u32) -> [u8; 4] {
        self.c.field(o, "OMFI:OOBJ:ObjClass").unwrap_or(*b"????")
    }
    fn u32_of(&self, b: &[u8]) -> Option<u32> {
        let a: [u8; 4] = b.get(..4)?.try_into().ok()?;
        Some(if self.be { u32::from_be_bytes(a) } else { u32::from_le_bytes(a) })
    }
    fn i32(&self, o: u32, p: &str) -> Option<i64> {
        self.u32(o, p).map(|x| x as i32 as i64)
    }
    fn u32(&self, o: u32, p: &str) -> Option<u32> {
        self.u32_of(&self.c.field::<4>(o, p)?)
    }
    fn u16(&self, o: u32, p: &str) -> Option<u16> {
        let a = self.c.field(o, p)?;
        Some(if self.be { u16::from_be_bytes(a) } else { u16::from_le_bytes(a) })
    }
    fn rational(&self, o: u32, p: &str) -> Option<(i64, i64)> {
        self.rational_of(&self.c.field::<8>(o, p)?)
    }
    fn rational_of(&self, v: &[u8]) -> Option<(i64, i64)> {
        Some((self.u32_of(v)? as i32 as i64, self.u32_of(v.get(4..)?)? as i32 as i64))
    }
    /// A name or path for the document. It spends from `names`; `None`, with a warning, when it does not fit.
    fn string(&mut self, o: u32, p: &str) -> Option<String> {
        let max = self.names.left().min(MAX_VALUE_BYTES);
        match self.c.text_within(o, p, max) {
            Text::Absent => None,
            // a byte that is not UTF-8 takes three in the text
            Text::Found(name) => self.names.take(name.len(), self.report).then_some(name),
            // what was read spends too: the same damaged name can be asked for many times
            Text::Damaged(read) => {
                self.names.take(read, self.report);
                None
            }
            // a name longer than one value may be is left out alone, any other one ends the names
            Text::TooLong => {
                if self.names.take(max + 1, self.report) {
                    self.report.warn(NAME_WARNING);
                }
                None
            }
        }
    }
    /// A text to compare with a name of the specification, read no further than [`MAX_KEYWORD`].
    fn keyword(&self, o: u32, p: &str) -> Option<String> {
        self.c.prefix(o, p, MAX_KEYWORD).map(|v| text(&v))
    }
    fn uid(&self, o: u32, p: &str) -> Option<Uid> {
        self.c.field(o, p)
    }
    fn r#ref(&self, o: u32, p: &str) -> Option<u32> {
        match self.c.field(o, p) {
            Some(key) => self.found(self.c.resolver(o, p)(key)),
            None if self.c.has(o, p) => self.found(None),
            None => None,
        }
    }
    /// Returns an existing target and records an unresolved reference otherwise.
    fn found(&self, target: Option<u32>) -> Option<u32> {
        let target = target.filter(|id| self.c.objects.contains_key(id));
        self.unresolved.set(self.unresolved.get() || target.is_none());
        target
    }
    fn refs(&self, o: u32, p: &str) -> Vec<u32> {
        self.ref_entries(o, p).into_iter().flatten().collect()
    }
    /// The array targets in order, with `None` for references without an existing target.
    fn ref_entries(&self, o: u32, p: &str) -> Vec<Option<u32>> {
        // the bytes after the last entry are not read: a short array can be the start of a very long value
        let n = self.u16(o, p).map(usize::from);
        let value = n.and_then(|n| Some((n, self.c.prefix(o, p, 2 + 4 * n)?)));
        let Some((n, keys)) = value.as_ref().and_then(|(n, v)| Some((*n, v.get(2..)?))) else {
            return if self.c.has(o, p) { vec![self.found(None)] } else { Vec::new() };
        };
        let resolve = self.c.resolver(o, p);
        let mut entries: Vec<_> = keys.as_chunks::<4>().0.iter().take(n).map(|&key| self.found(resolve(key))).collect();
        if entries.len() < n {
            entries.push(self.found(None));
        }
        entries
    }
    /// The array targets of an effect or of its gain. Every entry spends from the effect budget; `None`,
    /// with a warning, when the array has more entries than are left.
    fn effect_refs(&mut self, o: u32, p: &str) -> Option<Vec<u32>> {
        let n = self.u16(o, p).map_or(0, usize::from);
        let Some(left) = self.effect_budget.checked_sub(n) else {
            self.report.warn(EFFECT_WARNING);
            return None;
        };
        self.effect_budget = left;
        Some(self.refs(o, p))
    }

    /// Whether the effect is a mono audio gain.
    fn is_gain(&self, effect: u32) -> bool {
        self.r#ref(effect, "OMFI:EFFE:EffectKind").and_then(|k| self.keyword(k, "OMFI:EDEF:EffectID")).as_deref() == Some("omfi:effect:MonoAudioGain")
    }

    /// The value of the effect slot with the argument `id`.
    fn effect_arg(&self, mut slots: impl Iterator<Item = u32>, id: i64) -> Option<u32> {
        let slot = slots.find(|&s| self.i32(s, "OMFI:ESLT:ArgID") == Some(id))?;
        self.r#ref(slot, "OMFI:ESLT:ArgValue")
    }

    /// What an effect changes: argument -1, or argument 1 of an effect that has no level there.
    fn effect_input(&self, slots: impl Iterator<Item = u32> + Clone, gain: bool) -> Option<u32> {
        self.effect_arg(slots.clone(), -1).or_else(|| if gain { None } else { self.effect_arg(slots, 1) })
    }

    /// The array targets as [`R::ref_entries`] gives them. Every entry spends from the reference budget;
    /// empty, with a warning, when the array has more entries than are left.
    fn budgeted_entries(&mut self, o: u32, p: &str) -> Vec<Option<u32>> {
        let n = self.u16(o, p).map_or(0, usize::from);
        let Some(left) = self.reference_budget.checked_sub(n) else {
            self.report.warn(REFERENCE_WARNING);
            return Vec::new();
        };
        self.reference_budget = left;
        self.ref_entries(o, p)
    }
    /// Whether the boolean or number `p` is there and not zero.
    fn is_set(&self, o: u32, p: &str) -> bool {
        self.c.prefix(o, p, 4).is_some_and(|v| v.iter().any(|b| *b != 0))
    }
    /// Whether `o` has a fade of the length property `length`; its type property `kind` is 0 for "no fade".
    fn is_fade(&self, o: u32, length: &str, kind: &str) -> bool {
        self.is_set(o, length) && (!self.c.has(o, kind) || self.is_set(o, kind))
    }
    fn data_kind(&self, o: u32) -> String {
        self.r#ref(o, "OMFI:CPNT:DataKind").and_then(|d| self.keyword(d, "OMFI:DDEF:DataKindID")).unwrap_or_default()
    }
    fn len(&self, o: u32) -> i64 {
        self.i32(o, "OMFI:CPNT:Length").unwrap_or(0).max(0)
    }

    /// Adds the mobs that `o` refers to, also in the parts of an effect or a scope that are not imported:
    /// a mob that another one refers to is not a composition of its own.
    fn collect_refs(&mut self, o: u32, out: &mut HashSet<Uid>, visited: &mut HashSet<u32>, visits: &mut usize, depth: usize) {
        if depth > 64 || !visited.insert(o) || *visits >= MAX_REFERENCE_VISITS {
            return;
        }
        *visits += 1;
        if self.class(o) == *b"SCLP"
            && let Some(id) = self.uid(o, "OMFI:SCLP:SourceID")
        {
            out.insert(id);
        }
        for p in ["OMFI:MOBJ:Slots", "OMFI:SEQU:Components", "OMFI:EFFE:EffectSlots", "OMFI:NEST:Slots"] {
            for entry in self.budgeted_entries(o, p) {
                if let Some(c) = entry {
                    self.collect_refs(c, out, visited, visits, depth + 1);
                } else if p == "OMFI:SEQU:Components" {
                    break;
                }
            }
        }
        for p in ["OMFI:MSLT:Segment", "OMFI:ESLT:ArgValue"] {
            if let Some(c) = self.r#ref(o, p) {
                self.collect_refs(c, out, visited, visits, depth + 1);
            }
        }
    }

    fn composition(&mut self, m: u32) -> Composition {
        let name = self.string(m, "OMFI:MOBJ:Name").unwrap_or_else(|| "Sequence".into());
        let mut comp = Composition {
            name,
            aaf_mob_id: None,
            rate: FrameRate::FPS_25,
            sample_rate: 48_000,
            width: 1920,
            height: 1080,
            start_tc: 0,
            drop: false,
            tracks: Vec::new(),
            markers: Vec::new(),
        };
        // Whether the slots were all read, one gave a timecode, and one was too large to search for it.
        let (mut all_read, mut has_timecode, mut unsearched) = (true, false, false);
        if self.is_fade(m, "OMFI:CMOB:DefFadeLength", "OMFI:CMOB:DefFadeType") {
            self.report.warn(FADES_WARNING);
        }
        let slots = self.ref_entries(m, "OMFI:MOBJ:Slots");
        let mut na = 0;
        for s in slots {
            if self.budget == 0 {
                self.report.warn(BUDGET_WARNING);
                all_read = false;
                break;
            }
            // Every slot spends a unit, unresolved and skipped ones too: a list of up to 65,535 repeated slots
            // must not cost that much work in each of 65,535 repeated compositions.
            self.budget -= 1;
            let Some(s) = s else { continue };
            let Some(seg) = self.r#ref(s, "OMFI:MSLT:Segment") else { continue };
            let rate = self.rational(s, "OMFI:MSLT:EditRate").filter(|r| r.0 > 0 && r.1 > 0).unwrap_or((25, 1));
            let kind = self.data_kind(seg);
            if self.class(seg) == *b"TCCP" || kind == "omfi:data:Timecode" {
                let found = self.first_timecode(seg, 0);
                // A slot without a timecode still says the frame rate, unless another slot gave both.
                if !has_timecode || matches!(found, Ok(Some(_))) {
                    comp.rate = FrameRate::new(rate.0, rate.1);
                }
                match found {
                    Ok(Some((offset, tc))) => {
                        has_timecode = true;
                        self.set_timecode(&mut comp, tc, offset, rate);
                    }
                    Ok(None) => {}
                    Err(SearchLimit) => unsearched = true,
                }
                continue;
            }
            let ckind = match kind.as_str() {
                "omfi:data:Sound" => CKind::Sound,
                "omfi:data:Picture" | "omfi:data:PictureWithMatte" => CKind::Picture,
                _ => {
                    self.report.info("an OMF slot of an unsupported data kind was skipped");
                    continue;
                }
            };
            if ckind == CKind::Picture {
                self.report.info("OMF picture slots are not imported (audio only)");
                continue;
            }
            if rate.1 == 1 && rate.0 >= 8000 {
                comp.sample_rate = rate.0 as u32;
            }
            let items = self.segment(seg, rate, 0);
            na += 1;
            let td = self.r#ref(s, "OMFI:MSLT:TrackDesc");
            let tname = td.and_then(|t| self.string(t, "OMFI:TRKD:TrackName")).unwrap_or_else(|| format!("A{na}"));
            let number = td.and_then(|t| self.u32(t, "OMFI:TRKD:PhysicalTrack")).unwrap_or(na);
            let channels = items
                .iter()
                .filter_map(|i| match i {
                    CItem::Clip(c) => Some(self.doc.sources[c.source].channels),
                    _ => None,
                })
                .max()
                .unwrap_or(1)
                .min(6);
            comp.tracks.push(CTrack { kind: CKind::Sound, name: tname, number, channels, items });
        }
        if unsearched && !has_timecode {
            self.report.warn("an OMF composition's timecode is too large to search (it was not imported)");
        } else if all_read && !has_timecode {
            self.report.info(super::NO_TIMECODE);
        }
        comp
    }

    /// Starts `comp` as the timecode `tc` says, `offset` edit units into a slot of `rate`.
    fn set_timecode(&self, comp: &mut Composition, tc: u32, mut offset: i64, rate: (i64, i64)) {
        comp.drop = self.c.field(tc, "OMFI:TCCP:Drop").is_some_and(|[drop]| drop != 0);
        // A slot at the audio rate counts samples, but a start is in frames.
        if rate.0 / rate.1 >= 8000
            && let Some(fps) = self.u16(tc, "OMFI:TCCP:FPS").filter(|&fps| fps > 0)
        {
            comp.rate = timecode_rate(fps, comp.drop);
            offset = comp.rate.frame_at(units_to_ticks(offset, rate.0, rate.1));
        }
        comp.start_tc = self.i32(tc, "OMFI:TCCP:Start").unwrap_or(0).saturating_sub(offset).max(0);
    }

    /// The first timecode at or under `seg`, which is one or a sequence of them, and its offset there
    /// in edit units. `Err` when a limit ended the search.
    fn first_timecode(&mut self, seg: u32, depth: usize) -> std::result::Result<Option<(i64, u32)>, SearchLimit> {
        if self.class(seg) == *b"TCCP" {
            return Ok(Some((0, seg)));
        }
        self.timecode_budget = self.timecode_budget.checked_sub(1).ok_or(SearchLimit)?;
        match &self.class(seg) {
            b"SEQU" if depth > MAX_COMPONENT_DEPTH => Err(SearchLimit),
            b"SEQU" => {
                let listed = self.u16(seg, "OMFI:SEQU:Components").map_or(0, usize::from);
                self.timecode_budget = self.timecode_budget.checked_sub(listed).ok_or(SearchLimit)?;
                let mut offset = 0i64;
                // After a component that is not found, the place of the others is not known.
                for c in self.ref_entries(seg, "OMFI:SEQU:Components").into_iter().map_while(|c| c) {
                    if let Some((inner, tc)) = self.first_timecode(c, depth + 1)? {
                        return Ok(Some((offset.saturating_add(inner), tc)));
                    }
                    offset = offset.saturating_add(self.len(c));
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn segment(&mut self, seg: u32, rate: (i64, i64), depth: usize) -> Vec<CItem> {
        let len = units_to_ticks(self.len(seg), rate.0, rate.1);
        // Depth alone does not bound a graph that references the same component many times at
        // every level, so each visit also spends from a per-document budget.
        // A visit stopped by depth spends from it too.
        if self.budget == 0 {
            self.report.warn(BUDGET_WARNING);
            return vec![CItem::Filler(len)];
        }
        self.budget -= 1;
        if depth > MAX_COMPONENT_DEPTH {
            self.report.warn(DEPTH_WARNING);
            return vec![CItem::Filler(len)];
        }
        match &self.class(seg) {
            b"SEQU" => {
                let mut out: Vec<CItem> = Vec::new();
                let start = self.scopes.last().map(|scope| scope.start);
                let mut entries = self.ref_entries(seg, "OMFI:SEQU:Components").into_iter();
                while let Some(c) = entries.next() {
                    let Some(c) = c.filter(|_| self.budget > 0) else {
                        if self.budget == 0 {
                            self.report.warn(BUDGET_WARNING);
                        }
                        self.budget = self.budget.saturating_sub(1 + entries.len());
                        // The rest of the sequence keeps its duration as one gap, not a gap per reference: after a
                        // component that is not found, the place of the others is not known. A transition overlaps the
                        // items next to it. The sum is an `i128`, so long items and long transitions still cancel out.
                        let rest = i128::from(len.0) - CItem::total(&out);
                        if rest > 0 {
                            // transitions add to the rest, so it can be longer than the sequence
                            if rest > i128::from(MAX_TIME.0) {
                                self.report.warn(GAP_WARNING);
                            }
                            out.push(CItem::Filler(length_of(rest)));
                        }
                        break;
                    };
                    let items = self.segment(c, rate, depth + 1);
                    let advance = self.advance(c);
                    if let Some(scope) = self.scopes.last_mut() {
                        scope.start = scope.start.zip(advance).map(|(start, advance)| start + advance);
                    }
                    out.extend(items);
                }
                if let (Some(scope), Some(start)) = (self.scopes.last_mut(), start) {
                    scope.start = start;
                }
                // Inside another component it is as long as it says, as in `still_plays`. The sequence of a slot has
                // nothing after it.
                if depth > 0 { self.fitted(seg, out, len) } else { out }
            }
            b"NEST" => {
                let slots = self.ref_entries(seg, "OMFI:NEST:Slots");
                // many scopes can name one long list, so its length counts too
                self.budget = self.budget.saturating_sub(slots.len());
                // the value of a scope is its last slot
                let Some(last) = slots.last().copied().flatten() else {
                    self.report.warn(SCOPE_WARNING);
                    return vec![CItem::Filler(len)];
                };
                let at = slots.len() - 1;
                self.scopes.push(Scope { slots, at, start: Some(0) });
                let items = self.segment(last, rate, depth + 1);
                self.scopes.pop();
                self.fitted(seg, items, len)
            }
            b"SREF" => match self.scope_reference(seg, rate, depth) {
                Some(items) => self.fitted(seg, items, len),
                None => {
                    self.report.warn(SCOPE_WARNING);
                    vec![CItem::Filler(len)]
                }
            },
            b"FILL" => vec![CItem::Filler(len)],
            b"SCLP" => self.clip(seg, rate),
            b"TRAN" => {
                let cut = units_to_ticks(self.i32(seg, "OMFI:TRAN:CutPoint").unwrap_or(0), rate.0, rate.1);
                let effect = self
                    .r#ref(seg, "OMFI:TRAN:Effect")
                    .and_then(|e| self.string(e, "FilmCraft:EFFE:EffectID"))
                    .unwrap_or_else(|| "constant_power".into());
                vec![CItem::Transition(CTransition { len, cut: cut.clamp(Tick::ZERO, len), effect })]
            }
            b"EFFE" => {
                let gain = self.is_gain(seg);
                let Some(slots) = self.effect_refs(seg, "OMFI:EFFE:EffectSlots") else { return vec![CItem::Filler(len)] };
                let slots = slots.iter().copied();
                let Some(input) = self.effect_input(slots.clone(), gain) else {
                    self.report.warn(INPUT_WARNING);
                    return vec![CItem::Filler(len)];
                };
                let gain = if gain {
                    let gain = self.effect_arg(slots, 1).and_then(|v| self.gain(v, len));
                    if gain.is_none() {
                        self.report.warn("audio gain with an unreadable or missing amplitude was bypassed");
                    }
                    gain
                } else {
                    self.report.warn("OMF effects other than audio gain are not imported (their input is used)");
                    None
                };
                let items = self.segment(input, rate, depth + 1);
                let mut items = self.fitted(seg, items, len);
                if let Some(g) = gain {
                    apply_gain(&mut items, g, self.report);
                }
                items
            }
            _ => {
                self.report.warn(CLASS_WARNING);
                vec![CItem::Filler(len)]
            }
        }
    }

    /// The items of the slot that the scope reference `seg` names. `RelativeScope` counts the nested scopes
    /// outwards from the one around the reference, and `RelativeSlot` the slots back from the one that
    /// the reference is in. `None` when there is no such slot, or when the reference does not start
    /// where the slots do: it then stands for a later part of the slot.
    fn scope_reference(&mut self, seg: u32, rate: (i64, i64), depth: usize) -> Option<Vec<CItem>> {
        let scope = usize::try_from(self.u32(seg, "OMFI:SREF:RelativeScope")?).ok()?;
        let back = usize::try_from(self.u32(seg, "OMFI:SREF:RelativeSlot")?).ok().filter(|&back| back > 0)?;
        let index = self.scopes.len().checked_sub(1)?.checked_sub(scope)?;
        let around = self.scopes.get(index..)?;
        let at = around[0].at.checked_sub(back)?;
        let slot = around[0].slots[at]?;
        if around.iter().any(|scope| scope.start != Some(0)) {
            return None;
        }
        // the slot is read in its own scope, without the scopes inside that one
        let inside = self.scopes.split_off(index + 1);
        let from = std::mem::replace(&mut self.scopes[index].at, at);
        let items = self.segment(slot, rate, depth + 1);
        self.scopes[index].at = from;
        self.scopes.extend(inside);
        Some(items)
    }

    /// `items` made as long as their component `seg`, which is `len`. They stay as they are when the length
    /// cannot be read.
    fn fitted(&mut self, seg: u32, mut items: Vec<CItem>, len: Tick) -> Vec<CItem> {
        if self.i32(seg, "OMFI:CPNT:Length").is_some() && CItem::fit(&mut items, len) {
            self.report.warn(GAP_WARNING);
        }
        items
    }

    fn amp(&self, v: &[u8]) -> Option<f64> {
        self.rational_of(v).filter(|r| r.1 != 0).map(|(n, d)| n as f64 / d as f64)
    }

    fn gain(&mut self, v: u32, len: Tick) -> Option<Gain> {
        match &self.class(v) {
            b"CVAL" => self.c.field::<8>(v, "OMFI:CVAL:Value").and_then(|d| self.amp(&d)).map(Gain::Constant),
            b"VVAL" => {
                let linear = self.u16(v, "OMFI:VVAL:Interpolation") != Some(1);
                let points: Vec<(Tick, f64)> = self
                    .effect_refs(v, "OMFI:VVAL:PointList")?
                    .into_iter()
                    .filter_map(|p| {
                        let (n, d) = self.rational(p, "OMFI:CTLP:Time").filter(|r| r.1 != 0)?;
                        let a = self.c.field::<8>(p, "OMFI:CTLP:Value").and_then(|d| self.amp(&d))?;
                        Some((Tick((len.0 as i128 * n as i128 / d as i128).clamp(-(1i128 << 56), 1i128 << 56) as i64), a))
                    })
                    .collect();
                (!points.is_empty()).then_some(Gain::Varying { linear, points })
            }
            _ => None,
        }
    }

    /// The items of the source clip `c`: one, or one for each part of a master mob that it goes through. Each one
    /// after the first spends from the component budget.
    fn clip(&mut self, c: u32, rate: (i64, i64)) -> Vec<CItem> {
        let len = units_to_ticks(self.len(c), rate.0, rate.1);
        let start = units_to_ticks(self.i32(c, "OMFI:SCLP:StartTime").unwrap_or(0), rate.0, rate.1);
        let (Some(id), Some(track)) = (self.uid(c, "OMFI:SCLP:SourceID"), self.u32(c, "OMFI:SCLP:SourceTrackID")) else {
            return vec![CItem::Filler(len)];
        };
        if id == [0; 12] {
            return vec![CItem::Filler(len)];
        }
        self.report_fades(c);
        let mut items = Vec::new();
        let mut done = Tick::ZERO;
        loop {
            self.room = len - done;
            let found = self.resolve(id, track, start + done, None, 0);
            let len_here = self.room;
            items.push(match found {
                Some((source, start)) => {
                    let name = self.string(c, "FilmCraft:SCLP:ClipName").unwrap_or_default();
                    CItem::Clip(CClip { len: len_here, source, start, gain: None, name })
                }
                None => CItem::Filler(len_here),
            });
            done += len_here;
            if done >= len {
                return items;
            }
            if self.budget == 0 {
                self.report.warn(BUDGET_WARNING);
                items.push(CItem::Filler(len - done));
                return items;
            }
            self.budget -= 1;
        }
    }

    fn report_fades(&mut self, clip: u32) {
        let fades_in = self.is_fade(clip, "OMFI:SCLP:FadeInLength", "OMFI:SCLP:FadeInType");
        if fades_in || self.is_fade(clip, "OMFI:SCLP:FadeOutLength", "OMFI:SCLP:FadeOutType") {
            self.report.warn(FADES_WARNING);
        }
    }

    /// The slots of a mob that a clip refers to. Every one spends from the slot budget; `None`, with a
    /// warning, when the mob has more slots than are left.
    fn slot_refs(&mut self, mob: u32) -> Option<Vec<u32>> {
        let n = self.u16(mob, "OMFI:MOBJ:Slots").map_or(0, usize::from);
        let Some(left) = self.slot_budget.checked_sub(n) else {
            self.report.warn(SLOT_WARNING);
            return None;
        };
        self.slot_budget = left;
        Some(self.refs(mob, "OMFI:MOBJ:Slots"))
    }

    /// The first timecode among the slots of the mob `tape`.
    fn tape_timecode(&mut self, tape: u32) -> Option<TapeTimecode> {
        if let Some(found) = self.tape_timecodes.get(&tape) {
            return *found;
        }
        let slots = self.slot_refs(tape).unwrap_or_default();
        let found = slots.into_iter().find_map(|s| {
            let g = self.r#ref(s, "OMFI:MSLT:Segment")?;
            (self.class(g) == *b"TCCP").then(|| TapeTimecode {
                start: self.i32(g, "OMFI:TCCP:Start").unwrap_or(0),
                fps: self.u16(g, "OMFI:TCCP:FPS").unwrap_or(25),
                edit_rate: self.rational(s, "OMFI:MSLT:EditRate"),
            })
        });
        self.tape_timecodes.insert(tape, found);
        found
    }

    /// The first slot of `mob` with the track id `track`.
    fn slot_of(&mut self, mob: u32, track: u32) -> Option<u32> {
        if let Some(slots) = self.slots.mobs.get(&mob) {
            return slots.by_track.get(&track).copied();
        }
        let (mut by_track, mut sound) = (HashMap::new(), 0);
        let is_source = self.class(mob) == *b"SMOB";
        for s in self.slot_refs(mob)? {
            if is_source && self.has_sound(s) {
                sound += 1;
            }
            if let Some(id) = self.r#ref(s, "OMFI:MSLT:TrackDesc").and_then(|t| self.u32(t, "OMFI:TRKD:TrackID")) {
                by_track.entry(id).or_insert(s);
            }
        }
        let slot = by_track.get(&track).copied();
        self.slots.insert(mob, MobSlots { by_track, sound });
        slot
    }

    /// Whether the segment of `slot` is sound. One without a data kind is, unless it is a timecode.
    fn has_sound(&self, slot: u32) -> bool {
        self.r#ref(slot, "OMFI:MSLT:Segment").is_some_and(|segment| match self.data_kind(segment).as_str() {
            "omfi:data:Sound" => true,
            "" => self.class(segment) != *b"TCCP",
            _ => false,
        })
    }

    /// The physical track of `slot`, which counts the channels of a file from one.
    fn physical_track(&self, slot: u32) -> Option<u32> {
        self.r#ref(slot, "OMFI:MSLT:TrackDesc").and_then(|t| self.u32(t, "OMFI:TRKD:PhysicalTrack"))
    }

    /// Charges an array to the search before reading its entries.
    fn search_entries(&self, obj: u32, prop: &str, queued: &mut usize, max_pending: usize) -> std::result::Result<Vec<Option<u32>>, SearchLimit> {
        let count = self.u16(obj, prop).map_or_else(|| usize::from(self.c.has(obj, prop)), usize::from);
        *queued = queued.saturating_add(count);
        if *queued > max_pending {
            return Err(SearchLimit);
        }
        Ok(self.ref_entries(obj, prop))
    }

    fn search_effect_input(&self, seg: u32, queued: &mut usize, max_pending: usize) -> std::result::Result<Option<u32>, SearchLimit> {
        let slots = self.search_entries(seg, "OMFI:EFFE:EffectSlots", queued, max_pending)?;
        Ok(self.effect_input(slots.into_iter().flatten(), self.is_gain(seg)))
    }

    /// First source clip under `seg`, depth-first. Repeated visits are skipped.
    /// Returns `Err` if the visit or reference budget runs out.
    fn first_clip(&mut self, seg: u32) -> std::result::Result<Option<u32>, SearchLimit> {
        if let Some(found) = self.clip_search.get(&seg) {
            return *found;
        }
        let found = self.search(seg, &mut SearchWindow::default()).map(|found| found.map(|found| found.clip));
        self.clip_search.insert(seg, found);
        found
    }

    /// What `seg`, the segment of a master mob, has at `at` edit units from its start. The outcome of a search
    /// is kept for all the times that it holds for.
    fn master_piece(&mut self, seg: u32, at: i128) -> MasterPiece {
        let known = self.master_pieces.get(&seg).and_then(|pieces| pieces.range(..=at).next_back());
        if let Some((_, piece)) = known
            && piece.until.is_none_or(|until| at < until)
        {
            return *piece;
        }
        let mut window = SearchWindow { at: Some(at), ..SearchWindow::default() };
        let found = self.search(seg, &mut window);
        let piece = MasterPiece { found, until: window.until, transition_end: window.transition_end };
        // a search that stopped before it got to a component does not take the place of an earlier one
        self.master_pieces.entry(seg).or_default().entry(window.from).or_insert(piece);
        piece
    }

    /// A source-clip search that spends from the budget of the document.
    fn search(&mut self, seg: u32, window: &mut SearchWindow) -> std::result::Result<Option<FoundClip>, SearchLimit> {
        if self.search_budget == 0 {
            return Err(SearchLimit);
        }
        let visits = MAX_CLIP_SEARCH_VISITS.min(self.search_budget);
        let pending = MAX_CLIP_SEARCH_PENDING.min(self.search_budget);
        let mut spent = 0;
        let found = self.search_within(seg, window, visits, pending, &mut spent);
        self.search_budget = self.search_budget.saturating_sub(spent);
        found
    }

    /// `spent` receives the visits plus queued references the search used.
    fn search_within(
        &mut self,
        seg: u32,
        window: &mut SearchWindow,
        max_visits: usize,
        max_pending: usize,
        spent: &mut usize,
    ) -> std::result::Result<Option<FoundClip>, SearchLimit> {
        let mut visited = HashSet::new();
        let mut queued = 1usize;
        let found = self.search_from(seg, window, &mut visited, &mut queued, max_visits, max_pending);
        *spent = visited.len().saturating_add(queued);
        found
    }

    fn search_from(
        &mut self,
        root: u32,
        window: &mut SearchWindow,
        visited: &mut HashSet<(u32, Option<usize>, usize)>,
        queued: &mut usize,
        max_visits: usize,
        max_pending: usize,
    ) -> std::result::Result<Option<FoundClip>, SearchLimit> {
        if *queued > max_pending {
            return Err(SearchLimit);
        }
        let mut todo = vec![SearchEntry { component: Some(root), place: None, in_effect: false, start: window.at.map(|_| 0) }];
        while let Some(SearchEntry { component, place, in_effect, start }) = todo.pop() {
            let Some(seg) = component else { return Ok(None) };
            if !visited.insert((seg, place.as_ref().map(|(scope, _)| scope.visit), place.as_ref().map_or(0, |&(_, at)| at))) {
                continue;
            }
            if visited.len() > max_visits {
                return Err(SearchLimit);
            }
            if !self.still_plays(seg, start, window) {
                continue;
            }
            let (next, place, in_effect) = match &self.class(seg) {
                b"SCLP" => return Ok(Some(FoundClip { clip: seg, start: start.unwrap_or(0), in_effect })),
                b"SEQU" => {
                    let sequence = SearchEntry { component, place, in_effect, start };
                    if let Some(times) = window.at.zip(start) {
                        self.sequence_parts(seg, queued, max_pending)?.queue(&sequence, times, window, &mut todo);
                    } else {
                        let comps = self.search_entries(seg, "OMFI:SEQU:Components", queued, max_pending)?;
                        let first = todo.len();
                        self.queue_sequence(comps, &sequence, &mut todo);
                        todo[first..].reverse();
                    }
                    continue;
                }
                b"NEST" => {
                    if Self::is_inside(seg, place.as_ref(), queued, max_pending)? {
                        continue;
                    }
                    let slots = self.search_entries(seg, "OMFI:NEST:Slots", queued, max_pending)?;
                    let Some(value) = slots.last().copied().flatten() else { continue };
                    let at = slots.len() - 1;
                    let scope = SearchScope { visit: visited.len(), object: seg, slots, outer: place };
                    todo.push(SearchEntry { component: Some(value), place: Some((Rc::new(scope), at)), in_effect, start });
                    continue;
                }
                b"EFFE" => {
                    let Some(input) = self.search_effect_input(seg, queued, max_pending)? else { continue };
                    (input, place, true)
                }
                b"SREF" => {
                    let Some((target, place)) = self.search_reference(seg, place, queued, max_pending)? else { continue };
                    (target, Some(place), in_effect)
                }
                _ => continue,
            };
            spend(queued, max_pending)?;
            todo.push(SearchEntry { component: Some(next), place, in_effect, start });
        }
        Ok(None)
    }

    /// Queues the components of `sequence`, first to last. As in [`R::scope_reference`], a scope
    /// reference is followed only where the slots start, so a component after the start gets no place. Nor
    /// does one whose start is not known.
    fn queue_sequence(&self, components: Vec<Option<u32>>, sequence: &SearchEntry, todo: &mut Vec<SearchEntry>) {
        let mut start = Some(0i64);
        for component in components {
            let place = sequence.place.as_ref().filter(|_| start == Some(0)).cloned();
            todo.push(SearchEntry { component, place, in_effect: sequence.in_effect, start: None });
            if sequence.place.is_some() {
                start = start.zip(component.and_then(|c| self.advance(c))).map(|(start, advance)| start + advance);
            }
        }
    }

    /// How far the component after `component` starts from its own start, in edit units: a transition overlaps the
    /// components next to it. `None` when the length cannot be read.
    fn advance(&self, component: u32) -> Option<i64> {
        let length = self.i32(component, "OMFI:CPNT:Length")?.max(0);
        Some(if self.class(component) == *b"TRAN" { -length } else { length })
    }

    /// Where the components of the sequence `seg` are. The first use spends from the search for each of them, and a
    /// later one only for those that it queues.
    fn sequence_parts(&mut self, seg: u32, queued: &mut usize, max_pending: usize) -> std::result::Result<Rc<SequenceParts>, SearchLimit> {
        if let Some(parts) = self.sequences.get(&seg) {
            let parts = Rc::clone(parts);
            *queued = queued.saturating_add(parts.rest.len());
            spend(queued, max_pending)?;
            return Ok(parts);
        }
        let mut parts = SequenceParts::default();
        // a list has at most 65,535 lengths of 32 bits
        let mut start = Some(0i64);
        let mut transition_end = None;
        for component in self.search_entries(seg, "OMFI:SEQU:Components", queued, max_pending)? {
            let Some(here) = start else {
                parts.rest.push(component);
                continue;
            };
            if component.is_none_or(|c| self.class(c) != *b"TRAN") {
                let from = parts.known.last().map_or(here, |last| last.from.max(here));
                parts.known.push(SequencePart { component, start: here, from, transition_end });
            } else {
                // it ends where the component before it does
                transition_end = transition_end.max(Some(here));
            }
            start = component.and_then(|c| self.advance(c)).map(|advance| here + advance);
        }
        let count = parts.known.len() + parts.rest.len();
        if self.components_kept.saturating_add(count) > MAX_INDEXED_COMPONENTS {
            self.sequences.clear();
            self.components_kept = 0;
        }
        self.components_kept += count;
        let parts = Rc::new(parts);
        self.sequences.insert(seg, Rc::clone(&parts));
        Ok(parts)
    }

    /// Whether `component`, which starts at `start`, still plays at the time of `window`. When it ends before what
    /// follows, or before the component around it when nothing does, there is a gap in between.
    fn still_plays(&self, component: u32, start: Option<i128>, window: &mut SearchWindow) -> bool {
        let (Some((at, start)), Some(length)) = (window.at.zip(start), self.advance(component)) else { return true };
        let end = start + i128::from(length);
        let around = window.around.replace(end);
        if window.until.or(around).is_none_or(|until| end >= until) {
            return true;
        }
        let plays = at < end;
        if plays {
            window.narrow(start, Some(end));
        } else {
            window.narrow(end, None);
        }
        plays
    }

    /// Whether the scope `object` is one of the scopes at `place`: it then contains itself. Each scope that is
    /// compared spends from the search.
    fn is_inside(object: u32, mut place: Option<&SearchPlace>, queued: &mut usize, max_pending: usize) -> std::result::Result<bool, SearchLimit> {
        while let Some((scope, _)) = place {
            if scope.object == object {
                return Ok(true);
            }
            spend(queued, max_pending)?;
            place = scope.outer.as_ref();
        }
        Ok(false)
    }

    /// The component that the scope reference `seg` at `place` names, and its own place. `None` when there is no
    /// such slot. Each scope that is passed on the way out spends from the search.
    fn search_reference(
        &self,
        seg: u32,
        mut place: Option<SearchPlace>,
        queued: &mut usize,
        max_pending: usize,
    ) -> std::result::Result<Option<(u32, SearchPlace)>, SearchLimit> {
        let Some(outwards) = self.u32(seg, "OMFI:SREF:RelativeScope") else { return Ok(None) };
        for _ in 0..outwards {
            let Some((scope, _)) = place else { return Ok(None) };
            spend(queued, max_pending)?;
            place = scope.outer.clone();
        }
        let Some((scope, at)) = place else { return Ok(None) };
        let back = self.u32(seg, "OMFI:SREF:RelativeSlot").and_then(|n| usize::try_from(n).ok());
        let Some(at) = back.filter(|&n| n > 0).and_then(|n| at.checked_sub(n)) else { return Ok(None) };
        Ok(scope.slots[at].map(|target| (target, (scope, at))))
    }

    fn resolve(&mut self, id: Uid, track: u32, start: Tick, master: Option<String>, depth: usize) -> Option<(usize, Tick)> {
        if depth > 16 {
            return None;
        }
        let Some(&mob) = self.mobs.get(&id) else {
            self.report.warn("a clip references a mob that is not in the file (imported as a gap)");
            return None;
        };
        let slot = self.slot_of(mob, track)?;
        let rate = self.rational(slot, "OMFI:MSLT:EditRate").filter(|r| r.0 > 0 && r.1 > 0).unwrap_or((48_000, 1));
        let seg = self.r#ref(slot, "OMFI:MSLT:Segment")?;
        match &self.class(mob) {
            b"MMOB" => {
                let key = master.unwrap_or_else(|| id.iter().map(|b| format!("{b:02x}")).collect());
                let time = |units: i128| units_to_ticks(i64::try_from(units).unwrap_or(i64::MAX), rate.0, rate.1);
                // The unit that `start` is in, not the nearest one. A start that only rounding keeps off a unit is on it.
                let units = i128::from(ticks_to_units(start, rate.0, rate.1).0);
                let off = start - time(units);
                let at = if off < -MAX_ROUNDING { units - 1 } else { units };
                let into_unit = if off >= -MAX_ROUNDING && off <= MAX_ROUNDING { Tick::ZERO } else { start - time(at) };
                let piece = self.master_piece(seg, at.max(0));
                // a part that only rounding makes shorter than the clip is as long as the clip
                let left = piece.until.map(|until| time(until) - start);
                if let Some(left) = left.filter(|&left| left > Tick::ZERO && self.room - left > MAX_ROUNDING) {
                    self.room = left;
                }
                if piece.transition_end.is_some_and(|end| at.max(0) < end) {
                    self.report.warn("a transition in a master mob was imported as a cut");
                }
                let FoundClip { clip, start: clip_start, in_effect } = match piece.found {
                    Ok(Some(found)) => found,
                    Ok(None) => {
                        self.report.warn("no source clip was found in a master mob (imported as a gap)");
                        return None;
                    }
                    Err(SearchLimit) => {
                        self.report.warn("a master mob is too large to search for its source clip (imported as a gap)");
                        return None;
                    }
                };
                self.report_fades(clip);
                if in_effect {
                    self.report.warn("an effect in a master mob was not imported (its input is used)");
                }
                let inner = i128::from(self.i32(clip, "OMFI:SCLP:StartTime").unwrap_or(0));
                let next = self.uid(clip, "OMFI:SCLP:SourceID")?;
                let next_track = self.u32(clip, "OMFI:SCLP:SourceTrackID")?;
                let start = time(at - clip_start + inner) + into_unit;
                let r = self.resolve(next, next_track, start, Some(key), depth + 1)?;
                // Read once per source, not for every clip that uses it, and again only when the mob is nearer
                // to the clip than before. The name of the nearest mob counts, also when another track gets
                // to the source through other mobs.
                let named = self.named_at.get(&r.0).copied();
                if named.is_none_or(|(at, _)| depth <= at) && self.names_read.get(&(r.0, mob)).is_none_or(|&read| depth < read) {
                    self.names_read.insert((r.0, mob), depth);
                    let mut has_name = named.is_some_and(|(_, by)| by == mob);
                    if !has_name && let Some(n) = self.string(mob, "OMFI:MOBJ:Name") {
                        self.doc.sources[r.0].name = n;
                        has_name = true;
                    }
                    if has_name {
                        self.named_at.insert(r.0, (depth, mob));
                    }
                }
                Some(r)
            }
            b"SMOB" => {
                let desc = self.r#ref(mob, "OMFI:SMOB:MediaDescription")?;
                let sr = self.rational(desc, "OMFI:MDFL:SampleRate");
                if sr.is_none() && !self.media.contains_key(&id) {
                    return None; // a tape / physical source
                }
                let key = master.unwrap_or_else(|| id.iter().map(|b| format!("{b:02x}")).collect());
                let skey = (id, track, key.clone());
                if let Some(&i) = self.sources.get(&skey) {
                    return Some((i, start));
                }
                let file_rate = sr.filter(|r| r.0 > 0 && r.1 > 0).unwrap_or(rate);
                let length = units_to_ticks(self.i32(desc, "OMFI:MDFL:Length").unwrap_or(0), file_rate.0, file_rate.1);
                let fmt = ["OMFI:WAVD:Summary", "OMFI:AIFD:Summary"]
                    .into_iter()
                    .find_map(|name| self.c.readable(desc, name))
                    .and_then(|summary| self.summary_format(summary));
                let mut path = None;
                for l in self.budgeted_entries(desc, "OMFI:MDES:Locator").into_iter().flatten() {
                    let p = match &self.class(l) {
                        b"UNXL" => self.string(l, "OMFI:UNXL:PathName"),
                        b"DOSL" => self.string(l, "OMFI:DOSL:PathName"),
                        b"MACL" => self.string(l, "OMFI:MACL:PathName"),
                        b"TXTL" => self.string(l, "OMFI:TXTL:Name"),
                        b"NETL" => self.string(l, "OMFI:NETL:URLString").map(|u| craft_timeline::path::file_url_to_path(&u)),
                        _ => None,
                    };
                    if p.is_some() {
                        path = p;
                        break;
                    }
                }
                // `slot_of` has just found the slot in the index
                let sound_slots = self.slots.mobs.get(&mob).map_or(0, |slots| slots.sound);
                let (file_channels, sample_rate, bits) = fmt.unwrap_or((1, file_rate.0 as u32, 16));
                let channel = (file_channels > 1 && sound_slots > 1)
                    .then(|| self.physical_track(slot).unwrap_or(track).saturating_sub(1).min(file_channels - 1));
                // timecode of the physical source
                let first = self.first_clip(seg).ok().flatten();
                let tc = first.and_then(|clip| {
                    let tid = self.uid(clip, "OMFI:SCLP:SourceID")?;
                    let tape = *self.mobs.get(&tid)?;
                    let timecode = self.tape_timecode(tape)?;
                    let tcr = timecode
                        .edit_rate
                        .filter(|r| r.0 > 0 && r.1 > 0)
                        .map(|r| FrameRate::new(r.0, r.1))
                        .unwrap_or_else(|| FrameRate::new(timecode.fps.max(1) as i64, 1));
                    let off = units_to_ticks(self.i32(clip, "OMFI:SCLP:StartTime").unwrap_or(0), rate.0, rate.1);
                    Some((timecode.start + tcr.frame_at(off), tcr))
                });
                let mut s = Source {
                    key,
                    name: self.string(mob, "OMFI:MOBJ:Name").unwrap_or_default(),
                    kind: CKind::Sound,
                    path,
                    channel,
                    channels: if channel.is_some() { 1 } else { file_channels },
                    file_channels,
                    width: 0,
                    height: 0,
                    frame_rate: FrameRate::FPS_25,
                    sample_rate,
                    bits,
                    length,
                    offset: Tick::ZERO,
                    start_tc: tc.map(|t| t.0),
                    tc_rate: tc.map(|t| t.1).unwrap_or(FrameRate::FPS_25),
                    embedded: None,
                    markers: Arc::default(),
                    nested: None,
                };
                if let Some(&value) = self.media.get(&id) {
                    match self.embedded_audio(value) {
                        Ok(audio) => {
                            let ch = u32::from(audio.channels);
                            s.embedded = Some(audio.pcm);
                            // The audio can have fewer channels than the descriptor's summary says.
                            s.channel = s.channel.filter(|_| ch > 1).map(|c| c.min(ch - 1));
                            s.file_channels = ch;
                            s.channels = if s.channel.is_some() { 1 } else { ch };
                            s.sample_rate = audio.sample_rate;
                            s.bits = audio.bits;
                        }
                        Err(warning) => self.report.warn(warning),
                    }
                }
                let i = self.doc.sources.len();
                self.doc.sources.push(s);
                self.sources.insert(skey, i);
                Some((i, start))
            }
            _ => {
                self.report.warn("nested OMF compositions are not supported (imported as gaps)");
                None
            }
        }
    }
}

/// The frame rate of a timecode that counts `fps` frames a second: drop-frame counts 30 for 29.97.
fn timecode_rate(fps: u16, drop: bool) -> FrameRate {
    if drop && fps.is_multiple_of(30) { FrameRate::new(i64::from(fps) * 1000, 1001) } else { FrameRate::new(fps.into(), 1) }
}

#[cfg(test)]
mod tests {
    use super::super::bento::Writer;
    use super::super::tests::{in_the_standard_layout, standard_layout};
    use super::*;

    fn obj(w: &mut Writer, class: &[u8; 4]) -> u32 {
        let id = w.new_object();
        w.set(id, "OMFI:OOBJ:ObjClass", "omfi:ClassID", class);
        id
    }
    fn list(w: &mut Writer, o: u32, p: &str, targets: &[u32]) {
        let mut v = (targets.len() as u16).to_be_bytes().to_vec();
        for t in targets {
            v.extend_from_slice(&t.to_be_bytes());
        }
        w.set(o, p, "omfi:ObjRefArray", &v);
    }

    fn sound_sequence(w: &mut Writer, mob: u32, sequence: u32) {
        let kind = obj(w, b"DDEF");
        w.set(kind, "OMFI:DDEF:DataKindID", "omfi:UniqueName", b"omfi:data:Sound");
        w.set(sequence, "OMFI:CPNT:DataKind", "omfi:ObjRef", &kind.to_be_bytes());
        let slot = obj(w, b"MSLT");
        w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &sequence.to_be_bytes());
        list(w, mob, "OMFI:MOBJ:Slots", &[slot]);
    }

    #[test]
    fn a_clip_after_an_unresolved_component_does_not_hide_its_composition() {
        let mut w = Writer::new();
        let [head, first, second, seq, clip] = [b"HEAD", b"CMOB", b"CMOB", b"SEQU", b"SCLP"].map(|class| obj(&mut w, class));
        list(&mut w, head, "OMFI:HEAD:Mobs", &[first, second]);
        w.set(second, "OMFI:MOBJ:Name", "omfi:String", b"Second");
        w.set(second, "OMFI:MOBJ:MobID", "omfi:UID", &[1; 12]);
        w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[1; 12]);
        w.set(seq, "OMFI:CPNT:Length", "omfi:Length32", &10i32.to_be_bytes());
        list(&mut w, seq, "OMFI:SEQU:Components", &[u32::MAX, clip]);
        sound_sequence(&mut w, first, seq);
        let mut report = Report::default();
        let doc = read(&w.finish(), &mut report).unwrap();
        assert_eq!(doc.compositions.len(), 2);
        assert_eq!(doc.compositions[1].name, "Second");
        assert!(matches!(doc.compositions[0].tracks[0].items[..], [CItem::Filler(_)]));
        assert!(report.mentions("does not list"), "{report}");
    }

    #[test]
    fn a_truncated_component_array_leaves_a_gap_and_warns() {
        let mut w = Writer::new();
        let [_head, mob, seq, fill] = [b"HEAD", b"CMOB", b"SEQU", b"FILL"].map(|class| obj(&mut w, class));
        let [declared, first_len] = [20i32, 6];
        w.set(seq, "OMFI:CPNT:Length", "omfi:Length32", &declared.to_be_bytes());
        w.set(fill, "OMFI:CPNT:Length", "omfi:Length32", &first_len.to_be_bytes());
        let mut components = 3u16.to_be_bytes().to_vec();
        components.extend(fill.to_be_bytes());
        w.set(seq, "OMFI:SEQU:Components", "omfi:ObjRefArray", &components);
        sound_sequence(&mut w, mob, seq);
        let mut report = Report::default();
        let doc = read(&w.finish(), &mut report).unwrap();
        let items = &doc.compositions[0].tracks[0].items;
        assert!(matches!(items[..], [CItem::Filler(_), CItem::Filler(_)]));
        assert_eq!(items[0].len(), units_to_ticks(first_len.into(), 25, 1));
        assert_eq!(items[0].len() + items[1].len(), units_to_ticks(declared.into(), 25, 1));
        assert!(report.mentions("does not list"), "{report}");
    }

    #[test]
    fn a_short_slot_segment_reference_is_reported() {
        for segment in [None, Some(&[1, 2, 3][..])] {
            let mut w = Writer::new();
            let [_head, mob, slot] = [b"HEAD", b"CMOB", b"MSLT"].map(|class| obj(&mut w, class));
            list(&mut w, mob, "OMFI:MOBJ:Slots", &[slot]);
            if let Some(value) = segment {
                w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", value);
            }
            let mut report = Report::default();
            let doc = read(&w.finish(), &mut report).unwrap();
            assert!(doc.compositions[0].tracks.is_empty());
            assert_eq!(report.mentions("does not list"), segment.is_some(), "{report}");
        }
    }

    fn with_unresolved_entry(bytes: &[u8], obj: u32, prop: &str, index: usize) -> Vec<u8> {
        let mut file = in_the_standard_layout(bytes);
        let c = Container::open(&file).unwrap();
        let value = c.get(obj, prop).unwrap();
        let key = file.windows(value.len()).position(|w| w == value).unwrap() + 2 + 4 * index;
        file[key..key + 4].fill(0);
        file
    }

    fn search(max_visits: usize, max_pending: usize, build: impl FnOnce(&mut Writer) -> u32) -> std::result::Result<Option<u32>, SearchLimit> {
        let mut w = Writer::new();
        let root = build(&mut w);
        let bytes = w.finish();
        let c = Container::open(&bytes).unwrap();
        let mut report = Report::default();
        let mut r = R::new(&c, &mut report, true, 0);
        r.search_within(root, &mut SearchWindow::default(), max_visits, max_pending, &mut 0).map(|found| found.map(|found| found.clip))
    }

    #[test]
    fn clip_search_reports_its_limits() {
        // found within the limits
        assert!(matches!(
            search(10, 10, |w| {
                let (s, c) = (obj(w, b"SEQU"), obj(w, b"SCLP"));
                list(w, s, "OMFI:SEQU:Components", &[c]);
                s
            }),
            Ok(Some(_))
        ));
        // too many distinct components before any clip
        assert!(
            search(5, 1000, |w| {
                let (s, f) = (obj(w, b"SEQU"), (0..20).map(|_| obj(w, b"FILL")).collect::<Vec<_>>());
                list(w, s, "OMFI:SEQU:Components", &f);
                s
            })
            .is_err()
        );
        // few visits, but sequences that each queue a long list of references
        assert!(
            search(1000, 500, |w| {
                let f = obj(w, b"FILL");
                let inner: Vec<u32> = (0..20).map(|_| obj(w, b"SEQU")).collect();
                for &i in &inner {
                    list(w, i, "OMFI:SEQU:Components", &[f; 100]);
                }
                let s = obj(w, b"SEQU");
                list(w, s, "OMFI:SEQU:Components", &inner);
                s
            })
            .is_err()
        );
        // a search that ends without a clip is not a limit
        assert!(matches!(search(10, 10, |w| obj(w, b"FILL")), Ok(None)));
    }

    #[test]
    fn scope_reference_chains_spend_the_search_budget() {
        let chain = |w: &mut Writer| {
            let [scope, clip, reference] = [b"NEST", b"SCLP", b"SREF"].map(|class| obj(w, class));
            w.set(reference, "OMFI:SREF:RelativeScope", "omfi:UInt32", &0u32.to_be_bytes());
            w.set(reference, "OMFI:SREF:RelativeSlot", "omfi:UInt32", &1u32.to_be_bytes());
            list(w, scope, "OMFI:NEST:Slots", &[clip, reference, reference, reference]);
            scope
        };
        assert!(matches!(search(5, 8, chain), Ok(Some(_))));
        assert!(search(4, 8, chain).is_err());
        assert!(search(5, 7, chain).is_err());
    }

    #[test]
    fn a_reference_out_of_many_scopes_spends_the_search_budget() {
        // ten scopes in the last slot of an outer one: 11 scopes, the reference and the clip
        let build = |w: &mut Writer| {
            let [outer, clip, reference] = [b"NEST", b"SCLP", b"SREF"].map(|class| obj(w, class));
            w.set(reference, "OMFI:SREF:RelativeScope", "omfi:UInt32", &10u32.to_be_bytes());
            w.set(reference, "OMFI:SREF:RelativeSlot", "omfi:UInt32", &1u32.to_be_bytes());
            let inner = (0..10).fold(reference, |slot, _| {
                let scope = obj(w, b"NEST");
                list(w, scope, "OMFI:NEST:Slots", &[slot]);
                scope
            });
            list(w, outer, "OMFI:NEST:Slots", &[clip, inner]);
            outer
        };
        // queued: the root, 12 slots, the scopes around each scope (1 to 10), the 10 passed on the way out, the clip
        let queued = 1 + 12 + 55 + 10 + 1;
        assert!(matches!(search(13, queued, build), Ok(Some(_))));
        assert!(search(12, queued, build).is_err());
        assert!(search(13, queued - 1, build).is_err());
    }

    #[test]
    fn a_scope_that_contains_itself_does_not_end_the_search() {
        let found = search(10, 10, |w| {
            let [sequence, scope, clip] = [b"SEQU", b"NEST", b"SCLP"].map(|class| obj(w, class));
            list(w, scope, "OMFI:NEST:Slots", &[scope]);
            list(w, sequence, "OMFI:SEQU:Components", &[scope, clip]);
            sequence
        });
        assert!(matches!(found, Ok(Some(_))));
    }

    #[test]
    fn an_empty_or_unresolved_scope_is_skipped_in_a_sequence() {
        for (slots, missing_component) in [(&[][..], false), (&[0], false), (&[], true)] {
            let result = search(10, 10, |w| {
                let [seq, nest, clip] = [b"SEQU", b"NEST", b"SCLP"].map(|class| obj(w, class));
                list(w, nest, "OMFI:NEST:Slots", slots);
                let first = if missing_component { 0 } else { nest };
                list(w, seq, "OMFI:SEQU:Components", &[first, clip]);
                seq
            });
            assert_eq!(result.unwrap().is_some(), !missing_component);
        }
    }

    #[test]
    fn skipped_slots_spend_the_budget() {
        let mut w = Writer::new();
        let head = obj(&mut w, b"HEAD");
        let cm = obj(&mut w, b"CMOB");
        let slot = obj(&mut w, b"MSLT");
        list(&mut w, cm, "OMFI:MOBJ:Slots", &[slot; 200]);
        list(&mut w, head, "OMFI:HEAD:Mobs", &[cm]);
        list(&mut w, head, "OMFI:HEAD:PrimaryMobs", &[cm]);
        let bytes = w.finish();
        let mut report = Report::default();
        read_with_budget(&bytes, &mut report, 50).unwrap();
        assert!(report.mentions(BUDGET_WARNING), "slots with no segment cost nothing before");
    }

    #[test]
    fn unresolved_slots_spend_the_budget() {
        let mut w = Writer::new();
        let head = obj(&mut w, b"HEAD");
        let cm = obj(&mut w, b"CMOB");
        let slot = obj(&mut w, b"MSLT");
        list(&mut w, cm, "OMFI:MOBJ:Slots", &[slot]);
        list(&mut w, head, "OMFI:HEAD:Mobs", &[cm]);
        list(&mut w, head, "OMFI:HEAD:PrimaryMobs", &[cm; 4]);
        let file = with_unresolved_entry(&w.finish(), cm, "OMFI:MOBJ:Slots", 0);
        let mut report = Report::default();
        let doc = read_with_budget(&file, &mut report, 4).unwrap();
        assert_eq!(doc.compositions.len(), 2);
        assert!(report.mentions(BUDGET_WARNING));
        assert!(report.mentions("does not list"));
    }

    #[test]
    fn a_source_clip_search_is_made_once_per_segment() {
        let mut w = Writer::new();
        let (s, c) = (obj(&mut w, b"SEQU"), obj(&mut w, b"SCLP"));
        list(&mut w, s, "OMFI:SEQU:Components", &[c]);
        let bytes = w.finish();
        let c = Container::open(&bytes).unwrap();
        let mut report = Report::default();
        let mut r = R::new(&c, &mut report, true, 0);
        let first = r.first_clip(s).ok();
        assert!(matches!(first, Some(Some(_))));
        assert_eq!(r.clip_search.len(), 1);
        assert_eq!(r.first_clip(s).ok(), first);
        assert_eq!(r.clip_search.len(), 1);
    }

    #[test]
    fn repeated_slots_and_compositions_spend_the_budget() {
        let mut w = Writer::new();
        let head = obj(&mut w, b"HEAD");
        let cm = obj(&mut w, b"CMOB");
        let dd = obj(&mut w, b"DDEF");
        w.set(dd, "OMFI:DDEF:DataKindID", "omfi:UniqueName", b"omfi:data:Sound\0");
        let fill = obj(&mut w, b"FILL");
        w.set(fill, "OMFI:CPNT:DataKind", "omfi:ObjRef", &dd.to_be_bytes());
        let slot = obj(&mut w, b"MSLT");
        w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &fill.to_be_bytes());
        list(&mut w, cm, "OMFI:MOBJ:Slots", &[slot; 200]);
        list(&mut w, head, "OMFI:HEAD:Mobs", &[cm]);
        list(&mut w, head, "OMFI:HEAD:PrimaryMobs", &[cm; 200]);
        let bytes = w.finish();
        let mut report = Report::default();
        let doc = read_with_budget(&bytes, &mut report, 50).unwrap();
        let tracks: usize = doc.compositions.iter().map(|c| c.tracks.len()).sum();
        assert!(tracks <= 50, "{tracks} tracks from a budget of 50");
        assert!(doc.compositions.len() <= 2, "{} compositions", doc.compositions.len());
        assert!(report.has_warnings());
    }

    fn with_reader<T>(bytes: &[u8], budget: usize, search_budget: usize, f: impl FnOnce(&mut R) -> T) -> (T, Report) {
        let c = Container::open(bytes).unwrap();
        let mut report = Report::default();
        let mut r = R::new(&c, &mut report, true, budget);
        r.search_budget = search_budget;
        let out = f(&mut r);
        (out, report)
    }

    #[test]
    fn the_first_slot_of_a_repeated_track_is_found_and_a_missing_track_is_not() {
        let mut w = Writer::new();
        let mob = obj(&mut w, b"SMOB");
        let slots = [7u32, 8, 7].map(|track| {
            let (slot, desc) = (obj(&mut w, b"MSLT"), obj(&mut w, b"TRKD"));
            w.set(slot, "OMFI:MSLT:TrackDesc", "omfi:ObjRef", &desc.to_be_bytes());
            w.set(desc, "OMFI:TRKD:TrackID", "omfi:UInt32", &track.to_be_bytes());
            slot
        });
        let untracked = obj(&mut w, b"MSLT");
        list(&mut w, mob, "OMFI:MOBJ:Slots", &[untracked, slots[0], slots[1], slots[2]]);
        let bytes = w.finish();
        // the first lookup reads the list, the later ones find it in the index
        let (found, _) = with_reader(&bytes, 0, 0, |r| [7, 7, 8, 9].map(|track| r.slot_of(mob, track)));
        assert_eq!(found, [Some(slots[0]), Some(slots[0]), Some(slots[1]), None]);
        let (found, _) = with_reader(&bytes, 0, 0, |r| [9, 8].map(|track| r.slot_of(mob, track)));
        assert_eq!(found, [None, Some(slots[1])]);
        // a list read again after the index dropped it spends from the slot budget again
        let (_, report) = with_reader(&bytes, 0, 0, |r| {
            r.slot_budget = 9;
            for (found, left) in [(Some(slots[1]), 5), (Some(slots[1]), 1), (None, 1)] {
                assert_eq!((r.slot_of(mob, 8), r.slot_budget), (found, left));
                r.slots = SlotIndex::default();
            }
        });
        assert!(report.mentions(SLOT_WARNING), "{report}");
    }

    #[test]
    fn the_slot_index_drops_earlier_mobs_at_its_limit() {
        let slots = |n: usize| MobSlots { by_track: (0..n as u32).map(|track| (track, track)).collect(), sound: n };
        let mut index = SlotIndex::default();
        index.insert(1, slots(MAX_INDEXED_SLOTS - 1));
        index.insert(2, slots(1));
        assert_eq!((index.mobs.len(), index.kept), (2, MAX_INDEXED_SLOTS));
        index.insert(3, slots(2));
        assert_eq!((index.mobs.len(), index.kept), (1, 2));
        assert_eq!(index.mobs[&3].by_track.len(), 2);
    }

    #[test]
    fn a_new_source_reads_the_slots_of_its_mob_once() {
        let mut w = Writer::new();
        let [mob, slot, track, fill, media] = [b"SMOB", b"MSLT", b"TRKD", b"FILL", b"WAVD"].map(|class| obj(&mut w, class));
        w.set(slot, "OMFI:MSLT:TrackDesc", "omfi:ObjRef", &track.to_be_bytes());
        w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &fill.to_be_bytes());
        w.set(track, "OMFI:TRKD:TrackID", "omfi:UInt32", &7u32.to_be_bytes());
        w.set(media, "OMFI:MDFL:SampleRate", "omfi:Rational", &[48_000i32.to_be_bytes(), 1i32.to_be_bytes()].concat());
        w.set(mob, "OMFI:SMOB:MediaDescription", "omfi:ObjRef", &media.to_be_bytes());
        list(&mut w, mob, "OMFI:MOBJ:Slots", &[slot]);
        with_reader(&w.finish(), 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.slot_budget = 1;
            r.mobs.insert([1; 12], mob);
            assert_eq!(r.resolve([1; 12], 7, Tick::ZERO, None, 0), Some((0, Tick::ZERO)));
            assert_eq!(r.slots.mobs[&mob].by_track, HashMap::from([(7, slot)]));
        });
    }

    #[test]
    fn sources_on_one_tape_read_its_slots_once() {
        for (tape_segment, start_tcs) in [(b"TCCP", [Some(100), Some(150)]), (b"FILL", [None, None])] {
            let mut w = Writer::new();
            let [mob, media, tape, tape_slot, segment] = [b"SMOB", b"WAVD", b"SMOB", b"MSLT", tape_segment].map(|class| obj(&mut w, class));
            w.set(media, "OMFI:MDFL:SampleRate", "omfi:Rational", &[48_000i32.to_be_bytes(), 1i32.to_be_bytes()].concat());
            w.set(mob, "OMFI:SMOB:MediaDescription", "omfi:ObjRef", &media.to_be_bytes());
            w.set(tape_slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &segment.to_be_bytes());
            w.set(segment, "OMFI:TCCP:Start", "omfi:Position32", &100i32.to_be_bytes());
            list(&mut w, tape, "OMFI:MOBJ:Slots", &[tape_slot]);
            // the second source starts two seconds, 50 frames, into the tape
            let slots = [(1u32, 0i32), (2, 96_000)].map(|(track, start)| {
                let [slot, desc, clip] = [b"MSLT", b"TRKD", b"SCLP"].map(|class| obj(&mut w, class));
                w.set(slot, "OMFI:MSLT:TrackDesc", "omfi:ObjRef", &desc.to_be_bytes());
                w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &clip.to_be_bytes());
                w.set(desc, "OMFI:TRKD:TrackID", "omfi:UInt32", &track.to_be_bytes());
                w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[2; 12]);
                w.set(clip, "OMFI:SCLP:StartTime", "omfi:Position32", &start.to_be_bytes());
                slot
            });
            list(&mut w, mob, "OMFI:MOBJ:Slots", &slots);
            let (_, report) = with_reader(&w.finish(), 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
                // the two slots of the sources' mob and the one of the tape
                r.slot_budget = 3;
                r.mobs.extend([([1; 12], mob), ([2; 12], tape)]);
                for (track, source) in [(1, 0), (2, 1)] {
                    assert_eq!(r.resolve([1; 12], track, Tick::ZERO, None, 0), Some((source, Tick::ZERO)));
                }
                assert_eq!([r.doc.sources[0].start_tc, r.doc.sources[1].start_tc], start_tcs);
            });
            assert!(!report.mentions(SLOT_WARNING), "{report}");
        }
    }

    #[test]
    fn a_truncated_sequence_keeps_its_net_duration() {
        let mut w = Writer::new();
        let [seq, first, transition, last] = [b"SEQU", b"FILL", b"TRAN", b"FILL"].map(|class| obj(&mut w, class));
        let [first_len, overlap, last_len] = [10i32, 3, 8];
        let declared = first_len - overlap + last_len;
        for (id, len) in [(seq, declared), (first, first_len), (transition, overlap), (last, last_len)] {
            w.set(id, "OMFI:CPNT:Length", "omfi:Length32", &len.to_be_bytes());
        }
        list(&mut w, seq, "OMFI:SEQU:Components", &[first, transition, last]);
        let complete = w.finish();
        let unresolved = with_unresolved_entry(&complete, seq, "OMFI:SEQU:Components", 2);
        for (file, budget) in [(&complete, 3), (&unresolved, 10)] {
            let (items, _) = with_reader(file, budget, MAX_DOCUMENT_SEARCH_WORK, |r| r.segment(seq, (48_000, 1), 0));
            assert!(matches!(&items[..], [CItem::Filler(_), CItem::Transition(_), CItem::Filler(_)]));
            assert_eq!(items[0].len() - items[1].len() + items[2].len(), units_to_ticks(declared.into(), 48_000, 1));
        }
    }

    #[test]
    fn unresolved_sequence_entries_and_their_tail_spend_the_budget() {
        let mut w = Writer::new();
        let [seq, fill] = [b"SEQU", b"FILL"].map(|class| obj(&mut w, class));
        list(&mut w, seq, "OMFI:SEQU:Components", &[fill; 3]);
        let file = with_unresolved_entry(&w.finish(), seq, "OMFI:SEQU:Components", 0);
        with_reader(&file, 10, MAX_DOCUMENT_SEARCH_WORK, |r| {
            for remaining in [6, 2, 0] {
                r.segment(seq, (48_000, 1), 0);
                assert_eq!(r.budget, remaining);
            }
        });
    }

    #[test]
    fn a_missing_sequence_component_leaves_one_gap_for_the_remaining_duration() {
        let mut w = Writer::new();
        let [seq, first, last] = [b"SEQU", b"FILL", b"FILL"].map(|class| obj(&mut w, class));
        let [declared, first_len, last_len] = [20i32, 6, 5];
        for (id, len) in [(seq, declared), (first, first_len), (last, last_len)] {
            w.set(id, "OMFI:CPNT:Length", "omfi:Length32", &len.to_be_bytes());
        }
        list(&mut w, seq, "OMFI:SEQU:Components", &[first, u32::MAX, last]);
        with_reader(&w.finish(), 10, MAX_DOCUMENT_SEARCH_WORK, |r| {
            let items = r.segment(seq, (48_000, 1), 0);
            assert!(matches!(&items[..], [CItem::Filler(_), CItem::Filler(_)]));
            assert_eq!(items[0].len(), units_to_ticks(first_len.into(), 48_000, 1));
            assert_eq!(items[1].len(), units_to_ticks((declared - first_len).into(), 48_000, 1));
            assert!(r.unresolved.get());
        });
    }

    #[test]
    fn the_rest_of_a_sequence_with_very_long_items_does_not_overflow() {
        let mut w = Writer::new();
        let [seq, long] = [b"SEQU", b"FILL"].map(|class| obj(&mut w, class));
        w.set(long, "OMFI:CPNT:Length", "omfi:Length32", &i32::MAX.to_be_bytes());
        list(&mut w, seq, "OMFI:SEQU:Components", &[long; 200]);
        let file = w.finish();
        let (items, _) = with_reader(&file, 180, MAX_DOCUMENT_SEARCH_WORK, |r| r.segment(seq, (1, 1), 0));
        assert_eq!(items.len(), 179);
    }

    #[test]
    fn the_gap_after_long_transitions_stays_within_the_time_limit() {
        let mut w = Writer::new();
        let [seq, transition] = [b"SEQU", b"TRAN"].map(|class| obj(&mut w, class));
        for id in [seq, transition] {
            w.set(id, "OMFI:CPNT:Length", "omfi:Length32", &i32::MAX.to_be_bytes());
        }
        let mut components = [transition; 128];
        components[127] = u32::MAX;
        list(&mut w, seq, "OMFI:SEQU:Components", &components);
        let (items, report) = with_reader(&w.finish(), 200, MAX_DOCUMENT_SEARCH_WORK, |r| r.segment(seq, (1, 1), 0));
        assert_eq!(items.len(), 128);
        assert!(report.mentions(GAP_WARNING), "{report}");
        assert!(matches!(items[127], CItem::Filler(len) if len == MAX_TIME));
    }

    #[test]
    fn long_items_and_long_transitions_of_a_sequence_cancel_out() {
        let mut w = Writer::new();
        let [seq, fill, transition] = [b"SEQU", b"FILL", b"TRAN"].map(|class| obj(&mut w, class));
        for (id, len) in [(seq, 0), (fill, i32::MAX), (transition, i32::MAX)] {
            w.set(id, "OMFI:CPNT:Length", "omfi:Length32", &len.to_be_bytes());
        }
        // 129 items of the time limit are longer than an `i64` holds
        let components = [&[fill; 129][..], &[transition; 129], &[u32::MAX]].concat();
        list(&mut w, seq, "OMFI:SEQU:Components", &components);
        let (items, report) = with_reader(&w.finish(), 300, MAX_DOCUMENT_SEARCH_WORK, |r| r.segment(seq, (1, 1), 0));
        assert_eq!(items[0].len(), MAX_TIME);
        assert_eq!(items.len(), 258, "no gap follows items that add up to the length of the sequence");
        assert!(!report.mentions(GAP_WARNING), "{report}");
    }

    #[test]
    fn fields_and_arrays_do_not_read_the_rest_of_a_long_value() {
        // one byte more than a whole value may have
        let long = |start: &[u8]| {
            let mut value = start.to_vec();
            value.resize((16 << 20) + 1, 0);
            value
        };
        let mut w = Writer::new();
        let target = obj(&mut w, b"FILL");
        let holder = w.new_object();
        w.set(holder, "OMFI:OOBJ:ObjClass", "omfi:ClassID", &long(b"SEQU"));
        w.set(holder, "OMFI:CPNT:Length", "omfi:Length32", &long(&7i32.to_be_bytes()));
        w.set(holder, "OMFI:MOBJ:MobID", "omfi:UID", &long(&[1; 12]));
        w.set(holder, "OMFI:MSLT:Segment", "omfi:ObjRef", &long(&target.to_be_bytes()));
        w.set(holder, "OMFI:MOBJ:Name", "omfi:String", &long(b"Name"));
        w.set(holder, "OMFI:CPNT:DataKind", "omfi:ObjRef", &target.to_be_bytes());
        w.set(target, "OMFI:DDEF:DataKindID", "omfi:UniqueName", &long(b"omfi:data:Sound"));
        let array = [&1u16.to_be_bytes()[..], &target.to_be_bytes()].concat();
        w.set(holder, "OMFI:SEQU:Components", "omfi:ObjRefArray", &long(&array));
        with_reader(&w.finish(), 0, 0, |r| {
            assert_eq!(r.class(holder), *b"SEQU");
            assert_eq!(r.len(holder), 7);
            assert_eq!(r.uid(holder, "OMFI:MOBJ:MobID"), Some([1; 12]));
            assert_eq!(r.string(holder, "OMFI:MOBJ:Name").as_deref(), Some("Name"));
            assert_eq!(r.data_kind(holder), "omfi:data:Sound");
            assert_eq!(r.r#ref(holder, "OMFI:MSLT:Segment"), Some(target));
            assert_eq!(r.ref_entries(holder, "OMFI:SEQU:Components"), [Some(target)]);
            assert!(!r.unresolved.get());
        });
    }

    /// A file mob with `slots` tracks, 1 and up, all on `media`.
    fn file_mob(w: &mut Writer, media: u32, slots: u32) -> u32 {
        let [mob, fill] = [b"SMOB", b"FILL"].map(|class| obj(w, class));
        let slots: Vec<u32> = (1..=slots)
            .map(|track| {
                let [slot, desc] = [b"MSLT", b"TRKD"].map(|class| obj(w, class));
                w.set(slot, "OMFI:MSLT:TrackDesc", "omfi:ObjRef", &desc.to_be_bytes());
                w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &fill.to_be_bytes());
                w.set(desc, "OMFI:TRKD:TrackID", "omfi:UInt32", &track.to_be_bytes());
                slot
            })
            .collect();
        w.set(media, "OMFI:MDFL:SampleRate", "omfi:Rational", &[48_000i32.to_be_bytes(), 1i32.to_be_bytes()].concat());
        w.set(mob, "OMFI:SMOB:MediaDescription", "omfi:ObjRef", &media.to_be_bytes());
        list(w, mob, "OMFI:MOBJ:Slots", &slots);
        mob
    }

    #[test]
    fn clips_with_one_long_name_keep_it_while_it_fits() {
        const LONG: usize = 1 << 20;
        const CLIPS: usize = 40;
        let mut w = Writer::new();
        let [media, clip, seq] = [b"WAVD", b"SCLP", b"SEQU"].map(|class| obj(&mut w, class));
        let mob = file_mob(&mut w, media, 1);
        w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[1; 12]);
        w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &1u32.to_be_bytes());
        w.set(clip, "FilmCraft:SCLP:ClipName", "omfi:String", &[b'n'; LONG]);
        list(&mut w, seq, "OMFI:SEQU:Components", &[clip; CLIPS]);
        let file = w.finish();
        let (lens, report) = with_reader(&file, 100, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.mobs.insert([1; 12], mob);
            let name_len = |item: &CItem| if let CItem::Clip(c) = item { Some(c.name.len()) } else { None };
            r.segment(seq, (48_000, 1), 0).iter().map(name_len).collect::<Vec<_>>()
        });
        // the file has the name once, and the names may take 16 MiB more
        let mut expected = vec![Some(LONG); 17];
        expected.resize(CLIPS, Some(0));
        assert_eq!(lens, expected);
        assert!(report.mentions(NAME_WARNING), "{report}");
    }

    #[test]
    fn a_name_longer_than_a_value_may_be_is_left_out_alone() {
        let mut w = Writer::new();
        let [longest, longer, short] = [b"CMOB"; 3].map(|class| obj(&mut w, class));
        for (mob, len) in [(longest, MAX_VALUE_BYTES), (longer, MAX_VALUE_BYTES + 1), (short, 5)] {
            w.set(mob, "OMFI:MOBJ:Name", "omfi:String", &vec![b'n'; len]);
        }
        let file = w.finish();
        for (mobs, lens, warned) in [([longest, short], [Some(MAX_VALUE_BYTES), Some(5)], false), ([longer, short], [None, Some(5)], true)] {
            let (read, report) = with_reader(&file, 0, 0, |r| mobs.map(|mob| r.string(mob, "OMFI:MOBJ:Name").map(|name| name.len())));
            assert_eq!(read, lens);
            assert_eq!(report.mentions(NAME_WARNING), warned, "{report}");
        }
    }

    /// A master mob whose tracks, 1 and up, each play track 1 of one of the mobs `targets`.
    fn master_mob(w: &mut Writer, name: &[u8], targets: &[u8]) -> u32 {
        let slots: Vec<u32> = (1u32..)
            .zip(targets)
            .map(|(track, &target)| {
                let [slot, desc, clip] = [b"MSLT", b"TRKD", b"SCLP"].map(|class| obj(w, class));
                w.set(slot, "OMFI:MSLT:TrackDesc", "omfi:ObjRef", &desc.to_be_bytes());
                w.set(slot, "OMFI:MSLT:Segment", "omfi:ObjRef", &clip.to_be_bytes());
                w.set(desc, "OMFI:TRKD:TrackID", "omfi:UInt32", &track.to_be_bytes());
                w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[target; 12]);
                w.set(clip, "OMFI:SCLP:SourceTrackID", "omfi:UInt32", &1u32.to_be_bytes());
                slot
            })
            .collect();
        let master = obj(w, b"MMOB");
        if !name.is_empty() {
            w.set(master, "OMFI:MOBJ:Name", "omfi:String", name);
        }
        list(w, master, "OMFI:MOBJ:Slots", &slots);
        master
    }

    /// Track 1 gets to the media through all three inner mobs, and track 2 through the last one alone.
    #[test]
    fn a_master_mob_names_a_source_again_when_it_is_nearer_to_the_clip() {
        let mut w = Writer::new();
        let media = obj(&mut w, b"WAVD");
        let file = file_mob(&mut w, media, 1);
        let far = master_mob(&mut w, b"Far", &[1]);
        let middle = master_mob(&mut w, b"Middle", &[2]);
        let unnamed = master_mob(&mut w, b"", &[3]);
        let outer = master_mob(&mut w, b"", &[4, 2]);
        with_reader(&w.finish(), 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.mobs.extend([([1; 12], file), ([2; 12], far), ([3; 12], middle), ([4; 12], unnamed), ([5; 12], outer)]);
            for (track, name) in [(1, "Middle"), (2, "Far"), (1, "Far")] {
                assert_eq!(r.resolve([5; 12], track, Tick::ZERO, None, 0), Some((0, Tick::ZERO)));
                assert_eq!(r.doc.sources[0].name, name);
            }
        });
    }

    #[test]
    fn a_source_keeps_the_name_of_the_master_mob_nearest_to_the_clip() {
        let mut w = Writer::new();
        let media = obj(&mut w, b"WAVD");
        let file = file_mob(&mut w, media, 1);
        let [first, second] = [b"First", b"Other"].map(|name| master_mob(&mut w, name, &[1]));
        let outer = master_mob(&mut w, b"Outer", &[2, 3]);
        with_reader(&w.finish(), 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.mobs.extend([([1; 12], file), ([2; 12], first), ([3; 12], second), ([4; 12], outer)]);
            for track in [1, 2] {
                assert_eq!(r.resolve([4; 12], track, Tick::ZERO, None, 0), Some((0, Tick::ZERO)));
                assert_eq!(r.doc.sources[0].name, "Outer");
            }
        });
    }

    /// Track 1 gets to the named mob through an unnamed one, and track 2 directly.
    #[test]
    fn a_nearer_master_mob_whose_name_the_source_has_is_not_read_again() {
        let mut w = Writer::new();
        let media = obj(&mut w, b"WAVD");
        let file = file_mob(&mut w, media, 1);
        let master = master_mob(&mut w, b"Master", &[1]);
        let unnamed = master_mob(&mut w, b"", &[2]);
        let outer = master_mob(&mut w, b"", &[3, 2]);
        with_reader(&w.finish(), 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.mobs.extend([([1; 12], file), ([2; 12], master), ([3; 12], unnamed), ([4; 12], outer)]);
            let left = r.names.left();
            for (track, depth) in [(1, 2), (2, 1)] {
                assert_eq!(r.resolve([4; 12], track, Tick::ZERO, None, 0), Some((0, Tick::ZERO)));
                assert_eq!(r.doc.sources[0].name, "Master");
                assert_eq!(r.named_at[&0], (depth, master));
            }
            assert_eq!(left - r.names.left(), "Master".len());
        });
    }

    #[test]
    fn a_damaged_name_spends_what_was_read_of_it() {
        let mut w = Writer::new();
        let mob = obj(&mut w, b"SMOB");
        w.set(mob, "OMFI:MOBJ:Name", "omfi:String", b"a damaged name");
        // one more segment, past the end of the file
        let file = standard_layout(&w.finish(), |b, property, value| {
            b.segment(5, value);
            if property == Some("OMFI:MOBJ:Name") {
                b.op(6, &[1 << 30, 5]);
            }
        });
        with_reader(&file, 0, 0, |r| {
            let left = r.names.left();
            assert_eq!(r.string(mob, "OMFI:MOBJ:Name"), None);
            assert_eq!(left - r.names.left(), "a damaged name".len());
        });
    }

    #[test]
    fn compositions_are_searched_for_used_mobs_only_without_primary_mobs() {
        for primary in [false, true] {
            let mut w = Writer::new();
            let [head, first, second] = [b"HEAD", b"CMOB", b"CMOB"].map(|class| obj(&mut w, class));
            let slot = obj(&mut w, b"MSLT");
            list(&mut w, second, "OMFI:MOBJ:Slots", &[slot, u32::MAX]);
            list(&mut w, head, "OMFI:HEAD:Mobs", &[first, second]);
            if primary {
                list(&mut w, head, "OMFI:HEAD:PrimaryMobs", &[first]);
            }
            let mut report = Report::default();
            let doc = read(&w.finish(), &mut report).unwrap();
            assert_eq!(doc.compositions.len(), if primary { 1 } else { 2 });
            // the composition that is left out is not looked at
            assert_eq!(report.mentions("does not list"), !primary, "{report}");
        }
    }

    #[test]
    fn the_name_of_a_master_mob_is_read_once_per_source() {
        let mut w = Writer::new();
        let media = obj(&mut w, b"WAVD");
        let mob = file_mob(&mut w, media, 1);
        let master = master_mob(&mut w, b"Master", &[1]);
        with_reader(&w.finish(), 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.mobs.extend([([1; 12], mob), ([2; 12], master)]);
            let left = r.names.left();
            for _ in 0..3 {
                assert_eq!(r.resolve([2; 12], 1, Tick::ZERO, None, 0), Some((0, Tick::ZERO)));
            }
            assert_eq!(r.doc.sources[0].name, "Master");
            assert_eq!(left - r.names.left(), "Master".len());
        });
    }

    #[test]
    fn lists_of_used_mobs_spend_the_reference_budget() {
        let mut w = Writer::new();
        let [root, first, second, clip, fill] = [b"SEQU", b"SEQU", b"SEQU", b"SCLP", b"FILL"].map(|class| obj(&mut w, class));
        w.set(clip, "OMFI:SCLP:SourceID", "omfi:UID", &[1; 12]);
        list(&mut w, root, "OMFI:SEQU:Components", &[first, second]);
        list(&mut w, first, "OMFI:SEQU:Components", &[fill; 3]);
        list(&mut w, second, "OMFI:SEQU:Components", &[clip, fill, fill]);
        let file = w.finish();
        for (budget, left, found) in [(8, 0, true), (7, 2, false)] {
            let (used, report) = with_reader(&file, 0, 0, |r| {
                r.reference_budget = budget;
                let mut used = HashSet::new();
                r.collect_refs(root, &mut used, &mut HashSet::new(), &mut 0, 0);
                assert_eq!(r.reference_budget, left);
                used
            });
            assert_eq!(used.contains(&[1; 12]), found);
            assert_eq!(report.mentions(REFERENCE_WARNING), !found, "{report}");
        }
    }

    #[test]
    fn locator_lists_spend_the_reference_budget() {
        let mut w = Writer::new();
        let [media, locator, other] = [b"WAVD", b"UNXL", b"TXTL"].map(|class| obj(&mut w, class));
        let mob = file_mob(&mut w, media, 2);
        w.set(locator, "OMFI:UNXL:PathName", "omfi:String", b"/a.wav");
        list(&mut w, media, "OMFI:MDES:Locator", &[other, locator]);
        let (_, report) = with_reader(&w.finish(), 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
            r.reference_budget = 3;
            r.mobs.insert([1; 12], mob);
            for (track, source, path) in [(1, 0, Some("/a.wav")), (2, 1, None)] {
                assert_eq!(r.resolve([1; 12], track, Tick::ZERO, None, 0), Some((source, Tick::ZERO)));
                assert_eq!(r.doc.sources[source].path.as_deref(), path);
            }
        });
        assert!(report.mentions(REFERENCE_WARNING), "{report}");
    }

    #[test]
    fn effect_slots_spend_the_effect_budget() {
        let mut w = Writer::new();
        let [effect, slot, input] = [b"EFFE", b"ESLT", b"FILL"].map(|class| obj(&mut w, class));
        let [effect_len, input_len] = [9i32, 7];
        w.set(effect, "OMFI:CPNT:Length", "omfi:Length32", &effect_len.to_be_bytes());
        w.set(input, "OMFI:CPNT:Length", "omfi:Length32", &input_len.to_be_bytes());
        w.set(slot, "OMFI:ESLT:ArgID", "omfi:ArgIDType", &(-1i32).to_be_bytes());
        w.set(slot, "OMFI:ESLT:ArgValue", "omfi:ObjRef", &input.to_be_bytes());
        // the slot that is not found counts too
        list(&mut w, effect, "OMFI:EFFE:EffectSlots", &[slot, u32::MAX]);
        let (_, report) = with_reader(&w.finish(), 10, 0, |r| {
            r.effect_budget = 5;
            for left in [3, 1, 1] {
                let items = r.segment(effect, (48_000, 1), 0);
                assert_eq!(CItem::total(&items), i128::from(units_to_ticks(effect_len.into(), 48_000, 1).0));
                assert_eq!(r.effect_budget, left);
            }
        });
        assert!(report.mentions(EFFECT_WARNING), "{report}");
    }

    #[test]
    fn gain_points_spend_the_effect_budget() {
        let mut w = Writer::new();
        let [gain, point] = [b"VVAL", b"CTLP"].map(|class| obj(&mut w, class));
        let half = [1i32.to_be_bytes(), 2i32.to_be_bytes()].concat();
        w.set(point, "OMFI:CTLP:Time", "omfi:Rational", &half);
        w.set(point, "OMFI:CTLP:Value", "omfi:Rational", &half);
        list(&mut w, gain, "OMFI:VVAL:PointList", &[point; 3]);
        let (_, report) = with_reader(&w.finish(), 0, 0, |r| {
            r.effect_budget = 6;
            for (left, points) in [(3, Some(3)), (0, Some(3)), (0, None)] {
                let read = r.gain(gain, Tick(100)).map(|g| match g {
                    Gain::Varying { points, .. } => points.len(),
                    Gain::Constant(_) => 0,
                });
                assert_eq!((r.effect_budget, read), (left, points));
            }
        });
        assert!(report.mentions(EFFECT_WARNING), "{report}");
    }

    #[test]
    fn an_unresolved_entry_before_the_first_source_clip_ends_the_search() {
        let mut w = Writer::new();
        let [first, last, inner, clip, filler] = [b"SEQU", b"SEQU", b"SEQU", b"SCLP", b"FILL"].map(|class| obj(&mut w, class));
        list(&mut w, first, "OMFI:SEQU:Components", &[inner, clip]);
        list(&mut w, last, "OMFI:SEQU:Components", &[clip, inner]);
        list(&mut w, inner, "OMFI:SEQU:Components", &[filler]);
        let file = with_unresolved_entry(&w.finish(), inner, "OMFI:SEQU:Components", 0);
        with_reader(&file, 0, MAX_DOCUMENT_SEARCH_WORK, |r| {
            assert!(matches!(r.first_clip(first), Ok(None)));
            assert!(matches!(r.first_clip(last), Ok(Some(id)) if id == clip));
        });
    }

    #[test]
    fn depth_limited_components_spend_the_budget() {
        // a chain 33 sequences deep whose last one repeats a depth-limited sequence many times
        let mut w = Writer::new();
        let deep = obj(&mut w, b"SEQU");
        let chain: Vec<u32> = (0..33).map(|_| obj(&mut w, b"SEQU")).collect();
        for pair in chain.windows(2) {
            list(&mut w, pair[0], "OMFI:SEQU:Components", &[pair[1]]);
        }
        list(&mut w, chain[32], "OMFI:SEQU:Components", &[deep; 1000]);
        let bytes = w.finish();
        let (items, report) = with_reader(&bytes, 100, MAX_DOCUMENT_SEARCH_WORK, |r| r.segment(chain[0], (48_000, 1), 0));
        assert!(items.len() <= 100, "{} items from a budget of 100", items.len());
        assert!(report.mentions(BUDGET_WARNING));
    }

    #[test]
    fn source_clip_searches_share_a_document_budget() {
        // distinct roots over one shared clip-free graph
        let mut w = Writer::new();
        let fills: Vec<u32> = (0..50).map(|_| obj(&mut w, b"FILL")).collect();
        let shared = obj(&mut w, b"SEQU");
        list(&mut w, shared, "OMFI:SEQU:Components", &fills);
        let roots: Vec<u32> = (0..30).map(|_| obj(&mut w, b"SEQU")).collect();
        for &root in &roots {
            list(&mut w, root, "OMFI:SEQU:Components", &[shared]);
        }
        let bytes = w.finish();
        let (results, _) = with_reader(&bytes, 0, 500, |r| roots.iter().map(|&root| r.first_clip(root)).collect::<Vec<_>>());
        assert!(matches!(results[0], Ok(None)), "the first search fits");
        assert!(results.iter().any(|r| r.is_err()), "later searches run out of the shared budget");
        let (results, _) = with_reader(&bytes, 0, MAX_DOCUMENT_SEARCH_WORK, |r| roots.iter().map(|&root| r.first_clip(root)).collect::<Vec<_>>());
        assert!(results.iter().all(|r| matches!(r, Ok(None))));
    }
}
