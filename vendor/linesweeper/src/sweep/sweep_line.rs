//! A sweep-line implementation using weak orderings.
//!
//! This algorithm is documented in `docs/sweep.typ`.

use std::cell::{Cell, RefCell, RefMut};
use std::collections::{BTreeMap, btree_map::Entry};

#[cfg(feature = "slow-asserts")]
use std::ops::DerefMut;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::{
    curve::{CurveInteraction, CurveOrder, Order},
    geom::Segment,
    num::CheapOrderedFloat,
    order::ComparisonCache,
    segments::{SegIdx, SegVec, Segments},
    treevec::TreeVec,
};

use super::{OutputEvent, SweepLineRange, SweepLineRangeBuffers};

/// Because we associate curve touches and crossings as ranges of
/// heights (and not just a single height), we have some choice as to
/// where we actually handle the crossing. In the write-up, there are
/// a few requirements for the intersection event depending on the
/// context where it was calculated (e.g. whether it was for an
/// intersection event or an exit event).
///
/// In the actual code, we're a little less careful about the strict
/// requirements than the write-up. But we do need to distinguish a
/// couple of cases, at least.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WhichTouch {
    /// Choose a touch height that's sort of in the middle of the
    /// allowed range.
    Mid,
    /// Choose a touch height that's sort of at the end of the allowed
    /// range.
    Late,
}

/// How hard we should try to make the output actually correct.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(test, derive(serde::Serialize))]
pub enum Correctness {
    /// The output contours are only guaranteed to be approximately
    /// correctly ordered. If you evaluate them with exact math, you
    /// may find, for example, that two sets we claim to be disjoint
    /// in fact have a small overlap. The size of this hypothetical
    /// overlap is bounded by the tolerance parameter.
    ///
    /// This is usually the right choice, especially for graphics
    /// applications.
    GoodEnough,
    /// The output contours are guaranteed to be correctly ordered: if
    /// you evaluate the output contours using exact math, you'll find
    /// that that satisfy the claimed disjointness and containment
    /// properties. This sounds like a good thing, but it comes at a
    /// substantial performance cost, and it usually produces output
    /// contours with many more subdivisions than necessary.
    ReallyCorrect,
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Copy)]
pub(crate) struct SegmentOrderEntry {
    pub(crate) seg: SegIdx,
    /// True if this segment is about to leave the sweep-line.
    ///
    /// We handle enter/exits like this:
    ///
    /// 1. insert the newly entered segments
    /// 2. mark the about-to-exit segments
    /// 3. process intersections and re-shuffle things
    /// 4. output the geometry
    /// 5. remove the exited segments that we marked in step 2.
    ///
    /// The reason we don't remove about-to-exit segments immediately in
    /// step 2 is to make it easier to compare the old and new orderings.
    /// We keep track of the re-shuffling in step 3 (see `old_idx` below),
    /// and the lack of deletions means that we don't need to worry about
    /// indices shifting.
    exit: bool,
    enter: bool,
    /// This is epsilon below this segment's smallest horizontal position. All
    /// horizontal positions smaller than this are guaranteed not to interact
    /// with this segment.
    lower_bound: f64,
    /// This is epsilon above this segment's largest horizontal position. All
    /// horizontal positions larger than this are guaranteed not to interact
    /// with this segment.
    upper_bound: f64,
    /// This is filled out during `compute_changed_intervals`, where we use it as
    /// a sort of "dirty" flag to avoid processing an entry twice.
    in_changed_interval: bool,
    /// We need to keep track of two sweep-line orders at once: the previous one
    /// and the current one. And if a large sweep-line has only one small change,
    /// we want the cost of this tracking to be small. We do this by keeping the
    /// sweep line in the "current" order, and then whenever some segments have
    /// their order changed, we remember their old positions.
    ///
    /// So, for example, say we're in a situation like this, where the dashed
    /// horizontal line is the position of the sweep:
    ///
    /// ```text
    /// s_1  s_3   s_5  s_7
    ///  │     ╲   ╱     ╲
    ///  │      ╲ ╱       ╲
    /// ╌│╌╌╌╌╌╌╌╳╌╌╌╌╌╌╌╌╌╲
    ///  │      ╱ ╲         ╲
    /// ```
    ///
    /// The old order is [s_1, s_3, s_5, s_7], and we start off with all the old_idx
    /// fields set to `None`. Then we swap `s_3` and `s_5`, so the current order
    /// is [s_1, s_5, s_3, s_7] and we set the old_idx fields to be
    /// [None, Some(2), Some(1), None]. This allows us to reconstruct the original
    /// order when we need to.
    old_idx: Option<usize>,
    /// When two segments are contour-adjacent, we allow them to "share" the same
    /// sweep-line slot. This helps performance (because we aren't constantly
    /// removing and inserting segments in the middle of the sweep-line), and makes
    /// it easier to generate good output (because if we have both contour-adjacent
    /// segments handy, it's easy to avoid unnecessary horizontal segments).
    ///
    /// So in a situation like this, for example:
    ///
    /// ```text
    /// s_1   s_3     s_7
    ///  │      ╲       ╲
    ///  │       ╲       ╲
    ///  │       ╱        ╲
    ///  │      ╱          ╲
    ///       s_5
    /// ```
    ///
    /// when the sweep-line hits the "kink" the new order will be [s_1, s_5, s_7]
    /// and the old_seg values will be [None, Some(s_3), None].
    ///
    /// Note that `old_seg` is not guaranteed to get used for all contour-adjacent
    /// segments, even if they're monotonic in y: if there are some other annoying
    /// segments nearby, the new segment and the old segment might get separated
    /// in the sweep-line. In this case, they will get their own entries.
    ///
    /// If this is `Some`, both `enter` and `exit` will be true.
    old_seg: Option<SegIdx>,
    // Craft patch (sweep position).
    /// Keys strictly increase along the sweep line. See [`SegmentOrder::keys`].
    #[cfg_attr(test, serde(skip))]
    key: u64,
}

impl std::fmt::Debug for SegmentOrderEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // TODO: maybe a verbose mode to show all the state?
        if let Some(old_seg) = self.old_seg {
            write!(f, "{old_seg:?}->{:?}", self.seg)
        } else {
            write!(f, "{:?}", self.seg)
        }
    }
}

impl SegmentOrderEntry {
    fn new(seg: SegIdx, segments: &Segments, eps: f64) -> Self {
        let x0 = segments[seg].min_x();
        let x1 = segments[seg].max_x();
        Self {
            seg,
            exit: false,
            enter: false,
            lower_bound: x0.min(x1) - eps,
            upper_bound: x0.max(x1) + eps,
            in_changed_interval: false,
            old_idx: None,
            old_seg: None,
            key: 0,
        }
    }

    fn reset_state(&mut self) {
        self.exit = false;
        self.enter = false;
        self.in_changed_interval = false;
        self.old_idx = None;
        self.old_seg = None;
    }

    fn set_old_idx_if_unset(&mut self, i: usize) {
        if self.old_idx.is_none() {
            self.old_idx = Some(i);
        }
    }

    fn old_seg(&self) -> SegIdx {
        self.old_seg.unwrap_or(self.seg)
    }

    pub(crate) fn is_in_changed_interval(&self) -> bool {
        self.in_changed_interval
    }

    pub(crate) fn will_really_exit(&self) -> bool {
        self.exit && self.old_seg.is_none()
    }
}

#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Clone, Default)]
pub(crate) struct SegmentOrder {
    pub(crate) segs: TreeVec<SegmentOrderEntry, 128>,
    // Craft patch (sweep position).
    /// For each segment, the key of the entry that last held it, or zero if no
    /// entry has held it. Entries are sorted by key, so this finds a segment on
    /// a wide sweep line by binary search.
    ///
    /// Removing an entry leaves its keys here, and `position` ignores any key
    /// whose entry no longer holds the segment.
    #[cfg_attr(test, serde(skip))]
    keys: SegVec<u64>,
}

impl std::fmt::Debug for SegmentOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.segs.iter()).finish()
    }
}

impl SegmentOrder {
    // Craft patch (sweep position).
    fn new(num_segments: usize) -> Self {
        Self {
            segs: TreeVec::new(),
            keys: SegVec::with_size(num_segments),
        }
    }

    fn seg(&self, i: usize) -> SegIdx {
        self.segs[i].seg
    }

    #[cfg(feature = "slow-asserts")]
    fn is_exit(&self, i: usize) -> bool {
        let seg = &self.segs[i];
        seg.will_really_exit()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct IntersectionEvent {
    pub y: f64,
    /// This segment used to be to the left, and after the intersection it will be to the right.
    ///
    /// In our sweep line intersection, this segment might have already been moved to the right by
    /// some other constraints. That's ok.
    pub left: SegIdx,
    /// This segment used to be to the right, and after the intersection it will be to the left.
    pub right: SegIdx,
}

impl Eq for IntersectionEvent {}

impl Ord for IntersectionEvent {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (CheapOrderedFloat::from(self.y), self.left, self.right).cmp(&(
            CheapOrderedFloat::from(other.y),
            other.left,
            other.right,
        ))
    }
}

impl PartialOrd for IntersectionEvent {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

// Craft patch (repeated intersection): see `Sweeper::repeat_key`.
type RepeatKey = (SegIdx, SegIdx, Option<usize>, Option<usize>, u64);

#[derive(Clone, Debug, Default)]
struct EventQueue {
    /// The enter events are stored in `Segments`; this is the index of the first
    /// one that we haven't processed yet.
    next_enter_idx: usize,
    /// The index of the first exit event that we haven't processed yet.
    next_exit_idx: usize,
    intersection: std::collections::BTreeSet<IntersectionEvent>,
}

impl EventQueue {
    pub fn push(&mut self, ev: IntersectionEvent) {
        self.intersection.insert(ev);
    }

    pub fn next_y<'a>(&'a self, segments: &'a Segments) -> Option<f64> {
        let enter_y = segments
            .entrances()
            .get(self.next_enter_idx)
            .map(|(y, _)| *y);
        let exit_y = segments.exits().get(self.next_exit_idx).map(|(y, _)| *y);
        let int_y = self.intersection.first().map(|i| i.y);

        [enter_y, exit_y, int_y]
            .into_iter()
            .flatten()
            .min_by_key(|y| CheapOrderedFloat::from(*y))
    }

    pub fn entrances_at_y<'a>(&mut self, y: &f64, segments: &'a Segments) -> &'a [(f64, SegIdx)] {
        let entrances = &segments.entrances()[self.next_enter_idx..];
        let count = entrances
            .iter()
            .position(|(enter_y, _)| enter_y > y)
            .unwrap_or(entrances.len());
        self.next_enter_idx += count;
        &entrances[..count]
    }

    pub fn exits_at_y<'a>(&mut self, y: &f64, segments: &'a Segments) -> &'a [(f64, SegIdx)] {
        let exits = &segments.exits()[self.next_exit_idx..];
        let count = exits
            .iter()
            .position(|(exit_y, _)| exit_y > y)
            .unwrap_or(exits.len());
        self.next_exit_idx += count;
        &exits[..count]
    }

    pub fn next_intersection_at_y(&mut self, y: f64) -> Option<IntersectionEvent> {
        if self.intersection.first().map(|i| i.y) == Some(y) {
            self.intersection.pop_first()
        } else {
            None
        }
    }
}

/// Holds some buffers that are used when iterating over a sweep-line.
///
/// Save on re-allocation by allocating this once and reusing it in multiple calls to
/// [`Sweeper::next_line`].
#[derive(Clone, Debug, Default)]
pub struct SweepLineBuffers {
    /// A subset of the old sweep-line.
    old_line: Vec<SegmentOrderEntry>,
    /// A vector of (segment, min allowable horizontal position, max allowable horizontal position).
    positions: Vec<(SegmentOrderEntry, f64, f64)>,
    /// Where each segment of `old_line` is at the height of the sweep line.
    places: Vec<PlaceAtLine>,
    output_events: Vec<OutputEvent>,
}

// Craft patch (bounds at the sweep line): most segments of a changed range are the same in the
// old and the new order, so each is measured once for both.
/// Where a segment is at the height of the sweep line.
#[derive(Clone, Copy, Debug)]
struct PlaceAtLine {
    /// [`Segment::lower`] and [`Segment::upper`].
    lower: f64,
    upper: f64,
    /// [`Segment::at_y`].
    x: f64,
}

impl PlaceAtLine {
    fn new(seg: &Segment, y: f64, eps: f64) -> Self {
        let (lower, upper) = seg.lower_and_upper(y, eps);
        Self {
            lower,
            upper,
            x: seg.at_y(y),
        }
    }
}

// Craft patch (work limit): a linear search of the sweep line steps over a
// segment in under a sixteenth of the time of a segment comparison.
const SEGMENTS_PASSED_PER_UNIT: u64 = 16;

/// Craft patch (removal scan): the runs of positions on the sweep line whose
/// segments all end at the current height, found by `scan_for_removal`.
///
/// Each run is keyed by `live`, the nearest position to its left whose segment
/// does not end here (`None` when there is none), and maps to `end`. The run
/// covers the positions after `live` and before `end`.
#[derive(Debug, Default)]
struct EndedRuns(BTreeMap<Option<usize>, usize>);

impl EndedRuns {
    /// The `live` key of the run that covers `pos`, if a run covers it.
    fn live_before(&self, pos: usize) -> Option<Option<usize>> {
        self.0
            .range(..Some(pos))
            .next_back()
            .filter(|&(_, &end)| pos < end)
            .map(|(&live, _)| live)
    }
}

/// Craft patch (scan memo): what an intersection scan found out about one of the
/// segments it passed.
#[derive(Clone, Copy, Debug)]
struct ScanPair {
    other: SegIdx,
    /// The height where `other` ends.
    end: f64,
    /// The height of the scan that compared the pair.
    from: f64,
    /// The comparison gives the same answer at `from` and at every height after it
    /// and before `until`. `None` when the pair is not to be kept.
    until: Option<f64>,
    /// The next touch of the pair ([`CurveOrder::next_touch_after`]).
    touch: Option<CurveInteraction>,
    /// The end and the order of the first interval of the pair's conservative order
    /// that ends after the scan's height.
    first: Option<(f64, Order)>,
    /// The height of the event a scan queued for the pair. It is in the queue until
    /// the sweep reaches that height.
    queued: Option<f64>,
}

impl ScanPair {
    fn holds_at(&self, y: f64) -> bool {
        self.from == y || (self.from < y && self.until.is_some_and(|until| y < until))
    }
}

/// An intersection scan that is running.
struct Scan {
    start: SegIdx,
    /// The height where `start` ends.
    end: f64,
    /// Whether the scan goes right from `start`.
    right: bool,
    y: f64,
    which: WhichTouch,
    height_bound: f64,
}

impl Scan {
    fn new(start: SegIdx, segment: &Segment, right: bool, y: f64, which: WhichTouch) -> Self {
        let end = segment.end().y;
        Self { start, end, right, y, which, height_bound: end }
    }

    /// Queues the next event of a pair, and returns whether the scan stops at it.
    fn pass(&mut self, pair: &mut ScanPair, events: &mut EventQueue) -> bool {
        self.height_bound = self.height_bound.min(pair.end);

        // TODO: there's a choice to be made here: do we distinguish in the
        // event queue between actual intersections and near-touches? For
        // now, no. We will distinguish them in handle_intersection
        if let Some(touch) = pair.touch
            && let Some(int_y) = choose_cross_height(touch, self.y, self.which)
            // We only keep intersections that happen before the end
            // of a segment. This is allowed because the ordering
            // invariants are closed and so they won't be violated right
            // at the end. And keeping out intersections-at-the-end
            // out works better with the boundary conditions of
            // [CurveOrder::entry_at].
            && int_y < self.end
            && int_y < pair.end
        {
            // Craft patch (scan memo): an event that is still in the queue is
            // not queued again.
            if int_y <= self.y || pair.queued != Some(int_y) {
                // The segment on the left comes first for a crossing, and second
                // for a touch.
                let crosses = matches!(touch, CurveInteraction::Cross(..));
                let (left, right) = if crosses == self.right {
                    (self.start, pair.other)
                } else {
                    (pair.other, self.start)
                };
                events.push(IntersectionEvent { y: int_y, left, right });
                pair.queued = Some(int_y);
            }
            self.height_bound = self.height_bound.min(int_y);
        }

        matches!(pair.first, Some((y1, Order::Left)) if y1 >= self.height_bound)
    }
}

/// Craft patch (scan memo): the pairs that the last scan from each segment compared,
/// in the order of the sweep line.
///
/// A scan does not stop at segments that run along its start, so each scan from a
/// segment in a bundle of coincident segments passes the whole bundle, and the
/// crossings of the bundle start such scans again and again. The next scan from
/// the same segment meets mostly the same segments in the same order, so it reads
/// its pairs from this list one after the other. Only long scans are kept.
#[derive(Clone, Debug, Default)]
struct ScanMemo {
    /// The lists, by the segment a scan started from and whether it went right.
    lists: FxHashMap<(SegIdx, bool), Vec<ScanPair>>,
    /// The number of pairs that `lists` have room for.
    stored: usize,
    /// The list of the last scan like the one that is running, and where in it the
    /// running scan is.
    previous: Vec<ScanPair>,
    cursor: usize,
    /// The list of the running scan.
    current: Vec<ScanPair>,
    #[cfg(test)]
    off: bool,
    /// The number of pairs that scans compared, and that they read from a list.
    #[cfg(test)]
    compared: usize,
    #[cfg(test)]
    read: usize,
}

/// The fewest pairs a scan has to compare for its list to be kept.
const MIN_SCAN_MEMO: usize = if cfg!(test) { 2 } else { 16 };

/// The most pairs that all the lists together have room for, about 130 MB of them.
const MAX_SCAN_MEMO: usize = if cfg!(test) { 1 << 12 } else { 1 << 20 };

/// How many segments that left the line, or moved past the scan's start, a scan
/// steps over in the list to find the next one it meets.
const SCAN_MEMO_LOOKAHEAD: usize = 16;

impl ScanMemo {
    /// Starts a scan from `start`, and returns whether the last such scan left a list.
    fn begin(&mut self, start: SegIdx, right: bool) -> bool {
        self.current.clear();
        self.cursor = 0;
        self.previous.clear();
        #[cfg(test)]
        if self.off {
            return false;
        }
        if self.lists.is_empty() {
            return false;
        }
        let Some(list) = self.lists.remove(&(start, right)) else {
            return false;
        };
        self.stored -= list.capacity();
        self.previous = list;
        true
    }

    /// What the last scan found out about `other`, when that still holds at `y`.
    fn next(&mut self, other: SegIdx, y: f64) -> Option<ScanPair> {
        let rest = self.previous.get(self.cursor..)?;
        let at = rest
            .iter()
            .take(SCAN_MEMO_LOOKAHEAD)
            .position(|pair| pair.other == other)?;
        self.cursor += at + 1;
        let pair = rest[at];
        pair.holds_at(y).then_some(pair)
    }

    /// Passes the segments of `line` that are the next ones in the list, in the same order,
    /// while what the list says about them still holds. Returns how many it passed and
    /// whether the scan stops there.
    fn pass_same<'a>(
        &mut self,
        line: impl Iterator<Item = &'a SegmentOrderEntry>,
        scan: &mut Scan,
        events: &mut EventQueue,
    ) -> (usize, bool) {
        let rest = self.previous.get(self.cursor..).unwrap_or_default();
        let mut passed = 0;
        let mut stop = false;
        for (entry, pair) in line.zip(rest) {
            if stop || pair.other != entry.seg || !pair.holds_at(scan.y) {
                break;
            }
            let mut pair = *pair;
            stop = scan.pass(&mut pair, events);
            self.current.push(pair);
            passed += 1;
        }
        self.cursor += passed;
        (passed, stop)
    }

    /// Adds a pair to the list of the running scan.
    fn keep(&mut self, pair: ScanPair) {
        if pair.until.is_some() {
            self.current.push(pair);
        }
    }

    /// Ends the scan from `start`.
    fn finish(&mut self, start: SegIdx, right: bool) {
        #[cfg(test)]
        if self.off {
            return;
        }
        if self.current.len() < MIN_SCAN_MEMO {
            return;
        }
        // The buffer can be left over from a longer scan.
        if self.current.capacity() > 2 * self.current.len() {
            self.current.shrink_to_fit();
        }
        if self.stored + self.current.capacity() <= MAX_SCAN_MEMO {
            self.stored += self.current.capacity();
            let list = std::mem::replace(&mut self.current, std::mem::take(&mut self.previous));
            self.lists.insert((start, right), list);
        }
    }

    /// Drops the lists of a segment that left the sweep line.
    fn forget(&mut self, seg: SegIdx) {
        if self.lists.is_empty() {
            return;
        }
        for right in [false, true] {
            if let Some(list) = self.lists.remove(&(seg, right)) {
                self.stored -= list.capacity();
            }
        }
    }
}

/// Encapsulates the state of the sweep-line algorithm and allows iterating over sweep lines.
#[derive(Clone, Debug)]
pub struct Sweeper<'a> {
    y: f64,
    eps: f64,
    correctness: Correctness,
    pub(crate) line: SegmentOrder,
    events: EventQueue,
    segments: &'a Segments,

    horizontals: Vec<SegIdx>,

    // The collection of segments that we know need to be given explicit
    // positions in the current sweep line.
    //
    // These include:
    // - any segments that changed order with any other segments
    // - any segments that entered or exited
    //
    // These segments are identified by their index in the current order, so that
    // it's fast to find them. It means that we need to do some fixing-up of indices after
    // inserting all the new segments.
    segs_needing_positions: Vec<usize>,
    changed_intervals: Vec<ChangedInterval>,

    comparisons: RefCell<ComparisonCache>,
    conservative_comparisons: RefCell<ComparisonCache>,

    // Craft patch (coincident touch rescan): the (segment, scans right) pairs
    // whose touch-event scan in `handle_intersection` already ran at the
    // current `y` with the current sweep-line order. A scan reads only the
    // order, `y` and the segments, so running it again before the order
    // changes pushes only events it already pushed. Exact copies of a shape
    // queue a touch event for every pair of coincident segments, and each one
    // used to scan the whole bundle in both directions.
    touch_scans: rustc_hash::FxHashSet<(SegIdx, bool)>,
    scan_memo: ScanMemo,
    #[cfg(test)]
    touch_scan_count: usize,
    #[cfg(test)]
    repeat_span_visits: u64,
    // Craft patch (work limit): the most work that `next_line` lets the sweep
    // do, and whether it stopped there. The work is the segment comparisons,
    // which the two caches count, plus `position_checks`: the segment positions
    // checked against horizontal segments and contour endpoints while finding
    // the changed intervals, with n log2 n more for sorting a sweep line's n
    // horizontal segments. `segments_passed` counts the segments that linear
    // searches of the sweep line step over without comparing them, and the
    // entries that the binary searches for a segment's position probe; each
    // `SEGMENTS_PASSED_PER_UNIT` of them counts as one unit of work.
    // `range_horizontals` counts the horizontal segments that the steps of a
    // `SweepLineRange` visit; a range borrows the sweeper, so it is a `Cell`,
    // and so is `range_stopped`, which records that a range step passed the limit.
    work_limit: Option<u64>,
    stopped_at_work_limit: bool,
    position_checks: u64,
    segments_passed: u64,
    range_horizontals: Cell<u64>,
    range_stopped: Cell<bool>,
    // Craft patch (removal scan): how many positions `scan_for_removal` looked at,
    // and how many times it started the intersection scans.
    #[cfg(test)]
    removal_scan_steps: usize,
    #[cfg(test)]
    removal_scans: usize,
}

impl<'segs> Sweeper<'segs> {
    /// Creates a new sweeper for a collection of segments, and with a
    /// given tolerance.
    ///
    /// The really correct mode doesn't actually change any of the
    /// output orders, but it does emit extra events whenever lines
    /// touch without crossing.
    ///
    /// An `eps` that is NaN, infinite, not positive, or below `64 * f64::EPSILON`
    /// times the segments' largest coordinate magnitude is replaced by that value.
    /// No error is returned for it; [`crate::binary_op_with_eps`] returns
    /// [`crate::Error::InvalidEps`] for an invalid `eps` instead.
    pub fn new_with_correctness(
        segments: &'segs Segments,
        eps: f64,
        correctness: Correctness,
    ) -> Self {
        let eps = segments.usable_eps(eps);
        let events = EventQueue::default();
        Sweeper {
            eps,
            line: SegmentOrder::new(segments.len()),
            correctness,
            y: events.next_y(segments).unwrap_or(f64::INFINITY),
            events,
            segments,
            segs_needing_positions: Vec::new(),
            changed_intervals: Vec::new(),
            horizontals: Vec::new(),
            comparisons: RefCell::new(ComparisonCache::new(eps, eps / 2.0)),
            conservative_comparisons: RefCell::new(ComparisonCache::new(4.0 * eps, eps / 2.0)),
            touch_scans: rustc_hash::FxHashSet::default(),
            scan_memo: ScanMemo::default(),
            #[cfg(test)]
            touch_scan_count: 0,
            #[cfg(test)]
            repeat_span_visits: 0,
            work_limit: None,
            stopped_at_work_limit: false,
            position_checks: 0,
            segments_passed: 0,
            range_horizontals: Cell::new(0),
            range_stopped: Cell::new(false),
            #[cfg(test)]
            removal_scan_steps: 0,
            #[cfg(test)]
            removal_scans: 0,
        }
    }

    /// Creates a new sweeper for a collection of segments, and with a
    /// given tolerance.
    pub fn new(segments: &'segs Segments, eps: f64) -> Self {
        Self::new_with_correctness(segments, eps, Correctness::GoodEnough)
    }

    /// Limits the work the sweep may do.
    ///
    /// The work is the number of segment comparisons plus the number of segment
    /// positions checked against horizontal segments and contour endpoints while
    /// finding a sweep line's changed intervals, plus n log2 n for sorting the n
    /// horizontal segments of a sweep line, plus one unit for every 16 segments
    /// that linear searches of the sweep line step over without comparing them
    /// or that binary searches for a segment's position probe,
    /// plus the horizontal segments that each step of a [`SweepLineRange`]
    /// visits. A caller stops processing a range once
    /// [`SweepLineRange::work_limit_exceeded`] returns `true`.
    /// Once the sweep has done more than `limit`,
    /// [`Sweeper::next_line`] returns `None` and
    /// [`Sweeper::work_limit_exceeded`] returns `true`. The sweep checks the limit
    /// between events and between the comparisons and position checks that find a
    /// sweep line's changed intervals, so it can pass the limit by the comparisons
    /// and searches of one event, which grow with the number of segments in the
    /// sweep line. It
    /// never returns a sweep line once it has passed the limit. It stops partway
    /// through a sweep line, so its output is incomplete, and it stays stopped if
    /// the limit is raised afterwards.
    pub fn set_work_limit(&mut self, limit: u64) {
        self.work_limit = Some(limit);
    }

    /// Returns `true` if the sweep has done more work than the limit given to
    /// [`Sweeper::set_work_limit`], or has stopped at that limit.
    pub fn work_limit_exceeded(&self) -> bool {
        self.stopped_at_work_limit
            || self.range_stopped.get()
            || self.work_limit.is_some_and(|limit| self.work() > limit)
    }

    /// Returns `true`, and keeps the sweep stopped, once the work limit is exceeded.
    fn stop_at_work_limit(&mut self) -> bool {
        self.stopped_at_work_limit = self.work_limit_exceeded();
        self.stopped_at_work_limit
    }

    /// The work done so far: the segment comparisons, cached or not, the
    /// position checks, the segments that linear searches passed, the entries
    /// that position searches probed, and the horizontal segments that range
    /// steps visited.
    fn work(&self) -> u64 {
        let calls = self.comparisons.borrow().calls;
        calls
            .saturating_add(self.conservative_comparisons.borrow().calls)
            .saturating_add(self.position_checks)
            .saturating_add(self.segments_passed / SEGMENTS_PASSED_PER_UNIT)
            .saturating_add(self.range_horizontals.get())
    }

    /// Counts `n` horizontal segments visited by a step of a [`SweepLineRange`],
    /// and keeps the sweep stopped once that passes the work limit, so raising
    /// the limit afterwards does not resume it.
    pub(crate) fn count_range_horizontals(&self, n: usize) {
        let total = self.range_horizontals.get().saturating_add(n as u64);
        self.range_horizontals.set(total);
        if self.work_limit_exceeded() {
            self.range_stopped.set(true);
        }
    }

    /// Finds `seg_idx` on the sweep line, counting the entries the binary search probes.
    fn find_position(&mut self, seg_idx: SegIdx) -> Option<usize> {
        let (pos, probes) = self.line.position_with_probes(seg_idx);
        self.segments_passed = self.segments_passed.saturating_add(probes);
        pos
    }

    /// Counts one position check and returns `true`, stopping the sweep, once
    /// the work limit is exceeded.
    fn check_position(&mut self) -> bool {
        self.position_checks = self.position_checks.saturating_add(1);
        self.stop_at_work_limit()
    }

    fn compare_segments(&self, i: SegIdx, j: SegIdx) -> RefMut<'_, CurveOrder> {
        RefMut::map(self.comparisons.borrow_mut(), |c| {
            c.compare_non_horizontal_segments(self.segments, i, j)
        })
    }

    fn compare_segments_conservatively(&self, i: SegIdx, j: SegIdx) -> RefMut<'_, CurveOrder> {
        RefMut::map(self.conservative_comparisons.borrow_mut(), |c| {
            c.compare_non_horizontal_segments(self.segments, i, j)
        })
    }

    /// Returns true if segments `i` and `j` start at the same point and the sweep line is at
    /// that point.
    ///
    /// Every pair of segments that start at one point compares "ish" there, so a scan or an
    /// insertion search from one of them passes all the others. Comparisons of such pairs made
    /// at that point are not stored, so `n` segments that start at one point and do not cross
    /// later store `O(n)` comparisons instead of `O(n^2)`. A comparison made at a later crossing
    /// is stored as usual.
    fn start_together_here(&self, i: SegIdx, j: SegIdx, y: f64) -> bool {
        let start = self.segments[i].start();
        start.y == y && start == self.segments[j].start()
    }

    /// Craft patch (scan memo): counts the two comparisons that each of `pairs` pairs read
    /// from a list stands for, so the sweep's work does not depend on the lists.
    fn count_comparisons(&mut self, pairs: usize) {
        for cache in [&mut self.comparisons, &mut self.conservative_comparisons] {
            let calls = &mut cache.get_mut().calls;
            *calls = calls.saturating_add(pairs as u64);
        }
        #[cfg(test)]
        {
            self.scan_memo.read += pairs;
        }
    }

    /// Compares `i` with `j`, which is right of it, for a scan at height `y`. `other` is the
    /// one of the two that the scan did not start from. Also returns whether the result was
    /// read from the last scan's list.
    fn scan_pair(&mut self, i: SegIdx, j: SegIdx, other: SegIdx, y: f64) -> (ScanPair, bool) {
        if let Some(pair) = self.scan_memo.next(other, y) {
            self.count_comparisons(1);
            return (pair, true);
        }
        #[cfg(test)]
        {
            self.scan_memo.compared += 1;
        }
        let (touch, first, until) = self.scan_comparison(i, j, y);
        let end = self.segments[other].end().y;
        (ScanPair { other, end, from: y, until, touch, first, queued: None }, false)
    }

    /// Returns the next touch of `i` and `j` after `y`, the end and the order of the first
    /// interval of their conservative order that ends after `y`, and the height before which
    /// both stay the same. The height is `None` for a comparison that is not stored.
    fn scan_comparison(
        &self,
        i: SegIdx,
        j: SegIdx,
        y: f64,
    ) -> (Option<CurveInteraction>, Option<(f64, Order)>, Option<f64>) {
        if self.start_together_here(i, j, y) {
            let touch = self
                .comparisons
                .borrow_mut()
                .with_order(self.segments, i, j, |c| c.next_touch_after(y));
            let first =
                self.conservative_comparisons
                    .borrow_mut()
                    .with_order(self.segments, i, j, |c| c.iter().find(|(_, y1, _)| *y1 > y));
            return (touch, first.map(|(_, y1, order)| (y1, order)), None);
        }

        let (touch, touch_until) = {
            let order = self.compare_segments(i, j);
            let touch = order.next_touch_after(y);
            // Craft patch (scan memo): the next touch stays the same within one interval of the
            // order, except for a crossing reported at the height asked for.
            let until = match (touch, order.iter().find(|(_, y1, _)| *y1 > y)) {
                (Some(CurveInteraction::Cross(y0, y1)), _) if y0 == y && y1 == y => y,
                (_, Some((y0, y1, _))) if y0 <= y => y1,
                _ => y,
            };
            (touch, until)
        };
        let first = self
            .compare_segments_conservatively(i, j)
            .iter()
            .find(|(_, y1, _)| *y1 > y)
            .map(|(_, y1, order)| (y1, order));
        let until = first.map_or(y, |(y1, _)| y1.min(touch_until));
        (touch, first, Some(until))
    }

    // Craft patch (repeated intersection): the key under which `next_line`
    // records a handled intersection event. It holds the pair, the positions
    // of both segments in the sweep line, and a 64-bit SipHash of the segments
    // from one of those positions to the other, in order. The hash keeps each
    // key the same size however many segments lie between the pair. The
    // position searches and the segments hashed count toward the work limit.
    #[cfg(test)]
    fn repeat_key(&mut self, left: SegIdx, right: SegIdx) -> RepeatKey {
        let left_pos = self.find_position(left);
        let right_pos = self.find_position(right);
        self.repeat_key_at(left, right, left_pos, right_pos)
    }

    fn repeat_key_at(&mut self, left: SegIdx, right: SegIdx, left_pos: Option<usize>, right_pos: Option<usize>) -> RepeatKey {
        use std::hash::{Hash, Hasher};

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        if let (Some(a), Some(b)) = (left_pos, right_pos) {
            let hashed = u64::try_from(a.abs_diff(b)).unwrap_or(u64::MAX).saturating_add(1);
            self.segments_passed = self.segments_passed.saturating_add(hashed);
            for entry in self.line.segs.range(a.min(b)..=a.max(b)) {
                #[cfg(test)]
                {
                    self.repeat_span_visits += 1;
                }
                entry.seg.hash(&mut hasher);
            }
        }
        (left, right, left_pos, right_pos, hasher.finish())
    }

    /// Moves the sweep forward, returning the next sweep line.
    ///
    /// Returns `None` when sweeping is complete.
    pub fn next_line<'slf, 'buf>(
        &'slf mut self,
        bufs: &'buf mut SweepLineBuffers,
    ) -> Option<SweepLine<'buf, 'slf, 'segs>> {
        // Craft patch (work limit): a sweep past its work limit stops here, and
        // also partway through a sweep line, since one line of stacked or nearly
        // coincident segments can take billions of comparisons. The sweep's
        // state is left half updated, so every later call returns `None` too.
        if self.stop_at_work_limit() {
            return None;
        }

        self.check_invariants();

        let y = self.events.next_y(self.segments)?;
        debug_assert!(y >= self.y);
        self.advance(y);
        self.check_invariants();

        // Process all the enter events at this y.
        {
            let enters = self.events.entrances_at_y(&y, self.segments);
            for (enter_y, idx) in enters {
                debug_assert_eq!(enter_y, &y);
                if self.stop_at_work_limit() {
                    return None;
                }
                self.handle_enter(*idx);
                self.check_invariants();
            }
        }

        // Process all the exit events.
        {
            let exits = self.events.exits_at_y(&y, self.segments);
            // Craft patch (removal scan): the sweep line's positions do not
            // change while exits are handled, so the runs of ended segments
            // found for one exit also serve the others.
            let mut ended_runs = EndedRuns::default();
            for (exit_y, idx) in exits {
                debug_assert_eq!(exit_y, &y);
                if self.stop_at_work_limit() {
                    return None;
                }
                self.handle_exit(*idx, &mut ended_runs);
                self.check_invariants();
            }
        }

        // Process all the intersection events at this y.
        //
        // Craft patch (repeated intersection): when nearly coincident segments
        // do not compare transitively, handling one pair can queue another
        // pair at this same y again, and the pairs can cycle forever through
        // the same positions. A pair is handled at most once per y for each
        // arrangement of the sweep line from one segment of the pair to the
        // other (see `repeat_key`). When the segments between the pair change,
        // the key changes and `handle_intersection` checks them again. A
        // repeat of the same arrangement is queued again at the pair's next
        // order change instead, if that comes before both ends.
        let mut handled = FxHashSet::default();
        #[cfg(test)]
        let mut events_at_y = 0usize;
        while let Some(intersection) = self.events.next_intersection_at_y(y) {
            if self.stop_at_work_limit() {
                return None;
            }
            #[cfg(test)]
            {
                events_at_y += 1;
                let n = self.segments.len();
                assert!(
                    events_at_y <= n.saturating_pow(4),
                    "{events_at_y} intersection events at y={y:?} for {n} segments"
                );
            }
            let (left, right) = (intersection.left, intersection.right);
            let left_idx = self.find_position(left).unwrap();
            let right_idx = self.find_position(right).unwrap();
            if left_idx < right_idx && !handled.insert(self.repeat_key_at(left, right, Some(left_idx), Some(right_idx))) {
                let next_y = self
                    .compare_segments(left, right)
                    .iter()
                    .map(|(_, end, _)| end)
                    .find(|end| *end > y);
                if let Some(next_y) = next_y
                    && next_y < self.segments[left].end().y
                    && next_y < self.segments[right].end().y
                {
                    self.events.push(IntersectionEvent {
                        y: next_y,
                        left,
                        right,
                    });
                }
                continue;
            }
            self.handle_intersection(left, right, left_idx, right_idx);
            self.check_invariants();
        }

        // Craft patch (work limit): finding the changed intervals compares
        // segments too, so the sweep can stop before or during it.
        if self.stop_at_work_limit() || !self.compute_changed_intervals() {
            return None;
        }
        Some(SweepLine {
            state: self,
            next_changed_interval: 0,
            bufs,
        })
    }

    fn advance(&mut self, y: f64) {
        // All the exiting segments should be in segs_needing_positions, so find them all and remove them.
        self.segs_needing_positions
            .retain(|idx| self.line.segs[*idx].exit && self.line.segs[*idx].old_seg.is_none());

        // Reset the state flags for all segments. All segments with non-trivial state flags should
        // belong to the changed intervals. This needs to go before we remove the exiting segments,
        // because that messes up the indices.
        for r in self.changed_intervals.drain(..) {
            for seg in self.line.segs.range_mut(r.segs) {
                seg.reset_state();
            }
        }

        // Remove the exiting segments in reverse order, so the indices stay good.
        self.segs_needing_positions.sort();
        self.segs_needing_positions.dedup();
        for &idx in self.segs_needing_positions.iter().rev() {
            let entry = self.line.segs.remove(idx);
            self.scan_memo.forget(entry.seg);
        }
        self.y = y;
        // Craft patch (comparison cache size): the sweep line holds no
        // segment that ends above `y`, so their cached pairs are dropped.
        self.comparisons.get_mut().evict_ended(self.segments, y);
        self.conservative_comparisons
            .get_mut()
            .evict_ended(self.segments, y);
        self.segs_needing_positions.clear();
        self.horizontals.clear();
        self.touch_scans.clear();
    }

    fn intersection_scan_right(&mut self, start_idx: usize, which: WhichTouch) {
        let seg_idx = self.line.seg(start_idx);
        let y = self.y;

        // We're allowed to take a potentially-smaller height bound by taking
        // into account the current queue. A larger height bound is still ok,
        // just a little slower.
        let seg = &self.segments[seg_idx];
        // Looking explicitly at the ending `y` coordinate is more reliable than
        // checking `is_exit`, because this method can get called before exits
        // get processed. (TODO: do we actually need to store exit and enter
        // as separate states? Can't we just always look at the position?)
        if seg.end().y == y {
            return;
        }
        let mut scan = Scan::new(seg_idx, seg, true, y, which);
        // Craft patch (scan memo): whether the last pair was read from the list,
        // so the next segments may be the next ones in the list too.
        let mut as_before = self.scan_memo.begin(seg_idx, true);

        // Craft patch (scan runs): when the next segment ends at `y`, the run
        // of segments that end at `y` is stepped over with one pass of the
        // tree iterator, instead of one indexed lookup per segment. Such a segment is not a barrier for the
        // far-apart `break` below, because it leaves the line at `y`.
        let len = self.line.segs.len();
        let segments = self.segments;
        let mut next = start_idx + 1;
        while next < len {
            if as_before {
                let (passed, stop) =
                    self.scan_memo.pass_same(self.line.segs.range(next..), &mut scan, &mut self.events);
                self.count_comparisons(passed);
                next += passed;
                if stop || next >= len {
                    break;
                }
            }
            let mut other_idx = self.line.seg(next);
            if segments[other_idx].end().y == y {
                let passed = self
                    .line
                    .segs
                    .range(next..)
                    .take_while(|entry| segments[entry.seg].end().y == y)
                    .count();
                self.segments_passed = self.segments_passed.saturating_add(passed as u64);
                next += passed;
                if next >= len {
                    break;
                }
                other_idx = self.line.seg(next);
            }
            next += 1;
            let other = &self.segments[other_idx];

            // Our basic comparisons use eps tolerance and eps/2 accuracy, so if
            // our max_x is 1.5 eps less than their min_x then we're guaranteed
            // to always compare Order::Left of them.
            if seg.max_x() + 2.0 * self.eps < other.min_x() {
                break;
            }

            let (mut pair, read) = self.scan_pair(seg_idx, other_idx, other_idx, y);
            let stop = scan.pass(&mut pair, &mut self.events);
            self.scan_memo.keep(pair);
            if stop {
                break;
            }
            as_before = read;
        }
        self.scan_memo.finish(seg_idx, true);
    }

    // This is basically the same as `intersection_scan_right`, so maybe it's worth combining them.
    fn intersection_scan_left(&mut self, start_idx: usize, which: WhichTouch) {
        let seg_idx = self.line.seg(start_idx);
        let y = self.y;

        let seg = &self.segments[seg_idx];
        if seg.end().y == y {
            return;
        }
        let mut scan = Scan::new(seg_idx, seg, false, y, which);
        let mut as_before = self.scan_memo.begin(seg_idx, false);

        // Craft patch (scan runs): see `intersection_scan_right`.
        let segments = self.segments;
        let mut next = start_idx;
        while next > 0 {
            if as_before {
                let (passed, stop) =
                    self.scan_memo.pass_same(self.line.segs.range_rev_to(next), &mut scan, &mut self.events);
                self.count_comparisons(passed);
                next -= passed;
                if stop || next == 0 {
                    break;
                }
            }
            let mut other_idx = self.line.seg(next - 1);
            if segments[other_idx].end().y == y {
                let passed = self
                    .line
                    .segs
                    .range_rev_to(next)
                    .take_while(|entry| segments[entry.seg].end().y == y)
                    .count();
                self.segments_passed = self.segments_passed.saturating_add(passed as u64);
                next -= passed;
                if next == 0 {
                    break;
                }
                other_idx = self.line.seg(next - 1);
            }
            next -= 1;
            let other = &self.segments[other_idx];

            if seg.min_x() - 2.0 * self.eps > other.max_x() {
                break;
            }

            let (mut pair, read) = self.scan_pair(other_idx, seg_idx, other_idx, y);
            let stop = scan.pass(&mut pair, &mut self.events);
            self.scan_memo.keep(pair);
            if stop {
                break;
            }
            as_before = read;
        }
        self.scan_memo.finish(seg_idx, false);
    }

    fn scan_for_removal(&mut self, pos: usize, ended_runs: &mut EndedRuns) {
        // Craft patch (removal scan): segments that end at this y stay in the
        // sweep line until `advance`, and a scan from one of them returns at
        // once. The scans start from the nearest segment left of `pos` that
        // does not end here, so the live segments on both sides of the gap
        // are compared. When there is none, nothing on the left can cross.
        //
        // The scans skip every segment that ends at this y, so while the
        // positions do not change, a scan from the same segment finds the
        // same pairs. `ended_runs` records the starts already scanned.
        let y = self.y;
        let mut live = None;
        let mut i = pos;
        while i > 0 {
            i -= 1;
            #[cfg(test)]
            {
                self.removal_scan_steps += 1;
            }
            // Each entry the scan visits counts toward the work limit.
            self.segments_passed = self.segments_passed.saturating_add(1);
            if let Some(run_live) = ended_runs.live_before(i) {
                live = run_live;
                break;
            }
            if self.segments[self.line.seg(i)].end().y != y {
                live = Some(i);
                break;
            }
        }
        let scanned = match ended_runs.0.entry(live) {
            Entry::Occupied(mut run) => {
                let end = run.get_mut();
                *end = (*end).max(pos);
                true
            }
            Entry::Vacant(run) => {
                run.insert(pos);
                false
            }
        };
        if !scanned && let Some(start) = live {
            #[cfg(test)]
            {
                self.removal_scans += 1;
            }
            self.intersection_scan_right(start, WhichTouch::Mid);
            self.intersection_scan_left(start, WhichTouch::Mid);
        }
    }

    fn insert(&mut self, pos: usize, seg: SegmentOrderEntry) {
        self.line.insert(pos, seg);
        self.intersection_scan_right(pos, WhichTouch::Mid);
        self.intersection_scan_left(pos, WhichTouch::Mid);
    }

    fn handle_enter(&mut self, seg_idx: SegIdx) {
        let new_seg = &self.segments[seg_idx];

        if new_seg.is_horizontal() {
            self.horizontals.push(seg_idx);
            return;
        }

        // Do we have a contour neighbor? If so, use it for the initial position
        // (which may be adjusted by intersections later). If the contour neighbor
        // ends here, we just take their slot. If the contour neighbor starts here,
        // we take a neighboring slot.
        let contour_prev_idx = if self.segments.positively_oriented(seg_idx) {
            self.segments.contour_prev(seg_idx)
        } else {
            self.segments.contour_next(seg_idx)
        };

        let mut pos = None;
        if let Some(contour_prev_idx) = contour_prev_idx {
            let contour_prev = &self.segments[contour_prev_idx];
            if contour_prev.start().y < self.y {
                let pos = self.find_position(contour_prev_idx).unwrap();
                debug_assert!(contour_prev.end() == new_seg.start());
                self.handle_contour_continuation(seg_idx, new_seg, pos);
                return;
            } else if let Some(contour_prev_pos) = self.find_position(contour_prev_idx) {
                // Both of us entered on this sweep-line.
                debug_assert!(contour_prev.start() == new_seg.start());
                pos = match self
                    .compare_segments(seg_idx, contour_prev_idx)
                    .order_after(self.y)
                {
                    Order::Left => Some(contour_prev_pos),
                    Order::Right => Some(contour_prev_pos + 1),
                    Order::Ish => {
                        // Maybe this is overkill, but it gives better results for our snapshot
                        // tests (which admittedly have a very large "ish" parameter). If two
                        // segments enter at the same `y` and they are always close to one another,
                        // choose their ordering according to their average slope. We could also
                        // go by the initial slope, but that's less numerically stable.
                        let diff = new_seg.end().to_kurbo() - new_seg.start().to_kurbo();
                        let contour_prev_diff =
                            contour_prev.end().to_kurbo() - contour_prev.start().to_kurbo();
                        // Assuming the y-diffs are non-negative, this is basically
                        // `if diff.x / diff.y < contour_prev_diff.x / contour_prev_diff.y`
                        if diff.x * contour_prev_diff.y < contour_prev_diff.x * diff.y {
                            Some(contour_prev_pos)
                        } else {
                            Some(contour_prev_pos + 1)
                        }
                    }
                };
            }
        }

        let pos = pos.unwrap_or_else(|| {
            self.line.insertion_idx(
                self.y,
                self.segments,
                seg_idx,
                &mut self.comparisons.borrow_mut(),
            )
        });

        let mut entry = SegmentOrderEntry::new(seg_idx, self.segments, self.eps);
        entry.enter = true;
        entry.exit = false;
        self.insert(pos, entry);
        self.add_seg_needing_position(pos, true);
    }

    fn add_seg_needing_position(&mut self, pos: usize, insert: bool) {
        // Fix up the index of any other segments that we got inserted before
        // (at this point, segs_needing_positions only contains newly-inserted
        // segments, and it's sorted increasing).
        //
        // We sorted all the to-be-inserted segments by horizontal position
        // before inserting them, so we expect these two loops to be short most
        // of the time.
        if insert {
            for other_pos in self.segs_needing_positions.iter_mut().rev() {
                if *other_pos >= pos {
                    *other_pos += 1;
                } else {
                    break;
                }
            }
        }
        let insert_pos = self
            .segs_needing_positions
            .iter()
            .rposition(|p| *p < pos)
            .map(|p| p + 1)
            .unwrap_or(0);
        self.segs_needing_positions.insert(insert_pos, pos);
        debug_assert!(self.segs_needing_positions.is_sorted());
    }

    // A special case of handle-enter, in which the entering segment is
    // continuing the contour of an exiting segment.
    fn handle_contour_continuation(&mut self, seg_idx: SegIdx, seg: &Segment, pos: usize) {
        let x0 = seg.min_x();
        let x1 = seg.max_x();
        self.scan_memo.forget(self.line.segs[pos].seg);
        self.line.segs[pos].old_seg = Some(self.line.segs[pos].seg);
        self.line.segs[pos].seg = seg_idx;
        // Craft patch (sweep position).
        self.line.keys[seg_idx] = self.line.segs[pos].key;
        self.line.segs[pos].enter = true;
        self.line.segs[pos].exit = true;
        self.line.segs[pos].lower_bound = x0.min(x1) - self.eps;
        self.line.segs[pos].upper_bound = x0.max(x1) + self.eps;
        self.intersection_scan_right(pos, WhichTouch::Mid);
        self.intersection_scan_left(pos, WhichTouch::Mid);
        self.add_seg_needing_position(pos, false);
    }

    /// Marks a segment as needing to exit, but doesn't actually remove it
    /// from the sweep-line. See `SegmentOrderEntry::exit` for an explanation.
    fn handle_exit(&mut self, seg_idx: SegIdx, ended_runs: &mut EndedRuns) {
        let pos = self.find_position(seg_idx).unwrap();

        if self.line.segs[pos].old_seg == Some(seg_idx) {
            return;
        }

        // It's important that this goes before `scan_for_removal`, so that
        // the scan doesn't get confused by the segment that should be marked
        // for exit.
        self.line.segs[pos].exit = true;
        self.scan_for_removal(pos, ended_runs);
        self.segs_needing_positions.push(pos);
    }

    fn handle_intersection(&mut self, left: SegIdx, right: SegIdx, left_idx: usize, right_idx: usize) {
        if left_idx < right_idx {
            // We're going to put `left_seg` after `right_seg` in the
            // sweep line, and while doing so we need to "push" along
            // all segments that are strictly bigger than `left_seg`
            // (slight false positives are allowed; no false negatives).
            let mut to_move = vec![left_idx];
            for j in (left_idx + 1)..right_idx {
                let seg_j_entry = &self.line.segs[j];
                if seg_j_entry.will_really_exit() {
                    self.segments_passed = self.segments_passed.saturating_add(1);
                    continue;
                }

                let seg_j_idx = seg_j_entry.seg;
                let (_, y1, left_j_order) = self.compare_segments(left, seg_j_idx).entry_at(self.y);
                if left_j_order == Order::Left {
                    // Because the order isn't transitive, it's possible that
                    // we've been asked to push `seg_j` to the right of `right`,
                    // even though `seg_j` compares left of `right`. If this
                    // happens, we delay the intersection. This delay won't cause
                    // a bad ordering between `left` and `right`, because that
                    // would imply an ordering cycle
                    // (`left` < `seg_j` < `right` < `left`).
                    let (_, y2, j_right_order) =
                        self.compare_segments(seg_j_idx, right).entry_at(self.y);
                    if j_right_order == Order::Left {
                        // Craft patch (delayed intersection at an end): the
                        // delayed event is queued only when it comes before
                        // both ends, as in the scans that queue intersections.
                        // An event at an end makes `entry_at` panic.
                        let delayed_y = y1.min(y2);
                        if delayed_y < self.segments[left].end().y
                            && delayed_y < self.segments[right].end().y
                        {
                            self.events.push(IntersectionEvent {
                                y: delayed_y,
                                left,
                                right,
                            });
                        }
                        return;
                    }

                    to_move.push(j);
                }
            }

            // Keep track of segment movement. TODO: reference a more detailed write-up
            self.segs_needing_positions.extend(left_idx..=right_idx);
            for (i, entry) in self.line.segs.range_mut(left_idx..=right_idx).enumerate() {
                if entry.old_idx.is_none() {
                    entry.old_idx = Some(left_idx + i);
                }
            }

            // The order changes below, so earlier touch scans no longer stand.
            self.touch_scans.clear();

            // Remove them in reverse to make indexing easier.
            let mut removed = Vec::with_capacity(to_move.len());
            for &j in to_move.iter().rev() {
                removed.push(self.line.segs.remove(j));
                self.scan_for_removal(j, &mut EndedRuns::default());
            }

            // We want to insert them at what was previously `right_idx + 1`, but the
            // index changed because of the removal.
            let insertion_pos = right_idx + 1 - to_move.len();

            for seg in removed {
                // This is almost the same as
		// self.insert(insertion_pos, seg), except that we use
		// the "late" touching point in some
		// circumstances. The late touching point is allowed
		// here (because the removal scans above have ensured
		// the crossing invariant for everything except the
		// segment that we're "inserting").
		//
		// Choosing the late touching point ensures that our y
		// keeps moving forwards, because if our shuffling in
		// this `handle_intersection` has caused some new
		// intersection event and we choose that event's
		// latest possible `y`, that event must have strictly
		// larger `y` than our current `y` (if not, it would
		// violate the cyclic order property).
                let which = WhichTouch::Late;
                self.line.insert(insertion_pos, seg);
                self.intersection_scan_right(insertion_pos, which);
                self.intersection_scan_left(insertion_pos, which);
            }
        } else {
            // This is for handling the "touch but don't cross" case.
            // As discussed in `intersection_scan_right`, maybe we could handle
            // this with a different kind of intersection event.
            //
            // Currently, this leads to over-division for intersections
            // that were already handled.
            if self.correctness == Correctness::ReallyCorrect {
                self.segs_needing_positions.extend(right_idx..=left_idx);
            }

            // We haven't changed the order of any segments, but the "touch" event
            // we just processed might have been a witness for the crossing invariant.
            // So we need to scan, unless the same scan already ran with this order.
            if self.touch_scans.insert((right, true)) {
                #[cfg(test)]
                {
                    self.touch_scan_count += 1;
                }
                self.intersection_scan_right(right_idx, WhichTouch::Mid);
            }
            if self.touch_scans.insert((left, false)) {
                #[cfg(test)]
                {
                    self.touch_scan_count += 1;
                }
                self.intersection_scan_left(left_idx, WhichTouch::Mid);
            }
        }
    }

    // If we have a segment in a changed interval, then every other segment
    // that it compares "Ish" to should also be in that changed interval.
    #[cfg(feature = "slow-asserts")]
    fn check_changed_interval_closeness(&self) {
        let y = self.y;
        for iv in &self.changed_intervals {
            for j in iv.segs.clone() {
                let seg_j = self.line.seg(j);
                for i in 0..iv.segs.start {
                    let seg_i = self.line.seg(i);
                    let cmp = self.compare_segments(seg_i, seg_j);
                    if self.blocking_segment(i, j).is_none() {
                        assert_ne!(cmp.order_at(y), Order::Right);
                    }
                }

                for k in iv.segs.end..self.line.segs.len() {
                    let seg_k = self.line.seg(k);
                    let cmp = self.compare_segments(seg_j, seg_k);
                    if self.blocking_segment(j, k).is_none() {
                        assert_ne!(cmp.order_at(y), Order::Right);
                    }
                }
            }
        }
    }

    #[cfg(feature = "slow-asserts")]
    fn blocking_segment(&self, i: usize, j: usize) -> Option<usize> {
        let seg_i = self.line.seg(i);
        let seg_j = self.line.seg(j);
        self.line
            .segs
            .range((i + 1)..j)
            .position(|entry| {
                let mid_seg = entry.seg;
                self.compare_segments_conservatively(seg_i, mid_seg)
                    .order_at(self.y)
                    == Order::Left
                    || self
                        .compare_segments_conservatively(mid_seg, seg_j)
                        .order_at(self.y)
                        == Order::Left
            })
            .map(|idx| idx + i)
    }

    #[cfg(feature = "slow-asserts")]
    fn check_invariants(&self) {
        // Craft patch (work limit): the comparisons made by these checks do not
        // count toward the work limit.
        let calls = self.comparisons.borrow().calls;
        let conservative_calls = self.conservative_comparisons.borrow().calls;

        for seg_entry in self.line.segs.iter() {
            let seg_idx = seg_entry.seg;
            let seg = &self.segments[seg_idx];
            assert!(
                (&seg.start().y..=&seg.end().y).contains(&&self.y),
                "segment {seg:?} out of range at y={:?}",
                self.y
            );
        }

        // All segments marked as entering or exiting must be in `self.segs_needing_positions`
        for (idx, seg_entry) in self.line.segs.iter().enumerate() {
            if seg_entry.exit || seg_entry.enter {
                assert!(self.segs_needing_positions.contains(&idx));
            }
        }

        let invalid_order = self.line.find_invalid_order(
            self.y,
            self.segments,
            self.comparisons.borrow_mut().deref_mut(),
        );
        if let Some(order) = invalid_order {
            // There are two cases in which we allow invalid orders:
            // - if there's an intersection event queued exactly at this `y` value.
            // - if there's some "blocking" segment between the two segments
            //   with invalid orders.
            let has_matching_event = self
                .events
                .intersection
                .iter()
                .take_while(|ev| ev.y == self.y)
                .any(|ev| ev.left == order.0 && ev.right == order.1);

            let left_idx = self.line.position(order.0).unwrap();
            let right_idx = self.line.position(order.1).unwrap();
            let has_blocking_segment = self.blocking_segment(left_idx, right_idx).is_some();
            if !has_matching_event && !has_blocking_segment {
                dbg!(&self.line);
                panic!("invalid order {order:?}");
            }
        }

        for i in 0..self.line.segs.len() {
            if self.line.is_exit(i) {
                continue;
            }
            for j in (i + 1)..self.line.segs.len() {
                if self.line.is_exit(j) {
                    continue;
                }
                let segi = self.line.seg(i);
                let segj = self.line.seg(j);

                let touch = self.compare_segments(segi, segj).next_touch_after(self.y);
                if let Some(y_int) =
                    touch.and_then(|touch| choose_cross_height(touch, self.y, WhichTouch::Late))
                {
                    let is_cross = matches!(touch, Some(CurveInteraction::Cross(..)));
                    if y_int >= self.y && is_cross {
                        // Find an event between i and j.
                        let is_between = |idx: SegIdx| -> bool {
                            self.line
                                .position(idx)
                                .is_some_and(|pos| i <= pos && pos <= j)
                        };
                        let has_exit_witness = self
                            .line
                            .segs
                            .range(i..=j)
                            .any(|seg_entry| self.segments[seg_entry.seg].end().y <= y_int);

                        let has_intersection_witness = self.events.intersection.iter().any(|ev| {
                            let is_between = is_between(ev.left) && is_between(ev.right);
                            let before_y = ev.y <= y_int;
                            is_between && before_y
                        });
                        let has_witness = has_exit_witness || has_intersection_witness;
                        let has_blocking_segment = self.blocking_segment(i, j).is_some();
                        assert!(
                            has_witness || has_blocking_segment,
                            "segments {:?} and {:?} cross at {:?}, but there is no witness. y={}, intersections={:?}, line={:?}",
                            self.line.segs[i].seg,
                            self.line.segs[j].seg,
                            y_int,
                            self.y,
                            self.events.intersection,
                            // Craft patch (clippy lints): the format arguments are taken by reference already.
                            self.line,
                        );
                    }
                }
            }
        }

        self.check_changed_interval_closeness();

        self.comparisons.borrow_mut().calls = calls;
        self.conservative_comparisons.borrow_mut().calls = conservative_calls;
    }

    #[cfg(not(feature = "slow-asserts"))]
    fn check_invariants(&self) {}

    /// Craft patch (work limit): returns `false`, leaving the changed intervals
    /// incomplete, if the sweep passes its work limit.
    fn compute_horizontal_changed_intervals(&mut self) -> bool {
        // Sorting the n horizontal segments counts as n log2 n position checks,
        // and the sweep stops before the sort once that passes the work limit.
        let n = self.horizontals.len() as u64;
        let sort_work = n.saturating_mul(n.checked_ilog2().map_or(0, u64::from));
        self.position_checks = self.position_checks.saturating_add(sort_work);
        if self.stop_at_work_limit() {
            return false;
        }
        self.horizontals
            .sort_by_key(|seg_idx| CheapOrderedFloat::from(self.segments[*seg_idx].start().x));
        let mut last_end = f64::NEG_INFINITY;

        let segments = self.segments;
        for idx in 0..self.horizontals.len() {
            let seg_idx = self.horizontals[idx];
            let seg = &segments[seg_idx];

            // Find the index of some segment that might overlap with this
            // horizontal segment, but the index before definitely doesn't.
            let mut probes = 0u64;
            let start_idx = self.line.segs.partition_point(|other_entry| {
                probes += 1;
                let other_seg = &self.segments[other_entry.seg];

                other_seg.upper(self.y, self.eps) + self.eps <= seg.start().x
            });
            self.position_checks = self.position_checks.saturating_add(probes);
            if self.stop_at_work_limit() {
                return false;
            }

            let mut end_idx = start_idx;
            for j in start_idx..self.line.segs.len() {
                if self.check_position() {
                    return false;
                }
                let other_entry = &mut self.line.segs[j];
                let other_seg = &self.segments[other_entry.seg];

                if other_seg.lower(self.y, self.eps) - self.eps <= seg.end().x {
                    // Ensure that every segment in the changed interval has `old_idx` set;
                    // see also `compute_changed_intervals`.
                    self.line.segs[j].set_old_idx_if_unset(j);
                    end_idx = j + 1;
                } else {
                    break;
                }
            }

            // If this horizontal interval overlaps with the previous one, extend
            // the changed interval instead of pushing a new one.
            if seg.start().x <= last_end {
                // unwrap: since our segments are finite, we can only get in this
                // branch if we already passed through the main loop and added something
                // to changed_intervals
                let last = self.changed_intervals.last_mut().unwrap();
                // unwrap: all our changed intervals in this function have horizontals.
                last.horizontals.as_mut().unwrap().end = idx + 1;
                last.segs.end = last.segs.end.max(end_idx);
            } else {
                let changed = ChangedInterval {
                    segs: start_idx..end_idx,
                    horizontals: Some(idx..(idx + 1)),
                };
                self.changed_intervals.push(changed);
            }

            last_end = last_end.max(seg.end().x);
        }
        true
    }

    /// When a segment enters or exits, we insert a horizontal line from
    /// its negotiated position to its original endpoint position. To ensure
    /// that the topology gets correctly computed for segments between these
    /// two horizontal positions, we need to make them all part of a changed
    /// interval.
    ///
    /// This method adds all the changed intervals that are needed to handle this case.
    ///
    /// Craft patch (work limit): returns `false`, leaving the changed intervals
    /// incomplete, if the sweep passes its work limit.
    fn compute_contour_adjacent_changed_intervals(&mut self) -> bool {
        for n in 0..self.segs_needing_positions.len() {
            let j = self.segs_needing_positions[n];
            let seg_entry = self.line.segs[j];

            if seg_entry.old_seg.is_some() {
                // We ignore contour continuations that share a slot. This
                // might not be quite correct right now, because in this case
                // we currently still insert horizontal segments to the original
                // endpoints. But those two horizontal segments "cancel out"
                // topologically (and we'd like to remove them eventually).
                continue;
            }
            if !(seg_entry.enter || seg_entry.exit) {
                // This only applies to entering or exiting segments.
                continue;
            }

            // TODO: this logic is pretty much copied from the horizontals segments
            // method.
            let seg = &self.segments[seg_entry.seg];
            let p = if seg_entry.enter {
                kurbo::Point::new(seg.start().x, seg.start().y)
            } else {
                kurbo::Point::new(seg.end().x, seg.end().y)
            };
            let mut start_idx = j;
            let mut end_idx = j;
            for i in (0..j).rev() {
                if self.check_position() {
                    return false;
                }
                let other_entry = &mut self.line.segs[i];
                let other_seg = &self.segments[other_entry.seg];

                if other_seg.upper(self.y, self.eps) + self.eps >= p.x {
                    // Ensure that every segment in the changed interval has `old_idx` set;
                    // see also `compute_changed_intervals`.
                    self.line.segs[i].set_old_idx_if_unset(i);
                    start_idx = i;
                } else {
                    break;
                }
            }
            for k in (j + 1)..self.line.segs.len() {
                if self.check_position() {
                    return false;
                }
                let other_entry = &mut self.line.segs[k];
                let other_seg = &self.segments[other_entry.seg];

                if other_seg.lower(self.y, self.eps) - self.eps <= p.x {
                    // Ensure that every segment in the changed interval has `old_idx` set;
                    // see also `compute_changed_intervals`.
                    self.line.segs[k].set_old_idx_if_unset(k);
                    end_idx = k;
                } else {
                    break;
                }
            }

            if end_idx > start_idx {
                self.changed_intervals.push(ChangedInterval {
                    segs: start_idx..(end_idx + 1),
                    horizontals: None,
                });
            }
        }
        true
    }

    /// Updates our internal `changed_intervals` state based on the segments marked
    /// as needing positions.
    ///
    /// For each segment marked as needing a position, we expand it to a range of
    /// physically nearby segments, and then we deduplicate and merge those ranges.
    ///
    /// Craft patch (work limit): returns `false`, leaving the changed intervals
    /// incomplete, if the sweep passes its work limit.
    fn compute_changed_intervals(&mut self) -> bool {
        debug_assert!(self.changed_intervals.is_empty());
        if !self.compute_horizontal_changed_intervals()
            || !self.compute_contour_adjacent_changed_intervals()
        {
            return false;
        }

        for &idx in &self.segs_needing_positions {
            if self.line.segs[idx].in_changed_interval {
                continue;
            }
            // Ensure that every segment in the changed interval has `old_idx` set. This
            // isn't strictly necessary (because segments without `old_idx` set haven't
            // changed their indices), but it's more convenient to just say that all
            // segments in a changed interval must have `old_idx` set.
            self.line.segs[idx].set_old_idx_if_unset(idx);

            self.line.segs[idx].in_changed_interval = true;
            let mut start_idx = idx;
            let mut end_idx = idx + 1;

            for i in (idx + 1)..self.line.segs.len() {
                // Note that end_idx is mutated in the loop, so this points to the segment
                // that we most recently added to the changed interval. Modulo some subtleties
                // involving conservative/non-conservative comparisons, this will usually be
                // `i - 1`.
                if self.work_limit_exceeded() {
                    self.stopped_at_work_limit = true;
                    return false;
                }
                let seg_idx = self.line.seg(end_idx - 1);
                let next_seg_idx = self.line.seg(i);
                let strong_order = self
                    .compare_segments_conservatively(seg_idx, next_seg_idx)
                    .order_at(self.y);
                if strong_order == Order::Left {
                    break;
                } else {
                    // TODO: re-enable this (and below) once our strong
                    // comparisons are implemented properly with minkowski sums
                    //debug_assert_eq!(strong_cmp.order_at(self.y), Order::Ish);
                    let order = self
                        .compare_segments(seg_idx, next_seg_idx)
                        .order_at(self.y);
                    if order != Order::Left {
                        for j in end_idx..=i {
                            self.line.segs[j].in_changed_interval = true;
                            self.line.segs[j].set_old_idx_if_unset(j);
                        }

                        end_idx = i + 1;
                    }
                }
            }

            for i in (0..start_idx).rev() {
                if self.work_limit_exceeded() {
                    self.stopped_at_work_limit = true;
                    return false;
                }
                let prev_seg_idx = self.line.seg(i);
                // Note that start_idx is mutated in the loop, so this points to the segment
                // that we most recently added to the changed interval.
                let seg_idx = self.line.seg(start_idx);
                let strong_order = self
                    .compare_segments_conservatively(prev_seg_idx, seg_idx)
                    .order_at(self.y);
                if strong_order == Order::Left {
                    break;
                } else {
                    //debug_assert_eq!(strong_cmp.order_at(self.y), Order::Ish);
                    let order = self
                        .compare_segments(prev_seg_idx, seg_idx)
                        .order_at(self.y);
                    if order != Order::Left {
                        for j in i..start_idx {
                            self.line.segs[j].in_changed_interval = true;
                            self.line.segs[j].set_old_idx_if_unset(j);
                        }
                        start_idx = i;
                    }
                }
            }
            self.changed_intervals
                .push(ChangedInterval::from_seg_interval(start_idx..end_idx));
        }
        self.changed_intervals.sort_by_key(|r| r.segs.start);

        // By merging adjacent intervals, we ensure that there is no horizontal segment
        // that spans two ranges. That's because horizontal segments mark everything they
        // cross as needing a position. Any collection of subranges that are crossed by
        // a horizontal segment are therefore adjacent and will be merged here.
        merge_adjacent(&mut self.changed_intervals);
        !self.stop_at_work_limit()
    }
}

/// Represents a sub-interval of the sweep-line where some subdivisions need to happen.
#[cfg_attr(test, derive(serde::Serialize))]
#[derive(Debug, Clone)]
pub struct ChangedInterval {
    // Indices into the sweep-line's segment array.
    pub(crate) segs: std::ops::Range<usize>,
    // Indices into the array of horizontal segments.
    pub(crate) horizontals: Option<std::ops::Range<usize>>,
}

impl ChangedInterval {
    fn merge(&mut self, other: &ChangedInterval) {
        self.segs.end = self.segs.end.max(other.segs.end);
        self.segs.start = self.segs.start.min(other.segs.start);

        self.horizontals = match (self.horizontals.clone(), other.horizontals.clone()) {
            (None, None) => None,
            (None, Some(r)) | (Some(r), None) => Some(r),
            (Some(a), Some(b)) => Some(a.start.min(b.start)..a.end.max(b.end)),
        };
    }

    fn from_seg_interval(segs: std::ops::Range<usize>) -> Self {
        Self {
            segs,
            horizontals: None,
        }
    }
}

impl SegmentOrder {
    // If the ordering invariants fail, returns a pair of indices witnessing that failure.
    // Used in tests, and when enabling slow-asserts
    #[allow(dead_code)]
    fn find_invalid_order(
        &self,
        y: f64,
        segments: &Segments,
        cmp: &mut ComparisonCache,
    ) -> Option<(SegIdx, SegIdx)> {
        for i in 0..self.segs.len() {
            let segi = self.seg(i);
            // We ignore segments ending at the current y, because our intersection
            // scans also ignore such segments.
            //
            // TODO: I think this is correct enough for continuous contours
            // (because the adjacent starting contour will get a validly-ordered
            // position and then we'll insert a horizontal segment joining
            // them), but if the input is just a collection of segments then it
            // can mess up the endpoints.
            if segments[segi].end().y == y {
                continue;
            }
            for j in (i + 1)..self.segs.len() {
                let segj = self.seg(j);
                if segments[segj].end().y == y {
                    continue;
                }

                let order = cmp.compare_non_horizontal_segments(segments, segi, segj);
                // A zero-height touch includes its boundary.
                let touches_here = order.iter().any(|(start, end, relation)| {
                    relation == Order::Ish && start <= y && y <= end
                });
                if order.order_at(y) == Order::Right && !touches_here {
                    return Some((segi, segj));
                }
            }
        }

        None
    }

    // Finds an index into this sweep line where it's ok to insert this new segment.
    fn insertion_idx(
        &self,
        y: f64,
        segments: &Segments,
        seg_idx: SegIdx,
        comparer: &mut ComparisonCache,
    ) -> usize {
        let seg = &segments[seg_idx];
        let seg_x = seg.start().x;

        // Fast path: we first do a binary search just with the horizontal bounding intervals.
        // `pos` is an index where we're to the left of that segment's right-most point, and
        // we're to the right of the segment at `pos - 1`'s right-most point.
        // (It isn't necessarily the first such index because things aren't quite sorted; see
        // below about the binary search.)
        let pos = self
            .segs
            .partition_point(|entry| seg_x >= entry.upper_bound);

        if pos >= self.segs.len() {
            return pos;
        } else if pos + 1 >= self.segs.len() || self.segs[pos + 1].lower_bound >= seg_x {
            // At this point, the segment before pos is definitely to our left, and the segment
            // after pos is definitely to our right (or there is no such segment). That means
            // we can insert either before or after `pos`. We'll choose based on what the order
            // will be in the future, so as to minimize swapping.
            // (We could also try checking whether the new segment is a contour neighbor of
            // the segment at pos. That should be a pretty common case.)
            let cmp =
                comparer.compare_non_horizontal_segments(segments, seg_idx, self.segs[pos].seg);
            return match cmp.order_after(y) {
                Order::Right => pos + 1,
                Order::Ish => pos,
                Order::Left => pos,
            };
        }

        // Every segment that starts where the new one starts compares "ish" to it here, so the
        // search below can pass all of them. Comparisons with those segments are made without
        // storing them (see `Sweeper::start_together_here`). `order` returns the order of `other`
        // relative to the new segment at `y` and, if that is "ish", the order after `y`.
        let start = seg.start();
        let order = |comparer: &mut ComparisonCache, other: SegIdx| -> (Order, Order) {
            let orders = |cmp: &CurveOrder| {
                let at = cmp.order_at(y);
                let after = if at == Order::Ish {
                    cmp.order_after(y)
                } else {
                    at
                };
                (at, after)
            };
            if start.y == y && segments[other].start() == start {
                comparer.with_order(segments, other, seg_idx, orders)
            } else {
                orders(comparer.compare_non_horizontal_segments(segments, other, seg_idx))
            }
        };

        // A predicate that tests whether `other` is definitely to the left of `seg` at `y`.
        let lower_pred =
            |other: &SegmentOrderEntry| -> bool { order(comparer, other.seg).0 == Order::Left };

        // The rust stdlib docs say that we're not allowed to do this, because
        // our array isn't sorted with respect to `lower_pred`.
        // But for now at least, their implementation does a normal
        // binary search and so it's guaranteed to return an index where
        // `lower_pred` fails but the index before it succeeds.
        //
        // `search_start` is `i_- + 1` in the write-up; it's the first index
        // where the predicate returns false.
        let search_start = self.segs.partition_point(lower_pred);
        let mut idx = search_start;
        for i in search_start..self.segs.len() {
            let (order_at, order_after) = order(comparer, self.segs[i].seg);
            match order_at {
                Order::Right => {
                    // The segment at i is definitely to the right of the new one.
                    break;
                }
                Order::Ish => {
                    // We could go either way, and we'll update our preference based on the
                    // future ordering.
                    if order_after == Order::Left {
                        idx = i + 1;
                    }
                }
                Order::Left => {
                    // The segment at i is definitely to the left of the new one.
                    idx = i + 1;
                }
            }
        }
        idx
    }

    // Find the position of the given segment in our array.
    //
    // Returns an index pointing to a `SegmentOrderEntry` for which
    // `seg_idx` is either the `seg` or the `old_seg`.
    //
    // Craft patch (sweep position): a binary search over the keys replaces
    // the package's linear scan.
    #[cfg(any(test, feature = "slow-asserts"))]
    fn position(&self, seg_idx: SegIdx) -> Option<usize> {
        self.position_with_probes(seg_idx).0
    }

    fn position_with_probes(&self, seg_idx: SegIdx) -> (Option<usize>, u64) {
        let key = self.keys[seg_idx];
        let mut probes = 0u64;
        let pos = self.segs.partition_point(|entry| {
            probes = probes.saturating_add(1);
            entry.key < key
        });
        let ret = self
            .segs
            .get(pos)
            .is_some_and(|x| x.seg == seg_idx || x.old_seg == Some(seg_idx))
            .then_some(pos);

        #[cfg(any(test, feature = "slow-asserts"))]
        assert_eq!(
            ret,
            self.segs
                .iter()
                .position(|x| x.seg == seg_idx || x.old_seg == Some(seg_idx))
        );

        (ret, probes)
    }

    // Craft patch (sweep position): inserts an entry at the given index,
    // assigning it a key that keeps the keys sorted.
    fn insert(&mut self, pos: usize, mut entry: SegmentOrderEntry) {
        let (mut before, mut after) = self.neighbor_keys(pos);
        if after - before < 2 {
            self.spread_keys(pos);
            (before, after) = self.neighbor_keys(pos);
        }
        entry.key = before + (after - before) / 2;
        self.keys[entry.seg] = entry.key;
        if let Some(old_seg) = entry.old_seg {
            self.keys[old_seg] = entry.key;
        }
        self.segs.insert(pos, entry);
    }

    // Craft patch (sweep position): the keys of the entries on either side of
    // the given index, or zero and `u64::MAX` at the ends of the sweep line. No entry has either of those
    // keys, so there is always a key to give an entry inserted at either end.
    fn neighbor_keys(&self, pos: usize) -> (u64, u64) {
        let before = pos.checked_sub(1).map_or(0, |i| self.segs[i].key);
        let after = self.segs.get(pos).map_or(u64::MAX, |entry| entry.key);
        (before, after)
    }

    // Craft patch (sweep position): makes space for inserting an entry at the
    // given index, by evenly spacing the keys around it.
    //
    // This follows the tag-range relabeling of Bender et al., "Two Simplified
    // Algorithms for Maintaining Order in a List" (ESA 2002): take the smallest
    // aligned power-of-two range of keys around the index that is sparse enough,
    // and spread out the keys inside it. The amortized number of keys changed by
    // an insertion is logarithmic in the length of the sweep line.
    fn spread_keys(&mut self, pos: usize) {
        // How quickly the allowed density falls as the range grows. Each doubling
        // of the range allows `2.0 / OVERFLOW` times as many entries, so a range
        // of `2^bits` keys holds up to `(2.0 / OVERFLOW)^bits` of them.
        const OVERFLOW: f64 = 1.4;

        let len = self.segs.len();
        let center = self.segs[pos.min(len - 1)].key;
        let mut start = pos;
        let mut end = pos;
        let mut max_entries = 1.0;
        for bits in 1..u64::BITS {
            let range_len = 1u64 << bits;
            let first = center & !(range_len - 1);
            let last = first + (range_len - 1);
            while start > 0 && self.segs[start - 1].key >= first {
                start -= 1;
            }
            while end < len && self.segs[end].key <= last {
                end += 1;
            }

            max_entries *= 2.0 / OVERFLOW;
            let count = (end - start) as u64;
            let step = range_len / (count + 1);
            // A step of 3 leaves a gap of at least 2 after the last key, even if
            // the range ends at `u64::MAX`.
            if count as f64 <= max_entries && step >= 3 {
                self.assign_keys(start..end, first, step);
                return;
            }
        }

        // Even the largest range is too dense for its limit, which takes about
        // 6 * 10^9 entries. The whole key space still has room for all of them.
        self.assign_keys(0..len, 0, u64::MAX / (len as u64 + 1));
    }

    // Craft patch (sweep position): gives the entries in a range of indices the
    // keys `first + step`, `first + 2 * step`, and so on.
    fn assign_keys(&mut self, range: std::ops::Range<usize>, first: u64, step: u64) {
        let mut key = first;
        for entry in self.segs.range_mut(range) {
            key += step;
            entry.key = key;
            self.keys[entry.seg] = key;
            if let Some(old_seg) = entry.old_seg {
                self.keys[old_seg] = key;
            }
        }
    }
}

/// Finds a feasible `x` position for each segment.
///
/// The point is that we've decided on a horizontal ordering of the segments, but
/// their numerical positions might not completely agree with that ordering. For
/// each segment, this function computes a range of `x` coordinates with the
/// guarantee that if you go from left to right (or right to left) and assign
/// each segment an `x` coordinate within its range then you won't paint
/// yourself into a corner: subsequent points can be positioned with the right
/// ordering *and* within the designated range.
///
/// `place` gives the place of an entry's segment.
fn feasible_horizontal_positions(
    entries: &[SegmentOrderEntry],
    place: impl Fn(&SegmentOrderEntry) -> PlaceAtLine,
    out: &mut Vec<(SegmentOrderEntry, f64, f64)>,
) {
    out.clear();
    let mut max_so_far = f64::NEG_INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut min = f64::INFINITY;

    for entry in entries {
        let PlaceAtLine { lower, upper, x } = place(entry);
        max_so_far = max_so_far.max(lower);
        // Fill out the minimum allowed positions, with the segment's own upper bound for the
        // maximum.
        out.push((*entry, max_so_far, upper));

        max = max.max(x);
        min = min.min(x);
    }

    let mut min_so_far = f64::INFINITY;

    for (_entry, min_allowed, max_allowed) in out.iter_mut().rev() {
        min_so_far = min_so_far.min(*max_allowed);
        *max_allowed = min_so_far.min(max);
        *min_allowed = min_allowed.max(min);
    }
}

/// A sweep-line, as output by a [`Sweeper`].
///
/// This contains all the information about how the input line segments interact
/// with a sweep-line, including which segments start here, which segments end here,
/// and which segments intersect here.
///
/// A sweep-line stores a `y` coordinate along with two (potentially) different
/// orderings of the segments: the ordering just above `y` and the ordering just
/// below `y`. If two line segments intersect at the sweep-line, their orderings
/// above `y` and below `y` will be different.
#[derive(Debug)]
pub struct SweepLine<'buf, 'state, 'segs> {
    pub(crate) state: &'state Sweeper<'segs>,
    bufs: &'buf mut SweepLineBuffers,
    // Index into state.changed_intervals
    next_changed_interval: usize,
}

impl<'segs> SweepLine<'_, '_, 'segs> {
    /// The vertical position of this sweep-line.
    pub fn y(&self) -> f64 {
        self.state.y
    }

    /// Our tolerance parameter.
    pub fn eps(&self) -> f64 {
        self.state.eps
    }

    /// The collection of segments that we're sweeping over.
    pub fn segments(&self) -> &Segments {
        self.state.segments
    }

    /// Get the line segment at position `idx` in the new order.
    ///
    /// Craft patch (exited slots): a segment that exits at this sweep line stays in
    /// its position until the sweep advances, so unlike [`Self::segment_range`] this
    /// can return a segment that has exited.
    pub fn line_segment(&self, idx: usize) -> Option<SegIdx> {
        self.state.line.segs.get(idx).map(|entry| entry.seg)
    }

    /// Get the line segment at position `idx` in the new order.
    pub(crate) fn line_entry(&self, idx: usize) -> Option<&SegmentOrderEntry> {
        self.state.line.segs.get(idx)
    }

    /// Returns an iterator over the segments in `range`, according to the "old"
    /// sweep-line order.
    ///
    /// `range` must be a full changed interval, for example the one returned by
    /// `cur_interval`.
    pub(crate) fn old_segment_range(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = SegIdx> + '_ {
        let mut ret = vec![None; range.end - range.start];
        for (idx, entry) in self.state.line.segs.range(range.clone()).enumerate() {
            let seg = if entry.enter {
                match entry.old_seg {
                    Some(s) => s,
                    None => continue,
                }
            } else {
                entry.seg
            };

            let idx = entry.old_idx.unwrap_or(idx);
            ret[idx - range.start] = Some(seg);
        }

        ret.into_iter().flatten()
    }

    /// Returns an iterator over the segments in `range`, according to the "new"
    /// sweep-line order.
    pub fn segment_range(
        &self,
        range: std::ops::Range<usize>,
    ) -> impl Iterator<Item = SegIdx> + '_ {
        self.state.line.segs.range(range).filter_map(|entry| {
            if entry.exit && entry.old_seg.is_none() {
                None
            } else {
                Some(entry.seg)
            }
        })
    }

    /// Returns the index ranges of segments in this sweep-line that need to be
    /// given explicit positions.
    ///
    /// Not every line segment that passes through a sweep-line needs to be
    /// subdivided at that sweep-line; in order to have a fast sweep-line
    /// implementation, we need to be able to ignore the segments that don't
    /// need subdivision.
    ///
    /// This method returns a range of segments that need to be subdivided at
    /// the current sweep-line. If you call [`SweepLine::next_range`] and then
    /// call this again, it will give you a non-overlapping range.
    pub fn cur_interval(&self) -> Option<&ChangedInterval> {
        self.next_changed_interval
            .checked_sub(1)
            .and_then(|idx| self.state.changed_intervals.get(idx))
    }

    fn next_range_single_seg<'a, 'bufs>(
        &'a mut self,
        bufs: &'bufs mut SweepLineRangeBuffers,
        segments: &Segments,
        idx: usize,
    ) -> Option<SweepLineRange<'bufs, 'a, 'segs>> {
        bufs.clear();
        self.bufs.output_events.clear();

        let entry = &self.state.line.segs[idx];
        let x = segments[entry.seg].at_y(self.y());
        if let Some(old_seg) = entry.old_seg {
            // This entry is on a contour, where one segment ends and the next begins.
            // We output two events (one per segment) at the same position.
            self.bufs.output_events.push(OutputEvent {
                x0: x,
                connected_above: true,
                x1: x,
                connected_below: false,
                seg_idx: old_seg,
                sweep_idx: None,
                old_sweep_idx: entry.old_idx,
            });

            self.bufs.output_events.push(OutputEvent {
                x0: x,
                connected_above: false,
                x1: x,
                connected_below: true,
                seg_idx: entry.seg,
                sweep_idx: Some(idx),
                old_sweep_idx: None,
            });
        } else {
            // It's a single segment either entering or exiting at this height.
            // We can handle them both in a single case.
            self.bufs.output_events.push(OutputEvent {
                x0: x,
                connected_above: !entry.enter,
                x1: x,
                connected_below: !entry.exit,
                seg_idx: entry.seg,
                sweep_idx: Some(idx),
                old_sweep_idx: entry.old_idx,
            });
        }

        let changed_interval = ChangedInterval {
            segs: idx..(idx + 1),
            horizontals: None,
        };

        Some(SweepLineRange::new(
            self,
            &self.bufs.output_events,
            bufs,
            changed_interval,
        ))
    }

    /// Returns a [`SweepLineRange`] for visiting and processing all positions within
    /// a range of segments.
    pub fn next_range<'a, 'bufs>(
        &'a mut self,
        bufs: &'bufs mut SweepLineRangeBuffers,
        segments: &Segments,
    ) -> Option<SweepLineRange<'bufs, 'a, 'segs>> {
        let range = self
            .state
            .changed_intervals
            .get(self.next_changed_interval)?
            .clone();
        self.next_changed_interval += 1;

        if range.segs.len() == 1 && range.horizontals.is_none() {
            return self.next_range_single_seg(bufs, segments, range.segs.start);
        }

        let dummy_entry = SegmentOrderEntry {
            seg: SegIdx(424242),
            exit: false,
            enter: false,
            lower_bound: 0.0,
            upper_bound: 0.0,
            in_changed_interval: false,
            old_idx: None,
            old_seg: None,
            key: 0,
        };

        let buffers = &mut self.bufs;
        buffers
            .old_line
            .resize(range.segs.end - range.segs.start, dummy_entry);
        for entry in self.state.line.segs.range(range.segs.clone()) {
            buffers.old_line[entry.old_idx.unwrap() - range.segs.start] = *entry;
        }

        let (y, eps) = (self.state.y, self.state.eps);
        let old_places = buffers
            .old_line
            .iter()
            .map(|entry| PlaceAtLine::new(&segments[entry.old_seg()], y, eps));
        buffers.places.clear();
        buffers.places.extend(old_places);
        let places = &buffers.places;
        let old_place =
            |entry: &SegmentOrderEntry| places[entry.old_idx.unwrap() - range.segs.start];
        let new_place = |entry: &SegmentOrderEntry| {
            if entry.old_seg.is_none() {
                old_place(entry)
            } else {
                PlaceAtLine::new(&segments[entry.seg], y, eps)
            }
        };

        // Assign horizontal positions to all the points in the old sweep line.
        // First, compute the feasible positions.
        feasible_horizontal_positions(&buffers.old_line, old_place, &mut buffers.positions);

        // Now go through and assign the actual positions.
        //
        // The two positioning arrays should have the same segments, but possibly in a different
        // order. We build them up in the old-sweep-line order.
        buffers.output_events.clear();
        let events = &mut buffers.output_events;
        let mut max_so_far = f64::NEG_INFINITY;
        for (entry, min_x, max_x) in &buffers.positions {
            let preferred_x = if entry.exit {
                // The best possible position is the true segment-ending position.
                // (This could change if we want to be more sophisticated at joining contours.)
                segments[entry.old_seg()].end().x
            } else if entry.enter {
                // The best possible position is the true segment-starting position.
                // (This could change if we want to be more sophisticated at joining contours.)
                segments[entry.seg].start().x
            } else {
                new_place(entry).x
            };
            let x = preferred_x.max(*min_x).max(max_so_far).min(*max_x);
            max_so_far = x;
            events.push(OutputEvent {
                x0: x,
                connected_above: entry.old_seg.is_some() || !entry.enter,
                // This will be filled out when we traverse new_xs.
                x1: 42.42,
                connected_below: !entry.exit,
                seg_idx: entry.old_seg(),
                sweep_idx: None,
                old_sweep_idx: entry.old_idx,
            });
        }

        // And now we repeat for the new sweep line: compute the feasible positions
        // and then choose the actual positions.
        buffers.old_line.clear();
        buffers
            .old_line
            .extend(self.state.line.segs.range(range.segs.clone()).cloned());
        feasible_horizontal_positions(&buffers.old_line, new_place, &mut buffers.positions);
        let mut max_so_far = f64::NEG_INFINITY;
        for (idx, (entry, min_x, max_x)) in buffers.positions.iter().enumerate() {
            let ev = &mut events[entry.old_idx.unwrap() - range.segs.start];
            ev.sweep_idx = Some(range.segs.start + idx);
            debug_assert_eq!(ev.seg_idx, entry.old_seg());
            let preferred_x = if *min_x <= ev.x0 && ev.x0 <= *max_x {
                // Try snapping to the previous position if possible.
                ev.x0
            } else {
                new_place(entry).x
            };
            ev.x1 = preferred_x.max(*min_x).max(max_so_far).min(*max_x);
            max_so_far = ev.x1;

            let x1 = ev.x1;
            if entry.old_seg.is_some() {
                events.push(OutputEvent {
                    x0: x1,
                    x1,
                    connected_above: false,
                    // This will be filled out when we traverse new_xs.
                    connected_below: true,
                    seg_idx: entry.seg,
                    sweep_idx: Some(range.segs.start + idx),
                    old_sweep_idx: None,
                });
            }
        }

        // Modify the positions so that entering and exiting segments get their exact position.
        //
        // This is the easiest way to maintain the continuity of contours, but
        // eventually we should change this to minimize horizontal jank.
        for ev in &mut *events {
            let seg = &segments[ev.seg_idx];
            if !ev.connected_above {
                ev.x0 = seg.start().x;
            }
            if !ev.connected_below {
                ev.x1 = seg.end().x;
            }
        }

        if let Some(range) = &range.horizontals {
            for &seg_idx in &self.state.horizontals[range.clone()] {
                let seg = &self.state.segments[seg_idx];
                events.push(OutputEvent {
                    x0: seg.start().x,
                    connected_above: false,
                    x1: seg.end().x,
                    connected_below: false,
                    seg_idx,
                    sweep_idx: None,
                    old_sweep_idx: None,
                });
            }
        }
        // Craft patch (output event order): sort by horizontal range alone, as the
        // package's `Ord` did, so events with the same range keep their order.
        events.sort_by(OutputEvent::cmp_x);
        bufs.clear();

        Some(SweepLineRange::new(
            self,
            &self.bufs.output_events,
            bufs,
            range,
        ))
    }
}

/// Given a list of intervals, sorted by starting point, merge the overlapping ones.
///
/// For example, [1..2, 4..5, 5..6] is turned into [1..2, 4..6].
fn merge_adjacent(intervals: &mut Vec<ChangedInterval>) {
    if intervals.is_empty() {
        return;
    }

    let mut write_idx = 0;
    for read_idx in 1..intervals.len() {
        let last_end = intervals[write_idx].segs.end;
        let cur = intervals[read_idx].clone();
        if last_end < cur.segs.start {
            write_idx += 1;
            intervals[write_idx] = cur;
        } else {
            intervals[write_idx].merge(&cur);
        }
    }
    intervals.truncate(write_idx + 1);
}

/// Choose a valid crossing height given a range of possibilities and
/// the current height of the sweep-line.
fn choose_cross_height(
    interaction: CurveInteraction,
    cur_y: f64,
    which: WhichTouch,
) -> Option<f64> {
    // TODO: This "mid" will have the effect of emitting an intersection event
    // halfway (in y) between the two definite orders. This doesn't necessarily
    // match the guarantees that we require: for the "stronger" crossing
    // invariants mentioned in the write-up, when scanning left from index j
    // and comparing to index i, we need to emit the intersection event before
    // i's lower bound crosses j.
    //
    // We could just emit y0. That would be safe, but give less pretty results
    // in practice.
    let (mid, end) = match interaction {
        CurveInteraction::Cross(y0, y1) | CurveInteraction::Touch(y0, y1) => (y0.midpoint(y1), y1),
    };
    debug_assert!(end >= cur_y);
    match (interaction, which, mid <= cur_y) {
        (CurveInteraction::Cross(..), WhichTouch::Late, true) => Some(end),
        (CurveInteraction::Touch(..), _, true) => None,
        _ => Some(mid.max(cur_y)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use kurbo::{BezPath, CubicBez};
    use proptest::prelude::*;

    use crate::{
        curve,
        geom::{Point, signed_area},
        perturbation::{
            F64Perturbation, Perturbation, PointPerturbation, f64_perturbation, perturbation,
            realize_perturbation,
        },
        segments::Segments,
    };

    fn mk_segs(xs: &[(f64, f64)]) -> Segments {
        let mut segs = Segments::default();

        for &(x0, x1) in xs {
            segs.add_points([Point::new(x0, 0.0), Point::new(x1, 1.0)]);
        }
        segs
    }

    #[test]
    fn scan_comparison_expires_an_immediate_crossing_at_the_scan_height() {
        let segs = mk_segs(&[(-1.0, 1.0), (1.0, -1.0)]);
        let mut sweep = Sweeper::new(&segs, 1e-6);
        let (left, right) = (SegIdx(0), SegIdx(1));
        let (y, later) = (0.75, 0.875);
        assert!(
            sweep
                .compare_segments(left, right)
                .iter()
                .any(|(start, end, order)| start <= y && later < end && order == Order::Right)
        );

        let (pair, _) = sweep.scan_pair(left, right, right, y);
        assert!(matches!(pair.touch, Some(CurveInteraction::Cross(start, end)) if start == y && end == y));
        assert!(pair.first.is_some_and(|(end, _)| later < end));
        assert_eq!(pair.until, Some(y));
        assert!(pair.holds_at(y));
        assert!(!pair.holds_at(later));
    }

    #[test]
    fn scan_pass_requeues_a_cached_event_at_the_current_height() {
        let segs = mk_segs(&[(-1.0, 1.0), (1.0, -1.0)]);
        let scan_at = |y| Scan::new(SegIdx(0), &segs[SegIdx(0)], true, y, WhichTouch::Mid);
        let mut pair = ScanPair {
            other: SegIdx(1),
            end: 1.0,
            from: 0.0,
            until: Some(0.75),
            touch: Some(CurveInteraction::Cross(0.25, 0.75)),
            first: None,
            queued: None,
        };
        let expected = IntersectionEvent { y: 0.5, left: SegIdx(0), right: SegIdx(1) };
        let mut events = EventQueue::default();

        scan_at(0.0).pass(&mut pair, &mut events);
        assert_eq!(events.next_intersection_at_y(expected.y), Some(expected.clone()));
        scan_at(0.25).pass(&mut pair, &mut events);
        assert!(events.intersection.is_empty());

        scan_at(expected.y).pass(&mut pair, &mut events);
        assert_eq!(events.next_intersection_at_y(expected.y), Some(expected));
        assert!(events.intersection.is_empty());
    }

    #[test]
    fn merge_adjacent() {
        fn merge(
            v: impl IntoIterator<Item = std::ops::Range<usize>>,
        ) -> Vec<std::ops::Range<usize>> {
            let mut v = v
                .into_iter()
                .map(ChangedInterval::from_seg_interval)
                .collect();
            super::merge_adjacent(&mut v);
            v.into_iter().map(|ci| ci.segs).collect()
        }

        assert_eq!(merge([1..2, 3..4]), vec![1..2, 3..4]);
        assert_eq!(merge([1..2, 2..4]), vec![1..4]);
        assert_eq!(merge([1..2, 3..4, 4..5]), vec![1..2, 3..5]);
        assert_eq!(merge([1..2, 1..3, 4..5]), vec![1..3, 4..5]);
        assert_eq!(merge([1..2, 1..4, 4..5]), vec![1..5]);
        assert_eq!(merge([1..4, 1..2, 4..5]), vec![1..5]);
        assert_eq!(merge([]), Vec::<std::ops::Range<_>>::new());
    }

    #[test]
    fn invalid_order() {
        fn check_order(xs: &[(f64, f64)], at: f64, eps: f64) -> Option<(usize, usize)> {
            let y = at;
            let segs = mk_segs(xs);

            let line: SegmentOrder = SegmentOrder {
                segs: (0..xs.len())
                    .map(|i| SegmentOrderEntry::new(SegIdx(i), &segs, eps))
                    .collect(),
                ..Default::default()
            };

            let mut cmp = ComparisonCache::new(eps, eps / 2.0);
            line.find_invalid_order(y, &segs, &mut cmp)
                .map(|(a, b)| (a.0, b.0))
        }

        let crossing = &[(-1.0, 1.0), (1.0, -1.0)];
        let eps = 1.0 / 128.0;
        assert!(check_order(crossing, 0.0, eps).is_none());
        assert!(check_order(crossing, 0.5, eps).is_none());
        assert_eq!(check_order(crossing, 0.99, eps), Some((0, 1)));

        let reversed_crossing = &[(1.0, -1.0), (-1.0, 1.0)];
        assert_eq!(check_order(reversed_crossing, 0.49, 0.0), Some((0, 1)));
        assert_eq!(check_order(reversed_crossing, 0.5, 0.0), None);
        assert_eq!(check_order(reversed_crossing, 0.51, 0.0), None);

        let not_quite_crossing = &[(-0.5 * eps, 0.5 * eps), (0.5 * eps, -0.5 * eps)];
        assert!(check_order(not_quite_crossing, 0.0, eps).is_none());
        assert!(check_order(not_quite_crossing, 0.5, eps).is_none());
        assert!(check_order(not_quite_crossing, 1.0, eps).is_none());

        let barely_crossing = &[(-1.5 * eps, 1.5 * eps), (1.5 * eps, -1.5 * eps)];
        assert!(check_order(barely_crossing, 0.0, eps).is_none());
        assert!(check_order(barely_crossing, 0.5, eps).is_none());
        assert_eq!(check_order(barely_crossing, 0.99, eps), Some((0, 1)));

        let non_adj_crossing = &[(-eps, eps), (0.0, 0.0), (eps, -eps)];
        assert!(check_order(non_adj_crossing, 0.0, eps).is_none());
        assert!(check_order(non_adj_crossing, 0.5, eps).is_none());
        assert_eq!(check_order(non_adj_crossing, 0.99, eps), Some((0, 2)));

        let flat_crossing = &[(-1e6, 1e6), (-10.0 * eps, -10.0 * eps)];
        assert_eq!(check_order(flat_crossing, 0.5 - eps, eps), None);

        let end_crossing_bevel = &[(2.5 * eps, 2.5 * eps), (-1e6, 0.0)];
        assert_eq!(check_order(end_crossing_bevel, 0.99, eps), Some((0, 1)));

        let start_crossing_bevel = &[(2.5 * eps, 2.5 * eps), (0.0, -1e6)];
        assert_eq!(check_order(start_crossing_bevel, 0.99, eps), Some((0, 1)));
    }

    #[test]
    fn insertion_idx() {
        fn insert(xs: &[(f64, f64)], new: (f64, f64), at: f64, eps: f64) -> usize {
            let y = at;
            let mut xs: Vec<_> = xs.to_owned();
            xs.push(new);
            let segs = mk_segs(&xs);

            let new_idx = SegIdx(xs.len() - 1);

            let mut line: SegmentOrder = SegmentOrder {
                segs: (0..(xs.len() - 1))
                    .map(|i| SegmentOrderEntry::new(SegIdx(i), &segs, eps))
                    .collect(),
                ..Default::default()
            };
            let mut comparer = ComparisonCache::new(eps, eps / 2.0);
            let idx = line.insertion_idx(y, &segs, new_idx, &mut comparer);

            dbg!(&line);
            assert!(dbg!(line.find_invalid_order(y, &segs, &mut comparer)).is_none());
            line.segs.insert(
                idx,
                SegmentOrderEntry::new(SegIdx(xs.len() - 1), &segs, eps),
            );
            assert!(line.find_invalid_order(y, &segs, &mut comparer,).is_none());
            idx
        }

        let eps = 1.0 / 128.0;
        assert_eq!(
            insert(&[(-1.0, -1.0), (1.0, 1.0)], (-2.0, 0.0), 0.0, eps),
            0
        );
        assert_eq!(insert(&[(-1.0, -1.0), (1.0, 1.0)], (0.0, 0.0), 0.0, eps), 1);
        assert_eq!(insert(&[(-1.0, -1.0), (1.0, 1.0)], (2.0, 0.0), 0.0, eps), 2);

        assert_eq!(
            insert(
                &[(-1e6, 1e6), (-1.0, -1.0), (1.0, 1.0)],
                (0.0, 0.0),
                0.5 - 1e-6,
                eps
            ),
            2
        );
        // This test doesn't really work any more, now that we've tightened
        // up our invalid order test.
        // assert_eq!(
        //     insert(
        //         &[
        //             (-1e6, 1e6),
        //             (-1e6, 1e6),
        //             (-1e6, 1e6),
        //             (-1.0, -1.0),
        //             (1.0, 1.0),
        //             (-1e6, 1e6),
        //             (-1e6, 1e6),
        //             (-1e6, 1e6),
        //         ],
        //         (0.0, 0.0),
        //         dbg!(0.5 - 1e-6 / 2.0),
        //         eps
        //     ),
        //     4
        // );

        insert(&[(2.0, 2.0), (-100.0, 100.0)], (1.0, 1.0), 0.51, 0.25);
    }

    #[test]
    fn test_sweep() {
        let eps = 0.01;

        let segs = mk_segs(&[(0.0, 0.0), (1.0, 1.0), (-2.0, 2.0)]);
        dbg!(&segs);
        crate::sweep::sweep(&segs, eps, |_, ev| {
            dbg!(ev);
        });
    }

    fn check_positions(line: &SegmentOrder, num_segs: usize) {
        let keys: Vec<_> = line.segs.iter().map(|entry| entry.key).collect();
        assert!(keys.is_sorted_by(|a, b| a < b));
        assert!(keys.iter().all(|key| 0 < *key && *key < u64::MAX));

        // `position` compares its answer with a linear scan.
        for seg in (0..num_segs).map(SegIdx) {
            line.position(seg);
        }
    }

    #[derive(Clone, Debug)]
    enum LineEdit {
        Insert(prop::sample::Index),
        InsertRepeatedly(prop::sample::Index, usize),
        Remove(prop::sample::Index),
        Move(prop::sample::Index, prop::sample::Index),
        ContinueContour(prop::sample::Index),
    }

    fn line_edit() -> impl Strategy<Value = LineEdit> {
        let idx = any::<prop::sample::Index>;
        prop_oneof![
            idx().prop_map(LineEdit::Insert),
            (idx(), 0usize..100).prop_map(|(at, n)| LineEdit::InsertRepeatedly(at, n)),
            idx().prop_map(LineEdit::Remove),
            (idx(), idx()).prop_map(|(from, to)| LineEdit::Move(from, to)),
            idx().prop_map(LineEdit::ContinueContour),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        // Applies the same kinds of edits as `Sweeper`, in any order.
        #[test]
        fn position_after_edits(edits in prop::collection::vec(line_edit(), 0..20)) {
            let num_segs = 2000;
            let segs = mk_segs(&vec![(0.0, 0.0); num_segs]);
            let eps = 0.01;

            let mut line = SegmentOrder::new(num_segs);
            let mut next_seg = 0;
            let mut new_entry = || {
                next_seg += 1;
                SegmentOrderEntry::new(SegIdx(next_seg - 1), &segs, eps)
            };
            for edit in edits {
                let len = line.segs.len();
                match edit {
                    LineEdit::Insert(at) => line.insert(at.index(len + 1), new_entry()),
                    LineEdit::InsertRepeatedly(at, n) => {
                        let at = at.index(len + 1);
                        for _ in 0..n {
                            line.insert(at, new_entry());
                        }
                    }
                    LineEdit::Remove(at) if len > 0 => {
                        line.segs.remove(at.index(len));
                    }
                    LineEdit::Move(from, to) if len > 0 => {
                        let entry = line.segs.remove(from.index(len));
                        line.insert(to.index(len), entry);
                    }
                    LineEdit::ContinueContour(at) if len > 0 => {
                        let pos = at.index(len);
                        let new_seg = new_entry().seg;
                        line.segs[pos].old_seg = Some(line.segs[pos].seg);
                        line.segs[pos].seg = new_seg;
                        line.keys[new_seg] = line.segs[pos].key;
                    }
                    _ => {}
                }
                check_positions(&line, 10);
                for (i, entry) in line.segs.iter().enumerate() {
                    assert_eq!(line.position(entry.seg), Some(i));
                    if let Some(old_seg) = entry.old_seg {
                        assert_eq!(line.position(old_seg), Some(i));
                    }
                }
            }
            check_positions(&line, next_seg);
        }
    }

    #[test]
    fn position_after_repeated_insertion() {
        let num_segs = 2000;
        let segs = mk_segs(&vec![(0.0, 0.0); num_segs]);
        let eps = 0.01;
        let entry = |i| SegmentOrderEntry::new(SegIdx(i), &segs, eps);

        for insertion_pos in [
            // Always at the start of the line.
            |_| 0,
            // Always at the end of the line.
            |i| i,
            // Always in the same gap in the middle of the line.
            |i: usize| i.min(1),
            // Alternating on both sides of the most recent entry.
            |i: usize| i.div_ceil(2),
        ] {
            let mut line = SegmentOrder::new(num_segs);
            for i in 0..num_segs {
                line.insert(insertion_pos(i), entry(i));
            }
            check_positions(&line, num_segs);
        }
    }

    #[test]
    fn position_after_insertion_next_to_the_extreme_keys() {
        let segs = mk_segs(&[(0.0, 0.0); 2]);
        let eps = 0.01;
        for (key, pos) in [(u64::MAX - 1, 1), (1, 0)] {
            let mut line = SegmentOrder::new(2);
            line.insert(0, SegmentOrderEntry::new(SegIdx(0), &segs, eps));
            line.segs[0].key = key;
            line.keys[SegIdx(0)] = key;

            line.insert(pos, SegmentOrderEntry::new(SegIdx(1), &segs, eps));
            check_positions(&line, 2);
        }
    }

    #[test]
    fn position_after_moving_a_contour_continuation() {
        let segs = mk_segs(&[(0.0, 0.0); 3]);
        let eps = 0.01;
        let mut line = SegmentOrder::new(3);
        line.insert(0, SegmentOrderEntry::new(SegIdx(0), &segs, eps));
        line.insert(1, SegmentOrderEntry::new(SegIdx(1), &segs, eps));

        line.segs[0].old_seg = Some(SegIdx(0));
        line.segs[0].seg = SegIdx(2);
        line.keys[SegIdx(2)] = line.segs[0].key;

        let entry = line.segs.remove(0);
        line.insert(1, entry);
        assert_eq!(line.position(SegIdx(0)), Some(1));
        assert_eq!(line.position(SegIdx(2)), Some(1));
    }

    #[test]
    fn position_on_a_wide_sweep_line() {
        // Two overlapping sawtooths. About 160 of their segments are on the sweep
        // line at one height, more than fit in a `TreeVec` node, and each kink,
        // exit and crossing looks up a position.
        let mut path = BezPath::new();
        for offset in [0.0, 0.25] {
            path.move_to((offset, 0.0));
            for i in 0..40 {
                let i_f = i as f64;
                let height = 10.0 + (i_f * 0.618).fract();
                path.line_to((offset + i_f + 0.3, 5.0 + (i_f * 0.5).fract()));
                path.line_to((offset + i_f + 0.5, height));
                path.line_to((offset + i_f + 0.8, 5.0 + (i_f * 0.25).fract()));
                path.line_to((offset + i_f + 1.0, (i_f * 0.755).fract()));
            }
            path.close_path();
        }

        let mut segs = Segments::default();
        segs.add_bez_path(&path).unwrap();
        crate::sweep::sweep(&segs, 1e-6, |_, _| {});
    }

    fn p(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn run_perturbation(ps: Vec<Perturbation<F64Perturbation>>) {
        let base = vec![vec![
            p(0.0, 0.0),
            p(1.0, 1.0),
            p(1.0, -1.0),
            p(2.0, 0.0),
            p(1.0, 1.0),
            p(1.0, -1.0),
        ]];

        let perturbed_polylines = ps
            .iter()
            .map(|p| realize_perturbation(&base, p))
            .collect::<Vec<_>>();
        let mut segs = Segments::default();
        for poly in perturbed_polylines {
            segs.add_closed_polyline(poly);
        }
        let eps = 0.1;
        crate::sweep::sweep(&segs, eps, |_, _| {});
    }

    #[derive(serde::Serialize, Debug)]
    struct Output {
        y: f64,
        order: SegmentOrder,
        changed: Vec<ChangedInterval>,
    }

    /// Runs a sweep-line on the given segments, collecting the sweep line orders
    /// at every interesting y.
    fn snapshot_outputs(segs: Segments, eps: f64) -> Vec<Output> {
        let mut outputs = Vec::new();
        let mut sweeper = Sweeper::new(&segs, eps);
        let mut line_bufs = SweepLineBuffers::default();
        while let Some(line) = sweeper.next_line(&mut line_bufs) {
            outputs.push(Output {
                y: line.y(),
                order: line.state.line.clone(),
                changed: line.state.changed_intervals.clone(),
            });
        }
        outputs
    }

    #[test]
    fn square() {
        let segs =
            Segments::from_closed_polyline([p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)]);
        insta::assert_ron_snapshot!(snapshot_outputs(segs, 0.01));
    }

    // Craft patch (scan runs).
    fn closed_polygon(path: &mut BezPath, points: &[(f64, f64)]) {
        path.move_to(points[0]);
        for &q in &points[1..] {
            path.line_to(q);
        }
        path.close_path();
    }

    fn total_area(contours: &crate::topology::Contours) -> f64 {
        contours
            .contours()
            .map(|c| signed_area(&c.path))
            .sum::<f64>()
            .abs()
    }

    // Craft patch (scan runs): a triangle ends at y = 1 between a vertical
    // edge that starts there and an edge that crosses that vertical lower down.
    // The right scan from the vertical steps over the ending edges and still
    // finds the crossing.
    #[test]
    fn scans_step_over_segments_that_end() {
        let mut a = BezPath::new();
        closed_polygon(&mut a, &[(9.0, 0.0), (11.0, 0.0), (10.0, 1.0)]);
        closed_polygon(&mut a, &[(0.0, 1.0), (0.0, 3.0), (-1.0, 3.0)]);
        let mut b = BezPath::new();
        closed_polygon(&mut b, &[(11.0, 0.9), (12.0, 3.0), (-5.0, 3.0)]);

        let out = crate::binary_op(
            &a,
            &b,
            crate::FillRule::NonZero,
            crate::BinaryOp::Intersection,
        )
        .unwrap();
        assert_eq!(out.contours().count(), 1);
        let area = total_area(&out);
        assert!((area - 0.51688).abs() < 1e-4, "area {area}");
    }

    // Craft patch (scan runs): 400 edges end and 400 start at y = 1.
    #[test]
    fn runs_of_ending_segments_keep_the_output() {
        let n = 200;
        let mut points = Vec::new();
        for i in 0..=2 * n {
            points.push((i as f64, if i % 2 == 0 { 0.0 } else { 1.0 }));
        }
        for i in (0..=2 * n).rev() {
            points.push((i as f64 + 0.5, if i % 2 == 0 { 2.0 } else { 1.0 }));
        }
        let mut wave = BezPath::new();
        closed_polygon(&mut wave, &points);
        let expected = signed_area(&wave).abs();

        let out = crate::binary_op(
            &wave,
            &BezPath::new(),
            crate::FillRule::NonZero,
            crate::BinaryOp::Union,
        )
        .unwrap();
        assert_eq!(out.contours().count(), 1);
        let area = total_area(&out);
        assert!(
            (area - expected).abs() < 1e-6,
            "area {area}, expected {expected}"
        );
    }

    #[test]
    fn square_and_diamond() {
        let square = [p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)];
        let diamond = [p(0.0, 0.0), p(1.0, 1.0), p(0.0, 2.0), p(-1.0, 1.0)];
        let eps = 0.01;

        let mut segs = Segments::default();
        segs.add_closed_polylines([square, diamond]);
        insta::assert_ron_snapshot!(snapshot_outputs(segs, eps));
    }

    #[test]
    fn regression_position_state() {
        let ps = [Perturbation::Point {
            perturbation: PointPerturbation {
                x: F64Perturbation::Ulp(0),
                y: F64Perturbation::Ulp(-1),
            },
            idx: 14924312967467343829,
            next: Box::new(Perturbation::Base { idx: 0 }),
        }];
        let base = vec![vec![
            p(0.0, 0.0),
            p(1.0, 1.0),
            p(1.0, -1.0),
            p(2.0, 0.0),
            p(1.0, 1.0),
            p(1.0, -1.0),
        ]];
        let perturbed_polylines = ps
            .iter()
            .map(|p| realize_perturbation(&base, p))
            .collect::<Vec<_>>();
        let mut segs = Segments::default();
        for poly in perturbed_polylines {
            segs.add_closed_polyline(poly);
        }
        insta::assert_ron_snapshot!(snapshot_outputs(segs, 0.1));
    }

    #[test]
    fn two_squares() {
        let a = vec![p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)];
        let b = vec![p(-0.5, -0.5), p(0.5, -0.5), p(0.5, 0.5), p(-0.5, 0.5)];
        let mut segs = Segments::default();
        segs.add_closed_polyline(a);
        segs.add_closed_polyline(b);
        insta::assert_ron_snapshot!(snapshot_outputs(segs, 0.1));
    }

    // Five circles, each moved by (7e-7, 3.5e-7) from the one before, have
    // nearly coincident curves whose comparisons are not transitive. Their
    // sweep used to queue the same intersections at one y forever. The event
    // count check in `next_line` stops a test build at n^4 events on one
    // sweep line.
    #[test]
    fn repeated_intersections_at_one_y() {
        use kurbo::{Circle, Shape};

        let mut circles = BezPath::new();
        for i in 0..5 {
            let center = (500.0 + i as f64 * 7e-7, 500.0 + i as f64 * 3.5e-7);
            circles.extend(Circle::new(center, 50.0).path_elements(0.1));
        }
        let mut segs = Segments::default();
        segs.add_bez_path(&circles).unwrap();
        let mut sweep = Sweeper::new(&segs, 1e-6);
        let mut bufs = SweepLineBuffers::default();
        let mut seen = FxHashSet::default();
        while let Some(line) = sweep.next_line(&mut bufs) {
            let y = line.y();
            let mut idx = 0;
            while let Some(seg) = line.line_segment(idx) {
                let s = &segs[seg];
                assert!(
                    s.start().y <= y && y <= s.end().y,
                    "segment {seg:?} is in the sweep line at y={y}"
                );
                seen.insert(seg);
                idx += 1;
            }
        }
        for seg in segs.indices() {
            assert!(
                segs[seg].is_horizontal() || seen.contains(&seg),
                "segment {seg:?} never entered the sweep line"
            );
        }

        // The five circles overlap almost entirely: their union has one
        // boundary, the area all five cover is not empty, and no region is
        // wound negatively or more than five times.
        let top = crate::topology::Topology::from_path(&circles, 1e-6).unwrap();
        for idx in top.segment_indices() {
            let half = idx.first_half();
            for w in [top.winding_clockwise(half), top.winding_counter_clockwise(half)] {
                assert!((0..=5).contains(w), "winding number {w} on {idx:?}");
            }
        }
        assert_eq!(top.try_contours(|w| *w != 0).unwrap().contours().count(), 1);
        assert!(top.try_contours(|w| *w == 5).unwrap().contours().count() > 0);
        let bbox = top.bounding_box();
        let corners = [(bbox.x0, 450.0), (bbox.y0, 450.0), (bbox.x1, 550.0), (bbox.y1, 550.0)];
        for (got, want) in corners {
            assert!((got - want).abs() < 1e-3, "{bbox:?}");
        }
    }

    // A pair with the same two positions but different segments between them
    // gets a new repeat key, so `next_line` hands it to `handle_intersection`,
    // which checks the segments between the pair again.
    #[test]
    fn repeat_key_includes_segments_between_the_pair() {
        let segs = mk_segs(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0), (3.0, 3.0), (4.0, 4.0)]);
        let ids: Vec<SegIdx> = segs.indices().collect();
        let (a, b, c, d, e) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
        let mut sweep = Sweeper::new(&segs, 0.1);
        let set_line = |sweep: &mut Sweeper, order: &[SegIdx]| {
            sweep.line.segs = TreeVec::default();
            for (pos, &seg) in order.iter().enumerate() {
                sweep.line.insert(pos, SegmentOrderEntry::new(seg, &segs, 0.1));
            }
        };

        set_line(&mut sweep, &[a, b, c, d]);
        let first = sweep.repeat_key(a, d);
        set_line(&mut sweep, &[a, c, b, d]);
        assert_ne!(sweep.repeat_key(a, d), first);
        set_line(&mut sweep, &[a, e, c, d]);
        assert_ne!(sweep.repeat_key(a, d), first);
        set_line(&mut sweep, &[a, b, c, d]);
        assert_eq!(sweep.repeat_key(a, d), first);
        assert_eq!(sweep.repeat_key(d, a).4, first.4);
    }

    #[test]
    fn position_work_counts_every_tree_predicate_probe() {
        let xs: Vec<_> = (0..1024).map(|n| (f64::from(n), f64::from(n))).collect();
        let segs = mk_segs(&xs);
        let mut sweep = Sweeper::new(&segs, 0.1);
        for (pos, seg) in segs.indices().enumerate() {
            sweep.line.insert(pos, SegmentOrderEntry::new(seg, &segs, 0.1));
        }
        for seg in segs.indices() {
            let key = sweep.line.keys[seg];
            let mut probes = 0u64;
            let expected = sweep.line.segs.partition_point(|entry| {
                probes += 1;
                entry.key < key
            });
            let before = sweep.segments_passed;
            assert_eq!(sweep.find_position(seg), Some(expected));
            assert_eq!(sweep.segments_passed - before, probes, "segment {seg:?}");
        }
    }

    // Wide, flat shapes (x up to 1e12, y below 1e-3) whose sweep delays an
    // intersection to exactly the end of one of its segments. Handling the
    // delayed event there used to panic in `CurveOrder::entry_at`.
    #[test]
    fn delayed_intersection_at_a_segment_end() {
        let path = BezPath::from_svg(
            "M501064307397.10095,0.0009848607387959033 \
             L106201373767.89085,0.0006710749289289315 \
             C417687393573.9515,0.0004160951440753873 304110132978.1276,0.00038371209900965467 283049238030.7473,0.000948649831345387 Z \
             M198139564203.8839,0.00026113917505891313 \
             Q925286056821.7639,0.0001263989183887222 706548805870.0378,0.0005146463318510499 \
             C481577318901.41956,0.000572151300098751 38743762463.54683,0.000935423896736907 333105974166.1391,0.00039093790825889355 \
             C838434423640.872,0.0005209836434131965 252410595074.9046,0.00021445561842374318 649987299514.814,0.0005284926072103142 Z \
             M425570790862.5174,0.0002275798137344196 \
             C643548474934.2626,0.00016915804040910177 896953683318.0679,0.000915403101629657 231887429918.8749,0.0004275752018309249 \
             Q960890561259.0065,0.0005825265493017958 735584660921.8835,0.000238439768009997 \
             Q676310419912.8419,0.00003744704696150181 803912734785.0077,0.0008084425285905149 Z",
        )
        .unwrap();
        let top =
            crate::topology::Topology::<i32>::from_path(&path, 1.3655076163260652e-2).unwrap();
        assert_eq!(top.try_contours(|w| *w != 0).unwrap().contours().count(), 4);
    }

    #[test]
    fn conservative_line_order() {
        // Here's an example where c0 gets "ish" with c1 in the middle, c0 gets "ish" with c2
        // in the middle, but c1 is always definitely left of c2.
        let c0 = CubicBez::new((-1.0, 0.0), (0.6, 0.6), (0.6, 0.4), (-1.0, 1.0));
        let c1 = CubicBez::new((0.0, 0.0), (0.0, 1.0 / 3.0), (0.0, 2.0 / 3.0), (0.0, 1.0));
        let c2 = CubicBez::new((0.3, 0.0), (0.3, 1.0 / 3.0), (0.3, 2.0 / 3.0), (0.3, 1.0));
        dbg!(curve::intersect_cubics(c0, c1, 0.125, 0.25));
        dbg!(curve::intersect_cubics(c0, c2, 0.125, 0.25));
        dbg!(curve::intersect_cubics(c1, c2, 0.125, 0.25));

        let to_path = |c: CubicBez| {
            let mut p = BezPath::new();
            p.move_to(c.p0);
            p.curve_to(c.p1, c.p2, c.p3);
            p
        };

        let mut segs = Segments::default();
        segs.add_non_closed_bez_path(
            &[to_path(c0), to_path(c1), to_path(c2)]
                .into_iter()
                .flatten()
                .collect(),
        )
        .unwrap();
        insta::assert_ron_snapshot!(snapshot_outputs(segs, 0.25));
    }

    fn closed_polyline(points: &[(f64, f64)]) -> BezPath {
        let mut path = BezPath::new();
        path.move_to(points[0]);
        for &p in &points[1..] {
            path.line_to(p);
        }
        path.close_path();
        path
    }

    fn copies(shape: &BezPath, n: usize) -> BezPath {
        (0..n).flat_map(|_| shape.iter()).collect()
    }

    // Exact copies of a shape queue a touch event for every pair of coincident
    // segments. Each touch-event scan runs at most once per segment and
    // direction for each sweep-line order, so the number of scans stays
    // linear in the number of segments, and the output is the output for one
    // copy.
    #[test]
    fn coincident_copies_scan_once_per_order() {
        use crate::topology::Topology;

        let quad = closed_polyline(&[(0.0, 0.0), (100.0, 37.0), (60.0, 90.0), (10.0, 70.0)]);
        let rect = closed_polyline(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)]);
        for shape in [quad, rect] {
            let path = copies(&shape, 60);
            let mut segs = Segments::default();
            segs.add_bez_path(&path).unwrap();
            let mut sweep = Sweeper::new(&segs, 1e-6);
            let mut bufs = SweepLineBuffers::default();
            let mut lines = 0;
            while sweep.next_line(&mut bufs).is_some() {
                lines += 1;
            }
            assert_eq!(sweep.repeat_span_visits, 0, "ordinary coincident touches must not hash intervening spans");
            assert!(
                sweep.touch_scan_count <= 2 * segs.len() * lines,
                "{} touch scans for {} segments on {lines} sweep lines",
                sweep.touch_scan_count,
                segs.len()
            );

            let contour_paths = |path: &BezPath| -> Vec<BezPath> {
                Topology::from_path(path, 1e-6)
                    .unwrap()
                    .try_contours(|w| *w != 0)
                    .unwrap()
                    .contours()
                    .map(|c| c.path.clone())
                    .collect()
            };
            let expected = contour_paths(&shape);
            assert_eq!(expected.len(), 1);
            assert_eq!(contour_paths(&path), expected);
        }
    }

    // Small polygons on an integer grid, with exact, reversed and
    // midpoint-split copies of some of them. The nonzero fill of the output
    // contours matches the nonzero fill of the input.
    #[test]
    fn coincident_copies_keep_the_fill() {
        use crate::topology::Topology;
        use kurbo::{ParamCurve, ParamCurveNearest, Shape};

        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        for case in 0..200 {
            let mut polygons: Vec<Vec<(f64, f64)>> = Vec::new();
            for _ in 0..1 + next(3) {
                let len = 3 + next(3);
                let polygon = (0..len).map(|_| (next(9) as f64, next(9) as f64)).collect();
                polygons.push(polygon);
            }
            for _ in 0..1 + next(3) {
                let source = polygons[next(polygons.len() as u64) as usize].clone();
                let copy = match next(3) {
                    0 => source,
                    1 => source.into_iter().rev().collect(),
                    _ => {
                        let mut split = Vec::new();
                        for (i, &(x0, y0)) in source.iter().enumerate() {
                            let (x1, y1) = source[(i + 1) % source.len()];
                            split.push((x0, y0));
                            split.push(((x0 + x1) / 2.0, (y0 + y1) / 2.0));
                        }
                        split
                    }
                };
                polygons.push(copy);
            }
            let input: BezPath = polygons
                .iter()
                .flat_map(|p| closed_polyline(p).into_iter())
                .collect();

            let top = Topology::from_path(&input, 1e-6).unwrap();
            let contours = top.try_contours(|w| *w != 0).unwrap();
            for i in 0..64 {
                for j in 0..64 {
                    let p = kurbo::Point::new(i as f64 / 8.0 + 0.0137, j as f64 / 8.0 + 0.0291);
                    // Skip points too close to an input edge to say which
                    // side they are on.
                    let near_edge = input.segments().any(|seg| {
                        let line = kurbo::Line::new(seg.start(), seg.end());
                        let t = line.nearest(p, 0.0).t;
                        line.eval(t).distance(p) < 1e-3
                    });
                    if near_edge {
                        continue;
                    }
                    let expected = input.winding(p) != 0;
                    let output_winding: i32 = contours
                        .contours()
                        .map(|c| c.path.winding(p))
                        .sum();
                    assert_eq!(
                        output_winding != 0,
                        expected,
                        "case {case} at {p:?}: {}",
                        input.to_svg()
                    );
                }
            }
        }
    }

    /// `n` thin triangles that share the apex (0, 0), with bases on y = 500, 10 apart.
    /// No two of them cross. With `curved`, the left edge of each one bows out by 0.5.
    fn shared_apex_triangles(n: u32, curved: bool) -> BezPath {
        let mut path = BezPath::new();
        for i in 0..n {
            let x = f64::from(i) * 10.0;
            path.move_to((0.0, 0.0));
            if curved {
                path.quad_to(((x - 3.0) / 2.0 - 1.0, 250.0), (x - 3.0, 500.0));
            } else {
                path.line_to((x - 3.0, 500.0));
            }
            path.line_to((x + 3.0, 500.0));
            path.close_path();
        }
        path
    }

    /// Sweeps `path` and asserts that each comparison cache stores at most `max` comparisons
    /// after every sweep line.
    ///
    /// The `slow-asserts` checks compare every pair of segments on the sweep line with the
    /// regular comparisons, so with that feature only the conservative ones are counted.
    fn assert_stored_at_most(path: &BezPath, max: usize) {
        let mut segs = Segments::default();
        segs.add_bez_path(path).unwrap();

        let mut sweeper = Sweeper::new(&segs, 1e-6);
        let mut bufs = SweepLineBuffers::default();
        let mut lines = 0;
        while sweeper.next_line(&mut bufs).is_some() {
            lines += 1;
            let regular = sweeper.comparisons.borrow().len();
            let conservative = sweeper.conservative_comparisons.borrow().len();
            assert!(
                (cfg!(feature = "slow-asserts") || regular <= max) && conservative <= max,
                "{regular} regular and {conservative} conservative stored after line {lines}"
            );
        }
    }

    #[test]
    fn segments_starting_at_one_point_are_not_stored() {
        // Storing every pair of the 400 edges that start at the apex gives 79,800 entries.
        let n: u32 = 200;
        let path = shared_apex_triangles(n, false);
        assert_stored_at_most(&path, 2 * n as usize);

        let top = crate::topology::Topology::<i32>::from_path(&path, 1e-6).unwrap();
        let contours = top.try_contours(|w| *w != 0).unwrap();
        assert_eq!(contours.contours().count(), n as usize);
        let area: f64 = contours
            .contours()
            .map(|c| signed_area(&c.path).abs())
            .sum();
        assert!((area - f64::from(n) * 1500.0).abs() < 1e-3, "area {area}");
    }

    #[test]
    fn segments_starting_at_one_point_sweep_as_with_stored_comparisons() {
        // 40 overlapping triangles share the apex (0, 0); their bases cross the neighbors' edges.
        let frac = |x: f64| x - x.floor();
        for curved in [false, true] {
            let mut path = BezPath::new();
            for i in 0..40 {
                let i = f64::from(i);
                let left = (i * 4.0 - 6.0, 500.0 + 50.0 * frac(i * 0.618));
                let right = (i * 4.0 + 6.0, 500.0 + 50.0 * frac(i * 0.75));
                path.move_to((0.0, 0.0));
                if curved {
                    path.quad_to((left.0 / 2.0 - 3.0, left.1 / 2.0), left);
                } else {
                    path.line_to(left);
                }
                path.line_to(right);
                path.close_path();
            }
            let mut segs = Segments::default();
            segs.add_bez_path(&path).unwrap();

            let sweep = |store_first: bool| {
                let sweeper = Sweeper::new(&segs, 1e-6);
                if store_first {
                    // With every comparison of segments that start together already stored, the
                    // sweep uses the stored ones, as it did when it stored all of them.
                    for i in segs.indices() {
                        for j in segs.indices() {
                            if i.0 < j.0 && segs[i].start() == segs[j].start() {
                                sweeper.compare_segments(i, j);
                                sweeper.compare_segments_conservatively(i, j);
                            }
                        }
                    }
                }
                let mut sweeper = sweeper;
                let mut outputs = Vec::new();
                let mut bufs = SweepLineBuffers::default();
                while let Some(line) = sweeper.next_line(&mut bufs) {
                    outputs.push(format!(
                        "{} {:?} {:?}",
                        line.y(),
                        line.state.line,
                        line.state.changed_intervals
                    ));
                }
                outputs
            };
            assert_eq!(sweep(false), sweep(true), "curved: {curved}");
        }
    }

    #[test]
    fn curves_starting_at_one_point_are_not_stored() {
        // Storing every pair of the 120 edges that start at the apex gives 7,140 entries.
        let n: u32 = 60;
        let path = shared_apex_triangles(n, true);
        assert_stored_at_most(&path, 2 * n as usize);

        let top = crate::topology::Topology::<i32>::from_path(&path, 1e-6).unwrap();
        let contours = top.try_contours(|w| *w != 0).unwrap();
        assert_eq!(contours.contours().count(), n as usize);
    }

    #[test]
    fn empty_sweep_line() {
        let segs = Segments::default();
        let mut sweep = Sweeper::new(&segs, 1.0);
        let mut bufs = SweepLineBuffers::default();
        assert!(sweep.next_line(&mut bufs).is_none());
    }

    #[test]
    fn cross_height_near_f64_max() {
        let (y0, y1) = (1e308, 1.5e308);
        assert_eq!(
            choose_cross_height(CurveInteraction::Cross(y0, y1), 0.0, WhichTouch::Mid),
            Some(1.25e308)
        );
        assert_eq!(
            choose_cross_height(CurveInteraction::Touch(y0, y1), 0.0, WhichTouch::Late),
            Some(1.25e308)
        );
    }

    // Craft patch (work limit). Disjoint rectangles sharing their top and bottom
    // heights need almost no comparisons. Each exit finds its segment by binary
    // search, so the work counts the search's probes, and doubling the
    // rectangles about doubles the work.
    #[test]
    fn work_limit_counts_position_searches_by_their_probes() {
        use kurbo::{Rect, Shape};

        let work = |n: u32| {
            let mut path = BezPath::new();
            for i in 0..n {
                let x = f64::from(i) * 3.0;
                path.extend(Rect::new(x, 0.0, x + 1.0, 10.0).to_path(0.1).iter());
            }
            let mut segs = Segments::default();
            segs.add_bez_path(&path).unwrap();

            let mut bufs = SweepLineBuffers::default();
            let mut sweep = Sweeper::new(&segs, 1e-6);
            while sweep.next_line(&mut bufs).is_some() {}
            assert!(!sweep.work_limit_exceeded());
            let total = sweep.work();

            let mut sweep = Sweeper::new(&segs, 1e-6);
            sweep.set_work_limit(total / 2);
            while sweep.next_line(&mut bufs).is_some() {}
            assert!(sweep.work_limit_exceeded());
            total
        };
        // `slow-asserts` checks all pairs after each insertion.
        let small_n = if cfg!(feature = "slow-asserts") { 100 } else { 2000 };
        let large_n = 2 * small_n;
        let (small, large) = (work(small_n), work(large_n));
        assert!(large < small * 5 / 2, "{small} units for {small_n} rectangles, {large} for {large_n}");
    }

    // Craft patch (work limit). The circles are stacked, so the first sweep
    // lines handle every segment and compare it with all the others.
    #[test]
    fn work_limit_stops_within_a_sweep_line() {
        use kurbo::{Circle, Shape};

        let circle = Circle::new((100.0, 100.0), 50.0).to_path(1e-3);
        let mut circles = BezPath::new();
        for _ in 0..20 {
            circles.extend(circle.iter());
        }
        let mut segs = Segments::default();
        segs.add_bez_path(&circles).unwrap();

        let mut sweep = Sweeper::new(&segs, 1e-6);
        let mut bufs = SweepLineBuffers::default();
        let mut range_bufs = SweepLineRangeBuffers::default();
        let mut most_in_a_line = 0;
        let mut prev = 0;
        while let Some(mut line) = sweep.next_line(&mut bufs) {
            while line.next_range(&mut range_bufs, &segs).is_some() {}
            let now = line.state.work();
            most_in_a_line = most_in_a_line.max(now - prev);
            prev = now;
        }
        assert!(!sweep.work_limit_exceeded());

        // One sweep line takes far more comparisons than the limit, so the
        // sweep has to stop between the events of that line to stay near it.
        let limit = 1_000;
        assert!(most_in_a_line > 10 * limit, "{most_in_a_line} comparisons");
        let mut sweep = Sweeper::new(&segs, 1e-6);
        sweep.set_work_limit(limit);
        while let Some(mut line) = sweep.next_line(&mut bufs) {
            while line.next_range(&mut range_bufs, &segs).is_some() {}
        }
        assert!(sweep.work_limit_exceeded());
        assert!(sweep.next_line(&mut bufs).is_none());
        let work = sweep.work();
        assert!(work <= limit + 200, "{work} comparisons");

        // A sweep stopped partway through a line stays stopped.
        sweep.set_work_limit(u64::MAX);
        assert!(sweep.work_limit_exceeded());
        assert!(sweep.next_line(&mut bufs).is_none());
    }

    // Craft patch (work limit). Comparisons of segments that start at one point
    // are made without storing them, and they count toward the work limit too.
    #[test]
    fn work_limit_counts_comparisons_of_segments_that_start_together() {
        let path = shared_apex_triangles(200, false);
        let mut segs = Segments::default();
        segs.add_bez_path(&path).unwrap();

        // The first sweep line is at the apex, where all 400 edges start and
        // the scans and insertion searches compare most pairs of them.
        let mut sweep = Sweeper::new(&segs, 1e-6);
        let mut bufs = SweepLineBuffers::default();
        assert!(sweep.next_line(&mut bufs).is_some());
        let comparisons =
            sweep.comparisons.borrow().calls + sweep.conservative_comparisons.borrow().calls;
        assert!(comparisons > 100_000, "{comparisons} comparisons");
        while sweep.next_line(&mut bufs).is_some() {}
        assert!(!sweep.work_limit_exceeded());

        // The sweep stops while the edges enter, before it checks the
        // positions of the changed intervals.
        let limit = 10_000;
        let mut sweep = Sweeper::new(&segs, 1e-6);
        sweep.set_work_limit(limit);
        assert!(sweep.next_line(&mut bufs).is_none());
        assert!(sweep.work_limit_exceeded());
        assert_eq!(sweep.position_checks, 0);
        let work = sweep.work();
        assert!(work <= limit + 200, "{work} units of work");
    }

    // Craft patch (work limit). Every limit below the sweep's total work stops
    // it somewhere: in an event, or while finding a line's changed intervals.
    // Wherever it stops, `next_line` returns no line past the limit.
    #[test]
    fn work_limit_returns_no_line_past_the_limit() {
        use kurbo::{Circle, Shape};

        let circle = Circle::new((100.0, 100.0), 50.0).to_path(0.1);
        let mut circles = BezPath::new();
        for _ in 0..3 {
            circles.extend(circle.iter());
        }
        let mut segs = Segments::default();
        segs.add_bez_path(&circles).unwrap();

        let mut bufs = SweepLineBuffers::default();
        let mut range_bufs = SweepLineRangeBuffers::default();
        let mut sweep = Sweeper::new(&segs, 1e-6);
        while let Some(mut line) = sweep.next_line(&mut bufs) {
            while line.next_range(&mut range_bufs, &segs).is_some() {}
        }
        let total = sweep.work();
        assert!(total > 100, "{total} comparisons");

        for limit in 0..total {
            let mut sweep = Sweeper::new(&segs, 1e-6);
            sweep.set_work_limit(limit);
            while let Some(mut line) = sweep.next_line(&mut bufs) {
                let work = line.state.work();
                assert!(
                    work <= limit,
                    "limit {limit}: a line came back after {work} comparisons"
                );
                while line.next_range(&mut range_bufs, &segs).is_some() {}
            }
            assert!(sweep.work_limit_exceeded(), "limit {limit}");
        }
    }

    // Craft patch (work limit). Wide rectangles whose top and bottom edges
    // cross many bars: finding the changed intervals at those heights checks
    // the position of every bar for every horizontal edge, with few segment
    // comparisons. Those checks count toward the work limit.
    #[test]
    fn work_limit_counts_the_horizontal_scans() {
        use kurbo::{Rect, Shape};

        let bars = 150;
        let wide = 30;
        let mut path = BezPath::new();
        for i in 0..bars {
            let x = 3.0 * i as f64;
            path.extend(Rect::new(x, 0.0, x + 1.0, 10.0).to_path(0.1).iter());
        }
        let right = 3.0 * bars as f64;
        for k in 0..wide {
            let k = k as f64;
            path.extend(Rect::new(-1.0 - k, 4.0, right + k, 6.0).to_path(0.1).iter());
        }
        let mut segs = Segments::default();
        segs.add_bez_path(&path).unwrap();

        let mut bufs = SweepLineBuffers::default();
        let mut range_bufs = SweepLineRangeBuffers::default();
        let mut sweep = Sweeper::new(&segs, 1e-6);
        while let Some(mut line) = sweep.next_line(&mut bufs) {
            while line.next_range(&mut range_bufs, &segs).is_some() {}
        }
        // Each of the 60 horizontal edges crosses all 300 bar edges.
        let total = sweep.work();
        let crossings = 2 * wide * 2 * bars;
        assert!(total >= crossings as u64, "{total} units of work");

        let limit = total / 2;
        let mut sweep = Sweeper::new(&segs, 1e-6);
        sweep.set_work_limit(limit);
        while let Some(mut line) = sweep.next_line(&mut bufs) {
            let work = line.state.work();
            assert!(work <= limit, "a line came back after {work} units of work");
            while line.next_range(&mut range_bufs, &segs).is_some() {}
        }
        // It stops within two comparisons, one position check, or the n log2 n
        // charged before sorting a sweep line's n horizontal segments, after the
        // limit. Each of the two sweep lines with horizontals holds `wide` of them.
        assert!(sweep.work_limit_exceeded());
        let work = sweep.work();
        let wide = wide as u64;
        let sort_charge = wide * u64::from(wide.ilog2());
        assert!(work <= limit + sort_charge.max(2), "{work} units of work, limit {limit}");
    }

    // A tall closed band whose sides zigzag: each segment shares heights with
    // only a few others.
    fn zigzag_band(rows: usize) -> Segments {
        let left = (0..=rows).map(|k| p((k % 2) as f64, k as f64));
        let right = (0..=rows).rev().map(|k| p(10.0 + (k % 2) as f64, k as f64));
        let mut segs = Segments::default();
        segs.add_closed_polyline(left.chain(right));
        segs
    }

    // A star polygon in which every edge crosses every edge it does not share a
    // vertex with.
    fn star(points: usize) -> Segments {
        let step = (points - 1) / 2;
        let mut segs = Segments::default();
        segs.add_closed_polyline((0..points).map(|k| {
            let angle = std::f64::consts::TAU * ((k * step) % points) as f64 / points as f64 + 0.1;
            p(1000.0 * angle.cos(), 1000.0 * angle.sin())
        }));
        segs
    }

    // Two wavy closed paths of cubics that cross each other many times.
    fn wavy_cubics() -> Segments {
        let mut segs = Segments::default();
        for offset in [0.0, 0.7] {
            let mut path = BezPath::new();
            path.move_to((offset, 0.0));
            for k in 0..40 {
                let y = 4.0 * k as f64;
                let x = offset + (k % 3) as f64 * 0.5;
                path.curve_to(
                    (offset + 3.0, y + 1.0),
                    (offset - 3.0, y + 3.0),
                    (x, y + 4.0),
                );
            }
            path.line_to((offset + 5.0, 160.0));
            path.line_to((offset + 5.0, 0.0));
            path.close_path();
            segs.add_bez_path(&path).unwrap();
        }
        segs
    }

    // Runs a sweep and records every sweep line, its changed intervals and its
    // output events. Also returns the largest number of pairs the comparison
    // caches held after a step.
    fn sweep_record(segs: &Segments, eps: f64, evict: bool) -> (Vec<String>, usize) {
        let mut sweeper = Sweeper::new(segs, eps);
        if !evict {
            sweeper.comparisons.get_mut().never_evict();
            sweeper.conservative_comparisons.get_mut().never_evict();
        }
        let (record, most_pairs, _) = record_of(&mut sweeper, segs);
        (record, most_pairs)
    }

    // What `sweep_record` returns for `sweeper`, and the most pairs that its scan
    // lists held after a step.
    fn record_of(sweeper: &mut Sweeper<'_>, segs: &Segments) -> (Vec<String>, usize, usize) {
        let mut record = Vec::new();
        let mut most_pairs = 0;
        let mut most_listed = 0;
        let mut line_bufs = SweepLineBuffers::default();
        let mut range_bufs = crate::sweep::SweepLineRangeBuffers::default();
        while let Some(mut line) = sweeper.next_line(&mut line_bufs) {
            record.push(format!(
                "{} {:?} {:?}",
                line.y(),
                line.state.line,
                line.state.changed_intervals
            ));
            while let Some(mut range) = line.next_range(&mut range_bufs, segs) {
                while let Some(events) = range.events() {
                    record.extend(events.into_iter().map(|ev| format!("{ev:?}")));
                }
            }
            most_pairs = most_pairs.max(
                line.state.comparisons.borrow().cached_pairs()
                    + line.state.conservative_comparisons.borrow().cached_pairs(),
            );
            let memo = &line.state.scan_memo;
            let room = memo.lists.values().map(Vec::capacity).sum::<usize>();
            assert_eq!(memo.stored, room);
            most_listed = most_listed.max(memo.stored);
        }
        (record, most_pairs, most_listed)
    }

    // Two stacks of `n` strips that cross. The strips of a stack share a corner and
    // two sides, so 3 of their sides run along those of the other strips.
    fn crossing_strips(n: u32) -> Segments {
        let mut segs = Segments::default();
        for (x, y, turn) in [(0.0, 0.0, 0.1_f64), (90.0, 80.0, 1.2)] {
            let at = |a: f64, b: f64| {
                let (sin, cos) = turn.sin_cos();
                (x + a * cos - b * sin, y + a * sin + b * cos)
            };
            for k in 0..n {
                let from = 200.0 * f64::from(k) / f64::from(n);
                let mut path = BezPath::new();
                path.move_to(at(from, 0.0));
                path.line_to(at(200.0, 0.0));
                path.line_to(at(200.0, 200.0));
                path.line_to(at(from, 200.0));
                path.close_path();
                segs.add_bez_path(&path).unwrap();
            }
        }
        segs
    }

    // Craft patch (scan memo): the sweep lines, the output events and the work a sweep
    // counts are the same with and without the lists of the last scans.
    #[test]
    fn scan_lists_keep_the_sweep_lines_and_the_work() {
        for (segs, eps) in [
            (crossing_strips(12), 1e-6),
            (crossing_strips(12), 0.5),
            (zigzag_band(40), 0.1),
            (star(31), 1e-6),
            (star(31), 1.0),
            (wavy_cubics(), 0.01),
            (wavy_cubics(), 0.25),
        ] {
            let [with, without] = [false, true].map(|off| {
                let mut sweeper = Sweeper::new(&segs, eps);
                sweeper.scan_memo.off = off;
                let (record, ..) = record_of(&mut sweeper, &segs);
                (record, sweeper.work())
            });
            assert!(with.0 == without.0, "sweep lines at {eps}");
            assert_eq!(with.1, without.1, "work at {eps}");
        }
    }

    // The scans across a bundle of segments that run along each other read most of
    // the pairs from the last scan's list.
    #[test]
    fn scans_across_a_bundle_read_the_last_scans_list() {
        let segs = crossing_strips(28);
        let mut sweeper = Sweeper::new(&segs, 1e-6);
        record_of(&mut sweeper, &segs);
        let memo = &sweeper.scan_memo;
        assert!(memo.compared * 2 < memo.read, "{} {}", memo.compared, memo.read);
        // The lists of the segments that left the sweep line are dropped: the ones left are
        // of segments that end at its last height.
        let left = memo.lists.keys().map(|(seg, _)| segs[*seg].end().y);
        assert_eq!(left.filter(|y| *y != sweeper.y).count(), 0);
    }

    // Past the most pairs the lists may hold, scans are not kept, and the sweep lines
    // stay the same.
    #[test]
    fn scan_lists_stay_within_their_limit() {
        let segs = crossing_strips(40);
        let mut sweeper = Sweeper::new(&segs, 1e-6);
        let (with, _, listed) = record_of(&mut sweeper, &segs);
        assert!(listed <= MAX_SCAN_MEMO && listed > MAX_SCAN_MEMO / 2, "{listed}");
        let mut sweeper = Sweeper::new(&segs, 1e-6);
        sweeper.scan_memo.off = true;
        assert!(with == record_of(&mut sweeper, &segs).0);
    }

    // A pair that a scan compared is read at the scan's height and before the height at
    // which its answer can change.
    #[test]
    fn a_scanned_pair_holds_until_its_order_changes() {
        // They cross at y = 0.5.
        let segs = mk_segs(&[(0.0, 1.0), (1.0, 0.0)]);
        let ids: Vec<SegIdx> = segs.indices().collect();
        let mut sweeper = Sweeper::new(&segs, 0.01);
        let (pair, read) = sweeper.scan_pair(ids[0], ids[1], ids[1], 0.1);
        assert!(!read && pair.touch.is_some());
        let until = pair.until.unwrap();
        assert!(until > 0.1 && until < 0.51, "{until}");
        assert!(pair.holds_at(0.1) && pair.holds_at(0.2));
        assert!(!pair.holds_at(until) && !pair.holds_at(0.05));
        let once = ScanPair { until: Some(0.1), ..pair };
        assert!(once.holds_at(0.1) && !once.holds_at(0.2));
        // Two segments that start together at the height are compared each time.
        let segs = mk_segs(&[(0.0, 0.0), (0.0, 1.0)]);
        let ids: Vec<SegIdx> = segs.indices().collect();
        let mut sweeper = Sweeper::new(&segs, 0.01);
        assert_eq!(sweeper.scan_pair(ids[0], ids[1], ids[1], 0.0).0.until, None);
    }

    #[test]
    fn ended_pairs_leave_the_comparison_cache() {
        let segs = zigzag_band(400);
        let (_, kept) = sweep_record(&segs, 0.1, false);
        let (_, evicted) = sweep_record(&segs, 0.1, true);
        assert!(kept >= 400, "{kept}");
        assert!(evicted * 10 < kept, "{evicted} {kept}");
    }

    #[test]
    fn evicting_comparisons_keeps_the_sweep_lines() {
        for (segs, eps) in [
            (zigzag_band(400), 0.1),
            (star(31), 1e-6),
            (star(31), 1.0),
            (wavy_cubics(), 0.01),
            (wavy_cubics(), 0.25),
        ] {
            let (kept, _) = sweep_record(&segs, eps, false);
            let (evicted, _) = sweep_record(&segs, eps, true);
            assert!(kept == evicted);
        }
    }

    // Craft patch (removal scan): many segments ending at one height share the
    // walk to the nearest live segment instead of each repeating it.
    #[test]
    fn removal_scans_share_the_run_of_ended_segments() {
        use kurbo::Shape as _;

        let mut path = BezPath::new();
        for i in 0..200 {
            let x = f64::from(i) * 3.0;
            path.extend(kurbo::Rect::new(x, 0.0, x + 1.0, 10.0).to_path(0.1));
        }
        let mut segs = Segments::default();
        segs.add_bez_path(&path).unwrap();

        let mut sweep = Sweeper::new(&segs, 1e-6);
        let mut bufs = SweepLineBuffers::default();
        while sweep.next_line(&mut bufs).is_some() {}
        // Walking the 400 vertical edges for every exit is 80,000 steps.
        assert!(
            sweep.removal_scan_steps < 1_600,
            "{} steps",
            sweep.removal_scan_steps
        );
    }

    // The removal scan's walk over segments that end at this y counts toward the work limit.
    #[test]
    fn removal_scan_counts_the_entries_it_visits() {
        let segs = mk_segs(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0), (3.0, 3.0)]);
        let ids: Vec<SegIdx> = segs.indices().collect();
        let mut sweep = Sweeper::new(&segs, 0.1);
        for (pos, &seg) in ids.iter().enumerate() {
            sweep.line.insert(pos, SegmentOrderEntry::new(seg, &segs, 0.1));
        }
        sweep.y = 1.0;
        let before = sweep.segments_passed;
        sweep.scan_for_removal(ids.len(), &mut EndedRuns::default());
        assert_eq!(sweep.segments_passed - before, ids.len() as u64);
    }

    // Craft patch (removal scan): two groups of segments end at y = 10, each
    // beside a taller rectangle whose edges continue, and their exits arrive
    // interleaved. Each group's walk is shared, and the intersection scans run
    // once from each taller rectangle instead of once per exit.
    #[test]
    fn removal_scans_run_once_from_each_live_segment() {
        use kurbo::Shape as _;

        let mut path = BezPath::new();
        for i in 0..100 {
            let x = f64::from(i) * 3.0;
            path.extend(kurbo::Rect::new(x, 0.0, x + 1.0, 10.0).to_path(0.1));
            path.extend(kurbo::Rect::new(x + 320.0, 0.0, x + 321.0, 10.0).to_path(0.1));
        }
        path.extend(kurbo::Rect::new(-10.0, 0.0, -5.0, 20.0).to_path(0.1));
        path.extend(kurbo::Rect::new(305.0, 0.0, 310.0, 20.0).to_path(0.1));
        let mut segs = Segments::default();
        segs.add_bez_path(&path).unwrap();

        let mut sweep = Sweeper::new(&segs, 1e-6);
        let mut bufs = SweepLineBuffers::default();
        while sweep.next_line(&mut bufs).is_some() {}
        // One scan per exit is 400 scans, and each walks a whole group.
        assert!(sweep.removal_scans <= 4, "{} scans", sweep.removal_scans);
        assert!(
            sweep.removal_scan_steps < 1_600,
            "{} steps",
            sweep.removal_scan_steps
        );
    }

    // At y = 1, removing a segment from a swap left a gap whose left
    // neighbor ended at y = 1, so the removal scans returned at once and a's
    // edge (0, 1)-(3, 3) and b's edge (3, 0)-(0, 2) became neighbors with no
    // event queued for their crossing at (0.75, 1.5).
    #[test]
    fn removal_scan_skips_segments_that_end() {
        use crate::{BinaryOp, FillRule, binary_op_with_eps, topology::Topology};

        fn poly(pts: &[(f64, f64)]) -> BezPath {
            let mut path = BezPath::new();
            path.move_to(pts[0]);
            for &q in &pts[1..] {
                path.line_to(q);
            }
            path.close_path();
            path
        }

        let a = poly(&[(3.0, 1.0), (3.0, 3.0), (0.0, 1.0)]);
        let b = poly(&[(3.0, 0.0), (0.0, 2.0), (3.0, 2.0), (0.0, 0.0), (0.0, 1.0)]);
        let eps = 1e-6;

        let top = Topology::from_paths_binary(&a, &b, eps).unwrap();
        let has_crossing = top.segment_indices().any(|s| {
            let h = s.first_half();
            [top.point(h), top.point(h.other_half())]
                .iter()
                .any(|p| (p.x - 0.75).abs() < 1e-4 && (p.y - 1.5).abs() < 1e-4)
        });
        assert!(has_crossing, "no output vertex at (0.75, 1.5)");

        let out =
            binary_op_with_eps(&a, &b, FillRule::NonZero, BinaryOp::Intersection, eps).unwrap();
        let area: f64 = out.contours().map(|c| signed_area(&c.path)).sum();
        assert!(
            (area.abs() - 1.125).abs() < 1e-4,
            "intersection area {area}"
        );
    }

    // Craft patch (work limit). Overlapping horizontal segments at one height:
    // the steps of the sweep line's range pass the limit, and the sweep stays
    // stopped when the limit is raised afterwards.
    #[test]
    fn work_limit_stays_exceeded_after_a_range_passes_it() {
        let n: u32 = 300;
        let mut segs = Segments::default();
        for i in 0..n {
            let x = f64::from(i);
            segs.add_points([Point::new(x, 0.0), Point::new(2.0 * f64::from(n) + x, 0.0)]);
        }
        // A vertical segment gives the sweep a second line, at y = 10.
        segs.add_points([Point::new(-5.0, 0.0), Point::new(-5.0, 10.0)]);
        let mut bufs = SweepLineBuffers::default();
        let mut range_bufs = SweepLineRangeBuffers::default();

        let mut sweep = Sweeper::new(&segs, 1e-6);
        let line = sweep.next_line(&mut bufs).unwrap();
        let line_work = line.state.work();

        let mut sweep = Sweeper::new(&segs, 1e-6);
        sweep.set_work_limit(line_work + 10);
        {
            let mut line = sweep.next_line(&mut bufs).unwrap();
            let mut range = line.next_range(&mut range_bufs, &segs).unwrap();
            while !range.work_limit_exceeded() {
                assert!(range.x().is_some(), "the range ended within the limit");
                range.increase_x();
            }
        }

        sweep.set_work_limit(u64::MAX);
        assert!(sweep.work_limit_exceeded());
        assert!(sweep.next_line(&mut bufs).is_none());
    }

    // Craft patch (bounds at the sweep line). Curves that all cross at one
    // height change places there and go on. Each is measured once for both
    // orders, which takes three of its heights: a little above the sweep line,
    // a little below it, and on it. The checks of `slow-asserts` measure more.
    #[cfg(not(feature = "slow-asserts"))]
    #[test]
    fn a_changed_range_measures_each_segment_once() {
        let solved = || curve::HEIGHTS_SOLVED.with(std::cell::Cell::get);
        let count = 21;
        let mut segs = Segments::default();
        for i in 0..count {
            let x = f64::from(i) - f64::from(count - 1) / 2.0;
            let mut path = BezPath::new();
            path.move_to((x, 0.0));
            path.curve_to((x, 0.3), (-x, 0.7), (-x, 1.0));
            segs.add_non_closed_bez_path(&path).unwrap();
        }
        let mut sweep = Sweeper::new(&segs, 1e-6);
        let mut bufs = SweepLineBuffers::default();
        let mut range_bufs = SweepLineRangeBuffers::default();
        let mut widest = 0;
        while let Some(mut line) = sweep.next_line(&mut bufs) {
            loop {
                let before = solved();
                if line.next_range(&mut range_bufs, &segs).is_none() {
                    break;
                }
                let heights = solved() - before;
                let changed = line.cur_interval().unwrap().segs.len();
                assert!(heights <= 3 * changed, "{heights} heights of {changed} curves");
                widest = widest.max(changed);
            }
        }
        assert!(widest > 2, "{widest} curves cross in one place");
    }

    // Craft patch (work limit). Many horizontal segments at one height and no
    // other segments: the sweep line stays empty, so finding the changed
    // intervals checks no positions, but sorting the horizontals counts.
    #[test]
    fn work_limit_counts_sorting_the_horizontals() {
        let count: u32 = 4096;
        let mut segs = Segments::default();
        for i in 0..count {
            let x = 3.0 * f64::from(i);
            segs.add_points([Point::new(x, 0.0), Point::new(x + 1.0, 0.0)]);
        }

        let mut bufs = SweepLineBuffers::default();
        let mut sweep = Sweeper::new(&segs, 1e-6);
        while sweep.next_line(&mut bufs).is_some() {}
        assert!(!sweep.work_limit_exceeded());
        let n = u64::from(count);
        let total = sweep.work();
        assert!(total >= n * u64::from(n.ilog2()), "{total} units of work");

        let mut sweep = Sweeper::new(&segs, 1e-6);
        sweep.set_work_limit(total / 2);
        assert!(sweep.next_line(&mut bufs).is_none());
        assert!(sweep.work_limit_exceeded());
    }

    proptest! {
    #[test]
    fn perturbation_test_f64(perturbations in prop::collection::vec(perturbation(f64_perturbation(0.1)), 1..5)) {
        run_perturbation(perturbations);
    }

    }
}
