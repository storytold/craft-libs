//! OS requests reaching the app from outside, and the app handing files to the system.
//!
//! - [`FileIntake`]: one queue for the OS requests: files the OS asks the app to open (Finder
//!   double-click, Open With, a Dock drop, a second launch handing its paths to the first), files
//!   dropped on the window, and the OS asking the app to quit.
//! - `apple_events` (macOS, feature `apple-events`): the open-documents and quit Apple events,
//!   fed into a [`FileIntake`].
//! - [`natural_cmp`], [`same_file`]: the order files open in and the check that keeps an open
//!   file from opening twice. [`same_file_on_disk`] is that check for one pair of paths.
//! - [`OPEN_FAILED`] and the other [`PlatformText`]s: the open errors every app words the same way.
//! - [`reveal`], [`open_external`]: show a file in the system file manager; open a file or URL
//!   with the system's handler.
//! - [`open_url_with`], [`open_with`], [`is_application`]: open a URL in a chosen browser or a
//!   file in a chosen application; whether a path is one.
//!
//! No egui: the app converts egui's dropped files into [`DroppedFile`]s itself.

use std::collections::VecDeque;
#[cfg(not(target_arch = "wasm32"))]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use craft_host::Wake;

pub use craft_docpath::names::natural_cmp;

#[cfg(all(target_os = "macos", feature = "apple-events"))]
pub mod apple_events;
// Which paths an open-documents event opens: plain Rust, so it is tested on every platform.
#[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
pub(crate) mod documents;

use crate::PlatformText;

/// Keeps the OS's open-request sources listening; hold it until the event loop returns.
pub struct OsRequests {
    #[cfg(all(target_os = "macos", feature = "apple-events"))]
    _events: apple_events::AppleEvents,
}

/// Starts the sources of OS open requests that need no setup by the caller, feeding `sender`: on macOS with feature
/// `apple-events`, the open-documents and quit Apple events (call on the main thread before the event loop starts);
/// elsewhere none, and the launch's file arguments are the caller's to send with [`IntakeSender::open`].
/// The macOS listener handles open-documents and quit only: it does not register for GetURL, so an app with its own URL
/// schemes can register its own GetURL handler. A bookmark opens only when it resolves to the file it recorded, and is
/// otherwise refused without a reply error. A second call in one process returns a listener that hears nothing, with no
/// error, and dropping the first listener removes the two handlers even if another handler has since replaced them.
pub fn listen(sender: IntakeSender) -> OsRequests {
    #[cfg(all(target_os = "macos", feature = "apple-events"))]
    return OsRequests { _events: apple_events::install(sender) };
    #[cfg(not(all(target_os = "macos", feature = "apple-events")))]
    {
        let _ = sender;
        OsRequests {}
    }
}

/// "Couldn't open {name}: {error}", shown in the status bar and as an error notice.
pub const OPEN_FAILED: PlatformText = PlatformText { id: "open.failed", english: "Couldn't open {name}: {error}" };
/// "Couldn't place {name}: {error}", for a file dropped on the canvas.
pub const PLACE_FAILED: PlatformText = PlatformText { id: "open.placeFailed", english: "Couldn't place {name}: {error}" };
/// A path that isn't valid Unicode, when opening.
pub const PATH_NOT_UNICODE_OPEN: PlatformText =
    PlatformText { id: "open.pathNotUnicode", english: "{path}: the path is not valid Unicode; rename the file and open it again." };
/// A path that isn't valid Unicode, when saving.
pub const PATH_NOT_UNICODE_SAVE: PlatformText =
    PlatformText { id: "open.pathNotUnicodeSave", english: "{path}: the path is not valid Unicode; save under another name." };
/// [`reveal`] of a file that was moved or deleted.
pub const FILE_GONE: PlatformText = PlatformText { id: "open.fileGone", english: "The file no longer exists" };
/// [`reveal`] when no file manager answered.
pub const REVEAL_FAILED: PlatformText = PlatformText { id: "open.revealFailed", english: "Could not reveal the file in the system file manager" };
/// Every [`PlatformText`] of this module, for the missing-translation report ([`crate::texts`]).
pub const TEXTS: &[PlatformText] = &[OPEN_FAILED, PLACE_FAILED, PATH_NOT_UNICODE_OPEN, PATH_NOT_UNICODE_SAVE, FILE_GONE, REVEAL_FAILED];

/// A dropped file as the app got it. On the web there is no path, only the name and bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct DroppedFile {
    /// The file's path; `None` on the web.
    pub path: Option<PathBuf>,
    /// The file's name.
    pub name: String,
    /// The contents, when the platform hands them over instead of a path.
    pub bytes: Option<Arc<[u8]>>,
    /// A browser-held file the page has not read, resolved with `browser_files::take_file`; `None` for every other
    /// producer.
    pub handle: Option<craft_host::FileHandle>,
}

/// One batch of files to open.
#[derive(Clone, Debug, PartialEq)]
pub enum Intake {
    /// The OS asked to open these absolute paths: open them like File › Open, focusing a
    /// document that is already open instead of opening it again.
    Open(Vec<PathBuf>),
    /// Files dropped on the window, in drop order.
    Dropped {
        /// The dropped files.
        files: Vec<DroppedFile>,
    },
    /// The OS asked the app to quit.
    Quit,
    /// The OS asked to open these absolute paths for the app's own action.
    OpenFor {
        /// The files, absolute and sorted.
        paths: Vec<PathBuf>,
        /// The app's action name.
        action: String,
    },
    /// A file that arrived as bytes, with no path.
    Bytes {
        /// The file's name.
        name: String,
        /// The contents.
        bytes: Arc<[u8]>,
    },
}

/// The sending side of a [`FileIntake`]: `Send + Clone`, for the threads that hear the OS (the
/// macOS Apple Event handler, the single-instance socket of a second launch).
#[derive(Clone)]
pub struct IntakeSender {
    queue: Arc<Mutex<VecDeque<Intake>>>,
    wake: Wake,
}

// The threads that hear the OS keep a clone each.
const _: () = {
    const fn sendable<T: Send + Sync + Clone>() {}
    sendable::<IntakeSender>();
};

/// A source of OS requests that lives on the UI thread (the Apple-event inbox is not `Send`),
/// emptied into its [`IntakeSender`] by [`FileIntake::take`].
#[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
struct RegisteredDrain {
    queue: std::sync::Weak<Mutex<VecDeque<Intake>>>,
    drain: std::rc::Rc<dyn Fn(&IntakeSender)>,
}

#[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
thread_local! {
    static DRAINS: std::cell::RefCell<Vec<RegisteredDrain>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Keeps a drain registered on the thread that registered it; dropping it unregisters.
#[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
pub(crate) struct DrainRegistration {
    drain: std::rc::Rc<dyn Fn(&IntakeSender)>,
}

#[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
impl Drop for DrainRegistration {
    fn drop(&mut self) {
        DRAINS.with(|drains| drains.borrow_mut().retain(|d| !std::rc::Rc::ptr_eq(&d.drain, &self.drain)));
    }
}

impl IntakeSender {
    /// Wakes the UI without queueing anything: for a source that must not drain where it hears
    /// the OS (it may hold its own lock there) and is drained by [`FileIntake::take`] instead.
    #[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
    pub(crate) fn wake_ui(&self) {
        self.wake.wake();
    }

    /// Registers `drain`, which [`FileIntake::take`] runs on the calling thread before it returns,
    /// to move the requests a thread-bound source collected into this intake.
    #[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
    pub(crate) fn register_drain(&self, drain: impl Fn(&IntakeSender) + 'static) -> DrainRegistration {
        let drain: std::rc::Rc<dyn Fn(&IntakeSender)> = std::rc::Rc::new(drain);
        DRAINS.with(|drains| drains.borrow_mut().push(RegisteredDrain { queue: Arc::downgrade(&self.queue), drain: std::rc::Rc::clone(&drain) }));
        DrainRegistration { drain }
    }

    /// Queues an OS open request and wakes the UI (`wake` is the app's `request_repaint`).
    pub fn open(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.send(Intake::Open(ordered(paths)));
    }

    /// Queues an open request for the app's own `action`, made absolute and sorted as [`open`](Self::open) does, and
    /// wakes the UI. Empty input is ignored.
    pub fn open_for(&self, paths: Vec<PathBuf>, action: impl Into<String>) {
        if paths.is_empty() {
            return;
        }
        self.send(Intake::OpenFor { paths: ordered(paths), action: action.into() });
    }

    /// Queues a file that arrived as bytes, and wakes the UI. A file with neither a name nor bytes is ignored.
    pub fn open_bytes(&self, name: String, bytes: Arc<[u8]>) {
        if name.is_empty() && bytes.is_empty() {
            return;
        }
        self.send(Intake::Bytes { name, bytes });
    }

    /// Queues `batch` after every batch sent before it, then wakes the UI.
    fn send(&self, batch: Intake) {
        push(&self.queue, batch);
        self.wake.wake();
    }

    /// Queues files dropped on the window and wakes the UI; an empty list is ignored.
    pub fn dropped(&self, files: Vec<DroppedFile>) {
        if files.is_empty() {
            return;
        }
        push(&self.queue, Intake::Dropped { files });
        self.wake.wake();
    }

    /// Queues an OS quit request and wakes the UI.
    pub fn quit(&self) {
        push(&self.queue, Intake::Quit);
        self.wake.wake();
    }
}

/// `paths` made absolute and sorted by [`natural_cmp`] of the path text, the order an OS open request opens in.
fn ordered(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = paths.iter().map(|p| absolute(p)).collect();
    paths.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    paths
}

/// OS requests waiting for the app (files to open, files dropped, quit), read once per frame on
/// the UI thread (spec Q-S4F-7).
///
/// The app makes one at startup, gives [`sender`](Self::sender) to whatever hears the OS
/// (`apple_events::install` on macOS, its single-instance socket elsewhere), pushes drops
/// through a sender's [`dropped`](IntakeSender::dropped), and takes the requests with
/// [`take`](Self::take). An [`Intake::Open`] or [`Intake::OpenFor`] batch comes made absolute and sorted by
/// [`natural_cmp`] of the path text; the app focuses documents already open ([`same_file`]) and
/// opens the rest, then brings its window to the front (on Wayland, a user-attention request).
/// [`Intake::Quit`] closes the app the way its own Quit command does.
///
/// ```ignore
/// let (intake, sender) = FileIntake::new(Wake::new(move || ctx.request_repaint()));
/// #[cfg(target_os = "macos")]
/// let _events = craft_platform::open::apple_events::install(sender.clone());
/// // each frame:
/// intake.sender().dropped(ctx.input(|i| i.raw.dropped_files.iter().map(to_dropped).collect()));
/// for request in intake.take() { app.handle(request); }
/// ```
pub struct FileIntake {
    queue: Arc<Mutex<VecDeque<Intake>>>,
    sender: IntakeSender,
}

impl FileIntake {
    /// An intake and the sender that feeds it; `wake` runs when a batch arrives.
    pub fn new(wake: Wake) -> (FileIntake, IntakeSender) {
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let sender = IntakeSender { queue: queue.clone(), wake };
        (FileIntake { queue, sender: sender.clone() }, sender)
    }

    /// Another sender for this intake.
    pub fn sender(&self) -> IntakeSender {
        self.sender.clone()
    }

    /// The requests in arrival order, emptied.
    // pc: crates/ui-egui/src/file_open.rs:157 open_paths (absolute, sorted)
    pub fn take(&self) -> Vec<Intake> {
        #[cfg(any(test, all(target_os = "macos", feature = "apple-events")))]
        {
            let mine: Vec<_> = DRAINS.with(|drains| {
                drains
                    .borrow()
                    .iter()
                    .filter(|d| d.queue.upgrade().is_some_and(|q| Arc::ptr_eq(&q, &self.queue)))
                    .map(|d| std::rc::Rc::clone(&d.drain))
                    .collect()
            });
            for drain in mine {
                drain(&self.sender);
            }
        }
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.drain(..).collect()
    }
}

/// Whether an open document's path `open` names the file at `path`. Equal paths match at once;
/// otherwise both are resolved on disk (`fs::canonicalize`), `path` once by the caller
/// (`canonical`) and `open` only when the cheap checks fail. On Unix two resolved paths also match
/// when they are the same name in one folder that is mounted at two places. A file moved or deleted
/// since it was opened matches only its old path as written. On wasm only equal paths match.
// pc: crates/ui-egui/src/file_open.rs:438 same_file, :425 canonical
pub fn same_file(open: &Path, path: &Path, canonical: Option<&Path>) -> bool {
    open == path || canonical.is_some_and(|c| open == c || resolve(open).is_some_and(|q| q == c || same_entry(&q, c)))
}

/// [`same_file`] for one pair of paths: whether `a` and `b` are equal or lead to the same name in the
/// same folder on disk, through a linked folder, a link to the file or a second mount of the folder.
/// The disk is read only when they are not equal. Another hard link of the file has another name or
/// folder, so it does not match. A path that can't be resolved (a missing file, or any path on wasm)
/// matches only itself.
pub fn same_file_on_disk(a: &Path, b: &Path) -> bool {
    a == b || same_file(a, b, resolve(b).as_deref())
}

/// Whether the resolved paths `a` and `b` are one file under the same name in one folder. The file and
/// the folder are compared by device and inode, since another file can be mounted over the name in
/// one view of the folder.
#[cfg(unix)]
fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let same = |a: &Path, b: &Path| match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    };
    a.file_name() == b.file_name() && same(a, b) && a.parent().zip(b.parent()).is_some_and(|(a, b)| same(a, b))
}

#[cfg(not(unix))]
fn same_entry(_a: &Path, _b: &Path) -> bool {
    false
}

/// `path` with symlinks, `.` and `..` resolved; `None` when it can't be (a missing file, or wasm).
#[cfg(not(target_arch = "wasm32"))]
fn resolve(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

#[cfg(target_arch = "wasm32")]
fn resolve(_path: &Path) -> Option<PathBuf> {
    None
}

/// `path` made absolute against the working directory; unchanged when that fails (and on wasm).
fn absolute(path: &Path) -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(a) = std::path::absolute(path) {
        return a;
    }
    path.to_path_buf()
}

fn push(queue: &Mutex<VecDeque<Intake>>, batch: Intake) {
    queue.lock().unwrap_or_else(PoisonError::into_inner).push_back(batch);
}

/// A path as text, or the message for one that isn't valid Unicode ([`PATH_NOT_UNICODE_SAVE`]
/// when `saving`, else [`PATH_NOT_UNICODE_OPEN`]) with `{path}` filled in lossily.
// pc: crates/ui-egui/src/file_open.rs:75 path_text
pub fn path_text(path: &Path, saving: bool) -> Result<String, String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        let line = if saving { PATH_NOT_UNICODE_SAVE } else { PATH_NOT_UNICODE_OPEN };
        line.english.replace("{path}", &path.to_string_lossy())
    })
}

/// Whether `reveal` can show a file on this platform.
pub const CAN_REVEAL: bool = cfg!(not(target_arch = "wasm32"));

/// Whether [`open_with`] can open a file in an application on this platform.
pub const CAN_OPEN_WITH: bool = cfg!(not(target_arch = "wasm32"));

/// Shows `path` selected in the system file manager: `open -R` on macOS, Explorer's
/// `/select,"<path>"` on Windows (raw arguments; a path containing `"` is refused), and on Linux
/// and FreeBSD the FileManager1 D-Bus call through `dbus-send`, falling back to `xdg-open` on the
/// folder. The path is made absolute first (so a name starting with `-` is never an option); a
/// path that no longer exists is [`FILE_GONE`]. Not on wasm.
///
/// It runs on the caller's thread and returns the real result. On Linux and FreeBSD it can block
/// up to the D-Bus reply timeout (2 s) before the fallback runs, so call it from the host's
/// `Jobs`, never from the UI thread.
// pdfcraft: crates/ui-egui/src/menus/tab_context.rs:51 reveal, :77 reveal_process, :92 reveal_via
#[cfg(not(target_arch = "wasm32"))]
pub fn reveal(path: &Path) -> Result<(), String> {
    // Absolute paths also keep a file name starting with '-' from becoming an option.
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Err(FILE_GONE.english.into());
    }
    let run = |program: &str, args: &[OsString]| reveal_process(program, args).output().map(|o| o.status.success()).map_err(|e| e.to_string());
    reveal_via(std::env::consts::OS, &path, run)
}

/// The process that runs `program` with `args`. Windows: the arguments go on the command line as
/// written, because Rust's own quoting of an argument with a space breaks Explorer's `/select,`.
#[cfg(not(target_arch = "wasm32"))]
fn reveal_process(program: &str, args: &[OsString]) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        for arg in args {
            command.raw_arg(arg);
        }
    }
    #[cfg(not(windows))]
    command.args(args);
    command
}

#[cfg(not(target_arch = "wasm32"))]
fn reveal_via(platform: &str, path: &Path, mut run: impl FnMut(&str, &[OsString]) -> Result<bool, String>) -> Result<(), String> {
    let (program, args) = reveal_command(platform, path)?;
    if run(program, &args).unwrap_or(false) {
        return Ok(());
    }
    if matches!(platform, "linux" | "freebsd") {
        // FileManager1 is optional; without it the containing folder opens.
        let parent = path.parent().ok_or("The file has no parent directory")?;
        if run("xdg-open", &[parent.as_os_str().into()])? {
            return Ok(());
        }
    }
    Err(REVEAL_FAILED.english.into())
}

#[cfg(not(target_arch = "wasm32"))]
fn reveal_command(platform: &str, path: &Path) -> Result<(&'static str, Vec<OsString>), String> {
    match platform {
        "windows" => {
            // Explorer reads `/select,"<object>"`: the path quoted after the comma. A Windows
            // path can't contain `"`, so the quotes can't be closed early; one that does is refused.
            if path.as_os_str().as_encoded_bytes().contains(&b'"') {
                return Err("The file name can't be shown in File Explorer".into());
            }
            let mut selection = OsString::from("/select,\"");
            selection.push(path);
            selection.push("\"");
            Ok(("explorer.exe", vec![selection]))
        }
        "macos" => Ok(("open", vec!["-R".into(), path.as_os_str().into()])),
        _ => {
            let mut uri = String::from("array:string:file://");
            for b in path.as_os_str().as_encoded_bytes() {
                if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
                    uri.push(char::from(*b));
                } else {
                    use std::fmt::Write as _;
                    let _ = write!(uri, "%{b:02X}");
                }
            }
            Ok((
                "dbus-send",
                vec![
                    "--session".into(),
                    "--print-reply".into(),
                    "--reply-timeout=2000".into(),
                    "--dest=org.freedesktop.FileManager1".into(),
                    "/org/freedesktop/FileManager1".into(),
                    "org.freedesktop.FileManager1.ShowItems".into(),
                    uri.into(),
                    "string:".into(),
                ],
            ))
        }
    }
}

/// Opens `target` in a new browser tab with `window.open(target, "_blank", "noopener,noreferrer")`; a `null` return
/// is success. The one web opener. Not on native targets (see the native `open_external`).
#[cfg(all(target_arch = "wasm32", feature = "browser"))]
pub fn open_external(target: &str) -> Result<(), String> {
    let window = web_sys::window().ok_or("There is no browser window to open the link in")?;
    // With `noopener` the browser hands back no window, so `None` is the usual success.
    window
        .open_with_url_and_target_and_features(target, "_blank", "noopener,noreferrer")
        .map(|_| ())
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

/// Opens a file or an `http(s)` URL with the system's handler (`open`, `rundll32
/// url.dll,FileProtocolHandler`, `xdg-open`), without waiting for it. On wasm the browser
/// build's `open_external` opens the URL in a new tab instead.
///
/// No shell sees the target: on Windows `cmd` would run the part of a link after a `&`. On macOS
/// `--` precedes the target, so one that starts with `-` is not read as an option. `xdg-open`
/// rejects `--` and every other argument starting with `-`, so on Linux and FreeBSD the target is
/// its only argument and a target that starts with `-` is refused with an error.
// new: PdfCraft, LightCraft, VectorCraft and FilmCraft each shell out for this (N10.05)
#[cfg(not(target_arch = "wasm32"))]
pub fn open_external(target: &str) -> Result<(), String> {
    let mut command = open_command(std::env::consts::OS, target)?;
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    start(command).map(|_| ()).map_err(|e| e.to_string())
}

/// How [`open_external`] and [`open_with`] start their process, without waiting for it. Outside Windows the ended
/// process is reaped ([`spawn_reaped`]) and its reaper is returned; on Windows dropping the child closes its handle,
/// so nothing is left behind and there is no reaper.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start(mut command: Command) -> std::io::Result<Option<std::thread::JoinHandle<Option<std::process::ExitStatus>>>> {
    if cfg!(windows) { command.spawn().map(|_| None) } else { spawn_reaped(command).map(Some) }
}

/// Starts `command` and waits for it on its own thread, so the ended process is reaped instead of staying a zombie
/// until the app exits. The thread starts first: when it can't, the error is returned and nothing is started. The
/// handle gives the exit status once the process has ended (`None` when it could not be started or waited for).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn spawn_reaped(mut command: Command) -> std::io::Result<std::thread::JoinHandle<Option<std::process::ExitStatus>>> {
    let (send, receive) = std::sync::mpsc::channel::<std::process::Child>();
    let reaper = std::thread::Builder::new().name("craft-reap".into()).spawn(move || receive.recv().ok().and_then(|mut child| child.wait().ok()))?;
    let child = command.spawn()?;
    // The reaper holds the receiver until it gets the child, so the send can't fail.
    let _ = send.send(child);
    Ok(reaper)
}

/// Opens a file with the system's default application without changing its path encoding.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_file(path: &Path) -> Result<(), String> {
    // A relative path that starts with `-` is spelled `./-…`, so xdg-open doesn't refuse it as an option.
    let dashed = path.is_relative() && path.as_os_str().as_encoded_bytes().starts_with(b"-");
    let path = if dashed { Path::new(".").join(path) } else { path.to_path_buf() };
    let mut command = open_command(std::env::consts::OS, path.as_os_str())?;
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    start(command).map(|_| ()).map_err(|e| e.to_string())
}

/// Opens `url` in the browser at `browser` (an absolute path: a `.app` bundle on macOS, an executable elsewhere),
/// never through a shell: on macOS `open -a browser url`, waiting at most 2 s for Launch Services to refuse;
/// elsewhere `browser` runs with `url` as its only argument, without waiting. Inside a Flatpak sandbox the browser
/// runs on the host through `flatpak-spawn --host`, since the sandbox may not see the host's paths; the helper gets
/// the same brief wait, so a failure to reach the host is reported and a helper left running is reaped once it ends.
///
/// A relative `browser`, a URL that does not start with a scheme such as `https:` (so a browser can't read it as an
/// option), one holding a control character (on Windows also `"`, as in [`open_with`]), and (outside a sandbox) a path
/// that is not an application ([`is_application`]) are `InvalidInput`. Outside a sandbox a missing `browser` is
/// [`ErrorKind::NotFound`](std::io::ErrorKind::NotFound), so a caller can fall back to [`open_external`]. Inside a
/// sandbox the host starts the browser itself, so the browser's path is not checked; a `flatpak-spawn` that exits in
/// error within the wait is `ErrorKind::Other` with what it wrote to standard error.
///
/// `Ok(())` means the launch was handed off and not refused in time, not that the page opened: outside macOS and a
/// sandbox it returns once the browser's process has started, and elsewhere a refusal after the wait is not reported.
///
/// It runs on the caller's thread. On macOS and in a sandbox it can block for about 2.5 s (the wait, then up to 0.5 s
/// for a refusal's message), so call it from the host's `Jobs`, never from the UI thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_url_with(browser: &Path, url: &str) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if !browser.is_absolute() {
        return Err(Error::new(ErrorKind::InvalidInput, "the browser path must be absolute"));
    }
    if !starts_with_scheme(url) || url.chars().any(char::is_control) || (cfg!(windows) && url.contains('"')) {
        return Err(Error::new(ErrorKind::InvalidInput, "the URL can't be passed to a browser"));
    }
    if in_flatpak_sandbox() {
        let mut command = host_command(browser, url);
        command.stdin(Stdio::null()).stdout(Stdio::null());
        return run_launcher(command, LAUNCH_WAIT);
    }
    std::fs::metadata(browser)?;
    if !is_application(browser) {
        return Err(Error::new(ErrorKind::InvalidInput, format!("{} isn't an application URLs can be opened in", browser.display())));
    }
    launch(browser, Path::new(url))
}

/// Whether `url` starts with a scheme and its `:` (RFC 3986: a letter, then letters, digits, `+`, `-` or `.`), as
/// `https:` and `file:` do. A browser reads an argument as an option when it starts with `-` (on Windows also `/`),
/// some after trimming leading white space, so a URL that starts with a letter can't be one.
#[cfg(not(target_arch = "wasm32"))]
fn starts_with_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else { return false };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Whether this process runs inside a Flatpak sandbox (`FLATPAK_ID` is set or `/.flatpak-info` exists). Flatpak is
/// Linux only; the chosen browser then runs on the host, where its path is the one the user chose.
#[cfg(not(target_arch = "wasm32"))]
fn in_flatpak_sandbox() -> bool {
    cfg!(target_os = "linux") && (std::env::var_os("FLATPAK_ID").is_some() || Path::new("/.flatpak-info").exists())
}

/// The command that starts `browser` on the host through `flatpak-spawn`, changing to the browser's folder there: a
/// sandbox folder the host can't see would fail the launch.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn host_command(browser: &Path, url: &str) -> Command {
    let mut command = Command::new("flatpak-spawn");
    command.arg("--host");
    if let Some(dir) = browser.parent() {
        let mut option = OsString::from("--directory=");
        option.push(dir);
        command.arg(option);
    }
    command.arg(browser).arg(url);
    command
}

/// Opens `target` in the application at `app` (Edit Original's chosen application), never through a shell: on
/// macOS `open -a app target`, waiting at most 2 s for Launch Services to refuse; elsewhere `app` runs with
/// `target` as its only argument, without waiting. A path holding `"` is refused on Windows.
///
/// A missing `app` is [`ErrorKind::NotFound`](std::io::ErrorKind::NotFound), so a caller can fall back to its default
/// editor; a path that is not an application ([`is_application`]) is `InvalidInput`, and nothing is started.
// PLAN: the contract row sh.B2a says `Result<(), String>`; the app needs the `NotFound` kind, so the error is `io::Error`.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_with(app: &Path, target: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    if cfg!(windows) && target.as_os_str().as_encoded_bytes().contains(&b'"') {
        return Err(Error::new(ErrorKind::InvalidInput, "the file name can't be passed to an application on Windows"));
    }
    std::fs::metadata(app)?;
    if !is_application(app) {
        return Err(Error::new(ErrorKind::InvalidInput, format!("{} isn't an application files can be opened in", app.display())));
    }
    launch(app, target)
}

/// How long a launcher (`open` on macOS, or `flatpak-spawn` in a sandbox) may take to report that it couldn't start
/// the application. Past it the application is taken to be running ([`run_launcher`]).
#[cfg(not(target_arch = "wasm32"))]
const LAUNCH_WAIT: Duration = Duration::from_secs(2);

/// Starts `command`, a launcher that hands the application to something this process can't wait for (macOS `open`, or
/// `flatpak-spawn` in a sandbox; the caller sets its standard input and output), and waits at most `wait` for it to
/// refuse: a nonzero exit is an error carrying what it wrote to standard error. A launcher still running after `wait`
/// has started the application, so the launch is a success and the launcher is reaped off the caller's thread once it
/// ends, leaving no zombie. Its standard error is read on a thread of its own, so a browser that keeps logging can't
/// fill the pipe and stall the launcher; only its start is kept for the message ([`read_diagnostic`]). After a nonzero
/// exit the message uses what was kept within [`DIAGNOSTIC_WAIT`]: a process the launcher handed the pipe to can hold
/// it open, and the reader goes on draining it in the background. Both threads start before the launcher: when one
/// can't, the error is returned and nothing is launched.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_launcher(command: Command, wait: Duration) -> std::io::Result<()> {
    run_launcher_on(command, wait, |work| std::thread::Builder::new().name("craft-launcher".into()).spawn(work).map(drop))
}

/// [`run_launcher`], with `start` to run each of its two background jobs on a thread or to say why none can start.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_launcher_on(
    mut command: Command,
    wait: Duration,
    start: impl Fn(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::sync::mpsc::channel;
    let kept = Arc::new(Mutex::new(Vec::new()));
    // The reader drops `done` once it reaches the end of the pipe, so the caller can wait for that without joining it.
    let (done, finished) = channel::<()>();
    // Each thread waits for its half of the launcher, and ends when that half's sender is dropped without one.
    let (give_stderr, stderr) = channel::<std::process::ChildStderr>();
    let reader_kept = Arc::clone(&kept);
    start(Box::new(move || {
        if let Ok(stderr) = stderr.recv() {
            read_diagnostic(stderr, &reader_kept);
        }
        drop(done);
    }))?;
    let (give_running, running) = channel::<std::process::Child>();
    start(Box::new(move || {
        if let Ok(mut child) = running.recv() {
            let _ = child.wait();
        }
    }))?;
    let mut child = command.stderr(Stdio::piped()).spawn()?;
    if let Some(stderr) = child.stderr.take() {
        let _ = give_stderr.send(stderr);
    }
    drop(give_stderr);
    let started = Instant::now();
    loop {
        match child.try_wait()? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => {
                // It exited, which normally closed its standard error. A process it handed the pipe to can keep the pipe
                // open, so wait at most DIAGNOSTIC_WAIT and use what has been kept by then.
                let _ = finished.recv_timeout(DIAGNOSTIC_WAIT);
                let why = kept.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let why = String::from_utf8_lossy(&why);
                let why = why.trim();
                return Err(std::io::Error::other(if why.is_empty() { status.to_string() } else { why.to_owned() }));
            }
            None if started.elapsed() < wait => std::thread::sleep(Duration::from_millis(20)),
            None => {
                // Reaped, with its standard error drained, off the caller's thread once it ends.
                let _ = give_running.send(child);
                return Ok(());
            }
        }
    }
}

/// Most of a launcher's standard error kept for its refusal message. A refusal is a line or two; a browser that keeps
/// logging is not held in memory.
#[cfg(not(target_arch = "wasm32"))]
const DIAGNOSTIC_LIMIT: usize = 4096;

/// How long, after a launcher exits in error, its message may wait for standard error to reach the end of the pipe.
/// Normally the pipe has already closed. A process the launcher started can keep it open; past this wait the message
/// is the part [`read_diagnostic`] has kept so far, decoded lossily (a character cut by the limit shows as U+FFFD).
#[cfg(not(target_arch = "wasm32"))]
const DIAGNOSTIC_WAIT: Duration = Duration::from_millis(500);

/// Reads a launcher's standard error to its end, appending the first [`DIAGNOSTIC_LIMIT`] bytes to `kept` and discarding
/// the rest. The pipe is drained until it closes, so the launcher never blocks on a full pipe, and the memory held stays
/// bounded. `kept` is locked only while a chunk is appended, so the caller can read it at any time while this runs.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_diagnostic(mut stderr: impl std::io::Read, kept: &Mutex<Vec<u8>>) {
    let mut chunk = [0u8; 1024];
    loop {
        match stderr.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                let room = DIAGNOSTIC_LIMIT.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..n.min(room)]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// `open` returns once Launch Services has the request, so the brief wait in [`run_launcher`] reports an app it can't
/// open (a folder named `.app` that isn't a bundle); past it, the launch is left to run.
#[cfg(target_os = "macos")]
fn launch(app: &Path, target: &Path) -> std::io::Result<()> {
    let mut command = Command::new("open");
    command.arg("-a").arg(app).arg(target);
    run_launcher(command, LAUNCH_WAIT)
}

/// The application itself runs, so a wait would last until it closes: unlike [`run_launcher`]'s launchers, there is
/// no brief refusal to catch.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "macos")))]
fn launch(app: &Path, target: &Path) -> std::io::Result<()> {
    let mut command = Command::new(app);
    command.arg(target);
    start(command).map(|_| ())
}

/// Whether `path` names an application the platform can launch: an `.app` folder on macOS, an `.exe` file on
/// Windows, an executable file elsewhere; `false` on wasm.
pub fn is_application(path: &Path) -> bool {
    if cfg!(target_arch = "wasm32") {
        return false;
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if cfg!(target_os = "macos") {
        ext == "app" && path.is_dir()
    } else if cfg!(windows) {
        ext == "exe" && path.is_file()
    } else {
        executable_file(path)
    }
}

#[cfg(unix)]
fn executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable_file(path: &Path) -> bool {
    path.is_file()
}

/// The command that opens `target` on `platform` (a `std::env::consts::OS` value); see [`open_external`].
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_command(platform: &str, target: impl AsRef<std::ffi::OsStr>) -> Result<Command, String> {
    let target = target.as_ref();
    match platform {
        "macos" => {
            let mut c = Command::new("open");
            c.arg("--").arg(target);
            Ok(c)
        }
        "windows" => {
            let mut c = Command::new("rundll32");
            c.arg("url.dll,FileProtocolHandler").arg(target);
            Ok(c)
        }
        _ => {
            // xdg-open exits with "unexpected option" on any argument starting with '-', `--` included.
            if target.as_encoded_bytes().starts_with(b"-") {
                return Err(format!("{} can't be opened because it starts with '-'", target.to_string_lossy()));
            }
            let mut c = Command::new("xdg-open");
            c.arg(target);
            Ok(c)
        }
    }
}
