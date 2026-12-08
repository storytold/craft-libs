//! The suite folder on disk. Reads take no lock: every write is an atomic rename, so a reader
//! sees either the old or the new file.

use std::{
    cell::Cell,
    fs::{self, File, OpenOptions, Permissions, TryLockError},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use craft_atomic::{AtomicFs, NewFilePermissions, RenameRetry, WriteOptions, retry_rename};

use crate::backend::LockError;
use crate::backend::{FileKind, FileStamp, LibraryFile, WriteError};

const SELECTION: &str = "selection.json";
const LOCK: &str = "selection.lock";
const LOCK_RETRY: Duration = Duration::from_millis(20);

pub(crate) struct Disk {
    pub dir: PathBuf,
    pub fs: Box<dyn AtomicFs + Send + Sync>,
}

fn private() -> WriteOptions {
    WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private)
}

impl Disk {
    pub fn selection_path(&self) -> PathBuf {
        self.dir.join(SELECTION)
    }

    fn folder(&self, kind: FileKind) -> PathBuf {
        self.dir.join(kind.folder())
    }

    pub fn file_path(&self, kind: FileKind, stem: &str) -> PathBuf {
        self.folder(kind).join(format!("{stem}.json"))
    }

    /// `selection.lock` is never deleted: removing it while another process holds it would let a
    /// third lock a fresh file.
    pub fn lock(&self, timeout: Duration) -> Result<File, LockError> {
        fs::create_dir_all(&self.dir).map_err(LockError::Io)?;
        let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(self.dir.join(LOCK)).map_err(LockError::Io)?;
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if start.elapsed() < timeout => std::thread::sleep(LOCK_RETRY),
                Err(TryLockError::WouldBlock) => return Err(LockError::Busy),
                // No locking here (some network file systems): write anyway; the re-check before
                // the rename still catches a concurrent writer.
                Err(TryLockError::Error(e)) if locking_unsupported(&e) => return Ok(file),
                Err(TryLockError::Error(e)) => return Err(LockError::Io(e)),
            }
        }
    }

    pub fn read_capped(&self, path: &Path, cap: usize) -> io::Result<Option<Vec<u8>>> {
        let file = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let mut bytes = Vec::new();
        file.take((cap as u64).saturating_add(1)).read_to_end(&mut bytes)?;
        Ok(Some(bytes))
    }

    pub fn stamp(&self, path: &Path) -> io::Result<Option<FileStamp>> {
        match fs::metadata(path) {
            Ok(meta) => Ok(Some(stamp_of(&meta))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn write_selection(&self, bytes: &[u8], expected: Option<&[u8]>) -> Result<(), WriteError> {
        let path = self.selection_path();
        self.write_guarded(&path, bytes, Expected::Bytes(expected))
    }

    pub fn replace_file(&self, kind: FileKind, stem: &str, bytes: &[u8], expected: FileStamp) -> Result<FileStamp, WriteError> {
        let path = self.file_path(kind, stem);
        self.write_guarded(&path, bytes, Expected::Stamp(expected))?;
        match self.stamp(&path) {
            Ok(Some(stamp)) => Ok(stamp),
            Ok(None) => Err(WriteError::Io(io::ErrorKind::NotFound.into())),
            Err(e) => Err(WriteError::Io(e)),
        }
    }

    /// Replaces `path` atomically, unless it no longer is what `expected` says just before the
    /// rename.
    fn write_guarded(&self, path: &Path, bytes: &[u8], expected: Expected<'_>) -> Result<(), WriteError> {
        let guard = Guarded { inner: &*self.fs, path, expected, raced: Cell::new(false) };
        match private().atomic_write_custom(&guard, RenameRetry::platform(), path, bytes) {
            Ok(()) => Ok(()),
            // The new file is in place, so the store's stamps and revision follow it.
            Err(e) if craft_atomic::written_but_not_flushed(&e) => Ok(()),
            Err(_) if guard.raced.get() => Err(WriteError::Raced),
            Err(e) => Err(WriteError::Io(e)),
        }
    }

    pub fn move_aside_selection(&self) -> io::Result<PathBuf> {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        for n in 0..1000u32 {
            let name = if n == 0 { format!("selection.broken-{ts}.json") } else { format!("selection.broken-{ts}-{n}.json") };
            let target = self.dir.join(name);
            if !target.exists() {
                retry_rename(RenameRetry::platform(), || self.fs.rename(&self.selection_path(), &target))?;
                return Ok(target);
            }
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many broken copies of selection.json"))
    }

    pub fn list(&self, kind: FileKind) -> io::Result<Vec<LibraryFile>> {
        let entries = match fs::read_dir(self.folder(kind)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            // Hidden names are craft-atomic's staging files and deletes in progress; other extensions aren't library files.
            let Some(stem) = name.to_str().filter(|n| !n.starts_with('.')).and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            // A file removed after the listing is simply not listed.
            if let Ok(meta) = fs::metadata(entry.path())
                && meta.is_file()
            {
                out.push(LibraryFile { stem: stem.to_owned(), stamp: stamp_of(&meta) });
            }
        }
        out.sort_by(|a, b| a.stem.cmp(&b.stem));
        Ok(out)
    }

    pub fn restore_selection(&self, moved: &Path) -> io::Result<()> {
        retry_rename(RenameRetry::platform(), || self.fs.rename(moved, &self.selection_path()))
    }

    /// `<folder>/.<stem>.json.deleting`: hidden, so listings skip it.
    fn hidden_path(&self, kind: FileKind, stem: &str) -> PathBuf {
        self.folder(kind).join(format!(".{stem}.json.deleting"))
    }

    pub fn hide_file(&self, kind: FileKind, stem: &str) -> io::Result<()> {
        retry_rename(RenameRetry::platform(), || self.fs.rename(&self.file_path(kind, stem), &self.hidden_path(kind, stem)))
    }

    pub fn unhide_file(&self, kind: FileKind, stem: &str) -> io::Result<()> {
        retry_rename(RenameRetry::platform(), || self.fs.rename(&self.hidden_path(kind, stem), &self.file_path(kind, stem)))
    }

    pub fn purge_hidden_file(&self, kind: FileKind, stem: &str) -> io::Result<()> {
        self.fs.remove(&self.hidden_path(kind, stem))
    }

    pub fn create_file(&self, kind: FileKind, stem: &str, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(self.folder(kind))?;
        match private().write_new_custom(&*self.fs, &self.file_path(kind, stem), bytes) {
            // The file exists now, so the import goes on as if it had been flushed.
            Err(e) if craft_atomic::written_but_not_flushed(&e) => Ok(()),
            written => written,
        }
    }

    pub fn remove_file(&self, kind: FileKind, stem: &str) -> io::Result<()> {
        self.fs.remove(&self.file_path(kind, stem))
    }
}

/// `try_lock` reports that the file system has no locks (`Unsupported`, or `ENOLCK`).
fn locking_unsupported(e: &io::Error) -> bool {
    #[cfg(target_os = "linux")]
    const ENOLCK: i32 = 37;
    #[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "netbsd", target_os = "openbsd", target_os = "dragonfly"))]
    const ENOLCK: i32 = 77;
    #[cfg(not(any(
        target_os = "linux",
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    )))]
    const ENOLCK: i32 = -1;
    e.kind() == io::ErrorKind::Unsupported || e.raw_os_error() == Some(ENOLCK)
}

/// Library files change only by whole-file writes (an import creates one, a save replaces it, a
/// delete removes it), each a new file, so their stamps are the only change check: a hand edit in
/// place that keeps length and modification time goes unnoticed. `selection.json`, which is
/// replaced on every write, also gets byte comparisons.
/// The stamp of the file at `path`, following a symlink; `None` when it is missing or not a file.
pub(crate) fn stamp_at(path: &Path) -> Option<FileStamp> {
    fs::metadata(path).ok().filter(fs::Metadata::is_file).map(|meta| stamp_of(&meta))
}

fn stamp_of(meta: &fs::Metadata) -> FileStamp {
    let modified_nanos = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos());
    #[cfg(unix)]
    let identity = std::os::unix::fs::MetadataExt::ino(meta);
    #[cfg(not(unix))]
    let identity = 0;
    FileStamp { len: meta.len(), modified_nanos, identity }
}

/// What a guarded write expects to replace.
#[derive(Clone, Copy)]
enum Expected<'a> {
    /// `selection.json`'s bytes as read under the lock; `None` for a missing file.
    Bytes(Option<&'a [u8]>),
    /// A library file's stamp when the caller loaded it.
    Stamp(FileStamp),
}

/// Checks the file once more just before the rename that replaces it. Advisory locks can be
/// unreliable on network file systems; a file that changed under the lock means another writer,
/// and the write is abandoned instead of overwriting its change.
struct Guarded<'a> {
    inner: &'a dyn AtomicFs,
    path: &'a Path,
    expected: Expected<'a>,
    raced: Cell<bool>,
}

impl Guarded<'_> {
    fn unchanged(&self) -> io::Result<bool> {
        match self.expected {
            Expected::Bytes(expected) => {
                let now = match fs::read(self.path) {
                    Ok(bytes) => Some(bytes),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                    Err(e) => return Err(e),
                };
                Ok(now.as_deref() == expected)
            }
            Expected::Stamp(expected) => match fs::metadata(self.path) {
                Ok(meta) => Ok(stamp_of(&meta) == expected),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(e) => Err(e),
            },
        }
    }
}

impl AtomicFs for Guarded<'_> {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        self.inner.create_new(path, permissions)
    }

    fn sync(&self, file: &File) -> io::Result<()> {
        self.inner.sync(file)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if !self.unchanged()? {
            self.raced.set(true);
            return Err(io::Error::other(format!("{} changed while it was being written", self.path.display())));
        }
        self.inner.rename(from, to)
    }

    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.inner.hard_link(from, to)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        self.inner.remove(path)
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        self.inner.sync_dir(dir)
    }

    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        self.inner.set_group(file, gid)
    }

    fn set_permissions(&self, file: &File, perms: Permissions) -> io::Result<()> {
        self.inner.set_permissions(file, perms)
    }
}
