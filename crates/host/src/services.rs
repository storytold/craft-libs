//! The service traits of a [`Host`](crate::Host) and their default implementations.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Wakes the app's event loop so it runs a frame (`ctx.request_repaint()` in an egui app).
/// Services call it from any thread when work they did for the UI is ready. Cloning shares the
/// callback.
#[derive(Clone)]
pub struct Wake(Arc<dyn Fn() + Send + Sync>);

impl Wake {
    /// A wake that runs `wake`; it may be called from any thread.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(wake))
    }

    /// A wake that does nothing (tests, headless runs).
    pub fn none() -> Self {
        Self::new(|| {})
    }

    /// Asks the event loop for a frame.
    pub fn wake(&self) {
        (self.0)();
    }
}

impl fmt::Debug for Wake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Wake")
    }
}

/// Who the app is: shown by About, the updater and recovery.
#[derive(Clone, Debug)]
pub struct AppInfo {
    /// The settings folder name, as craft-settings' `APP_ID` (`"photocraft"`).
    pub id: &'static str,
    /// The display name (`"PhotoCraft"`).
    pub name: &'static str,
    /// `env!("CARGO_PKG_VERSION")`.
    pub version: &'static str,
}

/// An app's shipped icon, as the app embeds it: the full-colour master and optional drawings for the small sizes
/// (16, 24 and 32 points) where the master does not read. Each drawing is SVG text or PNG data, told apart by the PNG
/// signature. An app declares it from its `assets/app-icon/` files:
///
/// ```
/// # use craft_host::AppIconSource;
/// # const MASTER: &[u8] = b"<svg/>";
/// # const SMALL: &[u8] = b"<svg/>";
/// const ICON: AppIconSource = AppIconSource::new(MASTER).small(&[(16, SMALL)]);
/// ```
#[derive(Clone, Copy)]
pub struct AppIconSource {
    master: &'static [u8],
    small: &'static [(u32, &'static [u8])],
}

impl AppIconSource {
    /// An icon with only its master drawing.
    pub const fn new(master: &'static [u8]) -> Self {
        AppIconSource { master, small: &[] }
    }

    /// The drawings for small sizes, each with its size in points: 16, 24 or 32. A drawing for another size is not
    /// used.
    #[must_use]
    pub const fn small(mut self, drawings: &'static [(u32, &'static [u8])]) -> Self {
        self.small = drawings;
        self
    }

    /// The master drawing.
    pub fn master(&self) -> &'static [u8] {
        self.master
    }

    /// The drawings for small sizes, with their sizes in points.
    pub fn small_drawings(&self) -> &'static [(u32, &'static [u8])] {
        self.small
    }

    /// Whether `other` is this very icon: the same embedded drawings, compared by address, not by content.
    pub fn same(&self, other: &AppIconSource) -> bool {
        std::ptr::eq(self.master, other.master) && std::ptr::eq(self.small, other.small)
    }
}

impl fmt::Debug for AppIconSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let small: Vec<(u32, usize)> = self.small.iter().map(|(side, drawing)| (*side, drawing.len())).collect();
        f.debug_struct("AppIconSource").field("master", &self.master.len()).field("small", &small).finish()
    }
}

/// Library features' settings sections in the app's settings file, one TOML table per section.
/// [`MemorySections`] keeps them in memory (tests, wasm without storage).
pub trait SectionStore: Send + Sync {
    /// The table stored under `key`, if any.
    fn read(&self, key: &str) -> Option<toml::Table>;
    /// Stores `table` under `key`, replacing the previous one.
    fn write(&self, key: &str, table: toml::Table);

    /// Like [`read`](Self::read), but lets a read-modify-write distinguish a storage error from a
    /// missing table. Stores that cannot report read errors keep the default.
    fn try_read(&self, key: &str) -> std::io::Result<Option<toml::Table>> {
        Ok(self.read(key))
    }

    /// Reports a refusal at the time of the write. The default hands the table to [`write`](Self::write);
    /// a store that saves later still reports any save error then, not here.
    fn try_write(&self, key: &str, table: toml::Table) -> std::io::Result<()> {
        self.write(key, table);
        Ok(())
    }

    /// Writes `table` only if the section still matches the result of [`try_read`](Self::try_read).
    /// `Ok(false)` means it changed: start the edit again, including any checks on the old values.
    /// The default checks just before [`try_write`](Self::try_write), but another writer can still
    /// get in between. Stores with a lock should compare and replace under that lock.
    fn try_write_if_unchanged(&self, key: &str, expected: Option<&toml::Table>, table: toml::Table) -> std::io::Result<bool> {
        if !same_section(self.try_read(key)?.as_ref(), expected) {
            return Ok(false);
        }
        self.try_write(key, table)?;
        Ok(true)
    }
}

/// Compare the tables for [`SectionStore::try_write_if_unchanged`]. Compare floats by their bits:
/// an unchanged TOML `nan` must not block every edit, and the sign of a zero can change.
pub fn same_section(a: Option<&toml::Table>, b: Option<&toml::Table>) -> bool {
    fn same_value(a: &toml::Value, b: &toml::Value) -> bool {
        use toml::Value;
        match (a, b) {
            (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same_value(v, w)),
            (Value::Table(x), Value::Table(y)) => same_section(Some(x), Some(y)),
            _ => a == b,
        }
    }
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x.len() == y.len() && x.iter().all(|(key, v)| y.get(key).is_some_and(|w| same_value(v, w))),
        _ => false,
    }
}

/// A library feature's settings: one serde struct, saved under `KEY`. Not craft-settings'
/// `Settings` trait, which is the app's whole settings struct.
pub trait Section: Serialize + DeserializeOwned + Default {
    /// The table name in the settings file (`"fonts_panel"`).
    const KEY: &'static str;
}

/// Sections kept in memory.
#[derive(Default)]
pub struct MemorySections(Mutex<HashMap<String, toml::Table>>);

impl SectionStore for MemorySections {
    fn read(&self, key: &str) -> Option<toml::Table> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned()
    }

    fn write(&self, key: &str, table: toml::Table) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_owned(), table);
    }

    fn try_write_if_unchanged(&self, key: &str, expected: Option<&toml::Table>, table: toml::Table) -> std::io::Result<bool> {
        let mut sections = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !same_section(sections.get(key), expected) {
            return Ok(false);
        }
        sections.insert(key.to_owned(), table);
        Ok(true)
    }
}

/// Command words by command id (`"file.save"`). craft-keymap implements it over the app's
/// catalog; [`NoCommands`] returns the English label it is given.
pub trait Commands: Send + Sync {
    /// The label of command `id`; `english` is the library's default wording.
    fn label(&self, id: &str, english: &str) -> String;
    /// The shortcut hint of command `id`, if it has one. The default is none.
    fn hint(&self, _id: &str) -> Option<String> {
        None
    }
}

/// English command labels.
pub struct NoCommands;

impl Commands for NoCommands {
    fn label(&self, _id: &str, english: &str) -> String {
        english.to_owned()
    }
}

/// Background work.
pub trait Jobs: Send + Sync {
    /// Runs `job` in the background; `name` labels the thread where there is one.
    fn spawn(&self, name: &str, job: Box<dyn FnOnce() + Send>);
    /// Whether `spawn` runs the job on the calling thread before it returns, so a job spawned from the UI thread is
    /// UI-thread work. The default is false.
    fn runs_inline(&self) -> bool {
        false
    }
}

/// The stack of each [`ThreadJobs`] thread, in bytes, in place of std's smaller default (and of `RUST_MIN_STACK`). Jobs
/// read documents, and a thread that runs out of stack ends the whole process. The size is address space: the system
/// gives the thread memory only for the part it uses.
#[cfg(not(target_arch = "wasm32"))]
const JOB_STACK_SIZE: usize = 16 << 20;

/// Spawns a thread per job, with a larger stack than std's default so that a job can read a document.
#[cfg(not(target_arch = "wasm32"))]
pub struct ThreadJobs;

#[cfg(not(target_arch = "wasm32"))]
impl Jobs for ThreadJobs {
    fn spawn(&self, name: &str, job: Box<dyn FnOnce() + Send>) {
        // A failed spawn drops the job: background work is never required for correctness.
        let _ = std::thread::Builder::new().name(name.to_owned()).stack_size(JOB_STACK_SIZE).spawn(job);
    }
}

/// Runs each job at once on the calling thread (tests, wasm).
pub struct InlineJobs;

impl Jobs for InlineJobs {
    fn spawn(&self, _name: &str, job: Box<dyn FnOnce() + Send>) {
        job();
    }

    fn runs_inline(&self) -> bool {
        true
    }
}

/// A [`Jobs`] that keeps every job until a test or story runs it: [`run_next`](Self::run_next)
/// runs the oldest one on the calling thread. Stories show loading, stand-in and failure states
/// one step at a time ("Finish next"), and tests order background work exactly, without threads.
/// A job that spawns another while it runs (a [`JobQueue`](crate::queue::JobQueue) lane starting
/// its next run) queues it behind the others; the lock is not held while a job runs.
#[derive(Default)]
pub struct ManualJobs {
    waiting: Mutex<std::collections::VecDeque<Box<dyn FnOnce() + Send>>>,
}

impl ManualJobs {
    /// A queue with no waiting jobs.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs the oldest waiting job; false when none waits.
    pub fn run_next(&self) -> bool {
        // new: the stories' "Finish next" button and the queue tests.
        let job = self.waiting.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
        job.map(|job| job()).is_some()
    }

    /// Runs jobs until none waits, including the ones they spawn, and returns how many ran.
    pub fn run_all(&self) -> usize {
        // new: a test that only needs every job done.
        let mut ran = 0;
        while self.run_next() {
            ran += 1;
        }
        ran
    }

    /// How many jobs wait.
    pub fn waiting(&self) -> usize {
        // new: stories show it beside the "Finish next" button.
        self.waiting.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl Jobs for ManualJobs {
    /// Queues `job` behind the waiting ones; `name` is not kept.
    fn spawn(&self, _name: &str, job: Box<dyn FnOnce() + Send>) {
        // new: see `ManualJobs`.
        self.waiting.lock().unwrap_or_else(|e| e.into_inner()).push_back(job);
    }
}
