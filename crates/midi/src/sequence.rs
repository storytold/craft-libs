#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::hash_map::Entry;

/// A MIDI note. Times are in model ticks ([`crate::PPQ`] per quarter note).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Note {
    /// MIDI pitch 0..=127 (60 = middle C).
    pub pitch: u8,
    /// Note-on velocity 1..=127.
    pub velocity: u8,
    /// Note-off (release) velocity 0..=127; 64 when the source had none.
    pub release_velocity: u8,
    /// MIDI channel 0..=15.
    pub channel: u8,
    /// Start in ticks.
    pub start: i64,
    /// Length in ticks; always > 0.
    pub length: i64,
    /// Kept in the sequence but not to be played, and left out of an SMF export.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "std::ops::Not::not"))]
    pub muted: bool,
}

impl Note {
    /// Tick at which the note ends (`start + length`, saturating).
    pub fn end(&self) -> i64 {
        self.start.saturating_add(self.length)
    }
}

/// Kind of a continuous / channel controller event.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum CtrlKind {
    /// Control change with the controller number 0..=127. Value 0..=127.
    Cc(u8),
    /// Pitch bend. Value is centred: -8192..=8191 (0 = no bend).
    PitchBend,
    /// Channel (mono) aftertouch. Value 0..=127.
    ChannelPressure,
    /// Polyphonic aftertouch for the given pitch. Value 0..=127.
    PolyPressure(u8),
    /// Program change. Value is the program number 0..=127.
    Program,
}

/// A controller / channel event at a tick.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct CtrlEvent {
    pub tick: i64,
    pub channel: u8,
    pub kind: CtrlKind,
    pub value: i32,
}

/// A source SMF SysEx packet. `status` distinguishes F0 from F7 continuation/escape events.
/// `data` is the exact length-delimited payload, including a terminating F7 when present.
/// Packets are retained separately: joining them would lose their timing and escape semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct SysExEvent {
    pub tick: i64,
    pub status: u8,
    pub data: Vec<u8>,
}

/// The MIDI content of a region or track.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Sequence {
    /// Notes, sorted by `(start, pitch)` after [`Sequence::sort`].
    pub notes: Vec<Note>,
    /// Controller events, sorted by tick after [`Sequence::sort`].
    pub ctrls: Vec<CtrlEvent>,
    /// SysEx packets, stably sorted by tick. Absent in older serialized sequences.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub sysex: Vec<SysExEvent>,
}

fn kind_key(k: CtrlKind) -> (u8, u8) {
    match k {
        CtrlKind::Cc(n) => (0, n),
        CtrlKind::PitchBend => (1, 0),
        CtrlKind::ChannelPressure => (2, 0),
        CtrlKind::PolyPressure(p) => (3, p),
        CtrlKind::Program => (4, 0),
    }
}

impl Sequence {
    /// Sorts notes by `(start, pitch, channel, length, velocity)` and controller/SysEx events by tick
    /// (stable, so same-tick events keep their order).
    pub fn sort(&mut self) {
        self.notes.sort_by_key(|a| (a.start, a.pitch, a.channel, a.length, a.velocity));
        self.ctrls.sort_by_key(|c| c.tick);
        self.sysex.sort_by_key(|e| e.tick);
    }

    /// The last tick covered by any note end, controller or SysEx packet (0 when empty).
    pub fn end_tick(&self) -> i64 {
        let n = self.notes.iter().map(Note::end).max();
        let c = self.ctrls.iter().map(|c| c.tick).max();
        n.into_iter().chain(c).chain(self.sysex.iter().map(|e| e.tick)).max().unwrap_or(0)
    }

    /// Notes whose start lies in the half-open range `[start, end)`.
    pub fn notes_in(&self, start: i64, end: i64) -> impl Iterator<Item = &Note> + '_ {
        self.notes.iter().filter(move |n| n.start >= start && n.start < end)
    }

    /// Notes that sound anywhere inside the half-open range `[start, end)`.
    pub fn notes_overlapping(&self, start: i64, end: i64) -> impl Iterator<Item = &Note> + '_ {
        self.notes.iter().filter(move |n| n.start < end && n.end() > start)
    }

    /// Removes duplicate notes (same channel, pitch and start; the longest one is kept) and
    /// duplicate controller events (same tick, channel and kind; the last one is kept, matching
    /// what a synth would end up with). Returns how many events were removed. The sequence is
    /// left sorted.
    pub fn remove_duplicates(&mut self) -> usize {
        let before = self.notes.len() + self.ctrls.len();
        // Sounding then longest first within each (start, pitch, channel) group, then keep the first.
        self.notes.sort_by(|a, b| (a.start, a.pitch, a.channel, a.muted, b.length).cmp(&(b.start, b.pitch, b.channel, b.muted, a.length)));
        self.notes.dedup_by(|later, kept| later.start == kept.start && later.pitch == kept.pitch && later.channel == kept.channel);

        self.ctrls.sort_by_key(|c| c.tick);
        let mut kept: Vec<CtrlEvent> = Vec::with_capacity(self.ctrls.len());
        // The latest tick and `kept` index of each channel+kind, so a same-tick repeat is found
        // without rescanning the tick's events (a tick can hold many thousands of distinct keys).
        // An entry from an earlier tick counts as absent; keeping the tick instead of clearing the
        // map per tick keeps the work per event constant after a dense tick.
        let mut last_at: HashMap<(u8, (u8, u8)), (i64, usize)> = HashMap::new();
        for c in self.ctrls.drain(..) {
            // Within a tick, replace an earlier event of the same channel+kind.
            match last_at.entry((c.channel, kind_key(c.kind))) {
                Entry::Occupied(mut e) => {
                    let (tick, idx) = *e.get();
                    #[cfg(test)]
                    tests::KEPT_LOOKED_AT.with(|n| n.set(n.get() + 1));
                    match kept.get_mut(idx) {
                        Some(slot) if tick == c.tick => *slot = c,
                        _ => {
                            e.insert((c.tick, kept.len()));
                            kept.push(c);
                        }
                    }
                }
                Entry::Vacant(e) => {
                    e.insert((c.tick, kept.len()));
                    kept.push(c);
                }
            }
        }
        self.ctrls = kept;
        self.sort();
        before - (self.notes.len() + self.ctrls.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How many kept controller events [`Sequence::remove_duplicates`] has looked at on this
        /// thread to find a same-tick repeat.
        pub(super) static KEPT_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Every channel x controller number at one tick, twice, so `channels * 256` distinct keys
    /// share the tick. Returns how many kept events were looked at and how many events were read.
    fn looked_at_for_one_dense_tick(channels: usize) -> (usize, usize) {
        let keys: Vec<(u8, u8)> = (0..=255u8).take(channels).flat_map(|ch| (0..=255u8).map(move |cc| (ch, cc))).collect();
        let ctrls: Vec<CtrlEvent> = [0, 1]
            .iter()
            .flat_map(|&pass| keys.iter().map(move |&(channel, cc)| CtrlEvent { tick: 7, channel, kind: CtrlKind::Cc(cc), value: pass }))
            .collect();
        let events = ctrls.len();
        let mut seq = Sequence { notes: Vec::new(), ctrls, ..Default::default() };
        KEPT_LOOKED_AT.with(|n| n.set(0));
        assert_eq!(seq.remove_duplicates(), keys.len(), "{channels} channels: removed");
        assert_eq!(seq.ctrls.len(), keys.len(), "{channels} channels: kept");
        (KEPT_LOOKED_AT.with(|n| n.get()), events)
    }

    /// A same-tick repeat is found by looking at one kept event, not by rescanning the events
    /// the tick already holds: each repeat looks at exactly one, at a small and at the full
    /// 65,536-key group. A rescan would look at about a billion at the full size.
    #[test]
    fn a_dense_tick_looks_at_one_kept_event_per_repeat() {
        for channels in [16, 256] {
            let (looked_at, events) = looked_at_for_one_dense_tick(channels);
            assert_eq!(looked_at, events / 2, "{channels} channels: kept events looked at for {events} events");
        }
    }
}
