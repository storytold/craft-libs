//! Exact audio edit lists for hosts that must preserve missing file references. Uses the
//! shared AAF object reader, data definitions and file-package identity conversion.
//! No locator is opened. Unsupported audio structures are reported before handing off edits.
use super::FileReference;
use super::ids::{cls, def, pid};
use super::linked_audio::DescriptorKind;
use super::read::{
    DataKind, amplitude, compose_gain, data_kind, follows_lines, is_gain, is_pan, markers_of, package_umid, pan, stored_effect, top_level, usable,
    wraps_track,
};
use super::store::{self, Obj};
use crate::model::{CMarker, Gain, MAX_TIME, TrackMix, units_to_ticks};
use crate::{Error, Result};
use craft_cfb::{CompoundFile, Limits};
use craft_timeline::time::Tick;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

fn bad(message: impl Into<String>) -> Error {
    Error::Parse { format: "AAF", message: message.into() }
}

/// Reduced rational, used for seconds and rates without rounding intermediate edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio(pub i64, pub i64);
impl Ratio {
    fn reduced(n: i128, d: i128) -> Result<Self> {
        if n < 0 || d <= 0 {
            return Err(bad("negative time or invalid rate"));
        }
        let (mut a, mut b) = (n, d);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Ok(Self(i64::try_from(n / a).map_err(|_| bad("time overflow"))?, i64::try_from(d / a).map_err(|_| bad("time overflow"))?))
    }
    fn units(self, n: i64) -> Result<Self> {
        Self::reduced(i128::from(n) * i128::from(self.1), i128::from(self.0))
    }
    fn plus(self, other: Self) -> Result<Self> {
        Self::reduced(i128::from(self.0) * i128::from(other.1) + i128::from(other.0) * i128::from(self.1), i128::from(self.1) * i128::from(other.1))
    }
    fn minus(self, other: Self) -> Result<Self> {
        Self::reduced(i128::from(self.0) * i128::from(other.1) - i128::from(other.0) * i128::from(self.1), i128::from(self.1) * i128::from(other.1))
    }
    fn rounded(self) -> i64 {
        let whole = self.0 / self.1;
        let rem = self.0 % self.1;
        whole + i64::from(rem > self.1 - rem || (rem == self.1 - rem && whole % 2 != 0))
    }
    fn exceeds(self, rhs: Self) -> bool {
        i128::from(self.0) * i128::from(rhs.1) > i128::from(rhs.0) * i128::from(self.1)
    }
}

/// One external file and its declared properties.
pub struct FileSource {
    /// Package and source slot, independent of the editorial master and physical track.
    pub reference: FileReference,
    /// File SourceMob name.
    pub name: String,
    /// Original network locator, when present.
    pub locator: Option<String>,
    /// File descriptor class.
    pub kind: DescriptorKind,
    /// The descriptor explicitly identifies the MXF container, independent of its locator.
    pub mxf_container: bool,
    /// Declared PCM channels. A WAVE descriptor can require probing its file.
    pub channels: Option<u32>,
    /// Optional physical track number. A mono file can carry any editorial channel number.
    pub physical_track: Option<u32>,
    /// Audio sample frames.
    pub frames: u64,
    /// Samples per second.
    pub sample_rate: u32,
}
impl FileSource {
    fn length(&self) -> Result<Ratio> {
        Ratio::reduced(i128::from(self.frames), i128::from(self.sample_rate))
    }

    /// Whether the cut lies within the file's declared length. Only a read with
    /// [`Options::overruns`] returns one that doesn't.
    pub fn holds(&self, cut: &Cut) -> bool {
        let (Ok(length), Ok(end)) = (self.length(), cut.offset.plus(cut.end)) else { return false };
        cut.start.plus(length).is_ok_and(|limit| !end.exceeds(limit))
    }
}
/// A dissolve over a cut point, in seconds. The clip on each side has the media it needs for it, and
/// a clip's two dissolves don't overlap. A dissolve too long for that is left a hard cut, with a warning.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Dissolve {
    /// How long before the cut point it begins.
    pub before: Ratio,
    /// How long after the cut point it ends.
    pub after: Ratio,
    /// Its curve, by the name [`crate::model::CTransition::effect`] has.
    pub effect: String,
}
/// How a cut is mixed. Empty unless [`Options::mix`] asks for it.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CutMix {
    /// Its gain. The points of a varying one count from the cut's start, and begin before it where a
    /// dissolve does.
    pub gain: Option<Gain>,
    /// The dissolve over its start, from the clip before it or from silence.
    pub fade_in: Option<Dissolve>,
    /// The dissolve over its end, to the clip after it or to silence.
    pub fade_out: Option<Dissolve>,
}
/// What a read returns besides the dry edits.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Options {
    /// Return each cut's gain and dissolves and the composition's markers. The warnings then name
    /// only what is still left out. Without it they count these as bypassed.
    pub mix: bool,
    /// Return each track's own gain and pan too, and each cut's own gain alone.
    pub tracks: bool,
    /// Keep a cut that reads past the length its file's descriptor declares, instead of refusing the
    /// whole file. For a host that can leave the cut out, as when the file isn't there: check each
    /// cut with [`FileSource::holds`].
    pub overruns: bool,
    /// Leave out a clip that can't be read, such as one whose file is no WAV or MXF recording, instead
    /// of refusing the whole file. Its place stays empty, and a warning says how many each track lost,
    /// where the first one is and why. A dissolve that can't be read becomes a hard cut.
    pub leave_out: bool,
}
impl Options {
    /// Asks for the gain, dissolves and markers, and for each track's own gain and pan.
    #[must_use]
    pub fn with_track_mix() -> Self {
        Self { mix: true, tracks: true, ..Self::default() }
    }

    /// Asks for the gain, dissolves and markers.
    #[must_use]
    pub fn with_mix() -> Self {
        Self { mix: true, ..Self::default() }
    }

    /// The same, with [`Options::overruns`].
    #[must_use]
    pub fn keep_overruns(self) -> Self {
        Self { overruns: true, ..self }
    }

    /// The same, with [`Options::leave_out`].
    #[must_use]
    pub fn leave_out_unreadable(self) -> Self {
        Self { leave_out: true, ..self }
    }
}
/// A cut with exact times in seconds.
#[non_exhaustive]
pub struct Cut {
    /// Editorial clip name.
    pub name: String,
    /// Index into the turnover's file list.
    pub source: usize,
    /// Position on the composition timeline.
    pub start: Ratio,
    /// Exclusive timeline end.
    pub end: Ratio,
    /// Position in the file.
    pub offset: Ratio,
    /// Its gain and dissolves.
    pub mix: CutMix,
}
/// Ordered audio edits from one timeline slot.
#[non_exhaustive]
pub struct AudioTrack {
    /// Track name.
    pub name: String,
    /// Cuts, including those with missing media.
    pub cuts: Vec<Cut>,
    /// Exact length of the slot, including filler after the last cut.
    pub duration: Ratio,
    /// The track's own gain and pan. Empty unless [`Options::tracks`] asks for them. A stereo track
    /// is split into two mono ones, which have its gain but no pan, as one place between left and
    /// right would put both channels there. Unless that pan is in the middle, a warning says
    /// `bypassed the pan of a split channel pair`.
    pub mix: TrackMix,
}
/// Selected composition ready for host media resolution.
#[non_exhaustive]
pub struct Turnover {
    /// Composition name.
    pub name: Option<String>,
    /// Start in seconds, edit rate and drop-frame flag.
    pub timecode: Option<(Ratio, Ratio, bool)>,
    /// Referenced external audio files.
    pub sources: Vec<FileSource>,
    /// Audio tracks in composition order.
    pub tracks: Vec<AudioTrack>,
    /// The composition's markers. Empty unless [`Options::mix`] asks for them.
    pub markers: Vec<CMarker>,
    /// Skipped non-audio slots and assumptions.
    pub warnings: Vec<String>,
}
fn rate(slot: &Obj) -> Result<Ratio> {
    if slot.class != cls::TIMELINE_MOB_SLOT || slot.i64(pid::ORIGIN) != Some(0) {
        return Err(bad("Unsupported slot/origin"));
    }
    let (n, d) = slot.rational(pid::EDIT_RATE).ok_or_else(|| bad("Missing edit rate"))?;
    if n <= 0 || d <= 0 {
        return Err(bad("Invalid slot edit rate"));
    }
    Ratio::reduced(n.into(), d.into())
}
pub(super) fn urn(id: [u8; 32]) -> String {
    let groups = package_umid(id).chunks(4).map(|group| group.iter().map(|b| format!("{b:02x}")).collect::<String>()).collect::<Vec<_>>();
    format!("urn:smpte:umid:{}", groups.join("."))
}
fn components(seg: &Obj) -> &[Obj] {
    if seg.class == cls::SEQUENCE { seg.objs(pid::COMPONENTS) } else { std::slice::from_ref(seg) }
}

fn length(item: &Obj) -> Result<i64> {
    item.i64(pid::LENGTH).filter(|n| *n >= 0).ok_or_else(|| bad("Invalid component length"))
}
/// Whether all an operation has are lines without points.
fn only_empty_lines(op: &Obj) -> bool {
    let params = op.objs(pid::PARAMETERS);
    !params.is_empty() && params.iter().all(|p| p.class == cls::VARYING_VALUE && p.objs(pid::POINT_LIST).is_empty())
}
/// Whether a sequence holds one operation that is around the whole track too.
fn nested(seq: &Obj) -> bool {
    matches!(components(seq), [one] if one.class == cls::OPERATION_GROUP) && wraps_track(seq)
}
fn same_span(parent: &Obj, child: &Obj) -> bool {
    data_kind(child) == DataKind::Sound && child.i64(pid::LENGTH) == parent.i64(pid::LENGTH)
}

// Media Composer stores track inserts after the dry sequence. Each insert must
// reference the preceding signal, never an independent recording.
fn insert(item: &Obj) -> bool {
    let [seq] = item.objs(pid::INPUT_SEGMENTS) else { return false };
    let [scope] = seq.objs(pid::COMPONENTS) else { return false };
    item.class == cls::OPERATION_GROUP
        && seq.class == cls::SEQUENCE
        && same_span(item, seq)
        && scope.class == cls::SCOPE_REFERENCE
        && same_span(seq, scope)
        && scope.u32(pid::RELATIVE_SCOPE) == Some(1)
        && scope.u32(pid::RELATIVE_SLOT) == Some(1)
}

#[derive(Default)]
struct Mix {
    /// Return gain and dissolves instead of only noting them.
    keep: bool,
    /// Around a whole track: stop at its sequence, and read its pan.
    track: bool,
    pan: Option<Gain>,
    /// A pan was gone through, also one that couldn't be used.
    panned: bool,
    /// The gains [`Mix::dry`] went through since they were last taken, outermost first.
    gains: Vec<Gain>,
    /// Within a recording's own chain, which many cuts can share: a gain line there is left out unread.
    recorded: bool,
    lost_gain: bool,
    /// A gain or pan line came back close to what is stored, not the same.
    rough_line: bool,
    bypassed: bool,
    dissolve: bool,
    muted: bool,
}
impl Mix {
    /// The signal under the item's operations. `rate` is that of the item's slot.
    fn dry<'a>(&mut self, mut item: &'a Obj, rate: Ratio) -> Result<&'a Obj> {
        for _ in 0..32 {
            if item.class != cls::OPERATION_GROUP {
                return Ok(item);
            }
            let op = item.weak_key(pid::OPERATION);
            let inputs = item.objs(pid::INPUT_SEGMENTS);
            let dry = match inputs {
                [one] if op == Some(&def::MONO_AUDIO_GAIN) || op == Some(&def::MONO_AUDIO_PAN) => match components(one) {
                    [child] if one.class == cls::SEQUENCE && same_span(item, one) => child,
                    _ => one,
                },
                [seq] if (op == Some(&def::MULTIBAND_EQ) || op == Some(&def::AUDIO_SUITE)) && seq.class == cls::SEQUENCE && same_span(item, seq) => {
                    let [one] = components(seq) else { return Err(bad("Unsupported audio insert sequence")) };
                    one
                }
                [seq, rest @ ..]
                    if op == Some(&def::TRACK_EFFECTS)
                        && seq.class == cls::SEQUENCE
                        && rest.len() <= 32
                        && rest.iter().all(|x| same_span(item, x) && insert(x)) =>
                {
                    seq
                }
                _ if op == Some(&def::CHANNEL_COMBINER) => return Ok(item),
                _ => return Err(bad("Unsupported audio OperationGroup")),
            };
            if !same_span(item, dry) {
                return Err(bad("Invalid audio operation span"));
            }
            if self.keep && is_gain(item) {
                let line = item.objs(pid::PARAMETERS).iter().any(|p| p.class == cls::VARYING_VALUE);
                let span = units_to_ticks(length(item)?, rate.0, rate.1);
                let gain = if self.recorded && line { None } else { amplitude(item, span) };
                match gain.and_then(usable) {
                    Some(gain) => {
                        // A line longer than a time can be is squeezed into what can.
                        self.rough_line |= !follows_lines(item) || (line && span == MAX_TIME);
                        self.gains.push(gain);
                    }
                    // A gain line without points sets no gain.
                    None => self.lost_gain |= !only_empty_lines(item),
                }
            } else if self.track && !self.panned && is_pan(item) {
                // Pans aren't nested: the outer one applies, and any under it is bypassed.
                self.panned = true;
                let span = units_to_ticks(length(item)?, rate.0, rate.1);
                self.pan = pan(item, span);
                self.bypassed |= self.pan.is_none();
                self.rough_line |=
                    self.pan.is_some() && (!follows_lines(item) || (matches!(self.pan, Some(Gain::Varying { .. })) && span == MAX_TIME));
            } else {
                self.bypassed = true;
            }
            item = inputs.first().filter(|seq| self.track && seq.class == cls::SEQUENCE && !nested(seq)).unwrap_or(dry);
        }
        Err(bad("Too many nested audio operations"))
    }

    /// Takes the gains gone through as one. A gain line spans its own component, so where several
    /// clips or another timeline lie inside it (`shared`) only static gain carries over.
    fn gain(&mut self, shared: bool) -> Option<Gain> {
        let mut all: Option<Gain> = None;
        for gain in std::mem::take(&mut self.gains).into_iter().rev() {
            if shared && matches!(gain, Gain::Varying { .. }) {
                self.lost_gain = true;
                continue;
            }
            all = self.combined(all, Some(gain));
        }
        all
    }

    /// The product of two gains. Two gain lines have none, so the inner one is kept.
    fn combined(&mut self, inner: Option<Gain>, outer: Option<Gain>) -> Option<Gain> {
        let (Some(a), Some(b)) = (&inner, &outer) else { return inner.or(outer) };
        let product = compose_gain(a, b);
        self.lost_gain |= product.is_none();
        product.or(inner)
    }

    // Return outgoing and incoming trims, and the curve's name. The overlap counts once,
    // even for asymmetric dissolves or fades to/from filler.
    fn trims(&mut self, transition: &Obj, leave_out: bool) -> Result<(i64, i64, Option<String>)> {
        let n = length(transition)?;
        let cut = transition.i64(pid::CUT_POINT).filter(|c| (0..=n).contains(c)).ok_or_else(|| bad("Invalid dissolve cut point"))?;
        let group = transition.strong(pid::OPERATION_GROUP).ok_or_else(|| bad("Missing dissolve operation"))?;
        let op = group.weak_key(pid::OPERATION);
        // Media Composer uses a distinct audio dissolve definition.
        if group.class != cls::OPERATION_GROUP
            || !same_span(transition, group)
            || !group.objs(pid::INPUT_SEGMENTS).is_empty()
            || (op != Some(&def::MONO_AUDIO_DISSOLVE) && op != Some(&def::AVID_DISSOLVE))
        {
            if leave_out {
                return Ok((n - cut, cut, None));
            }
            return Err(bad("Unsupported audio transition"));
        }
        Ok((n - cut, cut, Some(stored_effect(group).unwrap_or_else(|| "constant_power".into()))))
    }
}
/// The recordings a component plays: none for silence, one, or two mono ones side by side.
fn sound_clips<'a>(item: &'a Obj, mix: &mut Mix) -> Result<&'a [Obj]> {
    let kind = match item.class {
        cls::FILLER => return Ok(&[]),
        cls::SELECTOR if item.strong(pid::SELECTED).is_some_and(|s| s.class == cls::FILLER && same_span(item, s)) => {
            mix.muted = true;
            return Ok(&[]);
        }
        cls::SOURCE_CLIP => return Ok(std::slice::from_ref(item)),
        cls::OPERATION_GROUP => {
            let pair = item.objs(pid::INPUT_SEGMENTS);
            if pair.len() != 2 || !pair.iter().all(|s| s.class == cls::SOURCE_CLIP && same_span(item, s)) {
                return Err(bad("Unsupported channel combination"));
            }
            return Ok(pair);
        }
        cls::SEQUENCE => "Sequence",
        cls::NESTED_SCOPE => "NestedScope",
        cls::SCOPE_REFERENCE => "ScopeReference",
        cls::SELECTOR => "Selector",
        cls::TIMECODE => "Timecode",
        _ => "unrecognized component",
    };
    Err(bad(format!("Unsupported audio {kind}")))
}

/// What a file SourceMob says of the file behind one of its slots.
fn file_source(id: [u8; 32], mob: &Obj, slot_id: u32, slot: &Obj) -> Result<FileSource> {
    let desc = mob.strong(pid::ESSENCE_DESCRIPTION).ok_or_else(|| bad("Missing file descriptor"))?;
    let kind = DescriptorKind::from_auid_le(desc.class)
        .ok_or_else(|| bad("Unsupported referenced audio descriptor: the file is not a WAV or MXF recording"))?;
    let (n, d) = desc.rational(pid::SAMPLE_RATE).ok_or_else(|| bad("Missing descriptor sample rate"))?;
    let (an, ad) = desc.rational(pid::AUDIO_SAMPLING_RATE).unwrap_or((n, d));
    if n <= 0 || d <= 0 || an <= 0 || ad <= 0 || an % ad != 0 {
        return Err(bad("Invalid audio sample rate"));
    }
    let sample_rate = u32::try_from(an / ad).map_err(|_| bad("Invalid sample rate"))?;
    let length = desc.i64(pid::FILE_LENGTH).ok_or_else(|| bad("Missing descriptor length"))?;
    let frames = Ratio::reduced(i128::from(length) * i128::from(d) * i128::from(sample_rate), n.into())?;
    if frames.1 != 1 || frames.0 == 0 {
        return Err(bad("Invalid file sample length"));
    }
    let locator = match desc.objs(pid::LOCATOR) {
        [] => None,
        [l] => Some(l.string(pid::URL_STRING).ok_or_else(|| bad("Missing file locator URL"))?),
        _ => return Err(bad("Ambiguous file locators")),
    };
    Ok(FileSource {
        reference: FileReference { file_package_umid: package_umid(id), source_slot: slot_id },
        name: mob.string(pid::MOB_NAME).unwrap_or_default(),
        locator,
        kind,
        channels: desc.u32(pid::CHANNELS),
        physical_track: slot.u32(pid::PHYSICAL_TRACK_NUMBER),
        mxf_container: desc.weak_key(pid::CONTAINER_FORMAT) == Some(&super::ids::def::CONTAINER_MXF),
        frames: frames.0 as u64,
        sample_rate,
    })
}

/// How far `end` lies past `limit`: nothing, or less than one `frame`, which is what is left when a clip
/// is rounded to frames of another length than its recording's. `None` when it is more.
fn rounding(end: Ratio, limit: Ratio, frame: Ratio) -> Result<Option<Ratio>> {
    if !end.exceeds(limit) {
        return Ok(Some(Ratio(0, 1)));
    }
    let over = end.minus(limit)?;
    Ok(frame.exceeds(over).then_some(over))
}

/// The components of a track with a sequence that only groups some of them opened up. One beside a
/// transition is opened only when it holds a single component, which is then what the transition is for.
/// `beside` says whether `items` themselves are the inside of one beside a transition.
fn ungrouped<'a>(items: &'a [Obj], depth: usize, beside: bool, out: &mut Vec<&'a Obj>) -> Result<()> {
    let transition = |i: Option<usize>| i.and_then(|i| items.get(i)).is_some_and(|o| o.class == cls::TRANSITION);
    for (i, item) in items.iter().enumerate() {
        let inner = item.objs(pid::COMPONENTS);
        let beside = beside || transition(i.checked_sub(1)) || transition(Some(i + 1));
        let opens = item.class == cls::SEQUENCE
            && depth < 16
            && match inner {
                [one] => same_span(item, one),
                _ => {
                    let total = inner.iter().try_fold(0i64, |sum, c| sum.checked_add(c.i64(pid::LENGTH).filter(|n| *n >= 0)?));
                    !beside && !inner.is_empty() && total == item.i64(pid::LENGTH) && inner.iter().all(|c| c.class != cls::TRANSITION)
                }
            };
        if opens {
            ungrouped(inner, depth + 1, beside, out)?;
        } else {
            out.push(item);
        }
        if out.len() > 100_000 {
            return Err(bad("Too many audio components"));
        }
    }
    Ok(())
}

/// The message of an error of this reader.
fn said(why: Error) -> String {
    match why {
        Error::Parse { message, .. } => message,
        other => other.to_string(),
    }
}

/// The clips of a track that were left out ([`Options::leave_out`]), by why.
#[derive(Default)]
struct LeftOut(Vec<(String, usize, Ratio)>);
impl LeftOut {
    fn add(&mut self, why: Error, at: Ratio) {
        let why = said(why);
        match self.0.iter_mut().find(|(known, ..)| *known == why) {
            Some((_, count, _)) => *count += 1,
            None => self.0.push((why, 1, at)),
        }
    }
    fn notes(self, track: &str) -> impl Iterator<Item = String> {
        self.0.into_iter().map(move |(why, count, first)| {
            let seconds = first.0 / first.1;
            format!("{track}: left out {count} clip(s), the first {}:{:02} after the start: {why}", seconds / 60, seconds % 60)
        })
    }
}

/// An edit rate from here on counts samples, not frames.
const SLOWEST_SAMPLE_CLOCK: i64 = 8_000;

struct Files<'a> {
    /// See [`Options::overruns`].
    overruns: bool,
    mobs: HashMap<[u8; 32], &'a Obj>,
    embedded: HashSet<[u8; 32]>,
    sources: Vec<FileSource>,
    indices: HashMap<FileReference, usize>,
}
impl<'a> Files<'a> {
    /// Drops the files after the first `known`, which only a clip that was left out used.
    fn forget(&mut self, known: usize) {
        self.sources.truncate(known);
        self.indices.retain(|_, index| *index < known);
    }
    /// A cut must lie within its file's declared length; an exclusive end at the file's end is
    /// inside. Returns how much of its end is not, when that is only rounding.
    fn within(&self, index: usize, offset: Ratio, duration: Ratio, frame: Ratio) -> Result<Ratio> {
        match rounding(offset.plus(duration)?, self.sources[index].length()?, frame)? {
            Some(over) => Ok(over),
            None if self.overruns => Ok(Ratio(0, 1)),
            None => Err(bad("SourceClip exceeds file length")),
        }
    }
    /// The file and the place in it that a clip of `duration` reads, and how much of the clip's end lies
    /// past the recording's because their frames differ in length. `frame` is one of the clip's.
    fn resolve(&mut self, mut clip: &'a Obj, mut duration: Ratio, frame: Ratio, mix: &mut Mix) -> Result<(usize, Ratio, Ratio)> {
        let full = duration;
        let mut offset = Ratio(0, 1);
        let mut seen = HashSet::new();
        loop {
            let id = clip.mob_id(pid::SOURCE_ID).filter(|id| *id != [0; 32]).ok_or_else(|| bad("Missing source mob ID"))?;
            let slot_id = clip.u32(pid::SOURCE_MOB_SLOT_ID).ok_or_else(|| bad("Missing source slot"))?;
            if !seen.insert((id, slot_id)) || seen.len() > 32 {
                return Err(bad("Cyclic or too deep source chain"));
            }
            let mob = *self.mobs.get(&id).ok_or_else(|| bad("Unresolved source mob"))?;
            let slot = mob.objs(pid::SLOTS).iter().find(|s| s.u32(pid::SLOT_ID) == Some(slot_id)).ok_or_else(|| bad("Unresolved source slot"))?;
            let er = rate(slot)?;
            offset = offset.plus(er.units(clip.i64(pid::START_TIME).ok_or_else(|| bad("Missing SourceClip start"))?)?)?;
            if mob.class == cls::SOURCE_MOB {
                if self.embedded.contains(&id) {
                    return Err(bad("Embedded essence unsupported"));
                }
                let reference = FileReference { file_package_umid: package_umid(id), source_slot: slot_id };
                if let Some(&index) = self.indices.get(&reference) {
                    let over = self.within(index, offset, duration, frame)?;
                    return Ok((index, offset, full.minus(duration)?.plus(over)?));
                }
                let index = self.sources.len();
                self.sources.push(file_source(id, mob, slot_id, slot)?);
                self.indices.insert(reference, index);
                let over = self.within(index, offset, duration, frame)?;
                return Ok((index, offset, full.minus(duration)?.plus(over)?));
            }
            if mob.class != cls::MASTER_MOB && mob.class != cls::COMPOSITION_MOB {
                return Err(bad("Unsupported referenced mob"));
            }
            let seg = slot.strong(pid::SEGMENT).ok_or_else(|| bad("Missing master segment"))?;
            let seg = mix.dry(seg, er)?;
            // Some programs put the one clip between two empty fillers.
            let mut items = components(seg).iter().filter(|c| c.class != cls::FILLER || c.i64(pid::LENGTH) != Some(0));
            let (Some(next), None) = (items.next(), items.next()) else {
                return Err(bad("Unsupported master sequence"));
            };
            if data_kind(seg) != DataKind::Sound || !same_span(seg, next) {
                return Err(bad("Invalid referenced audio span"));
            }
            let next = mix.dry(next, er)?;
            if next.class != cls::SOURCE_CLIP {
                return Err(bad("Unsupported master segment"));
            }
            let length = next.i64(pid::LENGTH).ok_or_else(|| bad("Missing master length"))?;
            let own = er.units(1)?;
            let frame = if own.exceeds(frame) { own } else { frame };
            let over = rounding(offset.plus(duration)?, er.units(length)?, frame)?.ok_or_else(|| bad("SourceClip exceeds master slot"))?;
            duration = duration.minus(over)?;
            clip = next;
        }
    }
}

/// Media Composer exports auxiliary timecode tracks (sometimes pulldown) alongside
/// the primary physical timecode track. Slot IDs and traversal order do not rank them.
fn primary_clock<'a>(slots: impl Iterator<Item = &'a Obj>) -> Result<Option<&'a Obj>> {
    let mut clocks = slots.filter(|s| s.strong(pid::SEGMENT).is_some_and(|seg| data_kind(seg) == DataKind::Timecode));
    let Some(first) = clocks.next() else { return Ok(None) };
    let Some(second) = clocks.next() else { return Ok(Some(first)) };
    let mut primary = [first, second].into_iter().chain(clocks).filter(|s| s.u32(pid::PHYSICAL_TRACK_NUMBER) == Some(1));
    match (primary.next(), primary.next()) {
        (Some(slot), None) => Ok(Some(slot)),
        _ => Err(bad("Ambiguous primary composition timecode")),
    }
}

/// The start, frame rate and drop-frame flag of a timecode track `seg` whose slot has the edit rate `er`.
fn clock(seg: &Obj, er: Ratio, warnings: &mut Vec<String>) -> Result<(Ratio, Ratio, bool)> {
    let [tc] = components(seg) else {
        return Err(bad("Unsupported timecode sequence"));
    };
    let fps = tc.u16(pid::TC_FPS).map(i64::from).filter(|fps| tc.class == cls::TIMECODE && *fps > 0);
    let fps = fps.ok_or_else(|| bad("Unsupported composition timecode"))?;
    let start = er.units(tc.i64(pid::TC_START).ok_or_else(|| bad("Missing timecode start"))?)?;
    let drop = tc.u8(pid::TC_DROP) == Some(1);
    if fps == er.rounded() {
        return Ok((start, er, drop));
    }
    // Some programs count this track in samples too. The frame rate is then only in the timecode, as a whole number.
    if er.1 != 1 || er.0 < SLOWEST_SAMPLE_CLOCK {
        return Err(bad("Unsupported composition timecode"));
    }
    warnings.push(format!("The timecode track is counted in samples, so {fps} fps can't be told from a pulled-down rate such as 23.976 for 24"));
    let pulled_down = drop && matches!(fps, 30 | 60);
    Ok((start, if pulled_down { Ratio(fps * 1000, 1001) } else { Ratio(fps, 1) }, drop))
}

/// The gain with its points counted from the cut's start, `head` into the component.
fn from_cut(gain: Gain, head: Tick) -> Gain {
    match gain {
        Gain::Varying { linear, points } => {
            Gain::Varying { linear, points: points.into_iter().map(|(t, g)| (Tick(t.0.saturating_sub(head.0)), g)).collect() }
        }
        constant => constant,
    }
}

const LIMITS: Limits = Limits { max_dir_entries: 400_000, max_stream_size: 32 << 20 };

/// Read one composition, selected by SMPTE UMID URN when the AAF contains multiple choices.
///
/// This is a dry edit list. Surface the returned warnings to the user: effects can be
/// bypassed, stereo pairs split into mono tracks and dissolves reduced to hard cuts.
/// [`read_with`] can return gain, dissolves and markers too.
pub fn read(bytes: &[u8], selection: Option<&str>) -> Result<Turnover> {
    read_with(bytes, selection, Options::default())
}

/// Like [`read`], with what `options` asks for.
pub fn read_with(bytes: &[u8], selection: Option<&str>, options: Options) -> Result<Turnover> {
    let cf = CompoundFile::open_with(bytes, LIMITS).map_err(|e| bad(e.to_string()))?;
    from_compound(&cf, selection, options)
}

/// Like [`read`], from a seekable AAF without buffering the whole file. The reader indexes
/// the compound file and reads editorial metadata, leaving embedded audio and locators unopened.
pub fn read_from(reader: impl Read + Seek + Send + 'static, selection: Option<&str>) -> Result<Turnover> {
    read_from_with(reader, selection, Options::default())
}

/// Like [`read_from`], with what `options` asks for.
pub fn read_from_with(reader: impl Read + Seek + Send + 'static, selection: Option<&str>, options: Options) -> Result<Turnover> {
    let cf = CompoundFile::open_reader(reader, LIMITS).map_err(|e| bad(e.to_string()))?;
    from_compound(&cf, selection, options)
}

/// A media item and one external file it leads to.
#[non_exhaustive]
pub struct LinkedFile {
    /// MobID of the media item (a MasterMob, or the file's own SourceMob) as stored. In
    /// hexadecimal it is the [`crate::model::Source::key`] of the sources [`super::read`] gives.
    pub item: [u8; 32],
    /// The file.
    pub file: FileSource,
}

/// Every external audio file that the document's media items lead to, whether an edit uses it or
/// not. For a host that reads a document with embedded audio, which [`read`] refuses, with another
/// reader and needs the exact file reference behind a source. An item whose file can't be followed
/// or has an unsupported descriptor is left out. Embedded audio and locators stay unopened.
pub fn linked_files(reader: impl Read + Seek + Send + 'static) -> Result<Vec<LinkedFile>> {
    let cf = CompoundFile::open_reader(reader, LIMITS).map_err(|e| bad(e.to_string()))?;
    let (mut root, _) = store::read_turnover(&cf).map_err(bad)?;
    super::classes::resolve(&mut root);
    let content = root.strong(pid::ROOT_HEADER).and_then(|h| h.strong(pid::CONTENT)).ok_or_else(|| bad("Missing content storage"))?;
    let mobs: Vec<_> = content.objs(pid::MOBS).iter().filter_map(|m| Some((m.mob_id(pid::MOB_ID)?, m))).collect();
    let by_id: HashMap<_, _> = mobs.iter().copied().collect();
    // Many items can lead to one mob with many slots, so each mob's slots are indexed once.
    let mut slots = HashMap::new();
    let mut found = Vec::new();
    for &(item, mob) in mobs.iter().filter(|(_, m)| m.class == cls::MASTER_MOB || m.class == cls::SOURCE_MOB) {
        for slot in mob.objs(pid::SLOTS) {
            found.extend(file_behind(&by_id, &mut slots, item, slot).map(|file| LinkedFile { item, file }));
        }
    }
    Ok(found)
}

/// The file that a media item's slot leads to, if it can be followed.
fn file_behind<'a>(
    mobs: &HashMap<[u8; 32], &'a Obj>,
    slots: &mut HashMap<[u8; 32], HashMap<u32, &'a Obj>>,
    mut id: [u8; 32],
    mut slot: &'a Obj,
) -> Option<FileSource> {
    for _ in 0..32 {
        let mob = *mobs.get(&id)?;
        if mob.class == cls::SOURCE_MOB {
            return file_source(id, mob, slot.u32(pid::SLOT_ID)?, slot).ok();
        }
        if mob.class != cls::MASTER_MOB {
            return None;
        }
        let clip = components(slot.strong(pid::SEGMENT)?).iter().find(|c| c.class == cls::SOURCE_CLIP)?;
        id = clip.mob_id(pid::SOURCE_ID)?;
        let next = *mobs.get(&id)?;
        let numbered = slots.entry(id).or_insert_with(|| {
            let mut numbered = HashMap::new();
            for slot in next.objs(pid::SLOTS) {
                if let Some(n) = slot.u32(pid::SLOT_ID) {
                    numbered.entry(n).or_insert(slot);
                }
            }
            numbered
        });
        slot = *numbered.get(&clip.u32(pid::SOURCE_MOB_SLOT_ID)?)?;
    }
    None
}

/// The composition to read, of those in `choices`: the one with the URN `selection`, or the only song or cut.
fn chosen<'a>(mobs: &'a [Obj], mut choices: Vec<(String, &'a Obj)>, selection: Option<&str>) -> Result<&'a Obj> {
    if choices.is_empty() {
        return Err(bad("The file holds no composition, only recordings"));
    }
    // Without a selection only whole songs or cuts count, not the clips and sequences nested in them.
    if selection.is_none() {
        let top: HashSet<*const Obj> = top_level(mobs).into_iter().map(std::ptr::from_ref).collect();
        choices.retain(|(_, m)| top.contains(&std::ptr::from_ref(*m)));
    }
    let mut selected = choices.iter().filter(|(id, _)| selection.is_none_or(|s| s.trim().eq_ignore_ascii_case(id)));
    if let (Some((_, only)), None) = (selected.next(), selected.next()) {
        return Ok(only);
    }
    let list = choices.iter().map(|(id, m)| format!("({:?}, {id:?})", m.string(pid::MOB_NAME).unwrap_or_default())).collect::<Vec<_>>().join(", ");
    Err(bad(format!("Choose exactly one composition by MobID: [{list}]")))
}

/// Ends the cuts of one component with their recordings, when a recording ends within the last frame: the
/// ratio beside each cut says by how much. The dissolve after them gets shorter instead when it has room.
fn end_with_recordings(cuts: &mut [(usize, Ratio, Cut)], fade_out: &mut Option<Dissolve>, mix: &mut Mix) -> Result<()> {
    let over = cuts.iter().map(|c| c.1).fold(Ratio(0, 1), |a, b| if b.exceeds(a) { b } else { a });
    if over.0 == 0 {
        return Ok(());
    }
    if let Some(fade) = fade_out.as_mut().filter(|fade| !over.exceeds(fade.after)) {
        fade.after = fade.after.minus(over)?;
        return Ok(());
    }
    mix.dissolve |= fade_out.take().is_some();
    for (.., cut) in cuts {
        if cut.end.exceeds(cut.start.plus(over)?) {
            cut.end = cut.end.minus(over)?;
        }
    }
    Ok(())
}

fn from_compound(cf: &CompoundFile<'_>, selection: Option<&str>, options: Options) -> Result<Turnover> {
    let (mut root, essence) = store::read_turnover(cf).map_err(bad)?;
    super::classes::resolve(&mut root);
    let content = root.strong(pid::ROOT_HEADER).and_then(|h| h.strong(pid::CONTENT)).ok_or_else(|| bad("Missing content storage"))?;
    let mut mobs = HashMap::new();
    let mut choices = Vec::new();
    for m in content.objs(pid::MOBS) {
        let id = m.mob_id(pid::MOB_ID).ok_or_else(|| bad("Missing MobID"))?;
        if mobs.insert(id, m).is_some() {
            return Err(bad("Duplicate MobID"));
        }
        if m.class == cls::COMPOSITION_MOB {
            choices.push((urn(id), m));
        }
    }
    let comp = chosen(content.objs(pid::MOBS), choices, selection)?;
    let embedded = essence.into_keys().collect();
    let mut component_count = 0usize;
    let mut files = Files { overruns: options.overruns, mobs, embedded, indices: HashMap::new(), sources: Vec::new() };
    let mut out = Turnover {
        name: comp.string(pid::MOB_NAME),
        timecode: None,
        sources: Vec::new(),
        tracks: Vec::new(),
        markers: Vec::new(),
        warnings: Vec::new(),
    };
    let primary = primary_clock(comp.objs(pid::SLOTS).iter())?;
    for slot in comp.objs(pid::SLOTS) {
        let seg = slot.strong(pid::SEGMENT).ok_or_else(|| bad("Missing slot segment"))?;
        let slot_id = slot.u32(pid::SLOT_ID).ok_or_else(|| bad("Missing slot ID"))?;
        if options.mix
            && slot.class == cls::EVENT_MOB_SLOT
            && let Some((n, d)) = slot.rational(pid::EVENT_EDIT_RATE).filter(|(n, d)| *n > 0 && *d > 0)
        {
            let markers = markers_of(seg, (n, d));
            // A slot that also holds something else is still checked like any other.
            let only = !markers.is_empty() && markers.len() == components(seg).len();
            out.markers.extend(markers);
            if only {
                continue;
            }
        }
        if data_kind(seg) == DataKind::Timecode {
            if !primary.is_some_and(|p| std::ptr::eq(slot, p)) {
                out.warnings.push(format!("Skipped auxiliary timecode slot {slot_id}"));
                continue;
            }
            out.timecode = Some(clock(seg, rate(slot)?, &mut out.warnings)?);
            continue;
        }
        if data_kind(seg) != DataKind::Sound {
            out.warnings.push(format!("Skipped non-audio slot {slot_id}"));
            continue;
        }
        let er = rate(slot)?;
        let name = slot
            .string(pid::SLOT_NAME)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Audio {}", slot.u32(pid::PHYSICAL_TRACK_NUMBER).unwrap_or(slot_id)));
        let track = name.clone();
        let at = |e: Error| match e {
            Error::Parse { format, message } => Error::Parse { format, message: format!("{message} in {track}") },
            other => other,
        };
        let mut mix = Mix { keep: options.mix || options.tracks, track: options.tracks, ..Default::default() };
        let seg = match mix.dry(seg, er) {
            Ok(seg) => seg,
            Err(why) if options.leave_out => {
                out.warnings.push(format!("{name}: left out the whole track: {}", said(why)));
                continue;
            }
            Err(why) => return Err(at(why)),
        };
        let mut items = Vec::new();
        ungrouped(components(seg), 0, false, &mut items).map_err(at)?;
        // A track's own gain can be a line over all its clips; otherwise it goes to each clip.
        let track_gain = mix.gain(items.len() > 1 && !options.tracks);
        let (mut track_mix, track_gain) =
            if options.tracks { (TrackMix::new(track_gain, mix.pan.take()), None) } else { (TrackMix::default(), track_gain) };
        mix.track = false;
        let mut lanes: [Vec<Cut>; 2] = Default::default();
        let mut width = None;
        let mut cursor = 0i64;
        let mut head = 0;
        let mut fade_in: Option<Dissolve> = None;
        // The length of that dissolve.
        let mut faded = 0;
        component_count = component_count.checked_add(items.len()).filter(|n| *n <= 100_000).ok_or_else(|| bad("Too many audio components"))?;
        let mut left_out = LeftOut::default();
        let mut iter = items.into_iter().peekable();
        while let Some(raw) = iter.next() {
            if data_kind(raw) != DataKind::Sound || raw.class == cls::TRANSITION {
                return Err(at(bad("Invalid audio sequence component")));
            }
            let (tail, next_head, effect) = if let Some(t) = iter.next_if(|t| t.class == cls::TRANSITION) {
                let Some(next) = iter.peek().copied().filter(|_| data_kind(t) == DataKind::Sound) else {
                    return Err(at(bad("Invalid audio transition placement")));
                };
                // What a dissolve before this clip took of it, also when that one became a hard cut.
                let taken = i64::max(faded, head);
                let (tail, head, effect) = mix.trims(t, options.leave_out).map_err(at)?;
                let long = tail + head;
                // What the transition after the next clip takes of that clip, as a dissolve or as a hard cut.
                let left = iter.clone().nth(1).filter(|t| t.class == cls::TRANSITION).map_or(0, |t| {
                    let n = t.i64(pid::LENGTH).unwrap_or(0).max(0);
                    n.saturating_sub(t.i64(pid::CUT_POINT).unwrap_or(0).max(0)).max(0)
                });
                let fits = |item: &Obj, taken: i64| item.i64(pid::LENGTH).is_some_and(|n| long <= n.saturating_sub(taken));
                let fits = options.mix && long > 0 && effect.is_some() && fits(raw, taken) && fits(next, left);
                mix.dissolve |= !options.mix || (long > 0 && !fits);
                faded = if fits { long } else { 0 };
                (tail, head, effect.filter(|_| fits))
            } else {
                faded = 0;
                (0, 0, None)
            };
            let mut fade_out =
                effect.map(|effect| Ok(Dissolve { before: er.units(next_head)?, after: er.units(tail)?, effect })).transpose().map_err(at)?;
            let original = length(raw).map_err(at)?;
            let span = original
                .checked_sub(head)
                .and_then(|n| n.checked_sub(tail))
                .filter(|n| *n >= 0)
                .ok_or_else(|| at(bad("Dissolves exceed component")))?;
            let end = cursor.checked_add(span).ok_or_else(|| at(bad("Timeline length overflow")))?;
            let known = files.sources.len();
            let read = (|| {
                let item = mix.dry(raw, er)?;
                let gain = mix.gain(false);
                let gain = mix.combined(gain, track_gain.clone()).map(|g| from_cut(g, units_to_ticks(head, er.0, er.1)));
                let clips = sound_clips(item, &mut mix)?;
                // A clip declared with no length is empty, so it adds no cut. A clip that dissolves
                // consume entirely is an error.
                let clips = if original == 0 { &[][..] } else { clips };
                if !clips.is_empty() && (span == 0 || width.is_some_and(|w| w != clips.len())) {
                    return Err(bad("Empty cut or inconsistent channel count"));
                }
                mix.recorded = true;
                let mut cuts = Vec::new();
                for (lane, clip) in clips.iter().enumerate() {
                    if clip.mob_id(pid::SOURCE_ID) == Some([0; 32]) {
                        out.warnings.push(format!("Read a SourceClip with no source in {name} as silence"));
                        continue;
                    }
                    let (source, offset, over) = files.resolve(clip, er.units(original)?, er.units(1)?, &mut mix)?;
                    let recorded = mix.gain(true);
                    let gain = mix.combined(recorded, gain.clone());
                    let offset = offset.plus(er.units(head)?)?;
                    if clips.len() == 2 && files.sources[source].channels != Some(1) {
                        return Err(bad("Expected mono channel input"));
                    }
                    let name =
                        clip.mob_id(pid::SOURCE_ID).and_then(|id| files.mobs.get(&id)).and_then(|m| m.string(pid::MOB_NAME)).unwrap_or_default();
                    let mix = CutMix { gain, ..CutMix::default() };
                    cuts.push((lane, over, Cut { name, source, offset, start: er.units(cursor)?, end: er.units(end)?, mix }));
                }
                Ok((clips.len(), cuts))
            })();
            match read {
                Ok((count, mut cuts)) => {
                    if count > 0 {
                        width = Some(count);
                    }
                    end_with_recordings(&mut cuts, &mut fade_out, &mut mix).map_err(at)?;
                    for (lane, _, mut cut) in cuts {
                        (cut.mix.fade_in, cut.mix.fade_out) = (fade_in.clone(), fade_out.clone());
                        lanes[lane].push(cut);
                    }
                }
                Err(why) if options.leave_out => {
                    mix.gains.clear();
                    files.forget(known);
                    left_out.add(why, er.units(cursor).map_err(at)?);
                }
                Err(why) => return Err(at(why)),
            }
            mix.recorded = false;
            head = next_head;
            fade_in = fade_out;
            cursor = end;
        }
        if seg.class == cls::SEQUENCE && seg.i64(pid::LENGTH) != Some(cursor) {
            return Err(bad("Sequence declared length differs from components"));
        }
        out.warnings.extend(left_out.notes(&name));
        if mix.bypassed && mix.keep {
            out.warnings.push(format!("{name}: bypassed audio processing (pan or plug-ins)"))
        } else if mix.bypassed {
            out.warnings.push(format!("{name}: bypassed audio processing (gain, pan or plug-ins)"))
        }
        if mix.lost_gain {
            out.warnings.push(format!("{name}: bypassed gain that isn't one level or one line for a clip"))
        }
        if mix.rough_line {
            let what = if options.tracks { "gain or pan" } else { "gain" };
            out.warnings.push(format!("{name}: read a {what} line as straight between the points that could be read"));
        }
        if mix.muted {
            out.warnings.push(format!("{name}: kept selected silence, omitted inactive alternatives"))
        }
        if mix.dissolve {
            out.warnings.push(format!("{name}: replaced dissolves with hard cuts at their cut points"))
        }
        let width = width.unwrap_or(1);
        if width == 2 {
            out.warnings.push(format!("{name}: split channel pair into ordered mono tracks"));
            // One place between left and right would put both channels there.
            let middle = match track_mix.pan.take() {
                None => true,
                Some(Gain::Constant(pan)) => pan == 0.5,
                Some(Gain::Varying { points, .. }) => points.iter().all(|p| p.1 == 0.5),
            };
            if !middle {
                out.warnings.push(format!("{name}: bypassed the pan of a split channel pair"))
            }
        }
        for (i, cuts) in lanes.into_iter().take(width).enumerate() {
            let name = if width == 2 { format!("{name} [{}]", i + 1) } else { name.clone() };
            out.tracks.push(AudioTrack { name, cuts, duration: er.units(cursor)?, mix: track_mix.clone() });
        }
    }
    out.sources = files.sources;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gain_line_longer_than_a_time_can_be_is_named() {
        use super::super::{ids::path, store::Value};
        for (hours, rough) in [(78, false), (96, true)] {
            let span = hours * 3_600i64;
            let sized = |class| {
                Obj::new(class)
                    .with(pid::DATA_DEFINITION, Value::Weak(path::DATA_DEFS.to_vec(), pid::IDENTIFICATION, super::super::ids::ddef::SOUND.to_vec()))
                    .data_prop(pid::LENGTH, span.to_le_bytes().to_vec())
            };
            let point = |time| {
                Obj::new(cls::CONTROL_POINT)
                    .data_prop(pid::CP_TIME, store::rational(time, 1))
                    .data_prop(pid::CP_VALUE, super::super::write::indirect(def::TYPE_RATIONAL, &store::rational(1, time + 1)))
            };
            let line = Obj::new(cls::VARYING_VALUE)
                .data_prop(pid::PARAMETER_DEFINITION, def::PARAM_AMPLITUDE.to_vec())
                .with(pid::INTERPOLATION, Value::Weak(path::INTERPOLATION_DEFS.to_vec(), pid::IDENTIFICATION, def::INTERP_LINEAR.to_vec()))
                .with(pid::POINT_LIST, Value::StrongVec(vec![point(0), point(1)]));
            let group = sized(cls::OPERATION_GROUP)
                .with(pid::OPERATION, Value::Weak(path::OPERATION_DEFS.to_vec(), pid::IDENTIFICATION, def::MONO_AUDIO_GAIN.to_vec()))
                .with(pid::INPUT_SEGMENTS, Value::StrongVec(vec![sized(cls::SOURCE_CLIP)]))
                .with(pid::PARAMETERS, Value::StrongVec(vec![line]));
            let mut mix = Mix { keep: true, ..Mix::default() };
            mix.dry(&group, Ratio(1, 1)).unwrap();
            assert!(matches!(mix.gains[..], [Gain::Varying { .. }]));
            assert_eq!(mix.rough_line, rough, "{hours} hours");
        }
    }

    #[test]
    fn auxiliary_clock_order_does_not_select_the_session_clock() {
        use super::super::{ids::ddef, store::Value};
        let slot = |track: u32| {
            let seg = Obj::new(cls::TIMECODE).with(pid::DATA_DEFINITION, Value::Weak(Vec::new(), 0, ddef::TIMECODE.to_vec()));
            Obj::new(cls::TIMELINE_MOB_SLOT)
                .with(pid::SEGMENT, Value::Strong(Box::new(seg)))
                .data_prop(pid::PHYSICAL_TRACK_NUMBER, track.to_le_bytes().to_vec())
        };
        let (main, other) = (slot(1), slot(3));
        for order in [[&main, &other], [&other, &main]] {
            assert!(std::ptr::eq(primary_clock(order.into_iter()).unwrap().unwrap(), &main));
        }
        assert!(primary_clock([&main, &main].into_iter()).is_err());
        assert!(primary_clock([&other, &other].into_iter()).is_err());
        assert!(std::ptr::eq(primary_clock([&other].into_iter()).unwrap().unwrap(), &other));
    }
    #[test]
    fn exact_fractional_endpoints_and_nominal_timecode_rate() {
        let edit_rate = Ratio(24000, 1001);
        assert_eq!(edit_rate.rounded(), 24);
        assert_eq!(Ratio(5, 2).rounded(), 2);
        assert_eq!(Ratio(7, 2).rounded(), 4);
        assert_eq!(edit_rate.units(120).unwrap(), Ratio(1001, 200));
        assert_eq!(Ratio(48000, 1).units(240240).unwrap(), edit_rate.units(120).unwrap());
        assert!(Ratio::reduced(1, 0).is_err());
    }
    #[test]
    fn legacy_material_numbers_are_label_first_in_the_selection_urn() {
        let id = [6, 10, 43, 52, 1, 1, 1, 1, 1, 1, 15, 0, 19, 0, 0, 0, 15, 194, 165, 79, 48, 78, 80, 30, 6, 14, 43, 52, 127, 127, 42, 128];
        assert_eq!(urn(id), "urn:smpte:umid:060a2b34.01010101.01010f00.13000000.060e2b34.7f7f2a80.4fa5c20f.4e301e50");
    }
}
