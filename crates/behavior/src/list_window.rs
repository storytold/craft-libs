//! `ListWindow`: the scroll position of a long list whose rows are measured late, change size, come and go.

use crate::extent_index::ExtentIndex;
use crate::row_order::{Among, Given, RowOrder, RowState};
use serde::{Deserialize, Serialize};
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
/// lands by the typical extent.
const MOST_ON_THE_WAY: usize = 128;
/// The most turns of the scroll remembered until the rows on the way are measured.
const MOST_TURNS: usize = 32;
/// Longer than any content: a scroll by more goes no further.
const FARTHEST: f64 = (1_u64 << 60) as f64;
/// The rows looked at for how long an unmeasured one is guessed.
const GUESSES_LOOKED_AT: usize = 16;
/// The most removed rows whose extents are looked at.
const MOST_COUNTED: usize = 4096;
/// How far, in points, the content may lie from where the held thumb stands for by rounding alone.
const THUMB_SLIP: f64 = 0.01;

/// A row given to a [`ListWindow`], with its key and extent.
#[derive(Clone, Debug, PartialEq)]
pub struct RowEntry<K> {
    key: K,
    extent: f32,
    stamp: Option<u64>,
    provisional: bool,
}

impl<K> RowEntry<K> {
    /// A measured row. `stamp` names what it was measured for, for example a hash of its content and width: the model
    /// only keeps it (`ListWindow::stamp`). The list of a [`RowWindow`](crate::RowWindow) takes one kind:
    /// [`ContentHash::stamp`](crate::ContentHash::stamp) of what its source says the row shows, or 0 if the source does not
    /// say it. A row with another stamp is measured again.
    pub fn exact(key: K, extent: f32, stamp: u64) -> Self {
        Self { key, extent, stamp: Some(stamp), provisional: false }
    }

    /// A row not measured yet, about `guess` long. A guess that is not above 0 counts as one point.
    pub fn pending(key: K, guess: f32) -> Self {
        Self { key, extent: guessed(guess), stamp: None, provisional: false }
    }

    /// A row with this measurement.
    pub(crate) fn measured(key: K, measured: &Measurement) -> Self {
        Self { key, extent: measured.extent, stamp: Some(measured.stamp), provisional: measured.provisional }
    }

    /// The measurement in it, if it is one of a measured row.
    pub(crate) fn measurement(&self) -> Option<Measurement> {
        Some(Measurement { extent: self.extent, stamp: self.stamp?, epoch: None, keep: None, provisional: self.provisional })
    }

    pub(crate) const fn key(&self) -> &K {
        &self.key
    }
}

/// A row's measured extent, for [`ListWindow::set_extent`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measurement {
    extent: f32,
    stamp: u64,
    epoch: Option<u64>,
    keep: Option<(f64, f64)>,
    provisional: bool,
}

impl Measurement {
    /// The row is `extent` points long, as measured for what `stamp` names. For the list of a
    /// [`RowWindow`](crate::RowWindow) see [`RowEntry::exact`].
    pub fn new(extent: f32, stamp: u64) -> Self {
        Self { extent, stamp, epoch: None, keep: None, provisional: false }
    }

    /// The extent holds until [`mark_provisional_pending`](ListWindow::mark_provisional_pending) is called: the row was
    /// measured without something that may still come, such as a font for a character in it.
    #[must_use]
    pub fn provisional(mut self) -> Self {
        self.provisional = true;
        self
    }

    pub(crate) const fn is_provisional(&self) -> bool {
        self.provisional
    }

    pub(crate) const fn extent(&self) -> f32 {
        self.extent
    }

    pub(crate) const fn stamp(&self) -> u64 {
        self.stamp
    }

    /// It answers a [`MeasureWork`] of this epoch, and is refused if the row was marked, replaced or measured anew since.
    /// Use it for a row that was measured elsewhere, or later.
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

    /// The top of the row keeps its place where it is on screen, and the row grows or shrinks below it. For a card or section
    /// that the person opens or closes by its own header: give this with every step of an animated fold. Without it the row
    /// that covers most of the view stays, which may be one below, and the header moves away from the pointer.
    #[must_use]
    pub fn keeping_top(self) -> Self {
        self.keeping(0.0, 0.0)
    }
}

/// What became of a [`Measurement`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MeasureResult {
    /// The row has the extent.
    Set,
    /// The row was marked, replaced or measured after the work was given out: the answer is of something else.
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

/// Rows of a [`ListWindow`] that intersect the view and its overscan, all of them measured, with nothing between them. Where
/// a row of the overscan is not measured, the rows end before it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BuiltRows<K> {
    /// The positions of the rows in the list.
    pub range: Range<usize>,
    /// The rows, in order. Those of extent 0 are left out, unless the list has no others.
    pub rows: Vec<PlacedRow<K>>,
}

/// Rows of a [`ListWindow`] whose places are not known yet: room for a placeholder.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowGap {
    /// The positions of the rows in the list.
    pub range: Range<usize>,
    /// Where they start from the view's top edge, in points. By the guesses, but for a gap after known rows, which starts
    /// where they end.
    pub top: f64,
    /// How long they are together by the guesses, which may reach past the view.
    pub extent: f64,
}

/// What a [`ListWindow`] shows now.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WindowRows<K> {
    /// Every row in view is measured.
    #[non_exhaustive]
    Ready {
        /// The rows to paint, at their final places.
        rows: BuiltRows<K>,
        /// The rows of the overscan that are not measured nor given out, nearest first. They hold up nothing: measure them
        /// when there is time.
        work: MeasureWork<K>,
    },
    /// What is in view is not known until these rows are measured, and maybe more after them.
    #[non_exhaustive]
    NotReady {
        /// The rows to measure.
        work: MeasureWork<K>,
        /// Whether the person moved the view since the last paint, or there was none. If not, leave what is on screen as it
        /// is, rows and placeholders, until the window is ready: so it is while a new width takes more than one pass to
        /// measure, and after `known` was painted. If so, see `last_shows`.
        moved: bool,
        /// Whether a row that was in view at the last paint still is, by the guesses. Then leave the last frame on screen,
        /// not scrolled, until the window is ready: nothing jumps or flashes, for a delay of a frame or so. Otherwise
        /// nothing of that frame would remain: paint `known`, and placeholders in `gaps`, and tell
        /// [`painted`](ListWindow::painted).
        ///
        /// A view that must follow the scroll at once can paint `known` and the placeholders in both cases, but near an end
        /// of the content `known` is empty and all rows give way to placeholders for that time.
        last_shows: bool,
        /// The rows whose places do not hang on how long another row is: every row from them to the one that names the
        /// position is measured. After a short scroll these are the rows that were painted before and are still in view.
        ///
        /// They can still move in one case: the content turns out to end, or to start, inside the view, and moves to the view's
        /// edge. Where the guesses say so already, no row is given; so this takes guesses that are too long, close to an end.
        /// It is rare where the rows next to the view are measured ahead with
        /// [`take_measure_work`](ListWindow::take_measure_work).
        ///
        /// None are given either where all of them would be under the insets, or while a row to reveal at the nearer edge waits
        /// for the rows in view.
        known: BuiltRows<K>,
        /// The other rows in view, at most two ranges: before the known ones and after them, or one if none is known.
        gaps: Vec<RowGap>,
    },
}

impl<K> WindowRows<K> {
    /// The rows to paint, if they are known.
    pub fn ready(self) -> Option<BuiltRows<K>> {
        match self {
            Self::Ready { rows, .. } => Some(rows),
            Self::NotReady { .. } => None,
        }
    }
}

/// A place in a list, to come back to: also in another run, at another width, or before the row is measured.
///
/// It can be saved to disk where the key can. The key must then mean the same row in the next run: the id of a message, and
/// not its number in the list. Where the keys of the list are not such, [`map_key`](Self::map_key) gives the place one that
/// is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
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

    /// The same place by another key, as one that is saved to disk, or the key of the list for that; `None` if `map` has none.
    pub fn map_key<L>(self, map: impl FnOnce(K) -> Option<L>) -> Option<SavedPosition<L>> {
        Some(SavedPosition { key: map(self.key)?, offset: self.offset, extent: self.extent, following: self.following })
    }
}

/// After this many seconds without a change what the person did to a row is over, or nothing comes of it, as of a press that
/// copies its text: the row may be written in several steps, or wait for a font between two.
const NOTHING_CAME: f64 = 1.0;
/// The same in paints, for a list that is told no time.
const PAINTS: u8 = 64;
/// Where the source does not say which rows are live: for this many seconds after it changed a row counts as one that is being
/// written, as an answer may pause between two words.
const WRITTEN: f64 = 2.0;
/// Rows that come beside a row that is guessed to be written are by the person who pressed there if they come within this many
/// seconds. Later ones are by whoever writes.
const AT_ONCE: f64 = 0.1;

/// Where the end is in a list that stopped following it for a row that the person acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeftEnd {
    /// In view still, as since then.
    InView,
    /// It was out of view since: what the person opened is open.
    OutOfView,
    /// It came back into view while the app held a row: what was opened is closed. The list follows it again once that is over,
    /// however much came at the end meanwhile.
    Back,
}

/// The row that the person acts on ([`ListWindow::hold`], [`ListWindow::act_on`]).
#[derive(Clone, Debug)]
struct Acting<K> {
    key: K,
    /// Whether the app says that the row is to stay, and not only that the person did something to it.
    is_certain: bool,
    /// Whether the row is the last one of a list that follows its end, which goes on with what comes after it.
    follows: bool,
    /// Whether the row was live or being written when the person acted on it, or is since: then it changes by itself.
    is_written: bool,
    /// When the person acted on it.
    at: Option<f64>,
    /// Whether the list stopped following its end for it since the last pass, and until when it may have.
    left_end: Option<f64>,
    /// Whether the change that the action made has come.
    is_changed: bool,
    /// Whether anything changed since the last paint.
    is_changing: bool,
    /// The paints of a ready window since the last change.
    paints: u8,
    /// When the action or the last change was, and when the last pass was, in a list that is told the time.
    since: Option<f64>,
    now: Option<f64>,
}

impl<K> Acting<K> {
    fn of(key: K, is_certain: bool) -> Self {
        let (follows, is_written, at, left_end, is_changed, is_changing) = (false, false, None, None, false, false);
        Self { key, is_certain, follows, is_written, at, left_end, is_changed, is_changing, paints: 0, since: None, now: None }
    }

    /// A ready window is painted: whether no more comes of what the person did.
    fn is_done(&mut self) -> bool {
        if std::mem::take(&mut self.is_changing) {
            (self.paints, self.since) = (0, self.now.or(self.since));
        } else {
            self.paints = self.paints.saturating_add(1);
        }
        self.now.is_none() && self.paints >= PAINTS
    }

    /// The same by the clock, as a pass starts at `now`. In a list that still `follows_end` nothing came, and what comes so long
    /// after the action is not by it.
    fn is_over(&mut self, now: f64, follows_end: bool) -> bool {
        self.now = Some(now);
        let is_late = follows_end && !self.is_certain && self.at.is_some_and(|at| now > at + NOTHING_CAME);
        is_late || now > *self.since.get_or_insert(now) + NOTHING_CAME
    }
}

/// Where a row's top lies, from the top of the area between the insets.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    /// At `top`, when the row is `of` long. Where that is above the area, the area's top edge is at the same fraction of the
    /// row at another extent, and never below its end.
    Top {
        top: f64,
        of: f64,
        /// How long it was when last measured.
        last: f64,
        /// Whether it is to be measured for another width, and has the same fraction then.
        reflow: bool,
    },
    /// Where its bottom is at the area's bottom edge.
    Bottom,
    /// Where the fraction `part` of the row is `at` points down the area.
    Point { part: f64, at: f64 },
    /// As `RevealAlign` says: which edge a long row shows is known once it is measured.
    Aligned(RevealAlign),
}

impl Edge {
    fn at(top: f64, extent: f32) -> Self {
        let of = f64::from(extent);
        Self::Top { top, of, last: of, reflow: false }
    }

    fn top(self, extent: f32, area: f64) -> f64 {
        let extent = f64::from(extent);
        match self {
            Self::Top { top, .. } if top >= 0.0 => top,
            Self::Top { top, of, .. } if of == extent || of <= 0.0 => top.max(-extent),
            Self::Top { top, of, .. } => to_step(top.max(-of) * (extent / of)),
            Self::Bottom => area - extent,
            Self::Point { part, at } => to_step(at - part * extent),
            Self::Aligned(RevealAlign::End) if extent <= area => area - extent,
            Self::Aligned(RevealAlign::Center) if extent <= area => to_step((area - extent) * 0.5),
            Self::Aligned(_) => 0.0,
        }
    }

    /// Whether a row at this place, `extent` long, reaches below the area's top edge.
    fn reaches(self, extent: f32) -> bool {
        let extent = f64::from(extent);
        match self {
            Self::Top { top, .. } if top >= 0.0 => true,
            Self::Top { top, of, .. } if of == extent || of <= 0.0 => top > -extent,
            Self::Top { top, of, .. } => top > -of && extent > 0.0,
            _ => true,
        }
    }

    /// The row is measured, and is now `extent` long. True if that is a change of its content, which is taken to be at its
    /// end: its top stays.
    fn measure(&mut self, extent: f32) -> bool {
        let Self::Top { top, of, last, reflow } = *self else { return false };
        let new = f64::from(extent);
        if reflow || last == new {
            *self = Self::Top { top, of, last: new, reflow: false };
            return false;
        }
        *self = if last <= 0.0 && of > 0.0 {
            // It was folded at another width: the fraction is all that is known.
            Self::Top { top, of, last: new, reflow }
        } else {
            // The place is kept as it was, also where the row is now too short for it, so that a row that folds and unfolds
            // is back.
            let top = if of == last || top >= 0.0 { top } else { to_step(top.max(-of) * (last / of)) };
            Self::Top { top, of: new, last: new, reflow }
        };
        true
    }

    /// The area's top edge moved down the view by `by`, and the row did not.
    fn shift(&mut self, by: f64) {
        if let Self::Top { top, .. } = self {
            *top -= by;
        }
    }
}

/// Where rows in view were replaced and none is left to name the position by: the rows that came in their place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gap {
    start: usize,
    end: usize,
    /// Where the first of them starts, if they are long enough.
    top: f64,
}

impl Gap {
    /// The gap after `count` rows replaced those at `range`, of which the ones before the gap are `above` long.
    fn spliced(self, range: &Range<usize>, count: usize, above: f64) -> Self {
        let removed = range.len();
        if range.end <= self.start && range.start < self.start {
            return Self { start: self.start - removed + count, end: self.end - removed + count, ..self };
        }
        if range.start > self.end {
            return self;
        }
        Self { start: self.start.min(range.start), end: self.end.max(range.end) - removed + count, top: self.top - above }
    }
}

/// A position named by rows.
#[derive(Clone, Debug)]
struct Spot<K> {
    /// Rows with their places. The first that is in the list counts. The others stay for when it is removed, and it for when
    /// it is given back.
    rows: Vec<(K, Edge)>,
    /// The place of a row by its position, instead of `rows`, until its key is read.
    unread: Option<(usize, Edge)>,
    /// What counts when none is.
    gap: Option<Gap>,
    /// The scrolls since, while rows on the way are not measured, one for each time they turned. A scroll that meets an end
    /// of the content stops there and the next starts from it, and where the ends are is known only by the measured rows.
    scrolls: Vec<f64>,
}

impl<K> Spot<K> {
    fn of(key: K, edge: Edge) -> Self {
        Self { rows: vec![(key, edge)], unread: None, gap: None, scrolls: Vec::new() }
    }

    fn edges(&mut self) -> impl Iterator<Item = &mut Edge> {
        self.rows.iter_mut().map(|(_, edge)| edge).chain(self.unread.as_mut().map(|(_, edge)| edge))
    }

    fn scroll(&mut self, delta: f64) {
        // More turns than a person makes before one paint only add up.
        let full = self.scrolls.len() >= MOST_TURNS;
        match self.scrolls.last_mut() {
            Some(last) if full || (*last < 0.0) == (delta < 0.0) => *last += delta,
            _ => self.scrolls.push(delta),
        }
    }

    fn shift(&mut self, by: f64) {
        self.edges().for_each(|edge| edge.shift(by));
        if let Some(gap) = &mut self.gap {
            gap.top -= by;
        }
    }
}

/// An end of the content that a list stays at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rest {
    Start,
    End,
}

#[derive(Clone, Debug)]
enum Place<K> {
    /// An end of the content, whatever row is there.
    Rest(Rest),
    At(Spot<K>),
}

/// A move of the person to a row.
#[derive(Clone, Debug)]
pub(crate) enum Sought<K> {
    Reveal(K, RevealAlign),
    Restore(SavedPosition<K>),
}

/// A press on the scroll bar's thumb.
#[derive(Clone, Debug)]
struct Hold {
    /// Where the pointer put the thumb, and the size it had.
    share: f64,
    size: f64,
    /// The extents at the press, with the rows that came and went since: what the way of the thumb is a scale of.
    scale: ExtentIndex,
    /// A share and the offset it stands for, where a change of the list made that another than by the scale.
    knot: Option<(f64, f64)>,
}

/// The scroll position of a list of rows of any height, most of them out of view and not measured, for a log, a feed or a
/// timeline of a hundred thousand rows. It holds the rows' keys in order with their extents, and says which rows to build,
/// where each goes and which must be measured first. It draws and measures nothing.
///
/// # The rule
///
/// Nothing in view moves but by the person's own action. The position is a row and its place in the view, never a distance
/// from the top of the content, so a change of the rows above cannot move it.
///
/// **The person moves the view** with `scroll_by`, `reveal`, `follow_end`, `thumb_drag_to` and `restore`. All else
/// (`set_extent`, `splice`, `rekey`, `set_view`, `set_insets` and the methods that mark rows) changes the list under
/// the view. What was painted last then stays by one row, the **held row**: the one that covered the largest part of the
/// view, the first of several that covered as much. Where the person acts on a row, as by a press on its "Show more" or on the
/// header of a group, that is the row that is held ([`hold`](Self::hold)), however small it is.
///
/// - If its top was in view, its top stays. The rows before it grow and shrink upward and those after it downward.
/// - If its top was above the view, what is at the view's top edge stays. A row whose content changed, as text that streams
///   in or is edited, is taken to change at its end: its top stays. This is a row that is given a new extent, with
///   [`mark_pending`](Self::mark_pending) before it or not. A row that is measured again after
///   [`mark_all_pending`](Self::mark_all_pending), as at another width, stays at the same fraction; so does one that was
///   marked both ways. With [`Measurement::keeping`] the place it names stays instead, and with
///   [`Measurement::keeping_top`] the top of a card that is opened by its header.
/// - If it is removed, or so short now that all of it would be above the view, the row that covered the next largest part
///   is held, where it was painted. If none in view is left, the rows that came in their place show, as far down as the
///   removed ones were scrolled, or as far as they go; as many rows as were removed take their places one for one.
///
/// The rows before the held one end where it starts. So a row partly above the view whose extent changes while another is
/// held moves by that change, and nothing after it does.
///
/// All changes between two paints count together, from what was painted: those that add up to none leave every row where it
/// was. A row's top is the same bit for bit from one window to the next while every extent that is not 0 is at least 2^-m
/// point and the view with its overscan at most 2^(30-m) points long, for an m up to 17, however long the content is.
///
/// While only the width, the view, its insets or the fonts change, over any number of paints, the row held is the one of
/// before the first of these changes, as long as it shows. So what was in view returns to its exact place when the width
/// goes back to what it was (`mark_all_pending`, then the old extents), or the view to its old length.
///
/// There are two exceptions:
///
/// - Where the view would show room past the end of the content or before its start, it moves to that edge. A view that
///   grew and moved so goes back as it shrinks again.
/// - A list that stays at its start or follows its end keeps that end in place (below).
///
/// # A pass
///
/// [`window`](Self::window) gives the rows to paint once all rows in view are measured, and until then the rows to measure.
/// Measure them, hand each to [`set_extent`](Self::set_extent) and ask again, or let [`window_with`](Self::window_with) do
/// that for as many rows as the pass has time for. It changes nothing, so it can be asked any number of times. Hand the rows
/// to [`painted`](Self::painted) once they are really shown: from then on they are what stays.
///
/// Every round measures a row that was not measured, so a list settles after at most as many as it has. In practice that is
/// the rows of the view and those a scroll passes, of which at most 128 are measured: a longer scroll lands by the typical
/// extent, as a drag of the thumb does by the scroll bar. Where all rows have the extent 0 any of them may show once it is
/// measured, so all are asked for at once: measure with a budget.
///
/// While rows are missing, [`WindowRows::NotReady`] says what to show: the frame painted last, as long as one of its rows
/// would remain; otherwise the rows whose places are known and placeholders in the gaps. Hand such known rows to `painted`
/// too: they stay from then on.
///
/// Between passes measure what [`take_measure_work`](Self::take_measure_work) gives, so that rows are measured before
/// they come near the view.
///
/// # The ends
///
/// The list follows its end after `follow_end`. An [`end_anchored`](Self::end_anchored) list starts so, and also follows
/// when the person scrolls to the end or drags the thumb to the end of its way. Any move of the person away from the end
/// stops it, but none does while all the content is in view. So does a row in view that the app [holds](Self::hold), and one
/// that the person acts on once that changes it ([`RowWindow::act_on`](crate::RowWindow::act_on)). A scroll toward the end
/// starts it again, also where the end is in view already. So does closing what the person opened, if nothing is left below
/// the view. No other thing does: not another change of the list or the view, not a reveal, even where they leave the view at
/// the end.
///
/// Every other list starts at its start and stays there, showing rows added above, until the person moves away from it
/// ([`start_attached`](Self::start_attached)). A [`start_anchored`](Self::start_anchored) list does so again when the person
/// scrolls back to the start. A list that is painted without rows is as new, and so is one after [`reset`](Self::reset).
///
/// # Limits
///
/// - A scroll past more than 128 rows that are not measured lands about as far on as asked: how long the rows it passed are
///   is not known. Nothing moves once it is there.
/// - A known row that was painted before the window was ready can still move, if the content turns out to end in the view and
///   the guesses said that it does not ([`WindowRows::NotReady`]).
/// - The thumb stays under the pointer while it is held, so on release it may stand elsewhere than the position is.
///   [`thumb_release`](Self::thumb_release) gives both shares to ease it from one to the other.
/// - The start and the end of the bar are those of the content now: with rows added above during a hold, the thumb drawn to
///   the start goes to the first of them.
///
/// # Cost
///
/// For `n` rows every operation takes O(log n) steps for each row it gives, takes or places; `mark_all_pending` takes no
/// more than `window`. Only a `splice` of all the rows goes through the whole list. A clone costs the same for any list, and
/// a change after it copies the parts it writes.
#[derive(Clone, Debug)]
pub struct ListWindow<K> {
    rows: RowOrder<K>,
    extents: ExtentIndex,
    place: Place<K>,
    /// What was painted when the person or a change of the content last moved the rows. Changes of the width and the view go
    /// back to it, so that they add up to none.
    origin: Option<Spot<K>>,
    /// The row to reveal at the nearer edge, which is known once the rows in view are measured.
    aim: Option<K>,
    /// The row that was revealed last, and where it was to land, until it is on screen at its own height or the person goes on.
    landing: Option<(K, RevealAlign)>,
    /// The move to a row that no known key names, until the source was asked for it.
    sought: Option<Sought<K>>,
    /// The row that is held in place of the one that covers most of the view.
    acting: Option<Acting<K>>,
    /// Where the end is since the list stopped following it for a row that the person acts on, `None` if it did not.
    off_end: Option<LeftEnd>,
    /// When the last pass was, in a list that is told the time.
    clock: Option<f64>,
    /// The rows that changed on screen lately, not by what the person did to them, and when.
    written: Vec<(K, f64)>,
    /// The rows near the view that the source says are live, `None` where it says of none whether it is.
    live: Option<Vec<K>>,
    view: f64,
    /// What the view reserves at its start and end.
    insets: (f64, f64),
    overscan: Overscan,
    end_anchored: bool,
    end_aligned: bool,
    start_anchored: bool,
    start_attached: bool,
    /// Whether the person moved the view since the last paint, or there was none.
    moved: bool,
    /// The rows in view at the last paint, as they were painted.
    shown: Vec<PlacedRow<K>>,
    hold: Option<Hold>,
    /// Whether the last move was toward the start.
    backward: bool,
    /// The end the last move was a scroll toward, until it arrives.
    toward: Option<Rest>,
    /// The end the list stayed at before the last move, until it arrives.
    was: Option<Rest>,
    /// The sum and number of the measured extents of the rows, but for those of 0, each row once.
    measured: (f64, f64),
    /// Their mean before the last splice, for when it removed them all; 0 if there was none.
    typical: f64,
    /// Goes up with every change that a measurement asked for before may not know of.
    epoch: u64,
}

impl<K: Clone + Eq + Hash> ListWindow<K> {
    /// A list without rows, in a view `view` points long, at its start.
    pub fn new(view: f64, overscan: Overscan) -> Self {
        Self {
            rows: RowOrder::default(),
            extents: ExtentIndex::default(),
            place: Place::Rest(Rest::Start),
            origin: None,
            aim: None,
            landing: None,
            sought: None,
            acting: None,
            off_end: None,
            clock: None,
            written: Vec::new(),
            live: None,
            view: length(view),
            insets: (0.0, 0.0),
            overscan,
            end_anchored: false,
            end_aligned: false,
            start_anchored: false,
            start_attached: true,
            moved: true,
            shown: Vec::new(),
            hold: None,
            backward: false,
            toward: None,
            was: None,
            measured: (0.0, 0.0),
            typical: 0.0,
            epoch: 0,
        }
    }

    /// The list starts at its end and follows it, and does so again when the person scrolls to the end.
    #[must_use]
    pub fn end_anchored(mut self) -> Self {
        (self.end_anchored, self.place) = (true, Place::Rest(Rest::End));
        self
    }

    /// The list stays at its start, and does so again when the person scrolls back to it, as a feed with the newest entry
    /// first.
    #[must_use]
    pub fn start_anchored(mut self) -> Self {
        (self.start_anchored, self.place) = (true, Place::Rest(Rest::Start));
        self
    }

    /// Content shorter than the view lies at the view's bottom edge, not at its top.
    #[must_use]
    pub fn end_aligned(mut self) -> Self {
        self.end_aligned = true;
        self
    }

    /// Whether a list at its start that the person has not moved stays there, so that rows added above the first show. On
    /// from the start; when off, the rows in view stay instead.
    #[must_use]
    pub fn start_attached(mut self, on: bool) -> Self {
        self.start_attached = on;
        self
    }

    /// The length of the view, in points.
    pub fn view(&self) -> f64 {
        self.view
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
        self.placed().map_or(0.0, |placed| self.offset_of(placed))
    }

    /// The place to come back to with [`restore`](Self::restore); `None` without rows. While the window is not ready it is
    /// where the view would be by the guesses, so save it only after a paint.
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

    /// Whether the list follows its end: the end keeps its place while the content grows. After a scroll to the end past
    /// rows that are not measured, this is known once it is painted.
    pub fn follows_end(&self) -> bool {
        matches!(self.place, Place::Rest(Rest::End))
    }

    /// Whether the end is in view and the list does not follow it, but would once the person scrolls toward it: then
    /// [`scroll_by`](Self::scroll_by) any distance down is a move that counts, although nothing in view moves by it. A view that
    /// drops what scrolls nothing has to let that one through.
    pub fn can_follow_again(&self) -> bool {
        self.end_anchored && !self.follows_end() && !self.is_empty() && self.at_end()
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

    /// The rows that intersect the view and its overscan, with their places; or, while one in view or one that a scroll
    /// passed is not measured, the rows to measure. A list with rows always gives one of them. This changes nothing: hand
    /// what is shown to [`painted`](Self::painted).
    pub fn window(&self) -> WindowRows<K> {
        let Some((at, top)) = self.placed() else {
            let (rows, work) = (BuiltRows { range: 0..0, rows: Vec::new() }, MeasureWork { keys: Vec::new(), epoch: self.epoch });
            return WindowRows::Ready { rows, work };
        };
        let needed = self.needed(at, top);
        let pending = self.pending_in(&needed);
        if !pending.is_empty() {
            let keys = pending.filter_map(|nth| self.key_at(self.rows.nth(nth, Among::Pending)?).cloned()).collect();
            let (known, gaps) = self.known_rows((at, top), needed);
            let view = self.in_view(at, top);
            let last_shows = self.shown.iter().any(|row| self.index_of(&row.key).is_some_and(|row| view.contains(&row)));
            return WindowRows::NotReady { work: MeasureWork { keys, epoch: self.epoch }, moved: self.moved, last_shows, known, gaps };
        }

        let mut reach = self.reach(at, top);
        let keys = self.keys_of(&self.work_around(&needed, &reach, usize::MAX));
        // As far as the rows on both sides are measured.
        let before = pending.start;
        if let Some(row) = before.checked_sub(1).and_then(|nth| self.rows.nth(nth, Among::Pending)) {
            reach.start = reach.start.max(row + 1);
        }
        if let Some(row) = self.rows.nth(before, Among::Pending) {
            reach.end = reach.end.min(row);
        }
        WindowRows::Ready { rows: self.build((at, top), reach), work: MeasureWork { keys, epoch: self.epoch } }
    }

    /// The measured rows at `range`.
    fn build(&self, placed: (usize, f64), range: Range<usize>) -> BuiltRows<K> {
        let mut rows = Vec::new();
        if !range.is_empty() {
            self.walk(placed, &range, |row, top, extent| {
                if let Some((key, RowState { stamp: Some(stamp), .. })) = self.rows.row(row) {
                    rows.push(PlacedRow { key: key.clone(), top: self.insets.0 + top, extent, stamp });
                }
            });
        }
        BuiltRows { range, rows }
    }

    /// The rows of `needed`, not all of which are measured, whose places do not hang on a guess, and the others.
    fn known_rows(&self, (at, top): (usize, f64), needed: Range<usize>) -> (BuiltRows<K>, Vec<RowGap>) {
        let gap = |range: Range<usize>| RowGap {
            top: self.insets.0 + self.top_of((at, top), range.start),
            extent: self.extents.distance(range.start, range.end),
            range,
        };
        let seen = self.rows.count_before(at, Among::Pending);
        let from = seen.checked_sub(1).and_then(|nth| self.rows.nth(nth, Among::Pending)).map_or(0, |row| row + 1);
        let to = self.rows.nth(seen, Among::Pending).unwrap_or(self.len());
        // An end of the content that is in view by the guesses may turn out to be somewhere else. Rows of no height may be past it.
        let starts = self.extents.distance(0, needed.start) <= 0.0 && from > 0;
        let pending = seen..self.rows.count_before(self.len(), Among::Pending);
        let ends = self.extents.distance(needed.end, self.len()) <= 0.0 && to < self.len() && !self.reaches_end(at, top, pending);
        let sure = match &self.place {
            Place::Rest(Rest::Start) => !ends || !self.end_aligned,
            Place::Rest(Rest::End) => to > at && (!starts || self.end_aligned),
            Place::At(spot) => !starts && !ends && self.is_sure(spot, at, to > at),
        };
        let view = self.in_view(at, top);
        let shown = from.max(view.start)..to.min(view.end);
        // Where a row to reveal goes is not known before all in view is measured, and with it everything else.
        let none = |gap: RowGap| (BuiltRows { range: at..at, rows: Vec::new() }, vec![gap]);
        if !sure || self.aim.is_some() || shown.is_empty() {
            return none(gap(view));
        }
        let reach = self.reach(at, top);
        let known = self.build((at, top), from.max(reach.start)..to.min(reach.end));
        // The position is not named by rows that are all under the insets.
        let (start, end) = (self.insets.0, self.view - self.insets.1);
        if !known.rows.iter().any(|row| row.top < end && row.top + f64::from(row.extent) > start) {
            return none(gap(view));
        }
        let gaps = [view.start..shown.start, shown.end..view.end].into_iter().filter(|range| !range.is_empty()).map(gap).collect();
        (known, gaps)
    }

    /// Whether the content from the row at `at`, which is at `top`, goes on to the area's bottom edge however long the rows
    /// that are not measured turn out, or has nothing above it that could come down: its end then moves nothing. `pending` are
    /// the numbers of those rows.
    fn reaches_end(&self, at: usize, top: f64, pending: Range<usize>) -> bool {
        let (start, end) = (self.extents.distance(0, at), self.end_top(at));
        let (is_at_start, is_moved) = match &self.place {
            Place::At(spot) => (
                spot.scrolls.is_empty() && self.resolve(spot).is_some_and(|(_, top, _)| top >= start),
                // By an end that is guessed, which may have been nowhere near.
                self.way(spot).is_none_or(|(_, way)| way.iter().any(|top| *top <= end)),
            ),
            Place::Rest(_) => (top >= start, false),
        };
        if is_at_start && !self.end_aligned {
            return true;
        }
        let guessed: f64 = pending.filter_map(|nth| self.rows.nth(nth, Among::Pending)).map(|row| f64::from(self.extents.extent(row))).sum();
        !is_moved && top + self.extents.distance(at, self.len()) - guessed >= self.area()
    }

    /// Whether the top of the row at `at`, which `spot` counts from, does not hang on how long rows not measured are.
    fn is_sure(&self, spot: &Spot<K>, at: usize, is_measured: bool) -> bool {
        let named = self.key_at(at).and_then(|key| spot.rows.iter().find(|row| row.0 == *key));
        match named {
            Some((_, Edge::Top { top, .. })) => is_measured || *top >= 0.0,
            Some((_, Edge::Aligned(RevealAlign::Start))) => true,
            named => is_measured && named.is_some(),
        }
    }

    /// As `window`, but measures rows with `measure` until those in view are, at most `budget` of them.
    pub fn window_with(&mut self, budget: usize, mut measure: impl FnMut(&K) -> Measurement) -> WindowRows<K> {
        let mut left = budget;
        loop {
            match self.window() {
                WindowRows::NotReady { work, .. } if left > 0 => {
                    for key in work.keys.iter().take(left) {
                        self.set_extent(key, measure(key));
                        left -= 1;
                    }
                }
                window => return window,
            }
        }
    }

    /// These rows, which `window` gave as `rows` or as `known`, are on screen now: what stays in place from here on is
    /// counted from them. Call it once for each pass that is really shown, also for one with placeholders beside the known
    /// rows, or a change of the rows between them and the one held before would move them. True if they are recorded;
    /// false, and no change, if the window shows something else by now or knows no row in view. For this the rows count
    /// that intersect the view, insets included, by their keys, tops, extents and stamps: rows of the overscan that were
    /// measured since are no other window. A list that is never told keeps counting from the last move of the person.
    pub fn painted(&mut self, rows: &BuiltRows<K>) -> bool {
        let (now, is_ready) = match self.window() {
            WindowRows::Ready { rows, .. } => (rows, true),
            WindowRows::NotReady { known, .. } => (known, false),
        };
        let view = self.view;
        let shows = |row: &&PlacedRow<K>| row.top < view && row.top + f64::from(row.extent) > 0.0;
        if now.rows.is_empty() != rows.rows.is_empty() || !now.rows.iter().filter(shows).eq(rows.rows.iter().filter(shows)) {
            return false;
        }
        let shown: Vec<PlacedRow<K>> = now.rows.iter().filter(shows).cloned().collect();
        if !is_ready {
            if shown.is_empty() {
                return false;
            }
            self.commit_known(now.range);
        } else if self.is_empty() {
            let place = self.place.clone();
            self.reset();
            if matches!(place, Place::Rest(Rest::End)) {
                self.place = place;
            }
            return true;
        } else {
            if self.acting.as_mut().is_some_and(Acting::is_done) {
                (self.acting, self.origin) = (None, None);
            }
            if let Some(acting) = &mut self.acting {
                // The pass that this is the paint of was told the time.
                acting.left_end = None;
            }
            self.commit();
            if self.follows_end() {
                self.off_end = None;
            } else if self.off_end == Some(LeftEnd::InView) && !self.at_end() {
                self.off_end = Some(LeftEnd::OutOfView);
            }
            self.come_back_to_end(false);
        }
        self.note_written(&shown);
        (self.shown, self.moved) = (shown, false);
        true
    }

    /// Follows the end again where what the person opened is closed: the list stopped following for it, the end went out of view
    /// and is back in it. A row that the app holds stays in place until that is over, and then a pass that `starts` goes to what
    /// came at the end meanwhile. Another one can be opened again.
    fn come_back_to_end(&mut self, starts: bool) {
        let is_back = match self.off_end {
            Some(LeftEnd::Back) => starts || self.at_end(),
            Some(LeftEnd::OutOfView) => self.at_end(),
            _ => false,
        };
        if self.hold.is_some() || !is_back {
            return;
        }
        if self.acting.as_ref().is_some_and(|acting| acting.is_certain) {
            self.off_end = Some(LeftEnd::Back);
            return;
        }
        (self.place, self.origin, self.off_end) = (Place::Rest(Rest::End), None, None);
        let is_last = self.held_row().and_then(|key| self.index_of(key)).is_some_and(|at| self.extents.distance(at + 1, self.len()) <= 0.0);
        if let Some(acting) = &mut self.acting {
            acting.follows = is_last;
        }
    }

    /// `shown` is painted now: keeps which rows changed since the last paint, but for the one that the person acts on.
    fn note_written(&mut self, shown: &[PlacedRow<K>]) {
        let Some(now) = self.clock else { return };
        let is_opened = |key: &K| self.is_opening(key);
        // By what a row shows, which is 0 where the source does not tell. Its height alone also changes with a font.
        let of = |row: &PlacedRow<K>| (row.stamp.min(!row.stamp), row.extent);
        let is_other = |was: (u64, f32), is: (u64, f32)| was.0 != is.0 || (is.0 == 0 && was.1 != is.1);
        let changed = shown.iter().filter(|row| self.shown.iter().any(|was| was.key == row.key && is_other(of(was), of(row))));
        let changed: Vec<K> = changed.filter(|row| !is_opened(&row.key)).map(|row| row.key.clone()).collect();
        self.written.retain(|(key, at)| now <= at + WRITTEN && !changed.contains(key));
        self.written.extend(changed.into_iter().map(|key| (key, now)));
    }

    /// Whether the row `key` changes by itself: the source says so, or where it says nothing the row did lately.
    fn is_written(&self, key: &K) -> bool {
        match &self.live {
            Some(live) => live.contains(key),
            None => self.clock.is_some_and(|now| self.written.iter().any(|(row, at)| row == key && now <= at + WRITTEN)),
        }
    }

    /// Whether the source says which rows are live.
    pub(crate) fn knows_live(&self) -> bool {
        self.live.is_some()
    }

    /// Whether the source says that one of `rows` is live.
    pub(crate) fn is_any_live<'a>(&self, mut rows: impl Iterator<Item = &'a K>) -> bool
    where
        K: 'a,
    {
        self.live.as_ref().is_some_and(|live| rows.any(|key| live.contains(key)))
    }

    /// The rows near the view that are live, as the source says in the pass that shows them.
    pub(crate) fn set_live(&mut self, rows: Vec<K>) {
        self.live = Some(rows);
    }

    /// The source says that the row `key` is live by now, before the list is brought in line with it. One that was in the last
    /// pass still counts: its last change may come as it ends.
    pub(crate) fn add_live(&mut self, key: K) {
        if let Some(acting) = self.acting.as_mut().filter(|acting| acting.key == key) {
            acting.is_written = true;
        }
        if let Some(live) = self.live.as_mut().filter(|live| !live.contains(&key)) {
            live.push(key);
        }
    }

    /// The row after the one that the person acts on.
    pub(crate) fn after_acted_on(&self) -> Option<&K> {
        self.key_at(self.index_of(self.held_row()?)? + 1)
    }

    /// Goes back to how the list was made, before anything was painted or moved: at its end if it is `end_anchored`, else at
    /// its start, with the thumb let go. The rows, the view and the insets stay. For other content in the same list, such as
    /// another conversation: replace the rows and call this, in either order. Without it the rows given stand for the ones
    /// they replace, whose position they take over, also when `splice` replaces all rows or the list is without any until
    /// the next paint.
    pub fn reset(&mut self) {
        self.place = Place::Rest(if self.end_anchored { Rest::End } else { Rest::Start });
        (self.origin, self.aim, self.sought, self.hold) = (None, None, None, None);
        (self.toward, self.was, self.backward, self.moved) = (None, None, false, true);
        (self.acting, self.off_end, self.landing) = (None, None, None);
        (self.live, self.written) = (None, Vec::new());
        self.shown.clear();
    }

    /// The person acts on the row `key`: presses a control in it that opens or closes it, or a group of rows after it. Call it
    /// before the rows change. Until that change is done the top of this row stays where it is on screen, whichever row covers
    /// most of the view, and the rows after it make room. Nothing moves by the call. False if the row is not in the list.
    ///
    /// A list that follows its end does so no more from then on, if the row is in view: what the person acts on is stronger than
    /// what comes at the end. It follows again when the person scrolls to the end, when what was opened is closed and nothing is
    /// left below the view, or when the app calls [`follow_end`](Self::follow_end). Where the app calls this for the closing too,
    /// the row stays until that is over, and then the list follows its end, also if more came there meanwhile. The row stays where
    /// it was painted last, also if the list grew since.
    ///
    /// The change is one of the row's extent, its key or the rows next to it, however many paints it takes: an animated fold, a
    /// row that is written in steps, or rows that come before they are measured. It is done, and the row that covers most of
    /// the view is held again, after a second in which nothing changed, as it is where no change comes at all; in a list without
    /// a [`RowWindow`](crate::RowWindow), which is told no time, after some 60 paints of a ready window. So where rows come
    /// later, as from a server, call this again as they come. The hold also ends with the next move of the person, with a hold
    /// of another row, when all rows are laid out again ([`mark_all_pending`](Self::mark_all_pending)), and when the row is out
    /// of view.
    ///
    /// Three things are stronger:
    ///
    /// - A list that stays at its start keeps that in place and not the row.
    /// - The content does not end above the view's bottom edge: where a fold near its end leaves too little below, all moves
    ///   down.
    /// - A row whose top is above the view and that is then too short to reach into it, as one that is closed by a button at its
    ///   lower end, shows from its top at the view's top edge.
    pub fn hold(&mut self, key: &K) -> bool {
        let Some(at) = self.index_of(key) else { return false };
        self.landing = None;
        self.acting = Some(Acting { is_written: self.is_written(key), ..Acting::of(key.clone(), true) });
        if !self.leave_end(key, at) {
            self.count_from(key, at);
        }
        true
    }

    /// The person did something to the row `key` at `now`, on the clock of [`pass_at`](Self::pass_at), which may change it or
    /// the rows after it, or nothing. Until it is known, a list that follows its end goes on. Where such a change comes within a
    /// second the row stays where it was painted, as one that is held. What changes by itself is none: a row that is live or was
    /// being written before, what comes beside it, one that goes away or gets another key after this one, and what comes after the
    /// last one.
    pub(crate) fn act_on(&mut self, key: &K, now: f64) {
        let Some(at) = self.index_of(key) else { return };
        (self.clock, self.landing) = (Some(now), None);
        let is_certain = self.acting.as_ref().is_some_and(|acting| acting.is_certain && acting.key == *key);
        let follows = self.follows_end() && self.extents.distance(at + 1, self.len()) <= 0.0;
        let (is_written, time) = (self.is_written(key), Some(now));
        self.acting = Some(Acting { follows, is_written, at: time, since: time, now: time, ..Acting::of(key.clone(), is_certain) });
        if !self.follows_end() {
            self.count_from(key, at);
        }
    }

    /// A pass starts at `now`, in seconds on any clock that only goes forward. What the person did to a row long ago has no
    /// part in what changed since.
    pub(crate) fn pass_at(&mut self, now: f64) {
        self.clock = Some(now);
        let follows_end = self.follows_end();
        let Some(acting) = self.acting.as_mut() else {
            if self.off_end == Some(LeftEnd::Back) {
                self.come_back_to_end(true);
            }
            return;
        };
        // The app can change rows before the pass that tells how late that was.
        let is_too_late = acting.left_end.take().is_some_and(|until| now > until);
        if !acting.is_over(now, follows_end) && !is_too_late {
            return;
        }
        let over = self.acting.take().map(|acting| acting.key);
        if is_too_late {
            (self.place, self.origin) = (Place::Rest(Rest::End), None);
        } else if let Place::At(spot) = &mut self.place
            && spot.rows.first().is_some_and(|(key, _)| over.as_ref() == Some(key))
        {
            // The one that covers most of the view counts again, where it was painted.
            let (start, end) = (self.insets.0, self.view - self.insets.1);
            let covers = |key: &K| {
                let row = self.shown.iter().find(|row| row.key == *key);
                row.map_or(0.0, |row| (row.top + f64::from(row.extent)).min(end) - row.top.max(start))
            };
            spot.rows.sort_by(|a, b| covers(&b.0).total_cmp(&covers(&a.0)));
            self.origin = None;
        }
        self.come_back_to_end(true);
    }

    /// When the list goes on to what came at its end while a row was held as it closed, `None` if none did: that needs a pass
    /// then.
    pub(crate) fn goes_on_at(&self) -> Option<f64> {
        if self.off_end != Some(LeftEnd::Back) || self.at_end() {
            return None;
        }
        self.acting.as_ref().map_or(self.clock, |acting| acting.since.or(acting.now)).map(|since| since + NOTHING_CAME)
    }

    /// The person moves the view, `toward_start` or the other way. Toward the start they leave the end themselves, so that the
    /// list follows it again by a move to it only. Toward the end they see what came there.
    fn leave_by_person(&mut self, toward_start: bool) {
        if toward_start {
            self.off_end = None;
        } else if self.off_end == Some(LeftEnd::Back) {
            self.off_end = Some(LeftEnd::OutOfView);
        }
    }

    /// Stops following the end for the row `key` at `at`, which stays where it was painted. False if the list does not follow
    /// its end, or the row is out of view.
    fn leave_end(&mut self, key: &K, at: usize) -> bool {
        let Some(spot) = self.follows_end().then(|| self.spot_off_end(key, at)).flatten() else { return false };
        (self.place, self.origin, self.off_end) = (Place::At(spot), None, Some(LeftEnd::InView));
        true
    }

    /// Names the position by the row `key` at `at` first, where it is, if that is known.
    fn count_from(&mut self, key: &K, at: usize) {
        let (top, extent) = (self.top_to_keep(key, at), self.extents.extent(at));
        if let (Some(top), Place::At(spot)) = (top, &mut self.place) {
            let there = spot.rows.iter().position(|(row, _)| row == key).map(|nth| spot.rows.remove(nth).1);
            let edge = there.filter(|edge| edge.top(extent, 0.0) == top).unwrap_or(Edge::at(top, extent));
            spot.rows.insert(0, (key.clone(), edge));
            self.origin = None;
        }
    }

    /// The position of a list that follows its end, by the row `key` at `at` that the person acts on, where it is on screen:
    /// the end may have moved on since the last paint. `None` if the row is out of view.
    fn spot_off_end(&self, key: &K, at: usize) -> Option<Spot<K>> {
        let area = self.area();
        let covers = |top: f64, extent: f32| (top + f64::from(extent)).min(area) - top.max(0.0);
        let mut rows: Vec<(f64, (K, Edge))> = Vec::new();
        for row in self.shown.iter().filter(|_| !self.moved) {
            let top = row.top - self.insets.0;
            let mut edge = Edge::at(top, row.extent);
            if let Some(now) = self.index_of(&row.key).filter(|now| self.is_measured(*now)) {
                edge.measure(self.extents.extent(now));
            }
            rows.push((covers(top, row.extent), (row.key.clone(), edge)));
        }
        if !rows.iter().any(|(covers, (row, _))| row == key && *covers > 0.0) {
            // It was not painted there: it is where it shows now.
            let (by, top) = self.placed().filter(|_| self.is_settled())?;
            let shows = covers(self.top_of((by, top), at), self.extents.extent(at)) > 0.0;
            return shows.then(|| self.spot_at(by, top, &(0..self.len())));
        }
        rows.sort_by(|a, b| (b.1.0 == *key).cmp(&(a.1.0 == *key)).then(b.0.total_cmp(&a.0)));
        Some(Spot { rows: rows.into_iter().map(|(_, row)| row).collect(), unread: None, gap: None, scrolls: Vec::new() })
    }

    /// The row that [`hold`](Self::hold) keeps in place.
    pub fn held_row(&self) -> Option<&K> {
        self.acting.as_ref().map(|acting| &acting.key)
    }

    /// Whether the person may have opened the row `key`: what it shows then is for them.
    pub(crate) fn is_opening(&self, key: &K) -> bool {
        self.acting.as_ref().is_some_and(|acting| acting.key == *key && (acting.is_certain || !acting.is_written))
    }

    /// Whether the person may have opened a group of rows after the row `key`.
    pub(crate) fn is_opening_after(&self, key: &K) -> bool {
        self.is_opening(key) && self.acting.as_ref().is_some_and(|acting| !acting.follows)
    }

    /// A change is on its way that may be the one of the row acted on: that is not over.
    pub(crate) fn await_change(&mut self) {
        if let Some(acting) = &mut self.acting {
            acting.is_changing = true;
        }
    }

    /// Something changed in the list: the row acted on itself (`is_own`), or it or one next to it (`is_near`). A row that the
    /// app holds is held on by all that comes after the first change near it, any other one by its own changes only, and one
    /// whose closing brought the end back into view not by what goes on by itself.
    fn note_change(&mut self, is_own: bool, is_near: bool) {
        let is_back = self.off_end == Some(LeftEnd::Back);
        if let Some(acting) = &mut self.acting {
            let is_by_person = is_own && !acting.is_written;
            acting.is_changed |= if acting.is_certain { is_near } else { is_by_person };
            acting.is_changing |= acting.is_changed && if is_back { is_by_person } else { acting.is_certain || is_own };
        }
    }

    /// The row acted on, or a group after it, is opened again, if the end was back in view: it is out of view for that.
    fn reopen(&mut self) {
        if self.off_end == Some(LeftEnd::Back) {
            self.off_end = Some(LeftEnd::OutOfView);
            self.await_change();
        }
    }

    /// The row acted on is higher (`grows`) or lower by itself. Where that is by the person a list that follows its end leaves
    /// it for that row. A last row that closes ends where it ended.
    fn change_acted_on(&mut self, grows: bool) {
        if self.acting.as_ref().is_some_and(|acting| !acting.is_written && (grows || !acting.follows)) {
            if grows {
                self.reopen();
            }
            self.leave_for_acted_on(NOTHING_CAME);
        }
    }

    /// The same where the row `after` comes right after the row acted on now and `before` did, which `was_last` or not.
    fn change_after_acted_on(&mut self, before: &K, after: &K, was_last: bool) {
        let is_written =
            self.is_written(before) || self.is_any_live(std::iter::once(after)) || self.acting.as_ref().is_some_and(|acting| acting.is_written);
        if is_written && self.knows_live() {
            return;
        }
        // A last row that is gone was replaced, or is there no more, without the person.
        let is_there = self.index_of(before).is_some();
        if is_there && !is_written {
            self.reopen();
        }
        if is_there || !(was_last || is_written) {
            self.leave_for_acted_on(if is_written { AT_ONCE } else { NOTHING_CAME });
        }
    }

    /// Stops following the end for the row that the person acted on, if that was no more than `within` seconds ago.
    fn leave_for_acted_on(&mut self, within: f64) {
        let Some(acting) = self.acting.as_ref().filter(|acting| !acting.is_certain) else { return };
        let (key, until) = (acting.key.clone(), acting.at.map(|at| at + within));
        if until.is_none_or(|until| acting.now.is_none_or(|now| now <= until))
            && let Some(at) = self.index_of(&key)
            && self.leave_end(&key, at)
            && let Some(acting) = &mut self.acting
        {
            acting.left_end = until;
        }
    }

    /// The extent of the row acted on and the row after it, if there is one and its key is known: what the person's action on
    /// it changes.
    fn acted_on(&self) -> Option<(f32, Option<K>)> {
        let at = self.index_of(self.held_row()?)?;
        Some((self.extents.extent(at), self.key_at(at + 1).cloned()))
    }

    /// Whether the rows at `range` are, or lie next to, the one the person acts on.
    fn is_by_acting(&self, range: &Range<usize>) -> bool {
        let at = self.held_row().and_then(|key| self.index_of(key));
        at.is_some_and(|at| range.start <= at + 1 && range.end >= at)
    }

    /// Up to `most` rows to measure ahead of need: those `window` needs first, then outward from it, two in the direction
    /// of the last move for one in the other. A row is given once, until it is marked again or its work forgotten
    /// ([`forget_work`](Self::forget_work)).
    pub fn take_measure_work(&mut self, most: usize) -> MeasureWork<K> {
        let keys = self.keys_of(&self.wanted(most));
        for key in &keys {
            self.set_asked(key, true);
        }
        MeasureWork { keys, epoch: self.epoch }
    }

    /// The positions of the rows that `take_measure_work` gives next, and of those it leaves out as their keys are not known.
    pub(crate) fn wanted(&self, most: usize) -> Vec<usize> {
        let window = self.placed().map_or(0..0, |(at, top)| self.needed(at, top));
        self.work_around(&window, &(0..self.len()), most)
    }

    fn keys_of(&self, rows: &[usize]) -> Vec<K> {
        rows.iter().filter_map(|at| self.key_at(*at).cloned()).collect()
    }

    /// Up to `most` rows whose keys are not known, of those that `window` looks at.
    pub(crate) fn unread_near(&self, most: usize) -> Vec<usize> {
        let Some((at, top)) = self.placed() else { return Vec::new() };
        let (needed, reach) = (self.needed(at, top), self.reach(at, top));
        let (from, to) = (needed.start.min(reach.start), needed.end.max(reach.end));
        let unread = self.rows.count_before(from, Among::Unread)..self.rows.count_before(to, Among::Unread);
        unread.take(most).filter_map(|nth| self.rows.nth(nth, Among::Unread)).collect()
    }

    /// Whether the key of the row at `at` is not known.
    pub(crate) fn is_unread(&self, at: usize) -> bool {
        at < self.len() && self.rows.row(at).is_none()
    }

    /// Whether there are rows whose keys are not known, as in the list of a [`RowWindow`](crate::RowWindow) over a long
    /// source. [`index_of`](Self::index_of) does not find them.
    pub fn has_unread(&self) -> bool {
        self.rows.count_before(self.len(), Among::Unread) > 0
    }

    /// The row at `at`, whose key was not known, is `key`, and is guessed to be `guess` long if it is not measured. False if
    /// another row has the key.
    pub(crate) fn read(&mut self, at: usize, key: K, guess: f32) -> bool {
        if let Some(there) = self.index_of(&key) {
            return there == at;
        }
        let Some(state) = self.rows.state_at(at).filter(|_| self.is_unread(at)) else { return false };
        self.rows.splice(at..at + 1, [Given::row(key.clone(), state)]);
        self.extents.set(at, guessed(guess));
        for spot in self.spots() {
            if let Some((_, edge)) = spot.unread.take_if(|(row, _)| *row == at) {
                spot.rows.push((key.clone(), edge));
            }
        }
        true
    }

    /// As `read`, for a row of which `entry` says what is known.
    pub(crate) fn read_as(&mut self, at: usize, entry: RowEntry<K>) -> bool {
        let (key, extent, measured) = (entry.key.clone(), entry.extent, entry.measurement());
        let is_there = self.read(at, entry.key, extent);
        if let Some(measured) = measured.filter(|_| is_there) {
            self.set_extent(&key, measured);
        }
        is_there
    }

    /// The key of the row at `at` is not known any more.
    pub(crate) fn forget(&mut self, at: usize) {
        self.splice_unread(at..at + 1, 1, self.extents.extent(at));
    }

    /// The number of rows whose keys are known, and the position of the `nth` of them.
    pub(crate) fn read_rows(&self) -> usize {
        self.read_before(self.len())
    }

    /// The number of rows before position `at` whose keys are known.
    pub(crate) fn read_before(&self, at: usize) -> usize {
        self.rows.count_before(at, Among::Read)
    }

    /// The rows that name the position, the one that counts first, and the one to reveal.
    pub(crate) fn named(&self) -> impl Iterator<Item = &K> {
        let spot = if let Place::At(spot) = &self.place { Some(spot) } else { None };
        spot.into_iter().flat_map(|spot| &spot.rows).map(|(key, _)| key).chain(&self.aim).chain(self.landing())
    }

    /// The row that was revealed and is not on screen at its own height yet.
    pub(crate) fn landing(&self) -> Option<&K> {
        self.landing.as_ref().map(|(key, _)| key)
    }

    /// The row that was revealed is on screen.
    pub(crate) fn landed(&mut self) {
        self.landing = None;
    }

    /// The row that was revealed has its own height now: it goes to where it was to land, if it is elsewhere. True if the view
    /// moved.
    pub(crate) fn land(&mut self) -> bool {
        let Some((key, align)) = self.landing.clone() else { return false };
        let (Some(at), Some(placed), false) = (self.index_of(&key), self.placed(), self.follows_end()) else {
            self.landing = None;
            return false;
        };
        let spot = Spot::of(key, Edge::Aligned(align));
        let is_there = |there| (self.top_of(there, at) - self.top_of(placed, at)).abs() < 1.0 / STEPS_PER_POINT;
        if !self.is_measured(at) || self.placed_by(&spot).is_none_or(is_there) {
            return false;
        }
        (self.place, self.origin) = (Place::At(spot), None);
        true
    }

    /// Replaces the rows at each of `stretches`, which ascend, with as many as it says whose keys are read later. The row to
    /// reveal is still that one if `then` reads its key.
    pub(crate) fn replace_unread(&mut self, stretches: &[(Range<usize>, usize)], guess: f32, then: impl FnOnce(&mut Self)) {
        let aim = self.aim.take();
        for (range, count) in stretches.iter().rev() {
            self.splice_unread(range.clone(), *count, guess);
        }
        then(self);
        self.aim = aim.filter(|key| self.index_of(key).is_some());
        self.decide_aim();
    }

    pub(crate) fn nth_read(&self, nth: usize) -> Option<usize> {
        self.rows.nth(nth, Among::Read)
    }

    /// What is known of the row `key`, to give it to `splice` at another place.
    pub(crate) fn entry(&self, key: &K) -> Option<RowEntry<K>> {
        let (at, state) = (self.index_of(key)?, self.rows.state(key)?);
        Some(RowEntry { key: key.clone(), extent: self.extents.extent(at), stamp: state.stamp, provisional: state.provisional })
    }

    /// Restores `position` at the next `go_to_sought`.
    pub(crate) fn restore_later(&mut self, position: SavedPosition<K>) {
        self.sought = Some(Sought::Restore(position));
    }

    /// Reveals the row `key` at the next `go_to_sought`.
    pub(crate) fn reveal_later(&mut self, key: K, align: RevealAlign) {
        self.sought = Some(Sought::Reveal(key, align));
    }

    /// The row that a reveal or a restore waits for.
    pub(crate) fn sought(&self) -> Option<&K> {
        self.sought.as_ref().map(|sought| match sought {
            Sought::Reveal(key, _) => key,
            Sought::Restore(position) => &position.key,
        })
    }

    /// Goes to the row that is waited for, which has its key now, or gives it up.
    pub(crate) fn go_to_sought(&mut self) {
        let is_there = self.sought().is_some_and(|key| self.index_of(key).is_some());
        match self.sought.take().filter(|_| is_there) {
            Some(Sought::Reveal(key, align)) => self.reveal(&key, align),
            Some(Sought::Restore(position)) => self.restore(&position),
            None => false,
        };
    }

    fn spots(&mut self) -> impl Iterator<Item = &mut Spot<K>> {
        let place = if let Place::At(spot) = &mut self.place { Some(spot) } else { None };
        [place, self.origin.as_mut()].into_iter().flatten()
    }

    /// The rows of `limit` that are not measured nor given out: those in `window`, then outward from it.
    fn work_around(&self, window: &Range<usize>, limit: &Range<usize>, most: usize) -> Vec<usize> {
        // The wanted rows by their number: from `after` on, those at the window's start or later; before it, the earlier.
        let first = self.rows.count_before(window.start, Among::Wanted);
        let (mut before, mut after) = (first, first);
        let mut rows = Vec::new();
        while rows.len() < most {
            let behind = before.checked_sub(1).and_then(|nth| self.rows.nth(nth, Among::Wanted)).filter(|at| *at >= limit.start);
            let ahead = self.rows.nth(after, Among::Wanted).filter(|at| *at < limit.end);
            let (far_behind, far_ahead) = (behind.map(|at| window.start - at), ahead.map(|at| (at + 1).saturating_sub(window.end)));
            let take_ahead = match (far_behind, far_ahead) {
                (_, Some(0)) | (None, Some(_)) => true,
                (_, None) => false,
                (Some(behind), Some(ahead)) if self.backward => ahead.saturating_mul(2) < behind,
                (Some(behind), Some(ahead)) => ahead <= behind.saturating_mul(2),
            };
            let Some(row) = (if take_ahead { ahead } else { behind }) else { break };
            rows.push(row);
            if take_ahead {
                after += 1;
            } else {
                before -= 1;
            }
        }
        rows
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
    /// not measured counts them as long as a measured row is on average.
    pub fn scroll_by(&mut self, delta: f64) {
        if !delta.is_finite() || delta == 0.0 || self.is_empty() {
            return;
        }
        self.backward = delta < 0.0;
        self.leave_by_person(self.backward);
        (self.sought, self.acting) = (None, None);
        if self.aim.is_some() {
            self.take_aim();
        }
        self.landing = None;
        // It starts from what shows now.
        self.commit();
        let toward = if self.backward { Rest::Start } else { Rest::End };
        if matches!(self.place, Place::Rest(rest) if rest == toward) {
            return;
        }
        let Some(mut spot) = self.spot() else { return };
        spot.scroll(to_step(delta.clamp(-FARTHEST, FARTHEST)));
        self.move_to(spot, Some(toward));
        self.land_far_scroll();
        self.commit();
    }

    /// Lands by the typical extent if the scroll passed too many rows that are not measured.
    fn land_far_scroll(&mut self) {
        let Place::At(spot) = &self.place else { return };
        let Some((at, top)) = self.placed() else { return };
        let passed = self.pending_in(&self.needed(at, top)).len() - self.pending_in(&self.in_view(at, top)).len();
        if passed <= MOST_ON_THE_WAY {
            return;
        }
        let from = Spot { scrolls: Vec::new(), ..spot.clone() };
        let landed = self.placed_by(&from).and_then(|from| self.far_from(from, spot.scrolls.iter().sum()));
        if let Some((row, edge)) = landed {
            self.place = Place::At(self.spot_of(row, edge));
        }
    }

    /// The row that is at the view's top after a way of `delta` points from there, and its place, where an unmeasured row
    /// counts as long as a measured one is on average.
    fn far_from(&self, from: (usize, f64), delta: f64) -> Option<(usize, Edge)> {
        let (first, len) = (self.first_in_view(from.0, from.1), self.len());
        let seen = self.rows.count_before(first, Among::Pending);
        let guess = self.mean_guess(if delta < 0.0 { 0..seen } else { seen..self.rows.count_before(len, Among::Pending) });
        let typical = Some(self.typical_extent()).filter(|typical| *typical > 0.0).unwrap_or(guess);
        let start_of = |row: usize| {
            let passed = self.rows.count_before(row, Among::Pending) as f64 - seen as f64;
            self.top_of(from, row) + passed * (typical - guess)
        };
        Some(if delta >= 0.0 && start_of(len) - self.area() <= delta {
            (len.checked_sub(1)?, Edge::Bottom)
        } else if delta < 0.0 && start_of(0) >= delta {
            (0, Edge::at(0.0, self.extents.extent(0)))
        } else {
            // The last row that starts at or before the place.
            let (mut low, mut high) = if delta < 0.0 { (0, first) } else { (first, len.checked_sub(1)?) };
            while low < high {
                let middle = (low + high).div_ceil(2);
                if start_of(middle) <= delta {
                    low = middle;
                } else {
                    high = middle - 1;
                }
            }
            let is_pending = self.rows.state_at(low).is_some_and(|state| state.stamp.is_none());
            let extent = if is_pending { typical } else { f64::from(self.extents.extent(low)) };
            let part = if extent > 0.0 { ((delta - start_of(low)) / extent).clamp(0.0, 1.0) } else { 0.0 };
            (low, Edge::Point { part, at: 0.0 })
        })
    }

    /// How long a measured row is on average; 0 if none ever was.
    pub(crate) fn typical_extent(&self) -> f64 {
        if self.measured.1 > 0.0 { self.measured.0 / self.measured.1 } else { self.typical }
    }

    /// About how long the unmeasured rows with these numbers are guessed to be.
    fn mean_guess(&self, pending: Range<usize>) -> f64 {
        let step = pending.len().div_ceil(GUESSES_LOOKED_AT).max(1);
        let guesses: Vec<f64> =
            pending.step_by(step).filter_map(|nth| self.rows.nth(nth, Among::Pending)).map(|row| f64::from(self.extents.extent(row))).collect();
        if guesses.is_empty() { 0.0 } else { guesses.iter().sum::<f64>() / guesses.len() as f64 }
    }

    /// Scrolls until the row `key` shows as `align` says, as far as the content allows; a row longer than the view shows
    /// its start. It lands so once the rows there are measured, whatever they were guessed to be and in any order. A list
    /// that stays at an end stops doing so, unless all the content is in view or a `Nearest` row shows wholly. False if it
    /// is not in the list.
    ///
    /// The list of a [`RowWindow`](crate::RowWindow) does not know the keys of all its rows. One it does not know is looked up
    /// in the source when the rows are arranged next, and nothing moves if it is not there either.
    pub fn reveal(&mut self, key: &K, align: RevealAlign) -> bool {
        (self.sought, self.off_end) = (None, None);
        let (Some(row), Some(placed)) = (self.index_of(key), self.placed()) else {
            self.sought = self.has_unread().then(|| Sought::Reveal(key.clone(), align));
            return self.sought.is_some();
        };
        self.backward = self.top_of(placed, row) < 0.0;
        self.landing = None;
        if align == RevealAlign::Nearest {
            self.aim = Some(key.clone());
            self.decide_aim();
        } else {
            self.move_to(Spot::of(key.clone(), Edge::Aligned(align)), None);
            self.landing = Some((key.clone(), align));
        }
        self.commit();
        true
    }

    /// Scrolls to the end and follows it until the person moves away from it.
    pub fn follow_end(&mut self) {
        self.backward = false;
        self.stay(Rest::End);
    }

    /// Stops following the end, without moving, until the person scrolls to it again. [`hold`](Self::hold) does this too, for a
    /// row in view that the person opens.
    pub fn stop_following(&mut self) {
        self.off_end = None;
        if self.follows_end()
            && let Some(spot) = self.spot()
        {
            (self.place, self.origin) = (Place::At(spot), None);
            self.commit();
        }
    }

    /// Goes back to a position. If its row is not measured, or measured at another width, it shows at the same fraction.
    /// False if the row is not in the list and the position does not follow the end; a key that the list of a
    /// [`RowWindow`](crate::RowWindow) does not know is looked up as for [`reveal`](Self::reveal).
    pub fn restore(&mut self, position: &SavedPosition<K>) -> bool {
        (self.sought, self.off_end) = (None, None);
        if position.following {
            self.follow_end();
            return true;
        }
        if self.index_of(&position.key).is_none() {
            self.sought = self.has_unread().then(|| Sought::Restore(position.clone()));
            return self.sought.is_some();
        }
        let offset = if position.offset.is_finite() { position.offset.max(0.0).min(f64::from(position.extent.max(0.0))) } else { 0.0 };
        // What it was measured for last may be another width.
        let of = f64::from(position.extent);
        self.move_to(Spot::of(position.key.clone(), Edge::Top { top: -offset, of, last: of, reflow: true }), None);
        self.commit();
        true
    }

    /// The person takes hold of the scroll bar's thumb. Nothing moves.
    pub fn thumb_press(&mut self) {
        let (share, size) = self.thumb();
        self.hold = Some(Hold { share, size, scale: self.extents.clone(), knot: None });
    }

    /// The thumb, held by the person, is `share` of its way along the bar, from 0 to 1; without `thumb_press` before, this
    /// takes hold of it.
    ///
    /// The bar is a scale of the extents of the press: a share names a row and a fraction of it by them, and that place
    /// comes as far down the view as it is down the content. So 0 is the start and 1 the end, whatever the rows turned out
    /// to be, and all between them is spread over the bar in order. While the list does not change, a share is one place,
    /// whatever way the thumb came.
    ///
    /// A thumb that is held still moves nothing. If the list changed so that the place in view is no longer the one the
    /// share stands for, the share stands for the place in view from then on, and the rest of the bar, on both sides, for
    /// the rest of the content: rows that came during the hold are spread over the part of the bar they came in. So a small
    /// move of the thumb is a small move of the content.
    pub fn thumb_drag_to(&mut self, share: f64) {
        if share.is_nan() {
            return;
        }
        if self.hold.is_none() {
            self.thumb_press();
        }
        let from = self.thumb().0;
        // Past the end of its way the thumb does not move, and the person pulls it there.
        let is_past = share > from;
        let share = share.clamp(0.0, 1.0);
        if share == from {
            if is_past && self.can_follow_again() {
                self.stay(Rest::End);
            }
            return;
        }
        let offset = self.offset();
        let slipped = self.offset_of_share(from).is_some_and(|by_scale| (by_scale - offset).abs() > THUMB_SLIP);
        if let Some(hold) = &mut self.hold {
            hold.share = share;
            if slipped {
                hold.knot = Some((from, offset));
            }
        }
        if self.most() <= 0.0 {
            return;
        }
        self.backward = share < from;
        self.leave_by_person(self.backward);
        if share >= 1.0 && self.end_anchored {
            self.stay(Rest::End);
        } else if share <= 0.0 && self.start_anchored {
            self.stay(Rest::Start);
        } else if let Some((row, edge)) = self.place_of_share(share) {
            self.move_to(self.spot_of(row, edge), None);
            self.commit();
        }
    }

    /// The row and the fraction of it that `share` names on the scale, and how far down the content that is now. `None`
    /// where the content fits the view.
    fn scaled(&self, share: f64) -> Option<(usize, f64, f64)> {
        let scale = &self.hold.as_ref()?.scale;
        if self.most() <= 0.0 {
            return None;
        }
        let (row, into) = scale.at(scale.total() * share).filter(|_| share < 1.0).or_else(|| {
            let last = self.len().checked_sub(1)?;
            Some((last, f64::from(scale.extent(last))))
        })?;
        let extent = f64::from(scale.extent(row));
        let part = if extent > 0.0 { into / extent } else { 1.0 };
        Some((row, part, self.extents.start(row) + part * f64::from(self.extents.extent(row))))
    }

    /// The offset that `share` stands for.
    fn offset_of_share(&self, share: f64) -> Option<f64> {
        let (most, knot) = (self.most(), self.hold.as_ref()?.knot);
        // The place comes as far down the view as it is down the content.
        let by_scale = |share: f64| Some(self.scaled(share)?.2 * (most / self.total()));
        let there = by_scale(share)?;
        let Some((knot, offset)) = knot else { return Some(there) };
        let (middle, offset) = (by_scale(knot)?, offset.min(most));
        Some(if share >= knot {
            let way = if middle < most { (there - middle) / (most - middle) } else { (share - knot) / (1.0 - knot).max(f64::EPSILON) };
            offset + (most - offset) * way.clamp(0.0, 1.0)
        } else {
            let way = if middle > 0.0 { there / middle } else { share / knot };
            offset * way.clamp(0.0, 1.0)
        })
    }

    /// The row the thumb stands for at `share`, and where it lies.
    fn place_of_share(&self, share: f64) -> Option<(usize, Edge)> {
        if share <= 0.0 {
            return Some((0, Edge::at(0.0, self.extents.extent(0))));
        }
        if share >= 1.0 {
            return Some((self.len().checked_sub(1)?, Edge::Bottom));
        }
        if self.hold.as_ref()?.knot.is_none() {
            let (row, part, down) = self.scaled(share)?;
            return Some((row, Edge::Point { part, at: self.area() * (down / self.total()) }));
        }
        let (row, into) = self.extents.at(self.offset_of_share(share)?)?;
        Some((row, Edge::Point { part: into / f64::from(self.extents.extent(row)), at: 0.0 }))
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
        self.decide_aim();
    }

    /// The view reserves `before` points at its start and `after` at its end, for rows or bars that do not scroll. The
    /// content starts and ends between them, and a revealed row lands there; rows under them are built, and stay where they
    /// are on screen when the insets change.
    pub fn set_insets(&mut self, before: f64, after: f64) {
        let insets = (length(before), length(after));
        let by = insets.0 - self.insets.0;
        self.insets = insets;
        self.spots().for_each(|spot| spot.shift(by));
        self.decide_aim();
    }

    /// Builds rows this far past the view.
    pub fn set_overscan(&mut self, overscan: Overscan) {
        self.overscan = overscan;
    }

    /// The row `key` is measured.
    pub fn set_extent(&mut self, key: &K, measured: Measurement) -> MeasureResult {
        let (Some(at), Some(state)) = (self.index_of(key), self.rows.state(key)) else { return MeasureResult::Missing };
        if measured.epoch.is_some_and(|epoch| epoch < state.since) {
            return MeasureResult::Stale;
        }
        // One that answers nothing is newer than all that was asked for.
        self.epoch += u64::from(measured.epoch.is_none());
        let since = measured.epoch.unwrap_or(self.epoch);
        let old = self.extents.extent(at);
        let kept = measured.keep.and_then(|(from, to)| Some(self.top_to_keep(key, at)? + from - to));
        self.extents.set(at, measured.extent);
        let new = self.extents.extent(at);
        if state.counted {
            self.count_measured(old, -1.0);
        }
        self.count_measured(new, 1.0);
        let provisional = measured.provisional;
        self.rows.set_state(key, RowState { stamp: Some(measured.stamp), asked: false, counted: true, since, provisional });

        let mut is_other = old != new;
        if let Place::At(spot) = &mut self.place {
            if let Some(top) = kept {
                spot.rows.retain(|row| row.0 != *key);
                spot.rows.insert(0, (key.clone(), Edge::at(top, new)));
                self.origin = None;
            } else if let Some((_, edge)) = spot.rows.iter_mut().find(|row| row.0 == *key) {
                // Not where only the width is another.
                is_other = edge.measure(new);
                if is_other {
                    self.origin = None;
                }
            }
        }
        if is_other && self.acting.is_some() {
            let is_own = self.held_row() == Some(key);
            self.note_change(is_own, self.is_by_acting(&(at..at + 1)));
            if is_own {
                self.change_acted_on(new > old);
            }
        }
        self.decide_aim();
        MeasureResult::Set
    }

    /// Counts a measured row in, with 1, or out, with -1.
    fn count_measured(&mut self, extent: f32, rows: f64) {
        if extent > 0.0 {
            self.measured = (self.measured.0 + f64::from(extent) * rows, self.measured.1 + rows);
        }
    }

    /// The top of the row `key` at `at`, if a place in it can be kept: if it names the position, or is in view and all is
    /// known between it and the row that does.
    fn top_to_keep(&self, key: &K, at: usize) -> Option<f64> {
        let Place::At(spot) = &self.place else { return None };
        let (named, top, _) = self.resolve(spot)?;
        if named == at {
            return spot.rows.iter().any(|(held, edge)| held == key && matches!(edge, Edge::Top { .. })).then_some(top);
        }
        let between = if named < at { named..at } else { at + 1..named + 1 };
        let top = self.top_of(self.placed()?, at);
        let shows = top < self.area() && top + f64::from(self.extents.extent(at)) > 0.0;
        (shows && spot.scrolls.is_empty() && self.pending_in(&between).is_empty()).then_some(top)
    }

    /// The rows `keys` must be measured again because their content changed. Each keeps its extent as the guess, and its top if
    /// it names the position, as a row does that is given a new extent without a mark. For a change of what every row is
    /// measured for, such as the width, call [`mark_all_pending`](Self::mark_all_pending).
    pub fn mark_pending<'a>(&mut self, keys: impl IntoIterator<Item = &'a K>)
    where
        K: 'a,
    {
        self.epoch += 1;
        for key in keys {
            if let Some(state) = self.rows.state(key) {
                self.rows.set_state(key, RowState { stamp: None, asked: false, since: self.epoch, ..state });
            }
        }
    }

    /// Every row must be measured again, as when the width of the list changed. Each keeps its extent as the guess, and the
    /// fraction of it at the view's top edge if it names the position. A row that is marked both ways before it is measured
    /// keeps the fraction.
    pub fn mark_all_pending(&mut self) {
        if self.acting.take().is_some() {
            // Another width is not what a press does to a row: the one that covers most of the view stays.
            self.origin = None;
            self.commit();
        }
        self.mark_all_as_wide();
    }

    /// As [`mark_all_pending`](Self::mark_all_pending), where the rows are as wide as before, as when other fonts came: the row
    /// that the person acts on is held on.
    pub(crate) fn mark_all_as_wide(&mut self) {
        self.take_origin(true);
        if let Place::At(spot) = &mut self.place {
            for edge in spot.edges() {
                if let Edge::Top { reflow, .. } = edge {
                    *reflow = true;
                }
            }
        }
        self.epoch += 1;
        self.rows.mark_all(self.epoch);
    }

    /// The rows whose extents are provisional ([`Measurement::provisional`]) must be measured again, as when a font came. It
    /// does for them what [`mark_pending`](Self::mark_pending) does, in one step however many there are.
    pub fn mark_provisional_pending(&mut self) {
        self.epoch += 1;
        self.rows.mark_provisional(self.epoch);
    }

    /// Gives the row `old` the key `new`, as when an entry that was shown early gets its lasting key. Nothing else changes,
    /// but if the row was given out to be measured, it is offered again under its new key. False, and no change, if `old` is
    /// not in the list or `new` is.
    pub fn rekey(&mut self, old: &K, new: K) -> bool {
        if self.index_of(old).is_none() || self.index_of(&new).is_some() {
            return false;
        }
        self.set_asked(old, false);
        self.rows.rename(old, new.clone());
        let renamed = |key: &mut K| {
            if key == old {
                *key = new.clone();
            }
        };
        self.spots().flat_map(|spot| &mut spot.rows).for_each(|(key, _)| renamed(key));
        self.aim
            .iter_mut()
            .chain(self.shown.iter_mut().map(|row| &mut row.key))
            .chain(self.acting.as_mut().map(|acting| &mut acting.key))
            .chain(self.written.iter_mut().map(|(key, _)| key))
            .chain(self.live.iter_mut().flatten())
            .chain(self.landing.as_mut().map(|(key, _)| key))
            .for_each(renamed);
        let is_own = self.held_row() == Some(&new);
        self.note_change(is_own, is_own);
        true
    }

    /// Replaces the rows at `range` with `rows`, and gives the number of rows added. An empty range inserts before its
    /// start; the part of a range past the last row is ignored. A key is in a list once: a row whose key another row of
    /// the list or an earlier one of `rows` has is left out. A row that `range` removes and `rows` gives again is the same
    /// row. The position stays, also when all rows are replaced: for other content call [`reset`](Self::reset) too.
    pub fn splice(&mut self, range: Range<usize>, rows: impl IntoIterator<Item = RowEntry<K>>) -> usize {
        self.epoch += 1;
        let start = range.start.min(self.len());
        let range = start..range.end.clamp(start, self.len());
        let (mut given, mut added) = (HashSet::new(), Vec::new());
        for row in rows {
            if self.index_of(&row.key).is_none_or(|at| range.contains(&at)) && given.insert(row.key.clone()) {
                added.push(row);
            }
        }
        let (count, since) = (added.len(), self.epoch);
        let extents = ExtentIndex::new(added.iter().map(|row| row.extent));
        let state = |stamp: Option<u64>, provisional| RowState { stamp, asked: false, counted: stamp.is_some(), since, provisional };
        self.replace(range, extents, added.into_iter().map(|row| Given::row(row.key, state(row.stamp, row.provisional))));
        count
    }

    /// As `splice`, with `count` rows whose keys are read when they are needed (`read`), each guessed to be `guess` long: as
    /// many steps for any number of them.
    pub(crate) fn splice_unread(&mut self, range: Range<usize>, count: usize, guess: f32) {
        self.epoch += 1;
        let start = range.start.min(self.len());
        let range = start..range.end.clamp(start, self.len());
        let rows = (count > 0).then(|| Given::unread(count, self.epoch));
        self.replace(range, ExtentIndex::repeated(guessed(guess), count), rows);
    }

    /// Replaces the rows at `range`, which lies in the list, with `rows`, which are `extents` long.
    fn replace(&mut self, range: Range<usize>, extents: ExtentIndex, rows: impl IntoIterator<Item = Given<K>>) {
        self.note_change(false, self.is_by_acting(&range));
        let acted_on = self.acted_on();
        let was_last = self.held_row().and_then(|key| self.index_of(key)).is_some_and(|at| self.extents.distance(at + 2, self.len()) <= 0.0);
        self.typical = self.typical_extent();
        self.count_read(&range, -1.0);
        let (start, count) = (range.start, extents.len());
        let gap = self.gap_after(&range, count);
        if self.placed().is_some_and(|placed| self.top_of(placed, range.end) >= 0.0 && self.top_of(placed, start) <= self.area()) {
            self.origin = None;
        }

        if let Some(hold) = &mut self.hold {
            hold.scale.splice_index(range.clone(), extents.clone());
        }
        self.extents.splice_index(range.clone(), extents);
        for spot in self.spots() {
            spot.unread = spot.unread.filter(|(at, _)| !range.contains(at));
            if let Some((at, _)) = spot.unread.as_mut().filter(|(at, _)| *at >= range.end) {
                *at = *at - range.len() + count;
            }
        }
        self.rows.splice(range, rows);
        let added = start..start + count;
        self.count_read(&added, 1.0);

        if let Place::At(spot) = &mut self.place {
            spot.gap = gap;
            for (key, edge) in &mut spot.rows {
                let row = self.rows.index_of(key).filter(|at| added.contains(at));
                if let Some(at) = row.filter(|at| self.rows.state_at(*at).is_some_and(|state| state.stamp.is_some())) {
                    edge.measure(self.extents.extent(at));
                }
            }
        }
        // Not where the same rows are given again, or others come elsewhere.
        if let (Some((was, before)), Some((is, after))) = (acted_on, self.acted_on()) {
            if was != is {
                self.note_change(true, true);
                self.change_acted_on(is > was);
            } else if let (Some(before), Some(after)) = (before, after)
                && before != after
            {
                self.change_after_acted_on(&before, &after, was_last);
            }
        }
        self.land_far_gap();
        self.aim = self.aim.take().filter(|key| self.index_of(key).is_some());
        self.decide_aim();
    }

    /// Counts the measured rows at `range` in, with 1, or out, with -1. Of very many that go it is taken that they were as long
    /// as the others on average.
    fn count_read(&mut self, range: &Range<usize>, rows: f64) {
        let there = self.rows.count_before(range.start, Among::Read)..self.rows.count_before(range.end, Among::Read);
        if rows < 0.0 && there.len() > MOST_COUNTED {
            let left = 1.0 - there.len() as f64 / self.read_rows() as f64;
            self.measured = if left > 0.0 { (self.measured.0 * left, self.measured.1 * left) } else { (0.0, 0.0) };
            return;
        }
        for nth in there {
            if let Some(at) = self.nth_read(nth)
                && self.rows.state_at(at).is_some_and(|state| state.counted)
            {
                self.count_measured(self.extents.extent(at), rows);
            }
        }
    }

    fn is_measured(&self, at: usize) -> bool {
        self.rows.row(at).is_some_and(|(_, state)| state.stamp.is_some())
    }

    /// Where the position is, if no row names it any more, once `count` rows replaced those at `range`.
    fn gap_after(&self, range: &Range<usize>, count: usize) -> Option<Gap> {
        let Place::At(spot) = &self.place else { return None };
        let Some((at, top, _)) = self.resolve(spot).filter(|(at, _, named)| *named && range.contains(at)) else {
            let gap = spot.gap?;
            let above = if range.contains(&gap.start) { self.extents.distance(range.start, gap.start) } else { 0.0 };
            return Some(gap.spliced(range, count, above));
        };
        Some(if count == range.len() {
            Gap { start: at, end: at + 1, top }
        } else {
            Gap { start: range.start, end: range.start + count, top: top - self.extents.distance(range.start, at) }
        })
    }

    /// Names the place in a gap by the typical extent if too many rows before it are not measured.
    fn land_far_gap(&mut self) {
        let Place::At(spot) = &self.place else { return };
        let (Some((_, _, false)), Some(gap)) = (self.resolve(spot), spot.gap) else { return };
        let there = self.extents.row_from(gap.start, -gap.top).clamp(gap.start, gap.end);
        if self.pending_in(&(gap.start..there)).len() > MOST_ON_THE_WAY {
            let landed = self.far_from((gap.start, 0.0), -gap.top).map(|(row, edge)| self.spot_of(row, edge));
            if let (Place::At(spot), Some(landed)) = (&mut self.place, landed) {
                spot.rows.extend(landed.rows);
                spot.unread = landed.unread;
            }
        }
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
        if self.fits() && !self.end_aligned { self.extents.distance(0, at) } else { self.area() - self.extents.distance(at, self.len()) }
    }

    fn fits(&self) -> bool {
        self.extents.distance(0, self.len()) <= self.area()
    }

    /// A row and the place of its top, from which every other row's place follows. `None` without rows.
    fn placed(&self) -> Option<(usize, f64)> {
        let last = self.len().checked_sub(1)?;
        match &self.place {
            Place::Rest(Rest::End) => Some((last, self.end_top(last))),
            Place::Rest(Rest::Start) => Some((0, if self.fits() { self.end_top(0) } else { 0.0 })),
            Place::At(spot) => self.placed_by(spot),
        }
    }

    /// As `placed`, for a position named by rows: within the ends of the content, which are looked at here, not kept, as
    /// they are no more certain than the rows.
    fn placed_by(&self, spot: &Spot<K>) -> Option<(usize, f64)> {
        let (at, mut way) = self.way(spot)?;
        Some((at, way.pop()?))
    }

    /// The row that `spot` counts from, and its top before the scrolls and after each of them.
    fn way(&self, spot: &Spot<K>) -> Option<(usize, Vec<f64>)> {
        let (at, top, _) = self.resolve(spot)?;
        let (start, end) = (self.extents.distance(0, at), self.end_top(at));
        if self.fits() {
            return Some((at, vec![end]));
        }
        let within = |top: f64| top.min(start).max(end);
        let mut way = vec![within(top)];
        for delta in &spot.scrolls {
            way.extend(way.last().map(|top| within(top - delta)));
        }
        Some((at, way))
    }

    /// The row that `spot` counts from, its top before any scroll, and whether it is one the spot names.
    fn resolve(&self, spot: &Spot<K>) -> Option<(usize, f64, bool)> {
        let last = self.len().checked_sub(1)?;
        let mut above = None;
        for (key, edge) in &spot.rows {
            if let Some(at) = self.index_of(key) {
                let extent = self.extents.extent(at);
                let found = Some((at, edge.top(extent, self.area()), true));
                // One that is all above the area now would pull the rows that can stay after it. While it is not measured it
                // may still turn out long enough.
                if edge.reaches(extent) || !self.is_measured(at) {
                    return found;
                }
                // The person does not lose sight of what they act on.
                if extent > 0.0 && self.held_row() == Some(key) {
                    return Some((at, 0.0, true));
                }
                above = above.or(found);
            }
        }
        if let Some((at, edge)) = spot.unread.filter(|(at, _)| *at <= last) {
            return Some((at, edge.top(self.extents.extent(at), self.area()), true));
        }
        if above.is_some() && spot.gap.is_none() {
            return above;
        }
        let gap = spot.gap.unwrap_or(Gap { start: 0, end: 0, top: 0.0 });
        let (start, end) = (gap.start.min(self.len()), gap.end.min(self.len()));
        let rows = self.extents.distance(start, end.max(start));
        // As far into the rows as it was, or as far as a point of them shows.
        let top = if -gap.top < rows { gap.top } else { gap.top.max(-(rows - 1.0).max(0.0)) };
        let at = start.min(last);
        Some((at, top + self.extents.distance(start, at), false))
    }

    /// The top of row `row`, by the place of another.
    fn top_of(&self, (at, top): (usize, f64), row: usize) -> f64 {
        top + self.extents.distance(at, row)
    }

    fn offset_of(&self, (at, top): (usize, f64)) -> f64 {
        (self.extents.distance(0, at) - top).max(0.0)
    }

    /// The first row in view.
    fn first_in_view(&self, at: usize, top: f64) -> usize {
        self.extents.row_from(at, -top).min(self.len().saturating_sub(1))
    }

    /// The rows that intersect `from..to` in the view: at least one, and all rows where none has an extent.
    fn rows_in(&self, at: usize, top: f64, from: f64, to: f64) -> Range<usize> {
        if self.total() <= 0.0 {
            return 0..self.len();
        }
        let rows = self.extents.span_from(at, from - self.insets.0 - top, to - self.insets.0 - top);
        if rows.is_empty() {
            let first = self.first_in_view(at, top);
            return first..first + 1;
        }
        rows
    }

    fn in_view(&self, at: usize, top: f64) -> Range<usize> {
        self.rows_in(at, top, 0.0, self.view)
    }

    /// The rows in the view and its overscan.
    fn reach(&self, at: usize, top: f64) -> Range<usize> {
        self.rows_in(at, top, -self.overscan.before, self.view + self.overscan.after)
    }

    /// The rows that must be measured for the places in view to be known: those in view, those between them and the row that
    /// names the position, and those where a scroll turned, as it may have met an end of the content there.
    fn needed(&self, at: usize, top: f64) -> Range<usize> {
        let shown = self.in_view(at, top);
        let mut needed = shown.start.min(at)..shown.end.max(at + 1);
        if let Place::At(spot) = &self.place
            && spot.scrolls.len() > 1
            && let Some((_, way)) = self.way(spot)
        {
            for top in way {
                let passed = self.in_view(at, top);
                needed = needed.start.min(passed.start)..needed.end.max(passed.end);
            }
        }
        needed
    }

    /// The numbers, among all the rows not measured, of those in `rows`.
    fn pending_in(&self, rows: &Range<usize>) -> Range<usize> {
        self.rows.count_before(rows.start, Among::Pending)..self.rows.count_before(rows.end, Among::Pending)
    }

    /// Whether all that shows is measured.
    fn is_settled(&self) -> bool {
        self.view > 0.0 && self.placed().is_some_and(|(at, top)| self.pending_in(&self.needed(at, top)).is_empty())
    }

    /// Gives `each` the rows at `range` with their tops and extents, but for those of extent 0; if there are no others, the
    /// first.
    fn walk(&self, placed: (usize, f64), range: &Range<usize>, mut each: impl FnMut(usize, f64, f32)) {
        let mut row = range.start;
        if self.extents.extent(row) <= 0.0 {
            row = Some(self.extents.row_from(row, 0.0)).filter(|shown| *shown < range.end).unwrap_or(row);
        }
        let mut top = self.top_of(placed, row);
        while row < range.end {
            let extent = self.extents.extent(row);
            each(row, top, extent);
            top += f64::from(extent);
            row = self.extents.row_from(row, f64::from(extent)).max(row + 1);
        }
    }

    /// The position by those of `rows` that are in view, the one the person acts on and then the ones that cover more of it
    /// first.
    fn spot_at(&self, at: usize, top: f64, rows: &Range<usize>) -> Spot<K> {
        let (area, mut shown) = (self.area(), Vec::new());
        let view = self.in_view(at, top);
        self.walk((at, top), &(view.start.max(rows.start)..view.end.min(rows.end)), |row, top, extent| {
            // Those under the insets last: they may come out as the insets change.
            let covers = (top + f64::from(extent)).min(area) - top.max(0.0);
            shown.push((covers.max(0.0), row, Edge::at(top, extent)));
        });
        if shown.is_empty() {
            shown.push((0.0, at, Edge::at(top, self.extents.extent(at))));
        }
        shown.sort_by(|a, b| b.0.total_cmp(&a.0));
        if let Some(acting) = self.held_row().and_then(|key| self.index_of(key))
            && let Some(nth) = shown.iter().position(|(covers, row, _)| *row == acting && *covers > 0.0)
        {
            shown[..=nth].rotate_right(1);
        }
        let first = shown.first().map(|(_, row, edge)| (*row, *edge));
        let rows: Vec<(K, Edge)> = shown.into_iter().filter_map(|(_, row, edge)| Some((self.key_at(row)?.clone(), edge))).collect();
        let unread = first.filter(|_| rows.is_empty());
        Spot { rows, unread, gap: None, scrolls: Vec::new() }
    }

    /// The position named by the row at `row`.
    fn spot_of(&self, row: usize, edge: Edge) -> Spot<K> {
        match self.key_at(row) {
            Some(key) => Spot::of(key.clone(), edge),
            None => Spot { rows: Vec::new(), unread: Some((row, edge)), gap: None, scrolls: Vec::new() },
        }
    }

    /// The position as named by rows.
    fn spot(&self) -> Option<Spot<K>> {
        let (at, edge) = match &self.place {
            Place::At(spot) => return Some(spot.clone()),
            Place::Rest(Rest::Start) => (0, Edge::at(0.0, self.extents.extent(0))),
            Place::Rest(Rest::End) => (self.len().checked_sub(1)?, Edge::Bottom),
        };
        Some(self.spot_of(at, edge))
    }

    /// The person moves the view to `spot`.
    fn move_to(&mut self, spot: Spot<K>, toward: Option<Rest>) {
        if let Place::Rest(rest) = self.place {
            self.was = Some(rest);
        }
        (self.place, self.origin, self.aim, self.sought) = (Place::At(spot), None, None, None);
        (self.moved, self.toward, self.acting, self.landing) = (true, toward, None, None);
    }

    /// The person moves the view to an end of the content, where it stays.
    fn stay(&mut self, rest: Rest) {
        (self.place, self.origin, self.aim, self.sought) = (Place::Rest(rest), None, None, None);
        (self.moved, self.toward, self.was, self.acting, self.landing) = (true, None, None, None, None);
    }

    /// Goes back to what was painted before the width or the view changed, if the rows still lie as they do from there; at
    /// another width only while the row held then shows, as it is the one that will stay.
    fn take_origin(&mut self, only_shown: bool) {
        if !self.is_settled() || !matches!(self.place, Place::At(_)) {
            return;
        }
        let Some(origin) = self.origin.take() else { return };
        if let (Some(now), Some((at, top))) = (self.placed(), self.placed_by(&origin))
            && self.top_of(now, at) == top
            && (!only_shown || (top < self.area() && top + f64::from(self.extents.extent(at)) > 0.0))
        {
            let mut spot = origin.clone();
            for (key, edge) in &mut spot.rows {
                if let Edge::Top { last, reflow, .. } = edge
                    && let Some(at) = self.index_of(key).filter(|at| self.is_measured(*at))
                {
                    (*last, *reflow) = (f64::from(self.extents.extent(at)), false);
                }
            }
            (self.place, self.origin) = (Place::At(spot), Some(origin));
        }
    }

    /// Knows where the row to reveal at the nearer edge goes once the rows in view are measured.
    fn decide_aim(&mut self) {
        if self.aim.is_some() && self.is_settled() {
            self.take_aim();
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
        self.move_to(Spot::of(key.clone(), Edge::Aligned(align)), None);
        self.landing = Some((key, align));
    }

    /// Takes what shows now for the position, if it is known: at a paint and before and after a move of the person. No other
    /// change does, so that what several of them do in between leaves no trace.
    fn commit(&mut self) {
        let Some((at, top)) = self.placed().filter(|_| self.is_settled()) else { return };
        let (toward, was) = (self.toward.take(), self.was.take());
        let reached = match toward {
            Some(Rest::End) if self.end_anchored && top <= self.end_top(at) => toward,
            Some(Rest::Start) if self.start_anchored && self.offset_of((at, top)) <= 0.0 => toward,
            _ => None,
        };
        if let Some(rest) = was.filter(|_| self.fits()).or(reached) {
            (self.place, self.origin) = (Place::Rest(rest), None);
            return;
        }
        if !self.stays() {
            let spot = self.spot_at(at, top, &(0..self.len()));
            self.origin.get_or_insert_with(|| spot.clone());
            self.acting.take_if(|acting| spot.rows.first().is_none_or(|(key, _)| *key != acting.key));
            self.place = Place::At(spot);
        }
    }

    /// Takes the known rows at `rows` for the position, while others in view are not measured. Whether the last move came
    /// to an end of the content is left for when they are, and what a change of the width goes back to stays, as in `commit`.
    fn commit_known(&mut self, rows: Range<usize>) {
        if let Some((at, top)) = self.placed().filter(|_| !self.stays()) {
            self.place = Place::At(self.spot_at(at, top, &rows));
        }
    }

    /// Whether the list keeps an end of the content in place.
    fn stays(&self) -> bool {
        match self.place {
            Place::Rest(Rest::Start) => self.start_attached || self.start_anchored,
            Place::Rest(Rest::End) => true,
            Place::At(_) => false,
        }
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

/// A guess that a row can have.
fn guessed(guess: f32) -> f32 {
    if guess > 0.0 { guess } else { LEAST_GUESS }
}

/// `value` in whole steps.
fn to_step(value: f64) -> f64 {
    (value * STEPS_PER_POINT).round() / STEPS_PER_POINT
}

/// A length in whole steps; 0 for a number that is not one.
fn length(value: f64) -> f64 {
    if value.is_finite() { to_step(value.max(0.0)) } else { 0.0 }
}
