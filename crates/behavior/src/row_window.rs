//! `RowWindow`: a `ListWindow` joined to the source its rows come from, for a view that builds only the rows near it.

mod changes;
mod faces;

use crate::extent_cache::{ExtentKey, MeasuredExtent, MemoryExtentCache, SharedExtentCache};
use crate::extent_index::{ExtentIndex, stored};
use crate::item_source::{ItemSource, RowExtent};
use crate::list_window::{BuiltRows, ListWindow, MeasureResult, Measurement, PlacedRow, SavedPosition, WindowRows};
use crate::row_plan::{ContentHash, FacesNow, Reliance};
use faces::{FaceWait, HeldBack, Kept};
use std::collections::{HashMap, HashSet};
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
/// How often others are looked at that come into view as rows wait for a face.
const MOST_HELD_BACK: usize = 4;
/// How often the list is brought in line with the source in a frame, at most.
const MOST_ALIGNED: usize = 4;
/// The most rows whose keys are read in a round.
const MOST_READ: usize = 1024;
/// The most placeholders drawn.
const MOST_PLACEHOLDERS: usize = 256;
/// About the most rows whose heights turn out to be known while work is looked for, and how many are looked at at once.
const MOST_KNOWN: usize = 512;
const LOOKED_AT: usize = 32;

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
    /// The positions of the rows to build, ascending: those in view and in the overscan. Lay each out with the faces of the
    /// key, or with its [`earlier_faces`](RowWindow::earlier_faces) if it has some.
    pub rows: Vec<usize>,
    /// Where to draw a placeholder, from the top down.
    pub placeholders: Vec<Placeholder>,
    /// Where to draw a placeholder in what the person opened, as its texts wait for a face: in the room that is new of a row
    /// that is built as it was, and in that of rows that are not built.
    pub opened: Vec<Placeholder>,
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
    /// What each was measured for.
    stamps: Vec<u64>,
    has_placeholders: bool,
    width: f32,
    /// How high the view was.
    view: f64,
    key: Option<ExtentKey>,
    /// The faces at hand then, and the rows that were laid out with others.
    faces: FacesNow,
    earlier: HashMap<K, FacesNow>,
    /// The rows that waited for a face as if they were not there, and with a placeholder in their room.
    absent: HashSet<K>,
    covered: HashSet<K>,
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
/// that is [slow](ItemSource::is_slow) or that nobody measures in a frame, and for a moment for one that waits for a face.
///
/// # Faces that come late
///
/// A face that comes while the list is on screen changes the key in its [`faces`](ExtentKey::faces) only, and with it the
/// heights of the rows that rest on them ([`MeasuredExtent::reliance`]). Nothing that is seen moves by that:
///
/// - A row that is seen when a face comes keeps its height, and is to be painted with the faces it had
///   ([`earlier_faces`](Self::earlier_faces)). Once it is out of the view and the overscan it is measured with the faces at
///   hand. Until then its extent in the [`list`](Self::list) is the one it is painted at, and not the one that a measure of
///   now gives. The same holds however many faces come. It takes the new faces while it is seen only where it is laid out
///   anew anyway: its content changes, or all rows get another width, scale or measure.
/// - A row that is seen and written again, and now needs a face that is on its way, as an answer whose end is in another
///   script, stays as it was painted for as long as a new row would wait, and then shows what was written at once. This is so
///   where the source can still paint it ([`has_painted`](ItemSource::has_painted)); [`shows_earlier`](Self::shows_earlier)
///   names such rows. Where the face takes too long the row shows what it has, and does not wait again. One that the
///   person [opened](Self::act_on) has the room of what it shows now at once, with a placeholder in what is new of it
///   ([`Arranged::opened`]).
/// - A row that would be seen for the first time while a face that it needs is on its way
///   ([`awaited_faces`](ItemSource::awaited_faces)) waits for it: until no face is on its way for it, however many come one
///   after the other, and for one second at most from when it first waited. Then it shows with the faces at hand, and keeps
///   that look as above. All other rows go on meanwhile, and nothing that is seen gives way to it.
///   - Where it is added after the last row of a list that follows its end, or between rows that are seen, it is as if it was
///     not there, and so are the new rows after it. In the [`list`](Self::list) it has the extent 0. It comes when it is
///     ready, as a row that is added then.
///   - Where the person scrolls to it, or the list is shown for the first time, a placeholder stands for it. So it does where
///     the person opened the row before it, and there the rows after it make room at once.
///   - Where it is [revealed](ListWindow::reveal) from so near that a placeholder would push out a row that is seen, it is as if
///     it was not there, and the view goes to it as it comes. So does every reveal land where it was to, whatever height the row
///     turns out to have, unless the person does something else first.
/// - What a row waited for in vain no other row waits for, until the source says that it is another search
///   ([`AwaitedFaces`](crate::AwaitedFaces)).
/// - All other rows that rest on the faces are measured again.
///
/// # Changes of the source
///
/// A frame looks at the rows near the view only, however long the list is: the key of a row is read when the row comes near
/// the view or is measured. [`ListWindow::index_of`] and the methods that take a key therefore know a row only from then on;
/// [`find`](Self::find) asks the source too.
///
/// No change needs a word from the app, and none costs a pass over a long list:
///
/// - Where rows were added or removed in one place, as at the end or before the first, that is found with a few looks at the
///   keys that are known.
/// - Where they were in several places, some hundred rows at most are looked for in the source
///   ([`index_of`](crate::DisplayOrder::index_of), which must be fast for a long source). Heights that are known stay so.
/// - Where that does not suffice, as when the list is filtered or sorted, the rows around the view get their places at once
///   and all others are read as they are needed. A height that is known counts again when its row is read. Until then the
///   scroll bar goes by a guess.
/// - An entry that shows something else ([`content`](ItemSource::content)), has another exact
///   [`extent`](ItemSource::extent) or another key is noticed when it is near the view, but for one that was given the height
///   0: use [`mark_pending`](ListWindow::mark_pending) for a row that is folded away and comes back.
///
/// [`splice`](ListWindow::splice) on [`list_mut`](Self::list_mut) is the fast path: it tells the list what changed, so that it
/// need not look, and leaves every other height as it is.
///
/// The keys of the source must be unique: of two entries with the same key the list has only the first, and shows others at
/// the wrong places.
///
/// A clone is cheap, and shares the memory of heights.
#[derive(Clone, Debug)]
pub struct RowWindow<K> {
    list: ListWindow<K>,
    /// The list before most of its rows had to be read again, for what it knew of them.
    before: Option<ListWindow<K>>,
    key: Option<ExtentKey>,
    /// The rows that are laid out with other faces than those of the key.
    earlier: HashMap<K, FacesNow>,
    /// The rows that wait for a face.
    waits: HashMap<K, FaceWait>,
    /// Those that have no room or a placeholder for it, and that are covered where they lie.
    held_back: HashMap<K, HeldBack>,
    covered: HashSet<K>,
    /// The faces that no row waits for any more.
    given_up: HashSet<u64>,
    /// The rows in view that were written again and are shown as before until their faces are there.
    kept: HashMap<K, Kept>,
    memory: SharedExtentCache,
    budget: usize,
    /// What the last frame that measured rows measured.
    spent: Option<Spent>,
    frame: Option<Frame<K>>,
    /// Since when rows in view wait for their heights, and the frames that showed an older one since.
    waits_since: Option<f64>,
    held: u32,
    /// Whether the last call of `arrange` gave the last frame again.
    is_holding: bool,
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
            before: None,
            key: None,
            earlier: HashMap::new(),
            waits: HashMap::new(),
            held_back: HashMap::new(),
            covered: HashSet::new(),
            given_up: HashSet::new(),
            kept: HashMap::new(),
            memory: SharedExtentCache::new(MemoryExtentCache::new(KEPT_ROWS, KEPT_KEYS)),
            budget: BUDGET,
            spent: None,
            frame: None,
            waits_since: None,
            held: 0,
            is_holding: false,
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

    /// The person did something to the row `key` at `now`, on the clock of [`arrange`](Self::arrange): pressed it or a control in
    /// it. It may open or close the row or a group of rows after it, or change nothing that is laid out, as where it copies a
    /// text. Call it as the last frame is [painted](Self::painted), and nothing by itself comes of it.
    ///
    /// Where the row changes its height within a second, or other rows come directly after it, it stays where it was painted
    /// while it goes on changing, as by [`ListWindow::hold`], and a list that follows its end follows it no more. So it is with
    /// the last row too, where that gets higher. Once what was opened is closed again and nothing is left below the view, the
    /// list goes on following its end.
    ///
    /// What comes without the person ends the following never: later changes, rows that come after the last one, a last row
    /// that goes away or gets another key, and the changes of a row that the source says is [live](ItemSource::is_live), as an
    /// answer that is being written, with the rows that come directly before or after it. Where a press does change such a row, as
    /// "Show more" in an answer, the app says that this change is the person's: it calls [`ListWindow::hold`] as the press
    /// arrives, before it changes the row.
    ///
    /// A source that never says which rows are live has them guessed: one counts as being written for two seconds after it was
    /// painted with other [content](ItemSource::content). So a press in a longer pause may end the following as the answer goes on.
    /// Rows that come beside such a row are only then by the person if they come at once.
    pub fn act_on(&mut self, key: &K, now: f64) {
        self.list.act_on(key, now);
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

    /// Gives the rows near the view the heights that are known, and measures those in view, and as many of the others as the
    /// budget allows. The rows in view that the source does not measure, and whether the frame had to stop before all were.
    fn settle(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, now: f64) -> (Vec<usize>, bool) {
        self.make_room();
        self.follow_source(source, key);
        let mut unmeasured = self.give_back(source, key, now);
        // A second call in a frame goes on with what the first left.
        let mut spent = self.spent.filter(|spent| spent.now == now).unwrap_or(Spent { now, in_view: 0, near: 0 });
        for _ in 0..MOST_HELD_BACK {
            unmeasured.extend(self.measure_near(source, key, &mut spent));
            let is_held_back = self.hold_back(source, key, now);
            if !self.land() && !is_held_back {
                break;
            }
        }
        unmeasured.sort_unstable();
        unmeasured.dedup();
        unmeasured.truncate(MOST_IN_FRAME.saturating_sub(spent.in_view));
        self.spent = Some(spent);
        (unmeasured, spent.in_view >= MOST_IN_FRAME)
    }

    /// Puts the row that was revealed where it was to go, once it does not wait any more.
    fn land(&mut self) -> bool {
        let waits = self.list.landing().is_none_or(|key| self.is_held_back(key));
        !waits && self.list.land()
    }

    /// Goes on until the rows in view have heights, or nothing more can be measured in this frame. The rows in view that the
    /// source does not measure.
    fn measure_near(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, spent: &mut Spent) -> Vec<usize> {
        let (now, mut aligned, mut unmeasured) = (spent.now, 0, Vec::new());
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
            if aligned < MOST_ALIGNED && !others.is_empty() {
                if aligned == 0 {
                    self.align_near(source, &others, key);
                }
                if aligned > 0 || self.list.len() != source.len() {
                    self.align(source, key, &others);
                }
                aligned += 1;
                continue;
            }
            let mut changed = false;
            for row in &placed {
                changed |= self.look_again(source, key, row, now);
            }
            unmeasured.clear();
            for (row, shows) in in_view.iter().map(|row| (row, true)).chain(near.iter().map(|row| (row, false))) {
                let Some(at) = self.list.index_of(row).filter(|at| *at < source.len() && !self.is_held_back(row)) else { continue };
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
                    if !(shows && self.keep_painted(source, key, (at, row), &measured, now)) {
                        self.earlier.remove(row);
                        self.list.set_extent(row, measured);
                    }
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        unmeasured
    }

    /// Whether the row `placed` is another one in the source than it was measured as: it then has the height of now, or must be
    /// measured.
    fn look_again(&mut self, source: &(impl ItemSource<K> + ?Sized), key: &ExtentKey, placed: &PlacedRow<K>, now: f64) -> bool {
        let (row, extent, measured_for) = (&placed.key, placed.extent, placed.stamp);
        let Some(at) = self.list.index_of(row).filter(|at| *at < source.len()) else { return false };
        if self.stays_kept(source, key, (at, placed), now) {
            return false;
        }
        let content = source.content(at);
        let faces = self.earlier.get(row).copied().unwrap_or(key.faces);
        let mut height = source.extent(at, &key.faces(faces));
        let is_same = match height {
            // One that is as high as it was measured before is another too: from now on it is the source's.
            RowExtent::Exact(exact) => stored(exact.extent) == extent && !stamp(content) == measured_for,
            RowExtent::Pending { .. } => stamp(content) == measured_for,
        };
        if is_same {
            return false;
        }
        // It is laid out anew, so with the faces at hand.
        if self.earlier.remove(row).is_some() {
            height = source.extent(at, key);
        }
        match height {
            RowExtent::Exact(exact) => drop(self.list.set_extent(row, given(exact, content))),
            RowExtent::Pending { .. } => self.list.mark_pending([row]),
        }
        true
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
        let row = source.key(at);
        if !self.set_absent(&row, measured, &key) {
            self.earlier.remove(&row);
            self.list.set_extent(&row, measured);
        }
        if let Some(spent) = &mut self.spent {
            spent.in_view += 1;
        }
    }

    /// What to paint in a view `view` points high, of rows laid out by `key`, at `now` seconds on any clock that only goes
    /// forward. It changes nothing on screen by itself, and can be called again in a frame, after a scroll in it.
    pub fn arrange(&mut self, source: &(impl ItemSource<K> + ?Sized), key: ExtentKey, view: f32, now: f64) -> Arranged<K> {
        self.list.pass_at(now);
        self.look_for_live(source);
        let mut arranged = self.arranged(source, key, view, now);
        arranged.wake = arranged.wake.into_iter().chain(self.list.goes_on_at()).reduce(f64::min);
        self.note_live(source, &arranged);
        arranged
    }

    /// Asks the source whether the rows that a press may change are live now, before the list takes what changed.
    fn look_for_live(&mut self, source: &(impl ItemSource<K> + ?Sized)) {
        let Some(acted_on) = self.list.held_row().filter(|_| self.list.knows_live()) else { return };
        let place = |key: &K| source.index_of(key).filter(|at| *at < source.len());
        let at = place(acted_on);
        let after = self.list.after_acted_on().and_then(place);
        let near = [at, at.map(|at| at + 1).filter(|at| *at < source.len()), after];
        let live: Vec<K> = near.into_iter().flatten().filter(|at| source.is_live(*at) == Some(true)).map(|at| source.key(at)).collect();
        live.into_iter().for_each(|key| self.list.add_live(key));
    }

    /// Keeps which of the rows that `arranged` shows, or holds back, are live, for the next press.
    fn note_live(&mut self, source: &(impl ItemSource<K> + ?Sized), arranged: &Arranged<K>) {
        let waiting = self.held_back.keys().filter_map(|key| self.list.index_of(key));
        let near = arranged.rows.iter().copied().chain(waiting).filter(|at| *at < source.len());
        let said: Vec<(usize, bool)> = near.filter_map(|at| Some((at, source.is_live(at)?))).collect();
        if !said.is_empty() || self.list.knows_live() {
            self.list.set_live(said.into_iter().filter(|(_, is_live)| *is_live).map(|(at, _)| source.key(at)).collect());
        }
    }

    fn arranged(&mut self, source: &(impl ItemSource<K> + ?Sized), key: ExtentKey, view: f32, now: f64) -> Arranged<K> {
        if self.key != Some(key) {
            match self.key {
                Some(before) if same_but_faces(&before, &key) => self.take_faces(&before, &key),
                Some(_) => {
                    self.list.mark_all_pending();
                    self.earlier.clear();
                    self.kept.clear();
                    self.before = None;
                }
                None => {}
            }
            self.key = Some(key);
        }
        self.let_go();
        if self.list.view() != f64::from(view) {
            self.list.set_view(f64::from(view));
        }
        let (unmeasured, ran_out) = self.settle(source, &key, now);
        self.is_holding = false;
        self.await_opened();

        let (known, gaps, moved, last_shows) = match self.list.window() {
            WindowRows::Ready { rows, .. } => {
                (self.waits_since, self.held) = (None, 0);
                let arranged = self.place(Showing::Rows, rows, Vec::new(), self.face_wait_ends());
                return Arranged { unmeasured, ..arranged };
            }
            WindowRows::NotReady { known, gaps, moved, last_shows, .. } => (known, gaps, moved, last_shows),
        };
        let since = *self.waits_since.get_or_insert(now);
        // While rows are left that the source can measure by itself, the next frame goes on with them.
        let again = ran_out.then_some(now).or(self.face_wait_ends());
        // A row that waits for a face keeps nothing else from being shown.
        let goes_on = moved || self.has_placeholder_for_faces();
        let shows_enough = !goes_on || (known.rows.is_empty() && last_shows);
        let mut arranged = if shows_enough
            && let Some(until) = self.holds_until(since, now)
            && let Some(held) = self.held()
        {
            self.is_holding = true;
            Arranged { wake: Some(again.map_or(until, |again| again.min(until))), ..held }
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
        let first = built.rows.first().and_then(|row| Some((self.list.index_of(&row.key)?, row.top)));
        let offset = match (first, placeholders.first()) {
            (Some((at, top)), _) => extents.start(at) - top,
            (_, Some(first)) => extents.start(first.at) - first.top,
            _ => self.list.offset(),
        };
        let shown = built.rows.iter().filter(|row| !self.covered.contains(&row.key));
        let rows: Vec<usize> = shown.filter_map(|row| self.list.index_of(&row.key)).collect();
        let (width, opened) = (self.key.map_or(0.0, |key| key.width()), self.opened(&built));
        Arranged { showing, extents, offset, width, rows, placeholders, opened, unmeasured: Vec::new(), wake, built: Some(built) }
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

    /// Until when the last frame may stay on screen for rows that wait since `since`, `None` if it may not: only for a moment.
    /// Not where a row in it shows something else by now, which would not fit in its place, and not one with placeholders,
    /// which give way to each row as it comes.
    fn holds_until(&self, since: f64, now: f64) -> Option<f64> {
        let is_as_it_was = |(row, stamp): (&(K, f64, f32), &u64)| self.list.stamp(&row.0).is_none_or(|now| now == *stamp);
        let holds = |frame: &&Frame<K>| !frame.has_placeholders && frame.covered.is_empty() && frame.rows.iter().zip(&frame.stamps).all(is_as_it_was);
        self.frame.as_ref().filter(holds)?;
        Some(since + HOLD).filter(|until| self.held < MOST_HELD && now < *until)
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
        let (placeholders, opened, unmeasured) = (Vec::new(), Vec::new(), Vec::new());
        let (showing, width) = (Showing::Held, frame.width);
        Some(Arranged { showing, extents, offset, width, rows, placeholders, opened, unmeasured, wake: None, built: None })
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
            let shown = || built.rows.iter().filter(|row| !self.covered.contains(&row.key));
            let rows = shown().map(|row| (row.key.clone(), row.top, row.extent)).collect();
            let has_placeholders = !arranged.placeholders.is_empty();
            let faces = self.key.map(|key| key.faces).unwrap_or_default();
            let earlier = self.earlier.clone();
            let stamps = shown().map(|row| row.stamp).collect();
            let (width, view, key) = (arranged.width, self.list.view(), self.key);
            let (absent, covered) = (self.absent(), self.covered.clone());
            self.frame = Some(Frame { rows, stamps, has_placeholders, width, view, key, faces, earlier, absent, covered });
            self.waited_for_faces(built);
            if arranged.showing == Showing::Rows && self.list.landing().is_some_and(|key| !self.is_held_back(key)) {
                self.list.landed();
            }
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
    /// all get them here and are not given out, some hundred of them in a call. A row is given once: call
    /// [`ListWindow::forget_work`] if the work is given up. `None` before the first [`arrange`](Self::arrange), when the width
    /// is not known.
    pub fn take_work(&mut self, source: &(impl ItemSource<K> + ?Sized), most: usize) -> Option<RowWork<K>> {
        let mut looks = 0;
        self.take_work_while(source, most, || {
            looks += LOOKED_AT;
            looks <= most.saturating_add(MOST_KNOWN)
        })
    }

    /// As [`take_work`](Self::take_work), for as long as `goes_on` says: it is asked before each few rows that are looked at,
    /// so that a caller with a clock spends no more of a frame than it wants.
    pub fn take_work_while(&mut self, source: &(impl ItemSource<K> + ?Sized), most: usize, mut goes_on: impl FnMut() -> bool) -> Option<RowWork<K>> {
        let extent_key = self.key?;
        let mut work = RowWork { extent_key, rows: Vec::new(), more: false, epoch: 0 };
        let is_even = self.list.len() == source.len() || self.uneven == Some(source.len());
        // Those that wait as if they were not there are in view as soon as they are measured.
        for key in self.absent_to_measure(&extent_key, most) {
            let at = self.list.index_of(&key).filter(|at| is_even && *at < source.len() && !self.differs(source, *at));
            work.rows.extend(at.map(|at| WorkRow { key, at, content: source.content(at) }));
        }
        let mut aligned = 0;
        while work.rows.len() < most && is_even {
            if aligned >= MOST_ALIGNED || !goes_on() {
                work.more = true;
                break;
            }
            let wanted = (most - work.rows.len()).min(LOOKED_AT);
            let next = self.list.wanted(wanted);
            // Reading a row may give it the height it had.
            work.more = next.len() == wanted;
            self.read_all(source, &next, &extent_key);
            let others: Vec<usize> = next.into_iter().filter(|at| self.differs(source, *at)).collect();
            if !others.is_empty() {
                self.align(source, &extent_key, &others);
                aligned += 1;
                continue;
            }
            let taken = self.list.take_measure_work(wanted);
            work.epoch = taken.epoch;
            for key in taken.keys {
                let Some(at) = self.list.index_of(&key).filter(|at| *at < source.len()) else { continue };
                if self.is_held_back(&key) || self.differs(source, at) {
                    continue;
                }
                match self.known(source, at, &extent_key) {
                    Ok(measured) => drop(self.list.set_extent(&key, measured.answers(taken.epoch))),
                    Err(_) => work.rows.push(WorkRow { key, at, content: source.content(at) }),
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
        if self.set_absent(&row.key, measured, &now) {
            return MeasureResult::Set;
        }
        if self.earlier.contains_key(&row.key) {
            // It is seen as it was laid out before.
            return MeasureResult::Stale;
        }
        self.list.set_extent(&row.key, measured.answers(work.epoch))
    }

    /// The row `row` of `work` cannot be measured. It stays as high as it was guessed to be and is not given out again until it
    /// shows something else or the rows get another width. That height is not remembered.
    pub fn give_up(&mut self, work: &RowWork<K>, row: &WorkRow<K>) -> MeasureResult {
        let Some(at) = self.list.index_of(&row.key).filter(|_| self.key.is_some_and(|now| same_but_faces(&work.extent_key, &now))) else {
            return MeasureResult::Stale;
        };
        let guess = MeasuredExtent::from(self.list.extents().extent(at));
        self.list.set_extent(&row.key, measurement(guess, row.content).answers(work.epoch))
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
