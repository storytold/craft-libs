//! [`Files`]: the file service of a [`Host`](crate::Host). Features pick, read and write files
//! through it; craft-dialogs implements it over the native panels, apps on wasm over the browser.
//!
//! Pickers never block the frame: [`Files::pick`] returns a [`PickId`] at once and the answer
//! arrives on a later pass through [`Files::take_answer`]. One picker shows at a time; later
//! requests wait in order. A request starts in its own [`PickRequest::directory`] when it names
//! one; otherwise the service starts it in the last folder it remembers for the
//! [`PickRequest::purpose`]. It applies the extension policy to a saved name before the app sees it,
//! and a Save answer ([`Picked::Saved`]) reports the file type picked in the panel.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What a picker asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PickKind {
    /// One existing file.
    Open,
    /// Several existing files.
    OpenMany,
    /// A folder.
    Folder,
    /// A new or existing file to write.
    Save,
}

/// One entry of a picker's type list: a display name and its extensions, lowercase, without
/// the dot (`("JPEG", ["jpg", "jpeg"])`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    /// The name the picker shows.
    pub name: String,
    /// The extensions, lowercase, without the dot.
    pub extensions: Vec<String>,
}

impl FileFilter {
    /// A filter named `name`. Each extension loses a leading dot and is lowercased.
    pub fn new(name: impl Into<String>, extensions: &[&str]) -> Self {
        Self { name: name.into(), extensions: extensions.iter().map(|e| e.trim_start_matches('.').to_ascii_lowercase()).collect() }
    }
}

/// A button of the app's own that a picker offers beside its OK and Cancel (a Save As that hands over to Save a
/// Copy). A press ends the pick: it answers [`Picked::Cancelled`], and [`Files::take_action`] tells which button and
/// what the picker held.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PickAction {
    /// The button's label, in the app's language.
    pub label: String,
    /// What the button's tooltip says, in the app's language.
    pub tooltip: Option<String>,
}

impl PickAction {
    /// A button labelled `label`, with no tooltip.
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), tooltip: None }
    }

    /// Sets the tooltip.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }
}

/// The press of one of a request's [`PickAction`]s, read with [`Files::take_action`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PickedAction {
    /// The index of the button in the request's [`actions`](PickRequest::actions).
    pub index: usize,
    /// The name a Save picker held, as typed; empty for other picks.
    pub file_name: String,
    /// The index in the request's `filters` of the type the picker held (the only filter when there is one, shown or
    /// not); `None` for "All files" or a request without filters.
    pub file_type: Option<usize>,
}

impl PickedAction {
    /// The press of button `index` while the picker held `file_name` and the type `file_type`.
    pub fn new(index: usize, file_name: impl Into<String>, file_type: Option<usize>) -> Self {
        Self { index, file_name: file_name.into(), file_type }
    }
}

/// One picker request. Built with the builder methods and handed to [`Files::pick`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickRequest {
    /// What to pick.
    pub kind: PickKind,
    /// Groups requests that share a remembered folder (`"document"`, `"export"`, `"swatches"`).
    /// The picker opens in the folder the last answered request of this purpose chose, unless the
    /// request names a [`directory`](PickRequest::directory).
    pub purpose: String,
    /// The picker's title, when the platform shows one.
    pub title: Option<String>,
    /// The file types to offer.
    pub filters: Vec<FileFilter>,
    /// Starting folder. It wins over the purpose's remembered folder; a request without one
    /// starts in the remembered folder.
    pub directory: Option<PathBuf>,
    /// Starting folder while the purpose has no remembered folder yet (an export that starts
    /// beside the document the first time, then where the last export went).
    pub default_directory: Option<PathBuf>,
    /// Suggested name for [`PickKind::Save`].
    pub file_name: Option<String>,
    /// The extension a Save answer gets when the user typed none (`"png"`), lowercase.
    pub suggested_extension: Option<String>,
    /// Forces the in-app chooser for this request.
    pub fallback: bool,
    /// The save makes the document a new file on the host page; other services ignore it.
    pub save_as: bool,
    /// The browser answers in [`Files::take_handles`] with files it holds and has not read; native services ignore it.
    pub by_reference: bool,
    /// The app's own buttons beside OK and Cancel. The system's file dialogs cannot show them, so a service with an
    /// in-app chooser shows a request that has any there; a service without one ignores them. The chooser reaches only
    /// the folders the process can read and write, so in a sandbox it offers fewer places than the system's dialog.
    pub actions: Vec<PickAction>,
    /// A note the picker shows to the user, in the app's language (where the other file types are). Like
    /// [`actions`](PickRequest::actions), it makes a service with an in-app chooser show the request there.
    pub info: Option<String>,
}

/// A file the browser holds (picked by reference or dropped): its name and size, with no bytes read. `key` indexes the
/// page table of craft-platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHandle {
    /// The file's name.
    pub name: String,
    /// The file's size in bytes.
    pub size: u64,
    /// The index into the platform page table.
    pub key: u64,
}

impl PickRequest {
    /// A request of `kind` for `purpose`, with no title, filters, folder or name.
    pub fn new(kind: PickKind, purpose: impl Into<String>) -> Self {
        Self {
            kind,
            purpose: purpose.into(),
            title: None,
            filters: Vec::new(),
            directory: None,
            default_directory: None,
            file_name: None,
            suggested_extension: None,
            fallback: false,
            save_as: false,
            by_reference: false,
            actions: Vec::new(),
            info: None,
        }
    }

    /// A request to choose one existing file.
    pub fn open(purpose: impl Into<String>) -> Self {
        Self::new(PickKind::Open, purpose)
    }

    /// A request to choose one or more existing files.
    pub fn open_many(purpose: impl Into<String>) -> Self {
        Self::new(PickKind::OpenMany, purpose)
    }

    /// A request to choose a folder.
    pub fn folder(purpose: impl Into<String>) -> Self {
        Self::new(PickKind::Folder, purpose)
    }

    /// A request to choose where to write a file.
    pub fn save(purpose: impl Into<String>) -> Self {
        Self::new(PickKind::Save, purpose)
    }

    /// Sets the picker's title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Adds a file type; see [`FileFilter::new`].
    pub fn filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters.push(FileFilter::new(name, extensions));
        self
    }

    /// Sets the folder to start in, instead of the purpose's remembered folder.
    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    /// Sets the folder to start in while the purpose has no remembered folder.
    pub fn default_directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.default_directory = Some(directory.into());
        self
    }

    /// Sets the name a Save picker suggests.
    pub fn file_name(mut self, file_name: impl Into<String>) -> Self {
        self.file_name = Some(file_name.into());
        self
    }

    /// Sets the extension a Save answer gets when the user typed none; a leading dot is dropped
    /// and the text is lowercased.
    pub fn suggested_extension(mut self, extension: impl Into<String>) -> Self {
        self.suggested_extension = Some(extension.into().trim_start_matches('.').to_ascii_lowercase());
        self
    }

    /// Forces the in-app chooser for this request instead of the system's file dialog.
    pub fn fallback(mut self, on: bool) -> Self {
        self.fallback = on;
        self
    }

    /// Makes the save a new file on the host page: a Save As, or a Save under a name the page
    /// never sent. Services without a host page ignore it.
    pub fn save_as(mut self, on: bool) -> Self {
        self.save_as = on;
        self
    }

    /// Asks the browser for handles ([`Files::take_handles`]) instead of file contents; native services ignore it.
    pub fn by_reference(mut self) -> Self {
        self.by_reference = true;
        self
    }

    /// Adds one of the app's own buttons; see [`PickRequest::actions`].
    pub fn action(mut self, action: PickAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Sets the note the picker shows; see [`PickRequest::info`].
    pub fn info(mut self, info: impl Into<String>) -> Self {
        self.info = Some(info.into());
        self
    }

    /// Whether a service with an in-app chooser shows this request there instead of the system's file dialog: it
    /// asks for the chooser, or carries buttons or a note with text the system's dialogs cannot show.
    pub fn wants_chooser(&self) -> bool {
        self.fallback || !self.actions.is_empty() || self.info.as_deref().is_some_and(|info| !info.trim().is_empty())
    }
}

/// The ticket of a pending pick; the answer carries it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PickId(pub u64);

/// What the user chose. On wasm a chosen file has no path the app could reopen, so an Open
/// answer carries the bytes too and the path is the browser's file name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    /// The user cancelled.
    Cancelled,
    /// One or more existing paths, the answer of an Open or Folder pick.
    Paths(Vec<PathBuf>),
    /// Every [`PickKind::Save`] answer: the extension policy has been applied, and the service has
    /// already asked about replacing an existing file the OS panel did not check. `file_type` is the index into the request's `filters` of the
    /// type picked in the panel, when the panel reports one.
    Saved {
        /// The path chosen.
        path: PathBuf,
        /// The index of the picked type in the request's `filters`.
        file_type: Option<usize>,
    },
    /// Files read by the browser (wasm): name and contents. In a pick of several files, one that was too large or
    /// could not be read has empty contents.
    Contents(Vec<(String, Vec<u8>)>),
    /// No picker could be shown (no desktop portal or `zenity` on Linux, no window to attach to);
    /// the text is the technical cause, not a sentence for the user. A feature without a status
    /// line to report on treats it as nothing chosen.
    Unavailable(String),
    /// A chosen file could not be read or written; the message explains why.
    Failed(String),
    /// A save the browser handed to the user as a download, under this file name. The page holds no
    /// file of the document, so it names nothing the app could reopen.
    Downloaded(String),
}

impl Picked {
    /// The first chosen path; on wasm the first file's name. `None` when cancelled or unavailable.
    pub fn first_path(&self) -> Option<PathBuf> {
        match self {
            Picked::Paths(paths) => paths.first().cloned(),
            Picked::Saved { path, .. } => Some(path.clone()),
            Picked::Contents(files) => files.first().map(|(name, _)| PathBuf::from(name)),
            Picked::Cancelled | Picked::Unavailable(_) | Picked::Failed(_) | Picked::Downloaded(_) => None,
        }
    }

    /// Whether the document is now the file a finished save made. A save answers
    /// [`Picked::Saved`] with the file it made: the path a native service wrote, or the name
    /// under which a hosted browser page now holds the document. A browser download answers
    /// [`Picked::Downloaded`], which names a file the page does not hold, so this is false for it.
    /// The app sets its session path only when this is true.
    pub fn records_file(&self) -> bool {
        matches!(self, Picked::Saved { .. })
    }

    /// Every chosen path; on wasm the files' names. Empty when cancelled or unavailable.
    pub fn paths(&self) -> Vec<PathBuf> {
        match self {
            Picked::Paths(paths) => paths.clone(),
            Picked::Saved { path, .. } => vec![path.clone()],
            Picked::Contents(files) => files.iter().map(|(name, _)| PathBuf::from(name)).collect(),
            Picked::Cancelled | Picked::Unavailable(_) | Picked::Failed(_) | Picked::Downloaded(_) => Vec::new(),
        }
    }
}

/// A pick that is on screen or waiting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPick {
    /// The request.
    pub request: PickRequest,
    /// Whether the panel is attached to the app window (macOS Save), so the window must not close.
    pub sheet: bool,
}

/// One answered pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickAnswer {
    /// The ticket of the pick.
    pub id: PickId,
    /// The request that was answered.
    pub request: PickRequest,
    /// What the user chose.
    pub picked: Picked,
}

/// Why a file is written: a Save to the document's own place, a Save As to a new one, or a copy
/// elsewhere. A service that hands the bytes to an embedding page passes it on, so the page can
/// tell them apart: after a Save As the document is the new file, after a Copy it keeps its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteIntent {
    /// Save to the place the document already has.
    Save,
    /// Save to a new place; the document is that file from now on.
    SaveAs,
    /// Write a copy elsewhere; the document keeps its own place.
    Copy,
}

/// Why a read or write failed. The message reads the same in every app (F15.06).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileError {
    /// The path does not exist. A conversion from `std::io::Error` leaves the path empty.
    NotFound(PathBuf),
    /// The path exists but the process may not use it. A conversion from `std::io::Error`
    /// leaves the path empty.
    PermissionDenied(PathBuf),
    /// The service cannot do this on the platform (write a path on wasm).
    Unsupported,
    /// Any other failure, with the system's message.
    Other(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileError::NotFound(p) => write!(f, "“{}” was not found", p.display()),
            FileError::PermissionDenied(p) => write!(f, "“{}” cannot be accessed", p.display()),
            FileError::Unsupported => f.write_str("not available on this platform"),
            FileError::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for FileError {}

impl From<std::io::Error> for FileError {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::NotFound => FileError::NotFound(PathBuf::new()),
            std::io::ErrorKind::PermissionDenied => FileError::PermissionDenied(PathBuf::new()),
            _ => FileError::Other(e.to_string()),
        }
    }
}

/// The file service. Pickers are queued and answered later; reads and writes are synchronous
/// (features run large ones through [`Jobs`](crate::Jobs)).
pub trait Files: Send + Sync {
    /// Queues a picker; the answer comes back from [`take_answer`](Files::take_answer) on a
    /// later pass. The ticket lets a feature match the answer to what it asked.
    fn pick(&self, request: PickRequest) -> PickId;
    /// Queues a pick with a per-file byte limit for a browser picker that reads selected files.
    /// Native paths and browser picks by reference carry no file contents.
    ///
    /// A browser service takes the chosen files in order, up to the number it allows in one pick. When it takes one
    /// file and that file is over the limit, the answer is [`Picked::Failed`] with a message that names the file and
    /// the limit. When it takes several, the answer is [`Picked::Contents`] with each of them in order, and a file
    /// over the limit has empty contents there. A file that is itself empty, one the browser could not read, and one
    /// the service did not read because too many bytes were waiting to be taken look the same.
    fn pick_with_read_limit(&self, request: PickRequest, _limit: usize) -> PickId {
        self.pick(request)
    }
    /// The answer of ticket `id`, once it has come; it is removed. Other tickets' answers stay
    /// where they are, so a feature that never asks for its answer blocks no other feature.
    fn take_answer(&self, id: PickId) -> Option<Picked>;
    /// [`take_answer`](Files::take_answer), and whether nobody was asked about replacing a file at the path of a
    /// [`Picked::Saved`] answer whose file the app writes. Mostly no file was there, but a service that never asks
    /// answers `true` also for a path where it found one. An app creates such a file without replacing one or following
    /// a link (`craft_atomic::WriteOptions::write_new_no_follow`), and asks when that fails with `AlreadyExists`.
    /// A service that cannot tell keeps the default, which answers `false`.
    fn take_answer_unasked(&self, id: PickId) -> Option<(Picked, bool)> {
        self.take_answer(id).map(|picked| (picked, false))
    }
    /// The files a [`by_reference`](PickRequest::by_reference) pick of ticket `id` chose, held by the browser and not
    /// read, once they have come; they are removed. Such a pick that chose files answers here and never in
    /// [`take_answer`](Files::take_answer); one that chose nothing, or failed, answers there as any pick does. A
    /// service that never answers by reference keeps the default, `None`.
    fn take_handles(&self, id: PickId) -> Option<Vec<FileHandle>> {
        let _ = id;
        None
    }
    /// Drops ticket `id`: its answer, if it has come, and the answer that has yet to come. An
    /// owner that closes with a pick outstanding calls it.
    fn forget(&self, id: PickId);
    /// The oldest pick not yet answered (the one on screen), including one waiting on the service's
    /// Replace question; `None` when none.
    fn pending_pick(&self) -> Option<PendingPick>;
    /// Returns whether the path is a regular file and its byte length before reading.
    /// Native metadata failures are preserved; browser file systems report unsupported.
    fn read_metadata(&self, path: &Path) -> Result<(bool, u64), FileError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::fs::metadata(path).map(|metadata| (metadata.is_file(), metadata.len())).map_err(|error| with_path(error, path))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            Err(FileError::Unsupported)
        }
    }

    /// Reads the whole file at `path`.
    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError>;
    /// Writes atomically where the platform allows (temp file and rename). `Ok(true)` when a host page took the bytes
    /// (a browser embedded in a page), `Ok(false)` when they were written here.
    fn write(&self, path: &Path, bytes: &[u8], intent: WriteIntent) -> Result<bool, FileError>;
    /// Whether something already exists at `path`. `false` when the service has no file system to
    /// check (a browser).
    fn exists(&self, path: &Path) -> bool {
        let _ = path;
        false
    }
    /// The folder the last answered pick of `purpose` chose.
    fn last_folder(&self, purpose: &str) -> Option<PathBuf>;
    /// Queues a save of `bytes` as ticket `request`'s answer, taken with
    /// [`take_answer`](Files::take_answer): the desktop service asks for the path, then writes
    /// atomically; the browser service opens the save picker or makes one download. Counted in
    /// [`pending_pick`](Files::pending_pick).
    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId;
    /// Whether a pick can answer paths that [`read`](Files::read) opens again.
    fn can_pick(&self) -> bool;
    /// Whether [`save`](Files::save) hands the bytes to the browser instead of writing a path.
    fn browser_saves(&self) -> bool;
    /// Whether [`save`](Files::save) and [`write`](Files::write) hand the bytes to a page that hosts the app and keeps
    /// its file. [`browser_saves`](Files::browser_saves) keeps its own meaning: the browser takes the save, not a page.
    fn saves_to_page(&self) -> bool {
        false
    }
    /// Answers the next pick, or the oldest pick still open, with `picked` instead of showing a
    /// picker; the answer arrives through [`take_answer`](Files::take_answer) on a later pass.
    fn answer_next(&self, picked: Picked) -> Result<(), FileError> {
        let _ = picked;
        Err(FileError::Unsupported)
    }
    /// Which of pick `id`'s [`PickAction`]s ended it, once, after [`take_answer`](Files::take_answer) answered
    /// [`Picked::Cancelled`]; `None` for a pick no action ended, and from a service that shows no actions. The service
    /// keeps an unread press until this or [`forget`](Files::forget) takes it, so an app that sets actions calls one of
    /// them for every such pick.
    fn take_action(&self, id: PickId) -> Option<PickedAction> {
        let _ = id;
        None
    }
}

/// No pickers (every pick answers `Cancelled`); reads and writes go to the file system. The
/// default on native when the app installs no service; tests use it too.
#[derive(Default)]
pub struct NoPickFiles {
    next: Mutex<u64>,
    answered: Mutex<Vec<PickAnswer>>,
}

impl Files for NoPickFiles {
    fn pick(&self, request: PickRequest) -> PickId {
        let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
        *next += 1;
        let id = PickId(*next);
        self.answered.lock().unwrap_or_else(|e| e.into_inner()).push(PickAnswer { id, request, picked: Picked::Cancelled });
        id
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        let mut answered = self.answered.lock().unwrap_or_else(|e| e.into_inner());
        let at = answered.iter().position(|a| a.id == id)?;
        Some(answered.remove(at).picked)
    }

    fn forget(&self, id: PickId) {
        self.answered.lock().unwrap_or_else(|e| e.into_inner()).retain(|a| a.id != id);
    }

    fn pending_pick(&self) -> Option<PendingPick> {
        None
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        std::fs::read(path).map_err(|e| with_path(e, path))
    }

    #[cfg(target_arch = "wasm32")]
    fn read(&self, _path: &Path) -> Result<Vec<u8>, FileError> {
        Err(FileError::Unsupported)
    }

    // No page to hand the bytes to: every intent writes the path, and no page took them.
    #[cfg(not(target_arch = "wasm32"))]
    fn write(&self, path: &Path, bytes: &[u8], _intent: WriteIntent) -> Result<bool, FileError> {
        let tmp = path.with_extension(format!("{}.tmp", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
        std::fs::write(&tmp, bytes).map_err(|e| with_path(e, path))?;
        std::fs::rename(&tmp, path).map_err(|e| with_path(e, path))?;
        Ok(false)
    }

    #[cfg(target_arch = "wasm32")]
    fn write(&self, _path: &Path, _bytes: &[u8], _intent: WriteIntent) -> Result<bool, FileError> {
        Err(FileError::Unsupported)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    #[cfg(target_arch = "wasm32")]
    fn exists(&self, _path: &Path) -> bool {
        false
    }

    fn last_folder(&self, _purpose: &str) -> Option<PathBuf> {
        None
    }

    /// Answers `Cancelled` like [`pick`](Files::pick); nothing is written.
    fn save(&self, request: PickRequest, _bytes: Vec<u8>) -> PickId {
        self.pick(request)
    }

    fn can_pick(&self) -> bool {
        false
    }

    fn browser_saves(&self) -> bool {
        false
    }
}

/// A file service that answers from a script, for tests of the features that ask for files. It
/// records every [`PickRequest`], keeps files in memory, and answers each pick in order from the
/// answers the test queued: the first queued answer goes to the first pick, and a pick with
/// nothing queued is `Cancelled`. A [`save`](Files::save) is a pick whose bytes go to the chosen
/// path in memory when it is answered with `Saved`.
///
/// A test that expects no picker asserts [`requests`](ScriptedFiles::requests) is empty. Every
/// method takes `&self`, so a test keeps its own `Arc<ScriptedFiles>` and hands a clone to the
/// Host as the `Arc<dyn Files>`.
#[derive(Default)]
pub struct ScriptedFiles {
    state: Mutex<ScriptState>,
}

#[derive(Default)]
struct ScriptState {
    next: u64,
    asked: Vec<PickRequest>,
    /// Answers for the picks to come, first pick first.
    queued: VecDeque<Picked>,
    /// Picks stay open until the test answers them.
    held: bool,
    /// A Save is answered with the suggested name in the suggested folder.
    save_suggested: bool,
    /// Save answers whose file the app writes are ones nobody was asked about ([`Files::take_answer_unasked`]).
    unasked: bool,
    /// The picks in `answered` that nobody was asked about.
    unasked_answers: HashSet<PickId>,
    /// Picks report `sheet: true` in [`PendingPick`].
    sheets: bool,
    /// Picks the test has not answered yet, oldest first.
    open: Vec<(PickId, PickRequest)>,
    answered: Vec<PickAnswer>,
    files: HashMap<PathBuf, Vec<u8>>,
    /// Paths a write to is refused ([`ScriptedFiles::failing_writes`]).
    refused: HashSet<PathBuf>,
    /// The path of every write that took, in order ([`ScriptedFiles::written`]).
    written: Vec<PathBuf>,
    /// The bytes of the saves not answered yet, written to the chosen path with the answer.
    saves: HashMap<PickId, Vec<u8>>,
    /// Stands in for a browser host.
    browser: bool,
    /// Stands in for a page that hosts the app ([`ScriptedFiles::hosted`]).
    hosted: bool,
    /// Picks answered by reference ([`ScriptedFiles::answer_handles`]), for [`Files::take_handles`].
    handles: HashMap<PickId, Vec<FileHandle>>,
    /// Picks ended by an action press ([`ScriptedFiles::press_action`]), for [`Files::take_action`].
    actions: HashMap<PickId, PickedAction>,
}

impl ScriptState {
    /// Keeps `bytes` at `path` and lists the write, unless `path` refuses writes.
    fn store(&mut self, path: &Path, bytes: impl Into<Vec<u8>>) -> Result<(), FileError> {
        if self.refused.contains(path) {
            return Err(FileError::PermissionDenied(path.to_owned()));
        }
        self.files.insert(path.to_owned(), bytes.into());
        self.written.push(path.to_owned());
        Ok(())
    }

    /// Files `picked` as ticket `id`'s answer; a save's bytes go to the path it chose, which counts as a write. A save
    /// to a path that refuses writes answers `Failed`.
    fn settle(&mut self, id: PickId, request: PickRequest, picked: Picked) {
        let bytes = self.saves.remove(&id);
        let app_writes = bytes.is_none();
        let stored = match (bytes, &picked) {
            (Some(bytes), Picked::Saved { path, .. }) => self.store(path, bytes),
            _ => Ok(()),
        };
        let picked = stored.map_or_else(|e| Picked::Failed(e.to_string()), |()| picked);
        let picked = match picked {
            Picked::Saved { path, .. } if request.kind != PickKind::Save => Picked::Paths(vec![path]),
            picked => picked,
        };
        if self.unasked && app_writes && matches!(picked, Picked::Saved { .. }) {
            self.unasked_answers.insert(id);
        }
        self.answered.push(PickAnswer { id, request, picked });
    }
}

impl ScriptedFiles {
    /// A service with nothing queued: every pick is `Cancelled`.
    pub fn new() -> Self {
        Self::default()
    }

    /// A service that answers the picks with `answers`, in order.
    pub fn answering(answers: impl IntoIterator<Item = Picked>) -> Self {
        let files = Self::default();
        files.state().queued.extend(answers);
        files
    }

    /// A service whose picks stay open until the test answers them with
    /// [`answer`](ScriptedFiles::answer), [`answer_to`](ScriptedFiles::answer_to) or
    /// [`Files::answer_next`]: the state of a user who has the dialog on screen. A pick that finds
    /// an answer queued takes it at once.
    pub fn held() -> Self {
        let files = Self::default();
        files.state().held = true;
        files
    }

    /// Answers every Save with the suggested name in the suggested folder; other picks follow the
    /// queue as before.
    pub fn saving_suggested(self) -> Self {
        self.state().save_suggested = true;
        self
    }

    /// The Save panels find no file at the names they answer: [`Files::take_answer_unasked`] gives `true` with each
    /// [`Picked::Saved`] answer of a pick, whose file the app writes. [`Files::save`] writes its own file and keeps
    /// `false`.
    pub fn saving_unasked(self) -> Self {
        self.state().unasked = true;
        self
    }

    /// Scripted picks report `sheet: on`.
    pub fn sheets(self, on: bool) -> Self {
        self.state().sheets = on;
        self
    }

    /// A service that stands in for a browser host: [`Files::can_pick`] answers false and
    /// [`Files::browser_saves`] true.
    pub fn in_browser(self) -> Self {
        self.state().browser = true;
        self
    }

    /// A service that stands in for a page that hosts the app and keeps its file: [`Files::saves_to_page`] answers true.
    /// Combines with [`in_browser`](ScriptedFiles::in_browser) and [`saving_suggested`](ScriptedFiles::saving_suggested).
    pub fn hosted(self) -> Self {
        self.state().hosted = true;
        self
    }

    /// Puts a file in memory, for [`Files::read`].
    pub fn with_file(self, path: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) -> Self {
        self.state().files.insert(path.into(), bytes.into());
        self
    }

    /// Refuses every write to `path`: [`Files::write`] returns [`FileError::PermissionDenied`] for it, a
    /// [`save`](Files::save) that chooses it answers [`Picked::Failed`] with that error's message, and the path keeps
    /// the bytes it had. Other paths write as before.
    #[must_use]
    pub fn failing_writes(self, path: impl Into<PathBuf>) -> Self {
        self.state().refused.insert(path.into());
        self
    }

    /// Queues the answer of the next pick that has none yet.
    pub fn queue(&self, picked: Picked) {
        self.state().queued.push_back(picked);
    }

    /// Every request asked so far, in order.
    pub fn requests(&self) -> Vec<PickRequest> {
        self.state().asked.clone()
    }

    /// How many picks the test has yet to answer (a [`held`](ScriptedFiles::held) service).
    pub fn open(&self) -> usize {
        self.state().open.len()
    }

    /// Answers the newest open pick; its ticket, or `None` when none is open.
    pub fn answer(&self, picked: Picked) -> Option<PickId> {
        let mut state = self.state();
        let (id, request) = state.open.pop()?;
        state.settle(id, request, picked);
        Some(id)
    }

    /// Answers the newest open pick by reference, as a browser does for a [`PickRequest::by_reference`] pick: the
    /// files reach [`Files::take_handles`] and [`Files::take_answer`] has nothing for it. Its ticket, or `None` when
    /// none is open.
    pub fn answer_handles(&self, handles: Vec<FileHandle>) -> Option<PickId> {
        let mut state = self.state();
        let (id, _) = state.open.pop()?;
        state.handles.insert(id, handles);
        Some(id)
    }

    /// Ends the newest open pick with a press of one of its [`PickAction`]s, as a user who pressed that button: the
    /// pick answers [`Picked::Cancelled`] and [`Files::take_action`] gives `action`. Its ticket, or `None` when none is
    /// open or that pick has no action at `action.index`: the pick then stays open, as no picker can report such a press.
    pub fn press_action(&self, action: PickedAction) -> Option<PickId> {
        let mut state = self.state();
        if state.open.last().is_none_or(|(_, request)| action.index >= request.actions.len()) {
            return None;
        }
        let (id, request) = state.open.pop()?;
        state.actions.insert(id, action);
        state.settle(id, request, Picked::Cancelled);
        Some(id)
    }

    /// Answers the open pick `id`; `false` when it is not open.
    pub fn answer_to(&self, id: PickId, picked: Picked) -> bool {
        let mut state = self.state();
        let Some(at) = state.open.iter().position(|(open, _)| *open == id) else { return false };
        let (_, request) = state.open.remove(at);
        state.settle(id, request, picked);
        true
    }

    /// The bytes last written to `path`, or put there with [`with_file`](ScriptedFiles::with_file).
    pub fn file(&self, path: &Path) -> Option<Vec<u8>> {
        self.state().files.get(path).cloned()
    }

    /// The path of every write so far that took, in the order of the writes: a path written twice is listed twice. A
    /// refused write and a file put there with [`with_file`](ScriptedFiles::with_file) are not listed.
    pub fn written(&self) -> Vec<PathBuf> {
        self.state().written.clone()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ScriptState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The suggested name of a Save in its suggested folder.
    fn suggested(request: &PickRequest) -> Picked {
        let name = PathBuf::from(request.file_name.clone().unwrap_or_default());
        Picked::Saved { path: request.directory.as_ref().map_or_else(|| name.clone(), |dir| dir.join(&name)), file_type: None }
    }

    /// Records `request` and answers it from the script; a save's `bytes` wait for the answer.
    fn ask(&self, request: PickRequest, bytes: Option<Vec<u8>>) -> PickId {
        let mut state = self.state();
        state.next += 1;
        let id = PickId(state.next);
        if let Some(bytes) = bytes {
            state.saves.insert(id, bytes);
        }
        let suggested = (state.save_suggested && request.kind == PickKind::Save).then(|| Self::suggested(&request));
        state.asked.push(request.clone());
        let picked =
            if state.held { state.queued.pop_front() } else { Some(suggested.or_else(|| state.queued.pop_front()).unwrap_or(Picked::Cancelled)) };
        match picked {
            Some(picked) => state.settle(id, request, picked),
            None => state.open.push((id, request)),
        }
        id
    }
}

impl Files for ScriptedFiles {
    fn read_metadata(&self, path: &Path) -> Result<(bool, u64), FileError> {
        self.state().files.get(path).map(|bytes| (true, bytes.len() as u64)).ok_or_else(|| FileError::NotFound(path.to_owned()))
    }

    fn pick(&self, request: PickRequest) -> PickId {
        self.ask(request, None)
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        self.take_answer_unasked(id).map(|(picked, _)| picked)
    }

    fn take_answer_unasked(&self, id: PickId) -> Option<(Picked, bool)> {
        let mut state = self.state();
        let at = state.answered.iter().position(|a| a.id == id)?;
        let unasked = state.unasked_answers.remove(&id);
        Some((state.answered.remove(at).picked, unasked))
    }

    fn forget(&self, id: PickId) {
        let mut state = self.state();
        state.answered.retain(|a| a.id != id);
        state.unasked_answers.remove(&id);
        state.open.retain(|(open, _)| *open != id);
        state.saves.remove(&id);
        state.handles.remove(&id);
        state.actions.remove(&id);
    }

    fn take_handles(&self, id: PickId) -> Option<Vec<FileHandle>> {
        self.state().handles.remove(&id)
    }

    fn take_action(&self, id: PickId) -> Option<PickedAction> {
        self.state().actions.remove(&id)
    }

    fn pending_pick(&self) -> Option<PendingPick> {
        let state = self.state();
        state.open.first().map(|(_, request)| PendingPick { request: request.clone(), sheet: state.sheets })
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        self.file(path).ok_or_else(|| FileError::NotFound(path.to_owned()))
    }

    // Kept in memory whatever the intent; no page takes the bytes.
    fn write(&self, path: &Path, bytes: &[u8], _intent: WriteIntent) -> Result<bool, FileError> {
        self.state().store(path, bytes).map(|()| false)
    }

    fn exists(&self, path: &Path) -> bool {
        self.state().files.contains_key(path)
    }

    /// Answers the oldest open pick of a [`held`](ScriptedFiles::held) service; otherwise the
    /// answer is queued for the next pick. [`answer`](ScriptedFiles::answer) answers the newest
    /// instead, so this does not go through it.
    fn answer_next(&self, picked: Picked) -> Result<(), FileError> {
        let mut state = self.state();
        if state.held && !state.open.is_empty() {
            let (id, request) = state.open.remove(0);
            state.settle(id, request, picked);
        } else {
            state.queued.push_back(picked);
        }
        Ok(())
    }

    fn last_folder(&self, _purpose: &str) -> Option<PathBuf> {
        None
    }

    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId {
        self.ask(request, Some(bytes))
    }

    fn can_pick(&self) -> bool {
        !self.state().browser
    }

    fn browser_saves(&self) -> bool {
        self.state().browser
    }

    fn saves_to_page(&self) -> bool {
        self.state().hosted
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn with_path(e: std::io::Error, path: &Path) -> FileError {
    match FileError::from(e) {
        FileError::NotFound(_) => FileError::NotFound(path.to_owned()),
        FileError::PermissionDenied(_) => FileError::PermissionDenied(path.to_owned()),
        other => other,
    }
}
