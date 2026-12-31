//! `TextureLoader<K>`: a `TextureStore` fed by background jobs on a `craft_host::queue::JobQueue` per context.

use super::RecordedPicture;
use super::store::{Revision, RevisionGuard, TextureKey, TextureLedger, TextureState, TextureStore, TextureStoreOptions, keep_recorded};
use super::words::TextureWords;
use crate::runtime::egui::repaint::JobWake;
use crate::runtime::egui::{memory, pass, repaint};
use crate::runtime::env::Env;
use crate::runtime::replay;
use craft_host::Jobs;
use craft_host::queue::{Cancel, JobQueue, QueueOptions};
use egui::{Color32, ColorImage, Context};
use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

pub use craft_host::queue::Priority;

/// A loader's settings, read when it is created (`TextureLoader::in_context`).
#[derive(Clone)]
#[non_exhaustive]
pub struct LoaderOptions {
    /// Settings of the loader's store.
    pub store: TextureStoreOptions,
    /// Jobs running at once; 0 runs one job per frame on the UI thread (wasm32).
    pub lanes: usize,
    /// Where the lanes run. `None`: the installed host's `Jobs`, else the jobs the runtime was installed with (inline
    /// in tests and story trials), else `craft_host::default_jobs()` (threads on native targets, one job per frame on
    /// wasm32). Stories and tests pass a `ManualJobs` to finish one job at a time.
    pub jobs: Option<Arc<dyn Jobs>>,
    /// Where the store reports its held bytes and hears a request to evict.
    pub ledger: Option<Arc<dyn TextureLedger>>,
}

impl LoaderOptions {
    /// Thumbnail budgets, the machine's lanes, the host's jobs.
    pub fn new() -> Self {
        Self { store: TextureStoreOptions::thumbnails(), lanes: QueueOptions::default_lanes(), jobs: None, ledger: None }
    }

    /// Where the store reports its held bytes and hears a request to evict.
    #[must_use]
    pub fn ledger(mut self, ledger: Arc<dyn TextureLedger>) -> Self {
        self.ledger = Some(ledger);
        self
    }

    /// Settings of the loader's store.
    #[must_use]
    pub fn store(mut self, store: TextureStoreOptions) -> Self {
        self.store = store;
        self
    }

    /// Jobs running at once.
    #[must_use]
    pub fn lanes(mut self, lanes: usize) -> Self {
        self.lanes = lanes;
        self
    }

    /// Where the lanes run.
    #[must_use]
    pub fn jobs(mut self, jobs: Arc<dyn Jobs>) -> Self {
        self.jobs = Some(jobs);
        self
    }
}

impl Default for LoaderOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl Debug for LoaderOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoaderOptions")
            .field("store", &self.store)
            .field("lanes", &self.lanes)
            .field("jobs", &self.jobs.is_some())
            .field("ledger", &self.ledger.is_some())
            .finish()
    }
}

/// What a background job makes when it succeeds: a picture, or the answer that the key has none.
#[derive(Debug)]
#[non_exhaustive]
pub enum LoadedPicture {
    /// The picture to upload.
    Image(ColorImage),
    /// The key has no picture (a file the decoder doesn't read): stored with `TextureStore::put_empty`, so its state
    /// is `Empty` and the row paints its own tile.
    Blank,
}

impl From<ColorImage> for LoadedPicture {
    fn from(image: ColorImage) -> Self {
        Self::Image(image)
    }
}

/// Why a job made no picture. A job carries no text: the state carries this value and the painter words it at run
/// time with `LoadFailure::text`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadFailure {
    /// The file or page the picture comes from is gone.
    Missing,
    /// It exists but could not be read or decoded.
    Unreadable,
    /// The job panicked. The loader makes this itself.
    Panicked,
    /// The source's own message, already in the user's language (a decoder's error text).
    Message(String),
}

impl LoadFailure {
    /// The failure tooltip in the words of the scope (`cx.words::<TextureWords>()`).
    pub fn text<'a>(&'a self, words: &'a TextureWords) -> &'a str {
        match self {
            Self::Missing => words.missing.as_str(),
            Self::Unreadable => words.unreadable.as_str(),
            Self::Panicked => words.panicked.as_str(),
            Self::Message(message) => message,
        }
    }
}

/// What a loader job returns: a `LoadedPicture`, or why there is none.
pub type LoadResult = Result<LoadedPicture, LoadFailure>;

/// A key's job in flight: the revision it makes and when it was last asked for.
struct Asked {
    revision: Revision,
    priority: Priority,
    /// The last frame a painter asked for the key.
    frame: u64,
    /// The pass time the job was queued, for `TextureLoader::waited`.
    queued: f64,
}

type GuardedResult = (Revision, LoadResult, RevisionGuard);
type Finished<K> = (K, Revision, LoadResult, RevisionGuard);
type Waiting<K> = Arc<Mutex<Vec<Finished<K>>>>;

/// A loader's jobs: the queue and what goes with it.
struct Work<K> {
    lanes: usize,
    queue: Arc<JobQueue<K, GuardedResult>>,
    /// The queue's wake, armed while its lanes run jobs.
    wake: JobWake,
    /// Finished results waiting for upload allowance, oldest first.
    waiting: Waiting<K>,
}

impl<K> Clone for Work<K> {
    fn clone(&self) -> Self {
        Self { lanes: self.lanes, queue: Arc::clone(&self.queue), wake: self.wake.clone(), waiting: Arc::clone(&self.waiting) }
    }
}

impl<K: TextureKey> Work<K> {
    /// Takes the results that wait for upload allowance and the ones on the queue, oldest first.
    fn take_finished(&self) -> Vec<Finished<K>> {
        let mut results = std::mem::take(&mut *self.waiting.lock().unwrap_or_else(PoisonError::into_inner));
        while let Some(finished) = self.queue.try_recv() {
            let (revision, result, guard) = finished.result;
            results.push((finished.key, revision, result, guard));
        }
        results
    }

    /// Puts `results`, taken before, back in front of the waiting ones.
    fn put_back(&self, results: Vec<Finished<K>>) {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).splice(0..0, results);
    }
}

struct Pool<K> {
    work: Work<K>,
    asked: HashMap<K, Asked>,
    /// The frame the pass work last ran in, so it runs once per frame.
    polled: Option<u64>,
}

/// The loaders of one context and key type, by salt.
struct Pools<K> {
    by_salt: HashMap<u64, Pool<K>>,
}

impl<K> Default for Pools<K> {
    fn default() -> Self {
        Self { by_salt: HashMap::new() }
    }
}

/// A `TextureStore` whose pictures are made by background jobs: FilmCraft's frames, PdfCraft's pages and the
/// thumbnails of a list. The queue is a `JobQueue` of the context, built the way `Remember::pending` builds its own.
///
/// - **One frame.** The first call in a frame (`request`, `ask`, `submit`) takes finished results off the queue and
///   uploads them in the order they finished, while `TextureStore::allow_upload` allows (16 and 16 MiB per frame by
///   default). The rest wait for later frames and the loader asks for the next pass at once. A result for a
///   revision other than the one last asked for is discarded; a `LoadedPicture::Blank` answer is stored with
///   `TextureStore::put_empty` and a failure with `TextureStore::put_failure`.
/// - **Dropping.** In that first call, keys nobody asked for in this frame or the previous one are dropped in every
///   state of their job: queued jobs leave the queue, running ones are cancelled and finished results are discarded
///   unstored: rows scrolled away, a panel closed. A frame that does not draw the list asks for nothing, so its jobs
///   are dropped at the next frame that draws. Asked keys move to the priority they were last asked with.
/// - **Failures.** A job returns a `LoadFailure`; the state carries it. A job that panics is stored as
///   `LoadFailure::Panicked`.
/// - **Waking.** The queue asks for a pass when a job finishes; no timed repaint. A `Loading` answer notes the asking
///   code as still moving (`runtime::replay`), so a settled memoized view that shows a stand-in runs in that pass, asks
///   again and shows the finished picture, and its asking keeps the job. The queue holds the context only while its
///   jobs are queued or running, so a context the app drops is freed once they end.
/// - **Without lanes** (`lanes == 0`) the first call in a frame runs one job inline.
pub struct TextureLoader<K: TextureKey> {
    store: TextureStore<K>,
    /// The jobs this handle was made with. `Thumbnails::remove` can have taken them out of the context since, so a
    /// call that has the context uses `TextureLoader::work`.
    made_with: Work<K>,
}

impl<K: TextureKey> Clone for TextureLoader<K> {
    fn clone(&self) -> Self {
        Self { store: self.store.clone(), made_with: self.made_with.clone() }
    }
}

impl<K: TextureKey> TextureLoader<K> {
    /// Seconds `key` has waited for its picture since its job was queued, by the pass clock; `None` when no job of
    /// the key is queued or running.
    pub fn waited(&self, ctx: &Context, key: &K) -> Option<f64> {
        let now = pass::now(ctx);
        self.with(ctx, |pool| pool.asked.get(key).map(|asked| (now - asked.queued).max(0.0)))
    }

    /// The loader of `ctx` under `salt`, made with `options` the first time; its store is
    /// `TextureStore::in_context` under the same salt and keeps the first ledger given. Later calls with the same
    /// salt get the same loader and ignore `options`.
    pub fn in_context(ctx: &Context, salt: impl Hash + Debug, options: LoaderOptions) -> Self {
        let store = TextureStore::in_context(ctx, &salt, options.store);
        if let Some(ledger) = options.ledger {
            store.set_ledger(ctx, ledger);
        }
        let id = store.salt();
        let known = memory::with(ctx, |pools: &mut Pools<K>| pools.by_salt.get(&id).map(|pool| pool.work.clone()));
        let made_with = match known {
            Some(known) => known,
            None => {
                let jobs = options.jobs.unwrap_or_else(|| Env::jobs_of(ctx));
                let wake = JobWake::default();
                let queue = Arc::new(JobQueue::new(
                    jobs,
                    wake.wake(),
                    QueueOptions { lanes: options.lanes, name: "craft-textures", ..QueueOptions::default() },
                ));
                let work = Work { lanes: options.lanes, queue, wake, waiting: Arc::default() };
                memory::with(ctx, |pools: &mut Pools<K>| pools.by_salt.entry(id).or_insert_with(|| Pool::new(work)).work.clone())
            }
        };
        Self { store, made_with }
    }

    /// The loader's store: `state`, `forget`, `retain` and `statistics` work on it as on any store.
    pub fn cache(&self) -> &TextureStore<K> {
        &self.store
    }

    /// What `key` shows for `revision`, queueing the job `job()` makes when the store has nothing for this revision
    /// and no job for it is queued or running: `ask`, then `submit`. `job` is called only when a job is queued.
    pub fn request<J>(&self, ctx: &Context, key: &K, revision: Revision, priority: Priority, job: impl FnOnce() -> J) -> TextureState
    where
        J: FnOnce(&Cancel) -> LoadResult + Send + 'static,
    {
        match self.ask(ctx, key, revision, priority) {
            Some(state) => state,
            None if !crate::runtime::measure::effect(ctx, "textures::request") => self.store.state(ctx, key, revision),
            None => self.submit(ctx, key.clone(), revision, priority, job()),
        }
    }

    /// What `key` shows for `revision` when that is known without a new job: `Some` of the store's `Ready`, `Empty`
    /// or `Failed`, or `Some(Loading { stand_in })` while a job for this revision is queued or running; `None` when
    /// a job is needed. Marks the key asked for in this frame at `priority`, so its job is kept.
    ///
    /// A memoized view that is recorded keeps the picture it is given at [`Priority::VISIBLE`] or above. Below that the
    /// picture is out of view, asked for ahead of time: a view that draws it all the same keeps it with
    /// [`TextureStore::keep_for_replay`]. `request` and `submit` do the same.
    pub fn ask(&self, ctx: &Context, key: &K, revision: Revision, priority: Priority) -> Option<TextureState> {
        self.run_frame_work(ctx);
        // Only an answer the caller gets is one a recorded view draws: a stand-in that a new picture replaces now is not.
        let (state, recorded) = self.store.peek(ctx, key, revision);
        if let TextureState::Ready(_) | TextureState::Empty | TextureState::Failed { .. } = state {
            keep_visible(ctx, recorded, priority);
            return Some(state);
        }
        let frame = pass::root_frame_nr(ctx);
        self.with(ctx, |pool| {
            let asked = pool.asked.get_mut(key).filter(|asked| asked.revision == revision)?;
            asked.priority = priority;
            asked.frame = frame;
            Some(())
        })?;
        keep_visible(ctx, recorded, priority);
        replay::note_unsettled(ctx);
        Some(TextureState::Loading { stand_in: state.shown(), waited: None })
    }

    /// Queues `job` making `key`'s picture at `revision`, replacing a queued job of the key, and returns `Loading`
    /// with the key's old picture as the stand-in. Marks the key asked for in this frame.
    pub fn submit(
        &self,
        ctx: &Context,
        key: K,
        revision: Revision,
        priority: Priority,
        job: impl FnOnce(&Cancel) -> LoadResult + Send + 'static,
    ) -> TextureState {
        self.submit_guarded(ctx, key, revision, priority, None, job)
    }

    /// Carries the lease through a queued job, its result and the installed cache entry.
    pub(super) fn submit_guarded(
        &self,
        ctx: &Context,
        key: K,
        revision: Revision,
        priority: Priority,
        guard: RevisionGuard,
        job: impl FnOnce(&Cancel) -> LoadResult + Send + 'static,
    ) -> TextureState {
        if !crate::runtime::measure::effect(ctx, "textures::submit") {
            return self.store.state(ctx, &key, revision);
        }
        self.run_frame_work(ctx);
        let (state, recorded) = self.store.peek(ctx, &key, revision);
        keep_visible(ctx, recorded, priority);
        let stand_in = state.shown();
        let frame = pass::root_frame_nr(ctx);
        let queued = pass::now(ctx);
        let work = self.with(ctx, |pool| {
            pool.asked.insert(key.clone(), Asked { revision, priority, frame, queued });
            pool.work.clone()
        });
        // Counted before the wake is armed, so a `retain` on another thread sees the job that is about to be queued.
        let mut live = work.wake.job();
        work.wake.arm(ctx);
        // A panicking job is a failure, not a key that stays Loading for good.
        work.queue.submit(key, priority, move |cancel| {
            live.started();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(cancel))).unwrap_or(Err(LoadFailure::Panicked));
            (revision, result, guard)
        });
        if work.lanes == 0 {
            // The job runs in the next frame's `run_frame_work`; the web repaints only on input.
            repaint::request(ctx);
        }
        replay::note_unsettled(ctx);
        TextureState::Loading { stand_in, waited: None }
    }

    /// Whether [`submit`](Self::submit) can run the job on the calling thread (`JobQueue::runs_inline`).
    ///
    /// Answers for the jobs this handle was made with: a handle kept from before `Thumbnails::remove` does not see the
    /// ones its salt was made again with.
    pub fn runs_inline(&self) -> bool {
        self.made_with.queue.runs_inline()
    }

    /// Like `runs_inline`, for the jobs `submit` uses now.
    pub(super) fn runs_inline_now(&self, ctx: &Context) -> bool {
        self.work(ctx).queue.runs_inline()
    }

    /// Retire a document's queued, running and completed work as well as its uploaded pictures.
    /// Late completions must not repopulate the store after a document switch.
    pub fn retain(&self, ctx: &Context, mut keep: impl FnMut(&K) -> bool) {
        let keys = self.with(ctx, |p| p.asked.keys().cloned().collect::<Vec<_>>());
        let removed: std::collections::HashSet<_> = keys.into_iter().filter(|k| !keep(k)).collect();
        self.with(ctx, |p| p.asked.retain(|k, _| !removed.contains(k)));
        let work = self.work(ctx);
        work.queue.reprioritize(|k, priority| (!removed.contains(k)).then_some(priority));
        // A job dropped unrun calls no wake, so an armed wake would hold the context.
        work.wake.arm_while(ctx, || {
            let counts = work.queue.counts();
            counts.queued + counts.running
        });
        if Self::discard_unasked(ctx, self.store.salt(), &work) {
            // The disarmed wake may have missed the end of the job that made the result.
            repaint::request(ctx);
        }
        self.store.retain(ctx, keep);
    }

    /// The keys that the loader under `id` is asked for now, with their revisions; none while its jobs are not `work`.
    fn asked_of(ctx: &Context, id: u64, work: &Work<K>) -> HashMap<K, Revision> {
        memory::with(ctx, |pools: &mut Pools<K>| {
            let pool = pools.by_salt.get(&id).filter(|pool| Arc::ptr_eq(&pool.work.queue, &work.queue));
            pool.map(Pool::asked_revisions).unwrap_or_default()
        })
    }

    /// Drops the finished results of `work` that nobody asks for now, with no lock held. The guard of a job dropped
    /// just before can have asked for its key again, and a lane can have finished that new job already: its result
    /// stays, because the request would wait for it without end. Returns whether any result stays.
    fn discard_unasked(ctx: &Context, id: u64, work: &Work<K>) -> bool {
        let finished = work.take_finished();
        let asked = Self::asked_of(ctx, id, work);
        let (kept, unasked): (Vec<_>, Vec<_>) = finished.into_iter().partition(|(key, revision, _, _)| asked.get(key) == Some(revision));
        let stays = !kept.is_empty();
        work.put_back(kept);
        drop(unasked);
        stays
    }

    /// Stops the loader's queue: waiting jobs are dropped, running ones are cancelled, and the call waits up to
    /// `timeout` for them to end. Returns whether every job has. For an app about to exit the process.
    ///
    /// Stops the jobs this handle was made with: a handle kept from before `Thumbnails::remove` does not stop the ones
    /// its salt was made again with, so call it on a handle from the latest `in_context`.
    pub fn shutdown(&self, timeout: std::time::Duration) -> bool {
        let work = &self.made_with;
        let stopped = work.queue.shutdown(timeout);
        work.wake.disarm();
        drop(work.take_finished());
        stopped
    }

    /// Removes the loader of `ctx` under `salt` and its store: waiting jobs are dropped, running ones are cancelled
    /// without waiting for them, and finished results are discarded. A store without a loader goes too.
    pub(super) fn remove(ctx: &Context, salt: impl Hash) {
        let id = TextureStore::<K>::salt_of(&salt);
        let pool = memory::with(ctx, |pools: &mut Pools<K>| pools.by_salt.remove(&id));
        // No later pass takes this queue's results, so a job still running must not hold the context. Before any code of
        // the app runs: the ledger or a dropped guard can ask a kept handle again, which arms the wake for its new job.
        if let Some(Pool { work, .. }) = &pool {
            work.wake.disarm();
        }
        // Both are out of the context before anything of the app is dropped: a guard's destructor can make the
        // thumbnails of this salt again, and those stay.
        let entries = TextureStore::<K>::remove(ctx, id);
        if let Some(Pool { work, .. }) = pool {
            // The ledger heard of the removal just now, and what it asked for since stays.
            let asked = Self::asked_of(ctx, id, &work);
            work.queue.reprioritize(|key, priority| asked.contains_key(key).then_some(priority));
            Self::discard_unasked(ctx, id, &work);
        }
        drop(entries);
    }

    /// The jobs of the loader's salt now. They are other ones than this handle was made with when the salt was removed
    /// and made again, and the next removal looks only at these.
    fn work(&self, ctx: &Context) -> Work<K> {
        self.with(ctx, |pool| pool.work.clone())
    }

    /// Runs `f` on the loader's state under the service lock; a handle whose salt was removed puts its own jobs back.
    /// `f` runs no app code and makes no call that reaches the context.
    fn with<R>(&self, ctx: &Context, f: impl FnOnce(&mut Pool<K>) -> R) -> R {
        memory::with(ctx, |pools: &mut Pools<K>| f(pools.by_salt.entry(self.store.salt()).or_insert_with(|| Pool::new(self.made_with.clone()))))
    }

    /// In the first call of a frame, runs the frame's work: an inline job when there are no lanes, dropping the jobs
    /// and results of keys nobody asked for, then storing finished results while the store's upload allowance lasts.
    /// A result for another revision than the one last asked for is discarded. A rerun pass in the same frame
    /// does not drain the queue or run another inline job; requests in that pass still mark their keys asked.
    fn run_frame_work(&self, ctx: &Context) {
        let frame = pass::root_frame_nr(ctx);
        let first = self.with(ctx, |pool| pool.polled.replace(frame) != Some(frame));
        if !first {
            return;
        }
        let wanted: HashMap<K, Priority> = self.with(ctx, |pool| {
            let recent = frame.saturating_sub(1);
            pool.asked.retain(|_, asked| asked.frame >= recent);
            pool.asked.iter().map(|(key, asked)| (key.clone(), asked.priority)).collect()
        });
        // Cancellation can drop app-owned leases; their destructors must run outside runtime memory's lock.
        let work = self.work(ctx);
        work.queue.reprioritize(|key, _| wanted.get(key).copied());
        work.wake.arm_while(ctx, || {
            let counts = work.queue.counts();
            counts.queued + counts.running
        });
        if work.lanes == 0 {
            work.queue.run_inline(1);
        }
        let finished = work.take_finished();
        // Read after the jobs were dropped: a dropped guard can have asked for its key again, and that job can be among
        // the finished ones.
        let asked = self.with(ctx, |pool| pool.asked_revisions());
        let mut batch = finished.into_iter().filter(|(key, revision, _, _)| asked.get(key) == Some(revision));
        let mut stored = Vec::new();
        let mut deferred = Vec::new();
        while let Some((key, revision, result, guard)) = batch.next() {
            match result {
                Ok(LoadedPicture::Image(image)) => {
                    if !self.store.allow_upload(ctx, image.pixels.len() * size_of::<Color32>()) {
                        deferred.push((key, revision, Ok(LoadedPicture::Image(image)), guard));
                        deferred.extend(batch);
                        repaint::request(ctx);
                        break;
                    }
                    self.store.put_guarded(ctx, key.clone(), revision, image, guard);
                }
                Ok(LoadedPicture::Blank) => self.store.put_empty_guarded(ctx, key.clone(), revision, guard),
                Err(failure) => self.store.put_failure_guarded(ctx, key.clone(), revision, failure, guard),
            }
            stored.push(key);
        }
        self.with(ctx, |pool| {
            for key in &stored {
                pool.asked.remove(key);
            }
        });
        work.put_back(deferred);
    }
}

/// `keep_recorded` for a picture asked for at `priority`: one asked for ahead of time is not drawn, so the recording
/// keeps nothing of it.
pub(super) fn keep_visible(ctx: &Context, recorded: Option<RecordedPicture>, priority: Priority) {
    if priority >= Priority::VISIBLE {
        keep_recorded(ctx, recorded);
    }
}

impl<K: TextureKey> Pool<K> {
    fn new(work: Work<K>) -> Self {
        Self { work, asked: HashMap::new(), polled: None }
    }

    /// The revision last asked for of each key.
    fn asked_revisions(&self) -> HashMap<K, Revision> {
        self.asked.iter().map(|(key, asked)| (key.clone(), asked.revision)).collect()
    }
}
