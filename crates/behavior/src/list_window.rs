//! `ListWindow`: the scroll position of a long list whose rows are measured late, change size, come and go.

use crate::extent_index::ExtentIndex;
use crate::row_order::{Among, RowOrder, RowState};
use std::collections::HashSet;
use std::hash::Hash;
use std::ops::Range;

/// How near the end, in points, counts as at the end.
const AT_END: f64 = 0.5;
/// The guess for a row given without one: above 0, so that the row can come into view and be measured.
const LEAST_GUESS: f32 = 1.0;
/// Positions the person sets are whole numbers of 2^-23 point, as fine as the height of a row of a point or more, so
/// that adding heights to them rounds nothing.
const STEPS_PER_POINT: f64 = (1_u32 << 23) as f64;

/// A row given to a [`ListWindow`], with its key and extent.
#[derive(Clone, Debug, PartialEq)]
pub struct RowEntry<K> {
    key: K,
    extent: f32,
    state: RowState,
}

impl<K> RowEntry<K> {
    /// A measured row. `stamp` names what it was measured for, for example a hash of its content and width: the model
    /// only keeps it (`ListWindow::stamp`).
    pub fn exact(key: K, extent: f32, stamp: u64) -> Self {
        Self { key, extent, state: RowState::Exact(stamp) }
    }

    /// A row not measured yet, about `guess` long. A guess that is not above 0 counts as one point.
    pub fn pending(key: K, guess: f32) -> Self {
        Self { key, extent: if guess > 0.0 { guess } else { LEAST_GUESS }, state: RowState::Pending { asked: false } }
    }
}

/// The first row that intersects the view, with how far its top lies above the view's top edge: from 0 to less than its
/// extent, and below 0 only where the content starts below the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowAnchor<K> {
    /// The row's key.
    pub key: K,
    /// How far the row's top lies above the view's top edge, in points.
    pub offset: f64,
}

/// Where a [`ListWindow`] stands.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ListPosition<K> {
    /// At a row, which stays where it is while other rows change.
    Row(RowAnchor<K>),
    /// At the end, which stays in view while the content grows.
    End,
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
        let length = |value: f64| if value.is_finite() { value.max(0.0) } else { 0.0 };
        Self { before: length(before), after: length(after) }
    }
}

/// Where [`ListWindow::reveal`] puts a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RevealAlign {
    /// Its top at the view's top edge.
    Start,
    /// In the middle of the view; a row longer than the view as `Start`.
    Center,
    /// Its bottom at the view's bottom edge.
    End,
    /// Where it is if it shows wholly, otherwise at the nearer edge; a row longer than the view as `Start`.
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
    /// Its extent, which is a guess where `stamp` is `None`.
    pub extent: f32,
    /// What it was measured for, or `None` for a row that must be measured before anything is painted.
    pub stamp: Option<u64>,
}

/// The rows of a [`ListWindow`] that intersect the view and its overscan ([`ListWindow::window`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BuiltRows<K> {
    /// The positions of the rows in the list.
    pub range: Range<usize>,
    /// The rows, in order.
    pub rows: Vec<PlacedRow<K>>,
    /// The keys of those not measured, in order. Paint only when there are none: the places are final then.
    pub pending: Vec<K>,
}

#[derive(Clone, Debug, PartialEq)]
enum Place<K> {
    /// The row `key` has its top `top` points below the view's top edge. The row is the first in view once the rows in
    /// view are measured. Until then it is one that was on screen before, wherever it lies in the view now.
    Row {
        key: K,
        top: f64,
    },
    End,
}

/// A press on the scroll bar's thumb: what the thumb shows until its release.
#[derive(Clone, Copy, Debug)]
struct Hold {
    share: f64,
    size: f64,
}

/// The scroll position of a list of rows of any height, most of them out of view and not measured, for a log, a feed or a
/// timeline of a hundred thousand rows. It holds the rows' keys in order with their extents, and says which rows to build,
/// where each goes and which must be measured first. It draws and measures nothing.
///
/// # The rule
///
/// Nothing in view moves but by the person's own action. The position is a row and the place of its top in the view, never
/// a distance from the top of the content, so a change of the rows above cannot move it. The operations are of two kinds:
///
/// - **The person moves the view:** `scroll_by`, `reveal`, `follow_end`, `thumb_drag_to`.
/// - **The list changes under the view:** `set_extent`, `splice`, `mark_pending`, `mark_all_pending`, `set_view`. Every
///   row that is in view before and after keeps its top, down to the first row in view that changed. That row keeps its
///   top too and grows or shrinks at its bottom, so the rows below it in view move by the change. Only where the first
///   row in view would shrink out of the view that way does its bottom stay instead, and with it the rows below.
///
/// This holds bit for bit from one painted view to the next while every extent that is not 0 is at least 2^-m point and
/// the view with its overscan at most 2^(30-m) points long, for an m up to 17, however long the content is. Past that a top
/// can differ in its last places.
///
/// There are three exceptions:
///
/// - Where the view would show room past the end of the content (or before its start), it moves to the edge.
/// - While the list follows the end, the end keeps its place instead: a change moves the rows above it.
/// - A revealed row is put in its place again as it and the rows in view are measured.
///
/// # A pass
///
/// Take [`window`](Self::window); measure the rows in its `pending` and give their extents to
/// [`set_extent`](Self::set_extent); repeat until none is pending, then paint. A pending row's extent is a guess, which
/// must never show. Between passes measure what [`take_measure_work`](Self::take_measure_work) gives, so that rows are
/// measured before they come near the view.
///
/// Rows that come into view unmeasured above one that was on screen are placed upward from it: their true heights push
/// them up, and what the person was looking at moves only by the scroll.
///
/// # The end
///
/// A list that is [`end_anchored`](Self::end_anchored) starts at its end and follows it: the last row's bottom keeps its
/// place while rows are added or the last row grows. It stops when the person scrolls away and follows again when the view
/// is back within half a point of the end. Any other list follows only from `follow_end` until the person scrolls away.
///
/// # Cost
///
/// For `n` rows every operation takes O(log n) steps for each row it gives, takes or places. Only `mark_all_pending` and
/// a `splice` of all the rows go through the whole list.
#[derive(Clone, Debug)]
pub struct ListWindow<K> {
    rows: RowOrder<K>,
    extents: ExtentIndex,
    /// `None` without rows, unless the list follows its end.
    place: Option<Place<K>>,
    /// The row to put in its place again until the rows in view are measured.
    aim: Option<(K, RevealAlign)>,
    view: f64,
    overscan: Overscan,
    end_anchored: bool,
    end_aligned: bool,
    hold: Option<Hold>,
    /// Whether the last move was toward the start.
    backward: bool,
    /// Whether the person moved the view since the rows in view were last all measured.
    moved: bool,
}

impl<K: Clone + Eq + Hash> ListWindow<K> {
    /// A list without rows, in a view `view` points long, at its top.
    pub fn new(view: f64, overscan: Overscan) -> Self {
        Self {
            rows: RowOrder::default(),
            extents: ExtentIndex::default(),
            place: None,
            aim: None,
            view: length(view),
            overscan,
            end_anchored: false,
            end_aligned: false,
            hold: None,
            backward: false,
            moved: false,
        }
    }

    /// The list starts at its end and follows it whenever the view is there.
    #[must_use]
    pub fn end_anchored(mut self) -> Self {
        self.end_anchored = true;
        self.follow_end();
        self
    }

    /// Content shorter than the view lies at the view's bottom edge, not at its top.
    #[must_use]
    pub fn end_aligned(mut self) -> Self {
        self.end_aligned = true;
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
        self.rows.state(key).and_then(stamp)
    }

    /// The extents of the rows, guesses included, for an [`ExtentLayout`](crate::ExtentLayout).
    pub fn extents(&self) -> &ExtentIndex {
        &self.extents
    }

    /// The length of the content, guesses included.
    pub fn total(&self) -> f64 {
        self.extents.total()
    }

    /// How far the view's top edge lies from the start of the content, for a scroll bar. Rows above the view that change
    /// change it, although nothing in view moves: never keep it as the position.
    pub fn offset(&self) -> f64 {
        self.placed().map_or(0.0, |(at, top)| (self.extents.distance(0, at) - top).max(0.0))
    }

    /// Where the list stands; `None` without rows.
    pub fn position(&self) -> Option<ListPosition<K>> {
        let (at, top) = self.placed()?;
        if self.follows_end() {
            return Some(ListPosition::End);
        }
        let first = self.first_in_view(at, top);
        Some(ListPosition::Row(RowAnchor { key: self.key_at(first)?.clone(), offset: -self.top_of((at, top), first) }))
    }

    /// Whether the end of the content is in view, to within half a point.
    pub fn at_end(&self) -> bool {
        self.placed().is_none_or(|(at, top)| top + self.extents.distance(at, self.len()) - self.view <= AT_END)
    }

    /// Whether the end keeps its place while the content grows.
    pub fn follows_end(&self) -> bool {
        self.place == Some(Place::End)
    }

    /// The scroll bar's thumb: how far along its way it stands, from 0 to 1, and how much of the bar it takes, 1 where
    /// the content fits the view. Between `thumb_press` and `thumb_release` it stands where the pointer put it, in the
    /// size it had.
    pub fn thumb(&self) -> (f64, f64) {
        if let Some(hold) = self.hold {
            return (hold.share, hold.size);
        }
        let most = self.most();
        if most <= 0.0 {
            return (0.0, 1.0);
        }
        let share = if self.follows_end() { 1.0 } else { (self.offset() / most).clamp(0.0, 1.0) };
        (share, (self.view / self.total()).clamp(0.0, 1.0))
    }

    /// The rows that intersect the view and its overscan, with their places.
    pub fn window(&self) -> BuiltRows<K> {
        let mut built = BuiltRows { range: 0..0, rows: Vec::new(), pending: Vec::new() };
        let Some((at, top)) = self.placed() else { return built };
        built.range = self.reach(at, top);
        let mut top = self.top_of((at, top), built.range.start);
        for at in built.range.clone() {
            let Some((key, state)) = self.rows.row(at) else { break };
            if !state.is_exact() {
                built.pending.push(key.clone());
            }
            let extent = self.extents.extent(at);
            built.rows.push(PlacedRow { key: key.clone(), top, extent, stamp: stamp(state) });
            top += f64::from(extent);
        }
        built
    }

    /// Up to `most` rows to measure ahead of need: those of the window first, then outward from it, two in the direction
    /// of the last scroll for one in the other. A row is given once, until it is marked as pending again.
    pub fn take_measure_work(&mut self, most: usize) -> Vec<K> {
        let window = self.placed().map_or(0..0, |(at, top)| self.reach(at, top));
        // The wanted rows by their number: from `after` on, those at the window's start or later; before it, the earlier.
        let first = self.rows.count_before(window.start, Among::Wanted);
        let (mut before, mut after) = (first, first);
        let mut found = Vec::new();
        while found.len() < most {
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
            found.push(key.clone());
            if take_ahead {
                after += 1;
            } else {
                before -= 1;
            }
        }
        for key in &found {
            self.rows.set_state(key, RowState::Pending { asked: true });
        }
        found
    }

    /// Scrolls by `delta` points, toward the end where it is above 0, up to the ends of the content.
    pub fn scroll_by(&mut self, delta: f64) {
        let Some((at, top)) = self.placed().filter(|_| delta.is_finite() && delta != 0.0) else { return };
        self.backward = delta < 0.0;
        // At that end already: a list that follows its end goes on doing so.
        let at_limit = if self.backward { self.offset() <= 0.0 } else { self.follows_end() };
        if !at_limit {
            self.move_to(at, top - delta);
        }
    }

    /// Scrolls until the row `key` shows as `align` says, as far as the content allows. False if it is not in the list.
    pub fn reveal(&mut self, key: &K, align: RevealAlign) -> bool {
        let (Some(row), Some(placed)) = (self.index_of(key), self.placed()) else { return false };
        self.backward = self.top_of(placed, row) < 0.0;
        self.aim = Some((key.clone(), align));
        self.moved = true;
        self.settle();
        true
    }

    /// Scrolls to the end and follows it until the person scrolls away.
    pub fn follow_end(&mut self) {
        self.place = Some(Place::End);
        self.aim = None;
        self.backward = false;
        self.settle();
    }

    /// Stops following the end, without moving, until the view next comes to the end. For a row in view that the person
    /// opens while the list follows its end: the row then keeps its top.
    pub fn stop_following(&mut self) {
        if let Some(placed) = self.placed().filter(|_| self.follows_end()) {
            self.pin(placed.0, placed.1);
            self.settle();
        }
    }

    /// The person takes hold of the scroll bar's thumb. Nothing moves.
    pub fn thumb_press(&mut self) {
        let (share, size) = self.thumb();
        self.hold = Some(Hold { share, size });
    }

    /// The thumb, held by the person, is `share` of its way along the bar, from 0 to 1; without `thumb_press` before, this
    /// takes hold of it.
    ///
    /// The thumb keeps the size it had when pressed and stands where the pointer puts it, whatever is measured meanwhile.
    /// The content moves from where it is by the part of the rest of the way that the thumb moved: so it stays put while
    /// the thumb does, never jumps as rows are measured, and reaches each end of the content just as the thumb does.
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
        let (Some((at, top)), most) = (self.placed(), self.most()) else { return };
        if most <= 0.0 {
            return;
        }
        self.backward = share < from;
        if share >= 1.0 && self.end_anchored {
            self.follow_end();
        } else if share <= 0.0 || share >= 1.0 {
            let (row, align) = if share <= 0.0 { (0, RevealAlign::Start) } else { (self.len() - 1, RevealAlign::End) };
            if let Some(key) = self.key_at(row).cloned() {
                self.reveal(&key, align);
            }
        } else {
            let offset = self.offset();
            let to = if share > from { offset + (most - offset) * ((share - from) / (1.0 - from)) } else { offset * (share / from) };
            self.move_to(at, top - (to - offset));
        }
    }

    /// The person lets go of the thumb, which goes back to showing the position. Nothing in the list moves.
    pub fn thumb_release(&mut self) {
        self.hold = None;
    }

    /// The view is now `view` points long. The first row in view keeps its top, or the end its place where the list
    /// follows it.
    pub fn set_view(&mut self, view: f64) {
        self.view = length(view);
        self.settle();
    }

    /// Builds rows this far past the view.
    pub fn set_overscan(&mut self, overscan: Overscan) {
        self.overscan = overscan;
        self.settle();
    }

    /// The row `key` is measured: `extent` points long, for what `stamp` names. False if it is not in the list.
    pub fn set_extent(&mut self, key: &K, extent: f32, stamp: u64) -> bool {
        let Some(at) = self.index_of(key) else { return false };
        self.rows.set_state(key, RowState::Exact(stamp));
        let old = f64::from(self.extents.extent(at));
        self.extents.set(at, extent);
        let new = f64::from(self.extents.extent(at));
        if let Some(Place::Row { key: held, top }) = &mut self.place
            && held == key
            && *top + old > 0.0
            && *top + new <= 0.0
        {
            *top += old - new;
        }
        self.settle();
        true
    }

    /// The rows `keys` must be measured again. Each keeps its extent as the guess.
    pub fn mark_pending<'a>(&mut self, keys: impl IntoIterator<Item = &'a K>)
    where
        K: 'a,
    {
        for key in keys {
            self.rows.set_state(key, RowState::Pending { asked: false });
        }
    }

    /// Every row must be measured again, as when the width of the list changed. Each keeps its extent as the guess.
    pub fn mark_all_pending(&mut self) {
        self.rows.mark_all_pending();
    }

    /// Replaces the rows at `range` with `rows`, and gives the number of rows added. An empty range inserts before its
    /// start; the part of a range past the last row is ignored. A key is in a list once: a row whose key another row of
    /// the list or an earlier one of `rows` has is left out. A row that `range` removes and `rows` gives again is the same
    /// row.
    ///
    /// Where the first row in view is removed, the first row after it that was in view and is still in the list keeps its
    /// top. If there is none, the row now at the start of `range` goes where the removed row was, or to the view's top edge
    /// if that row began above it.
    pub fn splice(&mut self, range: Range<usize>, rows: impl IntoIterator<Item = RowEntry<K>>) -> usize {
        let start = range.start.min(self.len());
        let range = start..range.end.clamp(start, self.len());
        let mut given = HashSet::new();
        let rows: Vec<RowEntry<K>> =
            rows.into_iter().filter(|row| self.index_of(&row.key).is_none_or(|at| range.contains(&at)) && given.insert(row.key.clone())).collect();
        let added = rows.len();
        let held = self.placed().filter(|(at, _)| range.contains(at) && !self.follows_end());
        let shown = held.map_or(Vec::new(), |held| self.shown_from(held, range.end));

        self.extents.splice(range.clone(), rows.iter().map(|row| row.extent));
        self.rows.splice(range, rows.into_iter().map(|row| (row.key, row.state)).collect());

        if let Some((_, top)) = held {
            let top = top.max(0.0);
            if let Some((key, top)) = shown.into_iter().find(|(key, _)| self.index_of(key).is_some()) {
                self.place = Some(Place::Row { key, top });
            } else if start < self.len() {
                self.pin(start, top);
            } else if let Some(last) = self.len().checked_sub(1) {
                self.pin(last, top - f64::from(self.extents.extent(last)));
            }
        }
        self.settle();
        added
    }

    /// The rows from the one `held` names to the one at `end`, as far as they are in view, with their tops.
    fn shown_from(&self, held: (usize, f64), end: usize) -> Vec<(K, f64)> {
        let mut top = held.1;
        let mut shown = Vec::new();
        for at in held.0..=end {
            let Some(key) = self.key_at(at).filter(|_| top < self.view) else { break };
            shown.push((key.clone(), top));
            top += f64::from(self.extents.extent(at));
        }
        shown
    }

    /// The greatest offset.
    fn most(&self) -> f64 {
        (self.total() - self.view).max(0.0)
    }

    /// A row and the place of its top in the view, from which every other row's place follows. `None` without rows.
    fn placed(&self) -> Option<(usize, f64)> {
        let last = self.len().checked_sub(1)?;
        let (at, top) = match &self.place {
            Some(Place::Row { key, top }) => (self.index_of(key)?, Some(*top)),
            Some(Place::End) => (last, None),
            None => (0, Some(0.0)),
        };
        let (above, below) = (self.extents.distance(0, at), self.extents.distance(at, last + 1));
        let from_end = self.view - below;
        let fits = self.extents.distance(0, last + 1) <= self.view;
        Some((at, if fits { if self.end_aligned { from_end } else { above } } else { top.map_or(from_end, |top| top.min(above).max(from_end)) }))
    }

    /// The top of row `row` in the view, by the place of another.
    fn top_of(&self, (at, top): (usize, f64), row: usize) -> f64 {
        top + self.extents.distance(at, row)
    }

    /// The first row that intersects the view.
    fn first_in_view(&self, at: usize, top: f64) -> usize {
        self.extents.row_from(at, -top).min(self.len().saturating_sub(1))
    }

    /// The rows that intersect the view and its overscan.
    fn reach(&self, at: usize, top: f64) -> Range<usize> {
        self.extents.span_from(at, -self.overscan.before - top, self.view + self.overscan.after - top)
    }

    /// Names the position by the row at `at`, whose top is at `top`.
    fn pin(&mut self, at: usize, top: f64) {
        self.place = self.key_at(at).cloned().map(|key| Place::Row { key, top });
    }

    /// The person moves the view so that the top of row `at` is at `top`, as far as the content allows.
    fn move_to(&mut self, at: usize, top: f64) {
        self.pin(at, to_step(top));
        let Some((at, top)) = self.placed() else { return };
        // The position stays named by a row that was on screen, while one is, so that measuring the rows that come into
        // view moves them and not it. Those rows are measured, and lie nearest to the row that left the view.
        let mut view = self.extents.span_from(at, -top, self.view - top);
        let first = self.first_in_view(at, top);
        let is_exact = |at: &usize| self.rows.row(*at).is_some_and(|(_, state)| state.is_exact());
        let held = if view.contains(&at) {
            at
        } else if at < view.start {
            view.find(is_exact).unwrap_or(first)
        } else {
            view.rev().find(is_exact).unwrap_or(first)
        };
        self.pin(held, self.top_of((at, top), held));
        self.aim = None;
        self.moved = true;
        self.settle();
    }

    /// Puts the row that is being revealed in its place.
    fn take_aim(&mut self) {
        let Some((key, align)) = self.aim.take() else { return };
        let (Some(row), Some(placed)) = (self.index_of(&key), self.placed()) else { return };
        let extent = f64::from(self.extents.extent(row));
        let (top, end) = (self.top_of(placed, row), self.view - extent);
        let align = match align {
            RevealAlign::Nearest if end >= 0.0 && top > end => RevealAlign::End,
            RevealAlign::Nearest if top < 0.0 => RevealAlign::Start,
            align => align,
        };
        let to = match align {
            RevealAlign::End => Some(end),
            RevealAlign::Center if end >= 0.0 => Some(to_step(end * 0.5)),
            RevealAlign::Nearest if end >= 0.0 => None,
            _ => Some(0.0),
        };
        if let Some(top) = to {
            self.place = Some(Place::Row { key: key.clone(), top });
        }
        self.aim = Some((key, align));
    }

    /// After every change. Until all rows of the window are measured the position keeps the row it is named by, and an
    /// edge of the content reached by a guess is not kept. Once they are, what shows is final, and the position is the
    /// first row in view.
    fn settle(&mut self) {
        self.take_aim();
        let Some((at, top)) = self.placed() else {
            self.place = (self.end_anchored || self.follows_end()).then_some(Place::End);
            return;
        };
        let reach = self.reach(at, top);
        if self.rows.count_before(reach.start, Among::Pending) < self.rows.count_before(reach.end, Among::Pending) {
            return;
        }
        self.aim = None;
        let at_edge = matches!(&self.place, Some(Place::Row { top: named, .. }) if *named != top);
        let moved = std::mem::take(&mut self.moved) || at_edge;
        if self.end_anchored && moved && self.at_end() {
            self.place = Some(Place::End);
        } else if !self.follows_end() {
            let first = self.first_in_view(at, top);
            self.pin(first, self.top_of((at, top), first));
        }
    }

    /// The rows looked at since the last call.
    #[cfg(test)]
    pub(crate) fn take_work(&self) -> usize {
        self.rows.work.take()
    }
}

fn stamp(state: RowState) -> Option<u64> {
    match state {
        RowState::Exact(stamp) => Some(stamp),
        RowState::Pending { .. } => None,
    }
}

/// `value` in whole steps.
fn to_step(value: f64) -> f64 {
    (value * STEPS_PER_POINT).round() / STEPS_PER_POINT
}

/// The length of a view, in whole steps; 0 for one that is not a length.
fn length(view: f64) -> f64 {
    if view.is_finite() { to_step(view.max(0.0)) } else { 0.0 }
}
