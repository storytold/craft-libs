//! Open files that change on disk (N10.02): another app or a build rewrites a document that is
//! open, and the app reloads it or says so.
//!
//! Cheap by design (storytold/pdfcraft#431). One worker thread looks at each watched file's metadata,
//! never its contents, and sleeps without waking while nothing is watched. Without the
//! `watch-events` feature it looks every [`IDLE`]. With it, the system tells the worker when
//! something in a watched file's folder changed (`notify`: ReadDirectoryChangesW, inotify,
//! FSEvents, kqueue), and the worker looks then and every [`BACKSTOP`], for the network drives
//! and dropped events the system doesn't report; a folder it can't watch is looked at every
//! [`IDLE`]. The folder, not the file, is watched, so a writer that replaces the file (writes a
//! copy and renames it over) is heard. A changed file is read only once it has stopped changing
//! ([`SETTLE`] apart) and, when the app gives a [`ReadPolicy::Whole`] check, once it looks
//! complete (PdfCraft reads the last KiB first and wants `%%EOF`). The app's own saves are recognised by the [`FileStamp`] it records
//! after writing ([`FileWatch::known_now`]), so they never count as a change.
//!
//! What the app does with a [`Changed`] is its rule: PdfCraft reloads a clean document in place
//! and shows [`FILE_CHANGED_UNSAVED`] over one with unsaved changes; PhotoCraft does not watch
//! and asks at Save time instead ([`FileWatch::check_disk`], `craft_dialogs::save`).
//!
//! Each version the app reads or writes ([`FileWatch::known_now`]) also gets a SHA-256 digest of
//! its bytes, taken on a thread of its own. At Save time a file whose stamp changed but whose
//! bytes did not (a cloud-sync client setting attributes, or putting the same bytes back as a new
//! file) is not a change on disk.
//!
//! No egui: the worker calls the app's [`Wake`] when it finds a change, so the app runs a frame
//! that reads it with [`FileWatch::take_changes`].

use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use craft_host::Wake;
use sha2::{Digest as _, Sha256};

use crate::PlatformText;

/// How often an unchanged file is looked at when the system doesn't report its changes: 250 ms.
pub const IDLE: Duration = Duration::from_millis(250);
/// How often an unchanged file is looked at when the system reports its changes (`watch-events`):
/// 2 s, for the network drives that report nothing and the events a full queue drops.
pub const BACKSTOP: Duration = Duration::from_secs(2);
/// How long a changed file must stay the same before it is read: 40 ms (writers pause between
/// chunks). A reported change is also looked at this long after, so a burst of events is one look.
pub const SETTLE: Duration = Duration::from_millis(40);

/// One version of a file, told apart without reading it: its length and modification time, and
/// what the platform adds (Unix: device, inode and change time in seconds and nanoseconds;
/// Windows: creation and last-write times in 100 ns ticks, and identity when a file is opened).
/// The modification time alone is coarse on FAT and some network drives, and a rebuild can keep the length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    extra: [u64; 4],
}

impl FileStamp {
    /// The stamp of a file from its metadata. On Windows, use [`Self::at`] when the file's
    /// identity is needed as well.
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:42 Stamp::of
    pub fn of(meta: &Metadata) -> FileStamp {
        #[cfg(unix)]
        let extra = {
            use std::os::unix::fs::MetadataExt;
            [meta.dev(), meta.ino(), meta.ctime().cast_unsigned(), meta.ctime_nsec().cast_unsigned()]
        };
        #[cfg(windows)]
        let extra = {
            use std::os::windows::fs::MetadataExt;
            [meta.creation_time(), meta.last_write_time(), 0, 0]
        };
        #[cfg(not(any(unix, windows)))]
        let extra = [0; 4];
        FileStamp { len: meta.len(), modified: meta.modified().ok(), extra }
    }

    /// The file at `path` now, following a symlink (Save writes through it); `None` when it is
    /// missing, not a file or its metadata can't be read.
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:72 Stamp::at
    pub fn at(path: &Path) -> Option<FileStamp> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            // A handle for metadata does not require opening the file for reading or writing.
            if let Ok(file) = File::options().access_mode(0).open(path) {
                let meta = file.metadata().ok()?;
                return meta.is_file().then(|| Self::from_open_file(&file, &meta));
            }
        }
        std::fs::metadata(path).ok().filter(Metadata::is_file).map(|m| FileStamp::of(&m))
    }

    fn from_open_file(_file: &File, meta: &Metadata) -> Self {
        let stamp = Self::of(meta);
        #[cfg(windows)]
        if let Ok(info) = winapi_util::file::information(winapi_util::HandleRef::from_file(_file)) {
            let [created, written, ..] = stamp.extra;
            return Self { extra: [created, written, info.volume_serial_number(), info.file_index()], ..stamp };
        }
        stamp
    }

    /// Match a stamp supplied by a caller that may only have Windows metadata. When both
    /// stamps include identity, a different file is a different version even if the times agree.
    fn matches(self, other: Self) -> bool {
        #[cfg(windows)]
        if self.extra.get(2..) == Some(&[0, 0]) || other.extra.get(2..) == Some(&[0, 0]) {
            return self.len == other.len && self.modified == other.modified && self.extra.get(..2) == other.extra.get(..2);
        }
        self == other
    }

    /// The file's length in bytes, or a folder's entry count, when stamped.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the file was empty when stamped.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The modification time; `None` where the file system keeps none.
    pub fn modified(&self) -> Option<SystemTime> {
        self.modified
    }

    /// Only the Unix change time differs from `other`: the metadata may have changed without a
    /// content edit (LaunchServices, Finder tags). [`FileWatch::disk_differs`] then compares the
    /// bytes; the watcher itself reports such a change, and the app compares it with the bytes it
    /// saved. [`FileWatch::check_disk`] compares the bytes after any stamp change.
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:59 metadata_only_candidate
    pub fn metadata_only_change(self, other: FileStamp) -> bool {
        #[cfg(unix)]
        {
            self.len == other.len && self.modified == other.modified && self.extra.get(..2) == other.extra.get(..2)
        }
        #[cfg(not(unix))]
        {
            let _ = other;
            false
        }
    }
}

fn folder_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    let mut entries = std::fs::read_dir(path)
        .ok()?
        .map(|entry| {
            let entry = entry.ok()?;
            Some((entry.file_name(), FileStamp::at(&entry.path())))
        })
        .collect::<Option<Vec<_>>>()?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut hasher);
    Some(FileStamp { len: entries.len() as u64, modified: metadata.modified().ok(), extra: [hasher.finish(), 0, 0, 0] })
}

/// What the watcher reads of a changed file.
#[derive(Clone)]
pub enum ReadPolicy {
    /// Nothing: the change is reported with its stamp and no bytes. For apps that ask before
    /// reloading anything.
    Stamp,
    /// The whole file, into a buffer of exactly its size, once `complete` says the last `tail`
    /// bytes (read first) end a whole file. A file still being written then costs one small
    /// read. PdfCraft: `tail` 1024, `complete` finds `%%EOF`.
    Whole {
        /// How many bytes at the end of the file to read first, for `complete`.
        tail: usize,
        /// Tells whether those last bytes end a whole file.
        complete: Complete,
    },
}

/// The largest file [`ReadPolicy::Whole`] reads (2 GiB, the size of the largest file the PDF and
/// Office formats address with 32-bit offsets). A larger changed file is reported as not ready, so
/// the open version stays and no buffer of the file's logical length is reserved.
#[cfg(not(test))]
pub const MAX_RELOAD_BYTES: usize = 2 << 30;
/// Keep the watchdog limit reachable on a non-sparse filesystem in tests.
#[cfg(test)]
pub const MAX_RELOAD_BYTES: usize = 4 << 20;

/// [`ReadPolicy::Whole`]'s check of a file's last bytes.
pub type Complete = Arc<dyn Fn(&[u8]) -> bool + Send + Sync>;

impl std::fmt::Debug for ReadPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadPolicy::Stamp => f.write_str("Stamp"),
            ReadPolicy::Whole { tail, .. } => f.debug_struct("Whole").field("tail", tail).finish_non_exhaustive(),
        }
    }
}

/// A new version of a watched file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed<K> {
    /// The app's key for the document (its id).
    pub key: K,
    /// The file's path.
    pub path: PathBuf,
    /// The file's stamp now.
    pub stamp: FileStamp,
    /// The bytes with [`ReadPolicy::Whole`]; `None` with [`ReadPolicy::Stamp`].
    pub bytes: Option<Arc<Vec<u8>>>,
    /// Which of the app's readings or writings of the file this was found for. A change found
    /// before the latest one ([`FileWatch::known_now`] bumps it) is older than the document in
    /// memory and [`FileWatch::take_changes`] drops it (storytold/pdfcraft#1802).
    pub epoch: u64,
}

/// What the worker is told about one file: the key, the path, the version the app knows and the
/// epoch.
type WatchEntry<K> = (K, PathBuf, Option<FileStamp>, u64);

/// What the worker hears.
enum Message<K> {
    /// The files to watch from now on.
    Watch(Vec<WatchEntry<K>>),
    /// The system reported a change at these paths (empty when it can't say where: its queue
    /// overflowed, or it failed); `removed`: they were removed.
    #[cfg(all(feature = "watch-events", not(target_arch = "wasm32")))]
    Touched { paths: Vec<PathBuf>, removed: bool },
    /// The app is gone.
    Stop,
}

/// The app's side of the watcher, on the UI thread.
///
/// ```ignore
/// let mut watch = FileWatch::new(Wake::new(move || ctx.request_repaint()))
///     .read(ReadPolicy::Whole { tail: 1024, complete: Arc::new(|tail| tail.windows(5).any(|w| w == b"%%EOF")) });
/// // Each frame: the open documents that have a file (while the preference is on).
/// watch.set(docs.iter().filter_map(|d| Some((d.id, d.path.clone()?))));
/// for change in watch.take_changes() {
///     if doc(change.key).is_dirty() { show(FILE_CHANGED_UNSAVED) } else { reload(change.key, change.bytes) }
/// }
/// // After opening or saving a document:
/// watch.known_now(doc.id, &path);
/// ```
pub struct FileWatch<K> {
    wake: Wake,
    policy: ReadPolicy,
    /// `None` until a file is watched; dropped (with [`Message::Stop`]) to stop the worker.
    inbox: Option<Sender<Message<K>>>,
    found: Arc<Mutex<Vec<Changed<K>>>>,
    /// The version of each document's file the app last read or wrote.
    known: HashMap<K, (PathBuf, FileStamp)>,
    /// How many times the app has read or written each document's file.
    epochs: HashMap<K, u64>,
    /// What the worker was last told, so an unchanged list sends nothing.
    sent: Vec<(K, PathBuf)>,
    /// The version each document came from (its open, reload or last save). Unlike `known`, a
    /// version found on disk and handed to the app is not recorded here, so
    /// [`FileWatch::disk_differs`] still sees that the file is not the one the document came from.
    basis: HashMap<K, (PathBuf, FileStamp)>,
    /// The digest of each `basis` version's bytes, taken on a thread of its own.
    contents: Arc<Contents<K>>,
    /// How many digests were started: one finished for an older version is not recorded.
    notes: u64,
    /// `known` or `epochs` changed since the worker was last told.
    dirty: bool,
    /// Tests: no thread; [`FileWatch::tick`] looks once.
    inline: bool,
    local: Watcher<K>,
}

impl<K: Clone + Eq + Hash + Send + 'static> FileWatch<K> {
    /// A watcher that reports changes by stamp only ([`ReadPolicy::Stamp`]). `wake` runs on the
    /// worker when a change is found, and on the comparing thread when a
    /// [`check_disk`](Self::check_disk) has its answer. No worker starts until the app calls
    /// [`set`](Self::set).
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            policy: ReadPolicy::Stamp,
            inbox: None,
            found: Arc::default(),
            known: HashMap::new(),
            epochs: HashMap::new(),
            sent: Vec::new(),
            basis: HashMap::new(),
            contents: Arc::default(),
            notes: 0,
            dirty: false,
            inline: false,
            local: Watcher::default(),
        }
    }

    /// Sets what the watcher reads of a changed file.
    pub fn read(mut self, policy: ReadPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// No worker thread: each [`tick`](Self::tick) looks at every file once, on the caller's
    /// thread, and digests and comparisons run on the caller's thread too. For tests and wasm
    /// (where nothing is watched: there are no paths). A change is
    /// reported by the second tick that sees the same new version, as the worker reports it after
    /// [`SETTLE`]: one look can't tell a finished write from one in progress, and waiting inside a
    /// tick would block the caller.
    pub fn inline(mut self) -> Self {
        self.inline = true;
        self
    }

    /// The files to watch from now on, each with the app's key. A file watched already keeps its
    /// pending change; one left out stops being watched but keeps its recorded version, so
    /// [`disk_differs`](Self::disk_differs) still answers for it (the app may watch only while a
    /// preference is on). Records go only through [`forget`](Self::forget). Allocates nothing when the list is the
    /// one sent last. Starts the worker on the first file; a worker that couldn't start is tried
    /// again on the next call.
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:343 watch_files, :374 send_to_watcher, :118 Watcher::set
    pub fn set(&mut self, files: impl IntoIterator<Item = (K, PathBuf)>) {
        let files: Vec<(K, PathBuf)> = files.into_iter().collect();
        if !self.dirty && files == self.sent {
            return;
        }
        let list: Vec<WatchEntry<K>> = files
            .iter()
            .map(|(key, path)| {
                let known = self.known.get(key).filter(|(own, _)| own == path).map(|(_, stamp)| *stamp);
                (key.clone(), path.clone(), known, self.epoch_of(key))
            })
            .collect();
        if self.deliver(list) {
            self.sent = files;
            self.dirty = false;
        }
    }

    /// The app just read or wrote `key`'s file at `path`: that version is not a change, and
    /// anything found before it is stale. The digest of its bytes is taken on a thread of its
    /// own (on the caller's with [`inline`](Self::inline)).
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:296 known_now
    pub fn known_now(&mut self, key: K, path: &Path) {
        self.known_as(key, path, FileStamp::at(path));
    }

    /// Records `stamp`, taken before the file was read, as the version `key` came from, and
    /// starts the digest of its bytes. A file that no longer has `stamp` when the digest is taken
    /// gets none, so [`check_disk`](Self::check_disk) counts any change as a difference. Without
    /// `stamp` the digest of the earlier version is dropped, since the document no longer holds
    /// those bytes.
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:301 known_as
    pub fn known_as(&mut self, key: K, path: &Path, stamp: Option<FileStamp>) {
        if let Some(stamp) = stamp {
            self.known.insert(key.clone(), (path.to_path_buf(), stamp));
            self.basis.insert(key.clone(), (path.to_path_buf(), stamp));
            self.take_digest(key.clone(), path, stamp);
        } else {
            self.contents.remove(&key);
        }
        let epoch = self.epochs.entry(key).or_default();
        *epoch = epoch.wrapping_add(1);
        self.dirty = true;
    }

    /// The app just wrote `key`'s file at `path` but may not read it (a write-only grant): records
    /// the version's stamp as [`known_now`](Self::known_now) does, without reading the file for a
    /// digest. The digest of an earlier version is dropped. Without `saved`,
    /// [`check_disk`](Self::check_disk) and [`disk_differs`](Self::disk_differs) then count any
    /// later change of stamp as a difference; with `saved`, each compares the bytes as it does
    /// after [`known_now`](Self::known_now).
    pub fn known_stamp_only(&mut self, key: K, path: &Path) {
        self.known_stamp_only_as(key, path, FileStamp::at(path));
    }

    /// [`known_stamp_only`](Self::known_stamp_only) with `stamp`, taken by the caller (on the
    /// thread that wrote the file), so the file is neither read nor looked up here. Without
    /// `stamp` only the earlier version's digest is dropped.
    pub fn known_stamp_only_as(&mut self, key: K, path: &Path, stamp: Option<FileStamp>) {
        if let Some(stamp) = stamp {
            self.known.insert(key.clone(), (path.to_path_buf(), stamp));
            self.basis.insert(key.clone(), (path.to_path_buf(), stamp));
        }
        self.contents.remove(&key);
        let epoch = self.epochs.entry(key).or_default();
        *epoch = epoch.wrapping_add(1);
        self.dirty = true;
    }

    /// [`known_as`](Self::known_as) with `digest`, the [`content_digest`] of the bytes the app
    /// wrote, so the file is not read for a digest. Another app that rewrites the file before the
    /// app records the version does not leave the version without a digest: after any change of
    /// stamp, [`check_disk`](Self::check_disk) compares the file's bytes with `digest`, and the
    /// same bytes are not a difference. Without `stamp` only the earlier version's digest is
    /// dropped, as with [`known_as`](Self::known_as).
    pub fn known_as_digest(&mut self, key: K, path: &Path, stamp: Option<FileStamp>, digest: [u8; 32]) {
        if let Some(stamp) = stamp {
            self.known.insert(key.clone(), (path.to_path_buf(), stamp));
            self.basis.insert(key.clone(), (path.to_path_buf(), stamp));
            self.notes = self.notes.wrapping_add(1);
            let note = self.notes;
            self.contents.lock().insert(key.clone(), Slot { note, path: path.to_path_buf(), stamp, digest: Digest::Ready(digest) });
            self.contents.settled.notify_all();
        } else {
            self.contents.remove(&key);
        }
        let epoch = self.epochs.entry(key).or_default();
        *epoch = epoch.wrapping_add(1);
        self.dirty = true;
    }

    /// Stops tracking `key` (its document closed). A digest still being taken for it is not
    /// recorded.
    pub fn forget(&mut self, key: &K) {
        self.known.remove(key);
        self.basis.remove(key);
        self.epochs.remove(key);
        self.contents.remove(key);
        self.dirty = true;
    }

    /// Whether the file at `path` is another version than the one `key` came from: something
    /// else wrote it since the document was opened, reloaded or last saved (storytold/pdfcraft#2166,
    /// PhotoCraft `changed_on_disk`). A missing or unreadable file, or a document whose version
    /// was never recorded, is not a difference. When only the change time differs, the file is
    /// compared on the caller's thread with `saved` (the bytes the app last wrote or read) or,
    /// without them, with the digest [`known_now`](Self::known_now) took, if it is ready: equal
    /// bytes are not a difference. [`check_disk`](Self::check_disk) compares after any stamp
    /// change, off the caller's thread.
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:313 disk_differs
    // pc: crates/ui-egui/src/app/files.rs:539 changed_on_disk
    pub fn disk_differs(&self, key: &K, path: &Path, saved: Option<&[u8]>) -> bool {
        let (Some(now), Some((own, basis))) = (FileStamp::at(path), self.basis.get(key)) else { return false };
        if own != path || now.matches(*basis) {
            return false;
        }
        !(now.metadata_only_change(*basis) && same_bytes(&self.contents, key, path, now, saved, None, false))
    }

    /// Starts comparing the file at `path` with the version `key` came from, as
    /// [`disk_differs`](Self::disk_differs) does, except that a file whose stamp changed in any
    /// way (a new change time, or the same bytes put back as a new file) is a difference only when
    /// its bytes differ from `saved` or, without `saved`, from the digest
    /// [`known_now`](Self::known_now) took. The file is read on a thread of its own, which first
    /// waits for a digest still being taken, and calls the watcher's [`Wake`] once it has the
    /// answer. Answered at once when the stamps are equal, the lengths differ, or neither `saved`
    /// nor a digest of `path` is there to compare with.
    pub fn check_disk(&self, key: &K, path: &Path, saved: Option<Arc<Vec<u8>>>) -> DiskCheck {
        let (Some(now), Some((own, basis))) = (FileStamp::at(path), self.basis.get(key)) else { return DiskCheck::answered(false) };
        if own != path || now.matches(*basis) {
            return DiskCheck::answered(false);
        }
        // Without `saved`, the comparison uses the digest of the version recorded now; a newer
        // version recorded while it runs is not that digest.
        let (comparable, note) = match &saved {
            Some(bytes) => (u64::try_from(bytes.len()).is_ok_and(|len| len == now.len()), None),
            None => match self.contents.recorded_version(key, path) {
                Some((len, note)) => (len == now.len(), Some(note)),
                None => (false, None),
            },
        };
        if !comparable {
            return DiskCheck::answered(true);
        }
        let (contents, key, compared) = (Arc::clone(&self.contents), key.clone(), path.to_path_buf());
        let compare = move || !same_bytes(&contents, &key, &compared, now, saved.as_deref().map(Vec::as_slice), note, true);
        if self.inline {
            return DiskCheck::answered(compare());
        }
        let (send, answer) = mpsc::channel();
        let wake = self.wake.clone();
        let work = move || {
            // The app may have stopped waiting (its save was canceled): the answer is dropped.
            if send.send(compare()).is_ok() {
                wake.wake();
            }
        };
        match std::thread::Builder::new().name("craft-file-compare".into()).spawn(work) {
            Ok(_) => DiskCheck(Check::Comparing { answer, path: path.to_path_buf(), stamp: now }),
            // Nothing to compare on: a change of stamp is a difference, as without a digest.
            Err(_) => DiskCheck::answered(true),
        }
    }

    /// [`check_disk`](Self::check_disk) for a file the caller may not read: answered at once,
    /// without opening the file. Any change of the file's stamp since the version `key` came from
    /// is a difference, whatever its length and bytes. A missing file, another file than `key`'s,
    /// or a document whose version was never recorded is not a difference.
    pub fn check_stamp(&self, key: &K, path: &Path) -> DiskCheck {
        let (Some(now), Some((own, basis))) = (FileStamp::at(path), self.basis.get(key)) else { return DiskCheck::answered(false) };
        DiskCheck::answered(own == path && !now.matches(*basis))
    }

    /// The changes found since the last call, oldest first, without the stale ones (another
    /// file than the key's now, an older epoch, or the version the app recorded).
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:401 file_changed (the checks before reloading)
    pub fn take_changes(&mut self) -> Vec<Changed<K>> {
        let found = std::mem::take(&mut *self.found.lock().unwrap_or_else(PoisonError::into_inner));
        let mut changes = Vec::new();
        for change in found {
            let same_file = self.sent.iter().any(|(key, path)| *key == change.key && *path == change.path);
            let current = self.epoch_of(&change.key) == change.epoch;
            let recorded = self.known.get(&change.key).is_some_and(|(path, stamp)| *path == change.path && stamp.matches(change.stamp));
            if !same_file || !current || recorded {
                continue;
            }
            self.known.insert(change.key.clone(), (change.path.clone(), change.stamp));
            changes.push(change);
        }
        changes
    }

    /// With [`inline`](Self::inline): looks at every watched file once. Does nothing otherwise.
    // pdfcraft: crates/ui-egui/src/platform/file_watch.rs:137 Watcher::tick
    pub fn tick(&mut self) {
        if !self.inline {
            return;
        }
        let (found, _) = self.local.tick(&self.policy);
        self.found.lock().unwrap_or_else(PoisonError::into_inner).extend(found);
    }
}

impl<K: Clone + Eq + Hash + Send + 'static> FileWatch<K> {
    fn epoch_of(&self, key: &K) -> u64 {
        self.epochs.get(key).copied().unwrap_or(0)
    }

    /// Waits for the digest of the version `key` came from ([`known_now`](Self::known_now)), as a
    /// comparison started by [`check_disk`](Self::check_disk) does, and returns whether one was
    /// taken: `false` when no version is recorded, or the file changed or couldn't be read while
    /// its digest was being taken. For tests in apps that must know the digest is ready before
    /// they change the file.
    pub fn wait_for_digest(&self, key: &K) -> bool {
        self.basis.get(key).is_some_and(|(path, _)| self.contents.recorded(key, path, None, true).is_some())
    }

    /// Tests: the note of `key`'s recorded version, as [`check_disk`](Self::check_disk) takes it.
    #[cfg(all(test, unix))]
    pub(crate) fn recorded_note(&self, key: &K) -> Option<u64> {
        let (path, _) = self.basis.get(key)?;
        self.contents.recorded_version(key, path).map(|(_, note)| note)
    }

    /// Tests: whether the file at `path` holds the bytes of `key`'s digest `note`, as a
    /// comparison started by [`check_disk`](Self::check_disk) judges it.
    #[cfg(all(test, unix))]
    pub(crate) fn same_bytes_as(&self, key: &K, path: &Path, note: Option<u64>) -> bool {
        FileStamp::at(path).is_some_and(|now| same_bytes(&self.contents, key, path, now, None, note, true))
    }

    /// Records that the digest of `key`'s file at `path`, version `stamp`, is being taken, and
    /// takes it on a thread (on the caller's with [`inline`](Self::inline)).
    fn take_digest(&mut self, key: K, path: &Path, stamp: FileStamp) {
        self.notes = self.notes.wrapping_add(1);
        let note = self.notes;
        self.contents.lock().insert(key.clone(), Slot { note, path: path.to_path_buf(), stamp, digest: Digest::Taking });
        let (contents, path, settled) = (Arc::clone(&self.contents), path.to_path_buf(), key.clone());
        let work = move || {
            // Records the result when the work ends, a panic included, so a check that waits for
            // it always gets an answer.
            let mut done = Settle { contents: &contents, key, note, digest: Digest::Failed };
            if let Some(digest) = digest_file(&path, stamp) {
                done.digest = Digest::Ready(digest);
            }
        };
        if self.inline {
            work();
        } else if std::thread::Builder::new().name("craft-file-digest".into()).spawn(work).is_err() {
            self.contents.settle(&settled, note, Digest::Failed);
        }
    }

    /// Hands `list` to the watcher, starting the worker when needed. `false`: not delivered (the
    /// worker couldn't start or ended); the next [`set`](Self::set) tries again.
    fn deliver(&mut self, list: Vec<WatchEntry<K>>) -> bool {
        if self.inline {
            self.local.set(list);
            return true;
        }
        if self.inbox.is_none() {
            if list.is_empty() {
                return true;
            }
            let (tx, rx) = mpsc::channel();
            let out = Arc::clone(&self.found);
            let (wake, policy, events) = (self.wake.clone(), self.policy.clone(), tx.clone());
            if std::thread::Builder::new().name("craft-file-watch".into()).spawn(move || run(events, &rx, &out, &wake, &policy)).is_err() {
                return false;
            }
            self.inbox = Some(tx);
        }
        let delivered = self.inbox.as_ref().is_some_and(|tx| tx.send(Message::Watch(list)).is_ok());
        if !delivered {
            self.inbox = None;
        }
        delivered
    }
}

impl<K> Drop for FileWatch<K> {
    /// Stops the worker: the system's event source holds a sender too, so the inbox alone
    /// wouldn't close.
    fn drop(&mut self) {
        if let Some(tx) = &self.inbox {
            let _ = tx.send(Message::Stop);
        }
    }
}

/// The watcher's record of one file.
struct Entry<K> {
    key: K,
    path: PathBuf,
    epoch: u64,
    known: Option<FileStamp>,
    /// A changed version seen once, waiting to be seen unchanged again.
    pending: Option<FileStamp>,
}

/// Looks at the watched files: on the worker thread, or on the caller's in tests.
struct Watcher<K> {
    files: Vec<Entry<K>>,
}

impl<K> Default for Watcher<K> {
    fn default() -> Self {
        Self { files: Vec::new() }
    }
}

impl<K: Clone + Eq + Hash> Watcher<K> {
    /// The folders of the watched files, each once.
    fn folders(&self) -> Vec<PathBuf> {
        let mut folders: Vec<PathBuf> = Vec::new();
        for e in &self.files {
            if let Some(folder) = folder_of(&e.path)
                && !folders.contains(&folder)
            {
                folders.push(folder);
            }
        }
        folders
    }

    /// Whether a change the system reported at `paths` may be one of the watched files: a path
    /// with a watched file's name, or a watched file's folder itself (kqueue names only the
    /// folder). No paths: it couldn't say, so yes.
    #[cfg(all(feature = "watch-events", not(target_arch = "wasm32")))]
    fn concerns(&self, paths: &[PathBuf]) -> bool {
        paths.is_empty()
            || paths.iter().any(|p| {
                self.files
                    .iter()
                    .any(|e| (p.file_name().is_some() && p.file_name() == e.path.file_name()) || folder_of(&e.path).as_deref() == Some(p.as_path()))
            })
    }

    /// Watches `list` from now on. A file watched already keeps its pending change; a version
    /// the app knows replaces the watcher's own.
    fn set(&mut self, list: Vec<WatchEntry<K>>) {
        let old = std::mem::take(&mut self.files);
        self.files = list
            .into_iter()
            .map(|(key, path, known, epoch)| {
                let prev = old.iter().find(|e| e.key == key && e.path == path);
                Entry { known: known.or(prev.and_then(|e| e.known)), pending: prev.and_then(|e| e.pending), key, path, epoch }
            })
            .collect();
    }

    /// Looks at every file once: the new versions found, and whether a file is still changing
    /// (look again after [`SETTLE`] rather than [`IDLE`]).
    fn tick(&mut self, policy: &ReadPolicy) -> (Vec<Changed<K>>, bool) {
        let mut found = Vec::new();
        let mut settling = false;
        for e in &mut self.files {
            // Missing (deleted, or being replaced) or unreadable: the document stays as it is.
            let folder = e.path.is_dir();
            let Some(now) = (if folder { folder_stamp(&e.path) } else { FileStamp::at(&e.path) }) else {
                e.pending = None;
                continue;
            };
            let known = *e.known.get_or_insert(now);
            if now.matches(known) {
                e.pending = None;
                continue;
            }
            if e.pending != Some(now) {
                e.pending = Some(now);
                settling = true;
                continue;
            }
            e.pending = None;
            let bytes = match (folder, policy) {
                (true, _) => None,
                (false, ReadPolicy::Stamp) => None,
                (false, ReadPolicy::Whole { tail, complete }) => match read_whole(&e.path, now, *tail, complete) {
                    Version::Ready(bytes) => Some(bytes),
                    // Not a whole file in this version (a build that failed or paused): wait for
                    // the next one.
                    Version::Incomplete => {
                        e.known = Some(now);
                        continue;
                    }
                    // Changed again while being read, or held by its writer: look again soon.
                    Version::Busy => {
                        settling = true;
                        continue;
                    }
                },
            };
            e.known = Some(now);
            found.push(Changed { key: e.key.clone(), path: e.path.clone(), stamp: now, bytes, epoch: e.epoch });
        }
        (found, settling)
    }
}

/// What a changed file turned out to be.
enum Version {
    Ready(Arc<Vec<u8>>),
    Incomplete,
    Busy,
}

/// Reads `path` if it is still the version `stamp` and `complete` accepts its last `tail` bytes
/// (read first). The whole file is then read into a buffer of exactly its size.
fn read_whole(path: &Path, stamp: FileStamp, tail: usize, complete: &Complete) -> Version {
    // Windows refuses to open a file its writer holds exclusively: not ready yet.
    let Ok(mut file) = File::open(path) else { return Version::Busy };
    let Ok(meta) = file.metadata() else { return Version::Busy };
    if !FileStamp::from_open_file(&file, &meta).matches(stamp) {
        return Version::Busy;
    }
    // A file past the ceiling is not read: its logical length (a sparse file costs no disk) must not
    // decide the allocation. The open version stays.
    let Ok(size) = usize::try_from(meta.len()) else { return Version::Incomplete };
    if size > MAX_RELOAD_BYTES {
        return Version::Incomplete;
    }
    let mut end = vec![0u8; size.min(tail)];
    let Ok(back) = i64::try_from(end.len()) else { return Version::Incomplete };
    if file.seek(SeekFrom::End(-back)).is_err() || file.read_exact(&mut end).is_err() {
        return Version::Busy;
    }
    if !complete(&end) {
        return Version::Incomplete;
    }
    let mut bytes = Vec::new();
    // Too big to hold: the open version stays.
    if bytes.try_reserve_exact(size).is_err() {
        return Version::Incomplete;
    }
    // The file may have grown since `meta`. Probe one byte separately so the buffer never grows.
    bytes.resize(size, 0);
    if file.seek(SeekFrom::Start(0)).is_err() || file.read_exact(&mut bytes).is_err() || !matches!(file.read(&mut [0]), Ok(0)) {
        return Version::Busy;
    }
    // Still that version, under that name: a writer may have replaced the file meanwhile.
    if !FileStamp::at(path).is_some_and(|current| current.matches(stamp)) {
        return Version::Busy;
    }
    Version::Ready(Arc::new(bytes))
}

/// [`FileWatch::check_disk`]'s answer: whether the file differs from the version the document
/// came from.
#[derive(Debug)]
#[must_use = "a check of the file on disk needs its answer"]
pub struct DiskCheck(Check);

#[derive(Debug)]
enum Check {
    Answered(bool),
    /// The file at `path`, version `stamp`, is being compared on a thread.
    Comparing {
        answer: Receiver<bool>,
        path: PathBuf,
        stamp: FileStamp,
    },
}

impl DiskCheck {
    /// A check answered without reading the file.
    pub fn answered(differs: bool) -> DiskCheck {
        DiskCheck(Check::Answered(differs))
    }

    /// `Some(true)` when the file differs, `Some(false)` when it doesn't, `None` while the
    /// comparison is still running. A comparison that ended without an answer is a difference,
    /// and so is a file that changed again after the comparison found the same bytes.
    pub fn answer(&mut self) -> Option<bool> {
        let differs = match &self.0 {
            Check::Answered(differs) => return Some(*differs),
            Check::Comparing { answer, path, stamp } => match answer.try_recv() {
                Ok(differs) => differs || !FileStamp::at(path).is_some_and(|current| current.matches(*stamp)),
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => true,
            },
        };
        self.0 = Check::Answered(differs);
        Some(differs)
    }

    /// Waits for the answer (for callers that must finish a save before returning, such as
    /// automation), as [`answer`](Self::answer) gives it.
    pub fn wait(self) -> bool {
        match self.0 {
            Check::Answered(differs) => differs,
            Check::Comparing { answer, path, stamp } => {
                answer.recv().map_or(true, |differs| differs || !FileStamp::at(&path).is_some_and(|current| current.matches(stamp)))
            }
        }
    }
}

/// The SHA-256 digest of `bytes`, as [`FileWatch`] takes it of a file's bytes, for
/// [`FileWatch::known_as_digest`].
pub fn content_digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Where one digest stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Digest {
    Taking,
    Ready([u8; 32]),
    /// The file changed or couldn't be read while it was being taken.
    Failed,
}

/// The digest of the version a document came from.
struct Slot {
    /// Which [`FileWatch::take_digest`] started it.
    note: u64,
    path: PathBuf,
    stamp: FileStamp,
    digest: Digest,
}

/// The digests of each document's version, shared with the threads that take and compare them.
struct Contents<K> {
    slots: Mutex<HashMap<K, Slot>>,
    /// Notified when a digest is recorded or dropped.
    settled: Condvar,
}

impl<K> Default for Contents<K> {
    fn default() -> Self {
        Self { slots: Mutex::new(HashMap::new()), settled: Condvar::new() }
    }
}

impl<K: Eq + Hash> Contents<K> {
    fn lock(&self) -> MutexGuard<'_, HashMap<K, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the result of digest `note`, unless a newer version replaced it or the document
    /// was forgotten.
    fn settle(&self, key: &K, note: u64, digest: Digest) {
        if let Some(slot) = self.lock().get_mut(key).filter(|slot| slot.note == note) {
            slot.digest = digest;
        }
        self.settled.notify_all();
    }

    fn remove(&self, key: &K) {
        self.lock().remove(key);
        self.settled.notify_all();
    }

    /// The length and the note of the version recorded for `key`'s file at `path`, while its
    /// digest is being taken or ready.
    fn recorded_version(&self, key: &K, path: &Path) -> Option<(u64, u64)> {
        self.lock().get(key).filter(|slot| slot.path == path && slot.digest != Digest::Failed).map(|slot| (slot.stamp.len(), slot.note))
    }

    /// The digest recorded for `key`'s file at `path`; with `note`, only the digest that
    /// [`FileWatch::take_digest`] call started. With `wait`, a digest still being taken is waited
    /// for; without, it is `None`.
    fn recorded(&self, key: &K, path: &Path, note: Option<u64>, wait: bool) -> Option<[u8; 32]> {
        let mut slots = self.lock();
        loop {
            match slots.get(key).filter(|slot| slot.path == path && note.is_none_or(|note| slot.note == note))?.digest {
                Digest::Ready(digest) => return Some(digest),
                Digest::Failed => return None,
                Digest::Taking if !wait => return None,
                Digest::Taking => slots = self.settled.wait(slots).unwrap_or_else(PoisonError::into_inner),
            }
        }
    }
}

/// Records a digest's result when dropped.
struct Settle<'a, K: Eq + Hash> {
    contents: &'a Contents<K>,
    key: K,
    note: u64,
    digest: Digest,
}

impl<K: Eq + Hash> Drop for Settle<'_, K> {
    fn drop(&mut self) {
        self.contents.settle(&self.key, self.note, self.digest);
    }
}

/// Whether the file at `path`, version `now`, holds the bytes `key`'s document came from:
/// `saved` when the app holds them, else the bytes of the recorded digest (waited for with
/// `wait`), only digest `note` when given. A replacement while reading, a read failure or no
/// digest is "no".
fn same_bytes<K: Eq + Hash>(
    contents: &Contents<K>,
    key: &K,
    path: &Path,
    now: FileStamp,
    saved: Option<&[u8]>,
    note: Option<u64>,
    wait: bool,
) -> bool {
    if let Some(bytes) = saved {
        return contents_match(path, now, bytes);
    }
    contents.recorded(key, path, note, wait).is_some_and(|digest| digest_file(path, now) == Some(digest))
}

/// The SHA-256 digest of the file at `path`, read while it keeps `stamp`; `None` when its stamp
/// differs before, during or after the read, or it can't be read.
fn digest_file(path: &Path, stamp: FileStamp) -> Option<[u8; 32]> {
    let mut file = File::open(path).ok()?;
    if !file.metadata().is_ok_and(|m| FileStamp::from_open_file(&file, &m).matches(stamp)) {
        return None;
    }
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut read = 0u64;
    loop {
        let n = match file.read(&mut buffer) {
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        if n == 0 {
            break;
        }
        hasher.update(buffer.get(..n)?);
        read = read.saturating_add(u64::try_from(n).ok()?);
        // A file that grows while it is read is not the version; a writer that keeps appending
        // does not hold the read.
        if read > stamp.len() {
            return None;
        }
    }
    let unchanged = read == stamp.len()
        && file.metadata().is_ok_and(|m| FileStamp::from_open_file(&file, &m).matches(stamp))
        && FileStamp::at(path).is_some_and(|current| current.matches(stamp));
    unchanged.then(|| hasher.finalize().into())
}

/// Whether the file at `path` still has `stamp` and holds exactly `expected`. A replacement,
/// changed bytes or any read failure is "no".
fn contents_match(path: &Path, stamp: FileStamp, expected: &[u8]) -> bool {
    let Ok(mut file) = File::open(path) else { return false };
    if !file.metadata().is_ok_and(|m| FileStamp::from_open_file(&file, &m).matches(stamp)) {
        return false;
    }
    let mut buffer = [0u8; 8192];
    for chunk in expected.chunks(buffer.len()) {
        let Some(out) = buffer.get_mut(..chunk.len()) else { return false };
        if file.read_exact(out).is_err() || out != chunk {
            return false;
        }
    }
    let mut extra = [0];
    matches!(file.read(&mut extra), Ok(0))
        && file.metadata().is_ok_and(|m| FileStamp::from_open_file(&file, &m).matches(stamp))
        && FileStamp::at(path).is_some_and(|current| current.matches(stamp))
}

/// The worker thread: watches the newest list the app sent and hands back new versions, waking
/// the app for them. It ends when the app is gone ([`Message::Stop`], or the inbox closed).
fn run<K: Clone + Eq + Hash + Send + 'static>(
    events: Sender<Message<K>>,
    inbox: &mpsc::Receiver<Message<K>>,
    out: &Mutex<Vec<Changed<K>>>,
    wake: &Wake,
    policy: &ReadPolicy,
) {
    let mut watcher = Watcher::default();
    let mut system = events::SystemEvents::new(events);
    // When the files are next looked at; `None`: only when a message comes.
    let mut due: Option<Instant> = None;
    loop {
        let first = match due {
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(at) => inbox.recv_timeout(at.saturating_duration_since(Instant::now())),
        };
        let mut messages = Vec::new();
        match first {
            Ok(message) => messages.push(message),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        messages.extend(inbox.try_iter());
        let mut look = due.is_some_and(|at| at <= Instant::now());
        for message in messages {
            match message {
                Message::Watch(list) => {
                    watcher.set(list);
                    system.follow(&watcher.folders());
                    look = true;
                }
                // A burst of events is one look, SETTLE after the first.
                #[cfg(all(feature = "watch-events", not(target_arch = "wasm32")))]
                Message::Touched { paths, removed } => {
                    // A removed folder's registration ended with it.
                    if removed {
                        system.lost(&paths);
                    }
                    if watcher.concerns(&paths) {
                        let soon = Instant::now() + SETTLE;
                        due = Some(due.map_or(soon, |at| at.min(soon)));
                    }
                }
                Message::Stop => return,
            }
        }
        if watcher.files.is_empty() {
            due = None;
            continue;
        }
        if !look {
            continue;
        }
        let (found, settling) = watcher.tick(policy);
        if !found.is_empty() {
            out.lock().unwrap_or_else(PoisonError::into_inner).extend(found);
            wake.wake();
        }
        // A folder that is gone loses its registration; one that couldn't be watched, or came
        // back, may be watchable now.
        system.follow(&watcher.folders());
        let wait = if settling {
            SETTLE
        } else if system.covers_all() {
            BACKSTOP
        } else {
            IDLE
        };
        due = Some(Instant::now() + wait);
    }
}

/// The folder a file is in: `.` for a bare file name.
fn folder_of(path: &Path) -> Option<PathBuf> {
    path.parent().map(|p| if p.as_os_str().is_empty() { PathBuf::from(".") } else { p.to_path_buf() })
}

#[cfg(all(feature = "watch-events", not(target_arch = "wasm32")))]
mod events {
    //! The system's file-change notifications, through `notify`.

    use std::path::PathBuf;
    use std::sync::mpsc::Sender;

    use notify::{RecommendedWatcher, RecursiveMode, Watcher as _, WatcherKind};

    use super::Message;

    /// The folders the system reports changes in, and those it couldn't watch.
    pub(super) struct SystemEvents {
        /// `None` when the system's watcher couldn't start: every folder is polled.
        watcher: Option<RecommendedWatcher>,
        watched: Vec<PathBuf>,
        failed: Vec<PathBuf>,
    }

    impl SystemEvents {
        /// Reports each change to the worker's inbox as [`Message::Touched`].
        pub(super) fn new<K: Send + 'static>(inbox: Sender<Message<K>>) -> Self {
            let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                // An error or a full queue says nothing of where: look at every file.
                let (paths, removed) = match event {
                    Ok(event) if !event.need_rescan() => (event.paths, event.kind.is_remove()),
                    Ok(_) | Err(_) => (Vec::new(), false),
                };
                let _ = inbox.send(Message::Touched { paths, removed });
            });
            if let Err(e) = &watcher {
                log::warn!("file watch: the system's change notifications are unavailable ({e}); polling instead");
            }
            Self { watcher: watcher.ok(), watched: Vec::new(), failed: Vec::new() }
        }

        /// Watches `folders` from now on (each non-recursively), and no others. A folder that is
        /// gone loses its registration (inotify, kqueue and Windows end it) and is registered again
        /// once it is back.
        pub(super) fn follow(&mut self, folders: &[PathBuf]) {
            let Some(watcher) = &mut self.watcher else { return };
            self.watched.retain(|folder| {
                let keep = folders.contains(folder) && folder.is_dir();
                if !keep {
                    let _ = watcher.unwatch(folder);
                }
                keep
            });
            self.failed.clear();
            for folder in folders {
                if self.watched.contains(folder) {
                    continue;
                }
                match watcher.watch(folder, RecursiveMode::NonRecursive) {
                    Ok(()) => self.watched.push(folder.clone()),
                    Err(_) => self.failed.push(folder.clone()),
                }
            }
        }

        /// The system reported these paths removed: a watched folder among them is no longer
        /// watched, until [`follow`](Self::follow) registers it again.
        pub(super) fn lost(&mut self, paths: &[PathBuf]) {
            self.watched.retain(|folder| !paths.contains(folder));
        }

        /// Whether the system reports changes to the files in every watched folder. kqueue
        /// reports a folder's entries, not its files' contents, so the files are still polled.
        pub(super) fn covers_all(&self) -> bool {
            self.watcher.is_some() && self.failed.is_empty() && RecommendedWatcher::kind() != WatcherKind::Kqueue
        }
    }
}

#[cfg(not(all(feature = "watch-events", not(target_arch = "wasm32"))))]
mod events {
    //! Without `watch-events`: no notifications, every file is polled.

    use std::path::PathBuf;
    use std::sync::mpsc::Sender;

    use super::Message;

    pub(super) struct SystemEvents;

    impl SystemEvents {
        pub(super) fn new<K>(_inbox: Sender<Message<K>>) -> Self {
            Self
        }

        pub(super) fn follow(&mut self, _folders: &[PathBuf]) {}

        pub(super) fn covers_all(&self) -> bool {
            false
        }
    }
}

/// The notice over a document with unsaved changes whose file changed on disk (PdfCraft's
/// notice bar, with Reload and Dismiss).
pub const FILE_CHANGED_UNSAVED: PlatformText = PlatformText {
    id: "watch.changedUnsaved",
    english: "This file changed on disk. Reload shows the new version and drops your unsaved changes; Save replaces it with this version.",
};
/// The status line after a clean document reloaded; `{name}` is its file name.
pub const FILE_RELOADED: PlatformText = PlatformText { id: "watch.reloaded", english: "Reloaded “{name}”: it changed on disk." };
/// Every [`PlatformText`] of this module, for the missing-translation report ([`crate::texts`]).
pub const TEXTS: &[PlatformText] = &[FILE_CHANGED_UNSAVED, FILE_RELOADED];
