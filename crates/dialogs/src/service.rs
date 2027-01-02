//! [`FileService`]: craft-host's [`Files`] over the native panels of [`Dialogs`].
//!
//! The app builds the pair at startup, installs the service in the Host
//! (`Host::builder(..).files(Arc::new(service))`) and keeps the [`FilePanels`] on the main thread,
//! calling [`FilePanels::pump`] once per frame after its UI (the panel shows at the end of the
//! frame). The service is `Send + Sync`; the panels are not, because the native dialogs are not. Features never see the panels: they ask `host.files().pick(..)` and
//! read the answer from `host.files().take_answer(id)` on a later pass.
//!
//! What the user sees: Open and Folder as free-standing panels on macOS, Save as a sheet; the panel
//! starts in the request's own folder when it names one (Save As in the document's folder) and
//! otherwise in the last folder chosen for the same purpose; a Save that names an existing file the
//! OS panel did not ask about gets the Replace question (PhotoCraft `file_dialog.rs:193
//! replaces_unasked`), a native message box from [`FilePanels::pump`] or, with the `ui` feature, a
//! prompt on the app's `DialogHost` from `FilePanels::pump_with`; a typed name without an extension gets the suggested one and a new file's
//! uppercase extension is lowercased, while an existing file keeps its spelling (`file_dialog.rs:210 lowercased_extension`, `:365 saved_path`); the
//! steps are separate settings of the [`ExtensionPolicy`]. A name the panel left alone takes the
//! extension of the file type picked in the panel (`with_chosen_type`): the GTK file chooser keeps
//! the typed name when another type is picked, and the format follows the extension. In a sandbox
//! the panel answers a path in the document portal, which places only that exact name in the folder
//! picked, so the first Save panel shows the whole suggested name, extension included, and a name the
//! policy would change (an edited extension, another type picked) is asked for again in a second panel. A Save panel
//! can only suggest a UTF-8 name, so a changed name that is not UTF-8 is not suggested: the pick
//! keeps the name the panel answered, without the policy's change.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use craft_host::{FileError, FileFilter, Files, PendingPick, PickAnswer, PickId, PickRequest, PickedAction, Wake, WriteIntent};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

#[cfg(feature = "ui")]
use craft_browse::places::{FolderCache, SystemDirectories};
#[cfg(feature = "ui")]
use craft_host::ThreadJobs;
use craft_host::{PickKind, Picked};

#[cfg(feature = "ui")]
use crate::ui::FileChooser;
use crate::{
    Answer, DialogAnswer, Dialogs, FileDialog, Filter, Kind, Message, MessageButtons, MessageLevel, MessageResult, PanelAnswer, SaveHint, probe,
};

/// The words of the Replace question: a native message box, so they come from the app's catalog
/// (see `ReplaceLabels` in the `ui` feature) instead of `words!` at draw time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceWords {
    /// The box's title.
    pub title: String,
    /// The question, with `{name}` for the file name.
    pub question: String,
    /// The confirming button, the default.
    pub replace: String,
    /// The cancelling button.
    pub cancel: String,
}

impl Default for ReplaceWords {
    fn default() -> Self {
        Self {
            title: "Replace".into(), question: "“{name}” already exists. Replace it?".into(), replace: "Replace".into(), cancel: "Cancel".into()
        }
    }
}

fn lock(inner: &Mutex<Inner>) -> std::sync::MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(|e| e.into_inner())
}

fn file_error(e: std::io::Error, path: &Path) -> FileError {
    match e.kind() {
        std::io::ErrorKind::NotFound => FileError::NotFound(path.to_owned()),
        std::io::ErrorKind::PermissionDenied => FileError::PermissionDenied(path.to_owned()),
        _ => FileError::Other(e.to_string()),
    }
}

/// The outcome of a write to `path`. A file that is in place counts as written when only the flush of its folder
/// failed: its bytes are there and flushed, and the log says that the name may not survive a power loss.
fn written(result: std::io::Result<()>, path: &Path) -> Result<(), FileError> {
    match result {
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {
            log::warn!("{e}");
            Ok(())
        }
        result => result.map_err(|e| file_error(e, path)),
    }
}

/// The folder a picker starts in: the request's own folder, else the purpose's remembered one
/// (`last`), else the request's first-time folder. The native panels and the fallback chooser
/// both start here.
fn start_folder(request: &PickRequest, last: Option<&Path>) -> Option<PathBuf> {
    request.directory.clone().or_else(|| last.map(Path::to_path_buf)).or_else(|| request.default_directory.clone())
}

/// The name a Save panel starts with. Where the panel adds the filter's extension itself
/// (`adds_extension`, Windows), a nonempty extension with no ASCII capitals is left off if the
/// stem has no extension of its own.
// pc: apps/photocraft/src/services.rs:192 dialog_file_name
pub(crate) fn dialog_file_name(suggested: &str, adds_extension: bool) -> Option<String> {
    let path = Path::new(suggested);
    let name = path.file_name()?.to_string_lossy().into_owned();
    let (Some(stem), Some(ext)) = (path.file_stem(), path.extension().and_then(|e| e.to_str())) else { return Some(name) };
    let bare = adds_extension && Path::new(stem).extension().is_none() && !ext.is_empty() && ext == ext.to_ascii_lowercase();
    Some(if bare { stem.to_string_lossy().into_owned() } else { name })
}

/// Whether `a` and `b` reach the same file (device and inode on Unix, final path elsewhere).
// pc: apps/photocraft/src/services.rs:370 same_file
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

/// Whether `a` and `b` name one entry in one folder: another spelling of a name on a file system
/// that ignores letter case is the same entry; a hard link is another entry.
// pc: apps/photocraft/src/services.rs:392 same_entry
fn same_entry(a: &Path, b: &Path) -> bool {
    let folder = |p: &Path| p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
    if !same_file(a, b) || !same_file(&folder(a), &folder(b)) {
        return false;
    }
    let (Some(x), Some(y)) = (a.file_name(), b.file_name()) else { return false };
    if x == y {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(folder(a)) else { return false };
    let listed: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.file_name())).collect();
    !(listed.iter().any(|n| n == x) && listed.iter().any(|n| n == y))
}

/// How a Save answer's extension is settled before the app sees it. The two steps are separate:
/// PhotoCraft with Lowercase Extension off still adds the suggested extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtensionPolicy {
    /// Lowercase an extension typed with capitals (`Photo.PNG` becomes `Photo.png`), unless the
    /// typed name is a file that already exists.
    pub lowercase: bool,
    /// Add the request's suggested extension to a name that has none.
    pub add_suggested: bool,
    /// Give a name the panel left alone the extension of the file type picked in the panel.
    pub picked_type: bool,
}

impl ExtensionPolicy {
    /// Keep the typed name as the panel answered it.
    pub const AS_TYPED: Self = Self { lowercase: false, add_suggested: false, picked_type: false };
}

impl Default for ExtensionPolicy {
    /// Lowercase, and add the suggested extension.
    fn default() -> Self {
        Self { lowercase: true, add_suggested: true, picked_type: true }
    }
}

/// Whether `path` is a file in the document portal's mount (`/run/user/<uid>/doc/<id>/<name>`, or
/// `/run/flatpak/doc/<id>/<name>` inside a Flatpak sandbox), where a sandboxed app's Save panel
/// answers point. The portal puts only the name the panel answered into the folder picked in it: a
/// file written there under another name is written without an error and never reaches that folder.
pub(crate) fn in_document_portal(path: &Path) -> bool {
    use std::path::Component;
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return false;
    }
    // Only the mount's own names need to be text; the names below it may be any bytes.
    let names: Vec<Option<&std::ffi::OsStr>> = parts.map(|c| if let Component::Normal(n) = c { Some(n) } else { None }).collect();
    let text = |at: usize| names.get(at).copied().flatten().and_then(|n| n.to_str());
    let start = usize::from(text(0) == Some("var"));
    let uid = text(start + 2).is_some_and(|uid| !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()));
    let below_doc = match (text(start), text(start + 1), text(start + 3)) {
        (Some("run"), Some("user"), Some("doc")) if uid => start + 4,
        (Some("run"), Some("flatpak"), _) if text(start + 2) == Some("doc") => start + 3,
        _ => return false,
    };
    let below = names.get(below_doc..).unwrap_or_default();
    below.len() >= 2 && below.iter().all(|n| n.is_some_and(|n| !n.is_empty()))
}

/// Whether the app runs in a Flatpak or Snap sandbox, where a native Save panel answers a path in
/// the document portal ([`in_document_portal`]).
pub(crate) fn in_sandbox() -> bool {
    Path::new("/.flatpak-info").exists() || std::env::var_os("SNAP").is_some_and(|v| !v.is_empty())
}

/// An extension as compared: without the dot, in lower case.
pub(crate) fn normal(ext: &str) -> String {
    ext.trim_start_matches('.').to_ascii_lowercase()
}

/// The characters that make an extension a glob pattern for the portal (`t?r.gz`, `*`).
const GLOB: [char; 5] = ['[', ']', '*', '?', '\\'];

/// The suffix a filter can put on a filename. A glob pattern, the match-all `*` included, does not
/// name a suffix.
pub(crate) fn supported_suffix(extension: &str) -> Option<String> {
    let suffix = normal(extension);
    (!suffix.is_empty() && !suffix.contains(GLOB)).then_some(suffix)
}

/// Whether a filter's glob extension other than the match-all `*` matches the basename.
/// The basename is matched against `*.{extension}` with ASCII case ignored, as the file service
/// compares extensions elsewhere.
pub(crate) fn matches_suffix_pattern(name: &str, extension: &str) -> bool {
    use std::str::Chars;

    fn literal(pattern: &mut Chars<'_>, c: char) -> Option<char> {
        if c == '\\' { pattern.next() } else { Some(c) }
    }

    fn class_matches(pattern: &mut Chars<'_>, c: char) -> Option<bool> {
        let negated = pattern.as_str().starts_with(['!', '^']);
        if negated {
            pattern.next();
        }
        let mut matched = false;
        loop {
            let start = pattern.next()?;
            let start = literal(pattern, start)?.to_ascii_lowercase();
            if pattern.as_str().strip_prefix('-').is_some_and(|rest| !rest.starts_with(']')) {
                pattern.next();
                let end = pattern.next()?;
                let end = literal(pattern, end)?.to_ascii_lowercase();
                matched |= (start..=end).contains(&c);
            } else {
                matched |= start == c;
            }
            if pattern.as_str().starts_with(']') {
                pattern.next();
                return Some(matched != negated);
            }
        }
    }

    let extension = extension.trim_start_matches('.');
    if extension == "*" || !extension.contains(GLOB) {
        return false;
    }
    let glob = format!("*.{extension}");
    let mut pattern = glob.chars();
    let mut name = name.chars();
    let mut retry = None;
    loop {
        let part = pattern.next();
        if part == Some('*') {
            // Try the star with no characters first, then extend it after each mismatch.
            retry = Some((pattern.clone(), name.clone()));
            continue;
        }
        let Some(c) = name.next().map(|c| c.to_ascii_lowercase()) else { return part.is_none() };
        let matched = match part {
            Some('?') => true,
            Some('[') => match class_matches(&mut pattern, c) {
                Some(matched) => matched,
                None => return false,
            },
            Some(part) => literal(&mut pattern, part).is_some_and(|part| part.eq_ignore_ascii_case(&c)),
            None => false,
        };
        if !matched {
            let Some((rest, start)) = &mut retry else { return false };
            if start.next().is_none() {
                return false;
            }
            pattern = rest.clone();
            name = start.clone();
        }
    }
}

/// Whether the file name `name` ends with the literal extension `ext` after a stem, ignoring ASCII case.
/// `backup.tar.gz` ends with `gz` and with `tar.gz`. `.gz` ends with neither.
pub(crate) fn ends_with_extension(name: &str, ext: &str) -> bool {
    if ext.contains(GLOB) {
        return false;
    }
    // Compared in place: the in-app chooser asks this for every entry of a folder in every pass.
    let ext = ext.trim_start_matches('.');
    let split = name.len().checked_sub(ext.len()).and_then(|at| name.split_at_checked(at));
    !ext.is_empty() && split.is_some_and(|(rest, end)| end.eq_ignore_ascii_case(ext) && rest.strip_suffix('.').is_some_and(|stem| !stem.is_empty()))
}

/// The case folding used to compare extensions in native Save panels that match non-ASCII case.
pub(crate) fn fold_extension_case(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).map(|c| if c == 'ς' { 'σ' } else { c }).collect()
}

#[derive(Clone, Copy)]
enum ExtensionCase {
    Ascii,
    Unicode,
}

impl ExtensionCase {
    fn matches(self, name: &str, extension: &str) -> bool {
        match self {
            Self::Unicode if !name.is_ascii() || !extension.is_ascii() => {
                ends_with_extension(&fold_extension_case(name), &fold_extension_case(extension))
            }
            _ => ends_with_extension(name, extension),
        }
    }

    fn key(self, extension: &str) -> String {
        match self {
            Self::Ascii => normal(extension),
            Self::Unicode => fold_extension_case(extension.trim_start_matches('.')),
        }
    }
}

/// The type of a Save suggesting `name`, as an index into `types` (each one's extensions): the one that lists the
/// longest literal suffix of the name, with the first type winning ties. `None` when no type lists one.
#[cfg(any(feature = "ui", target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
pub(crate) fn suggested_type<'a>(types: impl Iterator<Item = &'a [String]>, name: &str) -> Option<usize> {
    suggested_type_with(types, name, ExtensionCase::Ascii)
}

fn suggested_type_with<'a>(types: impl Iterator<Item = &'a [String]>, name: &str, case: ExtensionCase) -> Option<usize> {
    types
        .enumerate()
        .flat_map(|(index, extensions)| extensions.iter().map(move |extension| (index, extension)))
        .filter(|(_, extension)| case.matches(name, extension))
        .max_by_key(|(index, extension)| (case.key(extension).len(), std::cmp::Reverse(*index)))
        .map(|(index, _)| index)
}

/// Applies the picked type's first literal extension. The path stays as typed if the type has no
/// literal extension, the name already has a literal extension of that type, or a glob other than
/// the match-all `*` in that type matches the basename as `*.{pattern}`.
/// A suffix that matches the panel's opening suffix (`opened_with`) is replaced. Otherwise, a
/// literal extension listed by any of the request's `filters` stays. The picked extension is
/// appended in the remaining cases, such as a bare name or a name with an unlisted extension
/// (`scan.2024`). For literal extensions, Windows Save panels also ignore non-ASCII case. To
/// compare with the opening suffix, use the longest matching literal suffix (`tar.gz` before `gz`)
/// or the part after the last dot.
// PLAN: fl.F9 says `&[Filter]`; `settled_save_path` holds a `PickRequest`, whose filters are `FileFilter`s
// pc: apps/photocraft/src/services.rs:161 with_chosen_type
fn with_chosen_type(path: &Path, opened_with: Option<&str>, chosen: &[String], filters: &[FileFilter], case: ExtensionCase) -> PathBuf {
    let Some(first) = chosen.iter().find_map(|extension| supported_suffix(extension)) else { return path.to_path_buf() };
    let file_name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = file_name(path);
    // Keep the basename when a glob other than `*` in the picked type matches it.
    if chosen.iter().any(|extension| matches_suffix_pattern(&name, extension)) {
        return path.to_path_buf();
    }
    let listed = || chosen.iter().chain(filters.iter().flat_map(|f| f.extensions.iter()));
    // The extension a name ends with: the longest one listed (`tar.gz` over `gz`), else the part
    // after the last dot.
    let suffix = |p: &Path| {
        let name = file_name(p);
        listed()
            .filter(|e| case.matches(&name, e))
            .map(|e| case.key(e))
            .max_by_key(String::len)
            .or_else(|| p.extension().and_then(|e| e.to_str()).map(|e| case.key(e)))
    };
    let opened_ext = opened_with.and_then(|n| suffix(Path::new(n)));
    if chosen.iter().any(|e| case.matches(&name, e)) {
        return path.to_path_buf();
    }
    match suffix(path) {
        Some(ext) if opened_ext.as_ref() == Some(&ext) => {
            // Each dot inside a compound extension is one more extension to take off.
            let stem = (0..=ext.matches('.').count()).fold(path.to_path_buf(), |p, _| p.with_extension(""));
            let mut name = stem.into_os_string();
            name.push(".");
            name.push(first);
            PathBuf::from(name)
        }
        Some(_) if filters.iter().any(|f| f.extensions.iter().any(|e| case.matches(&name, e))) => path.to_path_buf(),
        _ => {
            let mut name = path.as_os_str().to_owned();
            name.push(".");
            name.push(first);
            PathBuf::from(name)
        }
    }
}

/// Which file type's extensions belong on the name the panel returned: the one it reported, or,
/// when the panel offered only one type, that one. It reports no pick then, and the name it was
/// given is the stem, so a bare `Swatches` has to come back as `Swatches.aco`. `None` when the
/// answer names no type the panel offered.
// pc: apps/photocraft/src/portal_save.rs:163 chosen_type
fn chosen_type(filters: &[FileFilter], picked: Option<usize>) -> Option<usize> {
    match picked {
        Some(i) if i < filters.len() => Some(i),
        None if filters.len() == 1 => Some(0),
        _ => None,
    }
}

/// Where a Save answer that would overwrite goes next: the panel already asked (macOS, Windows,
/// GTK and the portal all do), so only answers that still name an existing file on a platform
/// that did not ask get the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ReplaceGuard {
    /// Ask with a native message box when the panel did not.
    #[default]
    AskWhenUnasked,
    /// Never ask (the app asks with `StandardPrompt::replace_file` itself). When `Files::save` finds no file at the
    /// path and another program creates one before the write, the save fails instead of replacing it.
    Never,
}

/// One pending request: the ticket, what was asked, and whether the service is still settling the
/// answer (the replace question).
struct Pending {
    request: PickRequest,
    /// Save is a sheet on macOS. Open and Folder capture the choice when queued for display.
    sheet: bool,
    /// The owner dropped the ticket while its panel may still be on screen: the entry stays so the
    /// window stays held, and the panel's answer is dropped.
    forgotten: bool,
    /// The forgotten pick's Open or Folder panel was set aside, so the next pick shows beside it.
    set_aside: bool,
    /// The Save path waiting on the replace question's answer.
    awaiting_replace: Option<ReplaceQuestion>,
    /// What a [`Files::save`] writes to the settled path.
    bytes: Option<Vec<u8>>,
    /// The name the Save panel was opened again with (`ask_again`): its answer is settled against
    /// this name instead of the request's.
    asked_name: Option<String>,
    /// The type selected when the Save panel reopened, used if the reply omits the filter and keeps the basename.
    asked_filter: Option<usize>,
}

impl Pending {
    fn new(request: PickRequest, bytes: Option<Vec<u8>>) -> Self {
        let sheet = cfg!(target_os = "macos") && request.kind == PickKind::Save;
        Self { request, sheet, forgotten: false, set_aside: false, awaiting_replace: None, bytes, asked_name: None, asked_filter: None }
    }
}

/// A Save answer that collides with an existing file after the extension policy: the path the
/// panel answered and the path it settled to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ReplaceQuestion {
    answered: PathBuf,
    settled: PathBuf,
    /// The file type used to settle the answer, handed back with the settled path.
    file_type: Option<usize>,
}

/// A replace question shown on the app's `DialogHost`: the pick it settles and the prompt's id,
/// once the host has accepted the prompt.
#[cfg(feature = "ui")]
struct AskedPrompt {
    id: PickId,
    question: ReplaceQuestion,
    dialog: Option<craft_ui::dialog::DialogId>,
}

/// A pick the fallback chooser answers on the app's `DialogHost`: the ticket, its request, why the
/// native dialog was not used (`None` when the request asked for the chooser), and the chooser's
/// id once it is open.
#[cfg(feature = "ui")]
struct AskedChooser {
    id: PickId,
    request: PickRequest,
    cause: Option<String>,
    /// The file type the chooser starts on, an index into the request's filters; `None` for the one of the name.
    file_type: Option<usize>,
    /// Whether the native dialog opened before it answered that it can't be used.
    opened: bool,
    /// How a Save answer is settled once the chooser is open; the chooser holds a copy.
    settling: Option<Settling>,
    dialog: Option<craft_ui::dialog::DialogId>,
    /// Where the open chooser puts the press of one of the request's actions.
    pressed: Option<Arc<Mutex<Option<PickedAction>>>>,
}

/// How a Save answer of the in-app chooser is settled: the policy when the chooser opened, which holds even if it
/// changed since, and the request the answer is settled against. The chooser settles its answer once and files the
/// target here: settling reads the disk, so a second time could give another path than the one the chooser asked about.
#[cfg(feature = "ui")]
#[derive(Clone)]
pub(crate) struct Settling {
    policy: ExtensionPolicy,
    request: PickRequest,
    target: Arc<Mutex<Option<SaveTarget>>>,
}

/// The file a Save answer of the in-app chooser is written to.
#[cfg(feature = "ui")]
struct SaveTarget {
    path: PathBuf,
    /// Whether the user answered Replace about `path` in the chooser.
    replace: bool,
}

#[cfg(feature = "ui")]
impl Settling {
    pub(crate) fn new(policy: ExtensionPolicy, request: PickRequest) -> Self {
        Self { policy, request, target: Arc::default() }
    }

    /// The path a Save answer of `path` with the file type `filter` is written to, as the disk is now.
    pub(crate) fn settled(&self, path: &Path, filter: Option<usize>) -> PathBuf {
        FilePanels::settled_save_path(self.policy, path, &self.request, filter)
    }

    /// Files the path the chooser's answer is written to; `replace` when the user answered Replace about it.
    pub(crate) fn file(&self, path: PathBuf, replace: bool) {
        *self.target.lock().unwrap_or_else(|e| e.into_inner()) = Some(SaveTarget { path, replace });
    }

    fn take(&self) -> Option<SaveTarget> {
        self.target.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// The native file service: the Host's side. Requests go to the [`FilePanels`] over a channel;
/// answers come back through the shared state.
pub struct FileService {
    inner: Arc<Mutex<Inner>>,
    wake: Wake,
    to_panels: Sender<(PickId, PickRequest)>,
    /// Writes a file for [`Files::write`], replacing one there.
    write_file: WriteFile,
}

/// Writes the bytes to the path atomically.
type WriteFile = fn(&Path, &[u8]) -> std::io::Result<()>;

/// The main-thread side: owns the native panels and settles answers. Built with the service by
/// [`FileService::new`].
pub struct FilePanels {
    inner: Arc<Mutex<Inner>>,
    requests: Receiver<(PickId, PickRequest)>,
    dialogs: Dialogs<PickId>,
    extension_policy: ExtensionPolicy,
    purpose_extension_policies: HashMap<String, ExtensionPolicy>,
    replace_guard: ReplaceGuard,
    replace_words: ReplaceWords,
    /// The label of the macOS Save panel's file type menu; `None` shows [`crate::FORMAT_LABEL`].
    format_label: Option<String>,
    /// Why no file dialog can open on this system, when the probe knows.
    backend_problem: fn() -> Option<String>,
    /// Whether the app runs in a sandbox, where a Save panel answers a path in the document portal.
    sandboxed: fn() -> bool,
    /// Writes a save to a path nothing has asked about: it fails with `AlreadyExists` instead of replacing a file or
    /// following a symbolic link.
    create_file: WriteFile,
    /// Writes a finished save, replacing a file at its path.
    write_file: WriteFile,
    /// Whether no panel shows: a request waits in `held` for a forced answer ([`Files::answer_next`]).
    hold: bool,
    /// The requests waiting for a forced answer while the panels are held, oldest first.
    held: Vec<(PickId, PickRequest)>,
    /// The replace questions [`pump_with`](FilePanels::pump_with) put on the app's dialog host.
    #[cfg(feature = "ui")]
    prompts: Vec<AskedPrompt>,
    /// The picks [`pump_with`](FilePanels::pump_with) answers with the fallback chooser, in order.
    #[cfg(feature = "ui")]
    choosers: Vec<AskedChooser>,
    /// Repaint request for the fallback chooser's folder jobs.
    #[cfg(feature = "ui")]
    wake: Wake,
}

struct Inner {
    next: u64,
    pending: HashMap<PickId, Pending>,
    answered: VecDeque<PickAnswer>,
    /// The picks in `answered` whose Save path nobody was asked about ([`Files::take_answer_unasked`]).
    unasked: HashSet<PickId>,
    last_folder: HashMap<String, PathBuf>,
    /// The answers `Files::answer_next` gave, which the panels answer the next requests with.
    forced: VecDeque<Answer>,
    /// The action presses that ended picks, for `Files::take_action`.
    actions: HashMap<PickId, PickedAction>,
    /// The pick whose answer is being settled, out of `pending` while its file is checked and written; `None` again
    /// once its owner forgets it, so it is neither asked about nor answered.
    settling: Option<PickId>,
}

impl Inner {
    /// Takes pick `id` out of `pending` to settle its answer.
    fn start_settling(&mut self, id: PickId) -> Option<Pending> {
        let pending = self.pending.remove(&id)?;
        self.settling = (!pending.forgotten).then_some(id);
        Some(pending)
    }

    /// Ends the settling of pick `id`: whether its owner still waits for the answer.
    fn end_settling(&mut self, id: PickId) -> bool {
        self.settling.take() == Some(id)
    }

    /// Puts pick `id` back to wait for one more answer, `false` when it was forgotten while its answer was settled.
    fn wait_again(&mut self, id: PickId, pending: Pending) -> bool {
        let wanted = self.end_settling(id);
        if wanted {
            self.pending.insert(id, pending);
        }
        wanted
    }

    /// Whether pick `id` is pending and its owner still waits for the answer.
    fn wanted(&self, id: &PickId) -> bool {
        self.pending.get(id).is_some_and(|p| !p.forgotten)
    }
}

impl FileService {
    /// `wake` requests a repaint from any thread (`ctx.request_repaint()`).
    // pc: apps/photocraft/src/services.rs:203 show_file_dialog; crates/ui-egui/src/file_dialog.rs:310 poll_file_dialog
    pub fn new(wake: Wake) -> (Self, FilePanels) {
        probe::start();
        let inner = Arc::new(Mutex::new(Inner {
            next: 0,
            pending: HashMap::new(),
            answered: VecDeque::new(),
            unasked: HashSet::new(),
            last_folder: HashMap::new(),
            forced: VecDeque::new(),
            actions: HashMap::new(),
            settling: None,
        }));
        let (to_panels, requests) = std::sync::mpsc::channel();
        let panels = FilePanels {
            inner: inner.clone(),
            requests,
            dialogs: Dialogs::new(wake.clone()),
            extension_policy: ExtensionPolicy::default(),
            purpose_extension_policies: HashMap::new(),
            replace_guard: ReplaceGuard::default(),
            replace_words: ReplaceWords::default(),
            format_label: None,
            backend_problem: probe::known_problem,
            sandboxed: in_sandbox,
            create_file: |path, bytes| craft_atomic::WriteOptions::default().write_new_no_follow(path, bytes),
            write_file: craft_atomic::atomic_write,
            hold: false,
            held: Vec::new(),
            #[cfg(feature = "ui")]
            prompts: Vec::new(),
            #[cfg(feature = "ui")]
            choosers: Vec::new(),
            #[cfg(feature = "ui")]
            wake: wake.clone(),
        };
        // pc: apps/photocraft/src/services.rs:359 write_atomic
        (Self { inner, wake, to_panels, write_file: craft_atomic::atomic_write }, panels)
    }

    /// A service whose panels answer each pick with the next of `answers` instead of opening a
    /// native dialog, and answer [`Answer::Cancelled`] once the queue is empty. The answers pass
    /// through the same settling as native ones (extension completion, the Replace question), so an
    /// app test drives the real [`FilePanels::pump_with`] path, including
    /// [`FilePanels::open_questions`], without a window system.
    #[cfg(feature = "ui")]
    pub fn scripted(wake: Wake, answers: impl IntoIterator<Item = Answer>) -> (Self, FilePanels) {
        let (service, mut panels) = Self::new(wake);
        panels.backend_problem = || None;
        let mut answers = answers.into_iter().collect::<VecDeque<_>>();
        panels.dialogs.set_override(Some(Box::new(move |_| answers.pop_front().unwrap_or(Answer::Cancelled))));
        (service, panels)
    }

    /// Seeds the remembered folders (from the app's settings) before the first pick; the app reads
    /// them back with [`last_folders`](FileService::last_folders) to store them.
    pub fn with_last_folders(self, folders: HashMap<String, PathBuf>) -> Self {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).last_folder = folders;
        self
    }

    /// Every remembered folder by purpose, for the app's settings.
    pub fn last_folders(&self) -> HashMap<String, PathBuf> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).last_folder.clone()
    }
}

impl FilePanels {
    /// On macOS, present Open and Folder picks submitted by the next pumps as sheets
    /// on their parent window. See [`Dialogs::set_open_as_sheet`].
    pub fn set_open_as_sheet(&mut self, sheet: bool) {
        self.dialogs.set_open_as_sheet(sheet);
    }

    /// Bring the current Open or Folder panel forward when a repeated command is refused.
    pub fn raise(&self) {
        self.dialogs.raise();
    }

    /// Sets how a Save answer without an extension is completed.
    pub fn extension_policy(mut self, policy: ExtensionPolicy) -> Self {
        self.extension_policy = policy;
        self
    }

    /// Runs `hook` around every native dialog's blocking show, so the app can mark the wait as waiting for the user.
    pub fn show_hook(mut self, hook: crate::ShowHook) -> Self {
        self.dialogs.set_show_hook(hook);
        self
    }

    /// Sets whether the panels ask the Replace question when the native panel did not.
    pub fn replace_guard(mut self, guard: ReplaceGuard) -> Self {
        self.replace_guard = guard;
        self
    }

    /// The Replace question's words; the app sets them again when the language changes.
    pub fn replace_words(mut self, words: ReplaceWords) -> Self {
        self.replace_words = words;
        self
    }

    /// [`replace_words`](FilePanels::replace_words) on panels the app already keeps.
    pub fn set_replace_words(&mut self, words: ReplaceWords) {
        self.replace_words = words;
    }

    /// The label of the file type menu on a macOS Save panel that offers two or more types ("Format:" in English);
    /// the app sets it again when the language changes.
    pub fn set_format_label(&mut self, label: impl Into<String>) {
        self.format_label = Some(label.into());
    }

    /// Holds the panels, for an app with no window (a test, a headless install), where a native
    /// panel cannot show and would answer [`Answer::Unavailable`] at once: while held, a request
    /// that finds no forced answer waiting opens no panel, native or in-app, and waits for the next
    /// [`Files::answer_next`]. A held pick that is forgotten is dropped. Released (`false`), the
    /// waiting requests go to the panels on the next pump.
    pub fn held(mut self, held: bool) -> Self {
        self.hold = held;
        self
    }

    /// [`held`](FilePanels::held) on panels the app already keeps.
    pub fn set_held(&mut self, held: bool) {
        self.hold = held;
    }

    /// [`extension_policy`](FilePanels::extension_policy) on panels the app already keeps, for a
    /// preference that changes while the app runs.
    pub fn set_extension_policy(&mut self, policy: ExtensionPolicy) {
        self.extension_policy = policy;
    }

    /// Settle Save requests for `purpose` with `policy`, leaving other purposes on the default
    /// [`extension_policy`](Self::extension_policy). The override also applies to native panel
    /// hints and retries, so a document Save can follow its picked type without changing exports.
    pub fn extension_policy_for(mut self, purpose: impl Into<String>, policy: ExtensionPolicy) -> Self {
        self.purpose_extension_policies.insert(purpose.into(), policy);
        self
    }

    fn request_extension_policy(&self, request: &PickRequest) -> ExtensionPolicy {
        self.purpose_extension_policies.get(&request.purpose).copied().unwrap_or(self.extension_policy)
    }

    /// Shows the next queued panel and collects answers. Called once per frame on the main thread
    /// with the app window (`Some(frame)` in eframe) as the parent; `None` shows free-standing
    /// panels. Save answers go through the extension policy, then the replace guard (which may
    /// queue a message box and finish on a later pump), then the last folder is remembered and
    /// the answer becomes a [`PickAnswer`].
    // pc: crates/ui-egui/src/file_dialog.rs:310 poll_file_dialog, :349 finish_file_dialog, :365 saved_path
    pub fn pump<W: HasWindowHandle + HasDisplayHandle>(&mut self, parent: Option<&W>) {
        // Forced answers settle first, with no panel.
        for (id, answer) in self.start_requests() {
            if let Some(question) = self.finish(id, answer, false) {
                self.dialogs.ask_message(self.replace_message(&question.settled), id);
            }
        }
        self.cancel_forgotten();
        // A replace question queued by `finish` shows in the same pass, so the loop runs until no
        // answer is left to settle.
        loop {
            self.dialogs.show_pending(parent);
            let answers = self.dialogs.take_panel_answers();
            if answers.is_empty() {
                break;
            }
            for (id, PanelAnswer { answer, free }) in answers {
                if let Some(question) = self.settle(id, answer, true, free) {
                    self.dialogs.ask_message(self.replace_message(&question.settled), id);
                }
            }
        }
    }

    /// [`pump`](FilePanels::pump) with the replace question on the app's own dialog host: the
    /// question is a [`StandardPrompt::replace_file`](craft_ui::dialog::StandardPrompt::replace_file)
    /// the app's `DialogHost::show` draws, so `ui.dialog.confirm` and `ui.dialog.cancel` answer it
    /// like every prompt, and the answer is read on a later pump. A prompt of the app's own that is
    /// open makes the question wait its turn. The question is a prompt instance
    /// ([`StandardPrompt::instance`](craft_ui::dialog::StandardPrompt::instance)), so the app's
    /// `take::<StandardPrompt>()` and its own prompts leave its answer alone.
    ///
    /// A request that [`wants_chooser`](PickRequest::wants_chooser) (it set [`PickRequest::fallback`], or carries
    /// actions or a note the native dialogs cannot show), and one whose native dialog answered
    /// [`Answer::Unavailable`], is answered by the in-app [`FileChooser`] on the same host instead,
    /// one chooser at a time; its answer is settled like a native one. A press of one of the request's actions
    /// answers `Cancelled`, and [`Files::take_action`] tells which.
    // pc: crates/ui-egui/src/dialogs/replace_prompt.rs:23 open
    #[cfg(feature = "ui")]
    pub fn pump_with<W: HasWindowHandle + HasDisplayHandle>(&mut self, dialogs: &mut craft_ui::dialog::DialogHost, parent: Option<&W>) {
        self.collect_prompt_answers(dialogs);
        self.collect_chooser_answers(dialogs);
        for (id, request, forced) in self.incoming() {
            if let Some(answer) = forced {
                if let Some(question) = self.finish(id, answer, false) {
                    self.prompts.push(AskedPrompt { id, question, dialog: None });
                }
            } else if request.wants_chooser() {
                self.choosers.push(AskedChooser {
                    id,
                    request,
                    cause: None,
                    file_type: None,
                    opened: false,
                    settling: None,
                    dialog: None,
                    pressed: None,
                });
            } else {
                self.ask_panel(id, &request);
            }
        }
        self.cancel_forgotten();
        loop {
            self.dialogs.show_pending(parent);
            let answers = self.dialogs.take_panel_answers();
            if answers.is_empty() {
                break;
            }
            for (id, PanelAnswer { answer, free }) in answers {
                // No native dialog could show: the chooser answers the pick, unless it was
                // forgotten or is settling a replace question.
                let answer = match answer {
                    DialogAnswer { answer: Answer::Unavailable(why), given, .. } => match self.stand_in(id, why, given) {
                        Ok(asked) => {
                            self.choosers.push(asked);
                            continue;
                        }
                        Err(why) => Answer::Unavailable(why).into(),
                    },
                    answer => answer,
                };
                if let Some(question) = self.settle(id, answer, true, free) {
                    self.prompts.push(AskedPrompt { id, question, dialog: None });
                }
            }
        }
        self.open_choosers(dialogs);
        self.open_prompts(dialogs);
    }

    /// The chooser that answers pick `id` in place of its native dialog, which answered `Unavailable(why)`. It starts
    /// from what the user `given` the dialog (the path and the file type), else from what a second panel was opened
    /// with (`ask_again`), else from the request. The pending request takes that name when the dialog was opened with it
    /// or a type lists its extension, since the chooser's answer is settled against the name it showed. An ending no
    /// type lists is part of any other name (`logo.v2`) and must not be replaced, so the pending request has no name
    /// when its own has such an ending (`art.v3`). A folder in the document portal holds only the name the panel
    /// answered, so the chooser does not start there. `Err(why)` when the pick was forgotten or is settling a replace
    /// question.
    #[cfg(feature = "ui")]
    fn stand_in(&self, id: PickId, why: String, given: Option<(PathBuf, Option<usize>)>) -> Result<AskedChooser, String> {
        let mut inner = lock(&self.inner);
        let Some(pending) = inner.pending.get_mut(&id).filter(|p| p.awaiting_replace.is_none() && !p.forgotten) else { return Err(why) };
        if pending.request.kind != PickKind::Save {
            pending.sheet = false; // The in-app chooser has no native sheet to close.
        }
        let opened = given.is_some();
        let (name, file_type) = match given {
            Some((path, file_type)) => {
                if let Some(folder) = path.parent().filter(|folder| !folder.as_os_str().is_empty() && !in_document_portal(&path)) {
                    pending.request.directory = Some(folder.to_path_buf());
                }
                (path.file_name().and_then(|name| name.to_str()).map(str::to_owned), file_type)
            }
            None => (pending.asked_name.clone(), pending.asked_filter),
        };
        let mut request = pending.request.clone();
        if let Some(name) = name {
            let left_alone = pending.asked_name.as_ref().or(request.file_name.as_ref()) == Some(&name);
            let listed = |name: &str| suggested_type(request.filters.iter().map(|filter| filter.extensions.as_slice()), name).is_some();
            if left_alone || listed(&name) {
                pending.request.file_name = Some(name.clone());
            } else if !request.file_name.as_deref().is_some_and(listed) {
                pending.request.file_name = None;
            }
            request.file_name = Some(name);
        }
        Ok(AskedChooser { id, request, cause: Some(why), file_type, opened, settling: None, dialog: None, pressed: None })
    }

    /// Opens the next waiting chooser when none is open. Its folder source lists the file system
    /// on threads and repaints the app when a listing is in.
    #[cfg(feature = "ui")]
    fn open_choosers(&mut self, dialogs: &mut craft_ui::dialog::DialogHost) {
        if dialogs.get::<FileChooser>().is_some() {
            return;
        }
        let Some(at) = self.choosers.iter().position(|a| a.dialog.is_none()) else { return };
        let asked = &self.choosers[at];
        let (last, settled_against) = {
            let inner = lock(&self.inner);
            (inner.last_folder.get(&asked.request.purpose).cloned(), inner.pending.get(&asked.id).map(|pending| pending.request.clone()))
        };
        let mut request = asked.request.clone();
        request.directory = start_folder(&request, last.as_deref());
        let folders = FolderCache::new(Arc::new(SystemDirectories), Arc::new(ThreadJobs), self.wake.clone());
        let mut chooser = FileChooser::new(request, asked.cause.clone(), folders).file_type(asked.file_type).dialog_opened(asked.opened);
        let settling = settled_against.map(|request| Settling::new(self.request_extension_policy(&request), request));
        if let Some(settling) = settling.clone() {
            chooser = chooser.settling(settling);
        }
        let asked = &mut self.choosers[at];
        asked.settling = settling;
        asked.pressed = Some(chooser.pressed_slot());
        asked.dialog = Some(dialogs.open(chooser));
    }

    /// Settles the picks whose chooser has finished: OK with its answer, anything else as
    /// `Cancelled`, the same for a chooser closed from outside. A pick forgotten before its
    /// chooser opened is dropped; one forgotten while it is open is dropped by `finish`.
    #[cfg(feature = "ui")]
    fn collect_chooser_answers(&mut self, dialogs: &mut craft_ui::dialog::DialogHost) {
        use craft_ui::dialog::DialogResult;
        for asked in std::mem::take(&mut self.choosers) {
            let answer = match asked.dialog {
                None => {
                    // No chooser is on screen for a forgotten pick, so nothing will answer it.
                    let mut inner = lock(&self.inner);
                    if inner.wanted(&asked.id) {
                        self.choosers.push(asked);
                    } else {
                        inner.pending.remove(&asked.id);
                    }
                    continue;
                }
                Some(dialog) => match dialogs.take_by_id::<FileChooser>(dialog) {
                    Some(DialogResult::Ok(answer)) => answer,
                    Some(_) => Answer::Cancelled,
                    None if dialogs.get_by_id::<FileChooser>(dialog).is_some() => {
                        // A forgotten pick has no one to answer: its chooser closes, as its
                        // native panel does (`cancel_forgotten`).
                        if !lock(&self.inner).wanted(&asked.id) {
                            dialogs.close_by_id(dialog);
                        }
                        self.choosers.push(asked);
                        continue;
                    }
                    None => Answer::Cancelled,
                },
            };
            // An action press ends the pick as a Cancel; `take_action` tells the owner which button it was.
            let pressed = asked.pressed.as_ref().and_then(|slot| slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take());
            if let Some(pressed) = pressed {
                let mut inner = lock(&self.inner);
                if inner.wanted(&asked.id) {
                    inner.actions.insert(asked.id, pressed);
                }
            }
            let target = asked.settling.as_ref().and_then(Settling::take);
            let unasked = target.as_ref().is_some_and(|target| !target.replace);
            let answer = DialogAnswer { answer, settled_portal_path: target.map(|target| target.path), given: None };
            if let Some(question) = self.settle(asked.id, answer, false, unasked) {
                self.prompts.push(AskedPrompt { id: asked.id, question, dialog: None });
            }
        }
    }

    /// The dialog ids of the Replace questions open on the app's dialog host, for an app that lists
    /// its open prompts to automation (`ui.inspect`) and answers them by id
    /// (`DialogHost::confirm_by_id`).
    #[cfg(feature = "ui")]
    pub fn open_questions(&self) -> impl Iterator<Item = craft_ui::dialog::DialogId> + '_ {
        self.prompts.iter().filter_map(|asked| asked.dialog)
    }

    /// Opens the replace questions the host has not accepted yet, one at a time: a prompt that is
    /// open (ours or the app's) keeps the input.
    #[cfg(feature = "ui")]
    fn open_prompts(&mut self, dialogs: &mut craft_ui::dialog::DialogHost) {
        use craft_ui::dialog::StandardPrompt;
        for asked in self.prompts.iter_mut().filter(|a| a.dialog.is_none()) {
            let name = |p: &Path| p.file_name().map_or_else(|| p.to_string_lossy(), |n| n.to_string_lossy()).into_owned();
            let ReplaceQuestion { answered, settled, .. } = &asked.question;
            let answered = (answered != settled).then(|| name(answered));
            let prompt = StandardPrompt::replace_file(name(settled), answered).instance(("craft-dialogs.replace", asked.id.0));
            match dialogs.open_unless_open(prompt) {
                Ok(dialog) => asked.dialog = Some(dialog),
                Err(_) => break,
            }
        }
    }

    /// Settles the picks whose replace prompt has finished. A prompt that is neither open nor
    /// holding a result was closed from outside (the app cleared its dialogs): the pick ends as
    /// `Cancelled`. The prompt of a forgotten pick closes, or does not open.
    #[cfg(feature = "ui")]
    fn collect_prompt_answers(&mut self, dialogs: &mut craft_ui::dialog::DialogHost) {
        use craft_ui::dialog::{DialogResult, PromptChoice, StandardPrompt};
        for asked in std::mem::take(&mut self.prompts) {
            let replace = match asked.dialog {
                None => {
                    let mut inner = lock(&self.inner);
                    if inner.wanted(&asked.id) {
                        self.prompts.push(asked);
                    } else {
                        inner.pending.remove(&asked.id);
                    }
                    continue;
                }
                Some(dialog) => match dialogs.take_by_id::<StandardPrompt>(dialog) {
                    Some(DialogResult::Ok(answer)) => answer.choice == PromptChoice::Proceed,
                    Some(_) => false,
                    None if dialogs.get_by_id::<StandardPrompt>(dialog).is_some() => {
                        if !lock(&self.inner).wanted(&asked.id) {
                            dialogs.close_by_id(dialog);
                        }
                        self.prompts.push(asked);
                        continue;
                    }
                    None => false,
                },
            };
            self.settle_replace(asked.id, replace);
        }
    }

    /// Drains the requests the service queued into the native panels' queue. A request that finds
    /// a forced answer waiting takes it instead of a panel; those answers are returned for the
    /// caller to settle.
    fn start_requests(&mut self) -> Vec<(PickId, Answer)> {
        let mut forced = Vec::new();
        for (id, request, answer) in self.incoming() {
            match answer {
                Some(answer) => forced.push((id, answer)),
                None => self.ask_panel(id, &request),
            }
        }
        forced
    }

    /// The requests this pump starts, oldest first: the held ones, then those the service queued
    /// since, each with the forced answer it takes. While the panels are held, a request with no
    /// forced answer waiting stays held instead, and a forgotten one is dropped, since nothing
    /// would answer it.
    fn incoming(&mut self) -> Vec<(PickId, PickRequest, Option<Answer>)> {
        let mut requests = std::mem::take(&mut self.held);
        while let Ok(request) = self.requests.try_recv() {
            requests.push(request);
        }
        let mut incoming = Vec::new();
        for (id, request) in requests {
            if self.hold && !lock(&self.inner).wanted(&id) {
                lock(&self.inner).pending.remove(&id);
                continue;
            }
            let forced = self.forced_answer(id);
            if self.hold && forced.is_none() {
                self.held.push((id, request));
                continue;
            }
            incoming.push((id, request, forced));
        }
        incoming
    }

    /// The oldest answer [`Files::answer_next`] gave, taken for pick `id`. A ticket forgotten
    /// before it got here takes none, which leaves the answer for the next request.
    fn forced_answer(&self, id: PickId) -> Option<Answer> {
        let mut inner = lock(&self.inner);
        if !inner.pending.contains_key(&id) {
            return None;
        }
        inner.forced.pop_front()
    }

    /// The type a Windows Save panel starts on: the one of the whole suggested name. The other panels find it themselves.
    fn start_type(request: &PickRequest) -> Option<usize> {
        let name = request.file_name.as_deref().filter(|_| cfg!(windows))?;
        suggested_type_with(request.filters.iter().map(|f| f.extensions.as_slice()), name, ExtensionCase::Unicode)
    }

    /// Queues the native panel of pick `id`.
    fn ask_panel(&mut self, id: PickId, request: &PickRequest) {
        let folder = {
            let mut inner = lock(&self.inner);
            if request.kind != PickKind::Save
                && let Some(pending) = inner.pending.get_mut(&id)
            {
                pending.sheet = self.dialogs.open_as_sheet;
            }
            inner.last_folder.get(&request.purpose).cloned()
        };
        let dialog = self.file_dialog(request, folder.as_deref());
        // In a sandbox the portal grants only the name its Save panel answers, so that panel shows the
        // whole name, extension included: a second panel opens only when the settled name differs from
        // the answered one, as after an edited extension or another type picked (see `finish`).
        let save = request.kind == PickKind::Save;
        let sandboxed = (self.sandboxed)();
        let hint = SaveHint {
            keeps_extension: save && sandboxed,
            filter: if save && !sandboxed { Self::start_type(request) } else { None },
            picked_type: save && self.request_extension_policy(request).picked_type,
        };
        self.dialogs.ask_save(dialog, hint, id);
    }

    /// Closes a forgotten portal Save or macOS Open or Folder sheet.
    /// A free-standing Open or Folder panel is set aside instead, and its pick marked so
    /// that `pending_pick` reports the pick shown after it.
    fn cancel_forgotten(&mut self) {
        let inner = &self.inner;
        let mut gone = None;
        let set_aside = self.dialogs.cancel_open_if(|id| {
            let forgotten = !lock(inner).wanted(id);
            gone = forgotten.then_some(*id);
            forgotten
        });
        if set_aside
            && let Some(id) = gone
            && let Some(pending) = lock(inner).pending.get_mut(&id)
        {
            pending.set_aside = true;
        }
    }

    /// Translates a request into the panel builder: kind, title, filters, `request.directory`
    /// (else the remembered folder, else `request.default_directory`) and the suggested name with
    /// its extension.
    // pc: apps/photocraft/src/services.rs:192 dialog_file_name, :203 show_file_dialog
    fn file_dialog(&self, request: &PickRequest, last_folder: Option<&Path>) -> FileDialog {
        let mut dialog = FileDialog::new(match request.kind {
            PickKind::Open => Kind::Open { multiple: false },
            PickKind::OpenMany => Kind::Open { multiple: true },
            PickKind::Folder => Kind::Folder,
            PickKind::Save => Kind::Save,
        });
        dialog.title = request.title.clone();
        dialog.filters = request.filters.iter().map(|f| Filter { name: f.name.clone(), extensions: f.extensions.clone() }).collect();
        dialog.directory = start_folder(request, last_folder);
        if request.kind == PickKind::Save {
            let adds_extension = cfg!(windows) && !request.filters.is_empty();
            dialog.file_name = request.file_name.as_deref().and_then(|name| dialog_file_name(name, adds_extension));
            dialog.format_label = self.format_label.clone();
        }
        dialog
    }

    /// The saved path after the extension policy. First a name the panel left alone takes the
    /// extension of the picked type (`file_type`, an index into `request.filters`; when
    /// `picked_type`). Then `"Photo"` becomes `"Photo.png"` with a
    /// suggested `png` (when `add_suggested`); `"Photo.PNG"` becomes `"Photo.png"` (when
    /// `lowercase`) unless a file named `"Photo.PNG"` already exists; a path with another known
    /// extension is kept. The lowercase step takes only ASCII capitals, except for a Windows Save
    /// panel's answer, where it takes accented capitals too (`RÉS` becomes `rés`).
    ///
    /// An existing file keeps the spelling the panel answered: the panel has just asked whether to
    /// replace that entry, and `"PHOTO.png"` next to `"PHOTO.PNG"` on a file system that tells
    /// letter case apart is a second file, so the one the user picked would be left unchanged.
    // pc: crates/ui-egui/src/file_dialog.rs:210 lowercased_extension, :365 saved_path
    pub fn settled_save_path(policy: ExtensionPolicy, answered: &Path, request: &PickRequest, file_type: Option<usize>) -> PathBuf {
        Self::settled_save_path_with(policy, answered, request, file_type, ExtensionCase::Ascii)
    }

    fn settled_save_path_with(
        policy: ExtensionPolicy,
        answered: &Path,
        request: &PickRequest,
        file_type: Option<usize>,
        case: ExtensionCase,
    ) -> PathBuf {
        let typed = if policy.picked_type {
            let chosen = chosen_type(&request.filters, file_type).and_then(|at| request.filters.get(at)).map_or(&[][..], |f| f.extensions.as_slice());
            with_chosen_type(answered, request.file_name.as_deref(), chosen, &request.filters, case)
        } else {
            answered.to_path_buf()
        };
        let suggested = request.suggested_extension.as_deref();
        // Windows Save panels match extensions without regard to non-ASCII case, so `RÉS` is lowercased to `rés` there.
        let lowered = |ext: &str| match case {
            ExtensionCase::Ascii => ext.to_ascii_lowercase(),
            ExtensionCase::Unicode => ext.to_lowercase(),
        };
        match typed.extension().and_then(|e| e.to_str()) {
            Some(ext) if policy.lowercase && lowered(ext) != ext && !typed.exists() => typed.with_extension(lowered(ext)),
            Some(_) => typed,
            None => match suggested {
                Some(ext) if policy.add_suggested => typed.with_extension(ext),
                _ => typed,
            },
        }
    }

    /// `answered`, whose extension is the picked type's in another spelling, after the lowercase step of `policy`. The step
    /// takes accented capitals here too: `RÉS` for a listed `rés` is not to become `rÉs`, which no type has. A file that
    /// exists keeps its name, as in [`Self::settled_save_path`].
    fn respelled_save_path(policy: ExtensionPolicy, answered: PathBuf) -> PathBuf {
        match answered.extension().and_then(|e| e.to_str()) {
            Some(ext) if policy.lowercase && !answered.exists() => answered.with_extension(ext.to_lowercase()),
            _ => answered,
        }
    }

    /// Whether the settled path names an existing file the panel did not ask about: the panel
    /// asked when the settled path equals the answered path, so only an extension change (the
    /// policy's or the picked type's) can make a new collision.
    // pc: crates/ui-egui/src/file_dialog.rs:193 replaces_unasked
    pub fn replaces_unasked(answered: &Path, settled: &Path) -> bool {
        answered != settled && settled.exists() && !same_entry(answered, settled)
    }

    /// The replace question as a native message box with Replace (default) and Cancel.
    // pc: crates/ui-egui/src/dialogs/replace_prompt.rs (wording); shown natively here so it sits above the sheet
    fn replace_message(&self, settled: &Path) -> Message {
        let name = settled.file_name().map_or_else(|| settled.to_string_lossy(), |n| n.to_string_lossy());
        let words = &self.replace_words;
        Message {
            level: MessageLevel::Warning,
            title: words.title.clone(),
            description: craft_i18n::fmt(&words.question, &[("name", &name)]),
            buttons: MessageButtons::OkCancelCustom(words.replace.clone(), words.cancel.clone()),
        }
    }

    /// Turns a panel answer into the pick's answer: `Cancelled` stays, `Saved` goes through
    /// the policy and guard, `Unavailable` stays `Unavailable` with the cause, and a `Cancelled` on a
    /// system where the probe found no dialog backend becomes `Unavailable` with the probe's
    /// cause. A Save that needs the replace
    /// question stays pending and returns the question for the caller to ask. A native panel's
    /// Save answer in the document portal whose name the policy would change opens the panel again
    /// with the settled name (`ask_again`) and stays pending. The answer of a
    /// forgotten pick is dropped. `from_panel` says a native panel answered, not the fallback
    /// chooser, whose Cancel is always the user's, nor a forced answer ([`Files::answer_next`]),
    /// whose Cancel is the caller's.
    fn finish(&mut self, id: PickId, answer: impl Into<DialogAnswer>, from_panel: bool) -> Option<ReplaceQuestion> {
        self.settle(id, answer.into(), from_panel, false)
    }

    /// [`finish`](Self::finish), where `unasked` says that nothing has asked about the file a Save is written to, so an
    /// existing one gets the question even under the name that was answered. A save's bytes that go to a path nothing
    /// asked about are written here, as a new file.
    fn settle(&mut self, id: PickId, answer: DialogAnswer, from_panel: bool, unasked: bool) -> Option<ReplaceQuestion> {
        let Pending { request, forgotten, awaiting_replace, mut bytes, asked_name, asked_filter, .. } = lock(&self.inner).start_settling(id)?;
        if forgotten {
            return None;
        }
        let DialogAnswer { answer, settled_portal_path, .. } = answer;
        // Whether the pick ends with a path nobody was asked about, which the app is to write.
        let mut left_unasked = false;
        let picked = match (answer, awaiting_replace) {
            (Answer::Message(result), Some(question)) => {
                let replace =
                    matches!(&result, MessageResult::Ok) || matches!(&result, MessageResult::Custom(label) if *label == self.replace_words.replace);
                if replace { Picked::Saved { path: question.settled, file_type: question.file_type } } else { Picked::Cancelled }
            }
            // Only a forced answer gives an Open or Folder pick a Save answer, and the pick returns its path.
            (Answer::Saved { path, .. }, _) if request.kind != PickKind::Save => Picked::Paths(vec![path]),
            (Answer::Saved { path, filter }, _) => {
                let unchanged = asked_name.as_deref().is_some_and(|name| path.file_name().and_then(|name| name.to_str()) == Some(name));
                let filter = filter.or(asked_filter.filter(|_| from_panel && unchanged));
                // The name a second panel was opened with is the one its answer left alone or changed.
                // The fallback chooser shows the request's name (`stand_in`), so its answer is settled against that, by
                // the policy it opened with (`collect_chooser_answers`).
                // A portal panel reports a settled path only when it was opened under the picked-type
                // policy, so that path holds even if the policy changed while the panel was open. The
                // portal has already given that path its suffix, so the suggested extension does not apply.
                // The macOS sheet reports one, under any policy, for an extension it changed only in part. It
                // reports the answered path for one it returned in another spelling: the name has the type's
                // extension then, and only the lowercase step applies. The path the in-app chooser settled holds as it
                // is, also when it is the answered one: a second lowercase step could name another file.
                let policy = self.request_extension_policy(&request);
                let settled = match (settled_portal_path, asked_name.filter(|_| from_panel)) {
                    (Some(settled), _) if from_panel && settled == path => Self::respelled_save_path(policy, settled),
                    (Some(settled), _) => settled,
                    (None, Some(name)) => {
                        let asked = PickRequest { file_name: Some(name), ..request.clone() };
                        Self::settled_save_path(policy, &path, &asked, filter)
                    }
                    // Compare with the name given to the Windows panel, which omits a simple lowercase
                    // extension when file types are offered.
                    (None, None) if cfg!(windows) && from_panel && !in_document_portal(&path) => {
                        let asked = PickRequest { file_name: self.file_dialog(&request, None).file_name, ..request.clone() };
                        Self::settled_save_path_with(policy, &path, &asked, filter, ExtensionCase::Unicode)
                    }
                    (None, None) => Self::settled_save_path(policy, &path, &request, filter),
                };
                // Only a native panel's answer comes from the portal; a forced answer and the
                // in-app chooser's are settled as before, without a panel the caller did not ask for.
                // A later panel can only suggest a UTF-8 name; any other name keeps the answered one.
                let suggestable = settled.file_name().is_some_and(|n| n.to_str().is_some());
                let settled = if from_panel && !suggestable && in_document_portal(&path) { path.clone() } else { settled };
                if from_panel && settled != path && in_document_portal(&path) {
                    self.ask_again(id, request, bytes, &path, &settled, filter);
                    return None;
                }
                let unasked = unasked || path != settled && !same_entry(&path, &settled);
                let mut asks = self.replace_guard == ReplaceGuard::AskWhenUnasked && unasked;
                let mut created = None;
                // A link that leads to no file is asked about as well.
                if unasked && std::fs::symlink_metadata(&settled).is_err() {
                    // Another program can create the file after this check, so the write never replaces one: a file
                    // that is there by then gets the question too, or fails the save where the guard never asks.
                    created = bytes.as_deref().map(|bytes| (self.create_file)(&settled, bytes));
                    asks &= matches!(&created, Some(Err(e)) if e.kind() == std::io::ErrorKind::AlreadyExists);
                }
                if asks {
                    let question = ReplaceQuestion { answered: path, settled, file_type: filter };
                    let pending = Pending { awaiting_replace: Some(question.clone()), ..Pending::new(request, bytes) };
                    return lock(&self.inner).wait_again(id, pending).then_some(question);
                }
                left_unasked = unasked && bytes.is_none();
                if created.is_some() {
                    // Written, or failed: `complete` has nothing left to write.
                    bytes = None;
                }
                match created.map_or(Ok(()), |result| written(result, &settled)) {
                    Err(e) => Picked::Failed(e.to_string()),
                    Ok(()) => Picked::Saved { path: settled, file_type: filter },
                }
            }
            (Answer::Paths(paths), _) if paths.is_empty() => Picked::Cancelled,
            (Answer::Paths(mut paths), _) => {
                if request.kind == PickKind::Save && paths.len() == 1 {
                    let path = paths.remove(0);
                    let settled = Self::settled_save_path(self.request_extension_policy(&request), &path, &request, None);
                    if self.replace_guard == ReplaceGuard::AskWhenUnasked && Self::replaces_unasked(&path, &settled) {
                        let question = ReplaceQuestion { answered: path, settled, file_type: None };
                        let pending = Pending { awaiting_replace: Some(question.clone()), ..Pending::new(request, bytes) };
                        return lock(&self.inner).wait_again(id, pending).then_some(question);
                    }
                    Picked::Paths(vec![settled])
                } else {
                    Picked::Paths(paths)
                }
            }
            (Answer::Unavailable(why), _) => Picked::Unavailable(why),
            // A panel that answers nothing on a system without a dialog backend did not get
            // cancelled; the probe knows why.
            (Answer::Cancelled, None) if from_panel => (self.backend_problem)().map_or(Picked::Cancelled, Picked::Unavailable),
            (Answer::Cancelled | Answer::Message(_), _) => Picked::Cancelled,
        };
        self.complete(id, request, picked, bytes, left_unasked);
        None
    }

    /// Opens the Save panel of pick `id` again, in the folder of the document portal's answer
    /// `answered`, suggesting the `settled` name with its extension: the portal grants only the name
    /// its panel answered. The new panel starts on the file type picked in the last one (`picked`),
    /// so accepting its name keeps that type. The pick stays pending, and the new panel's answer
    /// settles it.
    fn ask_again(&mut self, id: PickId, request: PickRequest, bytes: Option<Vec<u8>>, answered: &Path, settled: &Path, picked: Option<usize>) {
        let mut dialog = self.file_dialog(&request, None);
        let name = settled.file_name().map(|n| n.to_string_lossy().into_owned());
        dialog.directory = answered.parent().map(Path::to_path_buf);
        dialog.file_name = name.clone();
        let asked_filter = chosen_type(&request.filters, picked);
        let hint = SaveHint { keeps_extension: true, filter: asked_filter, picked_type: self.request_extension_policy(&request).picked_type };
        let pending = Pending { asked_name: name, asked_filter, ..Pending::new(request, bytes) };
        if lock(&self.inner).wait_again(id, pending) {
            self.dialogs.ask_save(dialog, hint, id);
        }
    }

    /// Ends the pick whose replace question has been answered: the settled path on Replace,
    /// `Cancelled` otherwise. A forgotten pick has nothing to settle.
    #[cfg(feature = "ui")]
    fn settle_replace(&mut self, id: PickId, replace: bool) {
        let Some(Pending { request, forgotten: false, awaiting_replace: Some(question), bytes, .. }) = lock(&self.inner).start_settling(id) else {
            return;
        };
        let picked = if replace { Picked::Saved { path: question.settled, file_type: question.file_type } } else { Picked::Cancelled };
        self.complete(id, request, picked, bytes, false);
    }

    /// Writes a save's `bytes` to the settled path (a failed write answers `Failed` with the
    /// system's message), remembers the folder of a chosen path and queues the answer. `unasked` says
    /// that nobody was asked about the path the app is to write ([`Files::take_answer_unasked`]).
    fn complete(&self, id: PickId, request: PickRequest, picked: Picked, bytes: Option<Vec<u8>>, unasked: bool) {
        let picked = match (picked, bytes) {
            (Picked::Saved { path, file_type }, Some(bytes)) => match written((self.write_file)(&path, &bytes), &path) {
                Ok(()) => Picked::Saved { path, file_type },
                Err(e) => Picked::Failed(e.to_string()),
            },
            (picked, _) => picked,
        };
        let mut inner = lock(&self.inner);
        if matches!(picked, Picked::Paths(_) | Picked::Saved { .. })
            && let Some(first) = picked.first_path()
        {
            let folder = if request.kind == PickKind::Folder { Some(first.as_path()) } else { first.parent() };
            if let Some(folder) = folder.filter(|f| !f.as_os_str().is_empty()) {
                inner.last_folder.insert(request.purpose.clone(), folder.to_path_buf());
            }
        }
        // Nothing takes the answer of a pick forgotten while its file was written.
        if inner.end_settling(id) {
            if unasked {
                inner.unasked.insert(id);
            }
            inner.answered.push_back(PickAnswer { id, request, picked });
        }
    }
}

impl FileService {
    /// Allocates the ticket of `request`, counts it pending and queues it for the panels; a save's
    /// `bytes` wait in the pending entry for the settled path.
    // new: ticket allocation and queueing on `Dialogs::ask`
    fn ask(&self, request: PickRequest, bytes: Option<Vec<u8>>) -> PickId {
        let id = {
            let mut inner = lock(&self.inner);
            inner.next += 1;
            let id = PickId(inner.next);
            let pending = Pending::new(request.clone(), bytes);
            inner.pending.insert(id, pending);
            id
        };
        // The panels gone (the app is shutting down) leaves the ticket unanswered.
        let _ = self.to_panels.send((id, request));
        self.wake.wake();
        id
    }
}

impl Files for FileService {
    fn pick(&self, request: PickRequest) -> PickId {
        self.ask(request, None)
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        self.take_answer_unasked(id).map(|(picked, _)| picked)
    }

    fn take_answer_unasked(&self, id: PickId) -> Option<(Picked, bool)> {
        let mut inner = lock(&self.inner);
        let at = inner.answered.iter().position(|a| a.id == id)?;
        let unasked = inner.unasked.remove(&id);
        inner.answered.remove(at).map(|a| (a.picked, unasked))
    }

    // A ticket still pending stays in `pending`, marked: its panel may be on screen, `finish` drops the answer it gives
    // later, and the next pump closes its portal Save, its chooser or its replace prompt (`cancel_forgotten`,
    // `collect_chooser_answers`, `collect_prompt_answers`).
    fn forget(&self, id: PickId) {
        let mut inner = lock(&self.inner);
        if let Some(pending) = inner.pending.get_mut(&id) {
            pending.forgotten = true;
        }
        inner.settling = inner.settling.filter(|settling| *settling != id);
        inner.answered.retain(|a| a.id != id);
        inner.unasked.remove(&id);
        inner.actions.remove(&id);
    }

    fn take_action(&self, id: PickId) -> Option<PickedAction> {
        lock(&self.inner).actions.remove(&id)
    }

    // Tickets count up, so the smallest id is the oldest: the pick on screen. A forgotten pick whose panel was set
    // aside no longer holds the queue, so the pick shown beside it (a Save sheet on macOS) comes first; the set-aside
    // pick is reported only when nothing else is pending, since its panel may still be up.
    fn pending_pick(&self) -> Option<PendingPick> {
        let inner = lock(&self.inner);
        let (_, pending) = inner.pending.iter().min_by_key(|(id, pending)| (pending.set_aside, **id))?;
        Some(PendingPick { request: pending.request.clone(), sheet: pending.sheet })
    }

    // pc: apps/photocraft/src/services.rs:359 write_atomic (read is plain `std::fs::read`)
    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        std::fs::read(path).map_err(|e| file_error(e, path))
    }

    // A desktop app has no host page: every intent writes the path, and no page took the bytes.
    fn write(&self, path: &Path, bytes: &[u8], _intent: WriteIntent) -> Result<bool, FileError> {
        written((self.write_file)(path, bytes), path)?;
        Ok(false)
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    /// Queues a Save pick, then writes `bytes` to the settled path and answers `Saved` or
    /// `Failed`.
    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId {
        self.ask(request, Some(bytes))
    }

    fn can_pick(&self) -> bool {
        true
    }

    fn browser_saves(&self) -> bool {
        false
    }

    fn last_folder(&self, purpose: &str) -> Option<PathBuf> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).last_folder.get(purpose).cloned()
    }

    /// Answers the next pick with `picked` instead of showing a panel, through the settling a native answer passes.
    /// `Picked::Contents`, `Failed` and `Downloaded` have no `Answer` form: they are `Err(FileError::Unsupported)`.
    fn answer_next(&self, picked: Picked) -> Result<(), FileError> {
        let answer = match picked {
            Picked::Paths(paths) => Answer::Paths(paths),
            Picked::Saved { path, .. } => Answer::Saved { path, filter: None },
            Picked::Cancelled => Answer::Cancelled,
            Picked::Unavailable(why) => Answer::Unavailable(why),
            // A native service reads paths; it has no file contents to hand over, and a write's
            // outcome is its own to report.
            Picked::Contents(_) | Picked::Failed(_) | Picked::Downloaded(_) => return Err(FileError::Unsupported),
        };
        lock(&self.inner).forced.push_back(answer);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod service_tests {
    //! Behaviour tests with `Dialogs::set_override` standing in for the panels.

    use craft_ui::testing::trial;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft_host::Picked;
    use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

    use super::*;
    use crate::Request;

    fn scratch_dir(tag: &str) -> craft_testkit::TempDir {
        craft_testkit::TempDir::new(tag).expect("scratch dir")
    }

    struct NoWindow;

    impl HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    impl HasDisplayHandle for NoWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    const NONE: Option<&NoWindow> = None;

    type Log = Rc<RefCell<Vec<Request>>>;

    /// A service whose panels answer each request with the next of `answers`, recording the requests.
    fn service_with(answers: Vec<Answer>) -> (FileService, FilePanels, Log) {
        let (service, mut panels) = FileService::new(Wake::none());
        panels.backend_problem = || None;
        // Not the machine the tests run on: a test that wants the sandbox sets `sandboxed` itself.
        panels.sandboxed = || false;
        let log: Log = Rc::default();
        let seen = log.clone();
        let mut answers = answers.into_iter();
        panels.dialogs.set_override(Some(Box::new(move |request| {
            seen.borrow_mut().push(request.clone());
            answers.next().unwrap_or(Answer::Cancelled)
        })));
        (service, panels, log)
    }

    /// Simulates the native worker's reply, including name information that overrides cannot supply.
    fn service_with_panel_answers(answers: Vec<DialogAnswer>) -> (FileService, FilePanels, Log) {
        let (service, mut panels, log) = service_with(Vec::new());
        let seen = log.clone();
        let mut answers = answers.into_iter();
        panels.dialogs.set_custom(move |request, reply| {
            seen.borrow_mut().push(request);
            reply.send(answers.next().expect("a native reply for each request"));
            crate::native::Shown::default()
        });
        (service, panels, log)
    }

    fn answered(service: &FileService, id: PickId) -> Picked {
        service.take_answer(id).expect("answered")
    }

    // An answer nobody takes does not block another ticket; a forgotten ticket's answer, early or
    // late, never shows up.
    #[trial]
    fn an_orphaned_answer_blocks_no_other_pick() {
        let (service, mut panels, _) = service_with(vec![Answer::Cancelled, Answer::Paths(vec![PathBuf::from("/x/b.png")]), Answer::Cancelled]);
        let orphan = service.pick(PickRequest::open("a"));
        let wanted = service.pick(PickRequest::open("b"));
        let late = service.pick(PickRequest::open("c"));
        service.forget(late);
        panels.pump(NONE);
        assert_eq!(answered(&service, wanted), Picked::Paths(vec![PathBuf::from("/x/b.png")]));
        assert!(service.take_answer(late).is_none());
        service.forget(orphan);
        assert!(service.take_answer(orphan).is_none());
    }

    /// Picks `answer` as a Save suggesting `png`, pumps, and returns the settled answer.
    fn saved_as(service: &FileService, panels: &mut FilePanels, policy: ExtensionPolicy) -> Picked {
        panels.set_extension_policy(policy);
        let id = service.pick(PickRequest::save("export").suggested_extension("png"));
        panels.pump(NONE);
        answered(service, id)
    }

    // Lowercasing and adding the suggested extension are separate steps; another known extension
    // is kept, and a policy that does neither keeps the typed name.
    #[trial]
    fn a_saved_path_is_settled_by_the_extension_policy() {
        let typed = |name: &str| Answer::Saved { path: PathBuf::from(name), filter: None };
        let (service, mut panels, _) = service_with(vec![
            typed("/x/Photo.PNG"),
            typed("/x/Photo"),
            typed("/x/Photo.JPG"),
            typed("/x/Photo.PNG"),
            typed("/x/Photo"),
            typed("/x/Photo.PNG"),
            typed("/x/Photo"),
        ]);
        let path = |p: &str| Picked::Saved { path: PathBuf::from(p), file_type: None };
        let both = ExtensionPolicy { lowercase: true, add_suggested: true, picked_type: false };
        assert_eq!(saved_as(&service, &mut panels, both), path("/x/Photo.png"), "only the extension is lowercased");
        assert_eq!(saved_as(&service, &mut panels, both), path("/x/Photo.png"), "a bare name gets the suggested extension");
        assert_eq!(saved_as(&service, &mut panels, both), path("/x/Photo.jpg"), "another known extension is kept, lowercased");
        let neither = ExtensionPolicy::AS_TYPED;
        assert_eq!(saved_as(&service, &mut panels, neither), path("/x/Photo.PNG"));
        assert_eq!(saved_as(&service, &mut panels, neither), path("/x/Photo"));
        let add_only = ExtensionPolicy { lowercase: false, add_suggested: true, picked_type: false };
        assert_eq!(saved_as(&service, &mut panels, add_only), path("/x/Photo.PNG"), "adding does not lowercase");
        assert_eq!(saved_as(&service, &mut panels, add_only), path("/x/Photo.png"));
    }

    #[trial]
    fn a_document_save_policy_leaves_export_names_as_typed() {
        let typed = || Answer::Saved { path: "/scratch/drawing.svg.vectorcraft".into(), filter: Some(1) };
        let (service, panels, log) = service_with(vec![typed(), typed()]);
        let mut panels = panels
            .extension_policy(ExtensionPolicy::AS_TYPED)
            .extension_policy_for("document", ExtensionPolicy { lowercase: false, add_suggested: false, picked_type: true });
        for (purpose, expected, picked_type) in
            [("document", "/scratch/drawing.svg.pdf", true), ("export", "/scratch/drawing.svg.vectorcraft", false)]
        {
            let request =
                PickRequest::save(purpose).file_name("drawing.svg.vectorcraft").filter("VectorCraft", &["vectorcraft"]).filter("PDF", &["pdf"]);
            let id = service.pick(request);
            panels.pump(NONE);
            assert_eq!(answered(&service, id), Picked::Saved { path: expected.into(), file_type: Some(1) });
            assert_eq!(save_panel(&log, &panels, log.borrow().len() - 1).2.picked_type, picked_type);
        }
    }

    /// The Save dialog of a logged request: its folder, its suggested name, and how it is shown.
    fn save_panel(log: &Log, panels: &FilePanels, at: usize) -> (Option<PathBuf>, Option<String>, SaveHint) {
        let hint = panels.dialogs.hints_shown.get(at).copied().unwrap_or_else(|| panic!("no hint at {at}"));
        match log.borrow().get(at) {
            Some(Request::File(d)) => (d.directory.clone(), d.file_name.clone(), hint),
            other => panic!("no Save panel at {at}: {other:?}"),
        }
    }

    // The document portal places only the name its panel answered in the picked folder, so a
    // name the policy would change is asked for again there, extension shown, and the second answer
    // settles the pick. A look-alike path outside the portal is settled at once.
    #[trial]
    fn a_document_portal_answer_is_asked_for_again_instead_of_renamed() {
        for portal in ["/run/user/1000/doc/a1b2c3d4", "/run/flatpak/doc/a1b2c3d4"] {
            let folder = PathBuf::from(portal);
            let (service, mut panels, log) = service_with(vec![
                Answer::Saved { path: folder.join("poster"), filter: None },
                Answer::Saved { path: folder.join("poster.png"), filter: None },
            ]);
            let id = service.pick(PickRequest::save("export").suggested_extension("png"));
            panels.pump(NONE);
            assert_eq!(answered(&service, id), Picked::Saved { path: folder.join("poster.png"), file_type: None });
            assert_eq!(log.borrow().len(), 2, "the Save panel opens again");
            let shown = SaveHint { keeps_extension: true, picked_type: true, ..SaveHint::default() };
            assert_eq!(save_panel(&log, &panels, 1), (Some(folder.clone()), Some("poster.png".into()), shown));
            assert_eq!(save_panel(&log, &panels, 0).2, SaveHint { picked_type: true, ..SaveHint::default() });
        }

        let folder = PathBuf::from("/run/user/1000/doc/a1b2c3d4");
        // PDF picked with the PNG name left alone, then PNG picked again in the second panel with its
        // PDF name left alone: each panel's own name is the one left alone.
        let saved = |name: &str, filter| Answer::Saved { path: folder.join(name), filter: Some(filter) };
        let (service, mut panels, log) = service_with(vec![saved("Untitled-1.png", 1), saved("Untitled-1.pdf", 0), Answer::Cancelled]);
        let id = service.pick(PickRequest::save("export").file_name("Untitled-1.png").filter("PNG", &["png"]).filter("PDF", &["pdf"]));
        panels.pump(NONE);
        assert_eq!(save_panel(&log, &panels, 1).1.as_deref(), Some("Untitled-1.pdf"), "the picked type's extension");
        assert_eq!(save_panel(&log, &panels, 1).2.filter, Some(1), "the panel starts on the type picked");
        assert_eq!(save_panel(&log, &panels, 2).1.as_deref(), Some("Untitled-1.png"));
        assert_eq!(save_panel(&log, &panels, 2).2.filter, Some(0));
        assert_eq!(answered(&service, id), Picked::Cancelled, "Cancel in a later panel ends the pick");

        // Accepting the name a later panel suggests settles the pick: an extension with a dot in it
        // (`tar.gz`) is compared whole, so it is not added again.
        let (service, mut panels, log) = service_with(vec![saved("backup", 0), saved("backup.tar.gz", 0)]);
        let id = service.pick(PickRequest::save("export").filter("Archive", &["tar.gz"]).filter("Zip", &["zip"]));
        panels.pump(NONE);
        assert_eq!(answered(&service, id), Picked::Saved { path: folder.join("backup.tar.gz"), file_type: Some(0) });
        assert_eq!(log.borrow().len(), 2);

        // Two types that list the same extension: the later panel starts on the one picked, not on
        // the first that lists the name's extension.
        let (service, mut panels, log) = service_with(vec![saved("poster", 1), saved("poster.png", 1)]);
        let id = service.pick(PickRequest::save("export").filter("PNG", &["png"]).filter("PNG, web", &["png"]));
        panels.pump(NONE);
        assert_eq!(save_panel(&log, &panels, 1).2.filter, Some(1));
        assert_eq!(answered(&service, id), Picked::Saved { path: folder.join("poster.png"), file_type: Some(1) });

        // A name that is not UTF-8 cannot be suggested in a later panel, so the name the panel
        // answered is kept as it is.
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let typed = folder.join(std::ffi::OsStr::from_bytes(b"poster\xff"));
            let (service, mut panels, log) = service_with(vec![Answer::Saved { path: typed.clone(), filter: None }]);
            let id = service.pick(PickRequest::save("export").suggested_extension("png"));
            panels.pump(NONE);
            assert_eq!(answered(&service, id), Picked::Saved { path: typed, file_type: None });
            assert_eq!(log.borrow().len(), 1, "no second panel");
        }

        // A forced answer is settled without opening a panel.
        let (service, mut panels, log) = service_with(vec![]);
        assert_eq!(service.answer_next(Picked::Saved { path: folder.join("poster"), file_type: None }), Ok(()));
        let id = service.pick(PickRequest::save("export").suggested_extension("png"));
        panels.pump(NONE);
        assert_eq!(answered(&service, id), Picked::Saved { path: folder.join("poster.png"), file_type: None });
        assert!(log.borrow().is_empty());

        let outside = PathBuf::from("/home/me/run/user/1000/doc/a1b2c3d4");
        let (service, mut panels, log) = service_with(vec![Answer::Paths(vec![outside.join("poster")])]);
        let id = service.pick(PickRequest::save("export").suggested_extension("png"));
        panels.pump(NONE);
        assert_eq!(answered(&service, id), Picked::Paths(vec![outside.join("poster.png")]));
        assert_eq!(log.borrow().len(), 1);
    }

    // In a sandbox the first Save panel shows the whole name, extension included, so a name left alone
    // is granted as it is and no second panel opens; only an edited extension asks again.
    #[trial]
    fn a_sandboxed_save_panel_shows_the_whole_name_and_asks_again_only_for_an_edited_extension() {
        let folder = PathBuf::from("/run/user/1000/doc/a1b2c3d4");
        let (service, mut panels, log) = service_with(vec![Answer::Saved { path: folder.join("poster.png"), filter: Some(0) }]);
        panels.sandboxed = || true;
        let id = service.pick(PickRequest::save("export").file_name("poster.png").suggested_extension("png").filter("PNG", &["png"]));
        panels.pump(NONE);
        assert_eq!(answered(&service, id), Picked::Saved { path: folder.join("poster.png"), file_type: Some(0) });
        assert_eq!(log.borrow().len(), 1, "the name left alone needs no second panel");
        assert_eq!(save_panel(&log, &panels, 0).2, SaveHint { keeps_extension: true, picked_type: true, ..SaveHint::default() });

        // The extension edited to one no type lists gets the type's extension: asked again.
        let (service, mut panels, log) = service_with(vec![
            Answer::Saved { path: folder.join("poster.xyz"), filter: Some(0) },
            Answer::Saved { path: folder.join("poster.xyz.png"), filter: Some(0) },
        ]);
        panels.sandboxed = || true;
        let id = service.pick(PickRequest::save("export").file_name("poster.png").filter("PNG", &["png"]));
        panels.pump(NONE);
        assert_eq!(log.borrow().len(), 2);
        assert_eq!(answered(&service, id), Picked::Saved { path: folder.join("poster.xyz.png"), file_type: Some(0) });

        // An Open is not a Save: its dialog is shown as asked.
        let (service, mut panels, log) = service_with(vec![Answer::Cancelled]);
        panels.sandboxed = || true;
        service.pick(PickRequest::open("import"));
        panels.pump(NONE);
        assert_eq!(log.borrow().len(), 1);
        assert_eq!(panels.dialogs.hints_shown, vec![SaveHint::default()]);
    }

    // The name a second native panel was opened with settles only that panel's answer. When the
    // fallback chooser answers instead, it shows the request's name, so its answer is settled
    // against that name: PDF picked with `Untitled.png` left alone gives `Untitled.pdf`.
    #[trial]
    fn a_chooser_answer_is_settled_against_the_request_name_not_the_reopened_panel_name() {
        let (service, panels, _) = service_with(vec![]);
        // Only the name is checked here, so an existing `/x/Untitled.pdf` asks nothing.
        let mut panels = panels.replace_guard(ReplaceGuard::Never);
        let id = service.pick(PickRequest::save("export").file_name("Untitled.png").filter("PNG", &["png"]).filter("PDF", &["pdf"]));
        if let Some(pending) = lock(&panels.inner).pending.get_mut(&id) {
            pending.asked_name = Some("Untitled.pdf".into());
        }
        let answer = Answer::Saved { path: PathBuf::from("/x/Untitled.png"), filter: Some(1) };
        assert_eq!(panels.finish(id, answer, false), None);
        assert_eq!(answered(&service, id), Picked::Saved { path: PathBuf::from("/x/Untitled.pdf"), file_type: Some(1) });
    }

    // Answers in the document portal's mount, by-app folders included, are told from other paths.
    #[trial]
    fn document_portal_paths_are_told_from_others() {
        assert!(in_document_portal(Path::new("/run/user/1000/doc/a1b2/poster.pdf")));
        assert!(in_document_portal(Path::new("/var/run/user/1000/doc/by-app/org.example.App/a1b2/poster.pdf")));
        assert!(in_document_portal(Path::new("/run/flatpak/doc/a1b2/poster.pdf")));
        assert!(!in_document_portal(Path::new("/run/user/1000/doc/poster.pdf")), "a file needs a document folder");
        assert!(!in_document_portal(Path::new("/run/user/me/doc/a1b2/poster.pdf")), "the user id is a number");
        assert!(!in_document_portal(Path::new("/home/me/run/user/1000/doc/a1b2/poster.pdf")));
        assert!(!in_document_portal(Path::new("run/user/1000/doc/a1b2/poster.pdf")));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let raw = |bytes: &[u8]| PathBuf::from(std::ffi::OsStr::from_bytes(bytes));
            assert!(in_document_portal(&raw(b"/run/user/1000/doc/a1b2/poster\xff.pdf")), "a name that is not UTF-8");
            assert!(!in_document_portal(&raw(b"/run/user/1000/doc/a1b2/\xff/../")), "a parent component is not a name");
        }
    }

    // A forced answer answers the next pick with no panel, through the same settling: the folder
    // is remembered and a Save gets the extension policy. The pick after it reaches the panel, and
    // a forced cancel stays a cancel on a system without a dialog backend.
    #[trial]
    fn a_forced_answer_answers_the_next_pick_without_a_panel() {
        let (service, mut panels, log) = service_with(vec![]);
        let dir = PathBuf::from("/x/forced");
        assert_eq!(service.answer_next(Picked::Paths(vec![dir.join("a.pdf")])), Ok(()));
        let forced = service.pick(PickRequest::open("document"));
        panels.pump(NONE);
        assert_eq!(answered(&service, forced), Picked::Paths(vec![dir.join("a.pdf")]));
        assert!(log.borrow().is_empty(), "no request reached a panel");
        assert!(service.pending_pick().is_none());
        assert_eq!(service.last_folder("document"), Some(dir.clone()));

        let shown = service.pick(PickRequest::open("document"));
        panels.pump(NONE);
        assert_eq!(log.borrow().len(), 1, "the next pick reaches the panel");
        assert_eq!(answered(&service, shown), Picked::Cancelled);

        assert_eq!(service.answer_next(Picked::Paths(vec![dir.join("Report")])), Ok(()));
        let saved = service.pick(PickRequest::save("export").suggested_extension("pdf"));
        panels.pump(NONE);
        assert_eq!(answered(&service, saved), Picked::Paths(vec![dir.join("Report.pdf")]), "the extension policy completes it");
        assert_eq!(log.borrow().len(), 1);

        panels.backend_problem = || Some("no dialog backend".into());
        assert_eq!(service.answer_next(Picked::Cancelled), Ok(()));
        let cancelled = service.pick(PickRequest::open("document"));
        panels.pump(NONE);
        assert_eq!(answered(&service, cancelled), Picked::Cancelled);
        assert_eq!(service.answer_next(Picked::Contents(vec![])), Err(FileError::Unsupported));
    }

    // The panel asked about the file it answered; the extension change can name another existing
    // file, and that one is asked about here. Cancel ends the pick; an answer the panel already
    // asked about is not asked again.
    #[trial]
    fn a_replace_the_panel_did_not_ask_about_is_asked_here() {
        let scratch = scratch_dir("craft-dialogs-replace");
        let dir = scratch.path();
        std::fs::write(dir.join("Photo.png"), b"old").expect("existing file");
        let typed = |name: &str| Answer::Saved { path: dir.join(name), filter: None };
        let typed_as_png = Answer::Saved { path: dir.join("Photo"), filter: Some(0) };
        let (service, mut panels, log) = service_with(vec![
            typed("Photo"),
            Answer::Message(MessageResult::Cancel),
            typed("Photo.png"),
            typed_as_png,
            Answer::Message(MessageResult::Ok),
        ]);

        let bare = service.pick(PickRequest::save("export").suggested_extension("png"));
        panels.pump(NONE);
        assert_eq!(answered(&service, bare), Picked::Cancelled, "Cancel on the question ends the pick");
        assert_eq!(log.borrow().len(), 2, "the save panel, then the question");

        let asked = service.pick(PickRequest::save("export").suggested_extension("png"));
        panels.pump(NONE);
        assert_eq!(answered(&service, asked), Picked::Saved { path: dir.join("Photo.png"), file_type: None });
        assert_eq!(log.borrow().len(), 3, "no question for a path the panel asked about");

        let by_type = service.pick(PickRequest::save("export").filter("PNG", &["png"]));
        panels.pump(NONE);
        assert_eq!(
            answered(&service, by_type),
            Picked::Saved { path: dir.join("Photo.png"), file_type: Some(0) },
            "the picked type's rename names an existing file: asked, and the type is kept"
        );
        assert_eq!(log.borrow().len(), 5, "the save panel, then the question");
    }

    // Another program creates the file after the check found none: the save asks before it replaces that file, under a
    // name the panel did not show (an added extension) and under the in-app chooser's own name. Cancel keeps the file.
    #[trial]
    fn a_file_created_after_the_check_is_not_replaced_without_the_question() {
        let scratch = scratch_dir("craft-dialogs-late-file");
        let dir = scratch.path();
        let late = |panels: &mut FilePanels| {
            panels.create_file = |path, bytes| {
                std::fs::write(path, b"theirs")?;
                craft_atomic::write_new(path, bytes)
            };
        };
        for (choice, kept) in [(MessageResult::Cancel, &b"theirs"[..]), (MessageResult::Ok, &b"ours"[..])] {
            let replaced = choice == MessageResult::Ok;
            let path = dir.join(if replaced { "Replaced.png" } else { "Kept.png" });
            let saved = if replaced { Picked::Saved { path: path.clone(), file_type: None } } else { Picked::Cancelled };

            let typed = Answer::Saved { path: path.with_extension(""), filter: None };
            let (service, mut panels, log) = service_with(vec![typed, Answer::Message(choice.clone())]);
            late(&mut panels);
            let id = service.save(PickRequest::save("export").suggested_extension("png"), b"ours".to_vec());
            panels.pump(NONE);
            assert_eq!(log.borrow().len(), 2, "the save panel, then the question");
            assert_eq!(answered(&service, id), saved);
            assert_eq!(std::fs::read(&path).expect("the file is there"), kept);

            std::fs::remove_file(&path).expect("the path is free again");
            let (service, mut panels, _) = service_with(vec![]);
            late(&mut panels);
            let id = service.save(PickRequest::save("export"), b"ours".to_vec());
            let answer = Answer::Saved { path: path.clone(), filter: None };
            let question = panels.settle(id, answer.into(), false, true).expect("the chooser's path is asked about");
            assert_eq!(question.settled, path);
            assert_eq!(panels.finish(id, Answer::Message(choice), false), None);
            assert_eq!(answered(&service, id), saved);
            assert_eq!(std::fs::read(&path).expect("the file is there"), kept);
        }
    }

    // Where the guard never asks, a file that another program creates after the check found none fails the save, and stays
    // as it is.
    #[trial]
    fn a_file_created_after_the_check_fails_a_save_that_never_asks() {
        let scratch = scratch_dir("craft-dialogs-late-file-never-asks");
        let path = scratch.path().join("Kept.png");
        let (service, panels, log) = service_with(vec![Answer::Saved { path: path.with_extension(""), filter: None }]);
        let mut panels = panels.replace_guard(ReplaceGuard::Never);
        panels.create_file = |path, bytes| {
            std::fs::write(path, b"theirs")?;
            craft_atomic::write_new(path, bytes)
        };
        let id = service.save(PickRequest::save("export").suggested_extension("png"), b"ours".to_vec());
        panels.pump(NONE);
        assert_eq!(log.borrow().len(), 1, "the save panel, and no question");
        let picked = answered(&service, id);
        assert!(matches!(picked, Picked::Failed(_)), "{picked:?}");
        assert_eq!(std::fs::read(&path).expect("the file is there"), b"theirs");
    }

    // The Save panel answers a free name, and another program creates the file before the answer is settled: the panel did
    // not ask about it, so the question does. Cancel keeps the file.
    #[trial]
    fn a_file_created_after_the_panel_closed_is_asked_about() {
        let scratch = scratch_dir("craft-dialogs-late-answer");
        let path = scratch.path().join("Late.png");
        for writes in [false, true] {
            for choice in [MessageResult::Cancel, MessageResult::Ok] {
                let _ = std::fs::remove_file(&path);
                let (service, mut panels, _) = service_with(Vec::new());
                let questions = Rc::new(Cell::new(0));
                let (asked, late, answer) = (questions.clone(), path.clone(), choice.clone());
                panels.dialogs.set_custom(move |request, reply| {
                    match request {
                        Request::File(_) => {
                            reply.send(Answer::Saved { path: late.clone(), filter: None });
                            std::fs::write(&late, b"theirs").expect("another program's file");
                        }
                        Request::Message(_) => {
                            asked.set(asked.get() + 1);
                            reply.send(Answer::Message(answer.clone()));
                        }
                    }
                    crate::native::Shown::default()
                });
                let request = PickRequest::save("export");
                let id = if writes { service.save(request, b"ours".to_vec()) } else { service.pick(request) };
                panels.pump(NONE);
                assert_eq!(questions.get(), 1, "writes: {writes}");
                let replaces = choice == MessageResult::Ok;
                let saved = if replaces { Picked::Saved { path: path.clone(), file_type: None } } else { Picked::Cancelled };
                assert_eq!(service.take_answer_unasked(id), Some((saved, false)), "the question asked about the file");
                let kept = if writes && replaces { &b"ours"[..] } else { b"theirs" };
                assert_eq!(std::fs::read(&path).expect("the file is there"), kept, "writes: {writes}");
            }
        }
    }

    // A link that leads to no file is asked about, whether it was there as the Save panel closed or appears after that: a
    // panel that follows links finds no file there. Cancel writes nothing to where it leads.
    #[cfg(unix)]
    #[trial]
    fn a_link_that_leads_to_no_file_is_asked_about() {
        let scratch = scratch_dir("craft-dialogs-link-to-nothing");
        let (path, target) = (scratch.path().join("Link.png"), scratch.path().join("Elsewhere.png"));
        for (writes, before) in [(false, false), (true, false), (false, true), (true, true)] {
            let _ = std::fs::remove_file(&path);
            if before {
                std::os::unix::fs::symlink(&target, &path).expect("the link");
            }
            let (service, mut panels, _) = service_with(Vec::new());
            let questions = Rc::new(Cell::new(0));
            let (asked, late, leads_to) = (questions.clone(), path.clone(), target.clone());
            panels.dialogs.set_custom(move |request, reply| {
                match request {
                    Request::File(_) => {
                        reply.send(Answer::Saved { path: late.clone(), filter: None });
                        if !before {
                            std::os::unix::fs::symlink(&leads_to, &late).expect("another program's link");
                        }
                    }
                    Request::Message(_) => {
                        asked.set(asked.get() + 1);
                        reply.send(Answer::Message(MessageResult::Cancel));
                    }
                }
                crate::native::Shown::default()
            });
            let request = PickRequest::save("export");
            let id = if writes { service.save(request, b"ours".to_vec()) } else { service.pick(request) };
            panels.pump(NONE);
            assert_eq!(questions.get(), 1, "writes: {writes}, before: {before}");
            assert_eq!(answered(&service, id), Picked::Cancelled, "writes: {writes}, before: {before}");
            assert!(!target.exists(), "nothing is written through the link");
            assert_eq!(std::fs::read_link(&path).expect("the link is still there"), target);
        }
    }

    // A Save answer tells the app that nobody was asked about its path while no file was there, also under a name the
    // policy completed. A path the panel asked about does not, and a forgotten answer leaves nothing behind.
    #[trial]
    fn a_save_answer_tells_that_nobody_was_asked_about_its_path() {
        let scratch = scratch_dir("craft-dialogs-unasked");
        let dir = scratch.path();
        std::fs::write(dir.join("There.png"), b"old").expect("existing file");
        for (typed, unasked) in [("Free.png", true), ("Bare", true), ("There.png", false)] {
            let (service, mut panels, log) = service_with(vec![Answer::Saved { path: dir.join(typed), filter: None }; 2]);
            let request = || PickRequest::save("export").suggested_extension("png");
            let id = service.pick(request());
            panels.pump(NONE);
            let (picked, told) = service.take_answer_unasked(id).expect("answered");
            assert!(matches!(picked, Picked::Saved { .. }), "{typed}");
            assert_eq!(told, unasked, "{typed}");

            let forgotten = service.pick(request());
            panels.pump(NONE);
            assert_eq!(lock(&service.inner).unasked.contains(&forgotten), unasked, "{typed}");
            service.forget(forgotten);
            assert!(lock(&service.inner).unasked.is_empty(), "{typed}: forgotten");
            assert_eq!(log.borrow().len(), 2, "{typed}: two save panels and no question");
        }
    }

    // The owner forgets a save while its file is created: no question is asked about a file that is there by then, and
    // nothing is answered for the ticket.
    #[trial]
    fn a_save_forgotten_while_it_is_written_is_neither_asked_about_nor_answered() {
        thread_local! {
            static OWNER: RefCell<Option<(Rc<FileService>, PickId)>> = const { RefCell::new(None) };
        }
        fn forget() {
            let (service, id) = OWNER.take().expect("one save is written");
            service.forget(id);
        }
        let scratch = scratch_dir("craft-dialogs-forgotten-write");
        let path = scratch.path().join("New.png");
        for (create, kept) in [
            ((|path, bytes| craft_atomic::write_new(path, bytes).inspect(|()| forget())) as fn(&Path, &[u8]) -> std::io::Result<()>, &b"ours"[..]),
            (
                |path, bytes| {
                    forget();
                    std::fs::write(path, b"theirs")?;
                    craft_atomic::write_new(path, bytes)
                },
                &b"theirs"[..],
            ),
        ] {
            let (service, mut panels, log) = service_with(vec![Answer::Saved { path: path.with_extension(""), filter: None }]);
            let service = Rc::new(service);
            panels.create_file = create;
            let id = service.save(PickRequest::save("export").suggested_extension("png"), b"ours".to_vec());
            OWNER.set(Some((service.clone(), id)));
            panels.pump(NONE);
            assert_eq!(log.borrow().len(), 1, "the save panel and no question");
            assert!(service.pending_pick().is_none(), "nothing waits for the forgotten save");
            assert_eq!(service.take_answer(id), None);
            assert_eq!(std::fs::read(&path).expect("the file is there"), kept);
            std::fs::remove_file(&path).expect("the path is free again");
        }
    }

    // A path nothing asked about and no file at it: the save creates the file, and a failed one answers `Failed`.
    #[trial]
    fn a_save_nothing_asked_about_creates_its_file() {
        let scratch = scratch_dir("craft-dialogs-new-file");
        let dir = scratch.path();
        let typed = |name: PathBuf| Answer::Saved { path: name, filter: None };
        let (service, mut panels, log) = service_with(vec![typed(dir.join("New")), typed(dir.join("missing").join("New"))]);
        let request = || PickRequest::save("export").suggested_extension("png");

        let created = service.save(request(), b"ours".to_vec());
        panels.pump(NONE);
        assert_eq!(answered(&service, created), Picked::Saved { path: dir.join("New.png"), file_type: None });
        assert_eq!(std::fs::read(dir.join("New.png")).expect("the save wrote the file"), b"ours");

        let failed = service.save(request(), b"lost".to_vec());
        panels.pump(NONE);
        let failure = answered(&service, failed);
        assert!(matches!(failure, Picked::Failed(_)), "{failure:?}");
        assert_eq!(log.borrow().len(), 2, "two save panels and no question");
    }

    /// A file system whose folder flush fails, so every write is in place but reported as not flushed.
    struct NoDirSync;

    impl craft_atomic::AtomicFs for NoDirSync {
        fn create_new(&self, path: &Path, permissions: craft_atomic::NewFilePermissions) -> std::io::Result<std::fs::File> {
            craft_atomic::RealFs.create_new(path, permissions)
        }
        fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
            craft_atomic::RealFs.sync(file)
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            craft_atomic::RealFs.rename(from, to)
        }
        fn hard_link(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            craft_atomic::RealFs.hard_link(from, to)
        }
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            craft_atomic::RealFs.remove(path)
        }
        fn sync_dir(&self, _: &Path) -> std::io::Result<()> {
            Err(std::io::Error::other("folder flush failed"))
        }
        fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> std::io::Result<()> {
            craft_atomic::RealFs.set_permissions(file, perms)
        }
        #[cfg(unix)]
        fn set_group(&self, file: &std::fs::File, gid: u32) -> std::io::Result<()> {
            craft_atomic::RealFs.set_group(file, gid)
        }
    }

    // The file is in place and only the flush of its folder failed: a save that creates its file and one that replaces
    // it answer `Saved` and remember the folder, and a write without a pick succeeds.
    #[trial]
    fn a_save_that_only_misses_the_folder_flush_is_saved() {
        let replace: WriteFile = |path, bytes| craft_atomic::atomic_write_custom(&NoDirSync, craft_atomic::RenameRetry::platform(), path, bytes);
        let scratch = scratch_dir("craft-dialogs-unflushed");
        let dir = scratch.path();
        let path = dir.join("New.png");
        // The panel did not ask about the first name, which gets its extension here; it asked about the second.
        for (typed, bytes) in [("New", b"first"), ("New.png", b"again")] {
            let (mut service, mut panels, log) = service_with(vec![Answer::Saved { path: dir.join(typed), filter: None }]);
            service.write_file = replace;
            panels.write_file = replace;
            panels.create_file = |path, bytes| craft_atomic::write_new_custom(&NoDirSync, path, bytes);
            let id = service.save(PickRequest::save("export").suggested_extension("png"), bytes.to_vec());
            panels.pump(NONE);
            assert_eq!(answered(&service, id), Picked::Saved { path: path.clone(), file_type: None }, "{typed}");
            assert_eq!(std::fs::read(&path).expect("the save wrote the file"), bytes, "{typed}");
            assert_eq!(service.last_folder("export"), Some(dir.to_path_buf()), "{typed}");
            assert_eq!(log.borrow().len(), 1, "the save panel and no question");

            assert_eq!(service.write(&path, b"plain", WriteIntent::Save), Ok(false), "{typed}");
            assert_eq!(std::fs::read(&path).expect("the write replaced the file"), b"plain", "{typed}");
        }
    }

    // A save is a ticketed pick that writes: the answer names the written file once; a target
    // that cannot be written answers `Failed`, which names no path.
    #[trial]
    fn a_save_writes_the_bytes_once_and_answers_by_ticket() {
        let scratch = scratch_dir("craft-dialogs-save");
        let dir = scratch.path();
        let written = dir.join("Notes.txt");
        let unwritable = dir.join("missing").join("Notes.txt");
        let typed = |path: &PathBuf| Answer::Saved { path: path.clone(), filter: None };
        let (service, mut panels, _) = service_with(vec![typed(&written), typed(&unwritable)]);

        let saved = service.save(PickRequest::save("export"), b"hello".to_vec());
        assert!(service.pending_pick().is_some(), "the save waits for its panel");
        panels.pump(NONE);
        assert_eq!(service.take_answer(saved), Some(Picked::Saved { path: written.clone(), file_type: None }));
        assert_eq!(std::fs::read(&written).expect("the save wrote the file"), b"hello");
        assert_eq!(service.take_answer(saved), None, "an answer is read once");
        assert!(service.pending_pick().is_none());

        let failed = service.save(PickRequest::save("export"), b"lost".to_vec());
        panels.pump(NONE);
        let picked = answered(&service, failed);
        assert!(matches!(picked, Picked::Failed(_)), "{picked:?}");
        assert_eq!(picked.first_path(), None);
        assert!(!unwritable.exists());
    }

    // A forced `Saved` answer to an existing path writes the save's bytes without a panel or replace question.
    // An Open or Folder pick gets the path from a forced `Saved` answer. A forced `Paths` answer
    // to a save returns `Paths` and writes nothing. A failed write reports failure without a path.
    #[trial]
    fn a_forced_save_answer_writes_the_save_and_an_open_pick_gets_its_path() {
        let scratch = scratch_dir("craft-dialogs-forced-save");
        let dir = scratch.path();
        let written = dir.join("Out.txt");
        std::fs::write(&written, b"existing").expect("existing file");
        let (service, mut panels, log) = service_with(vec![]);
        let save_answer = Picked::Saved { path: written.clone(), file_type: None };

        assert_eq!(service.answer_next(save_answer.clone()), Ok(()));
        let saved = service.save(PickRequest::save("export"), b"replacement".to_vec());
        panels.pump(NONE);
        assert_eq!(answered(&service, saved), save_answer);
        assert_eq!(std::fs::read(&written).expect("the save wrote the file"), b"replacement");
        assert!(log.borrow().is_empty());

        for request in [PickRequest::open("document"), PickRequest::open_many("document"), PickRequest::folder("export")] {
            assert_eq!(service.answer_next(save_answer.clone()), Ok(()));
            let picked = service.pick(request);
            panels.pump(NONE);
            assert_eq!(answered(&service, picked), Picked::Paths(vec![written.clone()]));
        }

        let other = dir.join("Other");
        let settled = other.with_extension("txt");
        assert_eq!(service.answer_next(Picked::Paths(vec![other.clone()])), Ok(()));
        let paths = service.save(PickRequest::save("export").suggested_extension("txt"), b"ignored".to_vec());
        panels.pump(NONE);
        assert_eq!(answered(&service, paths), Picked::Paths(vec![settled.clone()]));
        assert!(!other.exists());
        assert!(!settled.exists());

        let unwritable = dir.join("missing").join("Out.txt");
        assert_eq!(service.answer_next(Picked::Saved { path: unwritable.clone(), file_type: None }), Ok(()));
        let failed = service.save(PickRequest::save("export"), b"lost".to_vec());
        panels.pump(NONE);
        let failure = answered(&service, failed);
        assert!(matches!(failure, Picked::Failed(_)), "{failure:?}");
        assert!(failure.first_path().is_none());
        assert!(!unwritable.exists());
        assert!(log.borrow().is_empty(), "forced answers never opened a panel");
    }

    // A closed document forgets its save: the portal Save on screen is cancelled, and the answer it
    // gives anyway is dropped without a write.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    #[trial]
    fn forgetting_a_pending_save_cancels_its_panel() {
        let scratch = scratch_dir("craft-dialogs-forgotten");
        let late = scratch.path().join("late.txt");
        let (service, mut panels) = FileService::new(Wake::none());
        panels.backend_problem = || None;
        let cancel = crate::portal::Cancel::default();
        let shown = cancel.clone();
        let replies: Rc<RefCell<Vec<crate::Reply>>> = Rc::default();
        let kept = replies.clone();
        panels.dialogs.set_custom(move |_, reply| {
            kept.borrow_mut().push(reply);
            crate::native::Shown { cancel: Some(shown.clone()) }
        });

        let id = service.save(PickRequest::save("export"), b"late".to_vec());
        panels.pump(NONE);
        assert!(!cancel.is_cancelled(), "a save still wanted stays open");
        service.forget(id);
        panels.pump(NONE);
        assert!(cancel.is_cancelled(), "the forgotten save's panel is cancelled");

        let reply = replies.borrow_mut().remove(0);
        reply.send(Answer::Saved { path: late.clone(), filter: None });
        panels.pump(NONE);
        assert!(service.take_answer(id).is_none(), "the late answer stays dropped");
        assert!(!late.exists(), "nothing is written for a forgotten save");
    }

    // A closed document forgets its save: the fallback chooser on screen closes with the next
    // pass of the host, and nothing is answered for the ticket.
    #[cfg(feature = "ui")]
    #[trial]
    fn forgetting_a_pending_save_closes_its_chooser() {
        use craft_ui::testing::Fixture;
        let (service, mut panels) = FileService::scripted(Wake::none(), []);
        let host = Rc::new(RefCell::new(craft_ui::dialog::DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let id = service.save(PickRequest::save("export").fallback(true), b"late".to_vec());
        panels.pump_with(&mut host.borrow_mut(), NONE);
        assert!(host.borrow().is_open::<FileChooser>(), "the chooser opens for the request");
        service.forget(id);
        panels.pump_with(&mut host.borrow_mut(), NONE);
        fixture.idle(2);
        panels.pump_with(&mut host.borrow_mut(), NONE);
        assert!(!host.borrow().is_open::<FileChooser>(), "the forgotten save's chooser is closed");
        assert!(service.take_answer(id).is_none());
    }

    // The same for the Replace question on the app's dialog host: the open one closes, and the one waiting behind it
    // does not open.
    #[cfg(feature = "ui")]
    #[trial]
    fn forgetting_a_pending_save_closes_its_replace_question() {
        use craft_ui::dialog::StandardPrompt;
        use craft_ui::testing::Fixture;
        let scratch = scratch_dir("craft-dialogs-forgotten-question");
        let path = scratch.path().join("Photo.png");
        std::fs::write(&path, b"old").expect("existing file");
        let typed = || Answer::Saved { path: path.with_extension(""), filter: None };
        let (service, mut panels) = FileService::scripted(Wake::none(), [typed(), typed()]);
        let host = Rc::new(RefCell::new(craft_ui::dialog::DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let save = || service.save(PickRequest::save("export").suggested_extension("png"), b"new".to_vec());
        let ids = [save(), save()];
        panels.pump_with(&mut host.borrow_mut(), NONE);
        assert_eq!((panels.open_questions().count(), panels.prompts.len()), (1, 2), "one question is open, one waits");
        for id in ids {
            service.forget(id);
        }
        panels.pump_with(&mut host.borrow_mut(), NONE);
        fixture.idle(2);
        panels.pump_with(&mut host.borrow_mut(), NONE);
        assert!(!host.borrow().is_open::<StandardPrompt>(), "the forgotten save's question is closed");
        assert!(panels.prompts.is_empty() && service.pending_pick().is_none(), "nothing waits for either save");
        assert_eq!(ids.map(|id| service.take_answer(id)), [None, None]);
        assert_eq!(std::fs::read(&path).expect("the file is there"), b"old");
    }

    /// The chooser that stands in for the native dialog of `request` after `answers`: the request it shows and the type
    /// it starts on, whether the dialog had opened, and the pick with its panels.
    #[cfg(feature = "ui")]
    fn stood_in(request: PickRequest, answers: Vec<DialogAnswer>) -> (PickRequest, Option<usize>, bool, (FileService, FilePanels, PickId)) {
        let (service, panels, _) = service_with_panel_answers(answers);
        // Only names are checked, so a file that exists by chance asks nothing.
        let mut panels = panels.replace_guard(ReplaceGuard::Never);
        let id = service.pick(request);
        panels.pump_with(&mut craft_ui::dialog::DialogHost::new(), NONE);
        let asked = panels.choosers.first().expect("a chooser stands in for the dialog");
        (asked.request.clone(), asked.file_type, asked.opened, (service, panels, id))
    }

    /// A Save panel that refused the name it was given hands over that name, its folder and its type.
    #[cfg(feature = "ui")]
    #[trial]
    fn a_refused_save_goes_on_in_the_chooser_with_its_name_folder_and_type() {
        let request =
            || PickRequest::save("export").file_name("art.svg").directory("/first").filter("SVG", &["svg"]).filter("SVG Compressed", &["svgz"]);
        let refused = |path: &str, file_type| DialogAnswer {
            answer: Answer::Unavailable("refused".into()),
            settled_portal_path: None,
            given: Some((path.into(), file_type)),
        };
        let (shown, file_type, opened, (service, mut panels, id)) = stood_in(request(), vec![refused("/chosen/logo.svgz", Some(1))]);
        assert_eq!((shown.file_name.as_deref(), shown.directory.as_deref()), (Some("logo.svgz"), Some(Path::new("/chosen"))));
        assert_eq!((file_type, opened), (Some(1), true));
        // SVG picked in the chooser with the name left alone: the name shown takes the extension.
        assert_eq!(panels.finish(id, Answer::Saved { path: "/chosen/logo.svgz".into(), filter: Some(0) }, false), None);
        assert_eq!(answered(&service, id), Picked::Saved { path: "/chosen/logo.svg".into(), file_type: Some(0) });

        // An ending no type lists is part of a name the user typed, in the panel or then in the chooser: the type's
        // extension goes after it, even when the suggestion had the same ending. Only the suggestion itself, left
        // alone, has its ending replaced. A listed ending of the suggestion stays the one that another type replaces.
        for (suggested, given, saved, file_type, settled) in [
            ("art.svg", "logo.v2", "logo.v2", 0, "logo.v2.svg"),
            ("art.v2", "logo.v2", "logo.v2", 0, "logo.v2.svg"),
            ("art.v3", "logo.v2", "final.v3", 0, "final.v3.svg"),
            ("art.v3", "logo", "final.v3", 0, "final.v3.svg"),
            ("art.v2", "art.v2", "art.v2", 0, "art.svg"),
            ("art.svg", "logo", "old.svg", 1, "old.svgz"),
            ("art.svg", "logo.v2", "old.svg", 1, "old.svgz"),
        ] {
            let folder = Path::new("/chosen");
            let given_path = folder.join(given);
            let (shown, .., (service, mut panels, id)) =
                stood_in(request().file_name(suggested), vec![refused(&given_path.to_string_lossy(), Some(0))]);
            assert_eq!(shown.file_name.as_deref(), Some(given));
            assert_eq!(panels.finish(id, Answer::Saved { path: folder.join(saved), filter: Some(file_type) }, false), None);
            let expected = Picked::Saved { path: folder.join(settled), file_type: Some(file_type) };
            assert_eq!(answered(&service, id), expected, "{saved} after {given}, suggested {suggested}");
        }

        // The document portal's folder holds only the name its panel answered.
        let (shown, ..) = stood_in(request(), vec![refused("/run/user/1000/doc/a1b2c3d4/logo", None)]);
        assert_eq!((shown.file_name.as_deref(), shown.directory.as_deref()), (Some("logo"), Some(Path::new("/first"))));

        // A dialog that never opened was given nothing: the request stands.
        let (shown, file_type, opened, _) = stood_in(request(), vec![Answer::Unavailable("no window".into()).into()]);
        assert_eq!((shown.file_name.as_deref(), shown.directory.as_deref()), (Some("art.svg"), Some(Path::new("/first"))));
        assert_eq!((file_type, opened), (None, false));
    }

    /// The second Save panel of a sandboxed app can't open: the chooser goes on with the name and the type it was to show.
    #[cfg(feature = "ui")]
    #[trial]
    fn a_reopened_panel_that_cannot_open_hands_its_name_to_the_chooser() {
        let request = PickRequest::save("export").file_name("Untitled.png").filter("PNG", &["png"]).filter("PDF", &["pdf"]);
        let first = Answer::Saved { path: "/run/user/1000/doc/a1b2c3d4/logo".into(), filter: Some(1) };
        let (shown, file_type, opened, _) = stood_in(request, vec![first.into(), Answer::Unavailable("gone".into()).into()]);
        assert_eq!((shown.file_name.as_deref(), file_type, opened), (Some("logo.pdf"), Some(1), false));

        // The service gave the second panel's name an ending no type lists, so another type still replaces it.
        let request = PickRequest::save("export").file_name("Untitled.dat").suggested_extension("dat").filter("All", &["*"]).filter("SVG", &["svg"]);
        let first = Answer::Saved { path: "/run/user/1000/doc/a1b2c3d4/logo".into(), filter: Some(0) };
        let (shown, .., (service, mut panels, id)) = stood_in(request, vec![first.into(), Answer::Unavailable("gone".into()).into()]);
        assert_eq!(shown.file_name.as_deref(), Some("logo.dat"));
        assert_eq!(panels.finish(id, Answer::Saved { path: "/s/logo.dat".into(), filter: Some(1) }, false), None);
        assert_eq!(answered(&service, id), Picked::Saved { path: "/s/logo.svg".into(), file_type: Some(1) });
    }

    // An Open or Folder panel that never answers cannot be closed from outside: once its pick is
    // forgotten, a new pick for the same purpose still shows, its answer reaches its own ticket,
    // nothing stays queued, and the stale panel's late answer is dropped (photocraft#22246).
    #[trial]
    fn a_pick_after_a_forgotten_open_or_folder_panel_still_shows() {
        for request in [PickRequest::open("image"), PickRequest::folder("export")] {
            let (service, mut panels) = FileService::new(Wake::none());
            panels.backend_problem = || None;
            let replies: Rc<RefCell<Vec<crate::Reply>>> = Rc::default();
            let kept = replies.clone();
            panels.dialogs.set_custom(move |_, reply| {
                kept.borrow_mut().push(reply);
                crate::native::Shown::default()
            });

            let stale = service.pick(request.clone());
            panels.pump(NONE);
            assert_eq!(replies.borrow().len(), 1, "the first panel shows");
            service.forget(stale);
            let again = service.pick(request.clone());
            panels.pump(NONE);
            assert_eq!(replies.borrow().len(), 2, "the new pick shows beside the stale panel");
            assert_eq!(panels.dialogs.queued(), 0, "no request is left waiting");

            let chosen = PathBuf::from("/x/chosen");
            replies.borrow_mut().remove(1).send(Answer::Paths(vec![chosen.clone()]));
            panels.pump(NONE);
            assert_eq!(answered(&service, again), Picked::Paths(vec![chosen]), "the answer reaches the new pick");

            replies.borrow_mut().remove(0).send(Answer::Paths(vec![PathBuf::from("/x/late")]));
            panels.pump(NONE);
            assert!(service.take_answer(stale).is_none(), "the stale panel's late answer is dropped");
            assert!(service.pending_pick().is_none(), "nothing is left pending");
        }
    }

    // While a forgotten Open panel is still set aside, the close gate is told about the Save that
    // shows after it (on macOS a sheet the window must not close under), not the stale Open.
    #[trial]
    fn the_pending_pick_is_the_live_one_after_a_forgotten_panel() {
        let (service, mut panels) = FileService::new(Wake::none());
        panels.backend_problem = || None;
        panels.sandboxed = || false;
        let replies: Rc<RefCell<Vec<crate::Reply>>> = Rc::default();
        let kept = replies.clone();
        panels.dialogs.set_custom(move |_, reply| {
            kept.borrow_mut().push(reply);
            crate::native::Shown::default()
        });

        let stale = service.pick(PickRequest::open("image"));
        panels.pump(NONE);
        service.forget(stale);
        assert!(service.pending_pick().is_some(), "the forgotten panel still holds the window");
        service.pick(PickRequest::save("export"));
        panels.pump(NONE);
        assert_eq!(replies.borrow().len(), 2, "the save shows beside the stale panel");
        let pending = service.pending_pick().expect("the save is pending");
        assert_eq!(pending.request.kind, PickKind::Save, "the close gate sees the save on screen");
        assert_eq!(pending.sheet, cfg!(target_os = "macos"), "a macOS save is a sheet");
    }

    // Saving over an existing `PHOTO.PNG` with Lowercase Extension on writes `PHOTO.PNG`, the
    // file the panel asked about, not a new `PHOTO.png` beside it (on a file system that tells
    // letter case apart) or a renamed one (on one that does not). A new name is still lowercased.
    #[trial]
    fn an_existing_file_keeps_its_extension_spelling() {
        let scratch = scratch_dir("craft-dialogs-existing-case");
        let dir = scratch.path();
        std::fs::write(dir.join("PHOTO.PNG"), b"old").expect("existing file");
        let typed = |name: &str| Answer::Saved { path: dir.join(name), filter: None };
        let (service, mut panels, log) = service_with(vec![typed("PHOTO.PNG"), typed("Other.PNG")]);
        let lowercase = ExtensionPolicy::default();
        let saved = |name: &str| Picked::Saved { path: dir.join(name), file_type: None };

        assert_eq!(saved_as(&service, &mut panels, lowercase), saved("PHOTO.PNG"), "the existing file is replaced");
        assert_eq!(log.borrow().len(), 1, "no second question: the panel asked about this file");
        assert_eq!(saved_as(&service, &mut panels, lowercase), saved("Other.png"), "a new file is lowercased");
    }

    #[trial]
    fn a_glob_extension_matches_the_basename() {
        let cases = [
            ("backup.tar.gz", "t?r.gz", true),
            ("backup.TaR.GZ", ".T?R.GZ", true),
            ("report.png", "jp?g", false),
            ("backup.[ab].gz", "[ab].gz", false),
            ("x.a.gz", "[ab].gz", true),
            ("x.B.gz", "[a-c].gz", true),
            ("x.d.gz", "[a-c].gz", false),
            ("x.Z.gz", "[!a-c].gz", true),
            ("x.B.gz", "[^a-c].gz", false),
            ("x.-.gz", "[a-].gz", true),
            ("x.].gz", r"[a\]].gz", true),
            ("x.t?r.gz", r"t\?r.gz", true),
            ("backup.tar.gz", r"t\?r.gz", false),
            ("backup.tar.gz", "t*.gz", true),
            ("x.t.gz", "t*.gz", true),
            ("backup.tar.gz.tmp", "t*.gz", false),
            ("x.a.gz", "[ab.gz", false),
            ("x.a.gz", "*", false),
        ];
        for (name, pattern, expected) in cases {
            assert_eq!(matches_suffix_pattern(name, pattern), expected, "{name} with pattern {pattern}");
        }
    }

    // The rename rule: the picked type decides a bare name's extension, and a typed extension wins
    // unless it is the one the panel opened with.
    #[trial]
    fn the_picked_file_type_gives_a_bare_name_its_extension_and_a_typed_extension_wins() {
        let two = [FileFilter::new("Photoshop", &["psd", "psb"]), FileFilter::new("PNG", &["png"])];
        let only = [FileFilter::new("Swatches", &["aco"])];
        let archives = [FileFilter::new("Archive", &["tar.gz"]), FileFilter::new("Zip", &["zip"])];
        let mixed = [FileFilter::new("PNG", &["*", "png"]), FileFilter::new("All files", &["*"])];
        let globbed = [FileFilter::new("Archive", &["t?r.gz", "tgz"])];
        let images = [FileFilter::new("PNG", &["png"]), FileFilter::new("JPEG", &["jpg", "jp?g"])];
        let classes = [FileFilter::new("Archive", &["[ab].gz", "tgz"])];
        // (path, opened with, filters, picked type, expected path)
        type Case<'a> = (&'a str, Option<&'a str>, &'a [FileFilter], Option<usize>, &'a str);
        let table: &[Case] = &[
            ("/s/backup", None, &globbed, Some(0), "/s/backup.tgz"),
            ("/s/backup.tar.gz", Some("backup.tar.gz"), &globbed, Some(0), "/s/backup.tar.gz"),
            ("/s/report.png", Some("report.png"), &images, Some(1), "/s/report.jpg"),
            ("/s/report.jpeg", Some("report.jpeg"), &images, Some(1), "/s/report.jpeg"),
            ("/s/x.a.gz", Some("x.a.gz"), &classes, Some(0), "/s/x.a.gz"),
            ("/s/backup.[ab].gz", Some("backup.[ab].gz"), &classes, Some(0), "/s/backup.[ab].tgz"),
            ("/s/backup", None, &archives, Some(0), "/s/backup.tar.gz"),
            ("/s/backup.TAR.gz", Some("backup.TAR.gz"), &archives, Some(0), "/s/backup.TAR.gz"),
            ("/s/backup.tar.gz", Some("backup.tar.gz"), &archives, Some(0), "/s/backup.tar.gz"),
            ("/s/my.backup.TAR.GZ", Some("my.backup.tar.gz"), &archives, Some(1), "/s/my.backup.zip"),
            ("/s/Untitled", Some("Untitled.psd"), &two, Some(1), "/s/Untitled.png"),
            ("/s/Untitled.psd", Some("Untitled.psd"), &two, Some(1), "/s/Untitled.png"),
            ("/s/art.png", Some("art.psd"), &two, Some(0), "/s/art.png"),
            ("/s/art.PSB", Some("art.psd"), &two, Some(0), "/s/art.PSB"),
            ("/s/scan.2024", None, &two, Some(1), "/s/scan.2024.png"),
            ("/s/Swatches", None, &only, None, "/s/Swatches.aco"),
            ("/s/Swatches.aco", None, &only, None, "/s/Swatches.aco"),
            ("/s/free", None, &two, None, "/s/free"),
            ("/s/free", None, &mixed, Some(0), "/s/free.png"),
            ("/s/free", None, &mixed, Some(1), "/s/free"),
        ];
        for &(path, opened, filters, picked, expected) in table {
            let chosen: &[String] = match chosen_type(filters, picked) {
                Some(at) => &filters[at].extensions,
                None => &[],
            };
            assert_eq!(
                with_chosen_type(Path::new(path), opened, chosen, filters, ExtensionCase::Ascii),
                PathBuf::from(expected),
                "{path} with type {picked:?}"
            );
        }
    }

    #[trial]
    fn only_a_reported_portal_stem_takes_its_picked_type() {
        let raw = PathBuf::from("/scratch/drawing.svg");
        let settled = PathBuf::from("/scratch/drawing.svg.svg");
        for (portal, policy, expected) in
            [(true, ExtensionPolicy::default(), &settled), (false, ExtensionPolicy::default(), &raw), (false, ExtensionPolicy::AS_TYPED, &raw)]
        {
            let reply = DialogAnswer {
                answer: Answer::Saved { path: raw.clone(), filter: portal.then_some(0) },
                settled_portal_path: portal.then(|| settled.clone()),
                given: None,
            };
            let (service, mut panels, log) = service_with_panel_answers(vec![reply]);
            panels.set_extension_policy(policy);
            let request = PickRequest::save("export").file_name("drawing.svg.svg").filter("SVG", &["svg"]);
            let id = service.pick(request);
            panels.pump(NONE);
            assert_eq!(save_panel(&log, &panels, 0).2.picked_type, policy.picked_type);
            assert!(
                matches!(answered(&service, id), Picked::Saved { path, file_type } if path == *expected && file_type == portal.then_some(0)),
                "a result from the portal ({portal}) under {policy:?} should save {expected:?}"
            );
        }
    }

    #[trial]
    fn a_restored_portal_suffix_is_not_replaced_by_the_suggested_extension() {
        for (extension, suggested, restored, expected) in [
            (None, Some("png"), "/scratch/report.tmp", "/scratch/report.tmp"),
            (Some("*"), Some("png"), "/scratch/report.tmp", "/scratch/report.tmp"),
            (Some("svg"), Some("png"), "/scratch/report.svg", "/scratch/report.svg"),
            (None, None, "/scratch/report.tmp", "/scratch/report.tmp"),
        ] {
            let reply = DialogAnswer {
                answer: Answer::Saved { path: "/scratch/report".into(), filter: None },
                settled_portal_path: Some(restored.into()),
                given: None,
            };
            let (service, mut panels, _) = service_with_panel_answers(vec![reply]);
            let mut request = PickRequest::save("export").file_name("report.tmp");
            if let Some(extension) = extension {
                request = request.filter("Format", &[extension]);
            }
            if let Some(suggested) = suggested {
                request = request.suggested_extension(suggested);
            }
            let id = service.pick(request);
            panels.pump(NONE);
            assert_eq!(answered(&service, id), Picked::Saved { path: expected.into(), file_type: None });
        }
    }

    /// An answered path reported as settled has the picked type's extension in another spelling: the type adds none, and
    /// the capitals still go.
    #[trial]
    fn an_extension_in_another_spelling_is_lowercased_and_not_added_again() {
        for (answered_as, listed_as, policy, expected) in [
            ("backup.Re\u{301}s.GZ", "rés.gz", ExtensionPolicy::default(), "/scratch/backup.Re\u{301}s.gz"),
            ("backup.Re\u{301}s.GZ", "rés.gz", ExtensionPolicy::AS_TYPED, "/scratch/backup.Re\u{301}s.GZ"),
            ("backup.RÉS", "rés", ExtensionPolicy::default(), "/scratch/backup.rés"),
            ("backup.RÉS", "rés", ExtensionPolicy::AS_TYPED, "/scratch/backup.RÉS"),
        ] {
            let raw = Path::new("/scratch").join(answered_as);
            let reply =
                DialogAnswer { answer: Answer::Saved { path: raw.clone(), filter: Some(0) }, settled_portal_path: Some(raw.clone()), given: None };
            let (service, mut panels, _) = service_with_panel_answers(vec![reply]);
            panels.set_extension_policy(policy);
            let id = service.pick(PickRequest::save("export").file_name(format!("backup.{listed_as}")).filter("Archive", &[listed_as]));
            panels.pump(NONE);
            assert_eq!(answered(&service, id), Picked::Saved { path: expected.into(), file_type: Some(0) });
        }
    }

    /// The in-app chooser settles its answer once: a path it settled on the answered name keeps its spelling, also when
    /// the file it saw there is gone by the time the service takes the answer.
    #[trial]
    fn a_path_the_chooser_settled_keeps_its_spelling() {
        for name in ["report.SVG", "backup.RÉS"] {
            let raw = Path::new("/scratch").join(name);
            let (service, mut panels, _) = service_with(Vec::new());
            let id = service.pick(PickRequest::save("export").file_name(name));
            let answer =
                DialogAnswer { answer: Answer::Saved { path: raw.clone(), filter: None }, settled_portal_path: Some(raw.clone()), given: None };
            assert_eq!(panels.settle(id, answer, false, false), None, "nothing is there to replace");
            assert_eq!(answered(&service, id), Picked::Saved { path: raw, file_type: None });
        }
    }

    #[trial]
    fn a_hidden_suffix_returns_when_the_policy_changes_while_the_panel_is_open() {
        let (service, mut panels, log) = service_with(Vec::new());
        let replies: Rc<RefCell<Vec<crate::Reply>>> = Rc::default();
        let (kept, seen) = (replies.clone(), log.clone());
        panels.dialogs.set_custom(move |request, reply| {
            seen.borrow_mut().push(request);
            kept.borrow_mut().push(reply);
            crate::native::Shown::default()
        });
        let id = service.pick(PickRequest::save("export").file_name("drawing.v2.png").filter("PNG", &["png"]));
        panels.pump(NONE);
        assert!(save_panel(&log, &panels, 0).2.picked_type, "the panel opens under the picked-type policy");
        panels.set_extension_policy(ExtensionPolicy::AS_TYPED);
        let reply = replies.borrow_mut().remove(0);
        reply.send(DialogAnswer {
            answer: Answer::Saved { path: "/scratch/drawing.v2".into(), filter: Some(0) },
            settled_portal_path: Some("/scratch/drawing.v2.png".into()),
            given: None,
        });
        panels.pump(NONE);
        assert_eq!(answered(&service, id), Picked::Saved { path: "/scratch/drawing.v2.png".into(), file_type: Some(0) });
    }

    #[trial]
    fn the_portal_asks_for_the_settled_compound_name_in_a_new_grant() {
        let old_folder = Path::new("/run/user/1000/doc/a1b2c3d4");
        let granted = Path::new("/run/user/1000/doc/ff112233").join("archive.v2.tar.gz");
        let (service, mut panels, log) = service_with_panel_answers(vec![
            DialogAnswer {
                answer: Answer::Saved { path: old_folder.join("archive.v2"), filter: Some(0) },
                settled_portal_path: Some(old_folder.join("archive.v2.tar.gz")),
                given: None,
            },
            Answer::Saved { path: granted.clone(), filter: Some(0) }.into(),
        ]);
        let id = service.pick(PickRequest::save("export").file_name("archive.v2.tar.gz").filter("Archive", &["gz", "tar.gz"]));
        panels.pump(NONE);
        assert_eq!(
            save_panel(&log, &panels, 1),
            (
                Some(old_folder.to_path_buf()),
                Some("archive.v2.tar.gz".to_owned()),
                SaveHint { keeps_extension: true, filter: Some(0), picked_type: true }
            ),
            "use the settled basename and the raw answer's folder"
        );
        assert_eq!(answered(&service, id), Picked::Saved { path: granted, file_type: Some(0) });
    }

    #[trial]
    fn a_reopened_portal_panel_keeps_its_initial_type_when_the_reply_omits_it() {
        let old_folder = Path::new("/run/user/1000/doc/a1b2c3d4");
        let new_folder = Path::new("/run/user/1000/doc/ff112233");
        let granted = new_folder.join("archive.v2.tar.gz");
        for (filter, expected) in [(None, 1), (Some(0), 0)] {
            let (service, mut panels, log) = service_with_panel_answers(vec![
                DialogAnswer {
                    answer: Answer::Saved { path: old_folder.join("archive.v2"), filter: Some(1) },
                    settled_portal_path: Some(old_folder.join("archive.v2.tar.gz")),
                    given: None,
                },
                Answer::Saved { path: granted.clone(), filter }.into(),
            ]);
            let request = PickRequest::save("export").file_name("archive.v2.tar.gz").filter("Archive", &["tar.gz"]).filter("Backup", &["tar.gz"]);
            let id = service.pick(request);
            panels.pump(NONE);
            assert_eq!(save_panel(&log, &panels, 1).2.filter, Some(1));
            assert_eq!(answered(&service, id), Picked::Saved { path: granted.clone(), file_type: Some(expected) });
        }

        let edited = new_folder.join("poster.png");
        let (service, mut panels, log) = service_with_panel_answers(vec![
            Answer::Saved { path: old_folder.join("poster.png"), filter: Some(1) }.into(),
            Answer::Saved { path: edited.clone(), filter: None }.into(),
        ]);
        let request = PickRequest::save("export").file_name("poster.png").filter("PNG", &["png"]).filter("JPEG", &["jpg"]);
        let id = service.pick(request);
        panels.pump(NONE);
        let (_, name, hint) = save_panel(&log, &panels, 1);
        assert_eq!((name.as_deref(), hint.filter), (Some("poster.jpg"), Some(1)));
        assert_eq!(answered(&service, id), Picked::Saved { path: edited, file_type: None });
    }

    // A panel that reports the picked type gets its extension under the default policy; AS_TYPED keeps
    // the typed name, and the type is reported either way.
    #[trial]
    fn a_save_answer_reports_the_picked_type_and_as_typed_keeps_the_typed_name() {
        let answer = || Answer::Saved { path: PathBuf::from("/x/Photo"), filter: Some(1) };
        let (service, mut panels, _) = service_with(vec![answer(), answer()]);
        let request = || PickRequest::save("export").filter("Photoshop", &["psd"]).filter("PNG", &["png"]);
        let mut save = |policy: ExtensionPolicy| {
            panels.set_extension_policy(policy);
            let id = service.pick(request());
            panels.pump(NONE);
            answered(&service, id)
        };
        assert_eq!(save(ExtensionPolicy::default()), Picked::Saved { path: PathBuf::from("/x/Photo.png"), file_type: Some(1) });
        assert_eq!(save(ExtensionPolicy::AS_TYPED), Picked::Saved { path: PathBuf::from("/x/Photo"), file_type: Some(1) });
    }

    #[cfg(feature = "ui")]
    #[trial]
    fn an_unavailable_open_sheet_hands_off_to_the_in_app_chooser() {
        let (service, mut panels) = FileService::scripted(Wake::none(), [Answer::Unavailable("no owner".into())]);
        panels.set_open_as_sheet(true);
        service.pick(PickRequest::open("document"));
        panels.pump_with(&mut craft_ui::dialog::DialogHost::new(), NONE);
        assert!(!service.pending_pick().expect("the in-app chooser is pending").sheet);
    }

    #[trial]
    fn the_close_gate_follows_each_queued_panels_presentation() {
        let (service, mut panels) = FileService::new(Wake::none());
        panels.backend_problem = || None;
        let replies: Rc<RefCell<Vec<crate::Reply>>> = Rc::default();
        let kept = replies.clone();
        panels.dialogs.set_custom(move |_, reply| {
            kept.borrow_mut().push(reply);
            crate::native::Shown::default()
        });

        panels.set_open_as_sheet(true);
        service.pick(PickRequest::open("document"));
        service.pick(PickRequest::folder("export"));
        panels.pump(NONE);
        panels.set_open_as_sheet(false);
        service.pick(PickRequest::open("other"));
        panels.pump(NONE);
        for (purpose, sheet) in [("document", true), ("export", true), ("other", false)] {
            let pending = service.pending_pick().expect("a panel is pending");
            assert_eq!(pending.request.purpose, purpose);
            assert_eq!(pending.sheet, sheet && cfg!(target_os = "macos"), "{purpose}");
            replies.borrow_mut().remove(0).send(Answer::Cancelled);
            panels.pump(NONE);
        }
        assert!(service.pending_pick().is_none());
    }

    // The close gate reads `pending_pick`: the oldest ticket (a forgotten one while its panel may
    // still show), and still `Some` while the Replace question is open.
    #[trial]
    fn the_pending_pick_is_the_oldest_until_answered_and_holds_through_the_replace_question() {
        let (service, mut panels, _) = service_with(vec![]);
        assert!(service.pending_pick().is_none(), "nothing asked");
        let first = service.pick(PickRequest::open("a"));
        let second = service.pick(PickRequest::save("b"));
        let oldest = service.pending_pick().expect("a pick is pending");
        assert_eq!((oldest.request.purpose.as_str(), oldest.sheet), ("a", false), "the oldest ticket, an Open pick: no sheet");
        service.forget(first);
        assert_eq!(service.pending_pick().expect("still pending").request.purpose, "a", "a forgotten pick holds until its panel answers");
        panels.pump(NONE);
        assert!(service.pending_pick().is_none(), "both panels answered");
        assert!(service.take_answer(first).is_none(), "the forgotten answer is dropped");
        assert_eq!(answered(&service, second), Picked::Cancelled);

        let scratch = scratch_dir("craft-dialogs-pending");
        let dir = scratch.path();
        std::fs::write(dir.join("Photo.png"), b"old").expect("existing file");
        let (service, mut panels) = FileService::new(Wake::none());
        panels.backend_problem = || None;
        let service = Rc::new(service);
        let during: Rc<RefCell<Option<Option<PendingPick>>>> = Rc::default();
        let (reader, slot) = (service.clone(), during.clone());
        let mut files = vec![Answer::Saved { path: dir.join("Photo"), filter: None }].into_iter();
        panels.dialogs.set_override(Some(Box::new(move |request| match request {
            Request::Message(_) => {
                *slot.borrow_mut() = Some(reader.pending_pick());
                Answer::Message(MessageResult::Cancel)
            }
            Request::File(_) => files.next().unwrap_or(Answer::Cancelled),
        })));
        let id = service.pick(PickRequest::save("export").suggested_extension("png"));
        panels.pump(NONE);
        let asked = during.borrow().clone().expect("the Replace question was asked").expect("the pick is still pending during it");
        assert_eq!((asked.request.kind, asked.sheet), (PickKind::Save, cfg!(target_os = "macos")), "a Save is a sheet on macOS only");
        assert!(service.pending_pick().is_none(), "answered");
        assert_eq!(answered(&service, id), Picked::Cancelled);
    }

    // `FileService::exists` checks the real file system, so batch writers on desktop see files already on disk.
    #[trial]
    fn exists_checks_the_file_system() {
        let scratch = scratch_dir("craft-dialogs-exists");
        let dir = scratch.path();
        let present = dir.join("present.pdf");
        let missing = dir.join("missing.pdf");
        let (service, _panels) = FileService::new(Wake::none());
        assert!(!service.exists(&present));
        assert_eq!(service.write(&present, b"data", WriteIntent::SaveAs), Ok(false));
        assert!(service.exists(&present));
        assert!(!service.exists(&missing));
    }

    #[trial]
    fn windows_save_matches_non_ascii_extension_case() {
        let name = "draft.TAR.K";
        let request = PickRequest::save("export").file_name(name).filter("PNG", &["png"]).filter("Short", &["k"]).filter("Archive", &["tar.k"]);
        let case = ExtensionCase::Unicode;
        let initial = suggested_type_with(request.filters.iter().map(|f| f.extensions.as_slice()), name, case);
        assert_eq!(initial, Some(2), "the longest matching suffix picks the initial type");

        let shown = PickRequest { file_name: dialog_file_name(name, true), ..request };
        let policy = ExtensionPolicy { lowercase: false, ..ExtensionPolicy::default() };
        assert_eq!(FilePanels::settled_save_path_with(policy, Path::new(name), &shown, initial, case), Path::new(name));
        assert_eq!(FilePanels::settled_save_path_with(policy, Path::new(name), &shown, Some(0), case), Path::new("draft.png"));
        assert_eq!(FilePanels::settled_save_path_with(policy, Path::new("other.K"), &shown, Some(0), case), Path::new("other.K"));
    }

    #[trial]
    fn windows_save_lowercases_non_ascii_extension_of_new_files_only() {
        let scratch = scratch_dir("craft-dialogs-win-lowercase");
        let dir = scratch.path();
        let request = PickRequest::save("export").file_name("draft.v1.RÉS").filter("Archive", &["rés"]);
        let policy = ExtensionPolicy::default();
        assert!(policy.lowercase, "the default policy lowercases");
        let case = ExtensionCase::Unicode;

        let created = dir.join("new.v1.RÉS");
        assert_eq!(FilePanels::settled_save_path_with(policy, &created, &request, Some(0), case), dir.join("new.v1.rés"));

        let existing = dir.join("old.v1.RÉS");
        std::fs::write(&existing, b"old").expect("existing target");
        assert_eq!(FilePanels::settled_save_path_with(policy, &existing, &request, Some(0), case), existing);

        let keep = ExtensionPolicy { lowercase: false, ..policy };
        assert_eq!(FilePanels::settled_save_path_with(keep, &created, &request, Some(0), case), created);
    }

    // On Windows, a Save panel starts on the suggested name's type and compares the answer against
    // the name shown to the panel (which omits a simple lowercase extension), so accepting a
    // suggested name with capitals or a dotted stem keeps it, switching type updates it, and typing
    // another known extension wins even if it matches the request's stripped extension.
    #[cfg(windows)]
    #[trial]
    fn windows_save_starts_on_suggested_type_and_settles_against_shown_name() {
        let scratch = scratch_dir("craft-dialogs-win-save");
        let dir = scratch.path();
        let req = |name: &str| {
            PickRequest::save("export").file_name(name).filter("PNG", &["png"]).filter("JPEG", &["jpg", "jpeg"]).filter("Archive", &["rés"])
        };

        // Accepting DSC_1234.JPG, v1.2 cover.jpg or draft.v1.RÉS starts on its type and keeps the name.
        // Switching to PNG on an untouched DSC_1234.JPG changes its extension to .png.
        for (suggested, answer_name, expected_start, picked_filter, expected_name) in [
            ("DSC_1234.JPG", "DSC_1234.JPG", Some(1), 1, "DSC_1234.JPG"),
            ("v1.2 cover.jpg", "v1.2 cover.jpg", Some(1), 1, "v1.2 cover.jpg"),
            ("draft.v1.RÉS", "draft.v1.RÉS", Some(2), 2, "draft.v1.RÉS"),
            ("DSC_1234.JPG", "DSC_1234.JPG", Some(1), 0, "DSC_1234.png"),
            ("photo.jpg", "photo.jpg", Some(1), 1, "photo.jpg"),
            // Panel opened with "three" (stripped); picking JPEG and typing "four.png" keeps .png.
            ("three.png", "four.png", Some(0), 1, "four.png"),
        ] {
            std::fs::write(dir.join(answer_name), b"old").expect("existing target");
            let (service, mut panels, log) = service_with(vec![Answer::Saved { path: dir.join(answer_name), filter: Some(picked_filter) }]);
            let id = service.pick(req(suggested));
            panels.pump(NONE);
            assert_eq!(save_panel(&log, &panels, 0).2.filter, expected_start, "start filter for {suggested}");
            assert_eq!(
                answered(&service, id),
                Picked::Saved { path: dir.join(expected_name), file_type: Some(picked_filter) },
                "settled path for {suggested} -> {answer_name} (filter {picked_filter})"
            );
            let _ = std::fs::remove_file(dir.join(answer_name));
        }
    }
}
