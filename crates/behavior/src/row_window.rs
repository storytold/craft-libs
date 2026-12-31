//! `RowWindow`: a `ListWindow` joined to the source its rows come from, for a view that builds only the rows near it.

use crate::extent_cache::{ExtentKey, MeasuredExtent, MemoryExtentCache, SharedExtentCache};
use crate::extent_index::{ExtentIndex, stored};
use crate::item_source::{ItemSource, RowExtent};
use crate::list_window::{BuiltRows, ListWindow, MeasureResult, Measurement, RevealAlign, RowEntry, SavedPosition, WindowRows};
use crate::row_plan::{ContentHash, Reliance};
use std::hash::Hash;
use std::ops::Range;

/// The heights kept for each of the last widths: about 1 MB a width.
const KEPT_ROWS: usize = 10_000;
const KEPT_KEYS: usize = 4;
/// The rows near the view that a frame measures by itself.
const BUDGET: usize = 4;
/// The most rows in view that a frame measures. A view has a dozen; a scroll can pass some more.
const MOST_IN_FRAME: usize = 256;
/// How long, in seconds, and for how many frames the last frame stays on screen instead of placeholders: shorter than a
/// person sees as a wait, and long enough for a worker that answers in a frame or a few.
const HOLD: f64 = 0.12;
const MOST_HELD: u32 = 8;
/// The most rounds of giving heights in a frame. Each gives one row its height at least, and nearly always all in view.
const MOST_ROUNDS: usize = 64;
/// The most rows whose keys are read in a round.
const MOST_READ: usize = 1024;
/// The most placeholders drawn.
const MOST_PLACEHOLDERS: usize = 256;
/// The most rows whose heights turn out to be known while work is looked for.
const MOST_KNOWN: usize = 512;
/// Up to this many rows are read at once where they come; of more, each is read when it is needed.
const READ_AT_ONCE: usize = 256;
/// The rows looked at for how high the rows that are not read are.
const GUESSES: usize = 16;

/// What a [`RowWindow`] shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Showing {
    /// Every row in view.
    Rows,
    /// What was painted last, until the rows in view are measured: for a few frames, and then placeholders.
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
    /// The positions of rows in view that the source does not measure in a frame. Whoever can measure them now gives each to
    /// [`RowWindow::set_measured`] and arranges again, before anything of this is painted.
    pub unmeasured: Vec<usize>,
    /// When to arrange again although nothing else happens, on the clock given to `arrange`.
    pub wake: Option<f64>,
    built: Option<BuiltRows<K>>,
}

/// The frame painted last.
#[derive(Clone, Debug)]
struct Frame<K> {
    /// Each row with its top in the view and its extent.
    rows: Vec<(K, f64, f32)>,
    has_placeholders: bool,
    width: f32,
}

/// A row to measure.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WorkRow<K> {
    /// The row.
    pub key: K,
    /// Its position when the work was taken.
    pub at: usize,
    /// What it showed then, if the source says that: what the height that is measured for it belongs to.
    pub content: Option<ContentHash>,
}

/// Rows to measure, from [`RowWindow::take_work`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RowWork<K> {
    /// What to lay the rows out by.
    pub extent_key: ExtentKey,
    /// The rows. Measure each as it is when the work is taken.
    pub rows: Vec<WorkRow<K>>,
    /// Whether there may be more. If not, ask again after the next change of the list or the view.
    pub more: bool,
    epoch: u64,
}

/// What a frame measured so far.
#[derive(Clone, Copy, Debug)]
struct Spent {
    now: f64,
    in_view: usize,
    near: usize,
}

/// The scroll position of a collection of very many rows of any height, with what the rows are measured for: the state
/// that the app keeps for a list, a log or a conversation whose rows are measured late.
///
/// The model is the [`ListWindow`] in it. This adds the source: which heights are known, which are not, and what to paint
/// meanwhile. A frame calls [`arrange`](Self::arrange), builds the rows it gives and calls [`painted`](Self::painted).
/// Between frames a worker takes [`take_work`](Self::take_work) and gives its results to [`answer`](Self::answer).
///
/// # What is measured when
///
/// Every row in view is measured in the frame that shows it, so a list whose width changes, and a row that grows while it is
/// written, are laid out anew in that frame. The worker measures ahead of the scroll. A placeholder stands only for a row
/// that is [slow](ItemSource::is_slow) or that nobody measures in a frame.
///
/// # Changes of the source
///
/// A frame looks at the rows near the view only, however long the list is: the key of a row is read when the row comes near
/// the view or is measured. [`ListWindow::index_of`] and the methods that take a key therefore know a row only from then on;
/// [`find`](Self::find) asks the source too.
///
/// These changes need no word from the app:
///
/// - Rows were added or removed in one place, as at the end or before the first. The place is found with a few looks at the
///   keys that are known.
/// - An entry shows something else ([`content`](ItemSource::content)), or has another exact [`extent`](ItemSource::extent). It
///   is noticed when the entry is near the view, but for one that was given the height 0: use
///   [`mark_pending`](ListWindow::mark_pending) for a row that is folded away and comes back.
/// - An entry near the view has another key, or changed places with one near it.
///
/// After any other change the list is brought in line, when the view comes near a row that is not the one of the source, with
/// one pass over the keys of all entries: 0.1 s for a million. [`splice`](ListWindow::splice) on [`list_mut`](Self::list_mut)
/// saves that pass.
///
/// The keys of the source must be unique: of two entries with the same key the list has only the first, and shows others at
/// the wrong places.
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
    /// What the last frame that measured rows measured.
    spent: Option<Spent>,
    frame: Option<Frame<K>>,
    /// Since when rows in view wait for their heights, and the frames that showed an older one since.
    waits_since: Option<f64>,
    held: u32,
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
            spent: None,
            frame: None,
            waits_since: None,
            held: 0,
            uneven: None,
            press: None,
        }
    }

    /// Keeps the heights of rows in `memory`, for example one that was saved. Without this it keeps 10,000 rows at each of
    /// four widths.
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

    /// Lets a frame measure up to `rows` rows by itself that are near the view but not in it
    /// ([`ItemSource::measure_extent`]), 4 if this is not called. Those in view do not count.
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

    /// Goes back to a position as soon as the rows are arranged, also before that was ever done: for a list that opens where
    /// it was left. Where the row is gone nothing moves.
    pub fn restore(&mut self, position: &SavedPosition<K>) {
        if position.following {
            self.list.follow_end();
        } else {
            self.list.restore_later(position.clone());
        }
    }

    /// The position of `key`, from the list or, where it did not read the row yet, from the source.
    pub fn find(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &K) -> Option<usize> {
        if let Some(at) = self.list.index_of(key) {
            return Some(at);
        }
        if !self.list.has_unread() {
            return None;
        }
        let at = source.index_of(key)?;
        if let Some(by) = self.key
            && self.list.len() == source.len()
        {
            self.read(source, at, &by);
        }
        Some(at)
    }

    /// As [`ListWindow::reveal`] for entry `at` of the source, whose key the list may not have read yet. Before the first
    /// [`arrange`](Self::arrange), and where the source changed since the last, the list goes there as it is arranged.
    pub fn reveal_row(&mut self, source: &(impl ItemSource<K> + ?Sized), at: usize, align: RevealAlign) {
        if at >= source.len() {
            return;
        }
        let Some(key) = self.key.filter(|_| self.list.len() == source.len()) else {
            self.list.reveal_later(source.key(at), align);
            return;
        };
        self.read(source, at, &key);
        self.list.reveal(&source.key(at), align);
    }

    /// The height of entry `at`, if nothing has to be measured for it, and what it is for.
    fn known(&self, source: &(impl ItemSource<K> + ?Sized), at: usize, key: &ExtentKey) -> Result<Measurement, f32> {
        let guess = match source.extent(at, key) {
            RowExtent::Exact(extent) => return Ok(given(extent, source.content(at))),
            RowExtent::Pending { guess } => guess,
        };
        let content = source.content(at).ok_or(guess)?;
        self.memory.find(content, key).map(|extent| measurement(extent, Some(content))).ok_or(guess)
    }

    /// Reads the key of the row at `at`. False if the list has the key elsewhere.
    fn read(&mut self, source: &(impl ItemSource<K> + ?Sized), at: usize, key: &ExtentKey) -> bool {
        !self.list.is_unread(at) || self.list.read(at, source.key(at), source.extent(at, key).about())
    }

    /// Reads the keys of the rows at `rows`, and brings the whole list in line if the list has one of them elsewhere.
    fn read_all(&mut self, source: &(impl ItemSource<K> + ?Sized), rows: &[usize], key: &ExtentKey) {
        for &at in rows.iter().filter(|at| **at < source.len()) {
            if !self.read(source, at, key) {
                self.align(source, key);
                return;
            }
        }
    }

    /// About how high the entries at `rows` are, by a few of them.
    fn guess(source: &(impl ItemSource<K> + ?Sized), rows: &Range<usize>, key: &ExtentKey) -> f32 {
        let looked_at: Vec<f32> =
            rows.clone().step_by(rows.len().div_ceil(GUESSES).max(1)).map(|at| source.extent(at, key).about().max(0.0)).collect();
        if looked_at.is_empty() { 0.0 } else { looked_at.iter().sum::<f32>() / looked_at.len() as f32 }
    }

    /// Puts the entries at `new` in place of the rows at `old`. A row the list has keeps what is known of it.
    fn put(&mut self, source: &(impl ItemSource<K> + ?Sized), old: Range<usize>, new: Range<usize>, key: &ExtentKey) {
        if new.len() > READ_AT_ONCE {
            self.list.splice_unread(old, new.len(), Self::guess(source, &new, key));
            return;
        }
        let entry = |at: usize| {
            let row = source.key(at);
            self.list.entry(&row).unwrap_or_else(|| match self.known(source, at, key) {
                Ok(measured) => RowEntry::measured(row, &measured),
                Err(guess) => RowEntry::pending(row, guess),
            })
        };
        let entries: Vec<RowEntry<K>> = new.map(entry).collect();
        self.list.splice(old, entries);
    }

    /// Brings the list to the length of the source by the one stretch of rows that changed: with one change in one place the
    /// known keys before it are at the places they had, and those after it all moved alike.
    fn resize(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey) {
        let (old, new, read) = (self.list.len(), source.len(), self.list.read_rows());
        let is_at = |nth: usize, to: Option<usize>| {
            let at = self.list.nth_read(nth);
            let to = to.filter(|to| *to < new);
            at.zip(to).is_some_and(|(at, to)| self.list.key_at(at).is_some_and(|listed| *listed == source.key(to)))
        };
        let stayed = |nth: usize| is_at(nth, self.list.nth_read(nth));
        let moved = |nth: usize| is_at(nth, self.list.nth_read(nth).and_then(|at| (at + new).checked_sub(old)));
        // The usual cases first: nothing known is after the change, or before it.
        let first = if read == 0 || stayed(read - 1) { read } else { first_where(0..read - 1, |nth| !stayed(nth)) };
        let last = if first == read || !moved(read - 1) { read } else { first_where(first..read - 1, moved) };
        let start = first.checked_sub(1).and_then(|nth| self.list.nth_read(nth)).map_or(0, |at| at + 1);
        let end = if last == read { old } else { self.list.nth_read(last).unwrap_or(old) };
        let Some(until) = (end + new).checked_sub(old).filter(|until| *until >= start) else {
            self.align(source, key);
            return;
        };
        if first == last && end > start {
            // None of the rows there was ever read, so any of them may be the ones that came or went.
            let changed = new.abs_diff(old);
            let (gone, came) = if new < old { (end - changed..end, until..until) } else { (end..end, end..until) };
            self.put(source, gone, came, key);
        } else if first < last && self.would_lose(source, start..end, start..until) {
            self.align(source, key);
        } else {
            self.put(source, start..end, start..until, key);
        }
    }

    /// Whether a row that was painted last and is still in the source would be gone with the entries at `new` in place of the
    /// rows at `old`: where more than one stretch of rows changed, or where `new` is too long to be read at once.
    fn would_lose(&self, source: &(impl ItemSource<K> + ?Sized), old: Range<usize>, new: Range<usize>) -> bool {
        let painted = self.frame.iter().flat_map(|frame| &frame.rows).map(|(key, ..)| key);
        painted
            .filter(|key| self.list.index_of(key).is_some_and(|at| old.contains(&at)))
            .any(|key| source.index_of(key).is_some_and(|at| new.len() > READ_AT_ONCE || !new.contains(&at)))
    }

    /// Makes the list one of the entries of the source, through a pass over both.
    fn align(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey) {
        let (old, new) = (self.list.len(), source.len());
        let same = |from: usize, to: usize| self.list.key_at(from).is_some_and(|listed| *listed == source.key(to));
        let first = (0..old.min(new)).take_while(|&at| same(at, at)).count();
        let last = (1..=old.min(new) - first).take_while(|back| same(old - back, new - back)).count();
        let guess = Self::guess(source, &(first..new - last), key);
        let entry = |at: usize| {
            let row = source.key(at);
            self.list.entry(&row).unwrap_or_else(|| RowEntry::pending(row, guess))
        };
        let entries: Vec<RowEntry<K>> = (first..new - last).map(entry).collect();
        self.list.splice(first..old - last, entries);
        self.uneven = (self.list.len() != new).then_some(new);
    }

    /// Brings the rows around those at `rows`, which are not the ones of the source, in line, if that is a change of these
    /// rows only.
    fn align_near(&mut self, source: &(impl ItemSource<K> + ?Sized), rows: &[usize], key: &ExtentKey) {
        let (Some(first), Some(last)) = (rows.iter().min(), rows.iter().max()) else { return };
        let (mut start, mut end) = (*first, last + 1);
        while start > 0 && end - start <= READ_AT_ONCE && self.differs(source, start - 1) {
            start -= 1;
        }
        while end - start <= READ_AT_ONCE && self.differs(source, end) {
            end += 1;
        }
        if end - start <= READ_AT_ONCE {
            self.put(source, start..end, start..end, key);
        }
    }

    /// Whether the entry at position `at` of the list is another one in the source.
    fn differs(&self, source: &(impl ItemSource<K> + ?Sized), at: usize) -> bool {
        self.uneven.is_none() && self.list.key_at(at).is_some_and(|key| at >= source.len() || *key != source.key(at))
    }

    /// Gives the list as many rows as the source has, and goes to the row that a move to an unknown key waits for.
    fn follow_source(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey) {
        if self.list.len() != source.len() && self.uneven != Some(source.len()) {
            self.uneven = None;
            self.resize(source, key);
            if self.list.len() != source.len() {
                self.align(source, key);
            }
        }
        if let Some(sought) = self.list.sought().cloned() {
            self.find(source, &sought);
            self.list.go_to_sought();
        }
    }

    /// Gives the rows near the view the heights that are known, and measures those in view, and as many of the others as the
    /// budget allows. The rows in view that the source does not measure, and whether the frame had to stop before all were.
    fn settle(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, now: f64) -> (Vec<usize>, bool) {
        self.follow_source(source, key);
        // A second call in a frame goes on with what the first left.
        let mut spent = self.spent.filter(|spent| spent.now == now).unwrap_or(Spent { now, in_view: 0, near: 0 });
        let (mut aligned, mut unmeasured) = (0, Vec::new());
        for _ in 0..MOST_ROUNDS {
            let unread = self.list.unread_near(MOST_READ);
            if !unread.is_empty() {
                self.read_all(source, &unread, key);
                continue;
            }
            let (in_view, near, placed) = match self.list.window() {
                WindowRows::Ready { rows, work } => (Vec::new(), work.keys, rows.rows),
                WindowRows::NotReady { work, known, .. } => (work.keys, Vec::new(), known.rows),
            };
            let looked_at = placed.iter().map(|row| &row.key).chain(&in_view).chain(&near);
            let others: Vec<usize> = looked_at.filter_map(|key| self.list.index_of(key)).filter(|at| self.differs(source, *at)).collect();
            if aligned < 2 && !others.is_empty() {
                if aligned == 0 {
                    self.align_near(source, &others, key);
                }
                if aligned == 1 || self.list.len() != source.len() {
                    self.align(source, key);
                }
                aligned += 1;
                continue;
            }
            let mut changed = false;
            for row in &placed {
                let Some(at) = self.list.index_of(&row.key).filter(|at| *at < source.len()) else { continue };
                match source.extent(at, key) {
                    // Also one that is as high as it was measured before: from now on it is the source's.
                    RowExtent::Exact(extent) if stored(extent.extent) != row.extent || !stamp(source.content(at)) != row.stamp => {
                        self.list.set_extent(&row.key, given(extent, source.content(at)));
                        changed = true;
                    }
                    RowExtent::Pending { .. } if stamp(source.content(at)) != row.stamp => {
                        self.list.mark_pending([&row.key]);
                        changed = true;
                    }
                    _ => {}
                }
            }
            unmeasured.clear();
            for (row, shows) in in_view.iter().map(|row| (row, true)).chain(near.iter().map(|row| (row, false))) {
                let Some(at) = self.list.index_of(row).filter(|at| *at < source.len()) else { continue };
                let (count, most) = if shows { (&mut spent.in_view, MOST_IN_FRAME) } else { (&mut spent.near, self.budget) };
                let measured = match self.known(source, at, key) {
                    Ok(known) => Some(known),
                    Err(_) if *count >= most || (source.is_slow(at) && !(shows && self.was_painted(row))) => None,
                    Err(_) => {
                        let measured = source.measure_extent(at, key);
                        match measured {
                            Some(_) => *count += 1,
                            None if shows => unmeasured.push(at),
                            None => {}
                        }
                        measured.map(|extent| self.remember(source.content(at), key, extent))
                    }
                };
                if let Some(measured) = measured {
                    self.list.set_extent(row, measured);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        unmeasured.truncate(MOST_IN_FRAME.saturating_sub(spent.in_view));
        self.spent = Some(spent);
        (unmeasured, spent.in_view >= MOST_IN_FRAME)
    }

    fn was_painted(&self, key: &K) -> bool {
        self.frame.as_ref().is_some_and(|frame| frame.rows.iter().any(|(row, ..)| row == key))
    }

    /// Keeps the height `extent` of a row that shows `content`, for this width.
    fn remember(&self, content: Option<ContentHash>, key: &ExtentKey, extent: MeasuredExtent) -> Measurement {
        if let Some(content) = content {
            self.memory.remember(content, key, extent);
        }
        measurement(extent, content)
    }

    /// Entry `at`, one of [`Arranged::unmeasured`], is `extent` high now, laid out by the key of the last
    /// [`arrange`](Self::arrange). Then arrange again.
    pub fn set_measured(&mut self, source: &(impl ItemSource<K> + ?Sized), at: usize, extent: impl Into<MeasuredExtent>) {
        let Some(key) = self.key.filter(|_| at < source.len()) else { return };
        let measured = self.remember(source.content(at), &key, extent.into());
        self.list.set_extent(&source.key(at), measured);
        if let Some(spent) = &mut self.spent {
            spent.in_view += 1;
        }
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
        let (unmeasured, ran_out) = self.settle(source, &key, now);

        let (known, gaps, moved, last_shows) = match self.list.window() {
            WindowRows::Ready { rows, .. } => {
                (self.waits_since, self.held) = (None, 0);
                return self.place(Showing::Rows, rows, Vec::new(), None);
            }
            WindowRows::NotReady { known, gaps, moved, last_shows, .. } => (known, gaps, moved, last_shows),
        };
        let since = *self.waits_since.get_or_insert(now);
        // While rows are left that the source can measure by itself, the next frame goes on with them.
        let again = ran_out.then_some(now);
        let shows_enough = !moved || (known.rows.is_empty() && last_shows);
        // Placeholders give way to each row as it comes.
        let is_whole = self.frame.as_ref().is_some_and(|frame| !frame.has_placeholders);
        let mut arranged = if shows_enough
            && is_whole
            && now < since + HOLD
            && self.held < MOST_HELD
            && let Some(held) = self.held()
        {
            Arranged { wake: again.or(Some(since + HOLD)), ..held }
        } else {
            let placeholders =
                gaps.iter().flat_map(|gap| self.placeholders(gap.range.clone(), gap.top, f64::from(view))).take(MOST_PLACEHOLDERS).collect();
            self.place(Showing::Placeholders, known, placeholders, again)
        };
        arranged.unmeasured = unmeasured;
        arranged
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
        Arranged { showing, extents, offset, width, rows, placeholders, unmeasured: Vec::new(), wake, built: Some(built) }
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
            if let Some((above, start, height)) = rows.last().copied() {
                // What came between two rows does not show yet, and where one is gone its room stays: as one of those that
                // came, which is not built, or below the row above if none did.
                extents.splice_index(above + 1..at, ExtentIndex::repeated(0.0, at - above - 1));
                let room = (top - start) as f32;
                if above + 1 < at {
                    extents.set(above + 1, room - height);
                } else {
                    extents.set(above, room);
                }
            }
            extents.set(at, *extent);
            rows.push((at, *top, *extent));
        }
        let &(at, top, _) = rows.first()?;
        let offset = extents.start(at) - top;
        let rows = rows.iter().map(|row| row.0).collect();
        let (placeholders, unmeasured) = (Vec::new(), Vec::new());
        Some(Arranged { showing: Showing::Held, extents, offset, width: frame.width, rows, placeholders, unmeasured, wake: None, built: None })
    }

    /// `arranged` is on screen now. Call it once for each frame that is really shown, with what the last call of
    /// [`arrange`](Self::arrange) gave. False if the list was changed since and shows something else.
    pub fn painted(&mut self, arranged: &Arranged<K>) -> bool {
        let Some(built) = &arranged.built else {
            self.held = self.held.saturating_add(1);
            return true;
        };
        // Without a known row the list has nothing to hold on to, and keeps the place it was sent to.
        let is_known = self.list.painted(built) || (built.rows.is_empty() && arranged.showing == Showing::Placeholders);
        if is_known {
            let rows = built.rows.iter().map(|row| (row.key.clone(), row.top, row.extent)).collect();
            self.frame = Some(Frame { rows, has_placeholders: !arranged.placeholders.is_empty(), width: arranged.width });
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
        let mut work = RowWork { extent_key, rows: Vec::new(), more: false, epoch: 0 };
        let mut known = 0;
        let is_even = self.list.len() == source.len() || self.uneven == Some(source.len());
        while known <= MOST_KNOWN && is_even {
            let wanted = most - work.rows.len();
            if wanted == 0 {
                break;
            }
            let next = self.list.wanted(wanted);
            self.read_all(source, &next, &extent_key);
            let taken = self.list.take_measure_work(wanted);
            work.more = taken.keys.len() == wanted;
            work.epoch = taken.epoch;
            for key in taken.keys {
                let Some(at) = self.list.index_of(&key).filter(|at| *at < source.len()) else { continue };
                // What is no more there is brought in line once the view comes near it.
                let measured = if self.differs(source, at) { None } else { Some(self.known(source, at, &extent_key)) };
                match measured {
                    Some(Ok(measured)) => {
                        known += 1;
                        self.list.set_extent(&key, measured.answers(taken.epoch));
                    }
                    Some(Err(_)) => work.rows.push(WorkRow { key, at, content: source.content(at) }),
                    None => known += 1,
                }
            }
            if !work.more {
                break;
            }
        }
        Some(work)
    }

    /// The row `row` of `work` is `extent` points high, as it was when the work was taken. An answer that comes after the row
    /// or the width changed is stale; it is still remembered for when they change back. So is one that rests on the faces of
    /// the work, after others came: the row is then given out again.
    pub fn answer(&mut self, work: &RowWork<K>, row: &WorkRow<K>, extent: impl Into<MeasuredExtent>) -> MeasureResult {
        let extent = extent.into();
        let measured = self.remember(row.content, &work.extent_key, extent);
        let Some(now) = self.key.filter(|now| same_but_faces(&work.extent_key, now)) else { return MeasureResult::Stale };
        if !work.extent_key.faces.keep(extent.reliance, &now.faces) {
            if self.list.stamp(&row.key).is_none() {
                self.list.mark_pending([&row.key]);
            }
            return MeasureResult::Stale;
        }
        self.list.set_extent(&row.key, measured.answers(work.epoch))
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

/// The first of `range` for which `holds` is true, where it is true for all after one; the end of `range` if for none.
fn first_where(range: Range<usize>, holds: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (range.start, range.end);
    while low < high {
        let middle = low + (high - low) / 2;
        if holds(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

/// Whether rows are laid out alike by both keys, but for the faces at hand.
fn same_but_faces(one: &ExtentKey, other: &ExtentKey) -> bool {
    one.faces(other.faces) == *other
}

/// What the list keeps of a row that shows `content`.
fn measurement(measured: MeasuredExtent, content: Option<ContentHash>) -> Measurement {
    stamped(measured, stamp(content))
}

/// As `measurement`, for a height that the source gave. It counts for as long as the source gives it: a row whose height the
/// source does not know any more is not the row it was, whatever it shows.
fn given(measured: MeasuredExtent, content: Option<ContentHash>) -> Measurement {
    stamped(measured, !stamp(content))
}

fn stamped(measured: MeasuredExtent, stamp: u64) -> Measurement {
    let kept = Measurement::new(measured.extent, stamp);
    if measured.reliance == Reliance::Open { kept.provisional() } else { kept }
}

/// What a row is measured for, as the list keeps it.
fn stamp(content: Option<ContentHash>) -> u64 {
    content.map_or(0, ContentHash::stamp)
}
