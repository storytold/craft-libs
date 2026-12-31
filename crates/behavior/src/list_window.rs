//! `ListWindow`: the scroll position of a long list whose rows are measured late, change size, come and go.

use crate::extent_index::ExtentIndex;
use crate::row_order::{Among, RowOrder, RowState};
use std::collections::HashSet;
use std::hash::Hash;
use std::ops::Range;

/// How near the end, in points, counts as at the end for `at_end`.
const AT_END: f64 = 0.5;
/// The guess for a row given without one: above 0, so that the row can come into view and be measured.
const LEAST_GUESS: f32 = 1.0;
/// Positions the person sets are whole numbers of 2^-23 point, as fine as the height of a row of a point or more, so
/// that adding heights to them rounds nothing.
const STEPS_PER_POINT: f64 = (1_u32 << 23) as f64;
/// The most unmeasured rows a scroll may pass that are measured, so that it goes the distance asked. A longer scroll
/// lands by the guesses.
const MOST_ON_THE_WAY: usize = 128;
/// The most turns of the scroll remembered until the rows on the way are measured.
const MOST_TURNS: usize = 32;

/// A row given to a [`ListWindow`], with its key and extent.
#[derive(Clone, Debug, PartialEq)]
pub struct RowEntry<K> {
    key: K,
    extent: f32,
    stamp: Option<u64>,
}

impl<K> RowEntry<K> {
    /// A measured row. `stamp` names what it was measured for, for example a hash of its content and width: the model
    /// only keeps it (`ListWindow::stamp`).
    pub fn exact(key: K, extent: f32, stamp: u64) -> Self {
        Self { key, extent, stamp: Some(stamp) }
    }

    /// A row not measured yet, about `guess` long. A guess that is not above 0 counts as one point.
    pub fn pending(key: K, guess: f32) -> Self {
        Self { key, extent: if guess > 0.0 { guess } else { LEAST_GUESS }, stamp: None }
    }
}

/// A row's measured extent, for [`ListWindow::set_extent`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    extent: f32,
    stamp: u64,
    epoch: Option<u64>,
    keep: Option<(f64, f64)>,
}

impl Measurement {
    /// The row is `extent` points long, as measured for what `stamp` names.
    pub fn new(extent: f32, stamp: u64) -> Self {
        Self { extent, stamp, epoch: None, keep: None }
    }

    /// It answers a [`MeasureWork`] of this epoch, and is refused if the row was marked or replaced since. Use it for a row
    /// that was measured elsewhere, or later.
    #[must_use]
    pub fn answers(mut self, epoch: u64) -> Self {
        self.epoch = Some(epoch);
        self
    }

    /// What lay `old` points into the row now lies `new` points into it: a row in view then keeps that place where it is on
    /// screen, whatever changed before and after it in the row. For a caller that knows where in the row the change is.
    #[must_use]
    pub fn keeping(mut self, old: f64, new: f64) -> Self {
        self.keep = (old.is_finite() && new.is_finite()).then_some((old, new));
        self
    }
}

/// What became of a [`Measurement`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MeasureResult {
    /// The row has the extent.
    Set,
    /// The row was marked or replaced after the work was given out: it still has to be measured.
    Stale,
    /// No row has the key.
    Missing,
}

/// Rows to measure.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MeasureWork<K> {
    /// Their keys.
    pub keys: Vec<K>,
    /// When they were asked for, for [`Measurement::answers`].
    pub epoch: u64,
}

/// How far past the view rows are built, in points, so that they are measured before they come into view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Overscan {
    /// Before the view's start.
    pub before: f64,
    /// After the view's end.
    pub after: f64,
}

impl Overscan {
    /// `before` points before the view and `after` points after it. A value that is not above 0 counts as 0.
    pub fn new(before: f64, after: f64) -> Self {
        Self { before: length(before), after: length(after) }
    }
}

/// Where [`ListWindow::reveal`] puts a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RevealAlign {
    /// Its top at the view's top edge.
    Start,
    /// In the middle of the view.
    Center,
    /// Its bottom at the view's bottom edge.
    End,
    /// Where it is if it shows wholly, otherwise at the nearer edge.
    Nearest,
}

/// One row of a [`BuiltRows`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PlacedRow<K> {
    /// The row's key.
    pub key: K,
    /// Its top edge from the view's top edge, in points: below 0 for a row that starts above the view.
    pub top: f64,
    /// Its measured extent.
    pub extent: f32,
    /// What it was measured for.
    pub stamp: u64,
}

/// The rows of a [`ListWindow`] that intersect the view and its overscan, all of them measured.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BuiltRows<K> {
    /// The positions of the rows in the list.
    pub range: Range<usize>,
    /// The rows, in order. Those of extent 0 are left out, unless the list has no others.
    pub rows: Vec<PlacedRow<K>>,
}

/// What a [`ListWindow`] shows now.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WindowRows<K> {
    /// Rows to paint, at their final places.
    Ready(BuiltRows<K>),
    /// Not known until these rows are measured, and maybe more after them. Paint a placeholder, never one of the list's
    /// rows: every place would be a guess.
    NotReady(MeasureWork<K>),
}

impl<K> WindowRows<K> {
    /// The rows to paint, if they are known.
    pub fn ready(self) -> Option<BuiltRows<K>> {
        match self {
            Self::Ready(built) => Some(built),
            Self::NotReady(_) => None,
        }
    }
}

/// A place in a list, to come back to: also in another run, at another width, or before the row is measured.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SavedPosition<K> {
    /// The first row in view.
    pub key: K,
    /// How far into the row the view's top edge lies, in points.
    pub offset: f64,
    /// The row's extent then: at another one the same fraction of the row is taken.
    pub extent: f32,
    /// Whether the list followed its end.
    pub following: bool,
}

impl<K> SavedPosition<K> {
    /// The place `offset` points into the row `key`, which is `extent` long; or the end, if `following`.
    pub fn new(key: K, offset: f64, extent: f32, following: bool) -> Self {
        Self { key, offset, extent, following }
    }
}

/// Where a row's top lies, from the top of the area between the insets.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    /// Its top there.
    Top(f64),
    /// Its bottom that far below the area's bottom edge, or above it where below 0.
    Bottom(f64),
    /// The area's top edge `offset` into it when it is `of` long, and at the same fraction of it at another extent.
    Part { offset: f64, of: f64 },
    /// The area's top edge that far into it, or so far that a point of it shows.
    Within(f64),
    /// As `RevealAlign` says: which edge a long row shows is known once it is measured.
    Aligned(RevealAlign),
}

impl Edge {
    fn at(top: f64, extent: f32) -> Self {
        if top >= 0.0 || extent <= 0.0 { Self::Top(top) } else { Self::Part { offset: -top, of: f64::from(extent) } }
    }

    fn top(self, extent: f32, area: f64) -> f64 {
        let extent = f64::from(extent);
        match self {
            Self::Top(top) => top,
            Self::Bottom(below) => area + below - extent,
            Self::Part { offset, of } if of == extent => -offset,
            Self::Part { offset, of } => to_step(-offset * (extent / of)),
            Self::Within(offset) => -offset.min((extent - 1.0).max(0.0)),
            Self::Aligned(RevealAlign::End) if extent <= area => area - extent,
            Self::Aligned(RevealAlign::Center) if extent <= area => to_step((area - extent) * 0.5),
            Self::Aligned(_) => 0.0,
        }
    }
}

/// A position named by a row.
#[derive(Clone, Debug, PartialEq)]
struct RowPlace<K> {
    key: K,
    edge: Edge,
    /// How far the row lies below `edge`.
    shift: f64,
    /// The scrolls since, while rows on the way are not measured, one for each time they turned. A scroll that meets an end
    /// of the content stops there and the next starts from it, and where the ends are is known only by the measured rows.
    scrolls: Vec<f64>,
}

impl<K> RowPlace<K> {
    fn new(key: K, edge: Edge) -> Self {
        Self { key, edge, shift: 0.0, scrolls: Vec::new() }
    }

    fn scroll(&mut self, delta: f64) {
        // More turns than a person makes before one paint only add up.
        let full = self.scrolls.len() >= MOST_TURNS;
        match self.scrolls.last_mut() {
            Some(last) if full || (*last < 0.0) == (delta < 0.0) => *last += delta,
            _ => self.scrolls.push(delta),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Place<K> {
    /// The start of the content, whatever row is there.
    Start,
    /// The end, which the list follows.
    End,
    Row(RowPlace<K>),
}

/// A press on the scroll bar's thumb.
#[derive(Clone, Debug)]
struct Hold {
    /// Where the pointer put the thumb, and the size it had.
    share: f64,
    size: f64,
    /// The extents at the press, with the rows that came and went since: what the way of the thumb is a scale of.
    scale: ExtentIndex,
}

/// The scroll position of a list of rows of any height, most of them out of view and not measured, for a log, a feed or a
/// timeline of a hundred thousand rows. It holds the rows' keys in order with their extents, and says which rows to build,
/// where each goes and which must be measured first. It draws and measures nothing.
///
/// # The rule
///
/// Nothing in view moves but by the person's own action. The position is a row and the place of its top in the view, never
/// a distance from the top of the content, so a change of the rows above cannot move it.
///
/// **The person moves the view** with `scroll_by`, `reveal`, `follow_end`, `thumb_drag_to` and `restore`. All else
/// (`set_extent`, `splice`, `rekey`, `mark_pending`, `mark_all_pending`, `set_view`) changes the list under the view:
///
/// - The first row whose top is in view keeps it. The rows above, also one partly above the view, grow and shrink upward.
/// - Where one row fills the view, the same fraction of it stays at the view's top. Two cases know better: with
///   [`Measurement::keeping`] the place it names stays, and when the last row of a list grows without having been marked,
///   as text that streams in, it grows at its bottom.
/// - Where the first row whose top is in view is removed, the next one keeps its top, or else the row partly above the
///   view. If no row in view is left, as many rows as were removed take their places, scrolled as far into the row; with
///   more or fewer, the row now at the start of the range comes to where the removed one was.
///
/// A row's top is the same bit for bit from one ready window to the next while every extent that is not 0 is at least 2^-m
/// point and the view with its overscan at most 2^(30-m) points long, for an m up to 17, however long the content is.
///
/// Where the width or the view changes several times, the row that keeps its place is the one that was first when the
/// person last moved the view. So what was in view returns to its exact place when the width goes back to what it was
/// (`mark_all_pending`, then the old extents), or the view to its old length, if the person did not move it in between.
///
/// There are three exceptions:
///
/// - Where the view would show room past the end of the content or before its start, it moves to that edge. A view that
///   grew and moved so goes back as it shrinks again.
/// - A list that follows its end keeps the end in place: a change moves the rows above it.
/// - A list at its top that the person has not scrolled yet stays at the top ([`start_attached`](Self::start_attached)).
///
/// # A pass
///
/// [`window`](Self::window) gives the rows to paint once all rows in the view and its overscan are measured. Until then it
/// gives the rows to measure. Measure them, hand each to [`set_extent`](Self::set_extent) and ask again, or let
/// [`window_with`](Self::window_with) do that for as many rows as the pass has time for; when they are not enough, paint a
/// placeholder and go on in the next pass. Every round measures a row that was not measured, so a list settles after at
/// most as many as it has. In practice that is the rows of the view with its overscan and those a scroll passes, of which
/// at most 128 are measured: a longer scroll lands by the guesses, as a drag of the thumb does.
///
/// Between passes measure what [`take_measure_work`](Self::take_measure_work) gives, so that rows are measured before
/// they come near the view.
///
/// # The end
///
/// The list follows its end after `follow_end`. An [`end_anchored`](Self::end_anchored) list starts so, and also follows
/// when the person scrolls or drags toward the end and reaches it. Any move of the person away from the end stops it. No
/// other thing starts it: not a change of the list or the view, not a reveal, even where they leave the view at the end.
///
/// # Cost
///
/// For `n` rows every operation takes O(log n) steps for each row it gives, takes or places. Only `mark_all_pending` and
/// a `splice` of all the rows go through the whole list. A clone costs the same for any list, and a change after it copies
/// the parts it writes.
#[derive(Clone, Debug)]
pub struct ListWindow<K> {
    rows: RowOrder<K>,
    extents: ExtentIndex,
    place: Place<K>,
    /// Where the person last left the view. Changes of the width and the view go back to it, so that they add up to none.
    origin: Option<RowPlace<K>>,
    /// The row to reveal at the nearer edge, which is known once the rows in view are measured.
    aim: Option<K>,
    view: f64,
    /// What the view reserves at its start and end.
    insets: (f64, f64),
    overscan: Overscan,
    end_anchored: bool,
    end_aligned: bool,
    start_attached: bool,
    /// Whether the person moved the view: ever, and since the position was last named by the first row in view.
    scrolled: bool,
    moved: bool,
    hold: Option<Hold>,
    /// Whether the last move was toward the start.
    backward: bool,
    /// Whether the last move was a scroll toward the end, until it lands.
    toward_end: bool,
    /// Whether the list followed its end before a scroll, which changes nothing if all the content is in view.
    was_at_end: bool,
    /// Goes up with every change that a measurement asked for before may not know of.
    epoch: u64,
}

impl<K: Clone + Eq + Hash> ListWindow<K> {
    /// A list without rows, in a view `view` points long, at its top.
    pub fn new(view: f64, overscan: Overscan) -> Self {
        Self {
            rows: RowOrder::default(),
            extents: ExtentIndex::default(),
            place: Place::Start,
            origin: None,
            aim: None,
            view: length(view),
            insets: (0.0, 0.0),
            overscan,
            end_anchored: false,
            end_aligned: false,
            start_attached: true,
            scrolled: false,
            moved: false,
            hold: None,
            backward: false,
            toward_end: false,
            was_at_end: false,
            epoch: 0,
        }
    }

    /// The list starts at its end and follows it, and does so again when the person scrolls to the end.
    #[must_use]
    pub fn end_anchored(mut self) -> Self {
        self.end_anchored = true;
        self.place = Place::End;
        self
    }

    /// Content shorter than the view lies at the view's bottom edge, not at its top.
    #[must_use]
    pub fn end_aligned(mut self) -> Self {
        self.end_aligned = true;
        self
    }

    /// Whether a list that the person has not scrolled stays at its top, so that rows added above the first show. On from
    /// the start; when off, or once the person scrolls, the rows in view stay instead.
    #[must_use]
    pub fn start_attached(mut self, on: bool) -> Self {
        self.start_attached = on;
        self.settle();
        self
    }

    /// The number of rows.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether there are no rows.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The position of the row `key` in the list.
    pub fn index_of(&self, key: &K) -> Option<usize> {
        self.rows.index_of(key)
    }

    /// The key of the row at position `at`.
    pub fn key_at(&self, at: usize) -> Option<&K> {
        self.rows.row(at).map(|(key, _)| key)
    }

    /// What the row `key` was measured for; `None` for one that is not measured or not in the list.
    pub fn stamp(&self, key: &K) -> Option<u64> {
        self.rows.state(key).and_then(|state| state.stamp)
    }

    /// The extents of the rows, guesses included, for an [`ExtentLayout`](crate::ExtentLayout).
    pub fn extents(&self) -> &ExtentIndex {
        &self.extents
    }

    /// The length of the content, guesses included.
    pub fn total(&self) -> f64 {
        self.extents.total()
    }

    /// How far the content is scrolled from its start, for a scroll bar. Rows above the view that change change it,
    /// although nothing in view moves: never keep it as the position.
    pub fn offset(&self) -> f64 {
        self.placed().map_or(0.0, |(at, top)| (self.extents.distance(0, at) - top).max(0.0))
    }

    /// The place to come back to with [`restore`](Self::restore); `None` without rows.
    pub fn position(&self) -> Option<SavedPosition<K>> {
        let (at, top) = self.placed()?;
        let row = self.first_in_view(at, top);
        let offset = (-self.top_of((at, top), row)).max(0.0);
        Some(SavedPosition::new(self.key_at(row)?.clone(), offset, self.extents.extent(row), self.follows_end()))
    }

    /// Whether the end of the content is in view, to within half a point. This is where the view is; whether it stays there
    /// is [`follows_end`](Self::follows_end).
    pub fn at_end(&self) -> bool {
        self.placed().is_none_or(|(at, top)| top <= self.end_top(at) + AT_END)
    }

    /// Whether the list follows its end: the end keeps its place while the content grows.
    pub fn follows_end(&self) -> bool {
        self.place == Place::End
    }

    /// The scroll bar's thumb: how far along its way it stands, from 0 to 1, and how much of the bar it takes, 1 where
    /// the content fits the view. Between `thumb_press` and `thumb_release` it stands where the pointer put it, in the
    /// size it had.
    pub fn thumb(&self) -> (f64, f64) {
        self.hold.as_ref().map_or_else(|| self.true_thumb(), |hold| (hold.share, hold.size))
    }

    fn true_thumb(&self) -> (f64, f64) {
        let most = self.most();
        if most <= 0.0 {
            return (0.0, 1.0);
        }
        let share = if self.follows_end() { 1.0 } else { (self.offset() / most).clamp(0.0, 1.0) };
        (share, (self.area() / self.total()).clamp(0.0, 1.0))
    }

    /// The rows that intersect the view and its overscan, with their places; or, while one of them or of the rows a scroll
    /// passed is not measured, the rows to measure. A list with rows always gives one of them.
    ///
    /// Call it once per pass, for what is painted: the rows it gives are the ones the next changes leave in place.
    pub fn window(&mut self) -> WindowRows<K> {
        let mut built = BuiltRows { range: 0..0, rows: Vec::new() };
        let Some((at, top)) = self.placed() else { return WindowRows::Ready(built) };
        let pending = self.pending_in(self.needed(at, top));
        if !pending.is_empty() {
            let keys = pending.filter_map(|nth| self.key_at(self.rows.nth(nth, Among::Pending)?).cloned()).collect();
            return WindowRows::NotReady(MeasureWork { keys, epoch: self.epoch });
        }
        if self.is_settled() && matches!(self.place, Place::Row(_)) {
            self.name_by_first(at, top);
        }
        built.range = self.reach(at, top);
        let mut row = built.range.start;
        // Of rows of extent 0 only one that is alone is listed.
        let shown = self.extents.row_from(row, 0.0);
        if self.extents.extent(row) <= 0.0 && shown < built.range.end {
            row = shown;
        }
        let mut top = self.insets.0 + self.top_of((at, top), row);
        while row < built.range.end {
            let Some((key, RowState { stamp: Some(stamp), .. })) = self.rows.row(row) else { break };
            let extent = self.extents.extent(row);
            built.rows.push(PlacedRow { key: key.clone(), top, extent, stamp });
            top += f64::from(extent);
            row = self.extents.row_from(row, f64::from(extent)).max(row + 1);
        }
        WindowRows::Ready(built)
    }

    /// As `window`, but measures rows with `measure` until the window is ready, at most `budget` of them.
    pub fn window_with(&mut self, budget: usize, mut measure: impl FnMut(&K) -> Measurement) -> WindowRows<K> {
        let mut left = budget;
        loop {
            match self.window() {
                WindowRows::NotReady(work) if left > 0 => {
                    for key in work.keys.iter().take(left) {
                        self.set_extent(key, measure(key));
                        left -= 1;
                    }
                }
                window => return window,
            }
        }
    }

    /// Up to `most` rows to measure ahead of need: those `window` needs first, then outward from it, two in the direction
    /// of the last move for one in the other. A row is given once, until it is marked again or its work forgotten
    /// ([`forget_work`](Self::forget_work)).
    pub fn take_measure_work(&mut self, most: usize) -> MeasureWork<K> {
        let window = self.placed().map_or(0..0, |(at, top)| self.needed(at, top));
        // The wanted rows by their number: from `after` on, those at the window's start or later; before it, the earlier.
        let first = self.rows.count_before(window.start, Among::Wanted);
        let (mut before, mut after) = (first, first);
        let mut keys = Vec::new();
        while keys.len() < most {
            let behind = before.checked_sub(1).and_then(|nth| self.rows.nth(nth, Among::Wanted));
            let ahead = self.rows.nth(after, Among::Wanted);
            let (far_behind, far_ahead) = (behind.map(|at| window.start - at), ahead.map(|at| (at + 1).saturating_sub(window.end)));
            let take_ahead = match (far_behind, far_ahead) {
                (_, Some(0)) | (None, Some(_)) => true,
                (_, None) => false,
                (Some(behind), Some(ahead)) if self.backward => ahead.saturating_mul(2) < behind,
                (Some(behind), Some(ahead)) => ahead <= behind.saturating_mul(2),
            };
            let Some(key) = (if take_ahead { ahead } else { behind }).and_then(|at| self.key_at(at)) else { break };
            keys.push(key.clone());
            if take_ahead {
                after += 1;
            } else {
                before -= 1;
            }
        }
        for key in &keys {
            self.set_asked(key, true);
        }
        MeasureWork { keys, epoch: self.epoch }
    }

    /// Offers the rows that were given out and not answered again, for a caller whose measuring was given up or takes too
    /// long. An answer that still comes is taken.
    pub fn forget_work(&mut self) {
        while let Some(key) = self.rows.nth(0, Among::Asked).and_then(|at| self.key_at(at)).cloned() {
            self.set_asked(&key, false);
        }
    }

    fn set_asked(&mut self, key: &K, asked: bool) {
        if let Some(state) = self.rows.state(key) {
            self.rows.set_state(key, RowState { asked, ..state });
        }
    }

    /// Scrolls by `delta` points, toward the end where it is above 0, up to the ends of the content. What is in view moves
    /// by that distance, however long the rows on the way turn out to be; only a scroll past more than 128 rows that are
    /// not measured goes by their guesses.
    pub fn scroll_by(&mut self, delta: f64) {
        if !delta.is_finite() || delta == 0.0 || self.is_empty() {
            return;
        }
        self.backward = delta < 0.0;
        if self.aim.is_some() {
            self.take_aim();
        }
        let at_limit = match self.place {
            Place::Start => self.backward,
            Place::End => !self.backward,
            Place::Row(_) => self.backward && self.offset() <= 0.0 && self.is_settled(),
        };
        if at_limit {
            return;
        }
        let was_at_end = self.was_at_end || self.follows_end();
        let Some(mut place) = self.row_place() else { return };
        place.scroll(to_step(delta));
        self.move_to(place, delta > 0.0);
        self.was_at_end = was_at_end;
        self.land_far_scroll();
        self.settle();
    }

    /// Lands by the guesses if the scroll passed too many rows that are not measured.
    fn land_far_scroll(&mut self) {
        let Some((at, top)) = self.placed() else { return };
        let reach = self.reach(at, top);
        if self.pending_in(self.needed(at, top)).len() - self.pending_in(reach).len() <= MOST_ON_THE_WAY {
            return;
        }
        let (row, edge) = if top <= self.end_top(at) {
            (self.len() - 1, Edge::Bottom(0.0))
        } else if self.offset() <= 0.0 {
            (0, Edge::Top(0.0))
        } else if self.backward {
            let last = self.extents.span_from(at, -top, self.area() - top).end.saturating_sub(1);
            (last, Edge::Bottom(self.top_of((at, top), last) + f64::from(self.extents.extent(last)) - self.area()))
        } else {
            let first = self.first_in_view(at, top);
            (first, Edge::at(self.top_of((at, top), first), self.extents.extent(first)))
        };
        self.pin(row, edge);
    }

    /// Scrolls until the row `key` shows as `align` says, as far as the content allows; a row longer than the view shows
    /// its start. It lands so once the rows there are measured, whatever they were guessed to be and in any order. A list
    /// that follows its end stops doing so, but for a `Nearest` row that shows wholly. False if it is not in the list.
    pub fn reveal(&mut self, key: &K, align: RevealAlign) -> bool {
        let (Some(row), Some(placed)) = (self.index_of(key), self.placed()) else { return false };
        self.backward = self.top_of(placed, row) < 0.0;
        if align == RevealAlign::Nearest {
            self.aim = Some(key.clone());
            (self.scrolled, self.toward_end) = (true, false);
        } else {
            self.move_to(RowPlace::new(key.clone(), Edge::Aligned(align)), false);
        }
        self.settle();
        true
    }

    /// Scrolls to the end and follows it until the person moves away from it.
    pub fn follow_end(&mut self) {
        (self.place, self.origin, self.aim) = (Place::End, None, None);
        (self.scrolled, self.backward, self.toward_end, self.was_at_end) = (true, false, false, false);
    }

    /// Stops following the end, without moving, until the person scrolls to it again. For a row in view that the person
    /// opens while the list follows its end: the row then grows downward.
    pub fn stop_following(&mut self) {
        if self.follows_end() {
            (self.place, self.scrolled, self.moved) = (Place::Start, true, true);
            if let Some(last) = self.len().checked_sub(1) {
                self.pin(last, Edge::Bottom(0.0));
            }
            self.settle();
        }
    }

    /// Goes back to a position. If its row is not measured, or measured at another width, it shows at the same fraction.
    /// False if the row is not in the list and the position does not follow the end.
    pub fn restore(&mut self, position: &SavedPosition<K>) -> bool {
        if position.following {
            self.follow_end();
            return true;
        }
        if self.index_of(&position.key).is_none() {
            return false;
        }
        let offset = if position.offset.is_finite() { position.offset.max(0.0).min(f64::from(position.extent.max(0.0))) } else { 0.0 };
        self.move_to(RowPlace::new(position.key.clone(), Edge::at(-offset, position.extent)), false);
        self.settle();
        true
    }

    /// The person takes hold of the scroll bar's thumb. Nothing moves.
    pub fn thumb_press(&mut self) {
        let (share, size) = self.thumb();
        self.hold = Some(Hold { share, size, scale: self.extents.clone() });
    }

    /// The thumb, held by the person, is `share` of its way along the bar, from 0 to 1; without `thumb_press` before, this
    /// takes hold of it.
    ///
    /// The bar is a scale of the list as it was at the press: a share names a row and a fraction of it by the extents of
    /// then, and that place comes to the view's top. So a share always means the same place, whatever way the thumb came and
    /// whatever was measured meanwhile, and a thumb that is held still moves nothing. Near the end of the bar the rows of
    /// the last view, where they turned out longer, are spread over the rest of the way, so that 1 is the end.
    pub fn thumb_drag_to(&mut self, share: f64) {
        if share.is_nan() {
            return;
        }
        if self.hold.is_none() {
            self.thumb_press();
        }
        let share = share.clamp(0.0, 1.0);
        let Some(hold) = self.hold.as_mut().filter(|hold| hold.share != share) else { return };
        let from = std::mem::replace(&mut hold.share, share);
        let Some((row, edge, shift)) = self.place_of_share(share) else { return };
        self.backward = share < from;
        if share >= 1.0 && self.end_anchored {
            self.follow_end();
        } else if let Some(key) = self.key_at(row).cloned() {
            self.move_to(RowPlace { shift, ..RowPlace::new(key, edge) }, share > from);
            self.settle();
        }
    }

    /// The row the thumb stands for at `share`, where it lies, and how far below that. `None` where the content fits.
    fn place_of_share(&self, share: f64) -> Option<(usize, Edge, f64)> {
        let (scale, most) = (&self.hold.as_ref()?.scale, self.most());
        if most <= 0.0 {
            return None;
        }
        if share <= 0.0 {
            return Some((0, Edge::Top(0.0), 0.0));
        }
        if share >= 1.0 {
            return Some((self.len() - 1, Edge::Bottom(0.0), 0.0));
        }
        // The two indexes have the same rows, as every splice changes both.
        let farthest = (scale.total() - self.area()).max(0.0);
        let there = |pos: f64| scale.at(pos).map(|(row, into)| (row, Edge::at(-into, scale.extent(row))));
        let offset_of = |(row, edge): (usize, Edge)| self.extents.start(row) - edge.top(self.extents.extent(row), self.area());
        let (row, edge) = there(farthest * share).unwrap_or((0, Edge::Top(0.0)));
        let short = most - there(farthest).map_or(0.0, offset_of);
        let shift = if short > 0.0 {
            // As much of the way as is left over, so that the last part is not a leap. All of it for a list that fitted.
            let way = short.min(farthest);
            let done = if way > 0.0 { ((farthest * share - (farthest - way)) / way).clamp(0.0, 1.0) } else { share };
            -to_step(short * done)
        } else {
            0.0
        };
        Some((row, edge, shift))
    }

    /// The person lets go of the thumb. Gives the share where it stood and the one that shows the position, so that a view
    /// can ease the thumb from one to the other; the content does not move.
    pub fn thumb_release(&mut self) -> (f64, f64) {
        let held = self.thumb().0;
        self.hold = None;
        (held, self.thumb().0)
    }

    /// The view is now `view` points long.
    pub fn set_view(&mut self, view: f64) {
        self.take_origin(false);
        self.view = length(view);
        self.settle();
    }

    /// The view reserves `before` points at its start and `after` at its end, for rows or bars that do not scroll. The
    /// content starts and ends between them, and a revealed row lands there; rows under them are built, and stay where they
    /// are on screen when the insets change.
    pub fn set_insets(&mut self, before: f64, after: f64) {
        let insets = (length(before), length(after));
        if let Place::Row(place) = &mut self.place {
            place.shift += self.insets.0 - insets.0;
        }
        (self.insets, self.origin) = (insets, None);
        self.settle();
    }

    /// Builds rows this far past the view.
    pub fn set_overscan(&mut self, overscan: Overscan) {
        self.overscan = overscan;
        self.settle();
    }

    /// The row `key` is measured.
    pub fn set_extent(&mut self, key: &K, measured: Measurement) -> MeasureResult {
        let (Some(at), Some(state)) = (self.index_of(key), self.rows.state(key)) else { return MeasureResult::Missing };
        if measured.epoch.is_some_and(|epoch| epoch < state.since) {
            return MeasureResult::Stale;
        }
        let old = self.extents.extent(at);
        // The place that is kept is known by the rows in view, so only while they are measured, or by the row that names
        // the position.
        let shown = measured.keep.and(self.placed()).filter(|_| self.is_settled()).map(|placed| self.top_of(placed, at));
        self.extents.set(at, measured.extent);
        let new = self.extents.extent(at);
        self.rows.set_state(key, RowState { stamp: Some(measured.stamp), asked: false, ..state });

        let (area, is_last) = (self.area(), at + 1 == self.len());
        if let Place::Row(place) = &mut self.place {
            let names_position = place.key == *key;
            let top = if names_position && matches!(place.edge, Edge::Top(_) | Edge::Part { .. }) {
                Some(place.edge.top(old, area))
            } else {
                shown.filter(|&top| top < area && top + f64::from(old) > 0.0)
            };
            if let (Some((from, to)), Some(top)) = (measured.keep, top) {
                if !names_position {
                    *place = RowPlace::new(key.clone(), Edge::Top(0.0));
                }
                place.edge = Edge::at(top + from - to, new);
                self.origin = None;
            } else if names_position && is_last && state.stamp.is_some() && new > old && matches!(place.edge, Edge::Part { .. }) {
                place.edge = Edge::at(place.edge.top(old, area), new);
            }
        }
        self.settle();
        MeasureResult::Set
    }

    /// The rows `keys` must be measured again. Each keeps its extent as the guess, or one point where that is 0. A row that
    /// only grew at its end needs no mark: give its new extent.
    pub fn mark_pending<'a>(&mut self, keys: impl IntoIterator<Item = &'a K>)
    where
        K: 'a,
    {
        self.epoch += 1;
        for key in keys {
            let Some(at) = self.index_of(key) else { continue };
            self.rows.set_state(key, RowState { stamp: None, asked: false, since: self.epoch });
            if self.extents.extent(at) <= 0.0 {
                self.extents.set(at, LEAST_GUESS);
            }
        }
    }

    /// Every row must be measured again, as when the width of the list changed. Each keeps its extent as the guess, or one
    /// point where that is 0.
    pub fn mark_all_pending(&mut self) {
        self.take_origin(true);
        self.epoch += 1;
        self.rows.mark_all(self.epoch);
        self.extents.raise_zeros(LEAST_GUESS);
    }

    /// Gives the row `old` the key `new`, as when an entry that was shown early gets its lasting key. Nothing else changes.
    /// False, and no change, if `old` is not in the list or `new` is.
    pub fn rekey(&mut self, old: &K, new: K) -> bool {
        if self.index_of(old).is_none() || self.index_of(&new).is_some() {
            return false;
        }
        self.rows.rename(old, new.clone());
        let place = if let Place::Row(place) = &mut self.place { Some(&mut place.key) } else { None };
        for key in [place, self.origin.as_mut().map(|origin| &mut origin.key), self.aim.as_mut()].into_iter().flatten() {
            if key == old {
                *key = new.clone();
            }
        }
        true
    }

    /// Replaces the rows at `range` with `rows`, and gives the number of rows added. An empty range inserts before its
    /// start; the part of a range past the last row is ignored. A key is in a list once: a row whose key another row of
    /// the list or an earlier one of `rows` has is left out. A row that `range` removes and `rows` gives again is the same
    /// row.
    pub fn splice(&mut self, range: Range<usize>, rows: impl IntoIterator<Item = RowEntry<K>>) -> usize {
        self.epoch += 1;
        let start = range.start.min(self.len());
        let range = start..range.end.clamp(start, self.len());
        let held = match &self.place {
            Place::Row(place) => self.index_of(&place.key).filter(|at| range.contains(at)).zip(self.placed()),
            _ => None,
        };
        // The rows of `range` that stay, by their old positions, while their places count.
        let mut stay = Vec::new();
        let (mut given, mut added) = (HashSet::new(), Vec::new());
        for row in rows {
            let old = self.index_of(&row.key);
            if old.is_none_or(|at| range.contains(&at)) && given.insert(row.key.clone()) {
                stay.extend(old.filter(|_| held.is_some()).map(|at| (at, row.key.clone())));
                added.push(row);
            }
        }
        let staying = held.and_then(|(_, placed)| {
            // The nearest rows around that have an extent.
            let around = [self.extents.row_from(start, -f64::MIN_POSITIVE), self.extents.row_from(range.end, 0.0)];
            let around = around.into_iter().filter(|at| !range.contains(at));
            stay.extend(around.filter_map(|at| Some((at, self.key_at(at)?.clone()))));
            self.first_to_hold(placed, stay)
        });

        self.extents.splice(range.clone(), added.iter().map(|row| row.extent));
        if let Some(hold) = &mut self.hold {
            hold.scale.splice(range.clone(), added.iter().map(|row| row.extent));
        }
        let (count, removed, since) = (added.len(), range.len(), self.epoch);
        self.rows.splice(range, added.into_iter().map(|row| (row.key, RowState { stamp: row.stamp, asked: false, since })).collect());

        if let Some((at, placed)) = held {
            let top = placed.1;
            if let Some(place) = staying {
                self.place = Place::Row(place);
            } else if count == removed {
                self.pin(at, if top < 0.0 { Edge::Within(-top) } else { Edge::Top(top) });
            } else if start < self.len() {
                self.pin(start, Edge::Top(top.clamp(0.0, self.area())));
            } else if let Some(last) = self.len().checked_sub(1) {
                self.pin(last, Edge::Bottom(top.clamp(0.0, self.area()) - self.area()));
            }
        }
        self.origin = self.origin.take().filter(|origin| held.is_none() && self.index_of(&origin.key).is_some());
        self.aim = self.aim.take().filter(|key| self.index_of(key).is_some());
        self.settle();
        count
    }

    /// Of the rows at the given positions that are in view, the first after the one that names the position, or else the
    /// last before it. Rows before it came since the last paint, or lie partly above the view.
    fn first_to_hold(&self, placed: (usize, f64), rows: Vec<(usize, K)>) -> Option<RowPlace<K>> {
        let area = self.area();
        rows.into_iter()
            .map(|(at, key)| (at, self.top_of(placed, at), self.extents.extent(at), key))
            .filter(|(_, top, extent, _)| *extent > 0.0 && *top < area && top + f64::from(*extent) > 0.0)
            .min_by_key(|(at, ..)| (*at < placed.0, at.abs_diff(placed.0)))
            .map(|(_, top, extent, key)| RowPlace::new(key, Edge::at(top, extent)))
    }

    /// The view less its insets: the room the rows scroll in, from whose top edge all tops here are measured.
    fn area(&self) -> f64 {
        (self.view - self.insets.0 - self.insets.1).max(0.0)
    }

    /// The greatest offset.
    fn most(&self) -> f64 {
        (self.total() - self.area()).max(0.0)
    }

    /// The top of row `at` when the end of the content is at the area's bottom edge, or its start at the top edge if it
    /// fits.
    fn end_top(&self, at: usize) -> f64 {
        let above = self.extents.distance(0, at);
        if self.fits() && !self.end_aligned { above } else { self.area() - self.extents.distance(at, self.len()) }
    }

    fn fits(&self) -> bool {
        self.extents.distance(0, self.len()) <= self.area()
    }

    /// A row and the place of its top, from which every other row's place follows. `None` without rows.
    fn placed(&self) -> Option<(usize, f64)> {
        self.placed_by(match &self.place {
            Place::Row(place) => Some(place),
            _ => None,
        })
    }

    /// As `placed`, for the position `place`; without one, for the start or the end.
    fn placed_by(&self, place: Option<&RowPlace<K>>) -> Option<(usize, f64)> {
        let last = self.len().checked_sub(1)?;
        let Some(place) = place else {
            return Some(if self.follows_end() { (last, self.end_top(last)) } else { (0, if self.fits() { self.end_top(0) } else { 0.0 }) });
        };
        let at = self.index_of(&place.key)?;
        let (start, end) = (self.extents.distance(0, at), self.end_top(at));
        if self.fits() {
            return Some((at, end));
        }
        let top = place.edge.top(self.extents.extent(at), self.area()) + place.shift;
        let within = |top: f64| top.min(start).max(end);
        Some((at, place.scrolls.iter().fold(within(top), |top, delta| within(top - delta))))
    }

    /// The top of row `row`, by the place of another.
    fn top_of(&self, (at, top): (usize, f64), row: usize) -> f64 {
        top + self.extents.distance(at, row)
    }

    /// The first row in view.
    fn first_in_view(&self, at: usize, top: f64) -> usize {
        self.extents.row_from(at, -top).min(self.len().saturating_sub(1))
    }

    /// The rows that intersect the view and its overscan: at least one.
    fn reach(&self, at: usize, top: f64) -> Range<usize> {
        let from = -self.insets.0 - self.overscan.before;
        let to = self.view - self.insets.0 + self.overscan.after;
        let reach = self.extents.span_from(at, from - top, to - top);
        if reach.is_empty() {
            let first = self.first_in_view(at, top);
            return first..first + 1;
        }
        reach
    }

    /// The rows that must be measured for the places in view to be known: those in reach, and those between them and the
    /// row that names the position.
    fn needed(&self, at: usize, top: f64) -> Range<usize> {
        let reach = self.reach(at, top);
        reach.start.min(at)..reach.end.max(at + 1)
    }

    /// The numbers, among all the rows not measured, of those in `rows`.
    fn pending_in(&self, rows: Range<usize>) -> Range<usize> {
        self.rows.count_before(rows.start, Among::Pending)..self.rows.count_before(rows.end, Among::Pending)
    }

    /// Whether all that shows is measured.
    fn is_settled(&self) -> bool {
        self.view > 0.0 && self.placed().is_some_and(|(at, top)| self.pending_in(self.needed(at, top)).is_empty())
    }

    fn pin(&mut self, at: usize, edge: Edge) {
        if let Some(key) = self.key_at(at).cloned() {
            self.place = Place::Row(RowPlace::new(key, edge));
        }
    }

    /// The position as a row's place.
    fn row_place(&self) -> Option<RowPlace<K>> {
        let (at, edge) = match &self.place {
            Place::Row(place) => return Some(place.clone()),
            Place::Start => (0, Edge::Top(0.0)),
            Place::End => (self.len().checked_sub(1)?, Edge::Bottom(0.0)),
        };
        Some(RowPlace::new(self.key_at(at)?.clone(), edge))
    }

    /// The person moves the view to `place`.
    fn move_to(&mut self, place: RowPlace<K>, toward_end: bool) {
        (self.place, self.origin, self.aim) = (Place::Row(place), None, None);
        (self.scrolled, self.moved, self.toward_end, self.was_at_end) = (true, true, toward_end, false);
    }

    /// Goes back to where the person left the view, if the rows still lie as they do from there; with `in_view`, only while
    /// the row that names it shows, as it is the one that will stay.
    fn take_origin(&mut self, in_view: bool) {
        if !self.is_settled() || !matches!(self.place, Place::Row(_)) {
            return;
        }
        let Some(origin) = self.origin.take() else { return };
        if let (Some(now), Some((at, top))) = (self.placed(), self.placed_by(Some(&origin)))
            && self.top_of(now, at) == top
            && (!in_view || (top < self.area() && top + f64::from(self.extents.extent(at)) >= 0.0))
        {
            self.place = Place::Row(origin.clone());
            self.origin = Some(origin);
        }
    }

    /// Names the position by the row that is revealed at the nearer edge, unless it shows wholly.
    fn take_aim(&mut self) {
        let Some(key) = self.aim.take() else { return };
        let (Some(row), Some(placed)) = (self.index_of(&key), self.placed()) else { return };
        let top = self.top_of(placed, row);
        let align = if top < 0.0 {
            RevealAlign::Start
        } else if top + f64::from(self.extents.extent(row)) > self.area() {
            RevealAlign::End
        } else {
            return;
        };
        self.move_to(RowPlace::new(key, Edge::Aligned(align)), false);
    }

    /// After every change. Until all rows that show are measured, the position keeps the row it is named by, and an edge of
    /// the content that is reached by a guess is not kept. Once they are, what shows is final. After a move of the person
    /// the position is then named by the first row; after another change it keeps its row until `window` shows the rows, as
    /// the row that must not move is one that was on screen, not one that came since.
    fn settle(&mut self) {
        if self.is_empty() {
            if !self.follows_end() {
                self.place = Place::Start;
            }
            (self.origin, self.aim) = (None, None);
            return;
        }
        if self.place == Place::Start && (self.scrolled || !self.start_attached) {
            self.pin(0, Edge::Top(0.0));
        }
        if self.aim.is_some() && self.is_settled() {
            self.take_aim();
        }
        let Some((at, top)) = self.placed().filter(|_| self.is_settled()) else { return };
        let may_follow = std::mem::take(&mut self.toward_end) && self.end_anchored;
        let may_follow = std::mem::take(&mut self.was_at_end) || may_follow;
        if may_follow && (self.fits() || top <= self.end_top(at)) {
            (self.place, self.origin) = (Place::End, None);
        } else if matches!(self.place, Place::Row(_)) {
            if std::mem::take(&mut self.moved) {
                self.name_by_first(at, top);
            } else {
                self.pin(at, Edge::at(top, self.extents.extent(at)));
            }
            if let (None, Place::Row(place)) = (&self.origin, &self.place) {
                self.origin = Some(place.clone());
            }
        }
    }

    /// Names the position by the first row whose top is in view, or the one that fills it.
    fn name_by_first(&mut self, at: usize, top: f64) {
        let mut row = self.first_in_view(at, top);
        let next = self.extents.row_from(row, f64::from(self.extents.extent(row)));
        if self.top_of((at, top), row) < 0.0 && next < self.len() && self.top_of((at, top), next) < self.area() {
            row = next;
        }
        self.pin(row, Edge::at(self.top_of((at, top), row), self.extents.extent(row)));
    }

    /// The rows looked at since the last call.
    #[cfg(test)]
    pub(crate) fn take_work(&self) -> usize {
        self.rows.work.take()
    }

    /// What the changes since the clone `old` wrote, in rows and tree entries.
    #[cfg(test)]
    pub(crate) fn written_since(&self, old: &Self) -> usize {
        self.rows.written_since(&old.rows) + self.extents.written_since(&old.extents)
    }
}

/// `value` in whole steps.
fn to_step(value: f64) -> f64 {
    (value * STEPS_PER_POINT).round() / STEPS_PER_POINT
}

/// A length in whole steps; 0 for a number that is not one.
fn length(value: f64) -> f64 {
    if value.is_finite() { to_step(value.max(0.0)) } else { 0.0 }
}
