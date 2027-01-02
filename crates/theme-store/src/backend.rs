//! Where the store's files live: the suite folder, the browser's storage, or memory.

use std::{collections::BTreeMap, io, path::PathBuf, sync::Arc, time::Duration};

#[cfg(any(target_arch = "wasm32", test))]
use crate::browser::Browser;
#[cfg(not(target_arch = "wasm32"))]
use crate::disk::Disk;

/// What changes when a file is replaced: length, modification time and, on Unix, the inode
/// (every atomic write is a new file). In memory, a counter bumped on every write; in the browser, a hash of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, craft_ui_macros::PlainData)]
pub struct FileStamp {
    pub(crate) len: u64,
    pub(crate) modified_nanos: Option<u128>,
    pub(crate) identity: u64,
}

impl FileStamp {
    /// The file's length in bytes.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the file is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The stamp of the file at `path` now, as the library's files are stamped: for a theme file outside the library,
    /// whose save checks that no other app replaced it. `None` when it is missing, not a file or can't be read.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn of_file(path: &std::path::Path) -> Option<FileStamp> {
        crate::disk::stamp_at(path)
    }

    /// Web builds read no paths: always `None`.
    #[cfg(target_arch = "wasm32")]
    pub fn of_file(_path: &std::path::Path) -> Option<FileStamp> {
        None
    }
}

/// The kinds of file the suite library keeps, one folder each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FileKind {
    /// Theme files, in `library/`.
    Theme,
    /// Icon pack files, in `icons/`.
    IconPack,
    /// App-icon set files, in `app-icons/`.
    AppIcons,
}

impl FileKind {
    /// What a file of this kind is called in messages.
    pub fn noun(self) -> &'static str {
        match self {
            FileKind::Theme => "theme",
            FileKind::IconPack => "icon pack",
            FileKind::AppIcons => "app-icon set",
        }
    }

    /// The folder its files are in, inside the suite folder.
    pub fn folder(self) -> &'static str {
        match self {
            FileKind::Theme => "library",
            FileKind::IconPack => "icons",
            FileKind::AppIcons => "app-icons",
        }
    }
}

/// A library file of one kind: the name before `.json` and its stamp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryFile {
    /// The file name without `.json`.
    pub stem: String,
    /// The file's stamp when it was listed.
    pub stamp: FileStamp,
}

pub(crate) enum WriteError {
    /// The file changed between the read under the lock and the rename: another writer ignored
    /// the lock (network file systems), or another tab wrote. For a theme, also a file that isn't the expected one.
    Raced,
    Io(io::Error),
}

// Only the disk backend takes a lock; web builds have none.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) enum LockError {
    Busy,
    Io(io::Error),
}

/// Held for the duration of a write; the OS releases the lock when the file closes.
pub(crate) struct Lock {
    #[cfg(not(target_arch = "wasm32"))]
    _file: Option<std::fs::File>,
}

impl Lock {
    fn none() -> Self {
        Lock {
            #[cfg(not(target_arch = "wasm32"))]
            _file: None,
        }
    }
}

pub(crate) enum Backend {
    Memory(Memory),
    #[cfg(any(target_arch = "wasm32", test))]
    Browser(Browser),
    #[cfg(not(target_arch = "wasm32"))]
    Disk(Disk),
}

#[derive(Default)]
pub(crate) struct Memory {
    selection: Option<(Arc<[u8]>, u64)>,
    folders: BTreeMap<FileKind, Folder>,
    serial: u64,
}

/// The files of one kind, by name without `.json`.
#[derive(Default)]
struct Folder {
    files: BTreeMap<String, (Arc<[u8]>, u64)>,
    /// Files a delete in progress has set aside.
    hidden: BTreeMap<String, (Arc<[u8]>, u64)>,
}

impl Memory {
    fn next(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn folder(&mut self, kind: FileKind) -> &mut Folder {
        self.folders.entry(kind).or_default()
    }

    fn file(&self, kind: FileKind, stem: &str) -> Option<&(Arc<[u8]>, u64)> {
        self.folders.get(&kind).and_then(|f| f.files.get(stem))
    }
}

fn capped(bytes: &[u8], cap: usize) -> Vec<u8> {
    bytes.get(..cap.saturating_add(1)).unwrap_or(bytes).to_vec()
}

fn mem_stamp(bytes: &[u8], serial: u64) -> FileStamp {
    FileStamp { len: bytes.len() as u64, modified_nanos: None, identity: serial }
}

impl Backend {
    pub fn dir(&self) -> Option<PathBuf> {
        match self {
            Backend::Memory(_) => None,
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => Some(d.dir.clone()),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(_) => None,
        }
    }

    pub fn lock(&self, timeout: Duration) -> Result<Lock, LockError> {
        match self {
            Backend::Memory(_) => {
                let _ = timeout;
                Ok(Lock::none())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.lock(timeout).map(|f| Lock { _file: Some(f) }),
            #[cfg(any(target_arch = "wasm32", test))]
            // The web has no synchronous lock across tabs: see `browser`.
            Backend::Browser(_) => Ok(Lock::none()),
        }
    }

    /// At most `cap + 1` bytes, so the caller can tell an oversized file.
    pub fn read_selection(&self, cap: usize) -> io::Result<Option<Vec<u8>>> {
        match self {
            Backend::Memory(m) => Ok(m.selection.as_ref().map(|(b, _)| capped(b, cap))),
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.read_capped(&d.selection_path(), cap),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.read_selection(cap),
        }
    }

    pub fn selection_stamp(&self) -> io::Result<Option<FileStamp>> {
        match self {
            Backend::Memory(m) => Ok(m.selection.as_ref().map(|(b, s)| mem_stamp(b, *s))),
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.stamp(&d.selection_path()),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.selection_stamp(),
        }
    }

    pub fn write_selection(&mut self, bytes: &[u8], expected: Option<&[u8]>) -> Result<(), WriteError> {
        match self {
            Backend::Memory(m) => {
                let serial = m.next();
                m.selection = Some((Arc::from(bytes), serial));
                let _ = expected;
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.write_selection(bytes, expected),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.write_selection(bytes, expected),
        }
    }

    /// Renames a damaged `selection.json` to `selection.broken-<unix-ts>.json`.
    pub fn move_aside_selection(&mut self) -> io::Result<Option<PathBuf>> {
        match self {
            Backend::Memory(m) => {
                m.selection = None;
                Ok(None)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.move_aside_selection().map(Some),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.move_aside_selection().map(Some),
        }
    }

    /// Puts back a damaged `selection.json` moved aside by a write that then failed.
    pub fn restore_selection(&mut self, moved: &std::path::Path) -> io::Result<()> {
        match self {
            Backend::Memory(_) => {
                let _ = moved;
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.restore_selection(moved),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.restore_selection(moved),
        }
    }

    pub fn list(&self, kind: FileKind) -> io::Result<Vec<LibraryFile>> {
        match self {
            Backend::Memory(m) => Ok(m
                .folders
                .get(&kind)
                .into_iter()
                .flat_map(|f| &f.files)
                .map(|(stem, (b, s))| LibraryFile { stem: stem.clone(), stamp: mem_stamp(b, *s) })
                .collect()),
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.list(kind),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.list(kind),
        }
    }

    pub fn read_file(&self, kind: FileKind, stem: &str, cap: usize) -> io::Result<Option<Vec<u8>>> {
        match self {
            Backend::Memory(m) => Ok(m.file(kind, stem).map(|(b, _)| capped(b, cap))),
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.read_capped(&d.file_path(kind, stem), cap),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.read_file(kind, stem, cap),
        }
    }

    pub fn file_stamp(&self, kind: FileKind, stem: &str) -> io::Result<Option<FileStamp>> {
        match self {
            Backend::Memory(m) => Ok(m.file(kind, stem).map(|(b, s)| mem_stamp(b, *s))),
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.stamp(&d.file_path(kind, stem)),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.file_stamp(kind, stem),
        }
    }

    /// Fails with `AlreadyExists` rather than replace a file.
    pub fn create_file(&mut self, kind: FileKind, stem: &str, bytes: &[u8]) -> io::Result<()> {
        match self {
            Backend::Memory(m) => {
                if m.file(kind, stem).is_some() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                let serial = m.next();
                m.folder(kind).files.insert(stem.to_owned(), (Arc::from(bytes), serial));
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.create_file(kind, stem, bytes),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.create_file(kind, stem, bytes),
        }
    }

    /// Replaces a file whose stamp is `expected` and returns the new file's stamp;
    /// [`WriteError::Raced`] when the file is missing or has another stamp.
    pub fn replace_file(&mut self, kind: FileKind, stem: &str, bytes: &[u8], expected: FileStamp) -> Result<FileStamp, WriteError> {
        match self {
            Backend::Memory(m) => {
                if m.file(kind, stem).is_none_or(|(b, s)| mem_stamp(b, *s) != expected) {
                    return Err(WriteError::Raced);
                }
                let serial = m.next();
                m.folder(kind).files.insert(stem.to_owned(), (Arc::from(bytes), serial));
                Ok(mem_stamp(bytes, serial))
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.replace_file(kind, stem, bytes, expected),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.replace_file(kind, stem, bytes, expected),
        }
    }

    /// Renames a file to a hidden name that listings skip; `NotFound` when there is none.
    pub fn hide_file(&mut self, kind: FileKind, stem: &str) -> io::Result<()> {
        match self {
            Backend::Memory(m) => {
                let folder = m.folder(kind);
                let entry = folder.files.remove(stem).ok_or(io::ErrorKind::NotFound)?;
                folder.hidden.insert(stem.to_owned(), entry);
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.hide_file(kind, stem),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.hide_file(kind, stem),
        }
    }

    pub fn unhide_file(&mut self, kind: FileKind, stem: &str) -> io::Result<()> {
        match self {
            Backend::Memory(m) => {
                let folder = m.folder(kind);
                let entry = folder.hidden.remove(stem).ok_or(io::ErrorKind::NotFound)?;
                folder.files.insert(stem.to_owned(), entry);
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.unhide_file(kind, stem),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.unhide_file(kind, stem),
        }
    }

    pub fn purge_hidden_file(&mut self, kind: FileKind, stem: &str) -> io::Result<()> {
        match self {
            Backend::Memory(m) => {
                m.folder(kind).hidden.remove(stem);
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.purge_hidden_file(kind, stem),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.purge_hidden_file(kind, stem),
        }
    }

    pub fn remove_file(&mut self, kind: FileKind, stem: &str) -> io::Result<()> {
        match self {
            Backend::Memory(m) => match m.folder(kind).files.remove(stem) {
                Some(_) => Ok(()),
                None => Err(io::ErrorKind::NotFound.into()),
            },
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Disk(d) => d.remove_file(kind, stem),
            #[cfg(any(target_arch = "wasm32", test))]
            Backend::Browser(b) => b.remove_file(kind, stem),
        }
    }
}
