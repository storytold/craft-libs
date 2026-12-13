//! Exact audio edit lists for hosts that must preserve missing file references. Uses the
//! shared AAF object reader, data definitions and file-package identity conversion.
//! No locator is opened. Unsupported audio structures are reported before handing off edits.
use super::FileReference;
use super::ids::{cls, pid};
use super::linked_audio::DescriptorKind;
use super::read::{DataKind, data_kind, package_umid};
use super::store::{self, Obj};
use crate::{Error, Result};
use craft_cfb::{CompoundFile, Limits};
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
/// A cut with exact times in seconds.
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
}
/// Ordered audio edits from one timeline slot.
pub struct AudioTrack {
    /// Track name.
    pub name: String,
    /// Cuts, including those with missing media.
    pub cuts: Vec<Cut>,
    /// Exact length of the slot, including filler after the last cut.
    pub duration: Ratio,
}
/// Selected composition ready for host media resolution.
pub struct Turnover {
    /// Composition name.
    pub name: Option<String>,
    /// Start in seconds, edit rate and drop-frame flag.
    pub timecode: Option<(Ratio, Ratio, bool)>,
    /// Referenced external audio files.
    pub sources: Vec<FileSource>,
    /// Audio tracks in composition order.
    pub tracks: Vec<AudioTrack>,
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
fn urn(id: [u8; 32]) -> String {
    let groups = package_umid(id).chunks(4).map(|group| group.iter().map(|b| format!("{b:02x}")).collect::<String>()).collect::<Vec<_>>();
    format!("urn:smpte:umid:{}", groups.join("."))
}
fn components(seg: &Obj) -> &[Obj] {
    if seg.class == cls::SEQUENCE { seg.objs(pid::COMPONENTS) } else { std::slice::from_ref(seg) }
}
struct Files<'a> {
    mobs: HashMap<[u8; 32], &'a Obj>,
    embedded: HashSet<[u8; 32]>,
    sources: Vec<FileSource>,
    indices: HashMap<FileReference, usize>,
}
impl<'a> Files<'a> {
    /// A cut must lie within its file's declared length; an exclusive end at the file's end is
    /// inside.
    fn within(&self, index: usize, offset: Ratio, duration: Ratio) -> Result<()> {
        let source = &self.sources[index];
        let length = Ratio::reduced(i128::from(source.frames), i128::from(source.sample_rate))?;
        if offset.plus(duration)?.exceeds(length) {
            return Err(bad("SourceClip exceeds file length"));
        }
        Ok(())
    }
    fn resolve(&mut self, mut clip: &'a Obj, duration: Ratio) -> Result<(usize, Ratio)> {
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
                    self.within(index, offset, duration)?;
                    return Ok((index, offset));
                }
                let desc = mob.strong(pid::ESSENCE_DESCRIPTION).ok_or_else(|| bad("Missing file descriptor"))?;
                let kind = DescriptorKind::from_auid_le(desc.class).ok_or_else(|| bad("Unsupported referenced audio descriptor"))?;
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
                let locators = desc.objs(pid::LOCATOR);
                let locator = match locators {
                    [] => None,
                    [l] => Some(l.string(pid::URL_STRING).ok_or_else(|| bad("Missing file locator URL"))?),
                    _ => return Err(bad("Ambiguous file locators")),
                };
                let channels = desc.u32(pid::CHANNELS);
                let physical_track = slot.u32(pid::PHYSICAL_TRACK_NUMBER);
                let index = self.sources.len();
                self.sources.push(FileSource {
                    reference,
                    name: mob.string(pid::MOB_NAME).unwrap_or_default(),
                    locator,
                    kind,
                    channels,
                    physical_track,
                    mxf_container: desc.weak_key(pid::CONTAINER_FORMAT) == Some(&super::ids::def::CONTAINER_MXF),
                    frames: frames.0 as u64,
                    sample_rate,
                });
                self.indices.insert(reference, index);
                self.within(index, offset, duration)?;
                return Ok((index, offset));
            }
            if mob.class != cls::MASTER_MOB {
                return Err(bad("Unsupported referenced mob"));
            }
            let seg = slot.strong(pid::SEGMENT).ok_or_else(|| bad("Missing master segment"))?;
            let [next] = components(seg) else {
                return Err(bad("Unsupported master sequence"));
            };
            if next.class != cls::SOURCE_CLIP {
                return Err(bad("Unsupported master segment"));
            }
            let length = next.i64(pid::LENGTH).ok_or_else(|| bad("Missing master length"))?;
            if offset.plus(duration)?.exceeds(er.units(length)?) {
                return Err(bad("SourceClip exceeds master slot"));
            }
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

const LIMITS: Limits = Limits { max_dir_entries: 400_000, max_stream_size: 32 << 20 };

/// Read one composition, selected by SMPTE UMID URN when the AAF contains multiple choices.
pub fn read(bytes: &[u8], selection: Option<&str>) -> Result<Turnover> {
    let cf = CompoundFile::open_with(bytes, LIMITS).map_err(|e| bad(e.to_string()))?;
    from_compound(&cf, selection)
}

/// Like [`read`], from a seekable AAF without buffering the whole file. The reader indexes
/// the compound file and reads editorial metadata, leaving embedded audio and locators unopened.
pub fn read_from(reader: impl Read + Seek + Send + 'static, selection: Option<&str>) -> Result<Turnover> {
    let cf = CompoundFile::open_reader(reader, LIMITS).map_err(|e| bad(e.to_string()))?;
    from_compound(&cf, selection)
}

fn from_compound(cf: &CompoundFile<'_>, selection: Option<&str>) -> Result<Turnover> {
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
    let selected = choices.iter().filter(|(id, _)| selection.is_none_or(|s| s.trim().eq_ignore_ascii_case(id))).collect::<Vec<_>>();
    let [(_, comp)] = selected.as_slice() else {
        let list =
            choices.iter().map(|(id, m)| format!("({:?}, {id:?})", m.string(pid::MOB_NAME).unwrap_or_default())).collect::<Vec<_>>().join(", ");
        return Err(bad(format!("Choose exactly one composition by MobID: [{list}]")));
    };
    let embedded = essence.into_keys().collect();
    let mut component_count = 0usize;
    let mut files = Files { mobs, embedded, indices: HashMap::new(), sources: Vec::new() };
    let mut out = Turnover { name: comp.string(pid::MOB_NAME), timecode: None, sources: Vec::new(), tracks: Vec::new(), warnings: Vec::new() };
    let primary = primary_clock(comp.objs(pid::SLOTS).iter())?;
    for slot in comp.objs(pid::SLOTS) {
        let seg = slot.strong(pid::SEGMENT).ok_or_else(|| bad("Missing slot segment"))?;
        let slot_id = slot.u32(pid::SLOT_ID).ok_or_else(|| bad("Missing slot ID"))?;
        if data_kind(seg) == DataKind::Timecode {
            if !primary.is_some_and(|p| std::ptr::eq(slot, p)) {
                out.warnings.push(format!("Skipped auxiliary timecode slot {slot_id}"));
                continue;
            }
            let [tc] = components(seg) else {
                return Err(bad("Unsupported timecode sequence"));
            };
            let er = rate(slot)?;
            if tc.class != cls::TIMECODE || tc.u16(pid::TC_FPS).map(i64::from) != Some(er.rounded()) {
                return Err(bad("Unsupported composition timecode"));
            }
            out.timecode = Some((er.units(tc.i64(pid::TC_START).ok_or_else(|| bad("Missing timecode start"))?)?, er, tc.u8(pid::TC_DROP) == Some(1)));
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
        let mut track = AudioTrack { name, cuts: Vec::new(), duration: Ratio(0, 1) };
        let mut cursor = 0i64;
        let items = components(seg);
        component_count = component_count.checked_add(items.len()).filter(|n| *n <= 100_000).ok_or_else(|| bad("Too many audio components"))?;
        for item in items {
            let length = item.i64(pid::LENGTH).filter(|n| *n >= 0).ok_or_else(|| bad("Invalid component length"))?;
            let end = cursor.checked_add(length).ok_or_else(|| bad("Timeline length overflow"))?;
            if item.class == cls::SOURCE_CLIP && item.mob_id(pid::SOURCE_ID) == Some([0; 32]) {
                // A clip that references no source plays as silence, like filler.
                out.warnings.push(format!("Read a SourceClip with no source in {} as silence", track.name));
            } else if item.class == cls::SOURCE_CLIP {
                let (source, offset) = files.resolve(item, er.units(length)?)?;
                let name = item.mob_id(pid::SOURCE_ID).and_then(|id| files.mobs.get(&id)).and_then(|m| m.string(pid::MOB_NAME)).unwrap_or_default();
                track.cuts.push(Cut { name, source, offset, start: er.units(cursor)?, end: er.units(end)? });
            } else if item.class != cls::FILLER {
                let kind = match item.class {
                    cls::TRANSITION => "Transition",
                    cls::SELECTOR => "Selector",
                    cls::OPERATION_GROUP => "OperationGroup",
                    cls::NESTED_SCOPE => "NestedScope",
                    cls::SCOPE_REFERENCE => "ScopeReference",
                    _ => "unrecognized audio component",
                };
                return Err(bad(format!("Unsupported component in {}: {kind}", track.name)));
            }
            cursor = end;
        }
        if seg.class == cls::SEQUENCE && seg.i64(pid::LENGTH) != Some(cursor) {
            return Err(bad("Sequence declared length differs from components"));
        }
        track.duration = er.units(cursor)?;
        out.tracks.push(track);
    }
    out.sources = files.sources;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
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
