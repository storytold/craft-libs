//! Reading the library data of the app that owns it, without ever changing it.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use craft_settings::recovery::backup_path;
use craft_settings::store::{CONFIG_FILE, MAX_CONFIG_BYTES};
use craft_settings::{LoadReport, Location, OpenOptions, Portable, Probe, ReadOnlyReason, Rule, SettingsFiles, SettingsStore, paths};

use crate::{LibraryData, Stamp};

/// The settings id of the app that keeps the library data.
const OWNER_ID: &str = "fontcraft";

/// The library's folder in the owner's.
const FOLDER: &str = "library";

/// The folder the user's library data is in: `library` in the folder that the
/// `FONTCRAFT_CONFIG_DIR` environment variable names, else in the owning app's data folder. `None`
/// when that variable is set but empty (an isolated profile), and where the platform has no data
/// folder (the web). The folder need not exist. Looking for it creates nothing.
///
/// The data of a portable copy of the owning app is beside that copy's executable, which another
/// app can't find; open it with [`LibraryReader::open_at`].
pub fn library_dir() -> Option<PathBuf> {
    // This process' own executable says nothing about the owning app's portable mode.
    library_dir_in(&Probe { exe_dir: None, ..Probe::default() }, paths::data_dir(OWNER_ID))
}

pub(crate) fn library_dir_in(probe: &Probe, data_dir: Option<PathBuf>) -> Option<PathBuf> {
    let resolved = paths::resolve(OWNER_ID, &Portable::DEFAULT, &Location::Auto, probe);
    let owner = match resolved.rule {
        Rule::Isolated(_) | Rule::Memory => None,
        Rule::EnvVar(_) | Rule::Override | Rule::Portable => resolved.dir,
        Rule::Platform | Rule::Fallback => data_dir,
    };
    owner.map(|dir| dir.join(FOLDER))
}

/// A value of the file that could not be read, and was left out.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SkippedValue {
    /// Its key in the file (`tags`).
    pub key: String,
    /// What is wrong with it, for a "show details" line. It can quote the file, so it can hold the
    /// user's folder names: leave it out of a log.
    pub message: String,
}

/// How reading the library data went. Every state but [`LibraryState::Loaded`] and
/// [`LibraryState::Partial`] comes with empty data.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LibraryState {
    /// Everything in the file that this build knows was read. For a blank or damaged file with a good
    /// backup beside it, the file is the backup.
    Loaded,
    /// The file was read except for these values, which are at their defaults: a list with one
    /// damaged entry is empty.
    Partial(Vec<SkippedValue>),
    /// There is no folder to look in: an isolated profile, or a platform without a data folder.
    NoFolder,
    /// There is no file: the user has no font library.
    Missing,
    /// The file isn't valid TOML, and it has no good backup.
    Damaged,
    /// The file is larger than `max` bytes. Its data is ignored.
    TooLarge {
        /// The limit.
        max: u64,
    },
    /// A newer version of the owning app wrote the file.
    Newer {
        /// The file's schema version.
        file: u32,
        /// The newest one this build reads.
        supported: u32,
    },
    /// The file is there but can't be read (no permission, not a file, an unreadable drive), with
    /// the system's reason. [`LibraryReader::refresh`] tries it again each time.
    Unreadable(String),
}

impl LibraryState {
    /// Whether the user should be told that some of their library is not shown. False for
    /// [`LibraryState::Missing`] and [`LibraryState::NoFolder`]: they have none.
    pub fn is_problem(&self) -> bool {
        !matches!(self, Self::Loaded | Self::Missing | Self::NoFolder)
    }
}

/// One version of the user's library data, and how reading it went.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Library {
    /// The data; empty unless `state` is [`LibraryState::Loaded`] or [`LibraryState::Partial`].
    pub data: LibraryData,
    /// Why the data is empty or incomplete.
    pub state: LibraryState,
}

impl Library {
    fn empty(state: LibraryState) -> Self {
        Self { data: LibraryData::default(), state }
    }

    pub(crate) fn from_report(data: LibraryData, report: LoadReport) -> Self {
        let failed = match report.read_only {
            Some(ReadOnlyReason::NewerSchema { file, app }) => Some(LibraryState::Newer { file, supported: app }),
            Some(ReadOnlyReason::Unreadable(e)) if e.kind() == io::ErrorKind::FileTooLarge => Some(LibraryState::TooLarge { max: MAX_CONFIG_BYTES }),
            Some(why) => Some(LibraryState::Unreadable(why.to_string())),
            None if report.damaged.is_some() && report.restored_from.is_none() => Some(LibraryState::Damaged),
            None if report.source == craft_settings::Source::Defaults => Some(LibraryState::Missing),
            None => None,
        };
        if let Some(state) = failed {
            return Self::empty(state);
        }
        if report.section_errors.is_empty() {
            return Self { data, state: LibraryState::Loaded };
        }
        let skipped = report.section_errors.into_iter().map(|e| SkippedValue { key: e.section, message: e.message }).collect();
        Self { data, state: LibraryState::Partial(skipped) }
    }
}

/// What was at the file's path when it was last looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Seen {
    Nothing,
    File(Stamp),
    /// Something that can't be read as a file, and why.
    Unreadable(String),
}

impl Seen {
    fn at(path: &Path) -> Self {
        match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => Self::File(Stamp::of(&meta)),
            // Opening a pipe would wait for its writer.
            Ok(_) => Self::Unreadable(format!("{CONFIG_FILE} is not a file")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::Nothing,
            Err(e) => Self::Unreadable(e.to_string()),
        }
    }
}

/// Records the backup's metadata if the settings loader tries to read it.
struct LibraryFiles {
    files: Arc<dyn SettingsFiles>,
    backup: PathBuf,
    seen_backup: OnceLock<Seen>,
}

impl SettingsFiles for LibraryFiles {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        if path == self.backup.as_path() {
            self.seen_backup.get_or_init(|| Seen::at(path));
        }
        self.files.read_bytes(path)
    }

    fn write(&self, _path: &Path, _text: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn move_aside(&self, _path: &Path) -> io::Result<PathBuf> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn write_backup(&self, _path: &Path, _text: &str) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn check_writable(&self, _dir: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// The user's library data, read again when its file changes.
///
/// It only reads: nothing is written, locked, moved aside or repaired, whatever is wrong with the
/// file, so the app that owns the data can save while this is open.
///
/// ```no_run
/// use craft_font_marks::LibraryReader;
///
/// let mut reader = LibraryReader::open();
/// for collection in &reader.library().data.collections {
///     println!("{}: {} faces", collection.name, collection.members.len());
/// }
/// // Later, when the window gets the focus or every few seconds:
/// if reader.refresh() {
///     // Show `reader.library()` again.
/// }
/// ```
#[derive(Debug)]
pub struct LibraryReader {
    path: Option<PathBuf>,
    seen: Seen,
    seen_backup: Option<Seen>,
    library: Arc<Library>,
    revision: u64,
    reads: u64,
}

impl LibraryReader {
    /// Reads the user's library data in [`library_dir`]. Never fails: [`Library::state`] says what
    /// is wrong.
    pub fn open() -> Self {
        Self::open_in(library_dir())
    }

    /// Reads the library data in the folder `dir` (`config.toml` inside it).
    pub fn open_at(dir: impl Into<PathBuf>) -> Self {
        Self::open_in(Some(dir.into()))
    }

    fn open_in(dir: Option<PathBuf>) -> Self {
        let mut reader = Self {
            path: dir.map(|dir| dir.join(CONFIG_FILE)),
            seen: Seen::Nothing,
            seen_backup: None,
            library: Arc::new(Library::empty(LibraryState::NoFolder)),
            revision: 0,
            reads: 0,
        };
        if let Some(path) = reader.path.clone() {
            reader.seen = Seen::at(&path);
            reader.library = Arc::new(reader.load(&path));
        }
        reader
    }

    /// The `config.toml` it reads; `None` when there is no folder to look in.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The data as of the last [`LibraryReader::refresh`]. Cheap to clone and to hand to another thread.
    pub fn library(&self) -> &Arc<Library> {
        &self.library
    }

    /// Counts the changes [`LibraryReader::refresh`] found, for a cache of what is derived from the data.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// How often the file was opened, for a test or a log that shows an unchanged one isn't.
    pub fn reads(&self) -> u64 {
        self.reads
    }

    /// Looks at the file again and returns true when the library changed. Checks the file's metadata
    /// and also the backup's when the file was blank or damaged. A file that couldn't be opened
    /// ([`LibraryState::Unreadable`]) is tried again on each refresh, even when its metadata is
    /// unchanged. This can read up to 16 MiB per file, so call it from a background thread where
    /// that is too long.
    pub fn refresh(&mut self) -> bool {
        let Some(path) = self.path.clone() else { return false };
        let seen = Seen::at(&path);
        // A file that couldn't be read may be readable now without having changed.
        if seen == self.seen
            && !matches!(self.library.state, LibraryState::Unreadable(_))
            && self.seen_backup.as_ref().is_none_or(|old| Seen::at(&backup_path(&path)) == *old)
        {
            return false;
        }
        // The stamp is from before the read: a file replaced in between is read again next time.
        self.seen = seen;
        let library = self.load(&path);
        if library == *self.library {
            return false;
        }
        self.library = Arc::new(library);
        self.revision += 1;
        true
    }

    /// Reads the file at `path`, which `self.seen` describes.
    fn load(&mut self, path: &Path) -> Library {
        self.seen_backup = None;
        match &self.seen {
            Seen::Nothing => Library::empty(LibraryState::Missing),
            Seen::Unreadable(why) => Library::empty(LibraryState::Unreadable(why.clone())),
            Seen::File(stamp) if stamp.len > MAX_CONFIG_BYTES => Library::empty(LibraryState::TooLarge { max: MAX_CONFIG_BYTES }),
            Seen::File(_) => {
                self.reads += 1;
                let dir = path.parent().unwrap_or(path).to_path_buf();
                // `read` takes the same load path as the owning app's store, and touches nothing on disk.
                let options = OpenOptions::new(Location::Dir(dir));
                let files = Arc::new(LibraryFiles { files: options.files.clone(), backup: backup_path(path), seen_backup: OnceLock::new() });
                let (data, report) = SettingsStore::<LibraryData>::read(&options.files(files.clone()));
                self.seen_backup = files.seen_backup.get().cloned();
                Library::from_report(data, report)
            }
        }
    }
}
