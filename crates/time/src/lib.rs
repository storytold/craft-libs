#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Exact media time for the Craft suite.
//!
//! All time is an integer number of [`Tick`]s at [`TICKS_PER_SECOND`] = 254 016 000 000/s. That
//! rate divides evenly into every broadcast frame duration (23.976, 24, 25, 29.97, 30, 48, 50,
//! 59.94, 60, 119.88, 120 fps) and standard audio sample rates (44.1 kHz, 48 kHz, and their
//! multiples), so edits, frame math, audio alignment, and visual effects never drift.
//!
//! Timecode (SMPTE drop/non-drop, frames, feet+frames, audio samples) is a display representation
//! of ticks. Every conversion is total: invalid, zero, or negative rates produce well-defined defaults
//! rather than division-by-zero panics.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::{Add, AddAssign, Div, Mul, Neg, Rem, Sub, SubAssign};
use std::time::Duration;

/// SoundCraft's sample-index, tempo-map, grid, and display-time API, retained verbatim for
/// session-format compatibility while sharing the broader Craft time primitives above.
pub mod soundcraft;

/// Clock ticks per second: 254 016 000 000.
pub const TICKS_PER_SECOND: i64 = 254_016_000_000;

const NANOS_PER_SECOND: u64 = 1_000_000_000;

/// A point or duration in time, in ticks.
/// Arithmetic saturates at storage limits; representable results remain exact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tick(pub i64);

impl Tick {
    pub const ZERO: Tick = Tick(0);
    pub const MAX: Tick = Tick(i64::MAX / 4);
    pub const MIN: Tick = Tick(i64::MIN / 4);

    /// Seconds to ticks, rounded to the nearest tick and clamped to [`Tick::MIN`]..=[`Tick::MAX`].
    /// Infinities clamp to the matching bound, and NaN gives [`Tick::ZERO`].
    pub fn from_seconds_f64(s: f64) -> Tick {
        let ticks = (s * TICKS_PER_SECOND as f64).round();
        if ticks.is_nan() {
            return Tick::ZERO;
        }
        Tick((ticks as i64).clamp(Tick::MIN.0, Tick::MAX.0))
    }

    pub fn seconds(self) -> f64 {
        self.0 as f64 / TICKS_PER_SECOND as f64
    }

    /// Exact conversion from a count of `units` at `per_second` (e.g. samples at 48 000).
    pub fn from_units(units: i64, per_second: i64) -> Tick {
        Tick(clamp_i64((units as i128 * TICKS_PER_SECOND as i128).checked_div(per_second as i128).unwrap_or(0)))
    }

    /// Floor conversion to a count of units at `per_second`.
    pub fn to_units_floor(self, per_second: i64) -> i64 {
        clamp_i64((self.0 as i128 * per_second as i128).div_euclid(TICKS_PER_SECOND as i128))
    }

    /// Conversion from a rational timestamp `pts * num / den` seconds (container timebases).
    pub fn from_rational(pts: i64, num: i64, den: i64) -> Tick {
        if den == 0 {
            return Tick::ZERO;
        }
        let Some(t) = (pts as i128 * num as i128).checked_mul(TICKS_PER_SECOND as i128) else {
            return Tick(if (pts < 0) ^ (num < 0) ^ (den < 0) { i64::MIN } else { i64::MAX });
        };
        Tick(clamp_i64(t.div_euclid(den as i128)))
    }

    /// Inverse of [`Tick::from_rational`], floored to the timebase.
    pub fn to_rational_floor(self, num: i64, den: i64) -> i64 {
        clamp_i64((self.0 as i128 * den as i128).checked_div_euclid(num as i128 * TICKS_PER_SECOND as i128).unwrap_or(0))
    }

    /// Inverse of [`Tick::from_rational`], rounded to the nearest timebase unit (halves up).
    pub fn to_rational_round(self, num: i64, den: i64) -> i64 {
        let n = self.0 as i128 * den as i128;
        let unit = num as i128 * TICKS_PER_SECOND as i128;
        let (n, unit) = if unit < 0 { (-n, -unit) } else { (n, unit) };
        let (Some(q), Some(r)) = (n.checked_div_euclid(unit), n.checked_rem_euclid(unit)) else { return 0 };
        clamp_i64(if r * 2 >= unit { q + 1 } else { q })
    }

    /// A [`Duration`] as ticks, floored to the tick and saturating at `i64::MAX` ticks.
    pub fn from_duration(d: Duration) -> Tick {
        let secs = i128::from(d.as_secs()) * i128::from(TICKS_PER_SECOND);
        let subsec = i128::from(d.subsec_nanos()) * i128::from(TICKS_PER_SECOND) / i128::from(NANOS_PER_SECOND);
        Tick(clamp_i64(secs + subsec))
    }

    /// Ticks as a [`Duration`], rounded to the nearest nanosecond (halves up), or `None` for a
    /// negative tick. `Tick::from_duration(d).to_duration()` returns `d` for every `d` up to
    /// `i64::MAX` ticks (about 420 days).
    pub fn to_duration(self) -> Option<Duration> {
        let ticks = u128::try_from(self.0).ok()?;
        let tps = u128::from(TICKS_PER_SECOND.unsigned_abs());
        let nanos = (ticks * u128::from(NANOS_PER_SECOND) + tps / 2) / tps;
        Some(Duration::from_nanos(u64::try_from(nanos).ok()?))
    }

    pub fn abs(self) -> Tick {
        Tick(self.0.saturating_abs())
    }

    pub fn signum(self) -> i64 {
        self.0.signum()
    }

    pub fn min(self, o: Tick) -> Tick {
        Tick(self.0.min(o.0))
    }

    pub fn max(self, o: Tick) -> Tick {
        Tick(self.0.max(o.0))
    }

    pub fn clamp(self, lo: Tick, hi: Tick) -> Tick {
        Tick(self.0.max(lo.0).min(hi.0))
    }

    /// Scale by a rational factor (`num/den`), flooring.
    pub fn mul_ratio(self, num: i64, den: i64) -> Tick {
        Tick(clamp_i64((self.0 as i128 * num as i128).checked_div_euclid(den as i128).unwrap_or(0)))
    }

    /// Divide by a rational factor (`num/den`), flooring.
    pub fn div_ratio(self, num: i64, den: i64) -> Tick {
        self.mul_ratio(den, num)
    }

    /// Checked addition. Returns `None` if overflow occurred.
    pub fn checked_add(self, rhs: Tick) -> Option<Tick> {
        self.0.checked_add(rhs.0).map(Tick)
    }

    /// Checked subtraction. Returns `None` if overflow occurred.
    pub fn checked_sub(self, rhs: Tick) -> Option<Tick> {
        self.0.checked_sub(rhs.0).map(Tick)
    }

    /// Checked multiplication. Returns `None` if overflow occurred.
    pub fn checked_mul(self, rhs: i64) -> Option<Tick> {
        self.0.checked_mul(rhs).map(Tick)
    }

    /// Checked division. Returns `None` if `rhs == 0` or if overflow occurred (`Tick(i64::MIN) / -1`).
    pub fn checked_div(self, rhs: i64) -> Option<Tick> {
        self.0.checked_div(rhs).map(Tick)
    }

    /// Checked remainder. Returns `None` if `rhs.0 == 0` or if overflow occurred (`Tick(i64::MIN) % Tick(-1)`).
    pub fn checked_rem(self, rhs: Tick) -> Option<Tick> {
        self.0.checked_rem(rhs.0).map(Tick)
    }

    /// Saturating addition.
    pub fn saturating_add(self, rhs: Tick) -> Tick {
        Tick(self.0.saturating_add(rhs.0))
    }

    /// Saturating subtraction.
    pub fn saturating_sub(self, rhs: Tick) -> Tick {
        Tick(self.0.saturating_sub(rhs.0))
    }

    /// Saturating multiplication.
    pub fn saturating_mul(self, rhs: i64) -> Tick {
        Tick(self.0.saturating_mul(rhs))
    }

    /// Saturating division. Returns `None` if `rhs == 0`, and saturates on overflow (`Tick(i64::MIN) / -1 -> Tick(i64::MAX)`).
    pub fn saturating_div(self, rhs: i64) -> Option<Tick> {
        if rhs == 0 { None } else { Some(Tick(self.0.saturating_div(rhs))) }
    }
}

impl Add for Tick {
    type Output = Tick;
    fn add(self, o: Tick) -> Tick {
        Tick(self.0.saturating_add(o.0))
    }
}

impl Sub for Tick {
    type Output = Tick;
    fn sub(self, o: Tick) -> Tick {
        Tick(self.0.saturating_sub(o.0))
    }
}

impl Neg for Tick {
    type Output = Tick;
    fn neg(self) -> Tick {
        Tick(self.0.saturating_neg())
    }
}

impl AddAssign for Tick {
    fn add_assign(&mut self, o: Tick) {
        self.0 = self.0.saturating_add(o.0);
    }
}

impl SubAssign for Tick {
    fn sub_assign(&mut self, o: Tick) {
        self.0 = self.0.saturating_sub(o.0);
    }
}

impl Mul<i64> for Tick {
    type Output = Tick;
    fn mul(self, rhs: i64) -> Tick {
        Tick(self.0.saturating_mul(rhs))
    }
}

impl Div<i64> for Tick {
    type Output = Tick;
    fn div(self, rhs: i64) -> Tick {
        // Operator division policy: Div saturates on overflow (e.g. Tick(i64::MIN) / -1 -> Tick(i64::MAX))
        // using self.0.saturating_div(rhs) to preserve monotonicity across the full range.
        // Division by zero yields Tick::ZERO. For fallible division that detects zero divisors,
        // use Tick::checked_div().
        if rhs == 0 { Tick::ZERO } else { Tick(self.0.saturating_div(rhs)) }
    }
}

impl Rem<Tick> for Tick {
    type Output = Tick;
    fn rem(self, rhs: Tick) -> Tick {
        // Operator remainder policy: Rem produces exact remainder where defined,
        // and Tick::ZERO for zero divisor or Tick(i64::MIN) % Tick(-1) (which is mathematically 0).
        // For fallible remainder, use Tick::checked_rem().
        if rhs.0 == 0 || (self.0 == i64::MIN && rhs.0 == -1) { Tick::ZERO } else { Tick(self.0 % rhs.0) }
    }
}

impl fmt::Display for Tick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ticks", self.0)
    }
}

/// A half-open time range `[start, start + duration)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TimeRange {
    pub start: Tick,
    pub duration: Tick,
}

impl TimeRange {
    pub fn new(start: Tick, duration: Tick) -> Self {
        Self { start, duration }
    }

    pub fn from_bounds(start: Tick, end: Tick) -> Self {
        Self { start, duration: end - start }
    }

    pub fn end(&self) -> Tick {
        self.start + self.duration
    }

    pub fn contains(&self, t: Tick) -> bool {
        t >= self.start && t < self.end()
    }

    pub fn overlaps(&self, o: &TimeRange) -> bool {
        !self.is_empty() && !o.is_empty() && self.start < o.end() && o.start < self.end()
    }

    pub fn intersect(&self, o: &TimeRange) -> Option<TimeRange> {
        let s = self.start.max(o.start);
        let e = self.end().min(o.end());
        (e > s).then(|| TimeRange::from_bounds(s, e))
    }

    pub fn is_empty(&self) -> bool {
        self.duration.0 <= 0
    }
}

/// A frame rate as an exact rational (`num / den` frames per second).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FrameRate {
    pub num: i64,
    pub den: i64,
}

impl Default for FrameRate {
    fn default() -> Self {
        FrameRate::FPS_23_976
    }
}

impl FrameRate {
    pub const FPS_23_976: FrameRate = FrameRate { num: 24000, den: 1001 };
    pub const FPS_24: FrameRate = FrameRate { num: 24, den: 1 };
    pub const FPS_25: FrameRate = FrameRate { num: 25, den: 1 };
    pub const FPS_29_97: FrameRate = FrameRate { num: 30000, den: 1001 };
    pub const FPS_30: FrameRate = FrameRate { num: 30, den: 1 };
    pub const FPS_48: FrameRate = FrameRate { num: 48, den: 1 };
    pub const FPS_50: FrameRate = FrameRate { num: 50, den: 1 };
    pub const FPS_59_94: FrameRate = FrameRate { num: 60000, den: 1001 };
    pub const FPS_60: FrameRate = FrameRate { num: 60, den: 1 };
    pub const FPS_119_88: FrameRate = FrameRate { num: 120000, den: 1001 };
    pub const FPS_120: FrameRate = FrameRate { num: 120, den: 1 };

    /// Standard broadcast and cinematic rates.
    pub const COMMON: [FrameRate; 11] = [
        Self::FPS_23_976,
        Self::FPS_24,
        Self::FPS_25,
        Self::FPS_29_97,
        Self::FPS_30,
        Self::FPS_48,
        Self::FPS_50,
        Self::FPS_59_94,
        Self::FPS_60,
        Self::FPS_119_88,
        Self::FPS_120,
    ];

    pub fn new(num: i64, den: i64) -> Self {
        let g = i128::from(gcd(num.unsigned_abs(), den.unsigned_abs()).max(1));
        FrameRate { num: (i128::from(num) / g) as i64, den: (i128::from(den) / g) as i64 }
    }

    /// Closest standard rate for a floating-point frame rate.
    pub fn from_f64(fps: f64) -> Self {
        for r in Self::COMMON {
            if (r.as_f64() - fps).abs() < 0.005 {
                return r;
            }
        }
        FrameRate::new((fps * 1000.0).round() as i64, 1000)
    }

    /// Closest standard rate when `fps` is within `tolerance` of it, otherwise the nearest
    /// 1/1000 rate. This retains the timeline API's coarse-timebase compatibility behavior.
    pub fn from_f64_within(fps: f64, tolerance: f64) -> Self {
        let mut best: Option<(f64, FrameRate)> = None;
        for rate in Self::COMMON {
            let off = (rate.as_f64() - fps).abs();
            if off <= tolerance * rate.as_f64() && best.is_none_or(|(closest, _)| off < closest) {
                best = Some((off, rate));
            }
        }
        best.map_or_else(|| Self::from_f64(fps), |(_, rate)| rate)
    }

    /// Returns this frame rate if positive, or the default rate ([`FrameRate::FPS_23_976`]).
    ///
    /// ### Application Compatibility Note
    /// For non-positive or zero rates (e.g. `{0, 0}`), `craft-time` falls back to
    /// [`FrameRate::FPS_23_976`] (timecode base 24), providing a standard broadcast default.
    /// In contrast, EffectCraft falls back to timecode base 1.
    pub fn sane(self) -> FrameRate {
        if self.num > 0 && self.den > 0 { self } else { FrameRate::default() }
    }

    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// Exact duration of one frame (floored for exotic rates).
    pub fn frame_duration(self) -> Tick {
        let r = self.sane();
        Tick(clamp_i64((TICKS_PER_SECOND as i128 * r.den as i128) / r.num as i128))
    }

    /// Index of the frame containing `t` (floor).
    pub fn frame_at(self, t: Tick) -> i64 {
        clamp_i64(frame_index(self.sane(), t))
    }

    /// Frames from `start` to `end`, counted between their frame indices.
    pub fn frames_between(self, start: Tick, end: Tick) -> i64 {
        self.frame_at(end).saturating_sub(self.frame_at(start))
    }

    /// Start tick of frame `f` (ceiling division).
    pub fn tick_of(self, f: i64) -> Tick {
        Tick(clamp_i64(frame_boundary(self.sane(), i128::from(f))))
    }

    /// Snap `t` down to a frame boundary.
    pub fn snap(self, t: Tick) -> Tick {
        let r = self.sane();
        Tick(clamp_i64(frame_boundary(r, frame_index(r, t))))
    }

    /// Snap `t` to the nearest frame boundary.
    pub fn snap_nearest(self, t: Tick) -> Tick {
        let r = self.sane();
        let f = frame_index(r, t);
        let a = frame_boundary(r, f);
        let b = frame_boundary(r, f.saturating_add(1));
        let t = i128::from(t.0);
        Tick(clamp_i64(if t - a <= b - t { a } else { b }))
    }

    /// Timecode base (nominal frames per second): 30 for 29.97, 24 for 23.976.
    pub fn timecode_base(self) -> i64 {
        let r = self.sane();
        (r.num / r.den).saturating_add(i64::from(r.num % r.den != 0)).max(1)
    }

    pub fn is_ntsc(self) -> bool {
        self.den == 1001
    }

    pub fn supports_drop_frame(self) -> bool {
        self.is_ntsc() && self.timecode_base() % 30 == 0
    }

    pub fn label(self) -> String {
        if self.den == 1 {
            format!("{}", self.num)
        } else {
            let v = self.as_f64();
            let s = format!("{v:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    }
}

impl fmt::Display for FrameRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} fps", self.label())
    }
}

fn clamp_i64(value: i128) -> i64 {
    value.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

fn frame_index(rate: FrameRate, t: Tick) -> i128 {
    (i128::from(t.0) * i128::from(rate.num)).div_euclid(i128::from(TICKS_PER_SECOND) * i128::from(rate.den))
}

fn frame_boundary(rate: FrameRate, frame: i128) -> i128 {
    let Some(n) = frame.checked_mul(i128::from(TICKS_PER_SECOND)).and_then(|n| n.checked_mul(i128::from(rate.den))) else {
        return if frame < 0 { i128::MIN } else { i128::MAX };
    };
    let d = i128::from(rate.num);
    n.div_euclid(d) + i128::from(n.rem_euclid(d) != 0)
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// How time is formatted for display.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimeDisplay {
    #[default]
    Timecode,
    Frames,
    Feet16,
    Feet35,
    AudioSamples,
    Seconds,
}

impl TimeDisplay {
    pub const ALL: [TimeDisplay; 6] =
        [TimeDisplay::Timecode, TimeDisplay::Feet35, TimeDisplay::Feet16, TimeDisplay::Frames, TimeDisplay::AudioSamples, TimeDisplay::Seconds];

    /// The video display formats (Sequence Settings ▸ Display Format, the burn-in's Time Format).
    pub const VIDEO: [TimeDisplay; 4] = [TimeDisplay::Timecode, TimeDisplay::Feet35, TimeDisplay::Feet16, TimeDisplay::Frames];

    pub fn label(self) -> &'static str {
        match self {
            TimeDisplay::Timecode => "Timecode",
            TimeDisplay::Frames => "Frames",
            TimeDisplay::Feet16 => "Feet + Frames 16mm",
            TimeDisplay::Feet35 => "Feet + Frames 35mm",
            TimeDisplay::AudioSamples => "Audio Samples",
            TimeDisplay::Seconds => "Seconds",
        }
    }

    /// Stable id used by commands and the UI.
    pub fn id(self) -> &'static str {
        match self {
            TimeDisplay::Timecode => "timecode",
            TimeDisplay::Frames => "frames",
            TimeDisplay::Feet16 => "feet16",
            TimeDisplay::Feet35 => "feet35",
            TimeDisplay::AudioSamples => "samples",
            TimeDisplay::Seconds => "seconds",
        }
    }

    /// The display with this [`id`](Self::id), ignoring case.
    pub fn from_id(id: &str) -> Option<TimeDisplay> {
        TimeDisplay::ALL.into_iter().find(|display| display.id().eq_ignore_ascii_case(id))
    }

    /// Frames per foot for the Feet + Frames displays.
    pub fn frames_per_foot(self) -> Option<i64> {
        match self {
            TimeDisplay::Feet35 => Some(16),
            TimeDisplay::Feet16 => Some(40),
            _ => None,
        }
    }
}

fn df_params(rate: FrameRate) -> (i64, i64) {
    let base = rate.timecode_base();
    (base / 15, base)
}

/// Convert a frame count to SMPTE fields `(negative, h, m, s, f)`.
pub fn frames_to_fields(frame: i64, rate: FrameRate, drop_frame: bool) -> (bool, i64, i64, i64, i64) {
    let neg = frame < 0;
    let mut n = i128::from(frame).abs();
    let (drop, base) = df_params(rate);
    let (drop, base) = (i128::from(drop), i128::from(base));
    if drop_frame && rate.supports_drop_frame() {
        let per_min = base * 60 - drop;
        let per_10 = per_min * 10 + drop;
        let d = n / per_10;
        let m = n % per_10;
        n = n.saturating_add(drop * 9 * d);
        if m > drop {
            n = n.saturating_add(drop * ((m - drop) / per_min));
        }
    }
    let f = n % base;
    let s = (n / base) % 60;
    let mi = (n / (base * 60)) % 60;
    let h = n / (base * 3600);
    (neg, clamp_i64(h), clamp_i64(mi), clamp_i64(s), clamp_i64(f))
}

/// Convert SMPTE fields back to a frame count.
pub fn fields_to_frames(h: i64, m: i64, s: i64, f: i64, rate: FrameRate, drop_frame: bool) -> i64 {
    let (drop, base) = df_params(rate);
    let seconds = i128::from(h) * 3600 + i128::from(m) * 60 + i128::from(s);
    let mut n = seconds.saturating_mul(i128::from(base)).saturating_add(i128::from(f));
    if drop_frame && rate.supports_drop_frame() {
        let total_min = i128::from(h) * 60 + i128::from(m);
        n = n.saturating_sub(i128::from(drop) * (total_min - total_min / 10));
    }
    clamp_i64(n)
}

/// Format a frame count as SMPTE timecode (`HH:MM:SS:FF`, or `HH;MM;SS;FF` for drop-frame).
pub fn format_timecode_frames(frame: i64, rate: FrameRate, drop_frame: bool) -> String {
    let df = drop_frame && rate.supports_drop_frame();
    let (neg, h, m, s, f) = frames_to_fields(frame, rate, df);
    let sep = if df { ';' } else { ':' };
    let fw = if rate.timecode_base() >= 100 { 3 } else { 2 };
    format!("{}{h:02}{sep}{m:02}{sep}{s:02}{sep}{f:0fw$}", if neg { "-" } else { "" })
}

/// Format a frame count the way After Effects / EffectCraft displays the current time: hours not zero-padded
/// (`0:00:02:15`, or `0;00;02;15` for drop-frame).
pub fn format_timecode_ae(frame: i64, rate: FrameRate, drop_frame: bool) -> String {
    let df = drop_frame && rate.supports_drop_frame();
    let (neg, h, m, s, f) = frames_to_fields(frame, rate, df);
    let sep = if df { ';' } else { ':' };
    let fw = if rate.timecode_base() >= 100 { 3 } else { 2 };
    format!("{}{h}{sep}{m:02}{sep}{s:02}{sep}{f:0fw$}", if neg { "-" } else { "" })
}

/// Format a tick according to a display mode.
///
/// [`TimeDisplay::AudioSamples`] pads the sample field to the digit count of `sample_rate - 1`, with at least five
/// digits, so every position at one sample rate has the same width (`00:00:01:000000` at 192 kHz).
pub fn format_time(t: Tick, rate: FrameRate, drop_frame: bool, display: TimeDisplay, sample_rate: i64) -> String {
    let frame = rate.frame_at(t);
    match display {
        TimeDisplay::Timecode => format_timecode_frames(frame, rate, drop_frame),
        TimeDisplay::Frames => format!("{frame}"),
        TimeDisplay::Feet35 | TimeDisplay::Feet16 => format_feet_frames(frame, display.frames_per_foot().unwrap_or(16)),
        TimeDisplay::AudioSamples => {
            let neg = t.0 < 0;
            let abs_ticks = t.0.unsigned_abs();
            let total_secs = abs_ticks / (TICKS_PER_SECOND as u64);
            let rem_ticks = abs_ticks % (TICKS_PER_SECOND as u64);
            let rem_samples = Tick(rem_ticks as i64).to_units_floor(sample_rate.max(0));
            let h = total_secs / 3600;
            let m = (total_secs / 60) % 60;
            let s = total_secs % 60;
            let width = sample_field_width(sample_rate);
            format!("{}{:02}:{:02}:{:02}:{:0width$}", if neg { "-" } else { "" }, h, m, s, rem_samples)
        }
        TimeDisplay::Seconds => {
            let seconds = format!("{:.3}", t.seconds());
            if seconds == "-0.000" { "0.000".into() } else { seconds }
        }
    }
}

/// Digits in the sample field of [`TimeDisplay::AudioSamples`]: the digit count of `sample_rate - 1`, at least five.
fn sample_field_width(sample_rate: i64) -> usize {
    sample_rate.saturating_sub(1).checked_ilog10().map_or(1, |d| d as usize + 1).max(5)
}

/// Format a frame count as Feet + Frames (film footage counting).
pub fn format_feet_frames(frame: i64, per_foot: i64) -> String {
    let per_foot = per_foot.max(1);
    let sign = if frame < 0 { "-" } else { "" };
    let frames = frame.unsigned_abs();
    let per_foot = per_foot as u64;
    let width = if per_foot > 100 { 3 } else { 2 };
    format!("{sign}{:04}+{:0width$}", frames / per_foot, frames % per_foot)
}

/// Part of a second that [`format_clock`] prints after the seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ClockFraction {
    /// No fraction (`0:01:05`).
    #[default]
    None,
    /// One digit (`0:01:05.2`).
    Tenths,
    /// Two digits (`0:01:05.25`).
    Hundredths,
    /// Three digits (`0:01:05.250`).
    Milliseconds,
}

impl ClockFraction {
    /// Number of digits printed after the seconds.
    pub fn digits(self) -> u32 {
        match self {
            ClockFraction::None => 0,
            ClockFraction::Tenths => 1,
            ClockFraction::Hundredths => 2,
            ClockFraction::Milliseconds => 3,
        }
    }
}

/// Layout of an elapsed-time clock from [`format_clock`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClockStyle {
    /// Pad the hours to two digits (`00:01:05`) instead of printing them unpadded (`0:01:05`).
    pub pad_hours: bool,
    /// Part of a second printed after the seconds.
    pub fraction: ClockFraction,
}

/// Format a tick as an elapsed-time clock, `H:MM:SS` with an optional fraction of a second, for
/// recording timers and other readouts that count time rather than frames or samples.
///
/// The value is truncated toward zero at the last printed digit, so a second shows only once it
/// has fully passed. Hours do not wrap. A negative value starts with `-`, except a value that
/// truncates to zero, which prints without a sign.
pub fn format_clock(t: Tick, style: ClockStyle) -> String {
    let digits = style.fraction.digits();
    let per_second = TICKS_PER_SECOND as u64;
    let abs_ticks = t.0.unsigned_abs();
    let total_secs = abs_ticks / per_second;
    let fraction = (abs_ticks % per_second) * 10u64.pow(digits) / per_second;
    let sign = if t.0 < 0 && (total_secs > 0 || fraction > 0) { "-" } else { "" };
    let (h, m, s) = (total_secs / 3600, (total_secs / 60) % 60, total_secs % 60);
    let hw = if style.pad_hours { 2 } else { 1 };
    if digits == 0 {
        format!("{sign}{h:0hw$}:{m:02}:{s:02}")
    } else {
        let fw = digits as usize;
        format!("{sign}{h:0hw$}:{m:02}:{s:02}.{fraction:0fw$}")
    }
}

/// Error from timecode parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ParseError {}

/// Parse user-typed timecode into a frame count.
///
/// Supports standard formats (`HH:MM:SS:FF`, `HH;MM;SS;FF`), short entry (`1000` -> `00:00:10:00`),
/// and relative offsets (`+15`, `-1.00`).
///
/// ### Application Compatibility Note
/// For oversized timecodes whose frame calculations exceed 64-bit limits, `craft-time`
/// saturates to `i64::MAX` (or `i64::MIN`) to keep calculations total without errors.
/// In contrast, EffectCraft returns `Err(ParseError("timecode too large"))`.
pub fn parse_timecode(input: &str, rate: FrameRate, drop_frame: bool, current: i64) -> Result<i64, ParseError> {
    parse_timecode_with_negative_policy(input, rate, drop_frame, current, true)
}

/// Parse timecode with the relative-negative policy used by the historical timeline API.
/// A leading minus offsets from `current`, including a complete four-field timecode.
pub fn parse_timecode_relative(input: &str, rate: FrameRate, drop_frame: bool, current: i64) -> Result<i64, ParseError> {
    parse_timecode_with_negative_policy(input, rate, drop_frame, current, false)
}

fn parse_timecode_with_negative_policy(
    input: &str,
    rate: FrameRate,
    drop_frame: bool,
    current: i64,
    full_negative_is_absolute: bool,
) -> Result<i64, ParseError> {
    let s = input.trim();
    if s.is_empty() {
        return Err(ParseError("empty timecode".into()));
    }
    if s.len() > 80 {
        return Err(ParseError("timecode is too long".into()));
    }
    let (sign_char, body) = match s.as_bytes()[0] {
        b'+' => (Some('+'), &s[1..]),
        b'-' => (Some('-'), &s[1..]),
        _ => (None, s),
    };
    // Four fields is the complete timecode grammar. Check limits before allocating split vectors.
    let separators = body.bytes().filter(|b| matches!(b, b':' | b';' | b'.' | b',')).count();
    if separators > 3 {
        return Err(ParseError("too many timecode fields".into()));
    }
    if separators == 0 && body.len() > if sign_char.is_some() { 19 } else { 8 } {
        return Err(ParseError("timecode is too long".into()));
    }
    let parts: Vec<&str> = body.split([':', ';', '.', ',']).collect();
    let nums: Vec<i64> = if parts.len() == 1 {
        let digits = parts[0];
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ParseError(format!("not a timecode: `{input}`")));
        }
        if sign_char.is_some() {
            vec![digits.parse().map_err(|_| ParseError("number too large".into()))?]
        } else {
            let mut v = Vec::new();
            let b = digits.as_bytes();
            let mut end = b.len();
            while end > 0 {
                let start = end.saturating_sub(2);
                v.push(digits[start..end].parse::<i64>().unwrap_or(0));
                end = start;
            }
            v.reverse();
            v
        }
    } else {
        parts
            .iter()
            .map(|p| {
                if p.is_empty() {
                    Ok(0)
                } else {
                    if !p.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(ParseError(format!("bad field `{p}`")));
                    }
                    p.parse::<i64>().map_err(|_| ParseError(format!("bad field `{p}`")))
                }
            })
            .collect::<Result<_, _>>()?
    };
    if nums.len() > 4 {
        return Err(ParseError("too many timecode fields".into()));
    }
    let mut f4 = [0i64; 4];
    let off = 4 - nums.len();
    f4[off..].copy_from_slice(&nums);
    let [h, m, sec, fr] = f4;
    // A drop-frame count skips the first frames of every minute but each tenth, so those labels name no frame. The
    // raw fields decide, before any carry, so an overflowing entry such as `01;75;00;02` still counts forward.
    // A label typed with fewer fields (`01;00;00`) or as digits alone (`010000`) names the same frame; only a signed
    // bare count (`+1800`) is frames, not a label.
    let label = !(nums.len() == 1 && sign_char.is_some());
    if drop_frame && rate.supports_drop_frame() && label && m % 10 != 0 && sec == 0 && fr < df_params(rate).0 {
        return Err(ParseError("not a drop-frame timecode".into()));
    }
    let base = rate.timecode_base();
    let frames = if nums.len() == 1 && sign_char.is_some() {
        fr
    } else if drop_frame && rate.supports_drop_frame() {
        let (sec, fr) = (sec.saturating_add(fr / base), fr % base);
        let (m, sec) = (m.saturating_add(sec / 60), sec % 60);
        let (h, m) = (h.saturating_add(m / 60), m % 60);
        fields_to_frames(h, m, sec, fr, rate, true)
    } else {
        h.saturating_mul(3600).saturating_add(m.saturating_mul(60)).saturating_add(sec).saturating_mul(base).saturating_add(fr)
    };

    match sign_char {
        Some('+') => Ok(current.saturating_add(frames)),
        Some('-') if full_negative_is_absolute && nums.len() == 4 => Ok(-frames),
        Some('-') => {
            // A full 4-field timecode with leading '-' represents an absolute negative timecode (e.g. preroll).
            // The timeline compatibility path treats every leading minus as an offset instead.
            Ok(current.saturating_sub(frames))
        }
        None | Some(_) => Ok(frames),
    }
}

/// Parse a Feet + Frames field into a frame count.
pub fn parse_feet_frames(input: &str, per_foot: i64, current: i64) -> Result<i64, ParseError> {
    let s = input.trim();
    let bad = || ParseError(format!("not feet+frames: `{input}`"));
    // Wide: at one frame per foot, i64::MIN's label has its magnitude in
    // the feet field, and that magnitude has no i64 form.
    let num = |t: &str| -> Result<i128, ParseError> {
        let t = t.trim();
        if t.is_empty() {
            return Ok(0);
        }
        if !t.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        t.parse::<i128>().map_err(|_| ParseError("number too large".into()))
    };
    if s.is_empty() {
        return Err(ParseError("empty feet+frames".into()));
    }
    let (sign, body) = match s.as_bytes()[0] {
        b'-' => (-1, &s[1..]),
        b'+' => (1, &s[1..]),
        _ => (0, s),
    };
    match body.rfind('+') {
        Some(i) => {
            let (feet, frames) = (num(&body[..i])?, num(&body[i + 1..])?);
            // Checked, so a field near i128::MAX errors instead of
            // overflowing; anything past the i64 range is still
            // "number too large".
            let v = feet
                .checked_mul(i128::from(per_foot.max(1)))
                .and_then(|v| v.checked_add(frames))
                .ok_or_else(|| ParseError("number too large".into()))?;
            i64::try_from(if sign < 0 { -v } else { v }).map_err(|_| ParseError("number too large".into()))
        }
        None => {
            // A bare count keeps its old i64 field range.
            let v = i64::try_from(num(body)?).map_err(|_| ParseError("number too large".into()))?;
            Ok(match sign {
                0 => v,
                -1 => current.saturating_sub(v),
                _ => current.saturating_add(v),
            })
        }
    }
}

/// Parse text using a [`TimeDisplay`] representation.
pub fn parse_time_display(input: &str, rate: FrameRate, drop_frame: bool, display: TimeDisplay, current: i64) -> Result<i64, ParseError> {
    parse_time_display_with_negative_policy(input, rate, drop_frame, display, current, true)
}

/// Parse text using a [`TimeDisplay`] representation and the historical timeline relative-minus rule.
pub fn parse_time_display_relative(input: &str, rate: FrameRate, drop_frame: bool, display: TimeDisplay, current: i64) -> Result<i64, ParseError> {
    parse_time_display_with_negative_policy(input, rate, drop_frame, display, current, false)
}

fn parse_time_display_with_negative_policy(
    input: &str,
    rate: FrameRate,
    drop_frame: bool,
    display: TimeDisplay,
    current: i64,
    full_negative_is_absolute: bool,
) -> Result<i64, ParseError> {
    let per_foot = match display {
        TimeDisplay::Frames => 1,
        TimeDisplay::Feet35 | TimeDisplay::Feet16 => display.frames_per_foot().unwrap_or(16),
        _ => {
            return if full_negative_is_absolute {
                parse_timecode(input, rate, drop_frame, current)
            } else {
                parse_timecode_relative(input, rate, drop_frame, current)
            };
        }
    };
    let text = input.trim();
    if text.is_empty() {
        return Err(ParseError("empty time".into()));
    }
    let (relative, body) = match text.as_bytes()[0] {
        b'+' => (Some(1), &text[1..]),
        b'-' => (Some(-1), &text[1..]),
        _ => (None, text),
    };
    let field = |part: &str| -> Result<i64, ParseError> {
        if part.is_empty() {
            Ok(0)
        } else if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            Err(ParseError(format!("not a time: `{input}`")))
        } else {
            part.parse::<i64>().map_err(|_| ParseError("number too large".into()))
        }
    };
    let parts: Vec<&str> = body.split(['+', ':', ';', '.', ',']).collect();
    // i64::MIN's magnitude has no i64 form, so keep it wide: the absolute
    // negative label below then reaches i64::MIN instead of saturating one
    // frame short. The other branches keep the saturating i64 arithmetic.
    let magnitude: i128 = match parts.as_slice() {
        [number] => i128::from(field(number)?),
        [feet, frames] if per_foot > 1 => i128::from(field(feet)?) * i128::from(per_foot) + i128::from(field(frames)?),
        _ => return Err(ParseError(format!("not a time: `{input}`"))),
    };
    let frames = i64::try_from(magnitude).unwrap_or(i64::MAX);
    Ok(match relative {
        // A two-field feet label with a leading - is the absolute negative label
        // format_feet_frames prints, as a full timecode is; a bare signed count, and
        // the relative parser, stay offsets from the current frame.
        Some(-1) if full_negative_is_absolute && parts.len() == 2 => i64::try_from(-magnitude).unwrap_or(i64::MIN),
        Some(sign) => current.saturating_add(frames.saturating_mul(sign)),
        None => frames,
    })
}

/// Common audio sample rates offered in sequence settings.
pub const SAMPLE_RATES: [i64; 6] = [32_000, 44_100, 48_000, 88_200, 96_000, 192_000];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tick_conversions() {
        assert_eq!(Tick::from_seconds_f64(1.0).0, TICKS_PER_SECOND);
        assert_eq!(Tick::from_units(48000, 48000).0, TICKS_PER_SECOND);
        assert_eq!(Tick(TICKS_PER_SECOND).to_units_floor(48000), 48000);
        assert_eq!(Tick::from_rational(1, 1, 1).0, TICKS_PER_SECOND);
        assert_eq!(Tick(TICKS_PER_SECOND).to_rational_floor(1, 1), 1);
        assert_eq!(Tick(TICKS_PER_SECOND).to_rational_round(1, 1), 1);
    }

    #[test]
    fn seconds_outside_the_tick_range_clamp_to_its_bounds() {
        let beyond = Tick::MAX.seconds() * 2.0;
        assert_eq!(Tick::from_seconds_f64(beyond), Tick::MAX);
        assert_eq!(Tick::from_seconds_f64(-beyond), Tick::MIN);
        assert_eq!(Tick::from_seconds_f64(f64::INFINITY), Tick::MAX);
        assert_eq!(Tick::from_seconds_f64(f64::NEG_INFINITY), Tick::MIN);
        assert!(Tick::from_seconds_f64(Tick::MAX.seconds()) <= Tick::MAX);
        assert!(Tick::from_seconds_f64(Tick::MIN.seconds()) >= Tick::MIN);
        assert_eq!(Tick::from_seconds_f64(f64::NAN), Tick::ZERO);
    }

    #[test]
    fn durations_round_trip_through_ticks() {
        for nanos in [0, 1, 2, 3, 499, 500_000_001, 33_366_667, 1_000_000_000, 86_399_999_999_999] {
            let d = Duration::from_nanos(nanos);
            assert_eq!(Tick::from_duration(d).to_duration(), Some(d), "{nanos} ns");
        }
        let near_limit = Duration::from_secs(400 * 86_400) + Duration::from_nanos(999_999_999);
        assert_eq!(Tick::from_duration(near_limit).to_duration(), Some(near_limit));
    }

    #[test]
    fn durations_floor_and_saturate() {
        assert!(Tick::from_duration(Duration::from_nanos(1)) < Tick(TICKS_PER_SECOND / 1_000_000_000 + 1));
        assert!(Tick::from_duration(Duration::from_nanos(1)) > Tick::ZERO);
        assert_eq!(Tick::from_duration(Duration::MAX), Tick(i64::MAX));
        assert!(Tick(i64::MAX).to_duration().is_some_and(|d| d > Duration::from_secs(400 * 86_400)));
        assert_eq!(Tick(-1).to_duration(), None);
        assert_eq!(Tick(i64::MIN).to_duration(), None);
        // Half a nanosecond is 127.008 ticks.
        assert_eq!(Tick(128).to_duration(), Some(Duration::from_nanos(1)));
        assert_eq!(Tick(127).to_duration(), Some(Duration::ZERO));
    }

    #[test]
    fn test_hostile_rates_never_panic() {
        let zero = FrameRate { num: 0, den: 0 };
        for r in [zero, FrameRate { num: 0, den: 1 }, FrameRate { num: 25, den: 0 }, FrameRate { num: -30, den: 1 }] {
            assert_eq!(r.tick_of(10), FrameRate::default().tick_of(10));
            assert_eq!(r.frame_at(Tick(TICKS_PER_SECOND)), FrameRate::default().frame_at(Tick(TICKS_PER_SECOND)));
            assert!(r.frame_duration() > Tick::ZERO);
            assert!(r.timecode_base() >= 1);
            let _ = r.snap_nearest(Tick(12345));
            let _ = format_time(Tick(TICKS_PER_SECOND), r, true, TimeDisplay::Timecode, 48_000);
        }
    }

    #[test]
    fn timecode_parser_rejects_oversized_inputs_before_field_collection() {
        let too_many_fields = ":".repeat(100_000);
        assert!(parse_timecode(&too_many_fields, FrameRate::FPS_30, false, 0).is_err());
        let compact = "1".repeat(9);
        assert!(parse_timecode(&compact, FrameRate::FPS_30, false, 0).is_err());
        assert!(parse_timecode_relative("+12345678901234567890", FrameRate::FPS_30, false, 0).is_err());
    }

    #[test]
    fn test_broadcast_frame_rates() {
        for r in FrameRate::COMMON {
            assert_eq!(r.frame_at(r.tick_of(100)), 100);
            assert_eq!(r.snap(r.tick_of(50)), r.tick_of(50));
            assert_eq!(r.snap_nearest(r.tick_of(50)), r.tick_of(50));
        }
    }

    #[test]
    fn test_smpte_timecode_roundtrip() {
        for r in [FrameRate::FPS_24, FrameRate::FPS_25, FrameRate::FPS_30, FrameRate::FPS_29_97] {
            for f in [0, 1, 24, 25, 30, 100, 1800, 54000] {
                let df = r.supports_drop_frame();
                let tc = format_timecode_frames(f, r, df);
                let parsed = parse_timecode(&tc, r, df, 0);
                assert_eq!(parsed, Ok(f), "rate: {}, frame: {}, tc: {}", r, f, tc);
            }
        }
    }

    #[test]
    fn test_audio_samples_formatting_negative_ticks() {
        let r = FrameRate::FPS_24;
        let neg_1s = Tick(-TICKS_PER_SECOND);
        assert_eq!(format_time(neg_1s, r, false, TimeDisplay::AudioSamples, 48_000), "-00:00:01:00000");

        let pos_1s = Tick(TICKS_PER_SECOND);
        assert_eq!(format_time(pos_1s, r, false, TimeDisplay::AudioSamples, 48_000), "00:00:01:00000");

        let neg_complex = Tick(-3661 * TICKS_PER_SECOND);
        assert_eq!(format_time(neg_complex, r, false, TimeDisplay::AudioSamples, 48_000), "-01:01:01:00000");

        let zero = Tick::ZERO;
        assert_eq!(format_time(Tick(2), r, false, TimeDisplay::AudioSamples, -1), "00:00:00:00000");
        assert_eq!(format_time(zero, r, false, TimeDisplay::AudioSamples, 48_000), "00:00:00:00000");
    }

    #[test]
    fn test_audio_samples_width_follows_sample_rate() {
        let r = FrameRate::FPS_24;
        let last_sample = |rate: i64| Tick::from_units(rate - 1, rate);
        for rate in SAMPLE_RATES {
            let first = format_time(Tick::ZERO, r, false, TimeDisplay::AudioSamples, rate);
            let last = format_time(last_sample(rate), r, false, TimeDisplay::AudioSamples, rate);
            assert_eq!(first.len(), last.len(), "rate {rate}: `{first}` and `{last}` differ in width");
        }
        assert_eq!(format_time(Tick::ZERO, r, false, TimeDisplay::AudioSamples, 192_000), "00:00:00:000000");
        assert_eq!(format_time(last_sample(192_000), r, false, TimeDisplay::AudioSamples, 192_000), "00:00:00:191999");
        assert_eq!(format_time(last_sample(96_000), r, false, TimeDisplay::AudioSamples, 96_000), "00:00:00:95999");
        assert_eq!(format_time(Tick(-TICKS_PER_SECOND), r, false, TimeDisplay::AudioSamples, 96_000), "-00:00:01:00000");
        assert_eq!(format_time(Tick(TICKS_PER_SECOND), r, false, TimeDisplay::AudioSamples, 192_000), "00:00:01:000000");
        assert_eq!(format_time(Tick::ZERO, r, false, TimeDisplay::AudioSamples, 0), "00:00:00:00000");
        assert_eq!(format_time(Tick::ZERO, r, false, TimeDisplay::AudioSamples, i64::MIN), "00:00:00:00000");
        assert_eq!(format_time(Tick::ZERO, r, false, TimeDisplay::AudioSamples, 1_000_000), "00:00:00:000000");
        assert_eq!(format_time(Tick::ZERO, r, false, TimeDisplay::AudioSamples, 1_000_001), "00:00:00:0000000");
    }

    #[test]
    fn test_parse_timecode_negative_absolute_independent_of_current() {
        let r = FrameRate::FPS_29_97;
        // Negative full 4-field timecode must parse as absolute negative frames, not offset from current
        assert_eq!(parse_timecode("-00;01;00;02", r, true, 5000), Ok(-1800));
        assert_eq!(parse_timecode("-00;01;00;02", r, true, 0), Ok(-1800));

        let r24 = FrameRate::FPS_24;
        assert_eq!(parse_timecode("-01:00:00:00", r24, false, 9999), Ok(-86400));

        // Single-number relative entries must offset from current
        assert_eq!(parse_timecode("-15", r24, false, 5000), Ok(4985));
        assert_eq!(parse_timecode("+15", r24, false, 5000), Ok(5015));
    }

    #[test]
    fn test_parse_timecode_rejects_signed_inner_fields() {
        let r = FrameRate::FPS_24;
        assert!(parse_timecode("00:-30:00:00", r, false, 0).is_err());
        assert!(parse_timecode("01:+5:00:00", r, false, 0).is_err());
        assert!(parse_timecode("00:00:-01:00", r, false, 0).is_err());
    }

    #[test]
    fn a_skipped_drop_frame_label_is_not_a_time() {
        let r = FrameRate::FPS_29_97;
        for skipped in ["00;01;00;00", "00;01;00;01", "-00;01;00;00"] {
            assert!(parse_timecode(skipped, r, true, 0).is_err(), "{skipped} names no drop-frame frame");
        }
        // A label typed with fewer fields, or as digits alone, names the same skipped frame.
        for skipped in ["01;00;00", "01;00;01", "1;00;00", "010000", "010001", "-01;00;00"] {
            assert!(parse_timecode(skipped, r, true, 0).is_err(), "{skipped} names no drop-frame frame");
        }
        for kept in ["00;01;00;02", "00;10;00;00", "100", "01;00;02", "010002", "100000", "1;00", "+1800"] {
            assert!(parse_timecode(kept, r, true, 0).is_ok(), "{kept} is a drop-frame time");
        }
        // Without drop frame every label counts.
        assert!(parse_timecode("00:01:00:00", r, false, 0).is_ok());
    }

    #[test]
    fn clock_counts_whole_seconds_and_keeps_its_width() {
        let style = ClockStyle { pad_hours: true, fraction: ClockFraction::None };
        let just_short = Tick(TICKS_PER_SECOND - 1);
        assert_eq!(format_clock(just_short, style), format_clock(Tick::ZERO, style));
        assert_ne!(format_clock(Tick(TICKS_PER_SECOND), style), format_clock(just_short, style));
        let width = format_clock(Tick::ZERO, style).len();
        for secs in [1, 59, 60, 3599, 3600, 86_399, 99 * 3600] {
            assert_eq!(format_clock(Tick(secs * TICKS_PER_SECOND), style).len(), width, "{secs} s");
        }
        assert_eq!(format_clock(Tick(3661 * TICKS_PER_SECOND), style), "01:01:01");
        assert_eq!(format_clock(Tick(3661 * TICKS_PER_SECOND), ClockStyle::default()), "1:01:01");
        // Hours keep counting past a day and past two digits.
        assert!(format_clock(Tick(100 * 3600 * TICKS_PER_SECOND), style).starts_with("100:"));
    }

    #[test]
    fn clock_fraction_truncates_at_its_last_digit() {
        let ms = |n: i64| Tick(n * (TICKS_PER_SECOND / 1000));
        let three = ClockStyle { pad_hours: false, fraction: ClockFraction::Milliseconds };
        assert_eq!(format_clock(ms(65_250), three), "0:01:05.250");
        assert_eq!(format_clock(Tick(ms(65_250).0 - 1), three), "0:01:05.249");
        let one = ClockStyle { pad_hours: false, fraction: ClockFraction::Tenths };
        assert_eq!(format_clock(ms(65_999), one), "0:01:05.9");
        let two = ClockStyle { pad_hours: false, fraction: ClockFraction::Hundredths };
        assert_eq!(format_clock(ms(65_999), two), "0:01:05.99");
    }

    #[test]
    fn clock_signs_only_values_it_shows_as_nonzero() {
        let style = ClockStyle { pad_hours: true, fraction: ClockFraction::None };
        assert_eq!(format_clock(Tick(-1), style), format_clock(Tick::ZERO, style));
        let one_second = format_clock(Tick(TICKS_PER_SECOND), style);
        assert_eq!(format_clock(Tick(-TICKS_PER_SECOND), style), format!("-{one_second}"));
        let ms = ClockStyle { pad_hours: true, fraction: ClockFraction::Milliseconds };
        assert!(format_clock(Tick(-TICKS_PER_SECOND / 1000), ms).starts_with('-'));
        for t in [Tick(i64::MIN), Tick(i64::MAX), Tick::MIN, Tick::MAX] {
            assert!(format_clock(t, ms).contains(':'));
        }
    }

    #[test]
    fn a_negative_feet_label_is_absolute_in_parse_time_display() {
        // The label format_feet_frames prints for a negative frame parses back to it,
        // as parse_feet_frames already reads it, not relative to the current frame.
        let label = format_feet_frames(-14, 16);
        assert_eq!(label, "-0000+14");
        assert_eq!(parse_feet_frames(&label, 16, 100), Ok(-14));
        assert_eq!(parse_time_display(&label, FrameRate::FPS_24, false, TimeDisplay::Feet35, 100), Ok(-14));
        let label16 = format_feet_frames(-41, 40);
        assert_eq!(parse_time_display(&label16, FrameRate::FPS_24, false, TimeDisplay::Feet16, 100), Ok(-41));
    }

    #[test]
    fn a_negative_feet_label_stays_relative_where_relative_is_asked_for() {
        let label = format_feet_frames(-14, 16);
        assert_eq!(parse_time_display_relative(&label, FrameRate::FPS_24, false, TimeDisplay::Feet35, 100), Ok(86));
        // A bare signed count is still an offset in both parsers.
        assert_eq!(parse_time_display("-14", FrameRate::FPS_24, false, TimeDisplay::Feet35, 100), Ok(86));
    }

    #[test]
    fn the_most_negative_feet_label_round_trips() {
        // i64::MIN has no positive i64 magnitude, so computing the label's
        // magnitude in i64 saturates one frame short of it.
        let label = format_feet_frames(i64::MIN, 16);
        assert_eq!(label, "-576460752303423488+00");
        assert_eq!(parse_time_display(&label, FrameRate::FPS_24, false, TimeDisplay::Feet35, 100), Ok(i64::MIN));
        assert_eq!(parse_feet_frames(&label, 16, 100), Ok(i64::MIN));
        let label16 = format_feet_frames(i64::MIN, 40);
        assert_eq!(parse_time_display(&label16, FrameRate::FPS_24, false, TimeDisplay::Feet16, 100), Ok(i64::MIN));
        // At one frame per foot the feet field itself is i64::MIN magnitude,
        // which has no i64 form; per_foot <= 0 clamps to 1 in both directions.
        let label1 = format_feet_frames(i64::MIN, 1);
        assert_eq!(label1, "-9223372036854775808+00");
        assert_eq!(parse_feet_frames(&label1, 1, 100), Ok(i64::MIN));
        assert_eq!(parse_feet_frames(&label1, 0, 100), Ok(i64::MIN));
        assert_eq!(parse_feet_frames(&label1, -5, 100), Ok(i64::MIN));
        // Past the i64 range, and fields too wide even for i128 arithmetic,
        // are errors, never a panic or a wrapped value.
        assert!(parse_feet_frames("-9223372036854775808+01", 1, 100).is_err());
        assert!(parse_feet_frames("9223372036854775808+00", 1, 100).is_err());
        assert!(parse_feet_frames("170141183460469231731687303715884105727+00", 16, 0).is_err());
        assert!(parse_feet_frames("9999999999999999999999999999999999999999+00", 16, 0).is_err());
        // The relative parser stays an offset from the current frame, with
        // its existing saturating arithmetic.
        assert_eq!(parse_time_display_relative(&label, FrameRate::FPS_24, false, TimeDisplay::Feet35, 100), Ok(i64::MIN + 101));
    }

    #[test]
    fn test_feet_frames_roundtrip() {
        for pf in [16, 40] {
            for f in [0, 1, 15, 16, 95, 199, 1234] {
                let s = format_feet_frames(f, pf);
                let parsed = parse_feet_frames(&s, pf, 0);
                assert_eq!(parsed, Ok(f));
            }
        }
    }
}
