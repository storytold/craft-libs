//! The font preview service's client: subset URLs, a pool that fetches and decodes them, and a
//! disk cache.
//!
//! The service serves a small subset of one font file per preview, addressed by the upstream
//! file's sha256: the face's default sample, printable ASCII, or a set of codepoints, at the
//! instance the list shows or with every axis kept. Responses never change, so the cache never
//! revalidates. With the service at `https://fonts.example.com`, the list's sample of a face is
//! `https://fonts.example.com/v1/faces/<sha256>/list/sample-<h>.woff2`.
//!
//! [`Previews`] requests nothing unless a preview service is set and previews are enabled
//! ([`PreviewStore::preview_service`], [`PreviewStore::previews_enabled`]). Previews are on by
//! default; a user setting turns them off. There is no prompt, and the install consent (the font
//! manager's `Installer::downloads_allowed`) is not consulted: previews are fetched whether or not
//! installs are allowed. With previews off nothing goes to the network, but previews already in
//! the disk cache are still used. Without a service the panel keeps its whole-family previews.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use crate::{Cancel, Client, FetchError, Timeouts, is_font, sha256_hex};

/// The most codepoints one request may name; the service rejects more.
pub const MAX_CODEPOINTS: usize = 256;

/// The largest response accepted. Subsets are a few KB; a `var` subset of CJK text is the largest.
pub const MAX_PREVIEW_BYTES: u64 = 8 << 20;

/// The disk cache's size.
pub const CACHE_LIMIT: u64 = 50 << 20;

/// Requests at a time.
pub const WORKERS: usize = 8;

/// A set of codepoints, as a subset request names them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Codepoints(BTreeSet<char>);

impl Codepoints {
    /// The characters of `text` without C0 and C1 controls and DEL, which no font draws.
    pub fn from_text(text: &str) -> Codepoints {
        text.chars().collect()
    }

    /// How many characters the set holds.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `c` is in the set.
    pub fn contains(&self, c: char) -> bool {
        self.0.contains(&c)
    }

    /// In ascending order.
    pub fn iter(&self) -> impl Iterator<Item = char> + '_ {
        self.0.iter().copied()
    }

    /// Keeps the codepoints `keep` accepts, such as those a face covers.
    pub fn retain(&mut self, mut keep: impl FnMut(char) -> bool) {
        self.0.retain(|&c| keep(c));
    }

    /// The canonical form the service accepts, and so the cache key: ascending lowercase hex
    /// without leading zeros, a run of two or more as `first-last`, joined by commas
    /// (`20,41-5a,e9`). Empty for the empty set.
    pub fn encode(&self) -> String {
        let mut out = String::new();
        let mut rest = self.0.iter().map(|&c| c as u32).peekable();
        while let Some(first) = rest.next() {
            let mut last = first;
            while rest.peek() == Some(&(last + 1)) {
                last += 1;
                rest.next();
            }
            if !out.is_empty() {
                out.push(',');
            }
            let _ = if last == first { write!(out, "{first:x}") } else { write!(out, "{first:x}-{last:x}") };
        }
        out
    }
}

impl FromIterator<char> for Codepoints {
    /// Without C0 and C1 controls and DEL.
    fn from_iter<I: IntoIterator<Item = char>>(chars: I) -> Codepoints {
        Codepoints(chars.into_iter().filter(|&c| !matches!(c as u32, 0..0x20 | 0x7f..=0x9f)).collect())
    }
}

/// Which instance of a face a subset is drawn at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Instance {
    /// What the list shows: the "Regular" named instance of a variable face, else its default,
    /// pinned to a static font.
    List,
    /// Every axis kept, for the detail view's styles and sliders.
    Var,
}

impl Instance {
    fn as_str(self) -> &'static str {
        match self {
            Instance::List => "list",
            Instance::Var => "var",
        }
    }
}

/// The first 12 lowercase hex digits of the sha256 of a sample text (UTF-8, as the index has
/// it), which names the sample subset for that text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SampleHash(String);

impl SampleHash {
    /// The hash of `text`.
    pub fn of(text: &str) -> SampleHash {
        SampleHash(sha256_hex(text.as_bytes())[..12].to_string())
    }

    /// The hash as the 12 hex digits it is written as.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Which characters a subset holds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Subset {
    /// The face's default sample (its script's sentence from the index) and the family name.
    /// The hash names the text the client has; the service answers 404 for any other.
    Sample(SampleHash),
    /// Printable ASCII, U+0020 to U+007E, for faces that cover Latin.
    Ascii,
    /// These codepoints, for typed text the static subsets don't cover.
    Codepoints(Codepoints),
}

/// One subset of one face: a request, a cache entry and the key results come back under.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PreviewKey {
    sha256: String,
    instance: Instance,
    subset: Subset,
}

impl PreviewKey {
    /// The subset of the font file with this sha256 (as the index has it). `None` for a sha256
    /// that isn't 64 hex digits, and for codepoints that are empty or more than
    /// [`MAX_CODEPOINTS`].
    pub fn new(sha256: &str, instance: Instance, subset: Subset) -> Option<PreviewKey> {
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if let Subset::Codepoints(c) = &subset
            && (c.is_empty() || c.len() > MAX_CODEPOINTS)
        {
            return None;
        }
        Some(PreviewKey { sha256: sha256.to_ascii_lowercase(), instance, subset })
    }

    /// The sha256 of the font file the preview is of.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// The instance the preview shows.
    pub fn instance(&self) -> Instance {
        self.instance
    }

    /// The subset the preview covers.
    pub fn subset(&self) -> &Subset {
        &self.subset
    }

    /// The path below the service's base URL: `v1/faces/<sha256>/<instance>/sample-<h>.woff2`,
    /// `.../ascii.woff2` or `.../u/<codepoints>.woff2`.
    pub fn path(&self) -> String {
        let what = match &self.subset {
            Subset::Sample(h) => format!("sample-{}", h.as_str()),
            Subset::Ascii => "ascii".to_string(),
            Subset::Codepoints(c) => format!("u/{}", c.encode()),
        };
        format!("v1/faces/{}/{}/{what}.woff2", self.sha256, self.instance.as_str())
    }

    /// The URL at the service whose base URL is `service`.
    pub fn url(&self, service: &str) -> String {
        format!("{}/{}", service.trim_end_matches('/'), self.path())
    }
}

/// Why a preview didn't load.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreviewError {
    /// The user turned previews off, and the subset isn't cached.
    PreviewsOff,
    /// No preview service is set.
    NoService,
    /// The request failed: the network, an HTTP status (503 while the service is busy), the
    /// size limit.
    Failed(String),
    /// The service has no such subset (HTTP 404): for a sample, its text isn't the client's.
    NotFound,
    /// The response isn't a WOFF2 font with outlines.
    NotAFont,
    /// No thread of the pool could start, and why. Nothing was read or sent; the next request tries again.
    NotStarted(String),
    /// The load panicked, in the [`Fetch`], the [`PreviewStore`] or the decoder. The pool goes on with the other requests.
    /// The next request for the key can panic again.
    Stopped,
}

impl std::fmt::Display for PreviewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PreviewError::PreviewsOff => f.write_str("font previews are turned off"),
            PreviewError::NoService => f.write_str("no preview service is set"),
            PreviewError::Failed(e) => f.write_str(e),
            PreviewError::NotFound => f.write_str("the service has no such preview"),
            PreviewError::NotAFont => f.write_str("the preview is not a font, or a damaged one"),
            PreviewError::NotStarted(e) => write!(f, "the thread that loads previews couldn't start: {e}"),
            PreviewError::Stopped => f.write_str("loading the preview stopped unexpectedly"),
        }
    }
}

impl std::error::Error for PreviewError {}

/// A finished request.
#[derive(Debug)]
#[non_exhaustive]
pub struct Preview {
    /// The key the preview was fetched for.
    pub key: PreviewKey,
    /// The decoded font file (TrueType or OpenType), ready to register.
    pub font: Result<Vec<u8>, PreviewError>,
}

pub use crate::service::PreviewStore;

/// How the pool downloads: the store's [`Client`], or a stand-in in tests.
pub trait Fetch: Send + Sync {
    /// GETs `url`, built from the preview-service setting, at most `max` bytes, stopping soon after `cancel` is set.
    fn get(&self, url: &str, max: u64, cancel: &Cancel) -> Result<Vec<u8>, FetchError>;

    /// Ends a pause of the requests to the preview service at `service` after a network failure. Nothing by default, for
    /// a stand-in without a pause.
    fn retry_service(&self, _service: &str) {}
}

impl Fetch for Client {
    fn get(&self, url: &str, max: u64, cancel: &Cancel) -> Result<Vec<u8>, FetchError> {
        Client::get_from_service(self, url, max, cancel, &mut |_| {})
    }

    fn retry_service(&self, service: &str) {
        self.clear_service_down(service);
    }
}

/// Subsets as the service sent them (WOFF2), one file per key, named by the sha256 of the key's
/// path. The least recently used go once the folder holds more than its limit. Several apps can
/// share the folder: a file another one removed is a miss.
pub struct DiskCache {
    dir: PathBuf,
    limit: u64,
    /// Read from the folder on first use.
    entries: Mutex<Option<Entries>>,
}

#[derive(Default)]
struct Entries {
    /// File name to its size and last use.
    files: HashMap<String, (u64, u64)>,
    /// Last use to file name, oldest first.
    order: BTreeMap<u64, String>,
    total: u64,
    tick: u64,
}

impl Entries {
    fn touch(&mut self, name: &str, size: u64) {
        self.tick += 1;
        if let Some((old_size, old_tick)) = self.files.insert(name.to_string(), (size, self.tick)) {
            self.order.remove(&old_tick);
            self.total = self.total.saturating_sub(old_size);
        }
        self.order.insert(self.tick, name.to_string());
        self.total = self.total.saturating_add(size);
    }

    fn forget(&mut self, name: &str) {
        if let Some((size, tick)) = self.files.remove(name) {
            self.order.remove(&tick);
            self.total = self.total.saturating_sub(size);
        }
    }

    /// Removes the oldest files, except `keep`, until the rest fit in `limit`.
    fn evict(&mut self, dir: &Path, limit: u64, keep: Option<&str>) {
        while self.total > limit {
            let Some(name) = self.order.values().find(|n| Some(n.as_str()) != keep).cloned() else { break };
            let _ = std::fs::remove_file(dir.join(&name));
            self.forget(&name);
        }
    }
}

/// A temporary file older than this belongs to a write that never finished.
const STALE_TEMP: Duration = Duration::from_secs(600);

impl DiskCache {
    /// A cache in `dir` (created on the first write) of at most `limit` bytes.
    pub fn new(dir: impl Into<PathBuf>, limit: u64) -> DiskCache {
        DiskCache { dir: dir.into(), limit, entries: Mutex::new(None) }
    }

    /// The folder previews are cached in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The bytes cached for `path` ([`PreviewKey::path`]), marking them as just used.
    pub fn get(&self, path: &str) -> Option<Vec<u8>> {
        let name = file_name(path);
        let file = self.dir.join(&name);
        let bytes = std::fs::metadata(&file).ok().filter(|m| m.len() <= MAX_PREVIEW_BYTES).and_then(|_| std::fs::read(&file).ok());
        match bytes {
            Some(bytes) => {
                self.with(|e| e.touch(&name, bytes.len() as u64));
                // The modification time keeps the order for the next session.
                let _ = std::fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(SystemTime::now()));
                Some(bytes)
            }
            None => {
                self.with(|e| e.forget(&name));
                None
            }
        }
    }

    /// Whether `path` is cached, without marking it used. Asks the folder, which another app
    /// sharing it may have added to since it was read.
    pub fn contains(&self, path: &str) -> bool {
        std::fs::metadata(self.dir.join(file_name(path))).is_ok_and(|m| m.is_file())
    }

    /// Caches `bytes` for `path`, then removes the least recently used past the limit. Bytes
    /// larger than the whole limit aren't cached.
    pub fn put(&self, path: &str, bytes: &[u8]) {
        let size = bytes.len() as u64;
        if size > self.limit {
            return;
        }
        let name = file_name(path);
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        // A reader never sees half a file: write beside it, then rename.
        static N: AtomicU64 = AtomicU64::new(0);
        let temp = self.dir.join(format!(".tmp-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        if std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, self.dir.join(&name))).is_err() {
            let _ = std::fs::remove_file(&temp);
            return;
        }
        self.with(|e| {
            e.touch(&name, size);
            e.evict(&self.dir, self.limit, Some(&name));
        });
    }

    /// Removes the entry for `path`, as when it doesn't decode.
    pub fn remove(&self, path: &str) {
        let name = file_name(path);
        let _ = std::fs::remove_file(self.dir.join(&name));
        self.with(|e| e.forget(&name));
    }

    /// Bytes held.
    pub fn size(&self) -> u64 {
        self.with(|e| e.total)
    }

    fn with<R>(&self, f: impl FnOnce(&mut Entries) -> R) -> R {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        f(guard.get_or_insert_with(|| self.scan()))
    }

    /// The files in the folder, oldest modification first; drops stale temporary files and
    /// whatever no longer fits.
    fn scan(&self) -> Entries {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = entry.metadata() else { continue };
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if name.starts_with(".tmp-") {
                if modified.elapsed().is_ok_and(|age| age > STALE_TEMP) {
                    let _ = std::fs::remove_file(entry.path());
                }
            } else if meta.is_file() && is_entry_name(&name) {
                found.push((modified, name, meta.len()));
            }
        }
        found.sort();
        let mut entries = Entries::default();
        for (_, name, size) in found {
            entries.touch(&name, size);
        }
        entries.evict(&self.dir, self.limit, None);
        entries
    }
}

fn file_name(path: &str) -> String {
    format!("{}.woff2", sha256_hex(path.as_bytes()))
}

fn is_entry_name(name: &str) -> bool {
    name.strip_suffix(".woff2").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Starts a thread with this name that runs the closure.
type Spawn = fn(String, Box<dyn FnOnce() + Send>) -> std::io::Result<()>;

fn spawn_thread(name: String, run: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    std::thread::Builder::new().name(name).spawn(run).map(|_| ())
}

/// Gives the font file inside a WOFF2 response, as [`decode`] does.
type Decode = fn(&[u8]) -> Result<Vec<u8>, PreviewError>;

/// Fetches subsets on [`WORKERS`] threads of its own, separate from the panel's jobs, highest
/// priority first. Results wait in [`Previews::poll`]; a cancelled request delivers nothing.
///
/// Each request reads the disk cache first. Only on a miss, and only while previews are enabled
/// and a service is set, does it go to the network; the response is decoded, checked and cached.
/// Without a service, requests come back as [`PreviewError::NoService`] at once and nothing is
/// read or fetched. When no thread can start, they come back as [`PreviewError::NotStarted`], and
/// the next request tries to start the threads again. A request whose load panics comes back as
/// [`PreviewError::Stopped`], and its thread goes on to the next one.
pub struct Previews {
    installer: Arc<dyn PreviewStore>,
    fetcher: Arc<dyn Fetch>,
    cache: Option<Arc<DiskCache>>,
    wake: Option<Wake>,
    workers: usize,
    spawn: Spawn,
    decode: Decode,
    shared: Arc<Shared>,
    tx: Sender<Preview>,
    rx: Receiver<Preview>,
}

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
}

#[derive(Default)]
struct State {
    /// Waiting: priority and order of arrival.
    queued: HashMap<PreviewKey, (u32, u64)>,
    /// Being fetched: the job's id and its cancel flag.
    running: HashMap<PreviewKey, (u64, Cancel)>,
    next: u64,
    /// At least one worker thread started.
    started: bool,
    stop: bool,
}

impl State {
    /// The highest priority, then the oldest.
    fn take_next(&mut self) -> Option<PreviewKey> {
        let key = self.queued.iter().max_by_key(|(_, (priority, seq))| (*priority, std::cmp::Reverse(*seq))).map(|(k, _)| k.clone())?;
        self.queued.remove(&key);
        Some(key)
    }

    fn is_running(&self, key: &PreviewKey) -> bool {
        self.running.get(key).is_some_and(|(_, c)| !c.is_cancelled())
    }
}

impl Previews {
    /// A pool fetching with the store's client ([`PreviewStore::http_client`]) given short timeouts
    /// (10 s to connect, 15 s to respond, 30 s overall; the down state stays shared), else with its
    /// own [`Client`]. A network failure of the service pauses its requests for a minute, for every
    /// user of the same client (installs too). It caches in the store's
    /// [`PreviewStore::preview_cache`] folder, up to [`CACHE_LIMIT`]. It starts its threads on the
    /// first request.
    pub fn new(installer: Arc<dyn PreviewStore>) -> Previews {
        let timeouts = Timeouts { connect: Duration::from_secs(10), response: Duration::from_secs(15), overall: Duration::from_secs(30) };
        let client = installer.http_client().map_or_else(|| Client::new(timeouts), |c| c.with_timeouts(timeouts));
        let cache = installer.preview_cache().map(|dir| Arc::new(DiskCache::new(dir, CACHE_LIMIT)));
        let (tx, rx) = channel();
        Previews {
            installer,
            fetcher: Arc::new(client),
            cache,
            wake: None,
            workers: WORKERS,
            spawn: spawn_thread,
            decode,
            shared: Arc::new(Shared { state: Mutex::new(State::default()), ready: Condvar::new() }),
            tx,
            rx,
        }
    }

    /// Fetches through `fetcher` instead.
    pub fn with_fetcher(mut self, fetcher: Arc<dyn Fetch>) -> Previews {
        self.fetcher = fetcher;
        self
    }

    /// Caches in `cache`, or with `None` not at all.
    pub fn with_cache(mut self, cache: Option<DiskCache>) -> Previews {
        self.cache = cache.map(Arc::new);
        self
    }

    /// Runs `workers` requests at a time (at least one) instead of [`WORKERS`].
    pub fn with_workers(mut self, workers: usize) -> Previews {
        self.workers = workers.max(1);
        self
    }

    /// Calls `wake` after each result, such as egui's `request_repaint`: from a worker thread, or inside
    /// [`request`](Self::request) when no thread could start. A worker thread goes on loading after a panic in `wake`;
    /// [`request`](Self::request) and [`retry_service`](Self::retry_service) pass one on to their caller.
    pub fn on_ready(mut self, wake: impl Fn() + Send + Sync + 'static) -> Previews {
        self.wake = Some(Arc::new(wake));
        self
    }

    /// Whether a preview service is set and previews are enabled. It reads the store's settings, so callers ask when the
    /// panel opens or its settings change, not every frame.
    pub fn available(&self) -> bool {
        self.installer.preview_service().is_some() && self.installer.previews_enabled()
    }

    /// Starts afresh for a user who asks again: cancels every request, drops the failures not polled yet and ends the
    /// pause of the service's requests after a network failure. The next request reaches the service. Previews already
    /// fetched stay for [`poll`](Self::poll).
    pub fn retry_service(&self) {
        self.retain(|_| false);
        // Nothing is sent for a cancelled request, so what is here is all there is from before.
        let fetched: Vec<Preview> = self.poll().into_iter().filter(|preview| preview.font.is_ok()).collect();
        let waiting = !fetched.is_empty();
        for preview in fetched {
            let _ = self.tx.send(preview);
        }
        if let Some(wake) = self.wake.as_ref().filter(|_| waiting) {
            wake();
        }
        if let Some(service) = self.installer.preview_service() {
            self.fetcher.retry_service(&service);
        }
    }

    /// The disk cache, if there is one.
    pub fn cache(&self) -> Option<&DiskCache> {
        self.cache.as_deref()
    }

    /// Queues `key` at `priority` (higher first; the same priority in the order asked). A key
    /// already queued takes the new priority; one being fetched is left alone. Without a thread to
    /// load it, `key` comes back as [`PreviewError::NotStarted`].
    pub fn request(&self, key: PreviewKey, priority: u32) {
        let mut state = self.lock();
        if state.is_running(&key) {
            return;
        }
        if !state.started {
            if let Err(e) = self.start() {
                // Sent under the lock, as a worker does.
                let _ = self.tx.send(Preview { key, font: Err(PreviewError::NotStarted(e.to_string())) });
                drop(state);
                if let Some(wake) = &self.wake {
                    wake();
                }
                return;
            }
            state.started = true;
        }
        let seq = state.next;
        state.next += 1;
        let entry = state.queued.entry(key).or_insert((priority, seq));
        entry.0 = priority;
        drop(state);
        self.shared.ready.notify_one();
    }

    /// Drops `key` from the queue, or stops fetching it. Nothing is delivered for it, unless it
    /// finished before the call.
    pub fn cancel(&self, key: &PreviewKey) {
        self.retain(|k| k != key);
    }

    /// Cancels every queued and running request `keep` rejects, such as rows that scrolled out
    /// of the window.
    pub fn retain(&self, mut keep: impl FnMut(&PreviewKey) -> bool) {
        let mut state = self.lock();
        state.queued.retain(|k, _| keep(k));
        for (key, (_, cancel)) in &state.running {
            if !keep(key) {
                cancel.cancel();
            }
        }
    }

    /// Whether `key` is queued or being fetched.
    pub fn is_pending(&self, key: &PreviewKey) -> bool {
        let state = self.lock();
        state.queued.contains_key(key) || state.is_running(key)
    }

    /// Requests queued or being fetched.
    pub fn pending(&self) -> usize {
        let state = self.lock();
        state.queued.len() + state.running.values().filter(|(_, c)| !c.is_cancelled()).count()
    }

    /// The results since the last call.
    pub fn poll(&self) -> Vec<Preview> {
        self.rx.try_iter().collect()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the workers. A pool short of threads still works, more slowly; the first error when none started.
    fn start(&self) -> std::io::Result<()> {
        let mut started = false;
        let mut failed = None;
        for i in 0..self.workers {
            let worker = Worker {
                installer: Arc::clone(&self.installer),
                fetcher: Arc::clone(&self.fetcher),
                cache: self.cache.clone(),
                decode: self.decode,
                wake: self.wake.clone(),
                shared: Arc::clone(&self.shared),
                tx: self.tx.clone(),
            };
            match (self.spawn)(format!("font-previews-{i}"), Box::new(move || worker.run())) {
                Ok(()) => started = true,
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        failed.filter(|_| !started).map_or(Ok(()), Err)
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        let mut state = self.lock();
        state.stop = true;
        state.queued.clear();
        for (_, cancel) in state.running.values() {
            cancel.cancel();
        }
        drop(state);
        self.shared.ready.notify_all();
    }
}

struct Worker {
    installer: Arc<dyn PreviewStore>,
    fetcher: Arc<dyn Fetch>,
    cache: Option<Arc<DiskCache>>,
    decode: Decode,
    wake: Option<Wake>,
    shared: Arc<Shared>,
    tx: Sender<Preview>,
}

impl Worker {
    /// Loads requests until the pool is dropped. No thread takes the place of one that ended, so a panic in a load or in
    /// the wake stays with its request.
    fn run(self) {
        while let Some((key, id, cancel)) = self.next() {
            let font = catch_unwind(AssertUnwindSafe(|| self.load(&key, &cancel))).unwrap_or(Err(PreviewError::Stopped));
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.running.get(&key).is_some_and(|(i, _)| *i == id) {
                state.running.remove(&key);
            }
            if cancel.is_cancelled() {
                continue;
            }
            // Sent under the lock, so a cancel that returned has either dropped it or comes after.
            let _ = self.tx.send(Preview { key, font });
            drop(state);
            if let Some(wake) = &self.wake {
                let _ = catch_unwind(AssertUnwindSafe(|| wake()));
            }
        }
    }

    /// Waits for a request; `None` once the pool is dropped.
    fn next(&self) -> Option<(PreviewKey, u64, Cancel)> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.stop {
                return None;
            }
            if let Some(key) = state.take_next() {
                let id = state.next;
                state.next += 1;
                let cancel = Cancel::new();
                state.running.insert(key.clone(), (id, cancel.clone()));
                return Some((key, id, cancel));
            }
            state = self.shared.ready.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn load(&self, key: &PreviewKey, cancel: &Cancel) -> Result<Vec<u8>, PreviewError> {
        let Some(service) = self.installer.preview_service() else { return Err(PreviewError::NoService) };
        let path = key.path();
        if let Some(cache) = &self.cache
            && let Some(bytes) = cache.get(&path)
        {
            match self.decode(&bytes) {
                Ok(font) => return Ok(font),
                Err(_) => cache.remove(&path),
            }
        }
        if !self.installer.previews_enabled() {
            return Err(PreviewError::PreviewsOff);
        }
        let bytes = self.fetcher.get(&key.url(&service), MAX_PREVIEW_BYTES, cancel).map_err(|e| match e {
            FetchError::Failed(m) if m == "HTTP 404" => PreviewError::NotFound,
            e => PreviewError::Failed(e.to_string()),
        })?;
        let font = self.decode(&bytes)?;
        if let Some(cache) = &self.cache {
            cache.put(&path, &bytes);
        }
        Ok(font)
    }

    /// The font file inside `woff2`. A panic of the decoder is an error here, so a cached file that causes one is removed
    /// and fetched again.
    fn decode(&self, woff2: &[u8]) -> Result<Vec<u8>, PreviewError> {
        let decode = self.decode;
        catch_unwind(|| decode(woff2)).unwrap_or(Err(PreviewError::Stopped))
    }
}

/// The font file inside a WOFF2 response, when it parses and has outlines.
pub(crate) fn decode(woff2: &[u8]) -> Result<Vec<u8>, PreviewError> {
    let font = crate::decode_woff2(woff2).map_err(|_| PreviewError::NotAFont)?;
    if is_font(&font) { Ok(font) } else { Err(PreviewError::NotAFont) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store without a preview service: a worker answers each request with [`PreviewError::NoService`] at once.
    struct NoService;

    impl PreviewStore for NoService {}

    fn key(n: u8) -> PreviewKey {
        PreviewKey::new(&format!("{n:064x}"), Instance::List, Subset::Ascii).unwrap()
    }

    /// A pool that starts its threads with `spawn`, and what receives a message for each of its wakes.
    fn pool(spawn: Spawn) -> (Previews, Receiver<()>) {
        let (woken, wakes) = channel();
        let mut previews = Previews::new(Arc::new(NoService)).on_ready(move || _ = woken.send(()));
        previews.spawn = spawn;
        (previews, wakes)
    }

    /// The keys and errors that wait in the pool.
    fn errors(previews: &Previews) -> Vec<(PreviewKey, PreviewError)> {
        previews.poll().into_iter().filter_map(|preview| Some((preview.key, preview.font.err()?))).collect()
    }

    #[test]
    fn a_pool_whose_threads_cannot_start_fails_the_request_and_tries_again_on_the_next() {
        let (mut previews, wakes) = pool(|_, _| Err(std::io::Error::other("no thread")));
        for n in [1, 2] {
            previews.request(key(n), 1);
            assert_eq!(errors(&previews), [(key(n), PreviewError::NotStarted("no thread".into()))]);
            assert_eq!(previews.pending(), 0, "the request does not stay queued");
            assert_eq!(wakes.try_iter().count(), 1);
        }

        previews.spawn = spawn_thread;
        previews.request(key(1), 1);
        wakes.recv().unwrap();
        assert_eq!(errors(&previews), [(key(1), PreviewError::NoService)], "a worker took the request");
    }

    #[test]
    fn a_pool_whose_first_thread_cannot_start_loads_every_request_with_the_others() {
        let (previews, wakes) =
            pool(|name, run| if name == "font-previews-0" { Err(std::io::Error::other("no thread")) } else { spawn_thread(name, run) });
        let previews = previews.with_workers(2);
        for n in [1, 2] {
            previews.request(key(n), 1);
            wakes.recv().unwrap();
            assert_eq!(errors(&previews), [(key(n), PreviewError::NoService)]);
        }
    }

    /// A store with a preview service.
    struct WithService;

    impl PreviewStore for WithService {
        fn preview_service(&self) -> Option<String> {
            Some("https://fonts.example.com".into())
        }
    }

    /// Answers every request with these bytes.
    struct Answer(&'static [u8]);

    impl Fetch for Answer {
        fn get(&self, _: &str, _: u64, _: &Cancel) -> Result<Vec<u8>, FetchError> {
            Ok(self.0.to_vec())
        }
    }

    /// Takes `sound` for a font and panics on anything else.
    fn panic_unless_sound(woff2: &[u8]) -> Result<Vec<u8>, PreviewError> {
        assert_eq!(woff2, b"sound");
        Ok(b"font".to_vec())
    }

    #[test]
    fn a_cached_file_that_panics_the_decoder_is_removed_and_fetched_again() {
        let dir = std::env::temp_dir().join(format!("craft-font-store-decode-panic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // What the service answers for a preview whose cached file panics the decoder, and what comes back.
        for (answer, font) in [(b"sound".as_slice(), Ok(b"font".to_vec())), (b"damaged", Err(PreviewError::Stopped))] {
            let cache = DiskCache::new(&dir, CACHE_LIMIT);
            cache.put(&key(1).path(), b"cached");
            let (woken, wakes) = channel();
            let mut previews = Previews::new(Arc::new(WithService))
                .with_fetcher(Arc::new(Answer(answer)))
                .with_cache(Some(cache))
                .on_ready(move || _ = woken.send(()));
            previews.decode = panic_unless_sound;
            previews.request(key(1), 1);
            wakes.recv().unwrap();
            assert_eq!(previews.poll().into_iter().map(|preview| preview.font).collect::<Vec<_>>(), std::slice::from_ref(&font));
            assert_eq!(previews.cache().unwrap().get(&key(1).path()), font.is_ok().then(|| answer.to_vec()));
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
