//! `WorkerMeasure`: measures the rows of a list away from the window's thread.
//!
//! A list hands out the rows it has no height for, those near the view first. A few jobs of the app ([`Jobs`]) serve all
//! lists of a window: each has a [`FontsMeasure`] of its own, from the [`MeasureSeed`] of the list. The answers wait until the
//! list's next pass, so a height only ever changes between two frames.
//!
//! Where no job can run beside the window (the web, jobs that run inline) or the worker cannot come to the identity of the
//! window's measure, the rows are measured on the window's thread, a little in each pass.

use super::fonts_measure::FontsMeasure;
use super::measure_seed::MeasureSeed;
use crate::runtime::egui::memory;
use crate::runtime::egui::{pass, repaint};
use crate::runtime::env::Env;
use crate::runtime::motion::{self, Instant};
use craft_behavior::{
    ContentHash, ExtentKey, FacesNow, ItemSource, MeasuredExtent, PlanExtent, PlanMemo, RowPlan, RowWindow, RowWork, TextMeasure, WorkRow,
};
use craft_host::queue::{Cancel, JobQueue, Priority, QueueOptions};
use craft_host::{Jobs, Wake};
use egui::{Context, Ui, ViewportId};
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

/// The most jobs of a window, unless [`set_measure_lanes`] says otherwise: text layout is bound by memory more than by the
/// processor, and other work of the app wants a core too.
const LANES: usize = 4;
/// The rows a list has handed out at most, and the number below which it hands out more.
const BACKLOG: usize = 2048;
const LOW: usize = BACKLOG / 2;
/// The rows handed out in one pass.
const A_PASS: usize = 512;
/// The rows a job takes at once: few near the view, so that a view that moves waits for little.
const NEAR_BATCH: usize = 2;
const FAR_BATCH: usize = 16;
/// The rows the view moves by before those handed out are put in another order.
const REORDER_AFTER: usize = 8;
/// The time a pass spends on measuring where no job does.
const SLICE: Duration = Duration::from_millis(2);

/// A row's plan, or how to make it. Making one can take longer than measuring it (a text with markup is read for it), and
/// is then better done by the worker.
pub enum PlanRecipe {
    /// The plan.
    Ready(Arc<RowPlan>),
    /// Makes the plan on the worker's thread, from what the closure took with it.
    Make(Box<dyn FnOnce() -> Arc<RowPlan> + Send>),
}

impl PlanRecipe {
    /// The plan, made on this thread if it is not there yet.
    pub fn plan(self) -> Arc<RowPlan> {
        match self {
            PlanRecipe::Ready(plan) => plan,
            PlanRecipe::Make(make) => make(),
        }
    }
}

/// The places of a row's blocks, from the worker, for a row near the view.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PlacedRow<K> {
    /// The row.
    pub key: K,
    /// What it shows.
    pub content: Option<ContentHash>,
    /// What it was laid out by, with the faces at hand then.
    pub extent_key: ExtentKey,
    /// The place of every block.
    pub extent: Arc<PlanExtent>,
}

/// A row to measure.
struct Task<K> {
    row: WorkRow<K>,
    work: Arc<RowWork<K>>,
    recipe: PlanRecipe,
    /// The position when the rows were put in order last.
    at: usize,
}

struct Answer<K> {
    row: WorkRow<K>,
    work: Arc<RowWork<K>>,
    found: Found,
}

/// What a job found out about a row.
enum Found {
    /// Its height with the faces at hand, and near the view the places of its blocks.
    Extent(FacesNow, MeasuredExtent, Option<Arc<PlanExtent>>),
    /// Nothing, as the measure of the worker is not that of the window.
    OtherMeasure,
    /// Nothing, as making the plan or laying it out panicked.
    Broken,
}

/// What a list and the jobs share.
struct Feed<K> {
    window: Context,
    viewport: ViewportId,
    state: Mutex<Waiting<K>>,
}

struct Waiting<K> {
    /// What to measure with, and the faces the window had when it gave it.
    seed: Option<(MeasureSeed, FacesNow)>,
    /// The next row last.
    tasks: Vec<Task<K>>,
    answers: Vec<Answer<K>>,
    /// The rows near the view.
    near: Range<usize>,
    /// The list has rows to measure besides `tasks`.
    more: bool,
}

/// The rows a job took. Those left when it is cancelled wait for another job.
struct Taken<'a, K> {
    feed: &'a Feed<K>,
    tasks: Vec<Task<K>>,
    answers: Vec<Answer<K>>,
}

impl<K> Feed<K> {
    fn lock(&self) -> MutexGuard<'_, Waiting<K>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<K> Drop for Taken<'_, K> {
    fn drop(&mut self) {
        if !self.tasks.is_empty() || !self.answers.is_empty() {
            let mut waiting = self.feed.lock();
            waiting.tasks.append(&mut self.tasks);
            waiting.answers.append(&mut self.answers);
            drop(waiting);
            repaint::request_of(&self.feed.window, self.feed.viewport);
        }
    }
}

/// A list that the jobs serve.
trait Served: Send + Sync {
    /// Measures a few rows. False if there are none.
    fn step(&self, crew: &Crew, cancel: &Cancel) -> bool;
    fn has_near(&self) -> bool;
}

impl<K: Clone + Send + Sync> Served for Feed<K> {
    fn step(&self, crew: &Crew, cancel: &Cancel) -> bool {
        let ((seed, faces), tasks, near) = {
            let mut waiting = self.lock();
            let Some(seed) = waiting.seed.clone() else { return false };
            let near = waiting.near.clone();
            let count = if waiting.tasks.last().is_some_and(|task| near.contains(&task.at)) { NEAR_BATCH } else { FAR_BATCH };
            let from = waiting.tasks.len().saturating_sub(count);
            (seed, waiting.tasks.split_off(from), near)
        };
        if tasks.is_empty() {
            return false;
        }
        let mut measure = crew.measure(&seed);
        let mut taken = Taken { feed: self, tasks, answers: Vec::new() };
        let mut wakes = false;
        while !cancel.is_cancelled()
            && let Some(Task { row, work, recipe, at }) = taken.tasks.pop()
        {
            let key = &work.extent_key;
            let is_near = near.contains(&at);
            let found = match lay_out(recipe, key, &mut measure) {
                None => {
                    measure = seed.measure();
                    Found::Broken
                }
                // A font provider can know of other fonts by now than when the window asked it.
                Some(placed) if measure.identity() == Some(key.measure) && faces.keep(placed.reliance, &measure.faces()) => {
                    let extent = MeasuredExtent::new(placed.extent, placed.reliance);
                    Found::Extent(faces, extent, is_near.then(|| Arc::new(placed)))
                }
                Some(_) => Found::OtherMeasure,
            };
            wakes |= is_near || !matches!(found, Found::Extent(..));
            taken.answers.push(Answer { row, work, found });
        }
        crew.give_back(&seed, measure);
        let runs_low = {
            let mut waiting = self.lock();
            let left = waiting.tasks.len();
            waiting.answers.append(&mut taken.answers);
            waiting.more && left < LOW && (left == 0 || left + FAR_BATCH >= LOW)
        };
        if wakes || runs_low {
            repaint::request_of(&self.window, self.viewport);
        }
        true
    }

    fn has_near(&self) -> bool {
        let waiting = self.lock();
        waiting.tasks.last().is_some_and(|task| waiting.near.contains(&task.at))
    }
}

/// The places of the blocks of the plan by `key`; `None` where making the plan or laying it out panics. A plan is made from
/// what people and programs write, and one bad row must not take the list with it. What `measure` holds is not used after that.
fn lay_out(recipe: PlanRecipe, key: &ExtentKey, measure: &mut FontsMeasure) -> Option<PlanExtent> {
    // `measure` is given up after a panic, and the recipe is gone.
    let made = AssertUnwindSafe(|| recipe.plan().extent(key.width(), measure, &mut PlanMemo::default()));
    std::panic::catch_unwind(made).ok()
}

/// The jobs of a window and what they work with.
struct Crew {
    lists: Mutex<Vec<Weak<dyn Served>>>,
    /// Measures at rest, each with the seed it is from.
    measures: Mutex<Vec<(MeasureSeed, FontsMeasure)>>,
    lanes: Mutex<Lanes>,
}

#[derive(Default)]
struct Lanes {
    running: Vec<bool>,
    /// How often rows were handed out: a job that found none looks again if there were any meanwhile.
    calls: u64,
}

fn locked<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Crew {
    fn measure(&self, seed: &MeasureSeed) -> FontsMeasure {
        let found = {
            let mut measures = locked(&self.measures);
            measures.iter().position(|(of, _)| of.is_same(seed)).map(|at| measures.swap_remove(at).1)
        };
        found.unwrap_or_else(|| seed.measure())
    }

    fn give_back(&self, seed: &MeasureSeed, measure: FontsMeasure) {
        let most = locked(&self.lanes).running.len().max(1);
        let dropped: Vec<_> = {
            let mut measures = locked(&self.measures);
            measures.push((seed.clone(), measure));
            let over = measures.len().saturating_sub(most);
            measures.drain(..over).collect()
        };
        drop(dropped);
    }

    /// Measures until no list has a row left: the job of lane `lane`.
    fn run(&self, cancel: &Cancel) {
        loop {
            let calls = locked(&self.lanes).calls;
            let mut lists: Vec<Arc<dyn Served>> = {
                let mut lists = locked(&self.lists);
                lists.retain(|list| list.strong_count() > 0);
                lists.iter().filter_map(Weak::upgrade).collect()
            };
            lists.sort_by_key(|list| !list.has_near());
            let mut found = false;
            for list in lists {
                found |= list.step(self, cancel);
                if found && list.has_near() {
                    break;
                }
            }
            if cancel.is_cancelled() || (!found && locked(&self.lanes).calls == calls) {
                return;
            }
        }
    }
}

/// Marks a lane as at rest when its job ends, however it does.
struct Running(Arc<Crew>, usize);

impl Drop for Running {
    fn drop(&mut self) {
        let is_last = {
            let mut lanes = locked(&self.0.lanes);
            if let Some(running) = lanes.running.get_mut(self.1) {
                *running = false;
            }
            !lanes.running.contains(&true)
        };
        if is_last {
            // One stays for the rows that come one by one.
            let rest = {
                let mut measures = locked(&self.0.measures);
                let kept = measures.len().min(1);
                measures.split_off(kept)
            };
            drop(rest);
        }
    }
}

/// The queue of a window's jobs, by lane. What a job found goes through the list and not through the queue.
type Queue = Arc<JobQueue<usize, ()>>;

/// The crew of a context, with the queue its jobs run in.
#[derive(Default)]
struct Office {
    crew: Option<Arc<Crew>>,
    queue: Option<(Arc<dyn Jobs>, Queue)>,
    lanes: Option<usize>,
}

/// Sets how many jobs measure rows for the lists of `ctx` at once ([`WorkerMeasure`]): 4 at most if this is not called. With
/// 0 the rows are measured on the window's thread, a little in each pass.
pub fn set_measure_lanes(ctx: &Context, lanes: usize) {
    let old = memory::with::<Office, _>(ctx, |office| {
        office.lanes = Some(lanes);
        office.queue.take()
    });
    drop(old);
}

/// The queue for the lists of `ctx` with its lanes; `None` where rows are measured on the window's thread.
fn office(ctx: &Context) -> Option<(Arc<Crew>, Queue, usize)> {
    let jobs = Env::jobs_of(ctx);
    let (lanes, kept) = memory::with::<Office, _>(ctx, |office| {
        let kept = office.queue.as_ref().filter(|(of, _)| Arc::ptr_eq(of, &jobs)).map(|(_, queue)| Arc::clone(queue));
        (office.lanes, kept)
    });
    let lanes = lanes.unwrap_or(LANES).min(if cfg!(target_arch = "wasm32") { 0 } else { 64 });
    if lanes == 0 || jobs.runs_inline() {
        return None;
    }
    let queue = kept.unwrap_or_else(|| {
        let options = QueueOptions { lanes, name: "craft-measure", ..QueueOptions::default() };
        Arc::new(JobQueue::new(Arc::clone(&jobs), Wake::new(|| {}), options))
    });
    let (crew, old) = memory::with::<Office, _>(ctx, |office| {
        let crew = office.crew.get_or_insert_with(|| Arc::new(Crew { lists: Mutex::default(), measures: Mutex::default(), lanes: Mutex::default() }));
        (Arc::clone(crew), office.queue.replace((jobs, Arc::clone(&queue))))
    });
    drop(old);
    Some((crew, queue, lanes))
}

/// Measures the rows of one list with the jobs of the window: the one worker serves every list of the window, those with
/// rows near the view first. Keep it with the [`RowWindow`]. In each pass call [`collect`](Self::collect) before the list
/// is shown and [`hand_out`](Self::hand_out) after it. `RichList` does.
///
/// A result is used only where the worker measured with the same [`identity`](TextMeasure::identity) as the window. The
/// worker asks for a pass when a row in or near the view is measured, and when it runs out of rows while the list has more.
///
/// A row whose plan panics twice while it is made or laid out is given up ([`RowWindow::give_up`]): it stays as high as it
/// was guessed to be, all other rows are measured as ever, and [`take_broken`](Self::take_broken) names it once.
pub struct WorkerMeasure<K> {
    feed: Option<Arc<Feed<K>>>,
    /// What the rows handed out are laid out by.
    key: Option<ExtentKey>,
    /// Where the view was when they were put in order.
    top: usize,
    /// The measure of the window that the worker could not come to.
    refused: Option<ExtentKey>,
    /// The rows whose plans panicked, for what they showed then, and how often.
    faults: HashMap<K, (Option<ContentHash>, u32)>,
    broken: Vec<WorkRow<K>>,
}

/// How often a row is tried whose plan panics: once more, as what it needed may have been there only later.
const TRIES: u32 = 2;

impl<K> Default for WorkerMeasure<K> {
    fn default() -> Self {
        WorkerMeasure { feed: None, key: None, top: 0, refused: None, faults: HashMap::new(), broken: Vec::new() }
    }
}

impl<K: Clone + Eq + Hash + Send + Sync + 'static> WorkerMeasure<K> {
    /// No rows handed out.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether rows are handed out that were not answered.
    pub fn is_measuring(&self) -> bool {
        self.feed.as_ref().is_some_and(|feed| {
            let waiting = feed.lock();
            waiting.more || !waiting.tasks.is_empty() || !waiting.answers.is_empty()
        })
    }

    /// Gives the heights measured since the last call to `window`, and the places of the blocks of those rows near the view
    /// back, for painting them.
    pub fn collect(&mut self, window: &mut RowWindow<K>) -> Vec<PlacedRow<K>> {
        let Some(feed) = &self.feed else { return Vec::new() };
        let answers = std::mem::take(&mut feed.lock().answers);
        let mut placed = Vec::new();
        for Answer { row, work, found } in answers {
            let (faces, extent, blocks) = match found {
                Found::Extent(faces, extent, blocks) => (faces, extent, blocks),
                Found::OtherMeasure => {
                    self.refused = Some(work.extent_key.faces(FacesNow::default()));
                    window.list_mut().mark_pending([&row.key]);
                    continue;
                }
                Found::Broken => {
                    self.fault(window, &work, row);
                    continue;
                }
            };
            if !self.faults.is_empty() {
                self.faults.remove(&row.key);
            }
            let extent_key = work.extent_key.faces(faces);
            if extent_key == work.extent_key {
                window.answer(&work, &row, extent);
            } else {
                window.answer(&measured_by(&work, extent_key), &row, extent);
            }
            placed.extend(blocks.map(|extent| PlacedRow { key: row.key, content: row.content, extent_key, extent }));
        }
        placed
    }

    /// The plan of `row` panicked.
    fn fault(&mut self, window: &mut RowWindow<K>, work: &RowWork<K>, row: WorkRow<K>) {
        let (content, times) = self.faults.entry(row.key.clone()).or_insert((row.content, 0));
        if *content != row.content {
            (*content, *times) = (row.content, 0);
        }
        *times = times.saturating_add(1);
        let times = *times;
        if times < TRIES {
            window.list_mut().mark_pending([&row.key]);
            return;
        }
        window.give_up(work, &row);
        if times == TRIES {
            self.broken.push(row);
        }
    }

    /// The rows that were given up since the last call, as their plans panic. The app shows something else for them, or leaves
    /// them out; each is named once for what it shows.
    pub fn take_broken(&mut self) -> Vec<WorkRow<K>> {
        std::mem::take(&mut self.broken)
    }

    /// Hands out rows of `source` that `window` has no height for, or measures a few of them where no job does. `measure` is
    /// the one the rows are painted with ([`FontsMeasure::of`]), and `recipe` gives the plan of the row at a position.
    pub fn hand_out(
        &mut self,
        ui: &Ui,
        window: &mut RowWindow<K>,
        source: &dyn ItemSource<K>,
        measure: &mut FontsMeasure,
        recipe: &dyn Fn(usize) -> PlanRecipe,
    ) {
        let ctx = ui.ctx();
        let Some(key) = window.extent_key().filter(|_| !crate::runtime::measure::active(ctx)) else { return };
        let feed = Arc::clone(self.feed.get_or_insert_with(|| {
            let waiting = Waiting { seed: None, tasks: Vec::new(), answers: Vec::new(), near: 0..0, more: true };
            Arc::new(Feed { window: ctx.clone(), viewport: pass::current_viewport(ctx), state: Mutex::new(waiting) })
        }));
        let (is_same, was) = (self.key == Some(key), self.key.replace(key));
        if !is_same {
            let seed = measure.seed().map(|seed| (seed, key.faces));
            let mut waiting = feed.lock();
            if was.is_none_or(|was| was.faces(FacesNow::default()) != key.faces(FacesNow::default())) {
                // The list gives them out again.
                waiting.tasks.clear();
            }
            if seed.is_none() {
                self.key = None;
            }
            waiting.seed = seed;
        }
        let start = Instant::now();
        self.feed_rows(&feed, window, source, recipe, start);
        let refused = self.refused == Some(key.faces(FacesNow::default()));
        match office(ctx).filter(|_| !refused) {
            Some((crew, queue, lanes)) => {
                let (is_empty, more) = {
                    let waiting = feed.lock();
                    (waiting.tasks.is_empty(), waiting.more)
                };
                if !is_empty {
                    call(&crew, &queue, lanes, &feed);
                } else if more {
                    // The heights of this pass's share were all known, and no job wakes the window for the rest.
                    motion::wake_at(ctx, crate::runtime::frame::clock(ctx));
                }
            }
            None => self.measure_here(ctx, &feed, window, measure, start),
        }
    }

    /// Measures rows on this thread until the time of a pass is over, and asks for the next pass if some are left.
    fn measure_here(&mut self, ctx: &Context, feed: &Feed<K>, window: &mut RowWindow<K>, measure: &mut FontsMeasure, start: Instant) {
        loop {
            let Some(Task { row, work, recipe, .. }) = feed.lock().tasks.pop() else { break };
            // The row is painted with this measure, so its height is right whatever the measure is called.
            match lay_out(recipe, &work.extent_key, measure) {
                Some(placed) => {
                    let work = measured_by(&work, work.extent_key.faces(measure.faces()));
                    window.answer(&work, &row, MeasuredExtent::new(placed.extent, placed.reliance));
                }
                None => self.fault(window, &work, row),
            }
            if start.elapsed() >= SLICE {
                break;
            }
        }
        let waiting = feed.lock();
        if waiting.more || !waiting.tasks.is_empty() {
            motion::wake_at(ctx, crate::runtime::frame::clock(ctx));
        }
    }

    /// Fills the rows handed out up, and puts them in order where the view has moved. Where the heights of rows are known, as
    /// from an earlier run, this gives them to the list, for as long as a pass has time for that from `start` on.
    fn feed_rows(
        &mut self,
        feed: &Feed<K>,
        window: &mut RowWindow<K>,
        source: &dyn ItemSource<K>,
        recipe: &dyn Fn(usize) -> PlanRecipe,
        start: Instant,
    ) {
        let has = feed.lock().tasks.len();
        let most = A_PASS.min(BACKLOG.saturating_sub(has));
        let work = if has < LOW { window.take_work_while(source, most, || start.elapsed() < SLICE) } else { None };
        let mut new = Vec::new();
        let more = work.as_ref().map(|work| work.more);
        if let Some(mut work) = work {
            let rows = std::mem::take(&mut work.rows);
            let work = Arc::new(work);
            new.extend(rows.into_iter().map(|row| {
                let at = row.at;
                Task { row, work: Arc::clone(&work), recipe: recipe(at), at }
            }));
        }
        let (extents, offset, view) = (window.list().extents(), window.list().offset(), window.list().view());
        let row_at = |pos: f64| extents.at(pos.clamp(0.0, (extents.total() - 0.5).max(0.0))).map_or(0, |(at, _)| at);
        let (top, bottom) = (row_at(offset), row_at(offset + view));
        let mut waiting = feed.lock();
        waiting.near = row_at(offset - view)..row_at(offset + 2.0 * view) + 1;
        if let Some(more) = more {
            waiting.more = more;
        }
        if !new.is_empty() || top.abs_diff(self.top) >= REORDER_AFTER {
            self.top = top;
            waiting.tasks.extend(new);
            for task in &mut waiting.tasks {
                task.at = window.list().index_of(&task.row.key).unwrap_or(usize::MAX);
            }
            waiting.tasks.retain(|task| task.at != usize::MAX);
            let away = |at: usize| top.saturating_sub(at).max(at.saturating_sub(bottom));
            waiting.tasks.sort_unstable_by_key(|task| std::cmp::Reverse((away(task.at), task.at)));
        }
    }
}

/// `work`, whose rows are at rest elsewhere, measured by `extent_key`.
fn measured_by<K: Clone>(work: &RowWork<K>, extent_key: ExtentKey) -> RowWork<K> {
    let mut work = work.clone();
    work.extent_key = extent_key;
    work
}

/// Wakes the lanes that are at rest.
fn call<K: Clone + Send + Sync + 'static>(crew: &Arc<Crew>, queue: &JobQueue<usize, ()>, lanes: usize, feed: &Arc<Feed<K>>) {
    {
        let mut lists = locked(&crew.lists);
        let own = Arc::as_ptr(feed).cast::<()>();
        if !lists.iter().any(|list| list.as_ptr().cast::<()>() == own) {
            let served: Arc<dyn Served> = Arc::clone(feed) as Arc<dyn Served>;
            lists.push(Arc::downgrade(&served));
        }
    }
    while queue.try_recv().is_some() {}
    let rested: Vec<usize> = {
        let mut state = locked(&crew.lanes);
        state.calls += 1;
        state.running.resize(lanes, false);
        let rested = (0..lanes).filter(|lane| !state.running.get(*lane).copied().unwrap_or(true)).collect();
        state.running.fill(true);
        rested
    };
    for lane in rested {
        let running = Running(Arc::clone(crew), lane);
        queue.submit(lane, Priority::NEAR, move |cancel| running.0.run(cancel));
    }
}
