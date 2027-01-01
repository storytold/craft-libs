#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Native only (rfd does not build for the web): file and message dialogs that never block the event loop.
//!
//! A blocking `rfd::FileDialog` or `rfd::MessageDialog` runs AppKit's modal loop
//! (`-[NSSavePanel runModal]`) inside winit's event handler on macOS. An event that arrives while
//! that loop spins (a file dragged over the window, the panel resized) re-enters the handler, winit
//! panics with "tried to handle event while another event is currently being handled", and since
//! the panic can't unwind out of the AppKit callback, the app aborts.
//!
//! [`Dialogs`] never blocks: [`Dialogs::ask`] and [`Dialogs::ask_message`] queue a request,
//! [`Dialogs::show_pending`] shows the first one at the end of the frame on the main thread, and
//! [`Dialogs::take_answers`] hands back `(then, Answer)` pairs on a later frame. `then` is the
//! app's own continuation (a command to re-run, a field to fill), so each app keeps its command
//! model. One dialog shows at a time; later requests wait in order.
//!
//! On macOS, Open and Folder show as a free-standing panel that doesn't block the window, as
//! native apps do; Save and message boxes show as a sheet on the parent window. Elsewhere every
//! dialog is a modal owned by the parent window.
#![warn(missing_docs)]

#[cfg(windows)]
mod blocked;
mod filter;
#[cfg(any(target_os = "macos", test))]
mod format_menu;
mod native;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
pub(crate) mod portal;
pub(crate) mod probe;
pub mod save;
#[cfg(test)]
pub(crate) mod save_tests;
pub mod service;
#[cfg(feature = "ui")]
pub mod ui;

/// The registrations of this crate's UI types, for its integration binary.
#[cfg(feature = "screen-testing")]
pub mod testing {

    #[cfg(feature = "suite")]
    craft_ui::registry!();
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

pub use filter::Filter;

/// Wakes the app's event loop so it runs a frame (`ctx.request_repaint()` in an egui app). Called
/// from any thread when a dialog has answered or stopped.
pub use craft_host::Wake;

/// Runs around a native dialog's blocking show: it gets the show as a closure and calls it once, so the app can mark
/// the wait as waiting for the user.
pub type ShowHook = Box<dyn FnMut(&mut dyn FnMut())>;

/// Answers every request instead of a native dialog (tests and automation).
pub type Override = Box<dyn FnMut(&Request) -> Answer>;

/// Which file dialog to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Choose existing files: one, or several when `multiple`.
    Open {
        /// Whether the user may choose more than one file.
        multiple: bool,
    },
    /// Choose one folder.
    Folder,
    /// Choose where to write a file.
    Save,
}

/// A file dialog request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDialog {
    /// Which dialog to show.
    pub kind: Kind,
    /// The dialog's title, or its message line on macOS, where panels have no title bar.
    pub title: Option<String>,
    /// The default button's label, where the platform lets an app set it: the Open and Folder
    /// panels on macOS and the portal's Save dialog on Linux and the BSDs. rfd's dialogs (Windows,
    /// Save on macOS, and Open and Folder on Linux and the BSDs) have no such setting, so their
    /// button stays as the system draws it.
    pub accept_label: Option<String>,
    /// The file types to offer. Extensions match in any letter case on every platform.
    pub filters: Vec<Filter>,
    /// The folder the dialog starts in.
    pub directory: Option<PathBuf>,
    /// The file name a Save dialog suggests.
    pub file_name: Option<String>,
    /// The label of the file type menu a macOS Save panel with two or more file types shows; `None` shows
    /// [`FORMAT_LABEL`]. Other platforms' dialogs label their menu themselves.
    pub format_label: Option<String>,
}

/// How the portal's Save dialog shows a request ([`Dialogs::ask_save`]): in a sandbox, and when the
/// service asks again for a name the document portal did not grant. The default shows a request as
/// [`FileDialog`] alone describes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SaveHint {
    /// The dialog shows `file_name` with its extension instead of the stem: the document portal
    /// grants only the exact name the dialog answers.
    pub keeps_extension: bool,
    /// The index of the filter the dialog starts on. When no valid index is given, `picked_type`
    /// starts on the filter with the longest matching suffix, with the first filter winning ties.
    /// Without `picked_type`, the first matching filter is used. If none match, the dialog starts
    /// on the first offered filter.
    pub filter: Option<usize>,
    /// The recipient can settle an offered suffix removed from the portal's suggested name.
    pub picked_type: bool,
}

/// The English label of the macOS Save panel's file type menu.
pub const FORMAT_LABEL: &str = "Format:";

impl FileDialog {
    /// A dialog of `kind` with nothing else set.
    pub fn new(kind: Kind) -> Self {
        Self { kind, title: None, accept_label: None, filters: Vec::new(), directory: None, file_name: None, format_label: None }
    }

    /// Choose one existing file.
    pub fn open() -> Self {
        Self::new(Kind::Open { multiple: false })
    }

    /// Choose one or more existing files.
    pub fn open_many() -> Self {
        Self::new(Kind::Open { multiple: true })
    }

    /// Choose a folder.
    pub fn folder() -> Self {
        Self::new(Kind::Folder)
    }

    /// Choose where to save.
    pub fn save() -> Self {
        Self::new(Kind::Save)
    }

    /// Sets the dialog's title (its message line on macOS).
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the default button's label, where the platform lets an app set it; see
    /// [`accept_label`](FileDialog::accept_label).
    /// An empty or blank label is no label: the button keeps its own.
    pub fn accept_label(mut self, label: impl Into<String>) -> Self {
        self.accept_label = Some(label.into()).filter(|label| !label.trim().is_empty());
        self
    }

    /// Adds a file type: `name` as the dialog lists it, `extensions` without the dot.
    pub fn filter(mut self, name: impl Into<String>, extensions: &[&str]) -> Self {
        self.filters.push(Filter::new(name, extensions));
        self
    }

    /// Sets the folder the dialog opens in.
    pub fn directory(mut self, directory: impl Into<PathBuf>) -> Self {
        self.directory = Some(directory.into());
        self
    }

    /// Sets the file name a Save dialog suggests.
    pub fn file_name(mut self, file_name: impl Into<String>) -> Self {
        self.file_name = Some(file_name.into());
        self
    }

    /// Sets the label of the macOS Save panel's file type menu, in the app's language.
    pub fn format_label(mut self, label: impl Into<String>) -> Self {
        self.format_label = Some(label.into());
        self
    }
}

/// The icon a message box shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageLevel {
    /// An informational icon.
    #[default]
    Info,
    /// A warning icon.
    Warning,
    /// An error icon.
    Error,
}

/// The buttons a message box offers. The custom variants name the buttons, in the order of the
/// plain variant they replace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MessageButtons {
    /// One OK button.
    #[default]
    Ok,
    /// OK and Cancel.
    OkCancel,
    /// Yes and No.
    YesNo,
    /// Yes, No and Cancel.
    YesNoCancel,
    /// One button with this label.
    OkCustom(String),
    /// Two buttons with these labels, in the order of OK and Cancel.
    OkCancelCustom(String, String),
    /// Three buttons with these labels, in the order of Yes, No and Cancel.
    YesNoCancelCustom(String, String, String),
}

/// The button a message box was closed with. A custom button answers with its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageResult {
    /// OK.
    Ok,
    /// Cancel.
    Cancel,
    /// Yes.
    Yes,
    /// No.
    No,
    /// A custom button, by its label.
    Custom(String),
}

/// A message box request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    /// The icon.
    pub level: MessageLevel,
    /// The box's title.
    pub title: String,
    /// The body text.
    pub description: String,
    /// The buttons offered.
    pub buttons: MessageButtons,
}

/// What [`Dialogs`] was asked to show, as an [`Override`] sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// A file dialog.
    File(FileDialog),
    /// A message box.
    Message(Message),
}

/// How a dialog ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The user closed a file dialog without choosing.
    Cancelled,
    /// The chosen files or folder.
    Paths(Vec<PathBuf>),
    /// A Save panel's answer: the name as typed and the file type picked, when the panel reports it (the portal's
    /// current filter, or the macOS panel's Format menu; rfd reports `None`).
    Saved {
        /// The name as typed. The macOS panel keeps only the last part of an extension with a dot in
        /// it: `backup` saved as a `tar.gz` type is `backup.gz` here, and `backup.tar.gz` from
        /// [`FilePanels`](crate::service::FilePanels).
        path: PathBuf,
        /// The index of the picked filter, when the panel reports it.
        filter: Option<usize>,
    },
    /// The button a message box was closed with.
    Message(MessageResult),
    /// No dialog could be shown, it stopped without an answer, or a macOS Save sheet did not take the
    /// name of the format chosen in its Format menu; the text says why. Report it as an error rather
    /// than taking it for Cancel.
    Unavailable(String),
}

/// A native result with optional name information for the file service. The public answer still
/// carries the exact path the panel returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DialogAnswer {
    pub(crate) answer: Answer,
    /// The name an unchanged portal stem takes under the picked-type policy, or the one an in-app chooser's answer takes
    /// under the policy it opened with, or the name to save under where a macOS Save sheet changed only the last part of
    /// an extension (`backup.gz` for `backup.tar.gz`).
    /// The answered path itself where the sheet returned the type's extension in another spelling (a decomposed `é`).
    pub(crate) settled_portal_path: Option<PathBuf>,
    /// The path and the file type (an index into the filters) the user gave a Save panel that opened and then answered
    /// [`Answer::Unavailable`], for the in-app chooser to start from. The type is the one the panel started on when it
    /// did not tell the one picked.
    pub(crate) given: Option<(PathBuf, Option<usize>)>,
}

impl From<Answer> for DialogAnswer {
    fn from(answer: Answer) -> Self {
        Self { answer, settled_portal_path: None, given: None }
    }
}

/// A [`DialogAnswer`] as its panel closed.
pub(crate) struct PanelAnswer {
    pub(crate) answer: DialogAnswer,
    /// No file was found at the name a Save panel answered as it closed, so the panel cannot have asked about replacing
    /// one. A symbolic link that leads to no file counts as none, and so does a name that cannot be looked up.
    pub(crate) free: bool,
}

impl From<DialogAnswer> for PanelAnswer {
    fn from(answer: DialogAnswer) -> Self {
        let free = match &answer.answer {
            // The document portal puts a file at the name it answers with. A panel can follow links, so this does too.
            Answer::Saved { path, .. } => !service::in_document_portal(path) && std::fs::metadata(path).is_err(),
            _ => false,
        };
        Self { answer, free }
    }
}

/// The answer of a dialog whose worker ended without answering (it panicked, or couldn't start).
pub(crate) const STOPPED: &str = "the dialog stopped without an answer";

/// Hands one dialog's answer back to [`Dialogs`] from any thread, and wakes the app. Dropped
/// without an answer (a worker that panicked or never started), it still wakes the app, which then
/// answers [`Answer::Unavailable`], so a dialog never stays open for good.
pub(crate) struct Reply {
    tx: Option<Sender<PanelAnswer>>,
    wake: Wake,
}

impl Reply {
    pub(crate) fn send(mut self, answer: impl Into<DialogAnswer>) {
        if let Some(tx) = self.tx.take() {
            let answer: DialogAnswer = answer.into();
            // The app gone meanwhile has no use for the answer.
            let _ = tx.send(answer.into());
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        // The sender goes first, so the woken app sees either the answer or the disconnect.
        self.tx = None;
        self.wake.wake();
    }
}

/// Who shows a request.
enum Show {
    Native,
    Override(Override),
    /// Tests: a stand-in for the native dialog that answers (or doesn't) through the reply.
    #[cfg(test)]
    Custom(Box<dyn FnMut(Request, Reply) -> native::Shown>),
}

/// The dialog on screen.
struct Open<T> {
    then: T,
    answer: Receiver<PanelAnswer>,
    shown: native::Shown,
    /// An Open or Folder dialog, which [`Dialogs::cancel_open_if`] sets aside when nobody waits
    /// for it, since it cannot be closed from outside.
    may_set_aside: bool,
}

/// The app's dialogs: a queue of requests, the one on screen, and the answers not yet taken.
///
/// `T` is the app's continuation for an answer. It stays on the main thread: no `Send` bound.
pub struct Dialogs<T> {
    wake: Wake,
    queue: VecDeque<(Request, SaveHint, T)>,
    open: Option<Open<T>>,
    /// Open or Folder dialogs still on screen that nobody waits for any more; their late answers
    /// still come back from [`Self::take_answers`], for the caller to drop.
    set_aside: Vec<Open<T>>,
    answers: Vec<(T, PanelAnswer)>,
    show: Show,
    hook: Option<ShowHook>,
    /// Tests: the hint of each request shown, in order.
    #[cfg(test)]
    hints_shown: Vec<SaveHint>,
}

impl<T> Dialogs<T> {
    /// A dialog queue that calls `wake` when an answer arrives.
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            queue: VecDeque::new(),
            open: None,
            set_aside: Vec::new(),
            answers: Vec::new(),
            show: Show::Native,
            hook: None,
            #[cfg(test)]
            hints_shown: Vec::new(),
        }
    }

    /// Runs `hook` around every native dialog's blocking show.
    pub fn set_show_hook(&mut self, hook: ShowHook) {
        self.hook = Some(hook);
    }

    /// Queues a file dialog. It shows at the next [`Self::show_pending`] once the dialogs asked
    /// before it have answered; its answer comes back with `then`.
    pub fn ask(&mut self, dialog: FileDialog, then: T) {
        self.push(Request::File(dialog), SaveHint::default(), then);
    }

    /// Queues a Save dialog shown as `hint` says, like [`Self::ask`].
    pub(crate) fn ask_save(&mut self, dialog: FileDialog, hint: SaveHint, then: T) {
        self.push(Request::File(dialog), hint, then);
    }

    /// Queues a message box, like [`Self::ask`].
    pub fn ask_message(&mut self, message: Message, then: T) {
        self.push(Request::Message(message), SaveHint::default(), then);
    }

    fn push(&mut self, request: Request, hint: SaveHint, then: T) {
        if self.open.is_some() {
            self.raise();
        }
        self.queue.push_back((request, hint, then));
        self.wake.wake();
    }

    /// Shows the next queued request unless a dialog is open. Call it on the main thread at the end
    /// of every frame, with the window as `parent`. On macOS, Save and message boxes need the
    /// parent (they show as its sheet) and answer [`Answer::Unavailable`] without one.
    pub fn show_pending<W: HasWindowHandle + HasDisplayHandle>(&mut self, parent: Option<&W>) {
        self.poll();
        while self.open.is_none() {
            let Some((request, hint, then)) = self.queue.pop_front() else { return };
            #[cfg(test)]
            self.hints_shown.push(hint);
            let may_set_aside = matches!(&request, Request::File(d) if matches!(d.kind, Kind::Open { .. } | Kind::Folder));
            let (tx, answer) = mpsc::channel();
            let reply = Reply { tx: Some(tx), wake: self.wake.clone() };
            // A panic while showing (rfd's own checks) must not unwind into winit's handler.
            let shown = match &mut self.show {
                Show::Override(answer_with) => {
                    catch_unwind(AssertUnwindSafe(|| reply.send(answer_with(&request)))).map(|()| native::Shown::default())
                }
                Show::Native => catch_unwind(AssertUnwindSafe(|| {
                    let (mut asked, mut shown) = (Some((request, reply)), None);
                    let mut run = || {
                        if let Some((request, reply)) = asked.take() {
                            shown = Some(native::show(request, hint, parent, reply));
                        }
                    };
                    match &mut self.hook {
                        Some(hook) => hook(&mut run),
                        None => run(),
                    }
                    shown.unwrap_or_default()
                })),
                #[cfg(test)]
                Show::Custom(show) => catch_unwind(AssertUnwindSafe(|| show(request, reply))),
            };
            let shown = match shown {
                Ok(shown) => shown,
                Err(panic) => {
                    let why = panic_text(panic.as_ref()).unwrap_or(STOPPED);
                    self.answers.push((then, unavailable(format!("the dialog couldn't be shown: {why}"))));
                    continue;
                }
            };
            self.open = Some(Open { then, answer, shown, may_set_aside });
            self.poll();
        }
    }

    /// The answers that came in since the last call, in the order the dialogs were asked.
    pub fn take_answers(&mut self) -> Vec<(T, Answer)> {
        self.take_panel_answers().into_iter().map(|(then, panel)| (then, panel.answer.answer)).collect()
    }

    /// Collects the answers together with native name information used by the file service.
    pub(crate) fn take_panel_answers(&mut self) -> Vec<(T, PanelAnswer)> {
        self.poll();
        std::mem::take(&mut self.answers)
    }

    /// A dialog is on screen, or its answer hasn't been collected yet (by [`Self::show_pending`]
    /// or [`Self::take_answers`]).
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Brings the open free-standing panel (Open or Folder on macOS) to the front, for a command
    /// that would show it again. Does nothing elsewhere, where dialogs are modal to the window.
    pub fn raise(&self) {
        #[cfg(target_os = "macos")]
        if let Some(panel) = self.open.as_ref().and_then(|open| open.shown.panel.as_ref()) {
            macos::raise(panel);
        }
    }

    /// Requests waiting behind the open dialog.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Answers every request with `answer_with` instead of a native dialog (tests and automation);
    /// `None` shows native dialogs again. The answers still come back from
    /// [`Self::take_answers`], after [`Self::show_pending`], like real ones.
    pub fn set_override(&mut self, answer_with: Option<Override>) {
        self.show = answer_with.map_or(Show::Native, Show::Override);
    }

    /// Stops the open dialog when `gone` says nobody waits for its answer any more (its pick was
    /// forgotten): a portal Save closes. An Open or Folder dialog cannot be closed from outside, so
    /// it is set aside and the next request shows beside it; its answer still comes as usual and
    /// the caller drops it. Other dialogs stay open until they answer. Says whether the dialog was
    /// set aside.
    pub(crate) fn cancel_open_if(&mut self, gone: impl FnOnce(&T) -> bool) -> bool {
        if let Some(open) = &mut self.open
            && gone(&open.then)
        {
            open.shown.cancel_save();
            if open.may_set_aside
                && let Some(open) = self.open.take()
            {
                self.set_aside.push(open);
                return true;
            }
        }
        false
    }

    /// Tests: show requests through `show` instead of a native dialog.
    #[cfg(test)]
    fn set_custom(&mut self, show: impl FnMut(Request, Reply) -> native::Shown + 'static) {
        self.show = Show::Custom(Box::new(show));
    }

    /// Moves the open dialog's answer, and those of the dialogs set aside, once in, to the answers.
    fn poll(&mut self) {
        for open in std::mem::take(&mut self.set_aside) {
            match open.answer.try_recv() {
                Ok(answer) => self.answers.push((open.then, answer)),
                Err(TryRecvError::Empty) => self.set_aside.push(open),
                Err(TryRecvError::Disconnected) => self.answers.push((open.then, unavailable(STOPPED.into()))),
            }
        }
        let Some(open) = &self.open else { return };
        let answer = match open.answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => unavailable(STOPPED.into()),
        };
        if let Some(open) = self.open.take() {
            self.answers.push((open.then, answer));
        }
    }
}

/// The answer of a dialog that could not be shown or stopped, which says `why`.
fn unavailable(why: String) -> PanelAnswer {
    PanelAnswer { answer: Answer::Unavailable(why).into(), free: false }
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> Option<&str> {
    panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str))
}

#[cfg(all(test, feature = "screen-testing"))]
extern crate self as craft_dialogs;
#[cfg(all(test, feature = "screen-testing"))]
#[path = "../tests/it/main.rs"]
pub(crate) mod integration;

#[cfg(test)]
fn main() {
    craft_ui::registry!();
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register]));
}
