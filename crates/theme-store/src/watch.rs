//! [`SuiteWatch`]: the suite folder watched from a worker thread and published as snapshots that
//! a UI checks with one atomic load per frame.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use craft_theme::{AppIconSetId, AppId, IconPackId, SuiteChoice, ThemeDef, ThemeId};

use crate::{
    Accepted, AppIconsEntry, AppIconsRecord, FileKind, FileStamp, LibraryFile, PackEntry, PackRecord, Problem, Scope, SelectionChange, ShownBefore,
    Store, StoreError, StoreOptions, SuiteDir, ThemeEntry, ThemeRecord,
    store::{LibraryItem, builtin, is_other_schema},
};

/// How often the worker checks `selection.json`'s stamp (length, modification time, file
/// identity) and the stamps of the themes in use.
pub const STAT_INTERVAL: Duration = Duration::from_millis(500);
/// How often the worker re-reads `selection.json` and compares its bytes, which catches a
/// replacement that kept length and modification time.
pub const VERIFY_INTERVAL: Duration = Duration::from_secs(10);
/// How many operation results a snapshot keeps.
pub const RESULTS_KEPT: usize = 16;
/// How long dropping a [`SuiteWatch`] waits for its worker.
#[cfg(not(target_arch = "wasm32"))]
const DROP_WAIT: Duration = Duration::from_millis(100);

/// Work for the worker; [`SuiteWatch::request`] returns its id and the result appears in
/// [`Snapshot::results`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Op {
    /// Writes the fields the user changed ([`Store::update`]). `base` is the accepted state the
    /// UI showed when the user made the change.
    Update {
        /// The accepted state the change was made against.
        base: Accepted,
        /// Whose choice: the suite's or one app's.
        scope: Scope,
        /// The fields to write.
        change: SelectionChange,
    },
    /// Shows a library theme in the apps' theme menus and pages, or hides it ([`Store::show_in_apps`]).
    ShowInApps {
        /// The library theme.
        theme: ThemeId,
        /// Show it (true) or hide it.
        shown: bool,
    },
    /// Removes an app's own choice, so it follows the suite in every field ([`Store::follow_suite`]). Never conflicts.
    FollowSuite(AppId),
    /// Adopts the suite for an app on its first start with it ([`Store::adopt`]). Never conflicts.
    Adopt {
        /// The app.
        app: AppId,
        /// The app's defaults as a choice with every field set.
        defaults: SuiteChoice,
        /// What the app showed before it followed the suite.
        before: ShownBefore,
    },
    /// Marks a theme as a favourite of every app, or unmarks it ([`Store::favorite`]).
    Favorite(ThemeId, bool),
    /// Adds a theme file to the library ([`Store::import`]); the result is
    /// [`OpOutput::Imported`].
    Import {
        /// The theme file's contents.
        bytes: Arc<[u8]>,
        /// Give the theme a new id when its id is already in the library, instead of failing.
        as_copy: bool,
        /// Also show the theme in the apps' theme menus and pages, in the same library change ([`Op::ShowInApps`]).
        show_in_apps: bool,
    },
    /// Replaces a library theme ([`Store::save_theme`]); the result is [`OpOutput::Saved`].
    Save {
        /// The library theme to replace.
        id: ThemeId,
        /// The new theme file's contents.
        bytes: Arc<[u8]>,
        /// The file's stamp when the app loaded it, or from its last save.
        expected: FileStamp,
    },
    /// Removes a library theme ([`Store::delete`]).
    Delete(ThemeId),
    /// A theme file for sharing ([`Store::export`]); the result is [`OpOutput::Exported`].
    Export(ThemeId),
    /// Adds an icon pack file to the library ([`Store::import_icon_pack`]); the result is
    /// [`OpOutput::ImportedPack`].
    ImportPack {
        /// The pack file's contents.
        bytes: Arc<[u8]>,
        /// Give the pack a new id when its id is already in the library, instead of failing.
        as_copy: bool,
    },
    /// Replaces a library icon pack ([`Store::save_icon_pack`]); the result is [`OpOutput::Saved`].
    SavePack {
        /// The library pack to replace.
        id: IconPackId,
        /// The new pack file's contents.
        bytes: Arc<[u8]>,
        /// The file's stamp when the app loaded it, or from its last save.
        expected: FileStamp,
    },
    /// Removes a library icon pack ([`Store::delete_icon_pack`]).
    DeletePack(IconPackId),
    /// An icon pack file's bytes ([`Store::export_icon_pack`]); the result is [`OpOutput::Exported`].
    ExportPack(IconPackId),
    /// Adds an app-icon set file to the library ([`Store::import_app_icons`]); the result is
    /// [`OpOutput::ImportedAppIcons`].
    ImportAppIcons {
        /// The set file's contents.
        bytes: Arc<[u8]>,
        /// Give the set a new id when its id is already in the library, instead of failing.
        as_copy: bool,
    },
    /// Replaces a library app-icon set ([`Store::save_app_icons`]); the result is [`OpOutput::Saved`].
    SaveAppIcons {
        /// The library set to replace.
        id: AppIconSetId,
        /// The new set file's contents.
        bytes: Arc<[u8]>,
        /// The file's stamp when the app loaded it, or from its last save.
        expected: FileStamp,
    },
    /// Removes a library app-icon set ([`Store::delete_app_icons`]).
    DeleteAppIcons(AppIconSetId),
    /// An app-icon set file's bytes ([`Store::export_app_icons`]); the result is [`OpOutput::Exported`].
    ExportAppIcons(AppIconSetId),
    /// Re-lists the library now, for a theme picker that opens. Unchanged files are not read.
    /// No result: a new snapshot follows only if something changed.
    Rescan,
    /// The library icon packs and app-icon sets the app shows besides its themes' own, such as those an open draft
    /// names; they are followed in [`Snapshot::active_packs`] and [`Snapshot::active_app_icons`] with the rest. Send it
    /// when they change. No result: the same ids again do nothing.
    Shown(ShownSets),
}

/// The library sets an app shows besides its themes' own ([`Op::Shown`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShownSets {
    /// Icon packs.
    pub packs: Vec<IconPackId>,
    /// App-icon sets.
    pub app_icons: Vec<AppIconSetId>,
}

impl ShownSets {
    /// The packs `packs` and the app-icon sets `app_icons`; built-in `craft.` ids are left out, as they are no files.
    pub fn new<'a>(packs: impl IntoIterator<Item = &'a IconPackId>, app_icons: impl IntoIterator<Item = &'a AppIconSetId>) -> Self {
        ShownSets {
            packs: packs.into_iter().filter(|id| !id.is_builtin()).cloned().collect(),
            app_icons: app_icons.into_iter().filter(|id| !id.is_builtin()).cloned().collect(),
        }
    }
}

/// What a successful [`Op`] returns.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum OpOutput {
    /// The operation had no output.
    Done,
    /// The theme, pack or app-icon set file's bytes.
    Exported(Arc<[u8]>),
    /// A theme import's result.
    Imported {
        /// The stored id; for an import as copy, the new one.
        id: ThemeId,
        /// The library held the same theme already, and nothing was written for it ([`Imported::already`](crate::Imported::already)).
        already: bool,
        /// The library icon pack the theme names that the library lacks ([`Imported::missing_pack`](crate::Imported::missing_pack)).
        missing_pack: Option<IconPackId>,
    },
    /// The stored pack id; for an import as copy, the new one.
    ImportedPack(IconPackId),
    /// The stored app-icon set id; for an import as copy, the new one.
    ImportedAppIcons(AppIconSetId),
    /// The saved file's stamp: the `expected` stamp for the next save.
    Saved(FileStamp),
}

/// The state of the suite folder at one generation. Snapshots never change; a new one replaces
/// the old.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// The selection as last read or written. A damaged, too new or unreadable `selection.json`
    /// leaves it in place and shows up in `problems`.
    pub accepted: Accepted,
    /// The library themes, by file name.
    pub index: Arc<[ThemeEntry]>,
    /// The library themes the suite's choice and the apps' own choices use ([`Accepted::in_use`]), each once: the
    /// last version that parsed, kept while its file is missing, damaged or unreadable.
    pub active: Vec<ThemeRecord>,
    /// The library icon packs, by file name.
    pub packs: Arc<[PackEntry]>,
    /// The library icon packs the themes in [`active`](Self::active) name and those
    /// shown ([`Op::Shown`]), each once: re-read when a file changes, gone once its file is deleted, so the theme
    /// draws the default icons.
    pub active_packs: Vec<PackRecord>,
    /// The library app-icon sets, by file name.
    pub app_icon_sets: Arc<[AppIconsEntry]>,
    /// The library app-icon sets the themes in [`active`](Self::active) name and
    /// those shown ([`Op::Shown`]), each once: re-read when a file changes, gone once its file is deleted, so apps show their shipped icons.
    pub active_app_icons: Vec<AppIconsRecord>,
    /// Files and folders the store could not use.
    pub problems: Vec<Problem>,
    /// The latest operation results by request id, oldest first, at most [`RESULTS_KEPT`].
    pub results: Arc<[(u64, Result<OpOutput, StoreError>)]>,
    /// Counts snapshots; each new one is higher.
    pub generation: u64,
    /// Whether a poll has completed, so [`index`](Self::index) holds the library as listed (an empty library
    /// included). False in generation 0 of a threaded watch.
    pub listed: bool,
}

impl Snapshot {
    /// The result of request `id`, once the worker has run it.
    pub fn result(&self, id: u64) -> Option<&Result<OpOutput, StoreError>> {
        self.results.iter().rev().find(|(r, _)| *r == id).map(|(_, result)| result)
    }

    /// The newest kept result.
    pub fn last_result(&self) -> Option<&(u64, Result<OpOutput, StoreError>)> {
        self.results.last()
    }

    /// A built-in theme or an active theme (one a selection uses), for
    /// [`resolve_selection`](craft_theme::resolve_selection)'s `lookup`. Other library
    /// themes give `None`; [`preview`](Self::preview) reads them.
    pub fn theme(&self, id: &ThemeId) -> Option<ThemeDef> {
        self.loaded(id).cloned()
    }

    /// Whether [`theme`](Self::theme) has `id`, without copying it.
    pub fn has_theme(&self, id: &ThemeId) -> bool {
        self.loaded(id).is_some()
    }

    /// Any theme the suite knows, for a preview card: a built-in, an active or app theme, or a
    /// library theme in [`index`](Self::index), with no file read or [`Op::Export`].
    pub fn preview(&self, id: &ThemeId) -> Option<ThemeDef> {
        self.loaded(id).or_else(|| self.indexed(id)).cloned()
    }

    /// Whether `id` is a library theme in [`index`](Self::index).
    pub fn in_library(&self, id: &ThemeId) -> bool {
        self.indexed(id).is_some()
    }

    /// A library icon pack in [`active_packs`](Self::active_packs).
    pub fn active_pack(&self, id: &IconPackId) -> Option<&PackRecord> {
        self.active_packs.iter().find(|r| r.pack.id == *id)
    }

    /// A library app-icon set in [`active_app_icons`](Self::active_app_icons).
    pub fn active_app_icon_set(&self, id: &AppIconSetId) -> Option<&AppIconsRecord> {
        self.active_app_icons.iter().find(|r| r.set.id == *id)
    }

    fn loaded(&self, id: &ThemeId) -> Option<&ThemeDef> {
        builtin(id).or_else(|| self.active.iter().find(|r| r.theme.id == *id).map(|r| &r.theme))
    }

    /// The themes the apps list in their theme menus and pages: the built-ins, then the library themes shown in the
    /// apps ([`Accepted::shown_in_apps`]) in [`index`](Self::index) order. A shown theme the index doesn't hold (not
    /// listed yet, or its file is gone) is left out unless it is in use.
    pub fn app_themes(&self) -> Vec<ThemeDef> {
        let shown = self.accepted.shown_in_apps();
        let library = self.index.iter().filter(|entry| shown.contains(&entry.id)).map(|entry| &entry.theme);
        let unlisted = self.active.iter().filter(|r| !self.in_library(&r.theme.id)).map(|r| &r.theme);
        craft_theme::builtins().iter().chain(library).chain(unlisted).cloned().collect()
    }

    fn indexed(&self, id: &ThemeId) -> Option<&ThemeDef> {
        // The index is sorted by file name, and a library file's name is its id.
        let at = self.index.binary_search_by(|e| e.id.as_str().cmp(id.as_str())).ok()?;
        self.index.get(at).map(|e| &e.theme)
    }
}

/// Watches the suite folder and runs store operations off the UI thread.
///
/// The worker thread ("craft-theme-watch") checks `selection.json`'s stamp every
/// [`STAT_INTERVAL`] and parses it only when it changed, compares its bytes every
/// [`VERIFY_INTERVAL`], re-lists the library's themes, icon packs and app-icon sets only when `library_revision`
/// changes or on [`Op::Rescan`] (parsing only changed files), and re-reads the themes, packs and sets in use only when
/// their stamps change. Each change publishes a new [`Snapshot`], bumps [`generation`](Self::generation)
/// and calls `wake` once; an unchanged poll does neither.
///
/// Without a folder (and on `wasm32`) there is no thread: operations run inside
/// [`request`](Self::request), with the same snapshots and generations. `wake` is not called
/// then, since the caller is already in its frame. A suite in the browser's storage instead follows the page's
/// `storage` event, which the browser fires when another tab of the site changes an item: each event for a suite
/// item runs one poll, publishes and calls `wake`, as the worker's timer does. If the worker thread can't start, the same
/// form runs on the folder with a [`Problem::Watcher`] in the snapshot: it reads the folder
/// once and never polls.
///
/// Dropping stops the worker and waits at most 100 ms for it: operations already requested
/// finish first. A worker still blocked on a file or the lock then is detached, and ends when
/// its operation returns. A queued update that hasn't run when the process exits is lost, which
/// is one reason apps also keep the user's choice in their own preferences (`last_suite`).
///
/// `wake` runs on the worker and must not block or call back into the watch.
pub struct SuiteWatch {
    shared: Arc<Shared>,
    /// Whether open read `selection.json`, so generation 0 holds the disk state.
    selection_read: bool,
    /// The folder of the library's theme files; `None` in memory.
    library_folder: Option<PathBuf>,
    next_request: AtomicU64,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Option<Worker>,
    /// The `storage` listener of a suite in the browser.
    #[cfg(target_arch = "wasm32")]
    listener: Option<crate::browser::Listener>,
}

impl SuiteWatch {
    /// Watches `dir` with default store options. Returns at once; the first snapshot with the
    /// folder's contents follows from the worker.
    pub fn start(dir: SuiteDir, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::open(&dir, StoreOptions::new(concat!("craft-theme-store ", env!("CARGO_PKG_VERSION"))), wake)
    }

    /// Watches `dir` with the app's store options: `written_by` and the last accepted state from
    /// its preferences, which the first snapshot shows until the folder has been read.
    pub fn open(dir: &SuiteDir, options: StoreOptions, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let store = Store::open(dir, options);
        #[cfg(not(target_arch = "wasm32"))]
        if !dir.is_memory() {
            return Self::spawn(store, Box::new(wake), Intervals::default());
        }
        #[cfg(target_arch = "wasm32")]
        if dir.is_browser() {
            return Self::inline(store, wake).following_other_tabs();
        }
        Self::inline(store, wake)
    }

    /// Adds the `storage` listener that polls when another tab changes a suite item.
    #[cfg(target_arch = "wasm32")]
    fn following_other_tabs(mut self) -> Self {
        let shared = Arc::clone(&self.shared);
        self.listener = crate::browser::Listener::add(move |cleared| shared.poll(cleared));
        self
    }

    /// An in-memory suite, for app constructors, tests and portable installs.
    pub fn memory() -> Self {
        Self::open(&SuiteDir::memory(), StoreOptions::new(concat!("craft-theme-store ", env!("CARGO_PKG_VERSION"))), || {})
    }

    /// Whether generation 0 holds the state read from disk at open, rather than only the last
    /// accepted state.
    pub(crate) fn selection_read(&self) -> bool {
        self.selection_read
    }

    /// The folder the library's theme files are in (`<suite folder>/library`); `None` for a suite in memory. A file
    /// picked there is a library theme, which the store reads and writes.
    pub fn library_folder(&self) -> Option<&Path> {
        self.library_folder.as_deref()
    }

    /// Whether `path` names a file directly in the library folder, comparing the folders as the file system resolves
    /// them (a symlinked or relative path to the folder counts): a theme file the store reads and writes.
    pub fn is_library_file(&self, path: &Path) -> bool {
        let (Some(folder), Some(parent)) = (self.library_folder(), path.parent()) else { return false };
        let resolved = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        parent == folder || resolved(parent) == resolved(folder)
    }

    /// Goes up by one with every new snapshot: the only call an app makes each frame.
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::Acquire)
    }

    /// The current snapshot; take it when [`generation`](Self::generation) changed.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(&lock(&self.shared.snapshot))
    }

    /// Queues `op` and returns its id; never blocks on the disk while a worker runs. The result
    /// appears in a later snapshot's [`results`](Snapshot::results).
    pub fn request(&self, op: Op) -> u64 {
        let id = self.next_request.fetch_add(1, Ordering::Relaxed) + 1;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = &self.worker {
            match worker.ops.send((id, op)) {
                Ok(()) => return id,
                // The worker is gone: run the request here rather than lose it.
                Err(std::sync::mpsc::SendError((id, op))) => {
                    let mut engine = lock(&self.shared.engine);
                    engine.watcher_failed(WORKER_STOPPED);
                    engine.apply(id, op);
                    self.shared.publish(&mut engine, false);
                    return id;
                }
            }
        }
        let mut engine = lock(&self.shared.engine);
        engine.apply(id, op);
        self.shared.publish(&mut engine, false);
        id
    }

    fn build(store: Store, wake: Wake) -> (Arc<Shared>, Self) {
        let library_folder = store.dir().map(|dir| dir.join(FileKind::Theme.folder()));
        let mut engine = Engine::new(store);
        let selection_read = engine.preload();
        let first = engine.snapshot(0);
        // Without the disk state in generation 0, the worker's first read is always published:
        // clients wait for it before sending changes.
        engine.changed = !selection_read;
        let shared = Arc::new(Shared {
            engine: Mutex::new(engine),
            snapshot: Mutex::new(Arc::new(first)),
            generation: AtomicU64::new(0),
            wake,
            stopped: AtomicBool::new(false),
        });
        let watch = SuiteWatch {
            shared: Arc::clone(&shared),
            selection_read,
            library_folder,
            next_request: AtomicU64::new(0),
            #[cfg(not(target_arch = "wasm32"))]
            worker: None,
            #[cfg(target_arch = "wasm32")]
            listener: None,
        };
        (shared, watch)
    }

    /// No thread: the first load and every operation run on the caller's thread, and nothing polls the folder
    /// again. For tests and for hosts that poll themselves with [`Op::Rescan`].
    pub fn inline(store: Store, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (shared, watch) = Self::build(store, Box::new(wake));
        let mut engine = lock(&shared.engine);
        engine.poll(true);
        shared.publish(&mut engine, false);
        drop(engine);
        watch
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn spawn(store: Store, wake: Wake, intervals: Intervals) -> Self {
        let (shared, mut watch) = Self::build(store, wake);
        let (ops, queue) = std::sync::mpsc::channel();
        let (done, finished) = std::sync::mpsc::channel();
        let worker_shared = Arc::clone(&shared);
        let spawned = std::thread::Builder::new().name("craft-theme-watch".into()).spawn(move || {
            run(&worker_shared, &queue, intervals);
            // Released before the acknowledgement, so that a drop which sees it knows the
            // shared state (and the app's wake callback) is no longer held here.
            drop(worker_shared);
            let _ = done.send(());
        });
        match spawned {
            Ok(thread) => watch.worker = Some(Worker { ops, thread, finished: Mutex::new(finished) }),
            // No thread to be had: work on the caller's thread rather than not at all.
            Err(_) => {
                let mut engine = lock(&shared.engine);
                engine.watcher_failed(WORKER_NOT_STARTED);
                engine.poll(true);
                shared.publish(&mut engine, false);
            }
        }
        watch
    }

    /// Runs one poll on the caller's thread, as the worker does on its timer and the browser's `storage` listener
    /// does on each change.
    #[cfg(test)]
    pub(crate) fn poll_once(&self, verify: bool) {
        self.shared.poll(verify);
    }
}

impl Drop for SuiteWatch {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = self.worker.take() {
            let Worker { ops, thread, finished } = worker;
            // Closing the queue ends the worker once the requests already in it are done.
            drop(ops);
            let finished = finished.into_inner().unwrap_or_else(PoisonError::into_inner);
            match finished.recv_timeout(DROP_WAIT) {
                // Done, or unwound past the acknowledgement: the thread is ending.
                Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = thread.join();
                }
                // Still blocked on a file or the lock: detached, it ends when that returns.
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

pub(crate) type Wake = Box<dyn Fn() + Send + Sync>;

#[cfg(not(target_arch = "wasm32"))]
const WORKER_NOT_STARTED: &str = "the theme watcher couldn't start; the theme folder was read once and isn't watched for changes";
#[cfg(not(target_arch = "wasm32"))]
const WORKER_STOPPED: &str = "the theme watcher stopped; changes are applied directly and the theme folder isn't watched";
#[cfg(not(target_arch = "wasm32"))]
const CHECK_FAILED: &str = "the theme watcher failed while checking the theme folder";
#[cfg(not(target_arch = "wasm32"))]
const REQUEST_FAILED: &str = "the theme watcher failed while running this request";

#[cfg(not(target_arch = "wasm32"))]
struct Worker {
    ops: std::sync::mpsc::Sender<(u64, Op)>,
    thread: std::thread::JoinHandle<()>,
    // In a mutex only so that `SuiteWatch` is `Sync`.
    finished: Mutex<std::sync::mpsc::Receiver<()>>,
}

/// The worker's timers; tests shorten them.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Intervals {
    pub stat: Duration,
    pub verify: Duration,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for Intervals {
    fn default() -> Self {
        Intervals { stat: STAT_INTERVAL, verify: VERIFY_INTERVAL }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run(shared: &Shared, queue: &std::sync::mpsc::Receiver<(u64, Op)>, intervals: Intervals) {
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        sync::mpsc::RecvTimeoutError,
        time::Instant,
    };

    // A bug in one check or request must not end the watching; each is reported instead.
    let poll = |verify: bool| {
        let mut engine = lock(&shared.engine);
        let failed = catch_unwind(AssertUnwindSafe(|| engine.poll(verify))).is_err();
        engine.set_check_failed(failed);
        shared.publish(&mut engine, true);
    };
    poll(true);
    let start = Instant::now();
    let mut next_stat = start + intervals.stat;
    let mut next_verify = start + intervals.verify;
    loop {
        let wait = next_stat.saturating_duration_since(Instant::now());
        match queue.recv_timeout(wait) {
            Ok((id, op)) => {
                let mut engine = lock(&shared.engine);
                if catch_unwind(AssertUnwindSafe(|| engine.apply(id, op))).is_err() {
                    engine.push_result(id, Err(StoreError::Io(Arc::new(std::io::Error::other(REQUEST_FAILED)))));
                }
                shared.publish(&mut engine, true);
            }
            Err(RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                let verify = now >= next_verify;
                if verify {
                    next_verify = now + intervals.verify;
                }
                next_stat = now + intervals.stat;
                poll(verify);
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

struct Shared {
    engine: Mutex<Engine>,
    snapshot: Mutex<Arc<Snapshot>>,
    generation: AtomicU64,
    wake: Wake,
    stopped: AtomicBool,
}

impl Shared {
    /// One poll and its publication, with `wake`: what the browser's `storage` listener runs.
    #[cfg(any(target_arch = "wasm32", test))]
    fn poll(&self, verify: bool) {
        let mut engine = lock(&self.engine);
        engine.poll(verify);
        self.publish(&mut engine, true);
    }

    /// Publishes a new snapshot when something changed. Called with the engine locked, so
    /// generations never race. `wake` only from the worker.
    fn publish(&self, engine: &mut Engine, wake: bool) {
        if !std::mem::take(&mut engine.changed) {
            return;
        }
        let generation = self.generation.load(Ordering::Acquire).saturating_add(1);
        *lock(&self.snapshot) = Arc::new(engine.snapshot(generation));
        // After the snapshot, so a reader that sees the new generation gets at least its snapshot.
        self.generation.store(generation, Ordering::Release);
        if wake && !self.stopped.load(Ordering::Acquire) {
            // A panic here would end the worker and drop the requests still queued, which then
            // never get a result; the snapshot is out already, so only the repaint is lost.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.wake)()));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A library file as last read: its stamp and what it gave; `Ok(None)` for a file in another
/// format, which the index skips.
struct Cached<R: LibraryItem> {
    stamp: FileStamp,
    entry: Result<Option<R::Entry>, Problem>,
}

impl<R: LibraryItem> Cached<R> {
    /// Read failures other than a file that can't be used as it is are retried: another
    /// process may hold the file for a moment.
    fn retry(&self) -> bool {
        matches!(&self.entry, Err(Problem::File { error, .. }) if !is_defect(error))
    }
}

/// A file that won't read differently until it changes: it doesn't parse or is misnamed.
fn is_defect(error: &StoreError) -> bool {
    matches!(error, StoreError::Format(_) | StoreError::FileName { .. })
}

/// The library files of one kind as last listed: each file by name, and the index and problems built from them.
struct Catalog<R: LibraryItem> {
    /// The `library_revision` of the last listing that succeeded.
    listed: Option<u64>,
    files: HashMap<String, Cached<R>>,
    index: Arc<[R::Entry]>,
    problems: Vec<Problem>,
    /// The folder can't be listed.
    unreadable: Option<Problem>,
}

impl<R: LibraryItem> Catalog<R> {
    fn new() -> Self {
        Catalog { listed: None, files: HashMap::new(), index: Arc::from([]), problems: Vec::new(), unreadable: None }
    }

    /// Re-lists the folder when `revision` moved (or `rescan`), parsing only changed files, and otherwise reads the
    /// files that last failed with an I/O error again. Records read are offered to `followed`. Returns whether
    /// anything changed.
    fn settle(&mut self, store: &mut Store, revision: u64, rescan: bool, followed: &mut [&mut Followed<R>]) -> bool {
        if rescan || self.listed != Some(revision) { self.list(store, revision, followed) } else { self.retry_unread(store, followed) }
    }

    fn list(&mut self, store: &mut Store, revision: u64, followed: &mut [&mut Followed<R>]) -> bool {
        let files = match store.list_kind(R::KIND) {
            Ok(files) => files,
            Err(e) => return set_problem(&mut self.unreadable, Some(Problem::LibraryUnreadable { kind: R::KIND, error: Arc::new(e) })),
        };
        self.listed = Some(revision);
        let mut changed = set_problem(&mut self.unreadable, None);
        let mut previous = std::mem::take(&mut self.files);
        let mut rebuild = files.len() != previous.len();
        for file in files {
            let cached = match previous.remove(&file.stem) {
                Some(cached) if cached.stamp == file.stamp && !cached.retry() => cached,
                _ => {
                    rebuild = true;
                    match read_file(store, &file, followed, &mut changed) {
                        Some(cached) => cached,
                        // Removed since the listing.
                        None => continue,
                    }
                }
            };
            self.files.insert(file.stem, cached);
        }
        if rebuild || !previous.is_empty() {
            self.rebuild_index();
            changed = true;
        }
        changed
    }

    /// Reads the files that last failed with an I/O error again.
    fn retry_unread(&mut self, store: &mut Store, followed: &mut [&mut Followed<R>]) -> bool {
        let unread: Vec<LibraryFile> =
            self.files.iter().filter(|(_, c)| c.retry()).map(|(stem, c)| LibraryFile { stem: stem.clone(), stamp: c.stamp }).collect();
        let mut changed = false;
        let mut rebuild = false;
        for file in unread {
            let before = self.files.remove(&file.stem).and_then(|c| c.entry.err()).map(|p| p.to_string());
            match read_file(store, &file, followed, &mut changed) {
                Some(cached) => {
                    rebuild |= cached.entry.as_ref().err().map(ToString::to_string) != before;
                    self.files.insert(file.stem, cached);
                }
                None => rebuild = true,
            }
        }
        if rebuild {
            self.rebuild_index();
        }
        changed || rebuild
    }

    fn rebuild_index(&mut self) {
        let mut stems: Vec<&String> = self.files.keys().collect();
        stems.sort();
        let mut entries = Vec::with_capacity(stems.len());
        let mut problems = Vec::new();
        for stem in stems {
            match self.files.get(stem).map(|c| &c.entry) {
                Some(Ok(Some(entry))) => entries.push(entry.clone()),
                Some(Err(problem)) => problems.push(problem.clone()),
                Some(Ok(None)) | None => {}
            }
        }
        self.index = Arc::from(entries);
        self.problems = problems;
    }
}

/// Reads one listed file; `None` when it was removed since the listing. A file a follower has read already (at
/// open, or since) is not parsed twice; one parsed here is offered to the followers, setting `changed` when one
/// takes it.
fn read_file<R: LibraryItem>(store: &mut Store, file: &LibraryFile, followed: &mut [&mut Followed<R>], changed: &mut bool) -> Option<Cached<R>> {
    for tracked in followed.iter().flat_map(|f| f.files.iter()) {
        if let Some(record) = &tracked.record
            && tracked.read
            && tracked.stamp == Some(file.stamp)
            && R::id_str(record.id()) == file.stem
        {
            return Some(Cached { stamp: file.stamp, entry: Ok(Some(record.entry(file.stamp))) });
        }
    }
    let entry = match store.load_stem::<R>(&file.stem) {
        Ok(None) => return None,
        Ok(Some(record)) => {
            for f in followed.iter_mut() {
                *changed |= f.offer(&record, file.stamp);
            }
            Ok(Some(record.entry(file.stamp)))
        }
        Err(error) if is_other_schema(&error) => Ok(None),
        Err(error) => Err(Problem::File { kind: R::KIND, stem: file.stem.clone(), error }),
    };
    Some(Cached { stamp: file.stamp, entry })
}

/// The library files of one kind in use for one purpose (the themes in use, the packs they name): one [`Tracked`] per
/// distinct id.
struct Followed<R: LibraryItem> {
    files: Vec<Tracked<R>>,
    /// Keep the last record that parsed when the file goes missing: the themes in use. The packs and app-icon sets
    /// clear instead, so the theme draws the default icons.
    keep_missing: bool,
}

impl<R: LibraryItem> Followed<R> {
    fn new(keep_missing: bool) -> Self {
        Followed { files: Vec::new(), keep_missing }
    }

    /// Follows the library files among `ids`, each once; a file still in use keeps its
    /// state. Built-ins need no file. Returns whether the ids changed.
    fn follow<'a>(&mut self, ids: impl IntoIterator<Item = Option<&'a R::Id>>) -> bool
    where
        R::Id: 'a,
    {
        let mut wanted: Vec<&R::Id> = Vec::new();
        for id in ids.into_iter().flatten().filter(|id| !R::is_builtin(id)) {
            if !wanted.contains(&id) {
                wanted.push(id);
            }
        }
        if self.files.iter().map(|t| &t.id).eq(wanted.iter().copied()) {
            return false;
        }
        let mut old = std::mem::take(&mut self.files);
        self.files = wanted
            .into_iter()
            .map(|id| match old.iter().position(|t| t.id == *id) {
                Some(at) => old.swap_remove(at),
                None => Tracked::new(id.clone(), self.keep_missing),
            })
            .collect();
        true
    }

    fn preload(&mut self, store: &mut Store) {
        for tracked in &mut self.files {
            tracked.preload(store);
        }
    }

    fn offer(&mut self, record: &R, stamp: FileStamp) -> bool {
        self.files.iter_mut().fold(false, |changed, t| t.offer(record, stamp) | changed)
    }

    fn refresh(&mut self, store: &mut Store) -> bool {
        self.files.iter_mut().fold(false, |changed, t| t.refresh(store) | changed)
    }

    fn records(&self) -> impl Iterator<Item = &R> {
        self.files.iter().filter_map(|t| t.record.as_ref())
    }

    fn problems(&self) -> impl Iterator<Item = &Problem> {
        self.files.iter().filter_map(|t| t.problem.as_ref())
    }
}

/// A library file in use, re-read only when its stamp changes. I/O errors are retried on the
/// next check; a file that doesn't parse is read again only once it changes.
struct Tracked<R: LibraryItem> {
    id: R::Id,
    /// The stamp of the last read; `None` with `read` set means the file was missing.
    stamp: Option<FileStamp>,
    read: bool,
    record: Option<R>,
    problem: Option<Problem>,
    /// See [`Followed::keep_missing`].
    keep_missing: bool,
}

impl<R: LibraryItem> Tracked<R> {
    fn new(id: R::Id, keep_missing: bool) -> Self {
        Tracked { id, stamp: None, read: false, record: None, problem: None, keep_missing }
    }

    /// One read at open, before the first snapshot. A failure leaves the slot unread, for the
    /// worker to retry and report.
    fn preload(&mut self, store: &mut Store) {
        self.refresh(store);
        if self.record.is_none() {
            self.read = false;
            self.problem = None;
        }
    }

    /// A record read by the library listing, so the same file isn't parsed twice.
    fn offer(&mut self, record: &R, stamp: FileStamp) -> bool {
        if self.id != *record.id() || (self.read && self.stamp == Some(stamp)) {
            return false;
        }
        self.stamp = Some(stamp);
        self.read = true;
        self.record = Some(record.clone());
        self.problem = None;
        true
    }

    /// Returns whether anything changed.
    fn refresh(&mut self, store: &mut Store) -> bool {
        let stem = R::id_str(&self.id).to_owned();
        let problem = |error: StoreError| Some(Problem::File { kind: R::KIND, stem, error });
        let stamp = match store.file_stamp::<R>(&self.id) {
            Ok(stamp) => stamp,
            Err(e) => {
                self.read = false;
                return set_problem(&mut self.problem, problem(e.into()));
            }
        };
        if self.read && self.stamp == stamp {
            return false;
        }
        if stamp.is_none() {
            self.stamp = None;
            self.read = true;
            let cleared = !self.keep_missing && self.record.take().is_some();
            let reported = set_problem(&mut self.problem, problem(StoreError::NotFound(self.id.clone().into())));
            return cleared || reported;
        }
        match store.load_file::<R>(&self.id) {
            Ok(record) => {
                self.stamp = stamp;
                self.read = true;
                self.record = Some(record);
                self.problem = None;
                true
            }
            Err(e) if is_defect(&e) => {
                self.stamp = stamp;
                self.read = true;
                set_problem(&mut self.problem, problem(e));
                // The file changed even if the problem reads the same.
                true
            }
            Err(e) => {
                self.read = false;
                set_problem(&mut self.problem, problem(e))
            }
        }
    }
}

/// Replaces `slot` and returns whether it changed. Problems carry I/O errors, which can't be
/// compared, so they compare by their text.
fn set_problem(slot: &mut Option<Problem>, next: Option<Problem>) -> bool {
    let same = slot.as_ref().map(ToString::to_string) == next.as_ref().map(ToString::to_string);
    *slot = next;
    !same
}

/// The worker's state. Every method reports a change by setting `changed`.
struct Engine {
    store: Store,
    accepted: Accepted,
    selection_stamp: Option<Option<FileStamp>>,
    selection_problem: Option<Problem>,
    /// Consecutive I/O errors reading `selection.json`.
    selection_failures: u32,
    /// Whether a poll has completed.
    polled: bool,
    themes: Catalog<ThemeRecord>,
    packs: Catalog<PackRecord>,
    app_icon_sets: Catalog<AppIconsRecord>,
    /// The library themes in use: the suite's and every app's own.
    in_use: Followed<ThemeRecord>,
    /// The library packs the themes in use name, and the shown ones.
    active_packs: Followed<PackRecord>,
    /// The sets named by [`Op::Shown`].
    shown: ShownSets,
    /// The library app-icon sets the themes in use name, and the shown ones.
    active_app_icons: Followed<AppIconsRecord>,
    watcher_problem: Option<Problem>,
    results: VecDeque<(u64, Result<OpOutput, StoreError>)>,
    changed: bool,
}

impl Engine {
    fn new(store: Store) -> Self {
        Engine {
            accepted: store.accepted().clone(),
            store,
            selection_stamp: None,
            selection_problem: None,
            selection_failures: 0,
            polled: false,
            themes: Catalog::new(),
            packs: Catalog::new(),
            app_icon_sets: Catalog::new(),
            in_use: Followed::new(true),
            active_packs: Followed::new(false),
            shown: ShownSets::default(),
            active_app_icons: Followed::new(false),
            watcher_problem: None,
            results: VecDeque::new(),
            changed: false,
        }
    }

    /// Reads `selection.json`, the library themes in use (the suite's and the apps' own) and the
    /// library packs they name, so the first snapshot has the real accepted state and changes made in the first
    /// frame merge against it. No library listing: open stays cheap. A failed selection read
    /// keeps the last accepted state; the worker retries it. Returns whether the selection was
    /// read (a missing file counts as read).
    fn preload(&mut self) -> bool {
        self.check_selection(false);
        let read = self.selection_stamp.is_some();
        self.accepted = self.store.accepted().clone();
        self.follow_in_use();
        self.in_use.preload(&mut self.store);
        self.follow_packs();
        self.active_packs.preload(&mut self.store);
        self.follow_app_icons();
        self.active_app_icons.preload(&mut self.store);
        read
    }

    /// Follows the library packs the themes in use name, then the shown ones. Built-in themes name only built-in sets,
    /// so the themes' library records are enough. Returns whether the ids changed.
    fn follow_packs(&mut self) -> bool {
        let named: Vec<Option<IconPackId>> =
            self.in_use.records().map(|r| r.theme.icon_pack.clone()).chain(self.shown.packs.iter().cloned().map(Some)).collect();
        self.active_packs.follow(named.iter().map(Option::as_ref))
    }

    /// Follows the library app-icon sets the themes in use name, as [`follow_packs`](Self::follow_packs) does packs.
    fn follow_app_icons(&mut self) -> bool {
        let named: Vec<Option<AppIconSetId>> =
            self.in_use.records().map(|r| r.theme.app_icons.clone()).chain(self.shown.app_icons.iter().cloned().map(Some)).collect();
        self.active_app_icons.follow(named.iter().map(Option::as_ref))
    }

    /// Follows the library themes the accepted state uses. Returns whether the ids changed.
    fn follow_in_use(&mut self) -> bool {
        let ids = self.accepted.in_use();
        self.in_use.follow(ids.iter().map(Some))
    }

    /// One timer tick: `selection.json` by stamp (by bytes with `verify`), then the library and
    /// the files in use.
    fn poll(&mut self, verify: bool) {
        self.check_selection(verify);
        self.settle(false);
        // The first poll always publishes, so a library with no themes still reports that it was listed.
        if !self.polled {
            self.polled = true;
            self.changed = true;
        }
    }

    fn apply(&mut self, id: u64, op: Op) {
        let result = match op {
            Op::Update { base, scope, change } => self.store.update(&base, scope, change).map(|_| OpOutput::Done),
            Op::ShowInApps { theme, shown } => self.store.show_in_apps(&theme, shown).map(|_| OpOutput::Done),
            Op::FollowSuite(app) => self.store.follow_suite(&app).map(|_| OpOutput::Done),
            Op::Adopt { app, defaults, before } => self.store.adopt(&app, &defaults, &before).map(|_| OpOutput::Done),
            Op::Favorite(theme, on) => self.store.favorite(&theme, on).map(|_| OpOutput::Done),
            Op::Import { bytes, as_copy, show_in_apps } => self.store.import_with(&bytes, as_copy, show_in_apps).map(|i| OpOutput::Imported {
                id: i.record.theme.id,
                already: i.already,
                missing_pack: i.missing_pack,
            }),
            Op::Save { id, bytes, expected } => self.store.save_theme(&id, &bytes, expected).map(|s| OpOutput::Saved(s.stamp)),
            Op::Delete(theme) => self.store.delete(&theme).map(|_| OpOutput::Done),
            Op::Export(theme) => self.store.export(&theme).map(OpOutput::Exported),
            Op::ImportPack { bytes, as_copy } => {
                self.store.import_icon_pack(&bytes, as_copy).map(|i| OpOutput::ImportedPack(i.record.pack.id.clone()))
            }
            Op::SavePack { id, bytes, expected } => self.store.save_icon_pack(&id, &bytes, expected).map(|s| OpOutput::Saved(s.stamp)),
            Op::DeletePack(pack) => self.store.delete_icon_pack(&pack).map(|_| OpOutput::Done),
            Op::ExportPack(pack) => self.store.export_icon_pack(&pack).map(OpOutput::Exported),
            Op::ImportAppIcons { bytes, as_copy } => {
                self.store.import_app_icons(&bytes, as_copy).map(|i| OpOutput::ImportedAppIcons(i.record.set.id.clone()))
            }
            Op::SaveAppIcons { id, bytes, expected } => self.store.save_app_icons(&id, &bytes, expected).map(|s| OpOutput::Saved(s.stamp)),
            Op::DeleteAppIcons(set) => self.store.delete_app_icons(&set).map(|_| OpOutput::Done),
            Op::ExportAppIcons(set) => self.store.export_app_icons(&set).map(OpOutput::Exported),
            Op::Rescan => {
                self.check_selection(false);
                self.settle(true);
                return;
            }
            Op::Shown(shown) => {
                self.shown = shown;
                self.settle(false);
                return;
            }
        };
        self.push_result(id, result);
        // A write leaves the store with its new state; the stamp check picks up the file
        // without parsing it again, and clears a problem the write replaced.
        self.check_selection(false);
        self.settle(false);
    }

    fn push_result(&mut self, id: u64, result: Result<OpOutput, StoreError>) {
        if self.results.len() >= RESULTS_KEPT {
            self.results.pop_front();
        }
        self.results.push_back((id, result));
        self.changed = true;
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    fn watcher_failed(&mut self, what: &'static str) {
        self.changed |= set_problem(&mut self.watcher_problem, Some(Problem::Watcher(what)));
    }

    /// Reports a check that failed, and clears that report once a check succeeds.
    #[cfg(not(target_arch = "wasm32"))]
    fn set_check_failed(&mut self, failed: bool) {
        if failed {
            self.watcher_failed(CHECK_FAILED);
        } else if matches!(self.watcher_problem, Some(Problem::Watcher(what)) if what == CHECK_FAILED) {
            self.watcher_problem = None;
            self.changed = true;
        }
    }

    fn check_selection(&mut self, verify: bool) {
        let stamp = match self.store.selection_stamp() {
            Ok(stamp) => stamp,
            Err(e) => return self.selection_unreadable(Problem::SelectionUnreadable(Arc::new(e))),
        };
        if !verify && self.selection_stamp == Some(stamp) {
            return;
        }
        self.selection_stamp = Some(stamp);
        match self.store.load_selection() {
            Err(problem @ Problem::SelectionUnreadable(_)) => self.selection_unreadable(problem),
            loaded => {
                self.selection_failures = 0;
                self.changed |= set_problem(&mut self.selection_problem, loaded.err());
            }
        }
    }

    /// An I/O error on `selection.json`: retried on the next check and reported only when that
    /// fails too, since another process may hold the file for a moment.
    fn selection_unreadable(&mut self, problem: Problem) {
        self.selection_stamp = None;
        self.selection_failures = self.selection_failures.saturating_add(1);
        if self.selection_failures > 1 {
            self.changed |= set_problem(&mut self.selection_problem, Some(problem));
        }
    }

    /// Follows the accepted state: the library when its revision moved (or `rescan`), and the
    /// files in use. The packs and app-icon sets come after the themes, since the themes say which are in use.
    fn settle(&mut self, rescan: bool) {
        if *self.store.accepted() != self.accepted {
            self.accepted = self.store.accepted().clone();
            self.changed = true;
        }
        let revision = self.accepted.library_revision;
        self.changed |= self.follow_in_use();
        self.changed |= self.themes.settle(&mut self.store, revision, rescan, &mut [&mut self.in_use]);
        self.changed |= self.in_use.refresh(&mut self.store);
        self.changed |= self.follow_packs();
        self.changed |= self.packs.settle(&mut self.store, revision, rescan, &mut [&mut self.active_packs]);
        self.changed |= self.active_packs.refresh(&mut self.store);
        self.changed |= self.follow_app_icons();
        self.changed |= self.app_icon_sets.settle(&mut self.store, revision, rescan, &mut [&mut self.active_app_icons]);
        self.changed |= self.active_app_icons.refresh(&mut self.store);
    }

    fn snapshot(&self, generation: u64) -> Snapshot {
        let mut problems: Vec<Problem> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        // A broken file in use is also a broken library file; list it once.
        let all = [&self.watcher_problem, &self.selection_problem, &self.themes.unreadable, &self.packs.unreadable, &self.app_icon_sets.unreadable]
            .into_iter()
            .flatten()
            .chain(self.in_use.problems())
            .chain(self.active_packs.problems())
            .chain(self.active_app_icons.problems())
            .chain(&self.themes.problems)
            .chain(&self.packs.problems)
            .chain(&self.app_icon_sets.problems);
        for problem in all {
            if seen.insert(problem.to_string()) {
                problems.push(problem.clone());
            }
        }
        Snapshot {
            accepted: self.accepted.clone(),
            index: Arc::clone(&self.themes.index),
            active: self.in_use.records().cloned().collect(),
            packs: Arc::clone(&self.packs.index),
            active_packs: self.active_packs.records().cloned().collect(),
            app_icon_sets: Arc::clone(&self.app_icon_sets.index),
            active_app_icons: self.active_app_icons.records().cloned().collect(),
            problems,
            results: self.results.iter().cloned().collect(),
            generation,
            listed: self.themes.listed.is_some(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
