//! Native dialogs through rfd's async dialogs, with a worker thread that waits for the answer.
//!
//! How rfd 0.17.2 shows a dialog (from its source):
//! - macOS: creating the future begins the panel, so it happens here on the main thread. The async
//!   path is always a sheet: on the parent's window, else the app's main or first window
//!   (`backend/macos/modal_future.rs:71-75`). Without a running app and a window it falls back to
//!   the blocking `runModal` (`modal_future.rs:79-118`), the crash this crate exists to avoid, so
//!   a sheet starts only with a parent in a running app ([`crate::macos::sheet_parent`]). Open and
//!   Folder don't go through rfd at all on macOS: see [`crate::macos`].
//! - Windows: Open and Folder run through rfd on its worker thread; Save uses `IFileSaveDialog`
//!   directly on the worker thread so the chosen filter (`GetFileTypeIndex`) is reported in
//!   [`Answer::Saved`].
//! - Linux and the BSDs: the desktop portal (zenity as a fallback) works when the worker polls the
//!   future; rfd's optional GTK3 backend runs on rfd's own GTK thread. A portal that cannot show
//!   its dialog answers "nothing picked" at once, which reads like a cancel; [`timed`] tells the
//!   two apart by how long the dialog was open.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
use std::time::{Duration, Instant};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::{Answer, DialogAnswer, FileDialog, Kind, Message, MessageButtons, MessageLevel, MessageResult, Reply, Request, SaveHint};

type Pending<T = Answer> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What [`crate::Dialogs`] keeps while a dialog is on screen: on macOS, the free-standing panel to
/// raise; on Linux and the BSDs, the cancel of a portal Save in flight; on Windows, the windows it blocks.
#[derive(Default)]
pub(crate) struct Shown {
    /// The free-standing Open or Folder panel.
    #[cfg(target_os = "macos")]
    pub(crate) panel: Option<crate::macos::Panel>,
    /// Stops the portal Save this dialog is.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    pub(crate) cancel: Option<crate::portal::Cancel>,
    /// The windows beside the parent that take no input meanwhile.
    #[cfg(windows)]
    _blocked: crate::blocked::Blocked,
}

impl Shown {
    /// Keeps `blocked` until the dialog closes.
    #[cfg(windows)]
    fn blocking(mut self, blocked: crate::blocked::Blocked) -> Self {
        self._blocked = blocked;
        self
    }

    /// Closes the portal Save this dialog is; other dialogs cannot be closed from outside.
    pub(crate) fn cancel_save(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }
}

pub(crate) fn show<W: HasWindowHandle + HasDisplayHandle>(request: Request, hint: SaveHint, parent: Option<&W>, reply: Reply) -> Shown {
    // rfd quietly drops a parent whose handles it can't get; the checks below need to know.
    let parent = parent.filter(|w| w.window_handle().is_ok() && w.display_handle().is_ok());
    #[cfg(windows)]
    let blocked = parent.map(crate::blocked::Blocked::beside).unwrap_or_default();
    let shown = match request {
        Request::File(dialog) => show_file(dialog, hint, parent, reply),
        Request::Message(message) => {
            show_message(message, parent, reply);
            Shown::default()
        }
    };
    #[cfg(windows)]
    let shown = shown.blocking(blocked);
    shown
}

/// Shows `d`. The portal's Save dialog reads `hint`, and the Windows Save dialog uses a valid `hint.filter` as its starting file type.
fn show_file<W: HasWindowHandle + HasDisplayHandle>(d: FileDialog, hint: SaveHint, parent: Option<&W>, reply: Reply) -> Shown {
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    let _ = hint;
    #[cfg(target_os = "macos")]
    let (parent, reply) = match d.kind {
        Kind::Open { .. } | Kind::Folder => return Shown { panel: crate::macos::show_panel(&d, reply) },
        Kind::Save => match crate::macos::sheet_parent(parent) {
            Ok(parent) => match crate::macos::show_save_sheet(&d, parent, reply) {
                Ok(()) => return Shown::default(),
                Err(reply) => (Some(parent), reply),
            },
            Err(why) => {
                reply.send(Answer::Unavailable(why));
                return Shown::default();
            }
        },
    };
    #[cfg(target_os = "windows")]
    if d.kind == Kind::Save {
        let parent_hwnd = parent.and_then(|p| p.window_handle().ok()).and_then(|h| match h.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        });
        let Some(worker) = worker(reply) else { return Shown::default() };
        let _ = worker.send(Box::pin(async move { windows_save_file(d, hint.filter, parent_hwnd).into() }));
        return Shown::default();
    }
    let mut dialog = rfd::AsyncFileDialog::new();
    if let Some(title) = &d.title {
        dialog = dialog.set_title(title);
    }
    for filter in &d.filters {
        dialog = dialog.add_filter(&filter.name, &filter.patterns());
    }
    if let Some(directory) = &d.directory {
        dialog = dialog.set_directory(directory);
    }
    if let Some(name) = &d.file_name {
        dialog = dialog.set_file_name(name);
    }
    // The same dialog without a parent: a dialog that closed at once is asked again with it.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let bare = dialog.clone();
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let window = crate::portal::attachable(parent.and_then(|p| p.window_handle().ok()).map(|h| h.as_raw()), &|name| {
        std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
    });
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let parent = parent.filter(|_| window.is_some());
    if let Some(parent) = parent {
        dialog = dialog.set_parent(parent);
    }
    // The worker first, so a dialog once shown always has somewhere to answer.
    let Some(worker) = worker(reply) else { return Shown::default() };
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    let (pending, shown): (Pending<DialogAnswer>, Shown) = match d.kind {
        // The portal's own Save dialog, which reports the file type picked; rfd's when the portal
        // can't show it.
        Kind::Save => {
            let request = crate::portal::SaveRequest::new(&d, hint, crate::portal::parent_id(window));
            let cancel = crate::portal::Cancel::default();
            let shown = Shown { cancel: Some(cancel.clone()) };
            let pending: Pending<DialogAnswer> = Box::pin(async move {
                match crate::portal::save_as(request, &cancel) {
                    crate::portal::SaveOutcome::Saved(answer) => answer,
                    crate::portal::SaveOutcome::Cancelled => Answer::Cancelled.into(),
                    crate::portal::SaveOutcome::Ambiguous { path, started_on } => DialogAnswer {
                        answer: Answer::Unavailable(crate::portal::AMBIGUOUS.into()),
                        settled_portal_path: None,
                        given: Some((path, started_on)),
                    },
                    crate::portal::SaveOutcome::UseRfd(why) => {
                        log::info!("portal save dialog unavailable ({why}), using rfd");
                        retried(dialog, bare, Kind::Save).await.into()
                    }
                }
            });
            (pending, shown)
        }
        kind => (plain_answer(retried(dialog, bare, kind)), Shown::default()),
    };
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    let (pending, shown) = (plain_answer(rfd_pick(dialog, d.kind)), Shown::default());
    // The worker can't be gone: it waits for this. If it were, its reply answers Unavailable.
    let _ = worker.send(pending);
    shown
}

fn plain_answer(pending: Pending) -> Pending<DialogAnswer> {
    Box::pin(async move { pending.await.into() })
}

/// rfd's dialog of `kind`, as an answer. On macOS creating the future shows the dialog, so this
/// runs where the dialog is to show.
fn rfd_pick(dialog: rfd::AsyncFileDialog, kind: Kind) -> Pending {
    let one = |file: Option<rfd::FileHandle>| file.map_or(Answer::Cancelled, |f| Answer::Paths(vec![f.path().to_path_buf()]));
    let saved = |file: Option<rfd::FileHandle>| file.map_or(Answer::Cancelled, |f| Answer::Saved { path: f.path().to_path_buf(), filter: None });
    match kind {
        Kind::Open { multiple: false } => {
            let picked = dialog.pick_file();
            Box::pin(async move { one(picked.await) })
        }
        Kind::Open { multiple: true } => {
            let picked = dialog.pick_files();
            Box::pin(async move {
                match picked.await {
                    Some(files) if !files.is_empty() => Answer::Paths(files.iter().map(|f| f.path().to_path_buf()).collect()),
                    _ => Answer::Cancelled,
                }
            })
        }
        Kind::Folder => {
            let picked = dialog.pick_folder();
            Box::pin(async move { one(picked.await) })
        }
        Kind::Save => {
            let picked = dialog.save_file();
            Box::pin(async move { saved(picked.await) })
        }
    }
}

/// rfd's dialog of `kind` on `dialog`, [`timed`], asked again on `bare` (no parent) when it
/// closed at once.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
fn retried(dialog: rfd::AsyncFileDialog, bare: rfd::AsyncFileDialog, kind: Kind) -> Pending {
    let start = Instant::now();
    Box::pin(timed(rfd_pick(dialog, kind), move || rfd_pick(bare, kind), move || start.elapsed()))
}

/// The answer of a pick, told apart from a dialog that never showed: an empty answer within
/// [`TOO_QUICK`](crate::portal::TOO_QUICK) is a portal that failed to show its dialog (#2999), not
/// a user's cancel, so the pick is asked once more through `again` (the dialog without a parent,
/// which some portals refuse). Empty at once again answers [`Answer::Unavailable`]. A slow empty
/// answer is the user's cancel. Every empty answer is logged. `now` reads a monotonic clock.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
pub(crate) async fn timed<F, G>(pick: F, again: impl FnOnce() -> G, now: impl Fn() -> Duration) -> Answer
where
    F: Future<Output = Answer>,
    G: Future<Output = Answer>,
{
    // Whether the dialog that gave `answer` closed at once. A later empty answer is logged here.
    let at_once = |answer: &Answer, since: Duration| {
        if !matches!(answer, Answer::Cancelled) {
            return false;
        }
        let open = now().saturating_sub(since);
        if open < crate::portal::TOO_QUICK {
            return true;
        }
        log::info!("the system file dialog ended without a file after {} ms", open.as_millis());
        false
    };
    let start = now();
    let answer = pick.await;
    if !at_once(&answer, start) {
        return answer;
    }
    log::info!("{}, asking once more", crate::portal::CLOSED_AT_ONCE);
    let start = now();
    let answer = again().await;
    if at_once(&answer, start) {
        log::warn!("{} again", crate::portal::CLOSED_AT_ONCE);
        return Answer::Unavailable(crate::portal::CLOSED_AT_ONCE.into());
    }
    answer
}

fn show_message<W: HasWindowHandle + HasDisplayHandle>(m: Message, parent: Option<&W>, reply: Reply) {
    #[cfg(target_os = "macos")]
    let parent = match crate::macos::sheet_parent(parent) {
        Ok(parent) => Some(parent),
        Err(why) => return reply.send(Answer::Unavailable(why)),
    };
    let level = match m.level {
        MessageLevel::Info => rfd::MessageLevel::Info,
        MessageLevel::Warning => rfd::MessageLevel::Warning,
        MessageLevel::Error => rfd::MessageLevel::Error,
    };
    let buttons = match m.buttons {
        MessageButtons::Ok => rfd::MessageButtons::Ok,
        MessageButtons::OkCancel => rfd::MessageButtons::OkCancel,
        MessageButtons::YesNo => rfd::MessageButtons::YesNo,
        MessageButtons::YesNoCancel => rfd::MessageButtons::YesNoCancel,
        MessageButtons::OkCustom(ok) => rfd::MessageButtons::OkCustom(ok),
        MessageButtons::OkCancelCustom(ok, cancel) => rfd::MessageButtons::OkCancelCustom(ok, cancel),
        MessageButtons::YesNoCancelCustom(yes, no, cancel) => rfd::MessageButtons::YesNoCancelCustom(yes, no, cancel),
    };
    let mut dialog = rfd::AsyncMessageDialog::new().set_level(level).set_title(m.title).set_description(m.description).set_buttons(buttons);
    if let Some(parent) = parent {
        dialog = dialog.set_parent(parent);
    }
    let Some(worker) = worker(reply) else { return };
    let shown = dialog.show();
    let _ = worker.send(Box::pin(async move {
        Answer::Message(match shown.await {
            rfd::MessageDialogResult::Ok => MessageResult::Ok,
            rfd::MessageDialogResult::Cancel => MessageResult::Cancel,
            rfd::MessageDialogResult::Yes => MessageResult::Yes,
            rfd::MessageDialogResult::No => MessageResult::No,
            rfd::MessageDialogResult::Custom(label) => MessageResult::Custom(label),
        })
        .into()
    }));
}

/// Shows the native Windows `IFileSaveDialog` on the dialog worker thread so the selected file
/// type (`GetFileTypeIndex`) is reported alongside the saved path.
#[cfg(target_os = "windows")]
fn windows_save_file(d: FileDialog, start: Option<usize>, parent_hwnd: Option<isize>) -> Answer {
    use winsafe::prelude::{Handle, shell_IFileDialog, shell_IModalWindow, shell_IShellItem};
    use winsafe::{self as w, co};

    let run = || -> w::HrResult<Answer> {
        let com = w::CoInitializeEx(co::COINIT::APARTMENTTHREADED | co::COINIT::DISABLE_OLE1DDE)?;
        // winsafe returns Ok(guard) for RPC_E_CHANGED_MODE, but COM failed to initialize STA and
        // must not be unbalanced with a CoUninitialize call on drop.
        if com.hr() == co::HRESULT::RPC_E_CHANGED_MODE {
            std::mem::forget(com);
            return Err(co::HRESULT::RPC_E_CHANGED_MODE);
        }
        let dialog = w::CoCreateInstance::<w::IFileSaveDialog>(&co::CLSID::FileSaveDialog, None::<&w::IUnknown>, co::CLSCTX::INPROC_SERVER)?;
        let start = start.filter(|&at| at < d.filters.len()).unwrap_or(0);
        let (default_ext, specs) = windows_filter_specs(&d.filters, start);
        if let Some(ext) = default_ext.as_deref() {
            dialog.SetDefaultExtension(ext)?;
        }
        dialog.SetFileTypes(&specs)?;
        if !d.filters.is_empty() {
            dialog.SetFileTypeIndex(u32::try_from(start + 1).unwrap_or(1))?;
        }
        if let Some(dir) = d.directory.as_deref().and_then(|p| p.to_str()) {
            let dir = dir
                .strip_prefix(r"\\?\UNC\")
                .map(|rest| format!(r"\\{rest}"))
                .unwrap_or_else(|| dir.strip_prefix(r"\\?\").unwrap_or(dir).to_string())
                .replace('/', r"\");
            if let Ok(item) = w::SHCreateItemFromParsingName::<w::IShellItem>(&dir, None::<&w::IBindCtx>) {
                dialog.SetFolder(&item)?;
            }
        }
        if let Some(name) = d.file_name.as_deref() {
            dialog.SetFileName(name)?;
        }
        if let Some(title) = d.title.as_deref() {
            dialog.SetTitle(title)?;
        }
        let owner = parent_hwnd.map(craft_win32::handle).unwrap_or(w::HWND::NULL);
        if !dialog.Show(&owner)? {
            return Ok(Answer::Cancelled);
        }
        let display = dialog.GetResult()?.GetDisplayName(co::SIGDN::FILESYSPATH)?;
        // winsafe's WString::Display turns malformed UTF-16 into a "PARSING ERROR: ..." string
        // instead of returning Err; never report that diagnostic as a saved filesystem path.
        if display.starts_with("PARSING ERROR: ") {
            return Ok(Answer::Unavailable(format!("Windows save dialog returned an unreadable path ({display})")));
        }
        let path = std::path::PathBuf::from(display);
        let filter = chosen_filter_index(dialog.GetFileTypeIndex().ok(), d.filters.len());
        Ok(Answer::Saved { path, filter })
    };
    match run() {
        Ok(answer) => answer,
        Err(hr) => Answer::Unavailable(format!("Windows save dialog failed: {hr}")),
    }
}

/// Converts dialog filters into Windows `COMDLG_FILTERSPEC` pairs and the initial default
/// extension (the starting filter's first non-glob suffix).
#[cfg(any(target_os = "windows", test))]
pub(crate) fn windows_filter_specs(filters: &[crate::Filter], start: usize) -> (Option<String>, Vec<(String, String)>) {
    let default_ext = filters
        .get(start)
        .and_then(|filter| crate::filter::patterns(&filter.extensions, false).into_iter().find_map(|ext| crate::service::supported_suffix(&ext)));
    let mut specs: Vec<(String, String)> = filters
        .iter()
        .map(|filter| {
            let patterns = crate::filter::patterns(&filter.extensions, false);
            let spec =
                if patterns.is_empty() { "*.*".to_string() } else { patterns.iter().map(|ext| format!("*.{ext}")).collect::<Vec<_>>().join(";") };
            (filter.name.clone(), spec)
        })
        .collect();
    if specs.is_empty() {
        specs.push(("All Files".to_string(), "*.*".to_string()));
    }
    (default_ext, specs)
}

/// Converts the 1-based index returned by `IFileDialog::GetFileTypeIndex` into a 0-based index
/// into the request's filters, returning `None` when no filters were offered or the index is out
/// of range.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn chosen_filter_index(one_based: Option<u32>, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    one_based.and_then(|index| usize::try_from(index).ok()).and_then(|index| index.checked_sub(1)).filter(|&index| index < count)
}

/// Starts a thread that waits for the dialog sent to it and answers through `reply`. `None` when
/// the thread couldn't start; `reply` is then dropped, which answers Unavailable.
fn worker(reply: Reply) -> Option<mpsc::Sender<Pending<DialogAnswer>>> {
    let (tx, rx) = mpsc::channel::<Pending<DialogAnswer>>();
    std::thread::Builder::new()
        .name("craft-dialogs".into())
        .spawn(move || {
            if let Ok(pending) = rx.recv() {
                reply.send(block_on(pending));
            }
        })
        .ok()?;
    Some(tx)
}

/// Runs `future` to completion on this thread, sleeping until it is woken.
fn block_on<F: Future>(future: F) -> F::Output {
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return output;
        }
        std::thread::park();
    }
}

#[cfg(test)]
pub(crate) mod windows_tests {
    use craft_ui::testing::trial;

    use super::{chosen_filter_index, windows_filter_specs};
    use crate::Filter;

    #[trial]
    fn windows_save_filters_build_specs_and_map_one_based_indices() {
        let filters = vec![Filter::new("PSD Document", &["psd", "psb"]), Filter::new("PNG", &["png"])];
        let (default_ext, specs) = windows_filter_specs(&filters, 0);
        assert_eq!(default_ext.as_deref(), Some("psd"));
        assert_eq!(specs, vec![("PSD Document".into(), "*.psd;*.psb".into()), ("PNG".into(), "*.png".into())]);
        let (second_ext, _) = windows_filter_specs(&filters, 1);
        assert_eq!(second_ext.as_deref(), Some("png"));
        assert_eq!(chosen_filter_index(Some(1), filters.len()), Some(0));
        assert_eq!(chosen_filter_index(Some(2), filters.len()), Some(1));
        assert_eq!(chosen_filter_index(Some(0), filters.len()), None);
        assert_eq!(chosen_filter_index(Some(3), filters.len()), None);
        assert_eq!(chosen_filter_index(None, filters.len()), None);

        let (empty_default, empty_specs) = windows_filter_specs(&[], 0);
        assert_eq!(empty_default, None);
        assert_eq!(empty_specs, vec![("All Files".into(), "*.*".into())]);
        assert_eq!(chosen_filter_index(Some(1), 0), None);

        let (glob_default, glob_specs) = windows_filter_specs(&[Filter::new("All", &["*"])], 0);
        assert_eq!(glob_default, None);
        assert_eq!(glob_specs, vec![("All".into(), "*.*".into())]);
    }
}
