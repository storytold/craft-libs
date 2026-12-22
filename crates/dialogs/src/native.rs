//! Native dialogs through rfd's async dialogs, with a worker thread that waits for the answer.
//!
//! How rfd 0.17.2 shows a dialog (from its source):
//! - macOS: creating the future begins the panel, so it happens here on the main thread. The async
//!   path is always a sheet: on the parent's window, else the app's main or first window
//!   (`backend/macos/modal_future.rs:71-75`). Without a running app and a window it falls back to
//!   the blocking `runModal` (`modal_future.rs:79-118`), the crash this crate exists to avoid, so
//!   a sheet starts only with a parent in a running app ([`crate::macos::sheet_parent`]). Open and
//!   Folder don't go through rfd at all on macOS: see [`crate::macos`].
//! - Windows: the dialog runs on a thread rfd starts when the worker first polls the future.
//! - Linux and the BSDs: the desktop portal (zenity as a fallback) works when the worker polls the
//!   future; rfd's optional GTK3 backend runs on rfd's own GTK thread. A portal that cannot show
//!   its dialog answers "nothing picked" at once, which reads like a cancel; [`timed`] tells the
//!   two apart by how long the dialog was open. Message boxes don't go through rfd there: the
//!   crate runs zenity itself ([`crate::zenity`]), because rfd's reading of zenity's answer can
//!   answer the extra button (Don't Save) for Escape.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
use std::time::{Duration, Instant};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::{Answer, DialogAnswer, FileDialog, Kind, Message, Reply, Request, SaveHint};
#[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
use crate::{MessageButtons, MessageLevel, MessageResult};

type Pending<T = Answer> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What [`crate::Dialogs`] keeps while a dialog is on screen: on macOS, the free-standing panel to
/// raise; on Linux and the BSDs, the cancel of a portal Save in flight, or the close of a zenity
/// message box.
#[derive(Default)]
pub(crate) struct Shown {
    /// The free-standing Open or Folder panel.
    #[cfg(target_os = "macos")]
    pub(crate) panel: Option<crate::macos::Panel>,
    /// Stops the portal Save this dialog is.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    pub(crate) cancel: Option<crate::portal::Cancel>,
    /// Set, closes the zenity message box this dialog is.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    pub(crate) close: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl Shown {
    /// Closes the portal Save or the zenity message box this dialog is; other dialogs cannot be
    /// closed from outside.
    pub(crate) fn close(&mut self) {
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
        {
            if let Some(cancel) = self.cancel.take() {
                cancel.cancel();
            }
            if let Some(close) = self.close.take() {
                close.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
}

pub(crate) fn show<W: HasWindowHandle + HasDisplayHandle>(request: Request, hint: SaveHint, parent: Option<&W>, reply: Reply) -> Shown {
    // rfd quietly drops a parent whose handles it can't get; the checks below need to know.
    let parent = parent.filter(|w| w.window_handle().is_ok() && w.display_handle().is_ok());
    match request {
        Request::File(dialog) => show_file(dialog, hint, parent, reply),
        Request::Message(message) => show_message(message, parent, reply),
    }
}

/// Shows `d`; only the portal's Save dialog reads `hint`.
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
            let parent_id = crate::portal::parent_id(parent.and_then(|p| p.window_handle().ok()).map(|h| h.as_raw()));
            let request = crate::portal::SaveRequest::new(&d, hint, parent_id);
            let cancel = crate::portal::Cancel::default();
            let shown = Shown { cancel: Some(cancel.clone()), ..Shown::default() };
            let pending: Pending<DialogAnswer> = Box::pin(async move {
                match crate::portal::save_as(request, &cancel) {
                    crate::portal::SaveOutcome::Saved(answer) => answer,
                    crate::portal::SaveOutcome::Cancelled => Answer::Cancelled.into(),
                    crate::portal::SaveOutcome::Unavailable(why) => Answer::Unavailable(why).into(),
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
/// answer is the user's cancel. `now` reads a monotonic clock.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
pub(crate) async fn timed<F, G>(pick: F, again: impl FnOnce() -> G, now: impl Fn() -> Duration) -> Answer
where
    F: Future<Output = Answer>,
    G: Future<Output = Answer>,
{
    let at_once = |answer: &Answer, since: Duration| matches!(answer, Answer::Cancelled) && now().saturating_sub(since) < crate::portal::TOO_QUICK;
    let start = now();
    let answer = pick.await;
    if !at_once(&answer, start) {
        return answer;
    }
    let start = now();
    let answer = again().await;
    if at_once(&answer, start) { Answer::Unavailable(crate::portal::CLOSED_AT_ONCE.into()) } else { answer }
}

/// The X11 window behind `parent`: zenity 3's `--attach`, and the window zenity's box becomes a dialog of.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
fn x11_window<W: HasWindowHandle>(parent: &W) -> Option<std::ffi::c_ulong> {
    use raw_window_handle::RawWindowHandle;
    match parent.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => Some(handle.window),
        RawWindowHandle::Xcb(handle) => Some(std::ffi::c_ulong::from(handle.window.get())),
        _ => None,
    }
}

/// Linux and the BSDs: the box is zenity's, run by the crate ([`crate::zenity`]) on a worker.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
fn show_message<W: HasWindowHandle + HasDisplayHandle>(m: Message, parent: Option<&W>, reply: Reply) -> Shown {
    // The box can be the parent's dialog only in an X11 session: in a Wayland one zenity opens on Wayland, an XWayland
    // parent's included, and its box is a window of its own.
    let parent_xid = parent.and_then(x11_window).filter(|_| crate::alerts::x11_session(|name| std::env::var_os(name)));
    let close = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed = Arc::clone(&close);
    if let Some(worker) = worker(reply) {
        let _ = worker.send(Box::pin(async move { crate::zenity::run(&m, parent_xid, &closed).into() }));
    }
    Shown { close: Some(close), ..Shown::default() }
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
fn show_message<W: HasWindowHandle + HasDisplayHandle>(m: Message, parent: Option<&W>, reply: Reply) -> Shown {
    #[cfg(target_os = "macos")]
    let parent = match crate::macos::sheet_parent(parent) {
        Ok(parent) => Some(parent),
        Err(why) => {
            reply.send(Answer::Unavailable(why));
            return Shown::default();
        }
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
    let Some(worker) = worker(reply) else { return Shown::default() };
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
    Shown::default()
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
