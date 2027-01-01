//! [`JobQueue`]: background work with priorities, one job per key, replacement and cancellation,
//! on top of the host's [`Jobs`].
//!
//! Every library feature whose background work needs more than [`Jobs::spawn`] uses it:
//! thumbnails, file thumbnails, link checks, folder listings, the relink search. No crate spawns
//! threads itself; a queue's lanes are jobs on the app's [`Jobs`], so `InlineJobs`, `ManualJobs`
//! and a test's own `Jobs` need no special case.
//!
//! ```ignore
//! let mut queue = JobQueue::new(host.jobs_shared().clone(), Wake::new(move || ctx.request_repaint()), QueueOptions::default());
//! queue.submit(photo_id, Priority::VISIBLE, move |cancel| decode(&path, cancel));
//! // In a later pass, after the wake:
//! while let Some(Finished { key, result }) = queue.try_recv() { show(key, result) }
//! ```
//!
//! On wasm32 there are no threads: [`QueueOptions::default_lanes`] is 0 and the owner calls
//! [`JobQueue::run_inline`] once per pass.

use std::cmp::Reverse;
use std::collections::VecDeque;
use std::hash::Hash;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, ThreadId};
use std::time::Duration;

use crate::time::Instant;
use crate::{Jobs, Wake};

// Without a ticking clock, a timed wait could restart its full timeout on every wake.
fn lane_timeout(timeout: Duration) -> Duration {
    if cfg!(all(target_family = "wasm", target_os = "unknown", not(feature = "js"))) { Duration::ZERO } else { timeout }
}

/// How urgent a queued job is: higher runs first. Widgets ask with the three named values; an app
/// may use any other (FilmCraft's frame requests at 50 sit between [`BACKGROUND`](Self::BACKGROUND)
/// and [`NEAR`](Self::NEAR)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Priority(pub u32);

impl Priority {
    /// What is on screen now: a row or tile in view.
    pub const VISIBLE: Priority = Priority(300);
    /// What is about to be: one row or one viewport beyond the visible ones.
    pub const NEAR: Priority = Priority(200);
    /// Everything else (prefetch, a whole folder's thumbnails).
    pub const BACKGROUND: Priority = Priority(100);
}

/// The cancel flag a running job reads. The queue sets it when the job's key is dropped
/// ([`JobQueue::reprioritize`] returning `None`, [`JobQueue::shutdown`], dropping the queue); a
/// long job checks [`is_cancelled`](Cancel::is_cancelled) between steps and returns early. A
/// cancelled job's result is never delivered. A job that has nothing to do until it is cancelled
/// blocks in [`wait`](Cancel::wait) or [`wait_timeout`](Cancel::wait_timeout). Cloning shares the
/// flag.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<CancelFlag>);

/// The shared state behind a [`Cancel`]: the flag, and the lock and condition variable that wake
/// its waiters when it is set.
#[derive(Debug, Default)]
struct CancelFlag {
    set: AtomicBool,
    lock: Mutex<()>,
    changed: Condvar,
}

impl Cancel {
    /// A flag that is not set (tests call a decoder with it).
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the job should stop.
    pub fn is_cancelled(&self) -> bool {
        self.0.set.load(Ordering::Relaxed)
    }

    /// The job's own cancel flag, the one [`is_cancelled`](Cancel::is_cancelled) reads, for engine and render steps
    /// that poll an `AtomicBool`. Set it through [`cancel`](Cancel::cancel), which also wakes the waiters.
    pub fn flag(&self) -> &AtomicBool {
        &self.0.set
    }

    /// Sets the flag and wakes every thread blocked in [`wait`](Cancel::wait) or
    /// [`wait_timeout`](Cancel::wait_timeout).
    pub fn cancel(&self) {
        let guard = self.0.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.0.set.store(true, Ordering::Relaxed);
        drop(guard);
        self.0.changed.notify_all();
    }

    /// Blocks the calling thread until the flag is set, and returns at once when it already is.
    /// Another thread must call [`cancel`](Cancel::cancel): on wasm32, where a job runs on the
    /// thread that would cancel it, a call that has to wait never returns.
    pub fn wait(&self) {
        let guard = self.0.lock.lock().unwrap_or_else(|e| e.into_inner());
        drop(self.0.changed.wait_while(guard, |_| !self.0.set.load(Ordering::Relaxed)).unwrap_or_else(|e| e.into_inner()));
    }

    /// Blocks the calling thread until the flag is set or `timeout` has passed, and returns
    /// whether the flag is set. A zero `timeout` reads the flag without waiting.
    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let guard = self.0.lock.lock().unwrap_or_else(|e| e.into_inner());
        drop(self.0.changed.wait_timeout_while(guard, timeout, |_| !self.0.set.load(Ordering::Relaxed)).unwrap_or_else(|e| e.into_inner()));
        self.is_cancelled()
    }
}

/// A queue's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueOptions {
    /// How many jobs run at once. 0: none runs until [`JobQueue::run_inline`] runs it (wasm32,
    /// tests).
    pub lanes: usize,
    /// The name each lane's job is spawned with (a thread name with `ThreadJobs`).
    pub name: &'static str,
    /// Which of two jobs of equal priority runs first.
    pub order: QueueOrder,
}

/// Which job runs first among jobs of equal priority: the one that arrived last or first. Priority
/// always decides first; the order only breaks ties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum QueueOrder {
    /// The newest job runs first: what was asked for last is what the user looks at now (a
    /// thumbnail scrolled into view, the latest slider value).
    #[default]
    NewestFirst,
    /// The oldest job runs first: every job is wanted and arrival order is the user's order (files
    /// opened one after another).
    OldestFirst,
}

impl QueueOptions {
    /// Lanes for this machine: the number of cores less one, at least 2 and at most 8 (4 when
    /// the core count is unknown); 0 on wasm32. The core count is read once per process.
    // lightcraft: crates/preview/src/pool.rs:104 `default_threads` (cores − 1 clamped to 2..=8;
    // ours is 0 on wasm32 instead of 1, because wasm runs jobs only through `run_inline`).
    pub fn default_lanes() -> usize {
        #[cfg(target_arch = "wasm32")]
        return 0;
        #[cfg(not(target_arch = "wasm32"))]
        {
            static LANES: OnceLock<usize> = OnceLock::new();
            *LANES.get_or_init(|| thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(1).clamp(2, 8)))
        }
    }
}

impl Default for QueueOptions {
    /// [`default_lanes`](QueueOptions::default_lanes) lanes named `"craft-queue"`, newest first.
    fn default() -> Self {
        // new: the default every library queue starts from.
        Self { lanes: Self::default_lanes(), name: "craft-queue", order: QueueOrder::default() }
    }
}

/// A job's result, from [`JobQueue::try_recv`].
#[derive(Debug)]
#[non_exhaustive]
pub struct Finished<K, R> {
    /// The key the job was submitted with.
    pub key: K,
    /// What the job returned.
    pub result: R,
}

/// How much work a queue holds, for tests, stories and automation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QueueCounts {
    /// Jobs waiting to start.
    pub queued: usize,
    /// Jobs running now.
    pub running: usize,
    /// Results waiting for [`JobQueue::try_recv`].
    pub finished: usize,
}

type QueueJob<R> = Box<dyn FnOnce(&Cancel) -> R + Send>;

/// One waiting job.
struct Queued<K, R> {
    key: K,
    priority: Priority,
    /// Submission order: among equal priorities [`QueueOrder`] picks the newest or the oldest.
    seq: u64,
    job: QueueJob<R>,
}

/// A job that has started.
struct Running<K> {
    /// The submission number of the job, to find it again when it ends.
    id: u64,
    key: K,
    priority: Priority,
    cancel: Cancel,
    /// The thread running it, so `shutdown` never waits for the caller's own job.
    thread: ThreadId,
}

/// A job taken from the queue, about to run.
struct Started<R> {
    id: u64,
    cancel: Cancel,
    job: QueueJob<R>,
}

/// State shared with the lanes, behind one lock.
struct State<K, R> {
    queued: Vec<Queued<K, R>>,
    /// Jobs running now: their keys' next jobs wait until they end.
    running: Vec<Running<K>>,
    finished: VecDeque<Finished<K, R>>,
    /// Lanes alive now (at most `lanes`).
    lanes_alive: usize,
    seq: u64,
    stopped: bool,
    /// The tie order of [`best`](Self::best), from the queue's options.
    order: QueueOrder,
}

struct Shared<K, R> {
    state: Mutex<State<K, R>>,
    /// Signalled when a running job ends, for [`JobQueue::shutdown`].
    ended: Condvar,
    jobs: Arc<dyn Jobs>,
    wake: Wake,
    options: QueueOptions,
}

#[cfg(test)]
thread_local! {
    /// What a test runs on this thread before each time it takes a queue's lock.
    pub(crate) static BEFORE_LOCK: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

impl<K: Clone + Eq, R> Shared<K, R> {
    fn lock(&self) -> MutexGuard<'_, State<K, R>> {
        #[cfg(test)]
        BEFORE_LOCK.with_borrow_mut(|before| before.iter_mut().for_each(|before| before()));
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl<K, R> State<K, R> {
    /// Cancels the running jobs and takes out the waiting ones, for the caller to drop after it has
    /// released the lock.
    #[must_use = "drop the jobs after the lock is released"]
    fn stop(&mut self) -> Vec<Queued<K, R>> {
        self.stopped = true;
        for r in &self.running {
            r.cancel.cancel();
        }
        std::mem::take(&mut self.queued)
    }

    /// Whether the result of the running job `id` is not delivered: the job was cancelled or the
    /// queue has stopped.
    fn discards(&self, id: u64) -> bool {
        self.stopped || self.running.iter().find(|r| r.id == id).is_none_or(|r| r.cancel.is_cancelled())
    }
}

impl<K: Clone + Eq, R> State<K, R> {
    /// Index of the best waiting job whose key is not running: highest priority, then the newest
    /// or the oldest as [`QueueOrder`] says.
    fn best(&self) -> Option<usize> {
        let startable = self.queued.iter().enumerate().filter(|(_, q)| !self.running.iter().any(|r| r.key == q.key));
        match self.order {
            QueueOrder::NewestFirst => startable.max_by_key(|(_, q)| (q.priority, q.seq)),
            QueueOrder::OldestFirst => startable.max_by_key(|(_, q)| (q.priority, Reverse(q.seq))),
        }
        .map(|(i, _)| i)
    }

    /// Moves the best startable job to `running` and returns it.
    fn start_best(&mut self) -> Option<Started<R>> {
        let queued = self.queued.swap_remove(self.best()?);
        let cancel = Cancel::new();
        self.running.push(Running {
            id: queued.seq,
            key: queued.key,
            priority: queued.priority,
            cancel: cancel.clone(),
            thread: thread::current().id(),
        });
        Some(Started { id: queued.seq, cancel, job: queued.job })
    }
}

/// Holds a lane's claim on `lanes_alive` until the lane starts; dropped unrun, it releases the
/// claim.
struct LaneGuard<K, R>(Option<Arc<Shared<K, R>>>);

impl<K, R> Drop for LaneGuard<K, R> {
    fn drop(&mut self) {
        if let Some(shared) = self.0.take() {
            shared.state.lock().unwrap_or_else(|e| e.into_inner()).lanes_alive -= 1;
        }
    }
}

impl<K: Clone + Eq + Send + 'static, R: Send + 'static> Shared<K, R> {
    /// Spawns a lane through [`Jobs::spawn`]; the caller has counted it in `lanes_alive`. When
    /// the host drops the closure unrun (a thread that could not start, a dropped `ManualJobs`),
    /// the guard gives the count back.
    fn spawn_lane(self: &Arc<Self>) {
        let mut guard = LaneGuard(Some(Arc::clone(self)));
        self.jobs.spawn(
            self.options.name,
            Box::new(move || {
                if let Some(shared) = guard.0.take() {
                    shared.lane();
                }
            }),
        );
    }

    /// Spawns a lane when fewer than `lanes` are alive and a job can start.
    fn spawn_lane_if_free(self: &Arc<Self>) {
        let spawn = {
            let mut state = self.lock();
            let spawn = !state.stopped && state.lanes_alive < self.options.lanes && state.best().is_some();
            if spawn {
                state.lanes_alive += 1;
            }
            spawn
        };
        if spawn {
            self.spawn_lane();
        }
    }

    /// One run of a lane: one job, then the next run when work waits.
    fn lane(self: Arc<Self>) {
        let started = {
            let mut state = self.lock();
            let started = if state.stopped { None } else { state.start_best() };
            if started.is_none() {
                state.lanes_alive -= 1;
            }
            started
        };
        let Some(started) = started else { return };
        if self.run(started, true) {
            self.spawn_lane();
        }
    }

    /// Runs a started job on this thread and files its result. With `from_lane`, returns whether
    /// the lane continues; otherwise the lane is given up here. A discarded result is dropped
    /// outside the lock while the job still counts as running, so `shutdown` waits for it.
    fn run(&self, started: Started<R>, from_lane: bool) -> bool {
        let Started { id, cancel, job } = started;
        let mut result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&cancel))).ok();
        let mut state = self.lock();
        if result.is_some() && state.discards(id) {
            drop(state);
            let discarded = result.take();
            // A destructor that panics must not leave the job listed as running.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(discarded)));
            state = self.lock();
        }
        let pos = state.running.iter().position(|r| r.id == id);
        let mut ended = pos.map(|i| state.running.swap_remove(i));
        let delivered = ended.is_some() && result.is_some();
        if let Some(result) = result
            && let Some(running) = ended.take()
        {
            state.finished.push_back(Finished { key: running.key, result });
        }
        let again = from_lane && !state.stopped && state.best().is_some();
        if from_lane && !again {
            state.lanes_alive -= 1;
        }
        drop(state);
        self.ended.notify_all();
        if delivered {
            self.wake.wake();
        }
        again
    }
}

/// A priority queue of background jobs, after LightCraft's `JobPool`.
///
/// - **Keys.** Each job has a key (a thumbnail's id, a folder's path). [`submit`](Self::submit)
///   replaces a queued job of the same key, so scrolling or a slider drag never builds a backlog.
///   A key runs one job at a time: a key's next job waits until its running one ends (overlapping
///   renders of one picture are mostly thrown away).
/// - **Order.** Highest [`Priority`] first; among equal priorities the newest first, or the oldest
///   with [`QueueOrder::OldestFirst`] ([`QueueOptions::order`]).
///   [`reprioritize`](Self::reprioritize) re-ranks the waiting jobs or drops them; dropping a key
///   whose job runs sets its [`Cancel`] and its result is never delivered.
/// - **Lanes.** At most [`QueueOptions::lanes`] jobs run at once, each started through the
///   host's [`Jobs::spawn`]. A lane runs one job per spawn and, when it ends and work is waiting,
///   spawns the next run; it ends when the queue is empty. So with `ThreadJobs` each job gets a
///   thread, nothing idles, and a `ManualJobs` run finishes exactly one job.
/// - **Results.** A finished job's result waits for [`try_recv`](Self::try_recv), in the order
///   jobs finished, and the queue calls its [`Wake`] once per finished job; the owner reads the
///   results in its next pass. Nothing polls on a timer.
/// - **Without lanes** (`lanes == 0`, wasm32 and tests) no job runs until
///   [`run_inline`](Self::run_inline) runs some on the calling thread.
/// - **End.** [`shutdown`](Self::shutdown) drops the waiting jobs, cancels the running ones and
///   waits, bounded, for them to end (a render still inside a GPU driver while the process exits
///   crashes there: storytold/lightcraft#620). Dropping the queue drops and cancels the same way without
///   waiting.
/// - **Destructors.** The queue drops a job that never runs, and a result it does not deliver,
///   outside its lock, so their destructors may call the queue. The queue catches a panic in the
///   destructor of a discarded result. A panic in the destructor of a job that never ran escapes
///   the call that dropped it.
///
/// `JobQueue<K, R>` is `Send + Sync` when `K` and `R` are `Send`, so it can live in egui memory or
/// an `Arc` shared by several widgets.
// lightcraft: crates/preview/src/pool.rs:1-140 (`JobPool`: slot replace, one job per slot, priority
// then newest first, `reprioritize`, `run_inline`, bounded `shutdown`).
pub struct JobQueue<K, R> {
    shared: Arc<Shared<K, R>>,
}

const _: () = {
    const fn send_sync<T: Send + Sync>() {}
    send_sync::<JobQueue<u64, Vec<u8>>>();
    send_sync::<Cancel>();
};

impl<K: Clone + Eq + Hash + Send + 'static, R: Send + 'static> JobQueue<K, R> {
    /// A queue whose lanes run on `jobs` (the host's: `Host::jobs_shared`) and that calls `wake`
    /// after each finished job. No lane starts before the first [`submit`](Self::submit).
    pub fn new(jobs: Arc<dyn Jobs>, wake: Wake, options: QueueOptions) -> Self {
        // new: lanes are spawned on demand by `submit` and by a lane that ends with work waiting.
        let state = State {
            queued: Vec::new(),
            running: Vec::new(),
            finished: VecDeque::new(),
            lanes_alive: 0,
            seq: 0,
            stopped: false,
            order: options.order,
        };
        Self { shared: Arc::new(Shared { state: Mutex::new(state), ended: Condvar::new(), jobs, wake, options }) }
    }

    /// Queues `job` for `key` at `priority`, replacing a waiting job of the same key (the replaced
    /// one is dropped unrun). When fewer than `lanes` lanes are alive, a lane is spawned through
    /// [`Jobs::spawn`] with [`QueueOptions::name`] (a spawn that drops the lane unrun gives its
    /// place back, so the next submit tries again). A job for a key that is running waits until
    /// that one ends. After [`shutdown`](Self::shutdown) the job is dropped.
    // lightcraft: crates/preview/src/pool.rs:182 `submit`.
    pub fn submit(&self, key: K, priority: Priority, job: impl FnOnce(&Cancel) -> R + Send + 'static) {
        // Declared before the guard, so it is dropped after the lock is released also when a key's `eq` panics.
        let mut replaced = None;
        {
            let mut state = self.shared.lock();
            if state.stopped {
                return;
            }
            // At most one job of a key waits.
            if let Some(waiting) = state.queued.iter().position(|q| q.key == key) {
                replaced = Some(state.queued.remove(waiting));
            }
            state.seq += 1;
            let seq = state.seq;
            state.queued.push(Queued { key, priority, seq, job: Box::new(job) });
        }
        // The new job starts also when the destructor of the replaced one panics.
        let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(replaced)));
        self.shared.spawn_lane_if_free();
        if let Err(panic) = dropped {
            std::panic::resume_unwind(panic);
        }
    }

    /// Whether the queue's lock is held now, for a test that drops a value of a job.
    #[cfg(test)]
    pub(crate) fn is_locked(&self) -> bool {
        !self.unlocked()()
    }

    /// Returns whether the queue's lock is free now (a poisoned one is), for a test's destructors to call.
    #[cfg(test)]
    pub(crate) fn unlocked(&self) -> impl Fn() -> bool + Send + 'static + use<K, R> {
        let shared = Arc::clone(&self.shared);
        move || !matches!(shared.state.try_lock(), Err(std::sync::TryLockError::WouldBlock))
    }

    /// Whether [`submit`](Self::submit) can run the job on the calling thread before it returns: the queue has
    /// lanes and its [`Jobs`] run inline.
    pub fn runs_inline(&self) -> bool {
        self.shared.options.lanes > 0 && self.shared.jobs.runs_inline()
    }

    /// Re-ranks the waiting jobs and the running ones: `f(key, priority)` returns the new priority,
    /// or `None` to drop the key. A dropped waiting job never runs; a dropped running job gets its
    /// [`Cancel`] set and its result is discarded. Returns the dropped keys, waiting ones first.
    /// Running jobs keep running at any priority they are given (the priority only orders the
    /// waiting ones). `f` runs under the queue's lock and must not call the queue; the dropped jobs are
    /// freed after the lock is released, so the destructors of what they own may. When `f` panics, the
    /// keys it has answered for keep their new priority or stay dropped, and the others stay as they were.
    // lightcraft: crates/preview/src/pool.rs:197 `reprioritize` (waiting jobs only; ours also
    // cancels running ones, so a thumbnail scrolled away stops decoding).
    pub fn reprioritize(&self, mut f: impl FnMut(&K, Priority) -> Option<Priority>) -> Vec<K> {
        // Declared before the guard: when `f` panics, these are dropped after the lock is released.
        let mut dropped = Vec::new();
        let mut unrun = Vec::new();
        let mut state = self.shared.lock();
        let rejected = state.queued.extract_if(.., |q| match f(&q.key, q.priority) {
            Some(priority) => {
                q.priority = priority;
                false
            }
            None => true,
        });
        for q in rejected {
            dropped.push(q.key);
            unrun.push(q.job);
        }
        for r in &mut state.running {
            if r.cancel.is_cancelled() {
                continue;
            }
            match f(&r.key, r.priority) {
                Some(priority) => r.priority = priority,
                None => {
                    r.cancel.cancel();
                    dropped.push(r.key.clone());
                }
            }
        }
        drop(state);
        drop(unrun);
        dropped
    }

    /// The oldest result not yet taken, if any. Results of cancelled jobs are never here.
    // lightcraft: crates/preview/src/pool.rs:224 `try_recv`.
    pub fn try_recv(&self) -> Option<Finished<K, R>> {
        self.shared.lock().finished.pop_front()
    }

    /// Runs up to `max_jobs` waiting jobs, best first, on the calling thread, and returns how
    /// many ran. Each result waits for [`try_recv`](Self::try_recv) and calls the wake, as from a
    /// lane. Used when `lanes == 0` (wasm32: the owner runs one per pass); with lanes it runs jobs
    /// beside them, still one per key.
    // lightcraft: crates/preview/src/pool.rs:237 `run_inline`.
    pub fn run_inline(&self, max_jobs: usize) -> usize {
        let mut ran = 0;
        while ran < max_jobs {
            let started = {
                let mut state = self.shared.lock();
                if state.stopped {
                    break;
                }
                state.start_best()
            };
            let Some(started) = started else { break };
            self.shared.run(started, false);
            ran += 1;
        }
        // The last inline job may have been the only thing keeping a waiting job of its key from
        // starting: give that job a lane.
        self.shared.spawn_lane_if_free();
        ran
    }

    /// Finishes the queue's work now: runs the waiting jobs on the calling thread, best first, and waits up to
    /// `timeout` for the ones running on lanes (and for the jobs of their keys that wait behind them). Returns whether
    /// nothing is left waiting or running; each result waits for [`try_recv`](Self::try_recv) as from a lane. For an
    /// owner that must show finished work at once (automation's "wait for the preview", tests). Never waits for a
    /// job running on the calling thread.
    /// Without a ticking clock, runs inline work and returns false if another lane is busy.
    pub fn finish(&self, timeout: Duration) -> bool {
        let me = thread::current().id();
        let timeout = lane_timeout(timeout);
        let deadline = Instant::now().checked_add(timeout);
        loop {
            // The search for a job to start and the look at the running ones share one lock: a lane's job that ended
            // between them would leave its key's next job waiting with nothing running.
            let mut state = self.shared.lock();
            if let Some(started) = state.start_best() {
                drop(state);
                self.shared.run(started, false);
                continue;
            }
            if !state.running.iter().any(|r| r.thread != me) {
                // Nothing runs elsewhere: done, or the waiting jobs' keys run on this thread.
                return state.queued.is_empty();
            }
            let left = match deadline {
                Some(deadline) => deadline.saturating_duration_since(Instant::now()),
                None => timeout,
            };
            if left.is_zero() {
                return false;
            }
            // A lane's job ending may free a key whose next job waits: run it on the next turn.
            drop(self.shared.ended.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()));
        }
    }

    /// Gives waiting work a lane when none is alive: a lane the host dropped unrun (a refused spawn) left jobs
    /// waiting that no later [`submit`](Self::submit) may come to start. An owner that keeps polling a
    /// waiting job calls it each pass; it does nothing while a lane is alive or nothing waits.
    pub fn resume(&self) {
        let spawn = {
            let mut state = self.shared.lock();
            let spawn = !state.stopped && state.lanes_alive == 0 && self.shared.options.lanes > 0 && state.best().is_some();
            if spawn {
                state.lanes_alive += 1;
            }
            spawn
        };
        if spawn {
            self.shared.spawn_lane();
        }
    }

    /// Whether a job for `key` is waiting or running.
    pub fn contains(&self, key: &K) -> bool {
        let state = self.shared.lock();
        state.queued.iter().any(|q| q.key == *key) || state.running.iter().any(|r| r.key == *key)
    }

    /// Jobs waiting, running and finished.
    pub fn counts(&self) -> QueueCounts {
        let state = self.shared.lock();
        QueueCounts { queued: state.queued.len(), running: state.running.len(), finished: state.finished.len() }
    }

    /// Stops the queue: waiting jobs are dropped, running ones are cancelled, no new job starts,
    /// and the call waits up to `timeout` for the running ones to end. Returns whether every one
    /// has; one that hasn't is left to end on its own and its result is discarded. For owners about
    /// to end the process (`std::process::exit` never drops the queue). Never waits for a job
    /// running on the calling thread (a queue shut down by one of its own jobs).
    /// Without a ticking clock, requests cancellation and returns without waiting for other lanes.
    // lightcraft: crates/preview/src/pool.rs:155 `shutdown` (storytold/lightcraft#620).
    pub fn shutdown(&self, timeout: Duration) -> bool {
        let me = thread::current().id();
        let timeout = lane_timeout(timeout);
        let deadline = Instant::now().checked_add(timeout);
        let unrun = self.shared.lock().stop();
        drop(unrun);
        let mut state = self.shared.lock();
        loop {
            if !state.running.iter().any(|r| r.thread != me) {
                return true;
            }
            let left = match deadline {
                Some(deadline) => deadline.saturating_duration_since(Instant::now()),
                None => timeout,
            };
            if left.is_zero() {
                return false;
            }
            state = self.shared.ended.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl<K, R> Drop for JobQueue<K, R> {
    /// Drops the waiting jobs and cancels the running ones, without waiting.
    fn drop(&mut self) {
        // new: dropping never blocks the UI thread; `shutdown` is the waiting form.
        let unrun = self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).stop();
        drop(unrun);
    }
}
