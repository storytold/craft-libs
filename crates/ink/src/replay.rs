//! Stroke ordering and an animation schedule for replaying ink in the order it was drawn.
//!
//! The schedule is pure time: the caller owns the clock (a frame loop hands over its delta) and
//! paints what [`Replay::visible`] returns. Strokes are ordered by [`Stroke::order`]; when no
//! stroke records an order (every order zero, as Office ink does) the document order stands. The
//! sort is stable, so equal orders keep the order the caller supplied.

use crate::stroke::{Stroke, StrokePoint, cm_to_px};

/// Sheet points drawn per second by default.
pub const DEFAULT_SPEED: f64 = 400.0;
/// Seconds between strokes by default.
pub const DEFAULT_GAP: f64 = 0.12;
/// No stroke appears instantly.
pub const MIN_STROKE_SECS: f64 = 0.15;
/// No stroke takes longer than this, however long it is.
pub const MAX_STROKE_SECS: f64 = 2.5;
/// Most strokes one replay animates.
pub const MAX_STROKES: usize = 2_000;
/// Most points one stroke contributes.
pub const MAX_POINTS: usize = 20_000;
/// Longest gap between strokes accepted, in seconds.
pub const MAX_GAP: f64 = 60.0;
/// Longest single stroke accepted, in seconds.
pub const MAX_DURATION: f64 = 3_600.0;
/// Largest stroke length considered, in the caller's coordinate units, so a hostile stroke
/// cannot make the schedule infinite.
const MAX_LENGTH: f64 = 1e12;

/// How a replay is timed. [`Options::default`] is the speed a drawing app shows.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize), serde(default))]
pub struct Options {
    /// Stroke length drawn per second, in 96 dpi sheet points: [`path_length`] measures
    /// centimetres and [`Replay::new`] converts them with [`cm_to_px`].
    pub speed: f64,
    /// Seconds between one stroke's end and the next one's start.
    pub gap: f64,
    /// Shortest time a stroke takes.
    pub min_duration: f64,
    /// Longest time a stroke takes.
    pub max_duration: f64,
    /// Most strokes animated; later ones are left out.
    pub max_strokes: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { speed: DEFAULT_SPEED, gap: DEFAULT_GAP, min_duration: MIN_STROKE_SECS, max_duration: MAX_STROKE_SECS, max_strokes: MAX_STROKES }
    }
}

impl Options {
    /// The options with every value usable: non-finite numbers take their defaults, negative
    /// durations and gaps become zero, and the ranges are put back in order. The bounds also keep
    /// the schedule's arithmetic finite for a hostile caller.
    pub fn sanitized(self) -> Options {
        let fallback = Options::default();
        let speed = if self.speed.is_finite() && self.speed > 0.0 { self.speed.clamp(1e-6, 1e12) } else { fallback.speed };
        // A finite value keeps its meaning but is clamped into range: a negative gap or duration
        // is zero, not the default.
        let gap = if self.gap.is_finite() { self.gap.clamp(0.0, MAX_GAP) } else { fallback.gap };
        let min_duration = if self.min_duration.is_finite() { self.min_duration.clamp(0.0, MAX_DURATION) } else { fallback.min_duration };
        let max_duration = if self.max_duration.is_finite() { self.max_duration.clamp(0.0, MAX_DURATION) } else { fallback.max_duration };
        let (min_duration, max_duration) = if min_duration <= max_duration { (min_duration, max_duration) } else { (max_duration, min_duration) };
        Options { speed, gap, min_duration, max_duration, max_strokes: self.max_strokes.min(MAX_STROKES) }
    }
}

/// One stroke's place in a replay.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    /// The stroke's index in the slice the replay was built from.
    pub stroke: usize,
    /// When the stroke starts, in seconds from the replay's beginning.
    pub start: f64,
    /// How long the stroke takes.
    pub duration: f64,
}

/// The order strokes are replayed in.
///
/// [`Stroke::order`] decides when any stroke records one; document order stands otherwise. The
/// sort is stable, so strokes with equal orders keep their input order.
pub fn draw_order(strokes: &[Stroke]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..strokes.len()).collect();
    if strokes.iter().any(|stroke| stroke.order != 0) {
        order.sort_by_key(|&index| strokes.get(index).map_or(0, |stroke| stroke.order));
    }
    order
}

/// A stroke's length in the points' units (centimetres for a [`Stroke`]), the sum of the finite
/// segment lengths. Non-finite segments add nothing and the total is capped, so a hostile stroke
/// cannot make the schedule infinite.
pub fn path_length(points: &[StrokePoint]) -> f64 {
    points.windows(2).filter(|pair| pair.iter().all(|p| p.x.is_finite() && p.y.is_finite())).fold(0.0, |total, pair| {
        let (a, b) = (pair[0], pair[1]);
        let d = (b.x - a.x).hypot(b.y - a.y);
        if d.is_finite() { (total + d).min(MAX_LENGTH) } else { total }
    })
}

/// The points a replay considers: at most [`MAX_POINTS`] inputs are examined, and non-finite ones
/// are dropped. Timing and visibility both work on this sequence, so a point the schedule skips
/// cannot make the visible path longer than the timed one.
fn finite_points(points: &[StrokePoint]) -> Vec<StrokePoint> {
    points.iter().take(MAX_POINTS).copied().filter(|p| p.x.is_finite() && p.y.is_finite()).collect()
}

/// A replay in progress: the schedule, the clock and whether it is running.
#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    timings: Vec<Timing>,
    total: f64,
    clock: f64,
    playing: bool,
}

impl Replay {
    /// A schedule for `strokes`, or `None` when there is nothing to replay.
    pub fn new(strokes: &[Stroke], options: Options) -> Option<Replay> {
        let options = options.sanitized();
        let mut timings = Vec::new();
        let mut start = 0.0;
        for index in draw_order(strokes).into_iter().take(options.max_strokes) {
            let Some(stroke) = strokes.get(index) else { continue };
            let length = cm_to_px(path_length(&finite_points(&stroke.points)));
            let duration = (length / options.speed).clamp(options.min_duration, options.max_duration);
            if !duration.is_finite() {
                continue;
            }
            timings.push(Timing { stroke: index, start, duration });
            start += duration + options.gap;
        }
        if timings.is_empty() {
            return None;
        }
        let total = timings.last().map_or(0.0, |timing| timing.start + timing.duration);
        // A schedule with no duration (a single stroke whose clamped duration is zero) begins at
        // its end: it must be finished and stopped, as `seek`, `play` and `tick` would leave it.
        Some(Replay { timings, total, clock: 0.0, playing: 0.0 < total })
    }

    /// The schedule, in replay order.
    pub fn timings(&self) -> &[Timing] {
        &self.timings
    }

    /// The time each stroke takes, ending with the last stroke's end.
    pub fn total_duration(&self) -> f64 {
        self.total
    }

    /// Seconds into the replay.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    /// Whether the clock is still moving.
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Whether the clock has reached the end.
    pub fn is_finished(&self) -> bool {
        self.clock >= self.total
    }

    /// Advances the clock by `dt` seconds, stopping at the end. A negative or non-finite delta
    /// does nothing.
    pub fn tick(&mut self, dt: f64) {
        if !self.playing || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.clock = (self.clock + dt).min(self.total);
        if self.is_finished() {
            self.playing = false;
        }
    }

    /// Puts the clock at `seconds` into the replay, bounded to the schedule.
    pub fn seek(&mut self, seconds: f64) {
        self.clock = if seconds.is_finite() { seconds.clamp(0.0, self.total) } else { 0.0 };
        self.playing = self.clock < self.total;
    }

    /// Plays from the current clock.
    pub fn play(&mut self) {
        self.playing = !self.is_finished();
    }

    /// Stops the clock where it is.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Starts over from the beginning.
    pub fn restart(&mut self) {
        self.clock = 0.0;
        self.playing = self.clock < self.total;
    }

    /// The stroke's timing, when the replay covers it.
    pub fn timing(&self, stroke: usize) -> Option<&Timing> {
        self.timings.iter().find(|timing| timing.stroke == stroke)
    }

    /// The part of `points` visible now, in drawing order: nothing before the stroke starts,
    /// then a growing prefix, interpolated at the head. At most [`MAX_POINTS`] inputs are
    /// examined, non-finite points are skipped, and the playback head is only appended when its
    /// coordinates are finite. An interpolated point keeps the previous point's pressure.
    pub fn visible(&self, stroke: usize, points: &[StrokePoint]) -> Vec<StrokePoint> {
        let Some(timing) = self.timing(stroke) else { return Vec::new() };
        if self.clock < timing.start {
            return Vec::new();
        }
        // Compare against the stroke's recorded end rather than dividing: `clock - start` can
        // round just below the duration at the replay's end, which would show a partial stroke
        // whose head copies the previous point's pressure.
        let end = timing.start + timing.duration;
        let fraction = if timing.duration > 0.0 && self.clock < end { ((self.clock - timing.start) / timing.duration).clamp(0.0, 1.0) } else { 1.0 };
        if fraction <= 0.0 {
            return Vec::new();
        }
        let finite = finite_points(points);
        if fraction >= 1.0 {
            return finite;
        }
        let Some(first) = finite.first().copied() else { return Vec::new() };
        let mut remaining = path_length(&finite) * fraction;
        // Scale every segment by the same factor so the capped traversal is the geometric path
        // compressed uniformly: a collinear extra point cannot move the head.
        let raw = finite
            .windows(2)
            .map(|p| (p[1].x - p[0].x).hypot(p[1].y - p[0].y))
            .filter(|d| d.is_finite())
            .fold(0.0f64, |total, d| (total + d).min(f64::MAX / 4.0));
        let scale = if raw > MAX_LENGTH { MAX_LENGTH / raw } else { 1.0 };
        let mut out = Vec::new();
        out.push(first);
        for pair in finite.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let length = (b.x - a.x).hypot(b.y - a.y);
            // `path_length` skips this overflowing segment when measuring the schedule, so the
            // traversal skips its length too rather than stalling on a non-finite head, but the
            // endpoint is still part of the revealed path prefix.
            if !length.is_finite() {
                out.push(b);
                continue;
            }
            let segment = length * scale;
            if segment <= remaining {
                out.push(b);
                remaining -= segment;
            } else {
                let t = if segment > 0.0 { remaining / segment } else { 0.0 };
                let head = StrokePoint { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t, pressure: a.pressure };
                // A segment whose difference overflows interpolates to a non-finite point; leave
                // the head where it is rather than hand the caller a NaN.
                if head.x.is_finite() && head.y.is_finite() {
                    out.push(head);
                }
                break;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stroke::{Brush, Color};

    fn stroke(points: &[[f64; 2]], order: u32) -> Stroke {
        let points = points.iter().map(|p| StrokePoint::new(p[0], p[1])).collect();
        Stroke { order, ..Stroke::new(points, Brush::default(), Color::BLACK) }
    }

    #[test]
    fn draw_order_uses_recorded_orders_and_keeps_document_order_otherwise() {
        let plain = [stroke(&[[0.0, 0.0]], 0), stroke(&[[1.0, 0.0]], 0), stroke(&[[2.0, 0.0]], 0)];
        assert_eq!(draw_order(&plain), vec![0, 1, 2]);
        let ordered = [stroke(&[[0.0, 0.0]], 2), stroke(&[[1.0, 0.0]], 0), stroke(&[[2.0, 0.0]], 1)];
        assert_eq!(draw_order(&ordered), vec![1, 2, 0]);
        let tied = [stroke(&[[0.0, 0.0]], 1), stroke(&[[1.0, 0.0]], 0), stroke(&[[2.0, 0.0]], 1)];
        assert_eq!(draw_order(&tied), vec![1, 0, 2], "equal orders keep input order");
    }

    #[test]
    fn the_schedule_is_monotonic_and_starts_in_draw_order() {
        let strokes = [stroke(&[[0.0, 0.0], [100.0, 0.0]], 1), stroke(&[[0.0, 0.0]], 0)];
        let replay = Replay::new(&strokes, Options::default()).expect("a replay");
        let timings = replay.timings();
        assert_eq!(timings.iter().map(|t| t.stroke).collect::<Vec<_>>(), vec![1, 0]);
        assert_eq!(timings[0].start, 0.0);
        assert!(timings[1].start >= timings[0].start + timings[0].duration);
        assert!(timings[0].duration >= MIN_STROKE_SECS);
        assert!(timings.iter().all(|t| t.duration <= MAX_STROKE_SECS));
        assert_eq!(replay.total_duration(), timings[1].start + timings[1].duration);
        // A zero-length stroke still takes the minimum time; the long one is clamped at the top.
        assert_eq!(timings[0].duration, MIN_STROKE_SECS);
        assert_eq!(timings[1].duration, MAX_STROKE_SECS);
    }

    #[test]
    fn the_default_speed_is_in_sheet_points_per_second() {
        let strokes = [stroke(&[[0.0, 0.0], [10.0, 0.0]], 0)];
        let replay = Replay::new(&strokes, Options::default()).expect("a replay");
        let duration = replay.timings()[0].duration;
        assert!((duration - cm_to_px(10.0) / DEFAULT_SPEED).abs() < 1e-9, "{duration}");
        assert!(duration > MIN_STROKE_SECS, "10 cm is not instant at the default speed");
    }

    #[test]
    fn hostile_options_and_points_are_bounded() {
        let strokes = [stroke(&[[0.0, 0.0], [1.0, 0.0]], 0)];
        let options = Options { speed: f64::NAN, gap: -1.0, min_duration: f64::INFINITY, max_duration: 0.0, max_strokes: usize::MAX };
        let options = options.sanitized();
        assert!(options.speed.is_finite() && options.gap >= 0.0);
        assert!(options.min_duration <= options.max_duration);
        assert_eq!(options.max_strokes, MAX_STROKES);
        assert!(Replay::new(&[], Options::default()).is_none());
        let replay = Replay::new(&strokes, options).expect("a replay");
        assert!(replay.total_duration().is_finite());
        assert_eq!(path_length(&[StrokePoint::new(f64::NAN, 0.0), StrokePoint::new(1.0, 1.0)]), 0.0);
    }

    #[test]
    fn the_clock_stops_at_the_end_and_seek_is_bounded() {
        let strokes = [stroke(&[[0.0, 0.0], [40.0, 0.0]], 0)];
        let mut replay = Replay::new(&strokes, Options { speed: cm_to_px(100.0), gap: 0.0, ..Options::default() }).expect("a replay");
        assert!(replay.is_playing());
        replay.tick(f64::NAN);
        assert_eq!(replay.clock(), 0.0);
        replay.tick(-1.0);
        assert_eq!(replay.clock(), 0.0);
        replay.tick(10.0);
        assert_eq!(replay.clock(), replay.total_duration());
        assert!(replay.is_finished() && !replay.is_playing());
        replay.seek(f64::INFINITY);
        assert_eq!(replay.clock(), 0.0);
        replay.seek(1e9);
        assert_eq!(replay.clock(), replay.total_duration());
        replay.restart();
        assert_eq!(replay.clock(), 0.0);
        assert!(replay.is_playing());
        replay.pause();
        assert!(!replay.is_playing());
    }

    #[test]
    fn a_stroke_is_revealed_progressively_and_interpolated() {
        let strokes = [stroke(&[[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]], 0)];
        let mut replay =
            Replay::new(&strokes, Options { speed: cm_to_px(50.0), gap: 0.0, min_duration: 0.0, max_duration: 10.0, ..Options::default() })
                .expect("a replay");
        assert_eq!(replay.visible(0, &strokes[0].points), Vec::new(), "before any time passes");
        replay.seek(replay.total_duration() / 2.0);
        let half = replay.visible(0, &strokes[0].points);
        assert!(half.len() >= 2);
        let length: f64 = half.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum();
        assert!((length - 100.0).abs() < 1e-6, "{length}");
        replay.seek(replay.total_duration());
        assert_eq!(replay.visible(0, &strokes[0].points), strokes[0].points);
        assert!(replay.visible(1, &strokes[0].points).is_empty(), "a stroke the replay does not cover");
    }

    #[test]
    fn an_overflowing_segment_never_yields_a_non_finite_head() {
        let strokes = [stroke(&[[-f64::MAX, 0.0], [f64::MAX, 0.0]], 0)];
        let mut replay = Replay::new(&strokes, Options { min_duration: 1.0, max_duration: 1.0, ..Options::default() }).expect("a replay");
        replay.seek(0.5);
        let visible = replay.visible(0, &strokes[0].points);
        assert!(visible.iter().all(|p| p.x.is_finite() && p.y.is_finite()), "{visible:?}");
    }

    #[test]
    fn timing_and_visibility_skip_the_same_overflowing_segment() {
        // The first segment overflows, so the schedule measures only the final unit segment.
        // Halfway through, the traversal must reach halfway along that segment, not stall on the
        // overflowing one until the end.
        let strokes = [stroke(&[[-f64::MAX, 0.0], [f64::MAX, 0.0], [f64::MAX, 1.0]], 0)];
        let mut replay = Replay::new(&strokes, Options { min_duration: 1.0, max_duration: 1.0, ..Options::default() }).expect("a replay");
        replay.seek(0.5);
        let visible = replay.visible(0, &strokes[0].points);
        assert!(visible.iter().all(|p| p.x.is_finite() && p.y.is_finite()), "{visible:?}");
        let head = visible.last().expect("a visible head");
        assert_eq!(visible.len(), 3, "{visible:?}");
        assert_eq!(visible[1], strokes[0].points[1], "the skipped segment's endpoint is still revealed");
        assert!((head.y - 0.5).abs() < 1e-6, "{head:?}");
    }

    #[test]
    fn timing_and_visibility_see_the_same_points() {
        // A non-finite point in the middle would make a raw `path_length` zero while the visible
        // path is the whole stroke; both now drop it before measuring.
        let strokes = [Stroke::new(
            vec![StrokePoint::new(0.0, 0.0), StrokePoint::new(f64::NAN, 0.0), StrokePoint::new(100.0, 0.0)],
            Brush::default(),
            Color::BLACK,
        )];
        let mut replay = Replay::new(&strokes, Options { min_duration: 0.0, max_duration: 10.0, ..Options::default() }).expect("a replay");
        let duration = replay.timings()[0].duration;
        assert!(duration > 0.0);
        replay.seek(duration / 2.0);
        let half = replay.visible(0, &strokes[0].points);
        let length: f64 = half.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum();
        assert!((length - 50.0).abs() < 1e-6, "{length}");
    }

    #[test]
    fn only_the_first_point_limit_inputs_are_inspected() {
        let mut points = vec![StrokePoint::new(f64::NAN, 0.0); MAX_POINTS];
        points.push(StrokePoint::new(1.0, 0.0));
        let strokes = [Stroke::new(points, Brush::default(), Color::BLACK)];
        let mut replay = Replay::new(&strokes, Options { min_duration: 1.0, max_duration: 1.0, ..Options::default() }).expect("a replay");
        replay.seek(1.0);
        assert!(replay.visible(0, &strokes[0].points).is_empty(), "the only finite point is past the examined limit");
    }

    #[test]
    fn finite_negative_options_become_zero() {
        let options = Options { gap: -1.0, min_duration: -2.0, max_duration: -3.0, ..Options::default() }.sanitized();
        assert_eq!((options.gap, options.min_duration, options.max_duration), (0.0, 0.0, 0.0));
        let options = Options { gap: f64::NAN, min_duration: f64::INFINITY, ..Options::default() }.sanitized();
        assert_eq!(options.gap, DEFAULT_GAP);
        assert_eq!(options.min_duration, MIN_STROKE_SECS);
    }

    #[test]
    fn the_visible_head_uses_the_same_length_cap_as_path_length() {
        // path_length caps the total at MAX_LENGTH; the traversal must spend the same budget or the
        // head lags the clock and jumps at the end.
        let strokes = [stroke(&[[0.0, 0.0], [2e12, 0.0]], 0)];
        let mut replay = Replay::new(&strokes, Options { min_duration: 1.0, max_duration: 1.0, ..Options::default() }).expect("a replay");
        replay.seek(0.5);
        let visible = replay.visible(0, &strokes[0].points);
        assert_eq!(visible.len(), 2);
        assert!((visible[1].x - 1e12).abs() < 1e6, "{}", visible[1].x);
        // The same geometric path with a collinear middle point gives the same head: the cap is
        // scaled over the whole path, not accumulated per segment.
        let collinear = [stroke(&[[0.0, 0.0], [5e11, 0.0], [2e12, 0.0]], 0)];
        let mut replay = Replay::new(&collinear, Options { min_duration: 1.0, max_duration: 1.0, ..Options::default() }).expect("a replay");
        replay.seek(0.5);
        let visible = replay.visible(0, &collinear[0].points);
        assert!((visible.last().map_or(0.0, |p| p.x) - 1e12).abs() < 1e6, "{:?}", visible.last());
        // Above the 1e12 cap the scale stays MAX_LENGTH/raw: half of a 2e18 path is 1e18.
        let huge = [stroke(&[[0.0, 0.0], [2e18, 0.0]], 0)];
        let mut replay = Replay::new(&huge, Options { min_duration: 1.0, max_duration: 1.0, ..Options::default() }).expect("a replay");
        replay.seek(0.5);
        let visible = replay.visible(0, &huge[0].points);
        assert!((visible.last().map_or(0.0, |p| p.x) - 1e18).abs() < 1e12, "{:?}", visible.last());
    }

    #[test]
    fn the_end_of_the_replay_returns_every_point_of_the_last_stroke() {
        let strokes: Vec<Stroke> = (0..5)
            .map(|i| {
                let points = vec![StrokePoint::new(0.0, 0.0).with_pressure(0), StrokePoint::new(1.0, 0.0).with_pressure(u16::try_from(i).unwrap())];
                Stroke { order: i, ..Stroke::new(points, Brush::default(), Color::BLACK) }
            })
            .collect();
        let mut replay = Replay::new(&strokes, Options::default()).expect("a replay");
        replay.seek(replay.total_duration());
        for (index, stroke) in strokes.iter().enumerate() {
            assert_eq!(replay.visible(index, &stroke.points), stroke.points, "stroke {index}");
        }
    }
}
