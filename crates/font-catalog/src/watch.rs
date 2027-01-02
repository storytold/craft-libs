//! [`Catalog::watch`]: hears from the system that the fonts may have changed, and rescans when they did.
//! [`crate::app::start`] follows the font store's folders alone in the same way ([`start_store`]).
//!
//! One thread waits for notices. The font folders' come from the system's folder notices ([`folders`]). A font that a
//! font manager loads or unloads changes no font folder, and its notice comes from macOS or Windows
//! ([`service_notices`]). Linux and the BSDs have no fonts of that kind: fontconfig reads folders. A burst of notices is
//! one look. The thread also looks without a notice, at a long interval, for changes no notice tells of: those on a
//! network drive, or in a process without the run loop that macOS needs to deliver the notice.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::Catalog;

use folders::Folders;

#[cfg(test)]
mod tests;

/// What a watch hears.
#[derive(Debug)]
pub(crate) enum Notice {
    /// The system loaded, unloaded or registered fonts, or may have before the first scan was done.
    Fonts,
    /// Something changed at these paths; none when it isn't known where. `lost` when the system stopped watching the
    /// folders at them, or every folder.
    Folders { paths: Vec<PathBuf>, lost: bool },
    /// A scan ended, so there can be other folders to watch.
    Scanned,
    /// The [`Watch`] was dropped, or the catalog was stopped ([`Catalog::stop`]).
    Stop,
}

/// Stops a [`Catalog::watch`] when dropped.
#[must_use = "dropping a Watch stops it"]
pub struct Watch {
    inbox: Sender<Notice>,
    alive: Option<Arc<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        drop(self.alive.take());
        let _ = self.inbox.send(Notice::Stop);
    }
}

/// How long the thread waits.
#[derive(Clone, Copy)]
struct Timing {
    /// Between looks while a font folder can't be watched, or between checks for missing roots with no watch above them.
    interval: Duration,
    /// The same while the system watches every font folder, unless `interval` is longer. Also the least time between
    /// two times the font service is asked for its files without a notice.
    backstop: Duration,
    /// After a notice, until no other has come for this long.
    quiet: Duration,
    /// At most this long after the first notice, however many follow.
    burst: Duration,
}

/// Asking macOS for its font files takes about 70 ms with 3,800 fonts, so a look every 30 s costs little.
const TIMING: Timing =
    Timing { interval: Duration::ZERO, backstop: Duration::from_secs(30), quiet: Duration::from_millis(200), burst: Duration::from_secs(2) };

/// [`Catalog::watch`].
pub(crate) fn start(catalog: &Arc<Catalog>, interval: Duration, on_change: impl Fn(&Catalog) + Send + 'static) -> Watch {
    spawn(catalog, "font-catalog-watch", Scope::Fonts, interval, |alive| rescan_then(alive, on_change))
}

/// Calls `reload` on a background thread when the font store's folders changed since the last scan
/// ([`Catalog::store_changed`]). `reload` does the rescan. The thread waits for notices as [`Catalog::watch`] does.
pub(crate) fn start_store(catalog: &Arc<Catalog>, interval: Duration, reload: impl Fn(&Catalog) + Send + 'static) -> Watch {
    spawn(catalog, "font-catalog-store", Scope::Store, interval, |_| reload)
}

/// Rescans, then calls `on_change` unless the watch was dropped or the catalog stopped meanwhile.
fn rescan_then<F: Fn(&Catalog)>(alive: Weak<()>, on_change: F) -> impl Fn(&Catalog) + use<F> {
    move |catalog| {
        catalog.rescan();
        if alive.strong_count() != 0 && !catalog.is_stopped() {
            on_change(catalog);
        }
    }
}

/// Starts the thread of a watch, unless the catalog was stopped. `reload` is given what tells whether the [`Watch`] is
/// still held.
fn spawn<F: Fn(&Catalog) + Send + 'static>(
    catalog: &Arc<Catalog>,
    name: &str,
    scope: Scope,
    interval: Duration,
    reload: impl FnOnce(Weak<()>) -> F,
) -> Watch {
    let (tx, inbox) = mpsc::channel();
    let held = Arc::new(());
    let alive = Arc::downgrade(&held);
    let reload = reload(alive.clone());
    catalog.add_watch(alive.clone(), tx.clone());
    look_when_ready(catalog, tx.clone());
    let watch = Watch { inbox: tx.clone(), alive: Some(held) };
    // After `add_watch`, so that a catalog stopped from here on tells this watch.
    let Some(work) = catalog.begin_work() else { return watch };
    let (me, own) = (Arc::downgrade(catalog), tx);
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
        // Dropped last, when the thread has closed what it asked the system for.
        let _work = work;
        let asks = |catalog: &Arc<Catalog>| scope == Scope::Fonts && catalog.asks_the_system();
        let _service = me.upgrade().filter(asks).and_then(|_| service_notices(own.clone()));
        let folders = Folders::new(own, scope);
        let now = Instant::now();
        let timing = Timing { interval, ..TIMING };
        Worker { scope, catalog: me, alive, folders, timing, looked: now, asked: now, probed: now, reload }.run(&inbox);
    });
    watch
}

/// Sends [`Notice::Fonts`] when the first scan is done. The thread looks at nothing before, so this stands for what it
/// heard meanwhile.
fn look_when_ready(catalog: &Catalog, inbox: Sender<Notice>) {
    catalog.notify_when_ready(move || {
        let _ = inbox.send(Notice::Fonts);
    });
}

/// Sends [`Notice::Fonts`] when macOS says the fonts registered for the login session changed, while the result is held.
#[cfg(all(feature = "system", target_os = "macos"))]
fn service_notices(inbox: Sender<Notice>) -> Option<craft_appkit::fonts::FontObserver> {
    Some(craft_appkit::fonts::observe_font_changes(move || {
        let _ = inbox.send(Notice::Fonts);
    }))
}

/// Sends [`Notice::Fonts`] when Windows says its fonts changed, while the result is held.
#[cfg(all(feature = "system", windows))]
fn service_notices(inbox: Sender<Notice>) -> Option<craft_font_os_windows::FontChanges> {
    craft_font_os_windows::watch_font_changes(move || {
        let _ = inbox.send(Notice::Fonts);
    })
    .ok()
}

/// No notices of loaded fonts: on Linux and the BSDs every font is in a folder.
#[cfg(not(all(feature = "system", any(target_os = "macos", windows))))]
fn service_notices(_inbox: Sender<Notice>) -> Option<()> {
    None
}

/// What to look at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Look {
    /// The folders, the files and the registry ([`Catalog::installed_fonts_changed`]).
    folders: bool,
    /// The files the font service and the listers name ([`Catalog::font_services_changed`]).
    service: bool,
}

/// What a watch follows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Every font folder, and the fonts the font service and the listers name.
    Fonts,
    /// The font store's folders only ([`Catalog::store_changed`]).
    Store,
}

struct Worker<F> {
    scope: Scope,
    catalog: Weak<Catalog>,
    /// Held by the [`Watch`]; dropped before its [`Notice::Stop`], which other notices can come before.
    alive: Weak<()>,
    folders: Folders,
    timing: Timing,
    /// When the thread last looked without waiting for a notice.
    looked: Instant,
    /// When the font service was last asked for its files.
    asked: Instant,
    /// When the missing roots were last checked.
    probed: Instant,
    /// Rescans, and tells the app.
    reload: F,
}

impl<F: Fn(&Catalog)> Worker<F> {
    fn stopped(&self) -> bool {
        self.alive.strong_count() == 0
    }

    fn run(mut self, inbox: &Receiver<Notice>) {
        // What changed since the last scan, before anything was listening.
        let mut look = Look { folders: true, service: true };
        while !self.stopped() {
            let Some(catalog) = self.catalog.upgrade() else { return };
            self.look(&catalog, look);
            drop(catalog);
            match self.wait(inbox) {
                Some(next) => look = next,
                None => return,
            }
        }
    }

    /// Watches the folders of the last scan, then reloads when what `look` names changed since.
    fn look(&mut self, catalog: &Catalog, mut look: Look) {
        /// Folders that keep being made and removed don't hold the look up for longer.
        const FOLLOW_PASSES: usize = 8;
        if !catalog.is_ready() {
            return;
        }
        while !self.stopped() {
            let followed = match self.scope {
                Scope::Fonts => catalog.watched_folders(),
                Scope::Store => catalog.store_folders(),
            };
            // A change made before a folder was watched gave no notice. So the folders are looked at once more after it,
            // and one made meanwhile on the way to a missing font folder is watched too.
            for _ in 0..FOLLOW_PASSES {
                if self.stopped() || !self.folders.follow(&followed) {
                    break;
                }
                look.folders = true;
                self.folders.look_again();
            }
            if look.service {
                self.asked = Instant::now();
            }
            let changed = match self.scope {
                Scope::Fonts => {
                    look.folders && !self.stopped() && catalog.installed_fonts_changed()
                        || look.service && !self.stopped() && catalog.font_services_changed()
                }
                Scope::Store => look.folders && !self.stopped() && catalog.store_changed(),
            };
            if !changed || self.stopped() {
                return;
            }
            (self.reload)(catalog);
            look = Look::default();
        }
    }

    /// Waits for a burst of notices, a missing root to appear, or a look without a notice. `None` when the watch ends.
    fn wait(&mut self, inbox: &Receiver<Notice>) -> Option<Look> {
        /// Stands for an interval too long to add to the clock.
        const YEAR: Duration = Duration::from_secs(365 * 24 * 60 * 60);
        let Timing { interval, backstop, quiet, burst } = self.timing;
        let wait = if self.folders.cover_all() { interval.max(backstop) } else { interval }.min(YEAR);
        let mut until = self.looked + wait;
        let mut quiet_until = until;
        let mut look: Option<Look> = None;
        let mut taken = false;
        loop {
            let now = Instant::now();
            let left = until.saturating_duration_since(now);
            // Not the queue's next notice once the time is up, or a steady stream of them would keep the thread here.
            if taken && left.is_zero() {
                break;
            }
            let notice_wait = if look.is_some() { left.min(quiet_until.saturating_duration_since(now)) } else { left };
            let missing = !self.folders.missing_roots().is_empty();
            let pause = if missing { notice_wait.min(interval.saturating_sub(self.probed.elapsed())) } else { notice_wait };
            match inbox.recv_timeout(pause) {
                Ok(Notice::Stop) | Err(RecvTimeoutError::Disconnected) => return None,
                Ok(notice) => {
                    taken = true;
                    if let Some(heard) = self.hear(&notice) {
                        let so_far = look.unwrap_or_else(|| {
                            until = Instant::now() + burst;
                            Look::default()
                        });
                        look = Some(Look { folders: so_far.folders || heard.folders, service: so_far.service || heard.service });
                    }
                    if look.is_some() {
                        quiet_until = Instant::now() + quiet;
                    }
                }
                Err(RecvTimeoutError::Timeout) if pause == notice_wait => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if missing && self.probed.elapsed() >= interval {
                self.probed = Instant::now();
                if self.folders.missing_roots().iter().any(|root| root.is_dir()) {
                    self.folders.look_again();
                    look.get_or_insert_default().folders = true;
                    break;
                }
            }
        }
        let mut look = look.unwrap_or_default();
        // Also after a notice: notices that keep coming don't put off the look at what gives none.
        if self.looked.elapsed() >= wait {
            self.looked = Instant::now();
            self.folders.look_again();
            look.folders = true;
            look.service |= self.asked.elapsed() >= backstop;
        }
        Some(look)
    }

    /// What a notice asks to look at; `None` when it is about no font.
    fn hear(&mut self, notice: &Notice) -> Option<Look> {
        match notice {
            // The registry's font list is among what `folders` compares.
            Notice::Fonts => Some(Look { folders: true, service: true }),
            Notice::Folders { paths, lost: false } => self.folders.hear(paths).then_some(Look { folders: true, service: false }),
            Notice::Folders { paths, lost: true } => {
                self.folders.lose(paths);
                Some(Look { folders: true, service: false })
            }
            Notice::Scanned => Some(Look::default()),
            Notice::Stop => None,
        }
    }
}

/// The folders a scan read, for a watch to follow.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WatchedFolders {
    /// The font folders the scan started from, also missing ones.
    pub(crate) roots: Vec<PathBuf>,
    /// Those, the folders in them, and the folders of the files a font service or a lister named.
    pub(crate) all: Vec<PathBuf>,
}

#[cfg(all(feature = "system", not(target_arch = "wasm32")))]
mod folders {
    //! The system's notices of changes in the font folders, through `notify`.

    use std::collections::{BTreeMap, HashSet};
    use std::ffi::{OsStr, OsString};
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::Sender;

    use notify::{Config, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _, WatcherKind};

    use super::{Notice, Scope, WatchedFolders};

    /// Whether one watch covers a folder with all its subfolders. Elsewhere each folder takes a watch of its own.
    const RECURSIVE: bool = cfg!(any(target_os = "macos", windows));

    /// The most folders watched. inotify allows a user a limited number of watches in all their programs, and kqueue takes
    /// an open file for each. The folders past the limit are looked at every interval.
    const MAX_WATCHED: usize = if cfg!(target_os = "linux") { 4096 } else { 512 };

    /// What a folder is watched for.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Cover {
        /// The fonts in it and in its subfolders.
        Tree,
        /// The fonts in it.
        Folder,
        /// The making of a missing font folder below it.
        Awaited,
    }

    /// The folders to watch, by their real paths, which are the ones the system reports.
    type Covered = BTreeMap<PathBuf, Cover>;

    /// The nearest folder that exists above each missing font folder, and the name in it that leads there.
    type Awaited = HashSet<(PathBuf, OsString)>;

    pub(super) struct Folders {
        /// `None` when the worker checks the folders without a watcher.
        watcher: Option<RecommendedWatcher>,
        watched: Covered,
        awaited: Awaited,
        /// Missing roots checked each interval because no folder above them is watched for them.
        missing_roots: Vec<PathBuf>,
        /// A folder that should be watched is not.
        incomplete: bool,
        /// What [`Folders::follow`] was last given, until a notice that can change what it finds.
        followed: Option<WatchedFolders>,
        /// Called once, after [`Folders::follow`] chose the folders and before it watches the first.
        #[cfg(test)]
        pub(super) before_watch: Option<Box<dyn FnOnce() + Send>>,
    }

    impl Folders {
        pub(super) fn new(inbox: Sender<Notice>, scope: Scope) -> Self {
            // Not the notices of files being opened and closed: the catalog's own scans open every font.
            let kinds = EventKindMask::CREATE | EventKindMask::REMOVE | EventKindMask::MODIFY_DATA | EventKindMask::MODIFY_NAME;
            let tell = move |event: notify::Result<notify::Event>| {
                let notice = match event {
                    Ok(event) if event.kind.is_access() => return,
                    // The system's queue overflowed: it doesn't say where.
                    Ok(event) if event.need_rescan() => Notice::Folders { paths: Vec::new(), lost: false },
                    Ok(event) => Notice::Folders { paths: event.paths, lost: false },
                    Err(error) => Notice::Folders { paths: error.paths, lost: true },
                };
                let _ = inbox.send(notice);
            };
            // The store worker checks folder times each interval when notify uses polling.
            let use_watcher = scope == Scope::Fonts || RecommendedWatcher::kind() != WatcherKind::PollWatcher;
            let watcher = use_watcher.then(|| RecommendedWatcher::new(tell, Config::default().with_event_kinds(kinds)).ok()).flatten();
            Self {
                watcher,
                watched: BTreeMap::new(),
                awaited: HashSet::new(),
                missing_roots: Vec::new(),
                incomplete: true,
                followed: None,
                #[cfg(test)]
                before_watch: None,
            }
        }

        /// Watches these folders and no others. Whether it began to watch one.
        pub(super) fn follow(&mut self, folders: &WatchedFolders) -> bool {
            if self.followed.as_ref() == Some(folders) {
                return false;
            }
            self.followed = Some(folders.clone());
            let Some(watcher) = &mut self.watcher else { return false };
            let (mut wanted, awaited, missing_roots) = wanted(folders);
            self.awaited = awaited;
            self.missing_roots = missing_roots;
            self.watched.retain(|folder, cover| {
                let keep = wanted.get(folder) == Some(cover);
                if !keep {
                    let _ = watcher.unwatch(folder);
                }
                keep
            });
            self.incomplete = wanted.len() > MAX_WATCHED;
            wanted.retain(|folder, _| !self.watched.contains_key(folder));
            let room = MAX_WATCHED.saturating_sub(self.watched.len());
            let mut added = false;
            for (folder, cover) in wanted.into_iter().take(room) {
                let mode = if cover == Cover::Tree { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };
                #[cfg(test)]
                if let Some(before_watch) = self.before_watch.take() {
                    before_watch();
                }
                match watcher.watch(&folder, mode) {
                    Ok(()) => {
                        self.watched.insert(folder, cover);
                        added = true;
                    }
                    Err(error) => {
                        self.incomplete = true;
                        // The user's watches are used up: every other folder would fail too.
                        if matches!(error.kind, notify::ErrorKind::MaxFilesWatch) {
                            break;
                        }
                    }
                }
            }
            added
        }

        /// Whether a change at `paths` can be one of the fonts. A folder above a missing font folder is watched only for
        /// the name that leads to it.
        pub(super) fn hear(&mut self, paths: &[PathBuf]) -> bool {
            let relevant = paths.is_empty() || paths.iter().any(|path| self.is_about_fonts(path));
            if relevant {
                self.look_again();
                // The system ends the watch of a folder that is removed or moved, also when another takes its place.
                // FSEvents watches the path, whatever is there.
                if RecommendedWatcher::kind() != WatcherKind::Fsevent
                    && let Some(watcher) = &mut self.watcher
                {
                    self.watched.retain(|folder, _| {
                        let keep = !paths.iter().any(|path| folder.starts_with(path));
                        if !keep {
                            let _ = watcher.unwatch(folder);
                        }
                        keep
                    });
                }
            }
            relevant
        }

        /// Forgets the watches of the folders at `paths`, or every watch without paths: the system ended them. The next
        /// look without a notice, one interval later, tries again; a folder that fails each time is not tried at once.
        pub(super) fn lose(&mut self, paths: &[PathBuf]) {
            self.incomplete = true;
            let Some(watcher) = &mut self.watcher else { return };
            self.watched.retain(|folder, _| {
                let keep = !(paths.is_empty() || paths.iter().any(|path| folder.starts_with(path)));
                if !keep {
                    let _ = watcher.unwatch(folder);
                }
                keep
            });
        }

        fn is_about_fonts(&self, path: &Path) -> bool {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return true };
            let mut awaited = self.awaited.iter().filter(|(folder, _)| folder == parent).peekable();
            awaited.peek().is_none() || awaited.any(|(_, next)| same_name(next, name)) || self.is_font_folder(parent)
        }

        /// Whether `folder` is watched for the fonts in it, not only for a missing font folder.
        fn is_font_folder(&self, folder: &Path) -> bool {
            self.watched.get(folder) == Some(&Cover::Folder) || in_tree(&self.watched, folder)
        }

        /// The next [`Folders::follow`] looks for the folders anew, also for the same list.
        pub(super) fn look_again(&mut self) {
            self.followed = None;
        }

        pub(super) fn missing_roots(&self) -> &[PathBuf] {
            &self.missing_roots
        }

        /// Whether the system reports every change in the font folders. kqueue reports a folder's entries and not what is
        /// written to its files.
        pub(super) fn cover_all(&self) -> bool {
            self.watcher.is_some() && !self.incomplete && RecommendedWatcher::kind() != WatcherKind::Kqueue
        }
    }

    /// The names are the same file's: any letter case on macOS and Windows.
    fn same_name(a: &OsStr, b: &OsStr) -> bool {
        a == b || RECURSIVE && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    }

    /// The folders to watch, and what missing font folders wait for.
    fn wanted(folders: &WatchedFolders) -> (Covered, Awaited, Vec<PathBuf>) {
        let mut wanted = Covered::new();
        let mut awaited = Awaited::new();
        let mut missing_roots = Vec::new();
        for folder in if RECURSIVE { &folders.roots } else { &folders.all } {
            match real_folder(folder) {
                Some(real) => {
                    wanted.insert(real, if RECURSIVE { Cover::Tree } else { Cover::Folder });
                }
                // FSEvents reports whole trees, and some font folders of macOS never exist: the folder above one can be
                // the whole disk. Check only whether the font folder has appeared.
                None if cfg!(target_os = "macos") => missing_roots.push(folder.clone()),
                None => match nearest_folder(folder) {
                    Some(above) => {
                        awaited.insert(above);
                    }
                    None => missing_roots.push(folder.clone()),
                },
            }
        }
        if RECURSIVE {
            let roots = wanted.clone();
            wanted.retain(|folder, _| folder.parent().is_none_or(|parent| !in_tree(&roots, parent)));
            // A folder a link leads to from inside a font folder. The folders of files that only a font service named are
            // left to its notices.
            for folder in folders.all.iter().filter(|folder| folders.roots.iter().any(|root| folder.starts_with(root))) {
                if let Some(real) = real_folder(folder).filter(|real| !in_tree(&wanted, real)) {
                    wanted.insert(real, Cover::Folder);
                }
            }
        }
        for (folder, _) in &awaited {
            wanted.entry(folder.clone()).or_insert(Cover::Awaited);
        }
        (wanted, awaited, missing_roots)
    }

    /// Whether `folder` is one watched with its subfolders, or in one.
    fn in_tree(covered: &Covered, folder: &Path) -> bool {
        folder.ancestors().any(|above| covered.get(above) == Some(&Cover::Tree))
    }

    fn real_folder(path: &Path) -> Option<PathBuf> {
        std::fs::canonicalize(path).ok().filter(|real| real.is_dir())
    }

    /// The nearest folder that exists above the missing `path`, and the name in it on the way to `path`.
    fn nearest_folder(path: &Path) -> Option<(PathBuf, OsString)> {
        let below = path.ancestors().find(|below| below.parent().is_some_and(|above| real_folder(above).is_some()))?;
        Some((real_folder(below.parent()?)?, below.file_name()?.to_os_string()))
    }
}

#[cfg(not(all(feature = "system", not(target_arch = "wasm32"))))]
mod folders {
    //! Without the `system` feature, and on wasm: no notices, so the folders are looked at every interval.

    use std::path::PathBuf;
    use std::sync::mpsc::Sender;

    use super::{Notice, Scope, WatchedFolders};

    pub(super) struct Folders;

    impl Folders {
        pub(super) fn new(_inbox: Sender<Notice>, _scope: Scope) -> Self {
            Self
        }

        pub(super) fn follow(&mut self, _folders: &WatchedFolders) -> bool {
            false
        }

        pub(super) fn hear(&mut self, _paths: &[PathBuf]) -> bool {
            true
        }

        pub(super) fn lose(&mut self, _paths: &[PathBuf]) {}

        pub(super) fn look_again(&mut self) {}

        pub(super) fn missing_roots(&self) -> &[PathBuf] {
            &[]
        }

        pub(super) fn cover_all(&self) -> bool {
            false
        }
    }
}
