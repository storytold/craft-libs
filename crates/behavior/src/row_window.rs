//! `RowWindow`: a `ListWindow` joined to the source its rows come from, for a view that builds only the rows near it.

use crate::extent_cache::{ExtentKey, MeasuredExtent, MemoryExtentCache, SharedExtentCache};
use crate::extent_index::{ExtentIndex, stored};
use crate::item_source::{ItemSource, RowExtent};
use crate::list_window::{BuiltRows, ListWindow, MeasureResult, Measurement, RowEntry, SavedPosition, WindowRows};
use crate::row_plan::{ContentHash, Reliance};
use std::hash::Hash;
use std::ops::Range;

/// The heights kept for each of the last widths: about 1 MB a width.
const KEPT_ROWS: usize = 10_000;
const KEPT_KEYS: usize = 4;
/// The rows a frame measures by itself.
const BUDGET: usize = 4;
/// How long, in seconds, the last frame stays on screen instead of placeholders: shorter than a person sees as a wait, and
/// long enough for rows that are measured in a frame or a few.
const HOLD: f64 = 0.12;
/// The most rounds of giving heights in a frame. Each gives one row its height at least, and nearly always all in view.
const MOST_ROUNDS: usize = 64;
/// The most placeholders drawn.
const MOST_PLACEHOLDERS: usize = 256;
/// The rounds in which work is looked for among rows whose heights are known after all.
const WORK_ROUNDS: usize = 8;

/// What a [`RowWindow`] shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Showing {
    /// Every row in view.
    Rows,
    /// What was painted last, until the rows in view are measured.
    Held,
    /// Placeholders where rows are not measured, beside the rows whose places are known.
    Placeholders,
}

/// Room for a row whose height is not known yet.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Placeholder {
    /// The position of the row, for example to vary the drawing.
    pub at: usize,
    /// Its top edge from the view's top edge, in points.
    pub top: f64,
    /// How high the row is guessed to be.
    pub extent: f32,
}

/// What to paint in a frame, from [`RowWindow::arrange`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Arranged<K> {
    /// What this shows.
    pub showing: Showing,
    /// The heights that place the rows, one for each entry of the source. The top of row `at` in the view is
    /// `extents.start(at) - offset`.
    pub extents: ExtentIndex,
    /// How far the content is scrolled by those heights; below 0 where it starts below the view's top edge.
    pub offset: f64,
    /// The width the rows are laid out in.
    pub width: f32,
    /// The positions of the rows to build, ascending: those in view and in the overscan.
    pub rows: Vec<usize>,
    /// Where to draw a placeholder, from the top down.
    pub placeholders: Vec<Placeholder>,
    /// When to arrange again although nothing else happens, on the clock given to `arrange`.
    pub wake: Option<f64>,
    built: Option<BuiltRows<K>>,
}

/// The frame painted last.
#[derive(Clone, Debug)]
struct Frame<K> {
    /// Each row with its top in the view and its extent.
    rows: Vec<(K, f64, f32)>,
    placeholders: Vec<Placeholder>,
    width: f32,
}

/// Rows to measure, from [`RowWindow::take_work`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowWork<K> {
    /// What to lay the rows out by.
    pub extent_key: ExtentKey,
    /// The rows.
    pub keys: Vec<K>,
    /// Whether there may be more. If not, ask again after the next change of the list or the view.
    pub more: bool,
    epoch: u64,
}

/// The scroll position of a collection of very many rows of any height, with what the rows are measured for: the state
/// that the app keeps for a list, a log or a conversation whose rows are measured late.
///
/// The model is the [`ListWindow`] in it. This adds the source: which heights are known, which are not, and what to paint
/// meanwhile. A frame calls [`arrange`](Self::arrange), builds the rows it gives and calls [`painted`](Self::painted).
/// Between frames a worker takes [`take_work`](Self::take_work) and gives its results to [`answer`](Self::answer).
///
/// A frame looks at the rows near the view only, however long the list is. For that the app tells the list of every change:
/// after it added, removed or moved entries, [`splice`](ListWindow::splice) on [`list_mut`](Self::list_mut), and
/// [`rekey`](ListWindow::rekey) for a new key. Two changes are noticed without that. Where the keys or the number of entries
/// are not those of the source, the list is brought in line with one pass over all entries, as it is when it is filled at
/// first. And an entry near the view whose [`content`](ItemSource::content) or exact [`extent`](ItemSource::extent) is
/// another than before is measured again, but for one that was given the height 0: use
/// [`mark_pending`](ListWindow::mark_pending) for a row that is folded away and comes back. The keys of the source must be
/// unique: of two entries with the same key the list has only the first, and shows others at the wrong places.
///
/// When a font comes that a text may need, the key changes in its [`faces`](ExtentKey::faces) only. The rows that rest on
/// them ([`MeasuredExtent::reliance`]) are then measured again, and all others keep their heights.
///
/// A clone is cheap, and shares the memory of heights.
#[derive(Clone, Debug)]
pub struct RowWindow<K> {
    list: ListWindow<K>,
    key: Option<ExtentKey>,
    memory: SharedExtentCache,
    budget: usize,
    /// When rows were measured in a frame last, and how many.
    measured: Option<(f64, usize)>,
    frame: Option<Frame<K>>,
    /// Since when rows in view wait for their heights.
    waits_since: Option<f64>,
    /// The number of entries of a source that has a key twice, which no pass brings in line.
    uneven: Option<usize>,
    /// Where the thumb was pressed, and where the list was then.
    press: Option<(f64, Option<SavedPosition<K>>)>,
}

impl<K: Clone + Eq + Hash> RowWindow<K> {
    /// The rows of `list`, which may be empty: it is filled from the source.
    pub fn new(list: ListWindow<K>) -> Self {
        Self {
            list,
            key: None,
            memory: SharedExtentCache::new(MemoryExtentCache::new(KEPT_ROWS, KEPT_KEYS)),
            budget: BUDGET,
            measured: None,
            frame: None,
            waits_since: None,
            uneven: None,
            press: None,
        }
    }

    /// Keeps the heights of rows in `memory`, for example one that was saved. Without this it keeps 10,000 rows at each of
    /// the last four widths.
    #[must_use]
    pub fn memory(mut self, memory: MemoryExtentCache) -> Self {
        self.memory = SharedExtentCache::new(memory);
        self
    }

    /// Keeps the heights of rows in `memory`, with all other lists that do.
    #[must_use]
    pub fn shared_memory(mut self, memory: SharedExtentCache) -> Self {
        self.memory = memory;
        self
    }

    /// Lets a frame measure up to `rows` rows by itself ([`ItemSource::measure_extent`]), 4 if this is not called. More
    /// rows make a slow frame; 0 leaves all to a worker.
    #[must_use]
    pub fn budget(mut self, rows: usize) -> Self {
        self.budget = rows;
        self
    }

    /// The list: where it is scrolled to, and which rows it has.
    pub fn list(&self) -> &ListWindow<K> {
        &self.list
    }

    /// The list, to scroll it and to tell it of changes.
    pub fn list_mut(&mut self) -> &mut ListWindow<K> {
        &mut self.list
    }

    /// What the rows are laid out by; `None` before the first [`arrange`](Self::arrange).
    pub fn extent_key(&self) -> Option<ExtentKey> {
        self.key
    }

    /// Whether what is on screen waits for rows to be measured.
    pub fn is_busy(&self) -> bool {
        self.waits_since.is_some()
    }

    /// The height of entry `at`, if nothing has to be measured for it, and what it is for.
    fn known(&self, source: &(impl ItemSource<K> + ?Sized), at: usize, key: &ExtentKey) -> Result<Measurement, f32> {
        let guess = match source.extent(at, key) {
            RowExtent::Exact(extent) => return Ok(Measurement::new(extent, stamp(source.content(at)))),
            RowExtent::Pending { guess } => guess,
        };
        let content = source.content(at).ok_or(guess)?;
        self.memory.find(content, key).map(|extent| measurement(extent, Some(content))).ok_or(guess)
    }

    /// Makes the list one of the entries of the source, through a pass over both.
    fn align(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey) {
        let (old, new) = (self.list.len(), source.len());
        let same = |from: usize, to: usize| self.list.key_at(from).is_some_and(|listed| *listed == source.key(to));
        let first = (0..old.min(new)).take_while(|&at| same(at, at)).count();
        let last = (1..=old.min(new) - first).take_while(|back| same(old - back, new - back)).count();
        let entries: Vec<RowEntry<K>> = (first..new - last)
            .map(|at| match self.known(source, at, key) {
                Ok(measured) => RowEntry::measured(source.key(at), &measured),
                Err(guess) => RowEntry::pending(source.key(at), guess),
            })
            .collect();
        self.list.splice(first..old - last, entries);
        self.uneven = (self.list.len() != new).then_some(new);
    }

    /// Whether the entry at position `at` of the list is another one in the source.
    fn differs(&self, source: &(impl ItemSource<K> + ?Sized), at: usize) -> bool {
        self.uneven.is_none() && self.list.key_at(at).is_some_and(|key| at >= source.len() || *key != source.key(at))
    }

    /// Gives the rows near the view the heights that are known, and measures as many of the others as the budget allows.
    /// Whether it had to stop for that.
    fn settle(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, now: f64) -> bool {
        if self.list.len() != source.len() && self.uneven != Some(source.len()) {
            self.align(source, key);
        }
        // A second call in a frame goes on with what the first left.
        let mut left = self.budget.saturating_sub(self.measured.filter(|(at, _)| *at == now).map_or(0, |(_, rows)| rows));
        let mut aligned = false;
        for _ in 0..MOST_ROUNDS {
            let (keys, placed) = match self.list.window() {
                WindowRows::Ready { rows, work } => (work.keys, rows.rows),
                WindowRows::NotReady { work, known, .. } => (work.keys, known.rows),
            };
            let near = placed.iter().map(|row| &row.key).chain(&keys);
            if !aligned && near.filter_map(|key| self.list.index_of(key)).any(|at| self.differs(source, at)) {
                self.align(source, key);
                aligned = true;
                continue;
            }
            let mut changed = false;
            for row in &placed {
                let Some(at) = self.list.index_of(&row.key).filter(|at| *at < source.len()) else { continue };
                match source.extent(at, key) {
                    RowExtent::Exact(extent) if stored(extent) != row.extent => {
                        self.list.set_extent(&row.key, Measurement::new(extent, stamp(source.content(at))));
                        changed = true;
                    }
                    RowExtent::Pending { .. } if stamp(source.content(at)) != row.stamp => {
                        self.list.mark_pending([&row.key]);
                        changed = true;
                    }
                    _ => {}
                }
            }
            for row in &keys {
                let Some(at) = self.list.index_of(row).filter(|at| *at < source.len()) else { continue };
                let measured = self.known(source, at, key).ok().or_else(|| {
                    let extent = (left > 0).then(|| source.measure_extent(at, key)).flatten()?;
                    left -= 1;
                    let content = source.content(at);
                    if let Some(content) = content {
                        self.memory.remember(content, key, extent);
                    }
                    Some(measurement(extent, content))
                });
                if let Some(measured) = measured {
                    self.list.set_extent(row, measured);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.measured = Some((now, self.budget.saturating_sub(left)));
        // With budget left, all that the source can measure is measured.
        left == 0 && self.budget > 0
    }

    /// What to paint in a view `view` points high, of rows laid out by `key`, at `now` seconds on any clock that only goes
    /// forward. It changes nothing on screen by itself, and can be called again in a frame, after a scroll in it.
    pub fn arrange(&mut self, source: &(impl ItemSource<K> + ?Sized), key: ExtentKey, view: f32, now: f64) -> Arranged<K> {
        if self.key != Some(key) {
            match self.key {
                Some(before) if same_but_faces(&before, &key) && before.faces.keep(Reliance::Loaded, &key.faces) => {
                    self.list.mark_provisional_pending();
                }
                Some(_) => self.list.mark_all_pending(),
                None => {}
            }
            self.key = Some(key);
        }
        if self.list.view() != f64::from(view) {
            self.list.set_view(f64::from(view));
        }
        let ran_out = self.settle(source, &key, now);

        let (known, gaps, moved, last_shows) = match self.list.window() {
            WindowRows::Ready { rows, .. } => {
                self.waits_since = None;
                return self.place(Showing::Rows, rows, Vec::new(), None);
            }
            WindowRows::NotReady { known, gaps, moved, last_shows, .. } => (known, gaps, moved, last_shows),
        };
        let since = *self.waits_since.get_or_insert(now);
        // While rows are left that the source can measure by itself, the next frame goes on with them.
        let again = ran_out.then_some(now);
        let is_skeleton = self.frame.as_ref().is_some_and(|frame| frame.rows.is_empty());
        let waits = known.rows.is_empty() && last_shows && !is_skeleton && now < since + HOLD;
        if (!moved || waits)
            && let Some(mut held) = self.held()
        {
            held.wake = again.or((moved && waits).then_some(since + HOLD));
            return held;
        }
        let placeholders =
            gaps.iter().flat_map(|gap| self.placeholders(gap.range.clone(), gap.top, f64::from(view))).take(MOST_PLACEHOLDERS).collect();
        self.place(Showing::Placeholders, known, placeholders, again)
    }

    /// The rows of `built` by the heights of the list.
    fn place(&self, showing: Showing, built: BuiltRows<K>, placeholders: Vec<Placeholder>, wake: Option<f64>) -> Arranged<K> {
        let extents = self.list.extents().clone();
        let rows: Vec<usize> = built.rows.iter().filter_map(|row| self.list.index_of(&row.key)).collect();
        let offset = match (rows.first(), built.rows.first(), placeholders.first()) {
            (Some(&at), Some(row), _) => extents.start(at) - row.top,
            (_, _, Some(first)) => extents.start(first.at) - first.top,
            _ => self.list.offset(),
        };
        let width = self.key.map_or(0.0, |key| key.width());
        Arranged { showing, extents, offset, width, rows, placeholders, wake, built: Some(built) }
    }

    /// The rows at `range`, the first of which starts at `top`, that lie in the view.
    fn placeholders(&self, range: Range<usize>, top: f64, view: f64) -> Vec<Placeholder> {
        let extents = self.list.extents();
        let mut found = Vec::new();
        let mut at = extents.row_from(range.start, (-top).max(0.0)).max(range.start);
        while at < range.end && found.len() < MOST_PLACEHOLDERS {
            let row = Placeholder { at, top: top + extents.distance(range.start, at), extent: extents.extent(at) };
            if row.top >= view {
                break;
            }
            // The next row that is not folded away.
            at = extents.row_from(at, f64::from(row.extent)).max(at + 1);
            if row.extent > 0.0 {
                found.push(row);
            }
        }
        found
    }

    /// The last frame again, as far as its rows are still there: at the places and in the size it had.
    fn held(&self) -> Option<Arranged<K>> {
        let frame = self.frame.as_ref()?;
        let mut extents = self.list.extents().clone();
        let mut rows: Vec<(usize, f64, f32)> = Vec::new();
        for (key, top, extent) in &frame.rows {
            // Rows that came to lie above one before them wait for the next frame.
            let Some(at) = self.list.index_of(key).filter(|at| rows.last().is_none_or(|last| last.0 < *at)) else { continue };
            if let Some((above, start, _)) = rows.last().copied() {
                // What came between two rows does not show yet, and where one is gone its room stays.
                extents.splice(above + 1..at, std::iter::repeat_n(0.0, at - above - 1));
                extents.set(above, (top - start) as f32);
            }
            extents.set(at, *extent);
            rows.push((at, *top, *extent));
        }
        let offset = match (rows.first(), frame.placeholders.is_empty()) {
            (Some(&(at, top, _)), _) => extents.start(at) - top,
            (None, false) => self.list.offset(),
            (None, true) => return None,
        };
        let rows = rows.iter().map(|row| row.0).collect();
        let placeholders = frame.placeholders.clone();
        Some(Arranged { showing: Showing::Held, extents, offset, width: frame.width, rows, placeholders, wake: None, built: None })
    }

    /// `arranged` is on screen now. Call it once for each frame that is really shown, with what the last call of
    /// [`arrange`](Self::arrange) gave. False if the list was changed since and shows something else.
    pub fn painted(&mut self, arranged: &Arranged<K>) -> bool {
        let Some(built) = &arranged.built else { return true };
        // Without a known row the list has nothing to hold on to, and keeps the place it was sent to.
        let is_known = self.list.painted(built) || (built.rows.is_empty() && arranged.showing == Showing::Placeholders);
        if is_known {
            let rows = built.rows.iter().map(|row| (row.key.clone(), row.top, row.extent)).collect();
            self.frame = Some(Frame { rows, placeholders: arranged.placeholders.clone(), width: arranged.width });
        }
        is_known
    }

    /// The offset at which `arranged` shows the row that is painted now at `y` points below the view's top edge where the
    /// person sees it. A press lands on what was on screen, not on what this frame shows. `None` if nothing painted is left
    /// there.
    pub fn seen_offset(&self, arranged: &Arranged<K>, y: f64) -> Option<f64> {
        let rows = &self.frame.as_ref()?.rows;
        let place = |(key, top, _): &(K, f64, f32)| Some(arranged.extents.start(self.list.index_of(key)?) - top);
        let under = rows.partition_point(|row| row.1 <= y);
        rows[..under].iter().rev().find_map(place).or_else(|| rows[under..].iter().find_map(place))
    }

    /// Up to `most` rows to measure, those in view first and then those nearest to it. Rows whose heights are known after
    /// all get them here and are not given out. A row is given once: call [`ListWindow::forget_work`] if the work is given
    /// up. `None` before the first [`arrange`](Self::arrange), when the width is not known.
    pub fn take_work(&mut self, source: &(impl ItemSource<K> + ?Sized), most: usize) -> Option<RowWork<K>> {
        let extent_key = self.key?;
        let mut work = RowWork { extent_key, keys: Vec::new(), more: false, epoch: 0 };
        for _ in 0..WORK_ROUNDS {
            let wanted = most - work.keys.len();
            if wanted == 0 {
                break;
            }
            let taken = self.list.take_measure_work(wanted);
            work.more = taken.keys.len() == wanted;
            for key in taken.keys {
                let known = self.list.index_of(&key).filter(|at| *at < source.len() && !self.differs(source, *at));
                match known.and_then(|at| self.known(source, at, &extent_key).ok()) {
                    Some(measured) => {
                        self.list.set_extent(&key, measured.answers(taken.epoch));
                    }
                    None => work.keys.push(key),
                }
            }
            work.epoch = taken.epoch;
            if !work.more {
                break;
            }
        }
        Some(work)
    }

    /// The row `key` of `work` is `extent` points high, with what it shows if the source says that
    /// ([`ItemSource::content`]), as it was when it was measured. An answer that comes after the row or the width changed is
    /// stale; it is still remembered for when they change back. So is one that rests on the faces of the work, after others
    /// came: the row is then given out again.
    pub fn answer(&mut self, work: &RowWork<K>, key: &K, content: Option<ContentHash>, extent: impl Into<MeasuredExtent>) -> MeasureResult {
        let extent = extent.into();
        if let Some(content) = content {
            self.memory.remember(content, &work.extent_key, extent);
        }
        let Some(now) = self.key.filter(|now| same_but_faces(&work.extent_key, now)) else { return MeasureResult::Stale };
        if !work.extent_key.faces.keep(extent.reliance, &now.faces) {
            if self.list.stamp(key).is_none() {
                self.list.mark_pending([key]);
            }
            return MeasureResult::Stale;
        }
        self.list.set_extent(key, measurement(extent, content).answers(work.epoch))
    }

    /// The person takes hold of the scroll bar's thumb.
    pub fn press_thumb(&mut self) {
        self.press = Some((self.list.thumb().0, self.list.position()));
        self.list.thumb_press();
    }

    /// The held thumb is `by` of its way from where it was pressed.
    pub fn drag_thumb(&mut self, by: f64) {
        if self.press.is_none() {
            self.press_thumb();
        }
        if let Some((from, _)) = &self.press {
            self.list.thumb_drag_to(from + by);
        }
    }

    /// The person lets go of the thumb; or gives the drag up, if `cancelled`, and the list goes back to where it was.
    pub fn release_thumb(&mut self, cancelled: bool) {
        let Some((_, position)) = self.press.take() else { return };
        self.list.thumb_release();
        if let Some(position) = position.filter(|_| cancelled) {
            self.list.restore(&position);
        }
    }

    /// Whether the person holds the thumb.
    pub fn is_thumb_held(&self) -> bool {
        self.press.is_some()
    }
}

/// Whether rows are laid out alike by both keys, but for the faces at hand.
fn same_but_faces(one: &ExtentKey, other: &ExtentKey) -> bool {
    one.faces(other.faces) == *other
}

/// What the list keeps of a row that shows `content`.
fn measurement(measured: MeasuredExtent, content: Option<ContentHash>) -> Measurement {
    let kept = Measurement::new(measured.extent, stamp(content));
    if measured.reliance == Reliance::Open { kept.provisional() } else { kept }
}

/// What a row is measured for, as the list keeps it.
fn stamp(content: Option<ContentHash>) -> u64 {
    content.map_or(0, |content| (content.0 >> 64) as u64 ^ content.0 as u64)
}
