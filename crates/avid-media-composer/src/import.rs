//! A bin (`.avb`) onto craft-timeline's shared [`Project`](craft_timeline::interchange::Project),
//! the model its interchange readers fill, so an app maps a bin through the path it already has
//! for those formats.
//!
//! This version imports the bin's placed master clips and placed subclips. Sequences, effect
//! templates, group clips and motion effects are reported, not imported.
//!
//! The mapping carries what the bin states and leaves the rest to the app: no media search on
//! disk, no guessed paths, no choice of which file plays which track. A master is offline media
//! with an empty path: Media Composer finds its managed media by identity, so an app binds it
//! through the identities kept under the `"avid"` key of the item's `ext` (see the README).
//!
//! Ported from FilmCraft's Avid bin import (storytold/filmcraft#1056).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use craft_timeline::build::Imported;
use craft_timeline::interchange::{
    AudioStreamInfo, BinId, Ext, ImportOptions, ItemId, ItemKind, Label, MediaClip, MediaInfo, MediaKind, MediaRef, Project, VideoStreamInfo,
};
use craft_timeline::report::Report;
use craft_timeline::time::{FrameRate, TICKS_PER_SECOND, Tick};
use serde_json::{Value, json};

use crate::bin::{self, AttributeValue, Bin, Decoded, Descriptor, Mob};
use crate::{Error, Result};

mod subclips;

/// The key under which `ext` fields hold what the shared model has no place for.
pub const EXT_KEY: &str = "avid";
/// The sub-bin for masters the bin holds without listing, which its subclips restrict. Kept
/// apart so the project's root still lists what the bin lists.
pub const REFERENCED_BIN: &str = "Referenced Sources";
/// The project's name when the options name none.
const DEFAULT_NAME: &str = "Avid bin";
/// Longest name, attribute name or attribute text taken from a bin.
const MAX_TEXT: usize = 4096;
/// Most tracks a master or subclip may have.
const MAX_TRACKS: usize = 64;
/// Most source references followed from one master track.
const MAX_REFERENCES: usize = 64;
/// Deepest nesting followed inside one track.
const MAX_DEPTH: usize = 16;
/// Components a master track's walk may visit. A sequence can list one component many times, so
/// depth alone does not bound the walk.
const MAX_VISITS: usize = 4096;
/// Attribute entries and bytes expanded for the whole bin.
const MAX_ATTRIBUTES: usize = 1_000_000;
const MAX_ATTRIBUTE_BYTES: usize = 64 * 1024 * 1024;

/// Media kinds a component states.
const PICTURE: u16 = 1;
const SOUND: u16 = 2;
const TIMECODE: u16 = 3;
const EDGECODE: u16 = 4;

/// Mob kinds and usage codes this version reads.
const COMPOSITION: u8 = 1;
const MASTER: u8 = 2;
const SOURCE: u8 = 3;
const USAGE_SUBCLIP: u32 = 2;

fn bad(message: impl std::fmt::Display) -> Error {
    Error::Other(format!("Avid import: {message}"))
}

/// [`bin::index`] a bin and map its placed masters and subclips onto a shared interchange project.
///
/// `opts.name` is the bin's name (the app passes the file's stem; else "Avid bin"). The other
/// options are not used: a bin names no media paths to resolve and no effects to look up.
pub fn import(bytes: &[u8], opts: &ImportOptions<'_>, report: &mut Report) -> Result<Imported> {
    import_with_checkpoint(bytes, opts, report, &|| Ok(()))
}

/// [`import`], calling `checkpoint` while indexing and between bin members. An error from it
/// stops the import and is returned unchanged, so an app can cancel a large bin.
pub fn import_with_checkpoint(bytes: &[u8], opts: &ImportOptions<'_>, report: &mut Report, checkpoint: &dyn Fn() -> Result<()>) -> Result<Imported> {
    let bin = bin::index_with_checkpoint(bytes, checkpoint)?;
    let membership = bin.membership()?;
    let name = opts.name.unwrap_or(DEFAULT_NAME);
    let mut imp = Imp {
        bin: &bin,
        bin_uid: format!("{:016x}", membership.uid),
        p: Project::new(name),
        attributes: Attributes { bin: &bin, entries_left: MAX_ATTRIBUTES, bytes_left: MAX_ATTRIBUTE_BYTES, spent: false, visiting: BTreeSet::new() },
        sources: BTreeMap::new(),
        masters: HashMap::new(),
        unplaced: HashMap::new(),
        referenced_bin: None,
        quantized: 0,
        opaque_tracks: 0,
        clamped: 0,
        unrouted: 0,
    };
    let mut seen = BTreeSet::new();
    let mut placed = Vec::new();
    let mut unreadable = 0usize;
    for member in &membership.members {
        checkpoint()?;
        if !seen.insert(member.object_index) {
            return Err(bad("a bin member is listed twice"));
        }
        match bin.decode(member.object_index) {
            Ok(Decoded::Mob(mut mob)) if member.user_placed => {
                // Every import path refuses a mob with more than MAX_TRACKS tracks, so one more is
                // all it needs to keep: the bin is read whole before any master is imported.
                mob.tracks = keep_first(mob.tracks, MAX_TRACKS + 1);
                placed.push(mob);
            }
            // An item this reader cannot decode is reported, and the rest of the bin imported.
            _ if member.user_placed => unreadable += 1,
            // A source mob is optional evidence: one this reader cannot decode leaves its
            // masters' tracks without a descriptor, never the bin unreadable.
            Ok(Decoded::Mob(mob)) if mob.kind == SOURCE => imp.source(&mob),
            // A master the bin holds without listing it: a subclip may restrict it.
            Ok(Decoded::Mob(mob)) if mob.kind == MASTER => {
                if let Some(id) = mob.id {
                    imp.unplaced.entry(id).and_modify(|m| *m = None).or_insert(Some(member.object_index));
                }
            }
            _ => {}
        }
    }
    let mut identities = BTreeSet::new();
    let mut skipped: BTreeMap<&str, usize> = BTreeMap::new();
    for mob in placed.iter().filter(|m| m.kind == MASTER) {
        checkpoint()?;
        if !matches!(mob.usage, 0 | 7) {
            *skipped.entry("masters of an unsupported kind").or_default() += 1;
            continue;
        }
        let id = mob.id.ok_or_else(|| bad("a placed master has no full identity"))?;
        if !identities.insert(id) {
            return Err(bad("two placed masters share one identity"));
        }
        imp.master(mob, id, None)?;
    }
    for mob in placed.iter().filter(|m| m.kind != MASTER) {
        checkpoint()?;
        let what = match (mob.kind, mob.usage) {
            (COMPOSITION, USAGE_SUBCLIP) => {
                if let Err(e) = imp.subclip(mob) {
                    report.warn(format!("subclip \"{}\" was not imported: {e}", display_name(mob)));
                }
                continue;
            }
            (COMPOSITION, 3) => "effect templates",
            (COMPOSITION, 4) => "group clips",
            (COMPOSITION, 6) => "motion effect clips",
            // Usage 0 is an edited sequence; other usages are not established.
            (COMPOSITION, 0) => "sequences",
            _ => "other bin items",
        };
        *skipped.entry(what).or_default() += 1;
    }
    if unreadable > 0 {
        report.warn(format!("Bin items that could not be read and were not imported: {unreadable}"));
    }
    for (what, count) in skipped {
        report.warn(format!("Not imported, because this version imports master clips and subclips only: {what}, {count}"));
    }
    if imp.opaque_tracks > 0 {
        report.warn(format!(
            "Master tracks wrapped in an object this reader does not decode, so their source media is not identified: {}",
            imp.opaque_tracks
        ));
    }
    if let Some(bin) = imp.referenced_bin.and_then(|b| imp.p.root.find_bin(b)) {
        report.info(format!(
            "Master clips the bin holds without listing, imported into \"{REFERENCED_BIN}\" because subclips in the bin restrict them: {}",
            bin.children.len()
        ));
    }
    if imp.unrouted > 0 {
        report.warn(format!(
            "Subclips with sound tracks wrapped in an object this reader does not decode, imported by their other tracks without those sound tracks' routing: {}",
            imp.unrouted
        ));
    }
    if imp.clamped > 0 {
        report.warn(format!(
            "Subclips whose recorded range runs past the end of their master, shortened to it (the recorded range is kept under ext.{EXT_KEY}): {}",
            imp.clamped
        ));
    }
    if imp.quantized > 0 {
        report.info(format!(
            "Durations between two ticks at their edit rate, rounded down (the frame counts are kept under ext.{EXT_KEY}): {}",
            imp.quantized
        ));
    }
    let mut imported = Imported { project: imp.p, sequences: Vec::new() };
    imported.bound(report);
    Ok(imported)
}

/// A source mob's descriptor, as far as binding and the media info need it.
struct Source {
    /// The descriptor and locator classes, as the bin names them.
    descriptor: String,
    locator: Option<String>,
    /// A managed (MSML) locator names the same identity as its source mob.
    managed: bool,
    /// The path a FILE locator records. Evidence only: Media Composer does not open it.
    path: Option<String>,
    /// (sample rate, channels, bits).
    pcm: Option<(u32, u32, u16)>,
    /// Stored (width, height).
    picture: Option<(u32, u32)>,
}

struct Attributes<'b, 'a> {
    bin: &'b Bin<'a>,
    entries_left: usize,
    bytes_left: usize,
    /// A budget ran out. A failed byte charge leaves a remainder, so this, not a zero count,
    /// is what refuses every later read before it decodes.
    spent: bool,
    visiting: BTreeSet<u32>,
}

impl Attributes<'_, '_> {
    /// The named attributes of an ATTR object, following nested ATTR references up to a depth.
    /// A reference to anything else, or no reference, gives no attributes.
    fn read(&mut self, reference: u32) -> Result<BTreeMap<String, AttributeText>> {
        let read = self.nested(reference, 0);
        // After an error the walk stopped part way: start the next one clean.
        self.visiting.clear();
        read
    }

    fn nested(&mut self, reference: u32, depth: usize) -> Result<BTreeMap<String, AttributeText>> {
        let mut out = BTreeMap::new();
        if reference == 0 || self.bin.object(reference)?.is_none_or(|o| o.class != *b"ATTR") {
            return Ok(out);
        }
        if depth > MAX_DEPTH || !self.visiting.insert(reference) {
            return Err(bad("cyclic or excessively nested attributes"));
        }
        // Spent: refuse before decoding, so each later clip does not parse the object again.
        if self.spent || self.entries_left == 0 {
            return Err(bad("the bin has more attributes than the import reads"));
        }
        let Decoded::Attributes { entries } = self.bin.decode(reference)? else {
            return Err(bad("an attribute reference does not reach attributes"));
        };
        for entry in entries {
            let Some(left) = self.entries_left.checked_sub(1) else {
                self.spent = true;
                return Err(bad("the bin has more attributes than the import reads"));
            };
            self.entries_left = left;
            let name = entry.name.value.to_string();
            if name.len() > MAX_TEXT || name.contains('\0') {
                return Err(bad("invalid attribute name"));
            }
            let value = match entry.value {
                AttributeValue::Integer(i) => AttributeText::Integer(i),
                AttributeValue::Text(Some(t)) => AttributeText::Text(t.value.into_owned()),
                AttributeValue::Text(None) => continue,
                AttributeValue::Reference(r) => AttributeText::Nested(self.nested(r, depth + 1)?),
                AttributeValue::Bytes(_) => continue,
            };
            let cost = 128usize.saturating_add(name.len()).saturating_add(value.len());
            let Some(left) = self.bytes_left.checked_sub(cost) else {
                self.spent = true;
                return Err(bad("the bin's attributes exceed the import's byte budget"));
            };
            self.bytes_left = left;
            out.insert(name, value);
        }
        self.visiting.remove(&reference);
        Ok(out)
    }
}

/// An attribute value the import keeps: a number, text, or nested attributes.
enum AttributeText {
    Integer(i32),
    Text(String),
    Nested(BTreeMap<String, AttributeText>),
}

impl AttributeText {
    fn len(&self) -> usize {
        match self {
            AttributeText::Integer(_) => 16,
            AttributeText::Text(t) => t.len(),
            AttributeText::Nested(_) => 0,
        }
    }
}

/// The user's bin columns (`_USER`) as item metadata: numbers and text, by column name.
fn user_columns(attributes: &BTreeMap<String, AttributeText>) -> BTreeMap<String, String> {
    let Some(AttributeText::Nested(user)) = attributes.get("_USER") else { return BTreeMap::new() };
    user.iter()
        .filter_map(|(k, v)| match v {
            AttributeText::Integer(i) => Some((k.clone(), i.to_string())),
            AttributeText::Text(t) if t.len() <= MAX_TEXT && !t.contains('\0') => Some((k.clone(), t.clone())),
            _ => None,
        })
        .collect()
}

fn integer(attributes: &BTreeMap<String, AttributeText>, name: &str) -> Option<i64> {
    match attributes.get(name) {
        Some(AttributeText::Integer(i)) => Some(i64::from(*i)),
        _ => None,
    }
}

struct Imp<'b, 'a> {
    bin: &'b Bin<'a>,
    bin_uid: String,
    p: Project,
    attributes: Attributes<'b, 'a>,
    /// Live source mobs by identity; `None` where two share one, so neither is trusted.
    sources: BTreeMap<[u8; 32], Option<Source>>,
    /// Imported masters by identity, with their duration.
    masters: HashMap<[u8; 32], (ItemId, Tick)>,
    /// Masters the bin holds without listing, by identity: their object, or `None` where two
    /// share one identity and neither can be trusted.
    unplaced: HashMap<[u8; 32], Option<u32>>,
    /// The sub-bin unlisted masters go in, once one is needed.
    referenced_bin: Option<BinId>,
    quantized: usize,
    opaque_tracks: usize,
    /// Subclips whose recorded range ran past their master's end.
    clamped: usize,
    /// Subclips imported with sound tracks whose routing is not known.
    unrouted: usize,
}

impl Imp<'_, '_> {
    fn source(&mut self, mob: &Mob<'_>) {
        let Some(id) = mob.id else { return };
        let source = match self.bin.decode(mob.descriptor) {
            Ok(Decoded::Descriptor(d)) => self.describe(&d, mob.descriptor, id),
            _ => None,
        };
        self.sources.entry(id).and_modify(|s| *s = None).or_insert(source);
    }

    fn describe(&self, d: &Descriptor<'_>, reference: u32, id: [u8; 32]) -> Option<Source> {
        let class = |r: u32| self.bin.object(r).ok().flatten().map(|o| String::from_utf8_lossy(&o.class).into_owned());
        let mut source = Source { descriptor: class(reference)?, locator: class(d.locator), managed: false, path: None, pcm: None, picture: None };
        if let Ok(Decoded::Locator(l)) = self.bin.decode(d.locator) {
            source.managed = source.locator.as_deref() == Some("MSML") && l.id == Some(id);
            source.path =
                [&l.utf8, &l.posix, &l.path].into_iter().flatten().map(|t| t.value.to_string()).find(|p| !p.is_empty() && p.len() <= MAX_TEXT);
        }
        if let Some(p) = &d.pcm
            && let Ok((n, den)) = edit_rate(p.rate)
            && den == 1
            && let Ok(rate) = u32::try_from(n)
        {
            source.pcm = Some((rate, u32::from(p.channels), p.bits));
        }
        if let Some(p) = &d.picture {
            let dim = |k: &str| p.integers.get(k).and_then(|v| u32::try_from(*v).ok()).filter(|v| *v > 0);
            source.picture = dim("stored_width").zip(dim("stored_height"));
        }
        Some(source)
    }

    /// One master as offline media, with its tracks' source identities under `ext`: in the
    /// project's root when the bin lists it, else in `bin`.
    fn master(&mut self, mob: &Mob<'_>, id: [u8; 32], bin: Option<BinId>) -> Result<()> {
        let name = mob_name(mob)?;
        if mob.tracks.len() > MAX_TRACKS {
            return Err(bad(format!("master \"{name}\" has more than {MAX_TRACKS} tracks")));
        }
        let rate = edit_rate(mob.common.rate)?;
        let (duration, quantized) = ticks(i64::from(mob.length), rate)?;
        self.quantized += usize::from(quantized);
        let attributes = self.attributes.read(mob.common.attributes)?;
        let mut tracks = Vec::new();
        let mut kinds = BTreeSet::new();
        let mut picture = None;
        let mut audio = Vec::new();
        for t in &mob.tracks {
            let number = t.index.filter(|i| *i > 0).ok_or_else(|| bad(format!("master \"{name}\" has a track without a number")))?;
            let reference = t.component.filter(|r| *r > 0).ok_or_else(|| bad(format!("master \"{name}\" has a track without a component")))?;
            let object = self.bin.object(reference)?.ok_or_else(|| bad("null master track component"))?;
            let class = String::from_utf8_lossy(&object.class).into_owned();
            let component = match self.bin.decode(reference) {
                Ok(c) => c,
                // The bins observed wrap many sound tracks in a pan and volume object this reader
                // does not decode. Keep the track and say its source is not identified.
                Err(_) if object.class == *b"PVOL" => {
                    self.opaque_tracks += 1;
                    tracks.push(json!({ "track": number, "component": class, "sources": [] }));
                    continue;
                }
                Err(e) => return Err(e),
            };
            let kind = match &component {
                Decoded::Sequence { common, .. }
                | Decoded::SourceClip { common, .. }
                | Decoded::Filler { common, .. }
                | Decoded::Timecode { common, .. } => common.media_kind,
                _ => return Err(bad(format!("master \"{name}\" has a track of an unsupported class ({class})"))),
            };
            kinds.insert(kind);
            let mut refs = Vec::new();
            let mut visits = MAX_VISITS;
            self.references(&component, &mut refs, 0, &mut visits)?;
            let mut sources = Vec::new();
            let mut stream = None;
            for (source_id, source_track, start, length) in refs {
                let mut s = json!({ "mob_id": hex(&source_id), "track": source_track, "start": start, "length": length });
                if let Some(Some(src)) = self.sources.get(&source_id) {
                    s["descriptor"] = json!(src.descriptor);
                    s["locator"] = json!(src.locator);
                    s["managed"] = json!(src.managed);
                    if let Some(path) = &src.path {
                        s["path"] = json!(path);
                    }
                    if kind == PICTURE && picture.is_none() {
                        picture = src.picture;
                    }
                    // One stream per sound track, described by its first source.
                    if kind == SOUND && stream.is_none() {
                        stream = src.pcm;
                    }
                }
                sources.push(s);
            }
            if let Some((sample_rate, channels, bits)) = stream {
                audio.push(AudioStreamInfo { sample_rate, channels, bits_per_sample: Some(u32::from(bits)) });
            }
            tracks.push(json!({ "track": number, "kind": kind_name(kind), "component": class, "sources": sources }));
        }
        let frame_rate = FrameRate::new(rate.0, rate.1);
        let info = MediaInfo {
            name: name.clone(),
            kind: if kinds.contains(&PICTURE) { MediaKind::Movie } else { MediaKind::AudioOnly },
            duration,
            video: picture.map(|(width, height)| VideoStreamInfo { width, height, frame_rate, par: (1, 1) }),
            audio_streams: audio,
            start_timecode: None,
        };
        let media = MediaClip { media: MediaRef::File { path: String::new() }, info, interpret_frame_rate: None, markers: Vec::new(), offline: true };
        let item = self.p.add_item(&name, Label::Iris, ItemKind::Media(Box::new(media)), bin);
        if let Some(it) = self.p.item_mut(item) {
            it.metadata = user_columns(&attributes);
            it.ext = ext(json!({
                "mob_id": hex(&id),
                "bin_uid": self.bin_uid,
                "placed": bin.is_none(),
                "usage": mob.usage,
                "edit_rate": [rate.0, rate.1],
                "length": mob.length,
                "tracks": tracks,
            }));
        }
        self.masters.insert(id, (item, duration));
        Ok(())
    }

    /// How long the master with this identity is, without importing it.
    fn master_extent(&self, id: [u8; 32]) -> Result<Tick> {
        if let Some((_, extent)) = self.masters.get(&id) {
            return Ok(*extent);
        }
        let Decoded::Mob(mob) = self.bin.decode(self.unplaced_object(id)?)? else { return Err(bad("its master is not a mob")) };
        Ok(ticks(i64::from(mob.length), edit_rate(mob.common.rate)?)?.0)
    }

    fn unplaced_object(&self, id: [u8; 32]) -> Result<u32> {
        match self.unplaced.get(&id) {
            Some(Some(object)) => Ok(*object),
            Some(None) => Err(bad("two of the bin's masters share its master's identity")),
            None => Err(bad("its master is not in this bin")),
        }
    }

    /// The imported master with this identity, importing it into the referenced-sources sub-bin
    /// when the bin holds it without listing it.
    fn master_item(&mut self, id: [u8; 32]) -> Result<(ItemId, Tick)> {
        if let Some(m) = self.masters.get(&id) {
            return Ok(*m);
        }
        let Decoded::Mob(mob) = self.bin.decode(self.unplaced_object(id)?)? else { return Err(bad("its master is not a mob")) };
        let bin = match self.referenced_bin {
            Some(b) => b,
            None => *self.referenced_bin.insert(self.p.add_bin(REFERENCED_BIN, None)),
        };
        self.master(&mob, id, Some(bin))?;
        self.masters.get(&id).copied().ok_or_else(|| bad("its master was not imported"))
    }

    /// The source clips a master track plays: itself, or the clips of a sequence, in order.
    fn references(&self, c: &Decoded<'_>, out: &mut Vec<([u8; 32], u16, i32, i32)>, depth: usize, visits: &mut usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(bad("a master track nests too deeply"));
        }
        *visits = visits.checked_sub(1).ok_or_else(|| bad(format!("a master track has more than {MAX_VISITS} components")))?;
        match c {
            Decoded::SourceClip { id: Some(id), track, start, length, .. } => {
                if out.len() >= MAX_REFERENCES {
                    return Err(bad(format!("a master track plays more than {MAX_REFERENCES} sources")));
                }
                out.push((*id, *track, *start, *length));
            }
            Decoded::Sequence { components, .. } => {
                for r in components {
                    self.references(&self.bin.decode(*r)?, out, depth + 1, visits)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn mob_name(mob: &Mob<'_>) -> Result<String> {
    let name = mob.common.name.as_ref().map(|t| t.value.to_string()).ok_or_else(|| bad("a placed clip has no name"))?;
    if name.len() > MAX_TEXT || name.contains('\0') {
        return Err(bad("invalid clip name"));
    }
    Ok(name)
}

fn display_name(mob: &Mob<'_>) -> String {
    mob.common.name.as_ref().map(|t| t.value.chars().take(256).collect()).unwrap_or_else(|| "(unnamed)".into())
}

fn kind_name(kind: u16) -> Value {
    match kind {
        PICTURE => json!("picture"),
        SOUND => json!("sound"),
        TIMECODE => json!("timecode"),
        EDGECODE => json!("edgecode"),
        other => json!(other),
    }
}

/// An edit rate as a fraction in lowest terms. A bin can record one rate as different decimals
/// (24 as mantissa 24 or as 240 with exponent -1), and `DecimalRate::rational` keeps the
/// decimal's denominator, so rates are compared and tested for being whole only in this form.
fn edit_rate(rate: bin::DecimalRate) -> Result<(i64, i64)> {
    let (num, den) = rate.rational()?;
    let (mut a, mut b) = (num, den);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    Ok((num / a, den / a))
}

/// `count` edit units at `rate` in ticks, rounded down, and whether that dropped a fraction.
fn ticks(count: i64, (num, den): (i64, i64)) -> Result<(Tick, bool)> {
    if count < 0 {
        return Err(bad("negative length"));
    }
    let scaled = i128::from(count)
        .checked_mul(i128::from(den))
        .and_then(|x| x.checked_mul(i128::from(TICKS_PER_SECOND)))
        .ok_or_else(|| bad("timing overflow"))?;
    let t = i64::try_from(scaled / i128::from(num)).ok().filter(|t| *t <= Tick::MAX.0).ok_or_else(|| bad("a length exceeds the supported range"))?;
    Ok((Tick(t), scaled % i128::from(num) != 0))
}

/// A full mob identity as lowercase hex: the decoder's canonical big-endian material fields.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn ext(value: Value) -> Ext {
    let mut outer = serde_json::Map::new();
    outer.insert(EXT_KEY.to_string(), value);
    Some(Value::Object(outer).to_string())
}

/// The first `n` items of `items` in an allocation of their own when there are more, so the rest's
/// memory is freed, not only their values (`Vec::truncate` keeps the capacity).
fn keep_first<T>(mut items: Vec<T>, n: usize) -> Vec<T> {
    if items.len() <= n {
        return items;
    }
    items.drain(..n).collect()
}

#[cfg(test)]
mod tests {
    use super::{edit_rate, keep_first};

    #[test]
    fn an_oversized_list_keeps_its_prefix_without_the_old_allocation() {
        let kept = keep_first((0..100_000u32).collect(), 65);
        assert_eq!(kept, (0..65).collect::<Vec<_>>());
        assert!(kept.capacity() < 1_000, "the 100,000-item allocation is released");
        let short: Vec<u32> = Vec::with_capacity(8);
        assert_eq!(keep_first(short, 65).capacity(), 8, "a list within the limit is left alone");
    }
    use crate::bin::DecimalRate;

    #[test]
    fn a_whole_rate_written_with_a_decimal_exponent_is_whole() {
        // 48 kHz as a PCM descriptor can record it: 480000 × 10⁻¹.
        let written = edit_rate(DecimalRate { mantissa: 480_000, exponent: -1 }).unwrap();
        assert_eq!(written.1, 1);
        assert_eq!(written, edit_rate(DecimalRate { mantissa: 48, exponent: 3 }).unwrap());
    }
}
