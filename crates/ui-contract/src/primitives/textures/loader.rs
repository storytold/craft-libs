//! `TextureLoader<K>`: a `TextureStore` fed by background jobs on a `craft_host::queue::JobQueue` per context.

use super::store::{RegionPatch, Revision, RevisionGuard, TextureKey, TextureLedger, TextureState, TextureStore, TextureStoreOptions};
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
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// Replaces the part of the resident picture at `origin` with `image`, in place, when the resident texture is
    /// still at `baseline` (`TextureStore::put_region_checked`); the loader reports a rejected patch through
    /// [`TextureLoader::patch_rejected`] so the caller can fall back to a full `Image`. Construct with
    /// [`LoadedPicture::region`].
    #[non_exhaustive]
    Region {
        /// Expected baseline revision of the resident texture. The patch is rejected when it has moved on.
        baseline: Revision,
        /// Top-left texel [x, y] of the region to replace in the stored image.
        origin: [u32; 2],
        /// The new pixels for the region.
        image: ColorImage,
    },
    /// The key has no picture (a file the decoder doesn't read): stored with `TextureStore::put_empty`, so its state
    /// is `Empty` and the row paints its own tile.
    Blank,
}

impl LoadedPicture {
    /// A region patch against resident revision `baseline` at top-left texel `origin` (see the `Region` variant).
    #[must_use]
    pub fn region(baseline: Revision, origin: [u32; 2], image: ColorImage) -> Self {
        Self::Region { baseline, origin, image }
    }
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
    /// Monotonic per-loader request identity: a superseded request's result is told apart from its replacement's
    /// even at the same revision.
    id: u64,
    revision: Revision,
    priority: Priority,
    /// The last frame a painter asked for the key.
    frame: u64,
    /// The pass time the job was queued, for `TextureLoader::waited`.
    queued: f64,
    /// Set when the request is cancelled or superseded; checked atomically at every store publication point.
    cancelled: Arc<AtomicBool>,
}

type GuardedResult = (u64, Revision, LoadResult, RevisionGuard);
type Finished<K> = (K, u64, Revision, LoadResult, RevisionGuard);
type Waiting<K> = Arc<Mutex<Vec<Finished<K>>>>;

struct Pool<K> {
    lanes: usize,
    queue: Arc<JobQueue<K, GuardedResult>>,
    /// The queue's wake, armed while its lanes run jobs.
    wake: JobWake,
    asked: HashMap<K, Asked>,
    next_id: u64,
    /// Revisions whose region patch was rejected, so [`TextureLoader::patch_rejected`] can report them and the
    /// caller can submit a full image instead.
    rejected_patches: HashMap<K, Revision>,
    /// The frame the pass work last ran in, so it runs once per frame.
    polled: Option<u64>,
    /// Finished results waiting for upload allowance, oldest first.
    waiting: Waiting<K>,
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
    queue: Arc<JobQueue<K, GuardedResult>>,
    wake: JobWake,
    lanes: usize,
    waiting: Waiting<K>,
}

impl<K: TextureKey> Clone for TextureLoader<K> {
    fn clone(&self) -> Self {
        Self {
            store: self.store.clone(),
            queue: Arc::clone(&self.queue),
            wake: self.wake.clone(),
            lanes: self.lanes,
            waiting: Arc::clone(&self.waiting),
        }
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
        let known = memory::with(ctx, |pools: &mut Pools<K>| {
            pools.by_salt.get(&id).map(|pool| (Arc::clone(&pool.queue), pool.wake.clone(), pool.lanes, Arc::clone(&pool.waiting)))
        });
        let (queue, wake, lanes, waiting) = match known {
            Some(known) => known,
            None => {
                let jobs = options.jobs.unwrap_or_else(|| Env::jobs_of(ctx));
                let wake = JobWake::default();
                let queue = Arc::new(JobQueue::new(
                    jobs,
                    wake.wake(),
                    QueueOptions { lanes: options.lanes, name: "craft-textures", ..QueueOptions::default() },
                ));
                memory::with(ctx, |pools: &mut Pools<K>| {
                    let pool = pools.by_salt.entry(id).or_insert_with(|| Pool::new(queue, wake, options.lanes));
                    (Arc::clone(&pool.queue), pool.wake.clone(), pool.lanes, Arc::clone(&pool.waiting))
                })
            }
        };
        Self { store, queue, wake, lanes, waiting }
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
    pub fn ask(&self, ctx: &Context, key: &K, revision: Revision, priority: Priority) -> Option<TextureState> {
        self.run_frame_work(ctx);
        let state = match self.store.state(ctx, key, revision) {
            settled @ (TextureState::Ready(_) | TextureState::Empty | TextureState::Failed { .. }) => return Some(settled),
            other => other,
        };
        let frame = pass::root_frame_nr(ctx);
        self.with(ctx, |pool| {
            let asked = pool.asked.get_mut(key).filter(|asked| asked.revision == revision)?;
            asked.priority = priority;
            asked.frame = frame;
            Some(())
        })?;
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
        let stand_in = self.store.state(ctx, &key, revision).shown();
        let frame = pass::root_frame_nr(ctx);
        let queued = pass::now(ctx);
        // The request id is assigned and the previous request for the key superseded atomically under the lock.
        // Submits run on the calling (UI) thread, so enqueuing right after, outside the lock, cannot reorder two
        // submits: `submit` itself may run the job and its wake on this thread, which must never happen under the
        // service mutex (`with`'s contract forbids app code and context calls there).
        let id = self.with(ctx, |pool| {
            pool.next_id += 1;
            let id = pool.next_id;
            if let Some(old) =
                pool.asked.insert(key.clone(), Asked { id, revision, priority, frame, queued, cancelled: Arc::new(AtomicBool::new(false)) })
            {
                old.cancelled.store(true, Ordering::Release);
            }
            pool.rejected_patches.remove(&key);
            id
        });
        self.wake.arm(ctx);
        let mut live = self.wake.job();
        // A panicking job is a failure, not a key that stays Loading for good.
        self.queue.submit(key, priority, move |cancel| {
            live.started();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(cancel))).unwrap_or(Err(LoadFailure::Panicked));
            (id, revision, result, guard)
        });
        if self.lanes == 0 {
            // The job runs in the next frame's `run_frame_work`; the web repaints only on input.
            repaint::request(ctx);
        }
        replay::note_unsettled(ctx);
        TextureState::Loading { stand_in, waited: None }
    }

    /// Whether [`submit`](Self::submit) can run the job on the calling thread (`JobQueue::runs_inline`).
    pub fn runs_inline(&self) -> bool {
        self.queue.runs_inline()
    }

    /// Runs this frame's work if not yet run in this frame: receiving finished jobs from the queue and uploading
    /// results to the store within the frame upload allowance.
    pub fn poll(&self, ctx: &Context) {
        self.run_frame_work(ctx);
    }

    /// Whether the most recent `LoadedPicture::Region` for `key` at `revision` was rejected by the store, so the
    /// caller can fall back to a full `LoadedPicture::Image`. Polls finished work first.
    pub fn patch_rejected(&self, ctx: &Context, key: &K, revision: Revision) -> bool {
        self.poll(ctx);
        self.with(ctx, |pool| pool.rejected_patches.get(key) == Some(&revision))
    }

    /// Discards any pending asked or waiting request for `key` and cancels its running queue job: a result that
    /// already reached the loader is dropped unstored (its cancellation token is set), and a job still running
    /// cannot publish when it finishes. Cancelling queued work runs destructors, so the queue is told outside the
    /// loader's lock.
    pub fn cancel(&self, ctx: &Context, key: &K) {
        self.with(ctx, |pool| {
            if let Some(old) = pool.asked.remove(key) {
                old.cancelled.store(true, Ordering::Release);
            }
            pool.rejected_patches.remove(key);
        });
        self.queue.reprioritize(|k, priority| if k == key { None } else { Some(priority) });
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).retain(|(k, _, _, _, _)| k != key);
    }

    /// Retire a document's queued, running and completed work as well as its uploaded pictures.
    /// Late completions must not repopulate the store after a document switch.
    pub fn retain(&self, ctx: &Context, mut keep: impl FnMut(&K) -> bool) {
        let keys = self.with(ctx, |p| p.asked.keys().cloned().collect::<Vec<_>>());
        let removed: std::collections::HashSet<_> = keys.into_iter().filter(|k| !keep(k)).collect();
        self.with(ctx, |p| {
            for key in &removed {
                if let Some(old) = p.asked.remove(key) {
                    old.cancelled.store(true, Ordering::Release);
                }
                p.rejected_patches.remove(key);
            }
        });
        self.queue.reprioritize(|k, priority| (!removed.contains(k)).then_some(priority));
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(finished) = self.queue.try_recv() {
            let (id, revision, result, guard) = finished.result;
            waiting.push((finished.key, id, revision, result, guard));
        }
        waiting.retain(|(k, _, _, _, _)| !removed.contains(k));
        drop(waiting);
        self.store.retain(ctx, keep);
    }

    /// Stops the loader's queue: waiting jobs are dropped, running ones are cancelled, and the call waits up to
    /// `timeout` for them to end. Returns whether every job has. For an app about to exit the process.
    pub fn shutdown(&self, timeout: std::time::Duration) -> bool {
        let stopped = self.queue.shutdown(timeout);
        self.wake.disarm();
        let waiting = std::mem::take(&mut *self.waiting.lock().unwrap_or_else(PoisonError::into_inner));
        drop(waiting);
        while let Some(finished) = self.queue.try_recv() {
            drop(finished);
        }
        stopped
    }

    /// Runs `f` on the loader's state under the service lock. `f` runs no app code and makes no call that reaches
    /// the context.
    fn with<R>(&self, ctx: &Context, f: impl FnOnce(&mut Pool<K>) -> R) -> R {
        memory::with(ctx, |pools: &mut Pools<K>| {
            let pool = pools.by_salt.entry(self.store.salt()).or_insert_with(|| Pool::new(Arc::clone(&self.queue), self.wake.clone(), self.lanes));
            f(pool)
        })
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
        let wanted: HashMap<K, (u64, Revision, Priority)> = self.with(ctx, |pool| {
            let recent = frame.saturating_sub(1);
            // A key nobody asked for recently loses its record, so its finished result is discarded below too. Its
            // cancellation token is set before the record goes, so work already extracted cannot publish.
            let stale: Vec<K> = pool.asked.iter().filter(|(_, asked)| asked.frame < recent).map(|(key, _)| key.clone()).collect();
            for key in stale {
                if let Some(old) = pool.asked.remove(&key) {
                    old.cancelled.store(true, Ordering::Release);
                }
                pool.rejected_patches.remove(&key);
            }
            pool.asked.iter().map(|(key, asked)| (key.clone(), (asked.id, asked.revision, asked.priority))).collect()
        });
        // Cancellation can drop app-owned leases; their destructors must run outside runtime memory's lock.
        self.queue.reprioritize(|key, _| wanted.get(key).map(|(_, _, priority)| *priority));
        self.wake.arm_while(ctx, || {
            let counts = self.queue.counts();
            counts.queued + counts.running
        });
        if self.lanes == 0 {
            self.queue.run_inline(1);
        }
        let mut waiting = std::mem::take(&mut *self.waiting.lock().unwrap_or_else(PoisonError::into_inner));
        while let Some(finished) = self.queue.try_recv() {
            let (id, revision, result, guard) = finished.result;
            waiting.push((finished.key, id, revision, result, guard));
        }
        let mut batch = waiting
            .into_iter()
            .filter(|(key, id, revision, _, _)| wanted.get(key).is_some_and(|(wanted_id, asked, _)| *wanted_id == *id && asked == revision));
        let mut stored: Vec<(K, u64)> = Vec::new();
        let mut rejected: Vec<(K, u64, Revision)> = Vec::new();
        let mut deferred: Vec<Finished<K>> = Vec::new();
        let mut need_repaint = false;
        while let Some((key, id, revision, result, guard)) = batch.next() {
            // The request may have been cancelled or superseded after this batch was taken (a synchronous render
            // of the same key cancels its queued job): its token is the same Arc the store checks at publication.
            let cancelled = self.with(ctx, |pool| pool.asked.get(&key).filter(|asked| asked.id == id).map(|asked| Arc::clone(&asked.cancelled)));
            let Some(cancelled) = cancelled else { continue };
            if cancelled.load(Ordering::Acquire) {
                continue;
            }
            match result {
                Ok(LoadedPicture::Image(image)) => {
                    if !self.store.allow_upload(ctx, image.pixels.len() * size_of::<Color32>()) {
                        deferred.push((key, id, revision, Ok(LoadedPicture::Image(image)), guard));
                        deferred.extend(batch);
                        need_repaint = true;
                        break;
                    }
                    if self.store.put_guarded_unless_cancelled(ctx, key.clone(), revision, image, guard, &cancelled).is_some() {
                        stored.push((key, id));
                    }
                }
                Ok(LoadedPicture::Region { baseline, origin, image }) => {
                    if !self.store.allow_upload(ctx, image.pixels.len() * size_of::<Color32>()) {
                        deferred.push((key, id, revision, Ok(LoadedPicture::Region { baseline, origin, image }), guard));
                        deferred.extend(batch);
                        need_repaint = true;
                        break;
                    }
                    match self.store.put_region_unless_cancelled(
                        ctx,
                        &key,
                        revision,
                        RegionPatch { baseline: Some(baseline), origin, image, cancelled: Some(&cancelled) },
                    ) {
                        Ok(Some(_)) => stored.push((key, id)),
                        Ok(None) => {
                            rejected.push((key, id, revision));
                            need_repaint = true;
                        }
                        Err(()) => {}
                    }
                }
                Ok(LoadedPicture::Blank) => {
                    if self.store.put_empty_guarded_unless_cancelled(ctx, key.clone(), revision, guard, &cancelled) {
                        stored.push((key, id));
                    }
                }
                Err(failure) => {
                    if self.store.put_failure_guarded_unless_cancelled(ctx, key.clone(), revision, failure, guard, &cancelled) {
                        stored.push((key, id));
                    }
                }
            }
        }
        if need_repaint {
            repaint::request(ctx);
        }
        self.with(ctx, |pool| {
            for (key, id) in stored {
                if pool.asked.get(&key).is_some_and(|asked| asked.id == id) {
                    pool.asked.remove(&key);
                    pool.rejected_patches.remove(&key);
                }
            }
            for (key, id, revision) in rejected {
                if pool.asked.get(&key).is_some_and(|asked| asked.id == id) {
                    pool.asked.remove(&key);
                    pool.rejected_patches.insert(key, revision);
                }
            }
        });
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner).splice(0..0, deferred);
    }
}

impl<K: TextureKey> Pool<K> {
    fn new(queue: Arc<JobQueue<K, GuardedResult>>, wake: JobWake, lanes: usize) -> Self {
        Self {
            lanes,
            queue,
            wake,
            asked: HashMap::new(),
            next_id: 0,
            rejected_patches: HashMap::new(),
            polled: None,
            waiting: Arc::new(Mutex::new(Vec::new())),
        }
    }
}
