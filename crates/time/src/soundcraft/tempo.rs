//! Tempo and meter maps: the conversion between musical time (ticks) and samples.

use super::{MAX_POSITION, SampleRate, Samples, TimeError, to_samples};

/// Ticks per quarter note (Pro Tools' resolution).
pub const TICKS_PER_QUARTER: i64 = 960;

/// A tempo change at a tick position. `bpm` is quarter notes per minute.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TempoEvent {
    pub tick: i64,
    pub bpm: f64,
}

/// A meter (time signature) change at a tick position, which must fall on a bar line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MeterEvent {
    pub tick: i64,
    pub numerator: u32,
    pub denominator: u32,
}

impl MeterEvent {
    pub fn ticks_per_beat(&self) -> i64 {
        let d = i64::from(self.denominator.max(1));
        (TICKS_PER_QUARTER * 4 / d).max(1)
    }
    pub fn ticks_per_bar(&self) -> i64 {
        self.ticks_per_beat().saturating_mul(i64::from(self.numerator.max(1)))
    }
}

/// A musical position: 1-based bar and beat plus ticks within the beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BarBeat {
    pub bar: i64,
    pub beat: i64,
    pub tick: i64,
}

/// Tempo and meter changes for a session. Always has at least one of each, at tick 0.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(from = "TempoMapData")]
pub struct TempoMap {
    tempos: Vec<TempoEvent>,
    meters: Vec<MeterEvent>,
    /// The bar number shown for the session's first bar (default 1). Renumber Bars sets it so a
    /// lead-in bar can show as 0 or -1 while the musical grid stays put.
    first_bar: i64,
    /// For each tempo event, the elapsed time at its tick in quarter-note minutes (ticks / bpm,
    /// summed over the earlier segments). Lets tick/sample conversions binary-search the segment
    /// instead of walking every earlier tempo change, so converting many positions against a large
    /// tempo map stays O(log n) each. Rebuilt whenever `tempos` changes.
    #[serde(skip)]
    elapsed: Vec<f64>,
}

/// The serialized form of `TempoMap`, without the derived lookup table.
#[derive(serde::Deserialize)]
struct TempoMapData {
    tempos: Vec<TempoEvent>,
    meters: Vec<MeterEvent>,
    /// Sessions written before bar renumbering carry no field: bars started at 1.
    #[serde(default = "default_first_bar")]
    first_bar: i64,
}

fn default_first_bar() -> i64 {
    1
}

impl From<TempoMapData> for TempoMap {
    fn from(d: TempoMapData) -> Self {
        let mut m = TempoMap::from_parts(d.tempos, d.meters);
        m.first_bar = d.first_bar;
        m
    }
}

impl Default for TempoMap {
    fn default() -> Self {
        TempoMap::from_parts(vec![TempoEvent { tick: 0, bpm: 120.0 }], vec![MeterEvent { tick: 0, numerator: 4, denominator: 4 }])
    }
}

fn valid_bpm(bpm: f64) -> Result<f64, TimeError> {
    if bpm.is_finite() && (5.0..=1000.0).contains(&bpm) { Ok(bpm) } else { Err(TimeError::Tempo(bpm)) }
}

fn valid_meter(numerator: u32, denominator: u32) -> bool {
    (1..=64).contains(&numerator) && [1, 2, 4, 8, 16, 32, 64].contains(&denominator)
}

impl TempoMap {
    fn from_parts(tempos: Vec<TempoEvent>, meters: Vec<MeterEvent>) -> Self {
        let mut m = TempoMap { tempos, meters, first_bar: 1, elapsed: Vec::new() };
        m.reindex();
        m
    }

    /// The bar number shown for the session's first bar (1 unless Renumber Bars moved it).
    pub fn first_bar(&self) -> i64 {
        self.first_bar
    }

    /// Renumber Bars: `n` is what the session's first bar is called (0 or negative for a lead-in).
    /// Only the numbering moves; the meter grid and every stored position stay where they were.
    pub fn set_first_bar(&mut self, n: i64) {
        self.first_bar = n;
    }

    /// Rebuild `elapsed` from `tempos`. The first segment runs from tick 0 at the first tempo.
    fn reindex(&mut self) {
        let mut elapsed = Vec::with_capacity(self.tempos.len());
        let mut acc = 0.0;
        let mut seg_tick = 0i64;
        let mut bpm = self.tempos.first().map_or(120.0, |e| e.bpm);
        for (i, e) in self.tempos.iter().enumerate() {
            if i > 0 {
                // Saturating: a file's ticks are indexed before `sanitize` orders them.
                acc += e.tick.saturating_sub(seg_tick) as f64 / bpm;
                seg_tick = e.tick;
                bpm = e.bpm;
            }
            elapsed.push(acc);
        }
        self.elapsed = elapsed;
    }

    /// Samples per quarter-note minute (the unit of `elapsed`) at `sr`.
    fn samples_per_elapsed(sr: SampleRate) -> f64 {
        sr.as_f64() * 60.0 / TICKS_PER_QUARTER as f64
    }

    /// The tempo segment `i` (an index into `tempos`, 0 when it is empty): its start tick (0 for
    /// the first), bpm and elapsed time at its start.
    fn segment(&self, i: usize) -> (i64, f64, f64) {
        let bpm = self.tempos.get(i).or(self.tempos.first()).map_or(120.0, |e| e.bpm);
        let tick = if i == 0 { 0 } else { self.tempos.get(i).map_or(0, |e| e.tick) };
        (tick, bpm, self.elapsed.get(i).copied().unwrap_or(0.0))
    }

    pub fn new(bpm: f64, numerator: u32, denominator: u32) -> Result<Self, TimeError> {
        let mut m = TempoMap::default();
        m.set_tempo(0, bpm)?;
        m.set_meter(0, numerator, denominator)?;
        Ok(m)
    }

    pub fn tempos(&self) -> &[TempoEvent] {
        &self.tempos
    }
    pub fn meters(&self) -> &[MeterEvent] {
        &self.meters
    }

    /// Repair a map read from a file: only valid tempos and meters within `0..=MAX_POSITION` ticks, in
    /// tick order, with one of each at tick 0.
    pub fn sanitize(&mut self) {
        self.tempos.retain(|e| (0..=MAX_POSITION).contains(&e.tick) && valid_bpm(e.bpm).is_ok());
        self.tempos.sort_by_key(|e| e.tick);
        self.tempos.dedup_by_key(|e| e.tick);
        if self.tempos.first().is_none_or(|e| e.tick > 0) {
            let bpm = self.tempos.first().map_or(120.0, |e| e.bpm);
            self.tempos.insert(0, TempoEvent { tick: 0, bpm });
        }
        self.meters.retain(|m| (0..=MAX_POSITION).contains(&m.tick) && valid_meter(m.numerator, m.denominator));
        self.meters.sort_by_key(|m| m.tick);
        self.meters.dedup_by_key(|m| m.tick);
        if self.meters.first().is_none_or(|m| m.tick > 0) {
            let (numerator, denominator) = self.meters.first().map_or((4, 4), |m| (m.numerator, m.denominator));
            self.meters.insert(0, MeterEvent { tick: 0, numerator, denominator });
        }
        self.reindex();
    }

    /// Insert or replace the tempo at `tick`.
    pub fn set_tempo(&mut self, tick: i64, bpm: f64) -> Result<(), TimeError> {
        let bpm = valid_bpm(bpm)?;
        let tick = tick.max(0);
        match self.tempos.binary_search_by(|e| e.tick.cmp(&tick)) {
            Ok(i) => {
                if let Some(e) = self.tempos.get_mut(i) {
                    e.bpm = bpm;
                }
            }
            Err(i) => self.tempos.insert(i, TempoEvent { tick, bpm }),
        }
        self.reindex();
        Ok(())
    }

    /// Remove a tempo event (the one at tick 0 is kept).
    pub fn remove_tempo(&mut self, tick: i64) -> bool {
        if tick == 0 {
            return false;
        }
        let before = self.tempos.len();
        self.tempos.retain(|e| e.tick != tick);
        self.reindex();
        before != self.tempos.len()
    }

    /// Insert or replace the meter at `tick` (snapped to the bar line at or before it).
    /// Later meter changes keep their bar numbers, so they stay on bar lines.
    pub fn set_meter(&mut self, tick: i64, numerator: u32, denominator: u32) -> Result<(), TimeError> {
        if !valid_meter(numerator, denominator) {
            return Err(TimeError::Meter(numerator, denominator));
        }
        // Snap in physical bar space: a displayed bar number is lossy where `first_bar`
        // saturates (two physical bars can show one label and the inverse maps to the first).
        let tick = if tick <= 0 { 0 } else { self.physical_bar_start_tick(self.physical_bar_at_tick(tick)) };
        let later = self.take_meters_after(tick);
        self.put_meter(MeterEvent { tick, numerator, denominator });
        self.restore_meters_at_bars(later);
        Ok(())
    }

    /// Remove a meter event (the one at tick 0 is kept). Later meter changes keep their bar numbers.
    pub fn remove_meter(&mut self, tick: i64) -> bool {
        if tick == 0 || !self.meters.iter().any(|e| e.tick == tick) {
            return false;
        }
        let later = self.take_meters_after(tick);
        self.meters.retain(|e| e.tick != tick);
        self.restore_meters_at_bars(later);
        true
    }

    fn put_meter(&mut self, ev: MeterEvent) {
        match self.meters.binary_search_by(|e| e.tick.cmp(&ev.tick)) {
            Ok(i) => {
                if let Some(e) = self.meters.get_mut(i) {
                    *e = ev;
                }
            }
            Err(i) => self.meters.insert(i, ev),
        }
    }

    /// Remove the meters after `tick`, returning each with the physical bar it starts (counting
    /// the session's first bar as 1, ignoring `first_bar`), counted in one pass over the map
    /// rather than one walk per meter, so a session with many meter changes edits in linear time.
    fn take_meters_after(&mut self, tick: i64) -> Vec<(i64, MeterEvent)> {
        let mut later = Vec::new();
        let (mut bar, mut seg_tick) = (1i64, 0i64);
        for (i, m) in self.meters.iter().enumerate() {
            let tpb = m.ticks_per_bar();
            if m.tick > tick {
                later.push((bar.saturating_add(m.tick.saturating_sub(seg_tick) / tpb), *m));
            }
            if let Some(n) = self.meters.get(i + 1) {
                bar = bar.saturating_add(ceil_div(n.tick.saturating_sub(seg_tick), tpb));
                seg_tick = n.tick;
            }
        }
        self.meters.retain(|e| e.tick <= tick);
        later
    }

    /// The physical bar and tick of the last meter's segment, where `physical_bar_start_tick`'s
    /// walk ends.
    fn last_segment(&self) -> (i64, i64) {
        let (mut cur_bar, mut cur_tick) = (1i64, 0i64);
        for (i, m) in self.meters.iter().enumerate() {
            if let Some(n) = self.meters.get(i + 1) {
                cur_bar = cur_bar.saturating_add(ceil_div(n.tick.saturating_sub(cur_tick), m.ticks_per_bar()));
                cur_tick = n.tick;
            }
        }
        (cur_bar, cur_tick)
    }

    /// Put meters back at the start of their bars under the current earlier meters, in bar order.
    /// Each lands at or past the last meter, so the walk to its bar resumes from there; a bar
    /// before it (meters off their bar lines) takes the full walk.
    fn restore_meters_at_bars(&mut self, later: Vec<(i64, MeterEvent)>) {
        let (mut cur_bar, mut cur_tick) = self.last_segment();
        for (bar, ev) in later {
            let tick = if bar >= cur_bar {
                let tpb = self.meters.last().map_or(MeterEvent { tick: 0, numerator: 4, denominator: 4 }, |m| *m).ticks_per_bar();
                cur_tick.saturating_add(bar.saturating_sub(cur_bar).saturating_mul(tpb))
            } else {
                self.physical_bar_start_tick(bar)
            };
            self.put_meter(MeterEvent { tick, ..ev });
            (cur_bar, cur_tick) = if bar >= cur_bar { (bar, tick) } else { self.last_segment() };
        }
    }

    /// Tempo in effect at `tick`.
    pub fn tempo_at_tick(&self, tick: i64) -> f64 {
        let mut bpm = self.tempos.first().map_or(120.0, |e| e.bpm);
        for e in &self.tempos {
            if e.tick <= tick {
                bpm = e.bpm;
            } else {
                break;
            }
        }
        bpm
    }

    /// Meter in effect at `tick`.
    pub fn meter_at_tick(&self, tick: i64) -> MeterEvent {
        let mut m = self.meters.first().copied().unwrap_or(MeterEvent { tick: 0, numerator: 4, denominator: 4 });
        for e in &self.meters {
            if e.tick <= tick {
                m = *e;
            } else {
                break;
            }
        }
        m
    }

    fn samples_per_tick(bpm: f64, sr: SampleRate) -> f64 {
        sr.as_f64() * 60.0 / (bpm * TICKS_PER_QUARTER as f64)
    }

    /// Ticks → samples (exact for constant-tempo segments).
    pub fn tick_to_samples(&self, tick: i64, sr: SampleRate) -> Samples {
        self.ticks_f_to_samples(tick as f64, sr)
    }

    /// Fractional ticks → samples. Clips can keep sub-tick positions across a tempo change
    /// instead of rounding each one to the tick grid.
    pub fn ticks_f_to_samples(&self, tick: f64, sr: SampleRate) -> Samples {
        to_samples(self.tick_to_samples_f(tick, sr))
    }

    fn tick_to_samples_f(&self, tick: f64, sr: SampleRate) -> f64 {
        // Tempo events after the first that start before `tick` (the segments it has passed).
        let passed = self.tempos.get(1..).map_or(0, |rest| {
            rest.partition_point(|e| {
                #[cfg(test)]
                tests::PROBES.with(|n| n.set(n.get() + 1));
                (e.tick as f64) < tick
            })
        });
        let (seg_tick, bpm, elapsed) = self.segment(passed);
        elapsed * Self::samples_per_elapsed(sr) + (tick - seg_tick as f64) * Self::samples_per_tick(bpm, sr)
    }

    /// Samples → ticks (fractional).
    pub fn samples_to_ticks_f(&self, s: Samples, sr: SampleRate) -> f64 {
        let s = s as f64;
        let scale = Self::samples_per_elapsed(sr);
        // Tempo events after the first that start at or before `s`.
        let passed = self.elapsed.get(1..).map_or(0, |rest| {
            rest.partition_point(|e| {
                #[cfg(test)]
                tests::PROBES.with(|n| n.set(n.get() + 1));
                e * scale <= s
            })
        });
        let (seg_tick, bpm, elapsed) = self.segment(passed);
        seg_tick as f64 + (s - elapsed * scale) / Self::samples_per_tick(bpm, sr)
    }

    pub fn samples_to_ticks(&self, s: Samples, sr: SampleRate) -> i64 {
        to_samples(self.samples_to_ticks_f(s, sr))
    }

    /// Tick of the first beat of `bar`, a displayed bar number: `first_bar` names the session's
    /// first bar, and bars before it extend the first meter backwards (a lead-in shows as 0/-1).
    pub fn bar_start_tick(&self, bar: i64) -> i64 {
        self.physical_bar_start_tick(bar.saturating_sub(self.first_bar).saturating_add(1))
    }

    /// Tick of the first beat of the `bar`-th bar counting the session's first bar as 1,
    /// ignoring `first_bar` renumbering. Meter edits walk physical bars; display uses the public one.
    fn physical_bar_start_tick(&self, bar: i64) -> i64 {
        let mut cur_bar = 1i64;
        let mut cur_tick = 0i64;
        let first = self.meter_at_tick(0);
        if bar < 1 {
            return bar.saturating_sub(1).saturating_mul(first.ticks_per_bar());
        }
        for (i, m) in self.meters.iter().enumerate() {
            let next_tick = self.meters.get(i + 1).map(|n| n.tick);
            let tpb = m.ticks_per_bar();
            let bars_in_seg = next_tick.map(|nt| ceil_div(nt.saturating_sub(cur_tick), tpb));
            match bars_in_seg {
                Some(n) if bar >= cur_bar.saturating_add(n) => {
                    cur_bar = cur_bar.saturating_add(n);
                    cur_tick = next_tick.unwrap_or(cur_tick);
                }
                _ => return cur_tick.saturating_add((bar - cur_bar).saturating_mul(tpb)),
            }
        }
        cur_tick
    }

    /// Physical bar containing `tick`, counting the session's first bar as 1 and ignoring
    /// `first_bar` renumbering: exact under extreme offsets where the displayed number saturates.
    fn physical_bar_at_tick(&self, tick: i64) -> i64 {
        let first = self.meter_at_tick(0);
        if tick < 0 {
            let tpb_u = first.ticks_per_bar().unsigned_abs();
            let abs = tick.unsigned_abs();
            let bars_back_u = abs / tpb_u + u64::from(!abs.is_multiple_of(tpb_u));
            return 1i64.saturating_sub(i64::try_from(bars_back_u).unwrap_or(i64::MAX));
        }
        let mut bar = 1i64;
        let mut seg_tick = 0i64;
        for (i, m) in self.meters.iter().enumerate() {
            let tpb = m.ticks_per_bar();
            if let Some(n) = self.meters.get(i + 1)
                && tick >= n.tick
            {
                bar = bar.saturating_add(ceil_div(n.tick.saturating_sub(seg_tick), tpb));
                seg_tick = n.tick;
                continue;
            }
            return bar.saturating_add((tick - seg_tick) / tpb);
        }
        bar
    }

    /// Bar|beat|tick at `tick`.
    pub fn bar_beat_at_tick(&self, tick: i64) -> BarBeat {
        let first = self.meter_at_tick(0);
        if tick < 0 {
            let tpb = first.ticks_per_bar();
            let abs = tick.unsigned_abs();
            let tpb_u = tpb.unsigned_abs();
            let bars_back_u = abs / tpb_u + u64::from(!abs.is_multiple_of(tpb_u));
            let bars_back = i64::try_from(bars_back_u).unwrap_or(i64::MAX);
            // Offset of `tick` inside its bar, without negating `i64::MIN`.
            let within = ((tpb_u - abs % tpb_u) % tpb_u) as i64;
            let beat_t = first.ticks_per_beat();
            return BarBeat { bar: self.first_bar.saturating_sub(bars_back), beat: within / beat_t + 1, tick: within % beat_t };
        }
        let mut bar = 1i64;
        let mut seg_tick = 0i64;
        for (i, m) in self.meters.iter().enumerate() {
            let tpb = m.ticks_per_bar();
            if let Some(n) = self.meters.get(i + 1)
                && tick >= n.tick
            {
                bar = bar.saturating_add(ceil_div(n.tick.saturating_sub(seg_tick), tpb));
                seg_tick = n.tick;
                continue;
            }
            let rel = tick - seg_tick;
            let bars = rel / tpb;
            let within = rel % tpb;
            let beat_t = m.ticks_per_beat();
            return BarBeat {
                bar: bar.saturating_add(bars).saturating_sub(1).saturating_add(self.first_bar),
                beat: within / beat_t + 1,
                tick: within % beat_t,
            };
        }
        BarBeat { bar: bar.saturating_sub(1).saturating_add(self.first_bar), beat: 1, tick: 0 }
    }

    /// Bar|beat|tick → tick.
    pub fn tick_at_bar_beat(&self, bb: BarBeat) -> i64 {
        let start = self.bar_start_tick(bb.bar);
        let m = self.meter_at_tick(start);
        start.saturating_add(bb.beat.saturating_sub(1).max(0).saturating_mul(m.ticks_per_beat())).saturating_add(bb.tick)
    }

    pub fn bar_beat_at(&self, s: Samples, sr: SampleRate) -> BarBeat {
        self.bar_beat_at_tick(self.samples_to_ticks(s, sr))
    }

    pub fn samples_at_bar_beat(&self, bb: BarBeat, sr: SampleRate) -> Samples {
        self.tick_to_samples(self.tick_at_bar_beat(bb), sr)
    }

    /// Scale every tempo by `factor` (Tempo Operations › Scale).
    pub fn scale_tempos(&mut self, factor: f64) -> Result<(), TimeError> {
        let mut out = self.tempos.clone();
        for e in &mut out {
            e.bpm = valid_bpm(e.bpm * factor)?;
        }
        self.tempos = out;
        self.reindex();
        Ok(())
    }
}

/// Ceiling division for a non-negative `num` and positive `den`, without overflow.
fn ceil_div(num: i64, den: i64) -> i64 {
    num / den + i64::from(num % den != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_map_is_120_4_4() {
        let m = TempoMap::default();
        let sr = SampleRate::HZ_48000;
        // One bar of 4/4 at 120 bpm = 2 seconds.
        assert_eq!(m.samples_at_bar_beat(BarBeat { bar: 2, beat: 1, tick: 0 }, sr), 96_000);
        assert_eq!(m.bar_beat_at(96_000, sr), BarBeat { bar: 2, beat: 1, tick: 0 });
        assert_eq!(m.bar_beat_at(24_000, sr), BarBeat { bar: 1, beat: 2, tick: 0 });
    }

    #[test]
    fn meter_near_max_tick_does_not_overflow() {
        let mut m = TempoMap::default();
        m.set_meter(i64::MAX, 7, 8).unwrap();
        let bb = m.bar_beat_at_tick(i64::MAX);
        assert!(bb.bar > 1);
        assert!(m.bar_start_tick(bb.bar) > 0);
        assert!(m.bar_start_tick(i64::MAX) > 0);
    }

    #[test]
    fn minimum_bar_saturates_instead_of_overflowing() {
        let m = TempoMap::default();
        assert_eq!(m.bar_start_tick(i64::MIN), i64::MIN);
        assert_eq!(m.bar_start_tick(0), -TICKS_PER_QUARTER * 4);
    }

    #[test]
    fn minimum_beat_is_clamped_without_overflow() {
        let m = TempoMap::default();
        assert_eq!(m.tick_at_bar_beat(BarBeat { bar: 1, beat: i64::MIN, tick: 0 }), 0);
    }

    #[test]
    fn bar_beat_at_min_tick_does_not_overflow() {
        let m = TempoMap::default();
        let bb = m.bar_beat_at_tick(i64::MIN);
        assert!(bb.bar < 1);
        assert!(bb.beat >= 1 && bb.tick >= 0);
        assert_eq!(m.bar_beat_at_tick(-1).bar, 0);
    }

    #[test]
    fn tempo_change_is_integrated() {
        let mut m = TempoMap::default();
        let sr = SampleRate::HZ_48000;
        m.set_tempo(TICKS_PER_QUARTER * 4, 60.0).unwrap();
        // Bar 1 at 120 = 96000 samples; bar 2 at 60 = 192000 samples.
        assert_eq!(m.tick_to_samples(TICKS_PER_QUARTER * 8, sr), 96_000 + 192_000);
        assert_eq!(m.samples_to_ticks(96_000 + 192_000, sr), TICKS_PER_QUARTER * 8);
    }

    #[test]
    fn fractional_ticks_are_not_quantised() {
        let mut m = TempoMap::default();
        let sr = SampleRate::HZ_48000;
        m.set_tempo(TICKS_PER_QUARTER * 4, 60.0).unwrap();
        let tick = TICKS_PER_QUARTER as f64 * 4.0 + 0.5;
        let s = m.ticks_f_to_samples(tick, sr);
        assert!(s > m.tick_to_samples(TICKS_PER_QUARTER * 4, sr));
        assert!(s < m.tick_to_samples(TICKS_PER_QUARTER * 4 + 1, sr));
        assert!((m.samples_to_ticks_f(s, sr) - tick).abs() < 0.05);
    }

    #[test]
    fn meter_change_counts_bars() {
        let mut m = TempoMap::default();
        // 2 bars of 4/4 then 3/4.
        m.set_meter(TICKS_PER_QUARTER * 8, 3, 4).unwrap();
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER * 8), BarBeat { bar: 3, beat: 1, tick: 0 });
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER * 11), BarBeat { bar: 4, beat: 1, tick: 0 });
        assert_eq!(m.bar_start_tick(4), TICKS_PER_QUARTER * 11);
        let bb = BarBeat { bar: 4, beat: 2, tick: 10 };
        assert_eq!(m.bar_beat_at_tick(m.tick_at_bar_beat(bb)), bb);
    }

    #[test]
    fn renumber_bars_shifts_only_the_numbering() {
        let mut m = TempoMap::default();
        assert_eq!(m.first_bar(), 1);
        // Renumber Bars with bar 2 as 1: the first bar becomes a lead-in bar 0.
        m.set_first_bar(0);
        assert_eq!(m.bar_beat_at_tick(0).bar, 0);
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER * 4).bar, 1);
        assert_eq!(m.bar_beat_at_tick(-TICKS_PER_QUARTER * 4).bar, -1);
        // The inverse accepts the displayed numbers.
        assert_eq!(m.tick_at_bar_beat(BarBeat { bar: 0, beat: 1, tick: 0 }), 0);
        assert_eq!(m.tick_at_bar_beat(BarBeat { bar: 1, beat: 1, tick: 0 }), TICKS_PER_QUARTER * 4);
        assert_eq!(m.bar_start_tick(-1), -TICKS_PER_QUARTER * 4);
        // Ticks and samples never moved: a position keeps its exact tick under renumbering.
        assert_eq!(m.samples_at_bar_beat(BarBeat { bar: 1, beat: 1, tick: 0 }, SampleRate::HZ_48000), 96_000);
    }

    #[test]
    fn renumber_bars_keeps_meter_changes_on_their_bars() {
        let mut m = TempoMap::default();
        // 2 bars of 4/4 then 3/4 at physical bar 3; renumber so the session's first bar is -1.
        m.set_meter(TICKS_PER_QUARTER * 8, 3, 4).unwrap();
        m.set_first_bar(-1);
        assert_eq!(m.bar_beat_at_tick(0).bar, -1);
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER * 8), BarBeat { bar: 1, beat: 1, tick: 0 });
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER * 11), BarBeat { bar: 2, beat: 1, tick: 0 });
        // A later meter edit still snaps to the displayed bar it was drawn at.
        m.set_meter(TICKS_PER_QUARTER * 14, 7, 8).unwrap();
        assert_eq!(m.meters[2].tick, TICKS_PER_QUARTER * 14);
        // Round-trip through the renumbered positions.
        let bb = BarBeat { bar: 2, beat: 2, tick: 10 };
        assert_eq!(m.bar_beat_at_tick(m.tick_at_bar_beat(bb)), bb);
    }

    #[test]
    fn renumber_bars_round_trips_through_serde() {
        let mut m = TempoMap::default();
        m.set_first_bar(0);
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["first_bar"], 0);
        let back: TempoMap = serde_json::from_value(v).unwrap();
        assert_eq!(back, m);
        // Sessions written before renumbering carry no field: they load with bars from 1.
        let old = serde_json::json!({"tempos": [{"tick": 0, "bpm": 120.0}], "meters": [{"tick": 0, "numerator": 4, "denominator": 4}]});
        let back: TempoMap = serde_json::from_value(old).unwrap();
        assert_eq!(back.first_bar(), 1);
    }

    #[test]
    fn renumber_bars_saturates_at_extreme_first_bar() {
        // An absurd renumber must not lose the -1 offset inside a saturating chain:
        // displayed = physical - 1 + first_bar, so tick 0 (physical bar 1) shows first_bar.
        let mut m = TempoMap::default();
        m.set_first_bar(i64::MIN);
        assert_eq!(m.bar_beat_at_tick(0).bar, i64::MIN);
        // And the inverse lands bar i64::MIN back at tick 0.
        assert_eq!(m.tick_at_bar_beat(BarBeat { bar: i64::MIN, beat: 1, tick: 0 }), 0);
        m.set_first_bar(i64::MAX);
        assert_eq!(m.bar_beat_at_tick(0).bar, i64::MAX);
        // Physical bars 1 and 2 both display as i64::MAX (saturated). Editing the second bar's
        // meter must still land on that bar, not replace the first bar's through the label.
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER * 4).bar, i64::MAX);
        m.set_meter(TICKS_PER_QUARTER * 4, 3, 4).unwrap();
        assert_eq!(
            m.meters(),
            [MeterEvent { tick: 0, numerator: 4, denominator: 4 }, MeterEvent { tick: TICKS_PER_QUARTER * 4, numerator: 3, denominator: 4 }],
            "the original meter stays put and the new meter lands on the requested bar"
        );
        assert_eq!(m.meter_at_tick(0).numerator, 4);
        assert_eq!(m.meter_at_tick(TICKS_PER_QUARTER * 4).numerator, 3);
    }

    #[test]
    fn editing_an_early_meter_keeps_later_bars_and_scales_linearly() {
        // 200 000 meter changes, one per bar, built directly: a walk per meter would take
        // minutes to edit here, and even to build through `set_meter`.
        let mut m = TempoMap::new(120.0, 4, 4).unwrap();
        let mut tick = 0;
        for bar in 1..200_000i64 {
            let numerator = 3 + (bar % 2) as u32;
            tick += m.meters.last().map_or(0, MeterEvent::ticks_per_bar);
            m.meters.push(MeterEvent { tick, numerator, denominator: 4 });
        }
        let sample = [1usize, 1_000, 199_998];
        let bars = |m: &TempoMap| sample.map(|i| m.bar_beat_at_tick(m.meters[i].tick).bar);
        assert_eq!(bars(&m), [2, 1_001, 199_999]);
        m.set_meter(0, 7, 8).unwrap();
        assert_eq!(bars(&m), [2, 1_001, 199_999], "later meters keep their bar numbers");
        assert_eq!(m.meters.len(), 200_000);
        assert!(m.meters.windows(2).all(|w| w[0].tick < w[1].tick));
        assert!(m.remove_meter(m.meters[1].tick));
        assert_eq!([1usize, 999, 199_997].map(|i| m.bar_beat_at_tick(m.meters[i].tick).bar), [3, 1_001, 199_999]);
        // Meters off their bar lines (counted as bars 2 and 4) land where they always did: on
        // bar 2 of the new meter, then two bars of their own later.
        let mut off = TempoMap::new(120.0, 4, 4).unwrap();
        off.meters.push(MeterEvent { tick: 100, numerator: 3, denominator: 4 });
        off.meters.push(MeterEvent { tick: 5_000, numerator: 5, denominator: 4 });
        off.set_meter(0, 2, 4).unwrap();
        let placed: Vec<(i64, u32)> = off.meters.iter().map(|e| (e.tick, e.numerator)).collect();
        assert_eq!(placed, vec![(0, 2), (2 * TICKS_PER_QUARTER, 3), (8 * TICKS_PER_QUARTER, 5)]);
    }

    #[test]
    fn eighth_note_meters() {
        let m = TempoMap::new(120.0, 6, 8).unwrap();
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER * 3), BarBeat { bar: 2, beat: 1, tick: 0 });
        assert_eq!(m.bar_beat_at_tick(TICKS_PER_QUARTER / 2), BarBeat { bar: 1, beat: 2, tick: 0 });
    }

    #[test]
    fn sanitize_keeps_what_the_setters_accept() {
        let tempo = |tick, bpm| TempoEvent { tick, bpm };
        let meter = |tick, numerator, denominator| MeterEvent { tick, numerator, denominator };
        let mut m = TempoMap::from_parts(
            vec![tempo(960, 4e9), tempo(3840, 90.0), tempo(-5, 100.0), tempo(1920, 60.0), tempo(1920, 70.0)],
            vec![meter(0, 0, 4), meter(3840, 3, 4)],
        );
        m.sanitize();
        assert_eq!(m.tempos(), [tempo(0, 60.0), tempo(1920, 60.0), tempo(3840, 90.0)]);
        assert_eq!(m.meters(), [meter(0, 3, 4), meter(3840, 3, 4)]);
        let mut empty = TempoMap::from_parts(Vec::new(), Vec::new());
        empty.sanitize();
        assert_eq!(empty, TempoMap::default());
    }

    #[test]
    fn sanitize_drops_events_beyond_the_position_range() {
        let mut m = TempoMap::from_parts(
            vec![TempoEvent { tick: 0, bpm: 120.0 }, TempoEvent { tick: i64::MAX, bpm: 90.0 }],
            vec![MeterEvent { tick: 0, numerator: 4, denominator: 4 }, MeterEvent { tick: i64::MAX, numerator: 3, denominator: 4 }],
        );
        m.sanitize();
        assert_eq!(m, TempoMap::default());
        assert_eq!(m.bar_start_tick(2), TICKS_PER_QUARTER * 4);
    }

    #[test]
    fn rejects_bad_values() {
        let mut m = TempoMap::default();
        assert!(m.set_tempo(0, f64::NAN).is_err());
        assert!(m.set_tempo(0, 0.0).is_err());
        assert!(m.set_meter(0, 0, 4).is_err());
        assert!(m.set_meter(0, 4, 3).is_err());
        assert!(!m.remove_tempo(0));
    }

    #[test]
    fn negative_positions() {
        let m = TempoMap::default();
        assert_eq!(m.bar_beat_at_tick(-TICKS_PER_QUARTER * 4), BarBeat { bar: 0, beat: 1, tick: 0 });
        assert_eq!(m.bar_beat_at_tick(-TICKS_PER_QUARTER), BarBeat { bar: 0, beat: 4, tick: 0 });
    }

    /// The segment walk the indexed conversions replaced, kept as the reference they must match.
    fn linear_tick_to_samples(m: &TempoMap, tick: i64, sr: SampleRate) -> i64 {
        let mut acc = 0.0;
        let mut seg_tick = 0i64;
        let mut bpm = m.tempos[0].bpm;
        for e in m.tempos.iter().skip(1) {
            if e.tick >= tick {
                break;
            }
            acc += (e.tick - seg_tick) as f64 * TempoMap::samples_per_tick(bpm, sr);
            seg_tick = e.tick;
            bpm = e.bpm;
        }
        to_samples(acc + (tick - seg_tick) as f64 * TempoMap::samples_per_tick(bpm, sr))
    }

    #[test]
    fn indexed_conversions_match_the_segment_walk() {
        let sr = SampleRate::HZ_48000;
        let mut m = TempoMap::default();
        for i in 1..200i64 {
            m.set_tempo(i * 487, 40.0 + ((i * 37) % 300) as f64).unwrap();
        }
        assert!(m.remove_tempo(487 * 50));
        for tick in (-1000..200 * 487 + 5000).step_by(113) {
            let s = m.tick_to_samples(tick, sr);
            assert_eq!(s, linear_tick_to_samples(&m, tick, sr), "tick {tick}");
            assert!((m.samples_to_ticks(s, sr) - tick).abs() <= 1, "tick {tick}");
        }
        let json = serde_json::to_string(&m).unwrap();
        assert!(!json.contains("elapsed"));
        let back: TempoMap = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
        assert_eq!(back.tick_to_samples(150 * 487 + 3, sr), m.tick_to_samples(150 * 487 + 3, sr));
    }

    #[test]
    fn a_file_with_wild_ticks_is_indexed_without_overflow() {
        let json = r#"{"tempos":[{"tick":0,"bpm":120.0},{"tick":-9223372036854775808,"bpm":100.0},{"tick":9223372036854775807,"bpm":90.0}],"meters":[{"tick":0,"numerator":4,"denominator":4}]}"#;
        let mut m: TempoMap = serde_json::from_str(json).unwrap();
        m.sanitize();
        assert_eq!(m.tempos().first().map(|e| e.tick), Some(0));
        assert_eq!(m.elapsed.len(), m.tempos().len());
    }

    thread_local! {
        /// How many tempo events the conversions' segment searches have compared on this thread.
        pub(super) static PROBES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn conversions_against_a_large_tempo_map_binary_search_the_segments() {
        // 200k tempo changes, then 200k conversions each way. Walking the earlier segments compares
        // about n/2 tempo events per conversion; a binary search compares about log2(n), 18 here.
        let sr = SampleRate::HZ_48000;
        let n = 200_000i64;
        let tempos = (0..n).map(|i| TempoEvent { tick: i * 10, bpm: 60.0 + (i % 7) as f64 }).collect();
        let mut m = TempoMap::from_parts(tempos, vec![MeterEvent { tick: 0, numerator: 4, denominator: 4 }]);
        m.sanitize();
        let limit = 2 * u64::from(64 - n.leading_zeros());
        // (fewest, most) tempo events compared by one conversion, ticks to samples and back.
        let (mut forward, mut back) = ((u64::MAX, 0u64), (u64::MAX, 0u64));
        let mut sum = 0i64;
        for i in 0..n {
            let tick = i * 10 + 5;
            PROBES.with(|p| p.set(0));
            let s = m.tick_to_samples(tick, sr);
            let a = PROBES.with(|p| p.replace(0));
            let t = m.samples_to_ticks(s, sr);
            let b = PROBES.with(|p| p.get());
            assert!((t - tick).abs() <= 1, "tick {tick} came back as {t}");
            forward = (forward.0.min(a), forward.1.max(a));
            back = (back.0.min(b), back.1.max(b));
            sum = sum.wrapping_add(s).wrapping_add(t);
        }
        assert!(sum != 0);
        assert!(forward.0 > 0 && back.0 > 0, "every conversion searches the segments: {forward:?} {back:?}");
        assert!(forward.1 <= limit, "tick_to_samples compared {} tempo events, more than {limit}", forward.1);
        assert!(back.1 <= limit, "samples_to_ticks compared {} tempo events, more than {limit}", back.1);
    }
}
