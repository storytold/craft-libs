//! The open window as the command layer's host. An agent's command runs on a worker thread against [`Window`], which
//! hands each host call to the UI thread and waits for its answer; the UI thread answers through the editor's own
//! steps ([`WindowCalls::answer`]): an edit is one undo step in the theme's draft followed by the editor's Save, a new
//! theme is New Theme's, Use in All Apps and Delete are the Library panel's, an export is Export › Theme File's. Store
//! writes land in later frames, so a call that writes waits for the step's landed signal ([`DocumentsOutput::saved`],
//! [`DocumentsOutput::imported`], [`DocumentsOutput::exported`], the delete results of [`LibraryHost::poll`]) before it
//! is answered. The UI thread never waits.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use craft_mcp::roots::Access;
use craft_theme::format::{self, ThemeFile};
use craft_theme::{ThemeDef, ThemeId};
use craft_theme_automation::{
    Code, CommandError, Committed, Files, Host, Listed, Loaded, Origin, Planned, Route, SessionInfo, Step, builtin_copy, read_import,
};
use craft_theme_store::{Accepted, FileId, FileStamp, Op, OpOutput, Scope, SelectionChange, StoreError, SuiteClient};

use crate::document::{DocumentCx, DocumentsOutput, ShownDocument, ThemeCommands, ThemeDocuments};
use crate::library::{LibraryAction, LibraryHost, Unsaved};
use crate::listing::{RootTheme, ThemeLibrary, ThemeList, ThemeOrigin};
use crate::session::{SessionEdit, SessionKey, Sessions};

/// Wakes the UI thread: a call or a finished command waits for it.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What a command asks the window.
pub(crate) enum Ask {
    Info,
    Shown,
    List,
    Load(ThemeId),
    Commit(Box<Loaded>, Box<Planned>),
    Create(Box<ThemeDef>),
    Import(PathBuf, bool),
    Export(ThemeId, PathBuf, bool),
    Selection,
    Use(Scope, SelectionChange),
    ShowInApps(ThemeId, bool),
    Delete(ThemeId),
}

/// The window's answer to an [`Ask`].
pub(crate) enum Answer {
    Info(SessionInfo),
    Shown(Option<ThemeId>),
    List(Result<Vec<Listed>, CommandError>),
    Load(Result<Box<Loaded>, CommandError>),
    Committed(Result<Committed, CommandError>),
    Id(Result<ThemeId, CommandError>),
    Path(Result<PathBuf, CommandError>),
    Selection(Box<Accepted>),
    /// A use, a show or hide in apps (true) or a delete (whether it was made).
    Done(Result<bool, CommandError>),
}

/// One host call on its way to the UI thread, with where its answer goes.
pub(crate) struct Call {
    pub(crate) ask: Ask,
    pub(crate) reply: Sender<Answer>,
}

/// The command layer's host on the worker thread: each call goes to the UI thread, which answers it in a later frame.
/// A call the window doesn't answer in [`craft_automation::REPLY_DEADLINE`] (the window stopped drawing, the link
/// stopped) fails with `busy`.
pub(crate) struct Window {
    calls: Sender<Call>,
    wake: Wake,
}

impl Window {
    pub(crate) fn new(calls: Sender<Call>, wake: Wake) -> Self {
        Window { calls, wake }
    }

    fn ask(&self, ask: Ask) -> Option<Answer> {
        let (reply, answer) = std::sync::mpsc::channel();
        self.calls.send(Call { ask, reply }).ok()?;
        (self.wake)();
        answer.recv_timeout(craft_automation::REPLY_DEADLINE).ok()
    }
}

fn busy() -> CommandError {
    CommandError::new(Code::Busy)
}

impl Host for Window {
    fn info(&self) -> SessionInfo {
        match self.ask(Ask::Info) {
            Some(Answer::Info(info)) => info,
            _ => SessionInfo {
                route: Route::Window,
                reason: WINDOW_REASON.into(),
                library: true,
                trusted_paths: false,
                read_roots: Vec::new(),
                write_roots: Vec::new(),
            },
        }
    }

    fn shown(&self) -> Option<ThemeId> {
        match self.ask(Ask::Shown) {
            Some(Answer::Shown(shown)) => shown,
            _ => None,
        }
    }

    fn list(&mut self) -> Result<Vec<Listed>, CommandError> {
        match self.ask(Ask::List) {
            Some(Answer::List(list)) => list,
            _ => Err(busy()),
        }
    }

    fn load(&mut self, id: &ThemeId) -> Result<Loaded, CommandError> {
        match self.ask(Ask::Load(id.clone())) {
            Some(Answer::Load(loaded)) => loaded.map(|loaded| *loaded),
            _ => Err(busy()),
        }
    }

    fn commit(&mut self, loaded: &Loaded, planned: &Planned) -> Result<Committed, CommandError> {
        match self.ask(Ask::Commit(Box::new(loaded.clone()), Box::new(planned.clone()))) {
            Some(Answer::Committed(committed)) => committed,
            _ => Err(busy()),
        }
    }

    fn create(&mut self, theme: ThemeDef) -> Result<ThemeId, CommandError> {
        match self.ask(Ask::Create(Box::new(theme))) {
            Some(Answer::Id(id)) => id,
            _ => Err(busy()),
        }
    }

    fn import(&mut self, path: &Path, as_copy: bool) -> Result<ThemeId, CommandError> {
        match self.ask(Ask::Import(path.to_path_buf(), as_copy)) {
            Some(Answer::Id(id)) => id,
            _ => Err(busy()),
        }
    }

    fn export(&mut self, id: &ThemeId, path: &Path, replace: bool) -> Result<PathBuf, CommandError> {
        match self.ask(Ask::Export(id.clone(), path.to_path_buf(), replace)) {
            Some(Answer::Path(path)) => path,
            _ => Err(busy()),
        }
    }

    fn selection(&mut self) -> Result<Accepted, CommandError> {
        match self.ask(Ask::Selection) {
            Some(Answer::Selection(accepted)) => Ok(*accepted),
            _ => Err(busy()),
        }
    }

    fn use_theme(&mut self, scope: Scope, change: SelectionChange) -> Result<(), CommandError> {
        match self.ask(Ask::Use(scope, change)) {
            Some(Answer::Done(done)) => done.map(|_| ()),
            _ => Err(busy()),
        }
    }

    fn show_in_apps(&mut self, id: &ThemeId, shown: bool) -> Result<(), CommandError> {
        match self.ask(Ask::ShowInApps(id.clone(), shown)) {
            Some(Answer::Done(done)) => done.map(|_| ()),
            _ => Err(busy()),
        }
    }

    fn delete(&mut self, id: &ThemeId) -> Result<bool, CommandError> {
        match self.ask(Ask::Delete(id.clone())) {
            Some(Answer::Done(deleted)) => deleted,
            _ => Err(busy()),
        }
    }
}

/// The window's parts a host call reads and runs on: the gallery's suite client, file service, library follow-up,
/// listed themes, open sessions, document steps, Library panel host and the document shown.
#[non_exhaustive]
pub struct WindowCx<'a> {
    /// The suite client.
    pub suite: &'a mut SuiteClient,
    /// The file service.
    pub files: &'a dyn craft_host::Files,
    /// The library follow-up that opens library themes.
    pub library: &'a mut ThemeLibrary,
    /// The listed themes.
    pub list: &'a ThemeList,
    /// The open sessions.
    pub sessions: &'a mut Sessions,
    /// The document steps.
    pub documents: &'a mut ThemeDocuments,
    /// The Library panel's host, which runs Use in All Apps and asks before a delete.
    pub library_host: &'a mut LibraryHost,
    /// The document shown.
    pub shown: &'a SessionKey,
}

impl<'a> WindowCx<'a> {
    /// The parts of a window: `suite`, `files`, the `library` follow-up and its `list`, the open `sessions`, the
    /// `documents` steps, the `library_host` and the document `shown`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        suite: &'a mut SuiteClient,
        files: &'a dyn craft_host::Files,
        library: &'a mut ThemeLibrary,
        list: &'a ThemeList,
        sessions: &'a mut Sessions,
        documents: &'a mut ThemeDocuments,
        library_host: &'a mut LibraryHost,
        shown: &'a SessionKey,
    ) -> Self {
        WindowCx { suite, files, library, list, sessions, documents, library_host, shown }
    }

    fn documents_cx<'b>(&'b mut self, key: &'b SessionKey) -> (&'b mut ThemeDocuments, DocumentCx<'b>) {
        (&mut *self.documents, DocumentCx::new(&mut *self.suite, self.files, &mut *self.library, self.list, &mut *self.sessions, key))
    }
}

/// A call that waits for something to land before it is answered.
enum Waiting {
    /// An edit of a theme whose session is opening: made once it can take edits.
    Commit { loaded: Box<Loaded>, planned: Box<Planned>, reply: Sender<Answer> },
    /// The library save that follows an edit.
    Saved { key: SessionKey, reply: Sender<Answer> },
    /// An import into the library, by store request: a new theme (through the document steps) or a file.
    Imported { request: u64, reply: Sender<Answer> },
    /// An export of a theme whose session is opening.
    Export { id: ThemeId, path: PathBuf, reply: Sender<Answer> },
    /// The theme file being written at `path`.
    Exported { path: PathBuf, reply: Sender<Answer> },
    /// The selection change of a use.
    Use { reply: Sender<Answer> },
    /// A show or hide in apps, by store request.
    ShowInApps { request: u64, reply: Sender<Answer> },
    /// A delete: the person's answer, then the store's.
    Delete { id: FileId, reply: Sender<Answer> },
}

/// The UI thread's side of [`Window`]: the calls the worker sent and those waiting for a landing.
pub(crate) struct WindowCalls {
    calls: Receiver<Call>,
    waiting: Vec<Waiting>,
}

impl WindowCalls {
    pub(crate) fn new(calls: Receiver<Call>) -> Self {
        WindowCalls { calls, waiting: Vec::new() }
    }

    /// Takes what landed this frame: saves, imports and exports of the document steps.
    pub(crate) fn take_landed(&mut self, out: &DocumentsOutput) {
        if self.waiting.is_empty() {
            return;
        }
        for (key, result) in &out.saved {
            self.settle(|waiting| match waiting {
                Waiting::Saved { key: waited, reply } if waited == key => {
                    let committed = result.clone().map(|version| Committed { version, changed: true }).map_err(CommandError::from);
                    let _ = reply.send(Answer::Committed(committed));
                    true
                }
                _ => false,
            });
        }
        for (request, result) in &out.imported {
            self.settle(|waiting| match waiting {
                Waiting::Imported { request: waited, reply } if waited == request => {
                    let _ = reply.send(Answer::Id(result.clone().map_err(CommandError::from)));
                    true
                }
                _ => false,
            });
        }
        for (path, result) in &out.exported {
            self.settle(|waiting| match waiting {
                Waiting::Exported { path: waited, reply } if waited == path => {
                    let written = result.clone().map(|()| path.clone()).map_err(|why| CommandError::invalid(format!("io: {why}")));
                    let _ = reply.send(Answer::Path(written));
                    true
                }
                _ => false,
            });
        }
    }

    /// Takes the deletes that landed ([`LibraryHost::poll`]) and the delete question declined.
    pub(crate) fn take_deletes(&mut self, landed: &[(FileId, Result<(), StoreError>)], declined: Option<&FileId>) {
        if self.waiting.is_empty() {
            return;
        }
        for (id, result) in landed {
            self.settle(|waiting| match waiting {
                Waiting::Delete { id: waited, reply } if waited == id => {
                    let _ = reply.send(Answer::Done(result.clone().map(|()| true).map_err(CommandError::from)));
                    true
                }
                _ => false,
            });
        }
        if let Some(id) = declined {
            self.settle(|waiting| match waiting {
                Waiting::Delete { id: waited, reply } if waited == id => {
                    let _ = reply.send(Answer::Done(Ok(false)));
                    true
                }
                _ => false,
            });
        }
    }

    /// Drops the first waiting call `answered` answers.
    fn settle(&mut self, mut answered: impl FnMut(&Waiting) -> bool) {
        if let Some(at) = self.waiting.iter().position(&mut answered) {
            self.waiting.remove(at);
        }
    }

    /// Answers the calls that came in and the waiting calls whose step can go on. `files` is what agents may read and
    /// write. Returns what the document steps gave, for the window to act on (the document to show, notes, landings).
    pub(crate) fn answer(&mut self, cx: &mut WindowCx<'_>, files: Option<&Files>) -> DocumentsOutput {
        let mut out = DocumentsOutput::default();
        if !self.waiting.is_empty() {
            for waiting in std::mem::take(&mut self.waiting) {
                self.resume(waiting, cx, &mut out);
            }
        }
        loop {
            match self.calls.try_recv() {
                Ok(call) => self.take(call, cx, files, &mut out),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        out
    }

    fn take(&mut self, call: Call, cx: &mut WindowCx<'_>, files: Option<&Files>, out: &mut DocumentsOutput) {
        let Call { ask, reply } = call;
        let answer = match ask {
            Ask::Info => Answer::Info(info(files)),
            Ask::Shown => Answer::Shown(match cx.shown {
                SessionKey::Theme(id) => Some(id.clone()),
                SessionKey::File(_) => None,
            }),
            Ask::List => Answer::List(Ok(cx
                .list
                .iter()
                .map(|listed| Listed {
                    theme: (*listed.theme).clone(),
                    origin: match listed.origin {
                        ThemeOrigin::Builtin => Origin::Builtin,
                        ThemeOrigin::Library(_) => Origin::Library,
                    },
                })
                .collect())),
            Ask::Load(id) => Answer::Load(load(cx, &id).map(Box::new)),
            Ask::Commit(loaded, planned) => return self.resume(Waiting::Commit { loaded, planned, reply }, cx, out),
            Ask::Create(theme) => {
                let (made, request) = cx.documents.create(*theme, DocumentCx::new(cx.suite, cx.files, cx.library, cx.list, cx.sessions, cx.shown));
                out.merge(made);
                match request {
                    Some(request) => return self.waiting.push(Waiting::Imported { request, reply }),
                    None => Answer::Id(Err(CommandError::invalid("name"))),
                }
            }
            Ask::Import(path, as_copy) => match import(cx, files, &path, as_copy, out) {
                Ok(request) => return self.waiting.push(Waiting::Imported { request, reply }),
                Err(error) => Answer::Id(Err(error)),
            },
            Ask::Export(id, path, replace) => {
                let path = resolve(files, &path, Access::Write).and_then(|path| match path.exists() && !replace {
                    true => Err(CommandError::new(Code::Exists).detail(path.display().to_string())),
                    false => Ok(path),
                });
                match path {
                    Ok(path) => return self.resume(Waiting::Export { id, path, reply }, cx, out),
                    Err(error) => Answer::Path(Err(error)),
                }
            }
            Ask::Selection => Answer::Selection(Box::new(cx.suite.accepted().clone())),
            Ask::Use(scope, change) => match use_theme(cx, scope, change) {
                Ok(()) => return self.waiting.push(Waiting::Use { reply }),
                Err(error) => Answer::Done(Err(error)),
            },
            Ask::ShowInApps(id, shown) => {
                let request = cx.suite.show_in_apps(id, shown);
                return self.resume(Waiting::ShowInApps { request, reply }, cx, out);
            }
            Ask::Delete(id) => {
                let sessions = &*cx.sessions;
                let shown = cx.shown;
                let unsaved = |id: &ThemeId| match sessions.get(id) {
                    Some(session) if session.is_dirty() && SessionKey::Theme(id.clone()) == *shown => Unsaved::Shown,
                    Some(session) if session.is_dirty() => Unsaved::Hidden,
                    _ => Unsaved::No,
                };
                if !cx.list.get(&id).is_some_and(|listed| matches!(listed.origin, ThemeOrigin::Library(_))) {
                    Answer::Done(Err(CommandError::new(Code::NotFound).detail(id.to_string())))
                } else {
                    cx.library_host.run(LibraryAction::Delete(FileId::Theme(id.clone())), cx.suite, &unsaved);
                    return self.waiting.push(Waiting::Delete { id: FileId::Theme(id), reply });
                }
            }
        };
        let _ = reply.send(answer);
    }

    /// Takes `waiting` a step further, or keeps it waiting.
    fn resume(&mut self, waiting: Waiting, cx: &mut WindowCx<'_>, out: &mut DocumentsOutput) {
        match waiting {
            Waiting::Commit { loaded, planned, reply } => {
                let id = loaded.theme().id.clone();
                match open(cx, &id, out) {
                    Ok(true) => match commit(cx, &loaded, &planned, out) {
                        Ok(Some(committed)) => {
                            let _ = reply.send(Answer::Committed(Ok(committed)));
                        }
                        Ok(None) => self.waiting.push(Waiting::Saved { key: SessionKey::Theme(id), reply }),
                        Err(error) => {
                            let _ = reply.send(Answer::Committed(Err(error)));
                        }
                    },
                    Ok(false) => self.waiting.push(Waiting::Commit { loaded, planned, reply }),
                    Err(error) => {
                        let _ = reply.send(Answer::Committed(Err(error)));
                    }
                }
            }
            Waiting::Export { id, path, reply } => match open(cx, &id, out) {
                Ok(true) => {
                    let key = SessionKey::Theme(id);
                    let (documents, dcx) = cx.documents_cx(&key);
                    let written = documents.export_to(&key, path.clone(), dcx);
                    let landed = written.exported.iter().find(|(at, _)| *at == path).map(|(_, result)| result.clone());
                    out.merge(written);
                    match landed {
                        Some(result) => {
                            let written = result.map(|()| path).map_err(|why| CommandError::invalid(format!("io: {why}")));
                            let _ = reply.send(Answer::Path(written));
                        }
                        None => self.waiting.push(Waiting::Exported { path, reply }),
                    }
                }
                Ok(false) => self.waiting.push(Waiting::Export { id, path, reply }),
                Err(error) => {
                    let _ = reply.send(Answer::Path(Err(error)));
                }
            },
            Waiting::Imported { request, reply } => match direct_import(cx.suite, request) {
                Some(result) => {
                    let _ = reply.send(Answer::Id(result));
                }
                None => self.waiting.push(Waiting::Imported { request, reply }),
            },
            Waiting::Use { reply } => {
                if cx.suite.is_pending() {
                    self.waiting.push(Waiting::Use { reply });
                } else {
                    let result = match (cx.suite.conflict(), cx.suite.failure()) {
                        (Some(_), _) => Err(CommandError::new(Code::Conflict).detail("suite")),
                        (None, Some((_, _, error))) => Err(CommandError::from(error.clone())),
                        (None, None) => Ok(true),
                    };
                    let _ = reply.send(Answer::Done(result));
                }
            }
            Waiting::ShowInApps { request, reply } => match cx.suite.snapshot().result(request) {
                Some(result) => {
                    let _ = reply.send(Answer::Done(result.clone().map(|_| true).map_err(CommandError::from)));
                }
                None => self.waiting.push(Waiting::ShowInApps { request, reply }),
            },
            waiting @ (Waiting::Saved { .. } | Waiting::Exported { .. } | Waiting::Delete { .. }) => self.waiting.push(waiting),
        }
    }

    /// Whether a call waits for a landing.
    pub(crate) fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }
}

/// Why `session.info` says the route is the window: its files are the app's agent folders, whatever roots the MCP
/// server was started with.
const WINDOW_REASON: &str = "window: files use ThemeCraft's agent folders; --automation-read-root and --automation-write-root do not apply";

/// What `session.info` says on the window route.
fn info(files: Option<&Files>) -> SessionInfo {
    let (read_roots, write_roots) = match files {
        Some(Files::Confined(roots)) => (roots.read().to_vec(), roots.write().to_vec()),
        Some(Files::Trusted) | None => (Vec::new(), Vec::new()),
    };
    SessionInfo {
        route: Route::Window,
        reason: WINDOW_REASON.into(),
        library: true,
        trusted_paths: matches!(files, Some(Files::Trusted)),
        read_roots,
        write_roots,
    }
}

/// `path` resolved for `access` inside the agent folders `files`; with none, every path is outside them.
pub(crate) fn resolve(files: Option<&Files>, path: &Path, access: Access) -> Result<PathBuf, CommandError> {
    match files {
        Some(files) => files.resolve(path, access),
        None => Err(CommandError::new(Code::OutsideRoots).detail(path.display().to_string())),
    }
}

/// The theme `id` as the window has it: the draft of its open session, else the listed definition.
fn load(cx: &WindowCx<'_>, id: &ThemeId) -> Result<Loaded, CommandError> {
    let listed = cx.list.get(id).ok_or_else(|| CommandError::new(Code::NotFound).detail(id.to_string()))?;
    let base = listed.theme.based_on.as_ref().and_then(|on| cx.list.get(&on.id)).map(|base| (*base.theme).clone());
    let session = cx.sessions.get(id).filter(|session| !session.is_read_only());
    let (file, stamp): (ThemeFile, Option<FileStamp>) = match (session, listed.origin) {
        (Some(session), _) => (session.saved_file_of((***session.draft()).clone())?, session.stamp()),
        (None, ThemeOrigin::Library(stamp)) => (format::to_file(&listed.theme)?, Some(stamp)),
        (None, ThemeOrigin::Builtin) => (format::to_file(&listed.theme)?, None),
    };
    Ok(Loaded { file, stamp, base })
}

/// Opens the theme `id` and shows it, as Library › Open does, when it isn't shown. True once its session takes edits
/// (a library theme's file has arrived); a built-in is refused as read-only.
fn open(cx: &mut WindowCx<'_>, id: &ThemeId, out: &mut DocumentsOutput) -> Result<bool, CommandError> {
    let key = SessionKey::Theme(id.clone());
    let listed = cx.list.get(id).ok_or_else(|| CommandError::new(Code::NotFound).detail(id.to_string()))?;
    if matches!(listed.origin, ThemeOrigin::Builtin) {
        return Err(CommandError::new(Code::BuiltinReadOnly).next("theme.new").detail(id.to_string()));
    }
    if *cx.shown != key && out.show.as_ref().is_none_or(|show| show.key != key) {
        let root = match cx.sessions.get(id).filter(|session| !session.is_read_only()) {
            Some(session) => Some(RootTheme::Library(Arc::clone(&*session.saved()))),
            None => cx.library.open(cx.suite, id, cx.list, cx.sessions),
        };
        if let Some(root) = root {
            out.show = Some(ShownDocument { key, root });
        }
    } else if cx.sessions.get(id).is_none() {
        cx.library.open(cx.suite, id, cx.list, cx.sessions);
    }
    Ok(cx.sessions.get(id).is_some_and(|session| !session.is_read_only()))
}

/// The edit of `planned` as one undo step in the open session of `loaded`'s theme, then the editor's Save. `Some` when
/// nothing changed and nothing is saved; `None` while the save is on its way.
fn commit(cx: &mut WindowCx<'_>, loaded: &Loaded, planned: &Planned, out: &mut DocumentsOutput) -> Result<Option<Committed>, CommandError> {
    let id = loaded.theme().id.clone();
    let key = SessionKey::Theme(id.clone());
    if cx.documents.saves().library {
        return Err(CommandError::new(Code::Busy).detail("saving"));
    }
    let session = cx.sessions.get_mut(&id).ok_or_else(|| CommandError::new(Code::NotFound).detail(id.to_string()))?;
    if session.is_dirty() {
        return Err(CommandError::new(Code::Conflict).detail("unsaved"));
    }
    if session.stamp() != loaded.stamp {
        return Err(CommandError::new(Code::Conflict).detail(id.to_string()));
    }
    let theme = planned.apply(loaded.theme())?;
    if &theme == loaded.theme() {
        return Ok(Some(Committed { version: theme.version, changed: false }));
    }
    let edit = match &planned.step {
        Step::Set(edits) => SessionEdit::set(edits.clone(), planned.label.as_str()),
        Step::Revert(changes) => SessionEdit::revert_changes(changes.clone(), planned.label.as_str()),
    };
    session.edit(edit).map_err(|refused| CommandError::invalid(format!("{refused:?}")))?;
    let (documents, dcx) = cx.documents_cx(&key);
    let saved = documents.run(ThemeCommands::Save, dcx);
    let landed = saved.saved.iter().find(|(at, _)| *at == key).map(|(_, result)| result.clone());
    out.merge(saved);
    match landed {
        Some(Err(error)) => Err(error.into()),
        Some(Ok(version)) => Ok(Some(Committed { version, changed: true })),
        None => Ok(None),
    }
}

/// `library.import` in the window: the file at `path` (inside the read folder) into the library, as a new theme when
/// it is an exported built-in. Returns the store request.
fn import(cx: &mut WindowCx<'_>, files: Option<&Files>, path: &Path, as_copy: bool, out: &mut DocumentsOutput) -> Result<u64, CommandError> {
    let path = resolve(files, path, Access::Read)?;
    let bytes = read_import(&path)?;
    if let Some(theme) = builtin_copy(&bytes, as_copy) {
        let (made, request) = cx.documents.create(theme?, DocumentCx::new(cx.suite, cx.files, cx.library, cx.list, cx.sessions, cx.shown));
        out.merge(made);
        return request.ok_or_else(|| CommandError::invalid("name"));
    }
    Ok(cx.suite.watch().request(Op::Import { bytes: Arc::from(bytes), as_copy }))
}

/// The result of an import the window sent itself, once the store answered it. An import the document steps sent
/// lands through [`DocumentsOutput::imported`] instead, and the store keeps its result too, so either answers it.
fn direct_import(suite: &SuiteClient, request: u64) -> Option<Result<ThemeId, CommandError>> {
    match suite.snapshot().result(request)? {
        Ok(OpOutput::Imported(id)) => Some(Ok(id.clone())),
        Ok(_) => Some(Err(CommandError::invalid("import"))),
        Err(error) => Some(Err(error.clone().into())),
    }
}

/// A use of the themes `change` picks in `scope`: built-ins, or saved library themes.
fn use_theme(cx: &mut WindowCx<'_>, scope: Scope, change: SelectionChange) -> Result<(), CommandError> {
    for id in change.theme_light.iter().chain(&change.theme_dark) {
        let listed = cx.list.get(id).ok_or_else(|| CommandError::new(Code::NotFound).detail(id.to_string()))?;
        if matches!(listed.origin, ThemeOrigin::Library(_)) && cx.sessions.get(id).is_some_and(|session| session.is_dirty()) {
            return Err(CommandError::new(Code::Conflict).detail("unsaved"));
        }
    }
    cx.suite.change(scope, change);
    Ok(())
}
