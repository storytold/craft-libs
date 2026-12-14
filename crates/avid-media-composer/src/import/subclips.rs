//! Subclips: a placed composition (usage 2) that plays one range of one master.
//!
//! Only a plain range is imported: every picture and sound track this reader can follow plays the
//! same master from the same point, directly or through single-child sequences. Anything else is
//! reported by name rather than approximated.

use std::collections::BTreeSet;

use craft_timeline::interchange::{ItemKind, Label};
use craft_timeline::time::{Tick, TimeRange};
use serde_json::{Value, json};

use super::{
    EDGECODE, Imp, MAX_DEPTH, MAX_TRACKS, PICTURE, SOUND, TIMECODE, bad, edit_rate, ext, hex, integer, kind_name, mob_name, ticks, user_columns,
};
use crate::Result;
use crate::bin::{Decoded, Mob};

/// The master a subclip restricts, where in it, and which master track each of its tracks plays.
struct Source {
    parent: [u8; 32],
    /// Where every track starts in the master.
    start: Tick,
    /// Where the shortest track ends in the master.
    end: Tick,
    /// One entry per routed track, for `ext`.
    routing: Vec<Value>,
    /// Sound tracks wrapped in an object this reader does not decode.
    unrouted: usize,
}

/// The source clip one track plays: master identity, master track, start, length and edit rate.
type Leaf = ([u8; 32], u16, i64, i64, (i64, i64));

impl Imp<'_, '_> {
    /// One placed subclip as a range of a master in this bin.
    pub(super) fn subclip(&mut self, mob: &Mob<'_>) -> Result<()> {
        let name = mob_name(mob)?;
        let rate = edit_rate(mob.common.rate)?;
        let source = self.single_source(mob)?;
        let attributes = self.attributes.read(mob.common.attributes)?;
        let (start_attr, end_attr) = (integer(&attributes, "_START"), integer(&attributes, "_END"));
        let (start, mut duration) = range(start_attr, end_attr, i64::from(mob.length), rate, source.start)?;
        if duration <= Tick::ZERO {
            return Err(bad("its range is empty"));
        }
        // A recorded range can run past its master's end, by a frame or by dozens. A subclip
        // cannot be longer than what it restricts, so it is shortened to the master.
        let extent = self.master_extent(source.parent)?;
        let clamped = start.0.saturating_add(duration.0) > extent.0;
        if clamped {
            if start >= extent {
                return Err(bad("it starts after the end of its master"));
            }
            duration = Tick(extent.0 - start.0);
        }
        // The range has to lie inside what the subclip's own tracks play.
        if start < source.start || start.0.saturating_add(duration.0) > source.end.0 {
            return Err(bad("its range lies outside its source clips"));
        }
        let (parent, _) = self.master_item(source.parent)?;
        let item = self.p.add_item(&name, Label::Iris, ItemKind::Subclip { parent, range: TimeRange::new(start, duration) }, None);
        if let Some(it) = self.p.item_mut(item) {
            it.metadata = user_columns(&attributes);
            it.ext = ext(json!({
                "mob_id": mob.id.map(|id| hex(&id)),
                "bin_uid": self.bin_uid,
                "usage": mob.usage,
                "edit_rate": [rate.0, rate.1],
                "length": mob.length,
                "start_attribute": start_attr,
                "end_attribute": end_attr,
                "tracks": source.routing,
            }));
        }
        self.clamped += usize::from(clamped);
        self.unrouted += usize::from(source.unrouted > 0);
        Ok(())
    }

    fn single_source(&self, mob: &Mob<'_>) -> Result<Source> {
        if mob.tracks.len() > MAX_TRACKS {
            return Err(bad(format!("it has more than {MAX_TRACKS} tracks")));
        }
        let mut found: Option<([u8; 32], Tick)> = None;
        let mut numbers = BTreeSet::new();
        let mut routing = Vec::new();
        let mut end = Tick::MAX;
        let mut unrouted = 0;
        for t in &mob.tracks {
            let reference = t.component.filter(|r| *r > 0).ok_or_else(|| bad("a track has no component"))?;
            let component = match self.bin.decode(reference) {
                Ok(c) => c,
                // Sound tracks are often wrapped in a pan and volume object this reader does not
                // decode. The other tracks still prove the range; these tracks' routing is unknown.
                Err(_) if self.bin.object(reference)?.is_some_and(|o| o.class == *b"PVOL") => {
                    unrouted += 1;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let kind = media_kind(&component).ok_or_else(|| bad("a track is not a plain source range"))?;
            // Timecode and edge code select no media.
            if matches!(kind, TIMECODE | EDGECODE) {
                continue;
            }
            if !matches!(kind, PICTURE | SOUND) {
                return Err(bad("a track has an unsupported media kind"));
            }
            if t.start.is_some_and(|s| s != 0) {
                return Err(bad("a track starts at an offset"));
            }
            let number = t.index.filter(|i| *i > 0).ok_or_else(|| bad("a track has no number"))?;
            if !numbers.insert((kind, number)) {
                return Err(bad("two of its tracks share a number"));
            }
            // Each track counts in its own edit rate: sound is often recorded at a multiple of
            // the picture's. Compared in ticks, the tracks of a plain range start together.
            let (id, master_track, start, length, rate) = self.leaf(&component, kind, 0)?;
            if start < 0 {
                return Err(bad("a track's source offset is negative"));
            }
            let begin = ticks(start, rate)?.0;
            end = end.min(ticks(start.checked_add(length).ok_or_else(|| bad("a track's extent overflows"))?, rate)?.0);
            if found.is_some_and(|f| f != (id, begin)) {
                return Err(bad("it does not restrict exactly one master at one point"));
            }
            found = Some((id, begin));
            routing.push(json!({
                "track": number,
                "kind": kind_name(kind),
                "master_track": master_track,
                "start": start,
                "length": length,
                "edit_rate": [rate.0, rate.1],
            }));
        }
        let (parent, start) = found.ok_or_else(|| bad("it has no picture or sound track this reader can follow"))?;
        Ok(Source { parent, start, end, routing, unrouted })
    }

    /// The source clip a track plays, directly or through single-child sequences of the same
    /// kind and rate. Equal identities inside an effect are not proof of a plain range, so
    /// anything else is refused.
    fn leaf(&self, c: &Decoded<'_>, kind: u16, depth: usize) -> Result<Leaf> {
        if depth >= MAX_DEPTH {
            return Err(bad("a track nests too deeply"));
        }
        match c {
            Decoded::SourceClip { common, length, id, track, start, .. } => {
                if common.media_kind != kind || *length <= 0 {
                    return Err(bad("a track's media kind or length is inconsistent"));
                }
                let id = id.ok_or_else(|| bad("its source has no full identity"))?;
                Ok((id, *track, i64::from(*start), i64::from(*length), edit_rate(common.rate)?))
            }
            // A sequence is as long as its children together, so a single child keeps its length.
            Decoded::Sequence { common, components } => {
                let [child] = components.as_slice() else { return Err(bad("a track is not a single source range")) };
                let leaf = self.leaf(&self.bin.decode(*child)?, kind, depth + 1)?;
                if common.media_kind != kind || edit_rate(common.rate)? != leaf.4 {
                    return Err(bad("a track's timing or media kind is inconsistent"));
                }
                Ok(leaf)
            }
            _ => Err(bad("a track is not a plain source range")),
        }
    }
}

fn media_kind(c: &Decoded<'_>) -> Option<u16> {
    match c {
        Decoded::Sequence { common, .. } | Decoded::SourceClip { common, .. } | Decoded::Filler { common, .. } | Decoded::Timecode { common, .. } => {
            Some(common.media_kind)
        }
        _ => None,
    }
}

/// Where a subclip's range lies in its master, as `(start, duration)`. Media Composer writes it
/// two ways, and reading either alone is wrong somewhere: with `_START` above zero the tracks
/// cover the whole master and the mob's length is the master's, so `_START` and `_END` (in the
/// subclip's edit rate) give the range; otherwise the tracks start at the range and the mob's
/// length is its span. Established against a bin whose in and out points were set deliberately.
fn range(start_attr: Option<i64>, end_attr: Option<i64>, mob_length: i64, rate: (i64, i64), tracks_start: Tick) -> Result<(Tick, Tick)> {
    let start_attr = start_attr.filter(|n| *n >= 0);
    let end_attr = end_attr.filter(|n| *n >= 0);
    match start_attr {
        Some(a) if a > 0 => {
            // An offset with no span is refused rather than stretched to the master's end.
            let span = end_attr.filter(|e| *e > a).map(|e| e - a).ok_or_else(|| bad("it records a start without a usable end"))?;
            Ok((ticks(a, rate)?.0, ticks(span, rate)?.0))
        }
        // A zero `_START` means the tracks carry the offset, and `_END` is the span.
        Some(_) => {
            let span = end_attr.filter(|e| *e > 0).or(Some(mob_length).filter(|n| *n > 0)).ok_or_else(|| bad("it has no usable range"))?;
            Ok((tracks_start, ticks(span, rate)?.0))
        }
        None => {
            let span = Some(mob_length).filter(|n| *n > 0).ok_or_else(|| bad("it has no usable range"))?;
            Ok((tracks_start, ticks(span, rate)?.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{range, ticks};
    use craft_timeline::time::Tick;

    const RATE: (i64, i64) = (24, 1);

    #[test]
    fn both_recorded_forms_of_a_range_give_the_same_range() {
        // A 36-frame subclip at frame 47 of a 334-frame master, recorded each way.
        let at = |frames| ticks(frames, RATE).unwrap().0;
        let attribute_form = range(Some(47), Some(83), 334, RATE, Tick::ZERO).unwrap();
        let component_form = range(Some(0), Some(36), 36, RATE, at(47)).unwrap();
        assert_eq!(attribute_form, component_form);
        assert_eq!(range(None, None, 36, RATE, at(47)).unwrap(), component_form);
    }

    #[test]
    fn an_attribute_start_without_an_end_is_refused_not_stretched() {
        assert!(range(Some(47), None, 334, RATE, Tick::ZERO).is_err());
        assert!(range(Some(47), Some(40), 334, RATE, Tick::ZERO).is_err());
    }
}
