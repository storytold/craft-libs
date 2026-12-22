//! The browser's file service: picks and saves through the page.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use craft_host::{FileError, FileHandle, Files, PendingPick, PickId, PickKind, PickRequest, Picked, Wake, WriteIntent};
use js_sys::{Array, Function, Object, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::browser::{DownloadOptions, download_bytes};
use crate::pick_budget::{PickedFile, read_picked};

/// How much a browser pick may hand over.
#[derive(Clone, Copy, Debug)]
pub struct PickLimits {
    /// The most files one pick answers.
    pub files: usize,
    /// The most bytes of picked files held before they are taken.
    pub pending_bytes: usize,
}

impl PickLimits {
    /// The limits of production's web build: 2000 files and 256 MiB.
    pub const DEFAULT: PickLimits = PickLimits { files: 2000, pending_bytes: 256 << 20 };
}

/// How long a fallback download's object URL lives; the download keeps its own reference.
const REVOKE_AFTER_MS: i32 = 60_000;

thread_local! {
    static FILES: RefCell<(u64, HashMap<u64, web_sys::File>)> = RefCell::new((0, HashMap::new()));
}

/// Registers a browser `File` in the page's table of by-reference files and gives its handle: the name, the size and a
/// fresh key.
pub fn keep_file(file: web_sys::File) -> craft_host::FileHandle {
    FILES.with(|files| {
        let mut files = files.borrow_mut();
        files.0 = files.0.wrapping_add(1);
        let key = files.0;
        let handle = craft_host::FileHandle { name: file.name(), size: file.size() as u64, key };
        files.1.insert(key, file);
        handle
    })
}

/// The browser `File` the page table holds under `handle`; each file is taken once. `None` when it is gone.
pub fn take_file(handle: &craft_host::FileHandle) -> Option<web_sys::File> {
    FILES.with(|files| files.borrow_mut().1.remove(&handle.key))
}

/// Browser picks and saves. [`Files::can_pick`] answers false and [`Files::browser_saves`] true. The save picker
/// is reached through `js_sys::Reflect`, and a save it refuses falls back to one download.
pub struct BrowserFiles {
    state: Arc<Mutex<State>>,
    wake: Wake,
    limits: PickLimits,
    page_save: Option<IntentSave>,
    page_pick: Option<Arc<PagePickFn>>,
}

/// An embedding page's save ([`BrowserFiles::page_saves`]): given the file name, the bytes and whether the user asked
/// for Save As, `None` when no page hosts the app, else the page's answer.
pub type PageSave = Arc<PageSaveFn>;

/// The callback behind a [`PageSave`].
pub type PageSaveFn = dyn Fn(&str, &[u8], bool) -> Option<Result<(), String>> + Send + Sync;

/// The page save a service holds: [`PageSaveFn`] and [`IntentSaveFn`] both reduce to it.
type IntentSave = Arc<IntentSaveFn>;

/// An embedding page's save that is told why the file is written ([`BrowserFiles::page_saves_for`]): the file name,
/// the bytes and the [`WriteIntent`]. `None` when no page hosts the app, else the page's answer.
pub type IntentSaveFn = dyn Fn(&str, &[u8], WriteIntent) -> Option<Result<(), String>> + Send + Sync;

/// An embedding page's pick ([`BrowserFiles::page_picks`]): given an open pick, `Ok(())` when the page took it and
/// will answer through [`PagePick::answer`], or the pick back (`Err`) when no page takes picks, so the browser's
/// own picker opens.
pub type PagePickFn = dyn Fn(PagePick) -> Result<(), PagePick> + Send + Sync;

/// An open pick offered to the embedding page, which chooses the files from its own storage. The page answers once,
/// through [`PagePick::answer`]; a pick whose answer is dropped unanswered is cancelled, so it never stays open.
pub struct PagePick(Box<Offer>);

/// What a [`PagePick`] holds; boxed, so a pick handed back is small.
struct Offer {
    request: PickRequest,
    answer: PageAnswer,
}

impl PagePick {
    /// The request as the app made it: its purpose (`"document"`, `"image"`), title and file types.
    pub fn request(&self) -> &PickRequest {
        &self.0.request
    }

    /// Whether the app takes more than one file.
    pub fn many(&self) -> bool {
        self.0.answer.many
    }

    /// The file types the app takes, as the browser's `accept` names them: `.docx`, lowercase, each once, in the
    /// order of the request's filters. Empty when the app takes any file.
    pub fn accept(&self) -> Vec<String> {
        let mut accept: Vec<String> = Vec::new();
        for ext in self.0.request.filters.iter().flat_map(|filter| filter.extensions.iter()) {
            let ext = ext.trim_start_matches('.').to_ascii_lowercase();
            if ext.is_empty() || ext == "*" {
                return Vec::new();
            }
            let ext = format!(".{ext}");
            if !accept.contains(&ext) {
                accept.push(ext);
            }
        }
        accept
    }

    /// The most bytes one file may have: the read limit the app asked with, when it gave one, else the service's
    /// limit on bytes held. A page copies no more than this from a file it answers with.
    pub fn max_file_bytes(&self) -> usize {
        self.0.answer.max_file_bytes()
    }

    /// The read limit the app asked with, if it gave one. As in the browser's picker, a file over it fails the whole
    /// pick, checked before a file of several is left empty for not fitting the bytes held.
    pub fn max_read_bytes(&self) -> Option<usize> {
        self.0.answer.max_read
    }

    /// The answer to give once the page has chosen.
    pub fn answer(self) -> PageAnswer {
        self.0.answer
    }
}

/// How the embedding page answers a [`PagePick`]. Each method answers the pick once; dropping the answer unanswered
/// cancels it.
pub struct PageAnswer {
    state: Arc<Mutex<State>>,
    wake: Wake,
    id: PickId,
    limits: PickLimits,
    many: bool,
    max_read: Option<usize>,
    open: bool,
}

impl PageAnswer {
    /// The files the page chose: names and contents. None is a cancel. More files than the pick takes (more than one
    /// for an Open, more than the service's file limit), a file over [`PagePick::max_file_bytes`], or more bytes than
    /// the service holds for picks not yet taken, fail the pick: the app gets none of them.
    pub fn files(mut self, files: Vec<(String, Vec<u8>)>) {
        self.open = false;
        {
            // Judged and recorded under one lock, so answers given at the same time from other threads count each
            // other's bytes.
            let mut state = lock(&self.state);
            let picked = self.judge(files, state.held_bytes());
            state.finish(self.id, picked);
        }
        self.wake.wake();
    }

    /// The page opened the document itself (it sends the app an `open` of its own), or the user closed its chooser:
    /// either way the pick took no file.
    pub fn cancelled(mut self) {
        self.give(Picked::Cancelled);
    }

    /// The page could not give the files; `error` says why.
    pub fn failed(mut self, error: String) {
        self.give(Picked::Failed(error));
    }

    /// Whether the app still waits for this answer: `false` once the feature that asked gave the pick up
    /// ([`Files::forget`]). A page that opens the document itself in place of answering with its files should not
    /// open it for a pick the app gave up.
    pub fn wanted(&self) -> bool {
        self.open && !lock(&self.state).forgotten.contains(&self.id)
    }

    /// The most files this answer may give: the service's file limit, and one for an Open of one.
    fn most_files(&self) -> usize {
        if self.many { self.limits.files } else { self.limits.files.min(1) }
    }

    /// What the answer still has room for: the most files, and the bytes the service can hold beside the picks
    /// answered and not yet taken. A page checks the files it would give against these before it copies them.
    pub fn room(&self) -> (usize, usize) {
        (self.most_files(), self.limits.pending_bytes.saturating_sub(lock(&self.state).held_bytes()))
    }

    fn max_file_bytes(&self) -> usize {
        self.max_read.unwrap_or(self.limits.pending_bytes).min(self.limits.pending_bytes)
    }

    /// What `files` answer the pick with, while the service holds `held` bytes for picks not yet taken.
    fn judge(&self, files: Vec<(String, Vec<u8>)>, held: usize) -> Picked {
        if files.is_empty() {
            return Picked::Cancelled;
        }
        let most = self.most_files();
        if files.len() > most {
            return Picked::Failed(format!("the page gave {} files for a pick that takes {most}", files.len()));
        }
        let max = self.max_file_bytes();
        if let Some((name, _)) = files.iter().find(|(_, bytes)| bytes.len() > max) {
            return Picked::Failed(format!("{name} is larger than the {max} bytes a picked file may have"));
        }
        let total = files.iter().map(|(_, bytes)| bytes.len()).fold(0, usize::saturating_add);
        if total.saturating_add(held) > self.limits.pending_bytes {
            return Picked::Failed("the picked files are more than the app holds at once; take fewer".into());
        }
        Picked::Contents(files)
    }

    fn give(&mut self, picked: Picked) {
        if std::mem::replace(&mut self.open, false) {
            finish(&self.state, &self.wake, self.id, picked);
        }
    }

    /// Gives the pick back unanswered: the browser's picker answers it instead.
    fn withdraw(mut self) {
        self.open = false;
        lock(&self.state).running.retain(|(r, _)| *r != self.id);
    }
}

impl Drop for PageAnswer {
    fn drop(&mut self) {
        self.give(Picked::Cancelled);
    }
}

/// Tickets of one service, shared with the tasks that answer them.
#[derive(Default)]
struct State {
    next: u64,
    /// Picks and saves whose task has not finished, forgotten or not: a save already writing
    /// still holds the page. Oldest first.
    running: Vec<(PickId, PickRequest)>,
    /// Running tickets whose owner gave them up; their answer is dropped when it comes.
    forgotten: Vec<PickId>,
    /// Answers not yet taken.
    answered: Vec<(PickId, Picked)>,
    /// The files of by-reference picks not yet taken ([`Files::take_handles`]).
    handed: Vec<(PickId, Vec<FileHandle>)>,
}

impl State {
    fn issue(&mut self) -> PickId {
        self.next = self.next.wrapping_add(1);
        PickId(self.next)
    }

    /// Records the answer of `id`, unless its owner forgot it.
    fn finish(&mut self, id: PickId, picked: Picked) {
        self.running.retain(|(r, _)| *r != id);
        if let Some(at) = self.forgotten.iter().position(|f| *f == id) {
            self.forgotten.swap_remove(at);
            return;
        }
        self.answered.push((id, picked));
    }

    /// Records the files a by-reference pick of `id` chose, unless its owner forgot it.
    fn hand(&mut self, id: PickId, files: Vec<FileHandle>) {
        self.running.retain(|(r, _)| *r != id);
        if let Some(at) = self.forgotten.iter().position(|f| *f == id) {
            self.forgotten.swap_remove(at);
            return;
        }
        self.handed.push((id, files));
    }

    /// Bytes of picked files answered and not yet taken.
    fn held_bytes(&self) -> usize {
        self.answered
            .iter()
            .filter_map(|(_, picked)| match picked {
                Picked::Contents(files) => Some(files.iter().map(|(_, bytes)| bytes.len()).fold(0, usize::saturating_add)),
                _ => None,
            })
            .fold(0, usize::saturating_add)
    }
}

impl PickedFile for rfd::FileHandle {
    fn name(&self) -> String {
        self.file_name()
    }

    fn size(&self) -> f64 {
        self.inner().size()
    }

    fn read(&self) -> impl std::future::Future<Output = Vec<u8>> {
        rfd::FileHandle::read(self)
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Answers ticket `id` from a task and wakes the app to take it.
fn finish(state: &Mutex<State>, wake: &Wake, id: PickId, picked: Picked) {
    lock(state).finish(id, picked);
    wake.wake();
}

impl BrowserFiles {
    /// A service whose late answers call `wake`.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self { state: Arc::new(Mutex::new(State::default())), wake: Wake::new(wake), limits: PickLimits::DEFAULT, page_save: None, page_pick: None }
    }

    /// The service whose [`Files::save`] and [`Files::write`] go first to the page embedding the app,
    /// which keeps the document's file. When `save` answers `None`, the browser picker or download handles the save.
    /// Installing this callback makes [`Files::saves_to_page`] true.
    /// The flag distinguishes Save As from Save. Copy bypasses this hook and downloads in the browser, since a
    /// page treating it as Save As could move the document to the copy. Use [`BrowserFiles::page_saves_for`] to
    /// send copies to the page.
    pub fn page_saves(self, save: impl Fn(&str, &[u8], bool) -> Option<Result<(), String>> + Send + Sync + 'static) -> Self {
        self.page_saves_for(move |name, bytes, intent| match intent {
            WriteIntent::Save => save(name, bytes, false),
            WriteIntent::SaveAs => save(name, bytes, true),
            _ => None,
        })
    }

    /// [`BrowserFiles::page_saves`] with the write's intent in place of the Save As flag, so the page can tell a Save,
    /// a Save As and a copy apart. [`Files::save`] passes [`WriteIntent::SaveAs`] when the request says so and
    /// [`WriteIntent::Save`] otherwise.
    pub fn page_saves_for(self, save: impl Fn(&str, &[u8], WriteIntent) -> Option<Result<(), String>> + Send + Sync + 'static) -> Self {
        Self { page_save: Some(Arc::new(save)), ..self }
    }

    /// A service that offers each Open pick to the embedding page first ([`PagePickFn`]): a page that keeps the
    /// user's files in its own storage chooses from there, and the browser's picker opens only when no page takes
    /// the pick. A pick by reference ([`PickRequest::by_reference`]) always goes to the browser's picker, which
    /// hands over files unread.
    pub fn page_picks(self, pick: impl Fn(PagePick) -> Result<(), PagePick> + Send + Sync + 'static) -> Self {
        Self { page_pick: Some(Arc::new(pick)), ..self }
    }

    /// The service with `limits` in place of [`PickLimits::DEFAULT`].
    pub fn limits(self, limits: PickLimits) -> Self {
        Self { limits, ..self }
    }

    /// A ticket for `request` whose task is about to start.
    fn start(&self, request: PickRequest) -> PickId {
        let mut state = lock(&self.state);
        let id = state.issue();
        state.running.push((id, request));
        id
    }

    /// A ticket answered in the call itself.
    fn answer_now(&self, picked: Picked) -> PickId {
        let id = {
            let mut state = lock(&self.state);
            let id = state.issue();
            state.finish(id, picked);
            id
        };
        self.wake.wake();
        id
    }
}

/// The MIME type a picked file of `name` is read as.
fn mime_for(name: &str) -> &'static str {
    match name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("pdf") => "application/pdf",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("odt") => "application/vnd.oasis.opendocument.text",
        Some("ott") => "application/vnd.oasis.opendocument.text-template",
        Some("fodt") => "application/vnd.oasis.opendocument.text-flat-xml",
        Some("rtf") => "application/rtf",
        Some("html") => "text/html",
        Some("md" | "txt") => "text/plain",
        Some("tex") => "application/x-tex",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        _ => "application/octet-stream",
    }
}

/// What a rejected save picker answers: a cancel for `AbortError` (`error_name`), otherwise the `download` fallback's outcome.
/// A browser can expose the picker and still reject it (a cross-origin frame); cancelling must never start a
/// download (#1246).
pub(crate) fn rejected(error_name: &str, name: &str, download: impl FnOnce() -> Result<(), String>) -> Picked {
    if error_name == "AbortError" {
        return Picked::Cancelled;
    }
    downloaded(name, download())
}

/// The answer of a download of `name` that `result` says started or failed.
fn downloaded(name: &str, result: Result<(), String>) -> Picked {
    match result {
        Ok(()) => Picked::Downloaded(name.to_owned()),
        Err(error) => Picked::Failed(error),
    }
}

/// One download of `bytes` as `name`.
/// The name a write of `path` goes out under: its last part without control characters, `document` when that is empty.
fn write_name(path: &Path) -> String {
    let base: String = path.file_name().map(|n| n.to_string_lossy().chars().filter(|c| !c.is_control()).collect()).unwrap_or_default();
    let base = base.trim();
    if base.is_empty() { "document".to_owned() } else { base.to_owned() }
}

/// The intent a [`Files::save`] goes out with: Save As when the request says so, else Save.
fn save_intent(request: &PickRequest) -> WriteIntent {
    if request.save_as { WriteIntent::SaveAs } else { WriteIntent::Save }
}

/// The pick answer when the embedding page took a save, `None` when no page did.
pub(crate) fn page_saved(page: Option<&IntentSaveFn>, name: &str, bytes: &[u8], intent: WriteIntent) -> Option<Picked> {
    page_answer(page, name, bytes, intent).map(|answer| match answer {
        Ok(()) => Picked::Saved { path: name.into(), file_type: None },
        Err(error) => Picked::Failed(error),
    })
}

fn page_answer(page: Option<&IntentSaveFn>, name: &str, bytes: &[u8], intent: WriteIntent) -> Option<Result<(), String>> {
    page.and_then(|save| save(name, bytes, intent))
}

/// A write's route: the embedding page when `page` answers (`Ok(true)`), else `download` (`Ok(false)`).
pub(crate) fn page_or_download(
    page: Option<&IntentSaveFn>,
    name: &str,
    bytes: &[u8],
    intent: WriteIntent,
    download: impl FnOnce() -> Result<(), String>,
) -> Result<bool, FileError> {
    match page_answer(page, name, bytes, intent) {
        Some(answer) => answer.map(|()| true).map_err(FileError::Other),
        None => download().map(|()| false).map_err(FileError::Other),
    }
}

fn download(name: &str, mime: &str, bytes: &[u8]) -> Result<(), String> {
    download_bytes(name, mime, bytes, DownloadOptions { revoke_after_ms: REVOKE_AFTER_MS }).map_err(|e| js_text(&e))
}

fn js_text(value: &JsValue) -> String {
    format!("{value:?}")
}

/// The JS error's `name` (`AbortError`), empty when it has none.
fn error_name(error: &JsValue) -> String {
    Reflect::get(error, &JsValue::from_str("name")).ok().and_then(|v| v.as_string()).unwrap_or_default()
}

/// The name a save goes out under: the last component of the request's name, `document` when blank.
fn save_name(request: &PickRequest) -> String {
    request
        .file_name
        .as_deref()
        .and_then(|n| Path::new(n).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "document".into())
}

/// The save picker's name for files of `ext`: the format's name, as its extension says it.
fn type_description(ext: &str) -> String {
    match ext {
        "htm" => "HTML".into(),
        "txt" => "Text".into(),
        e if !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()) => e.to_ascii_uppercase(),
        _ => "Document".into(),
    }
}

fn set(target: &JsValue, key: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(target, &JsValue::from_str(key), value).map(|_| ())
}

/// Opens `showSaveFilePicker` for `name`. `Ok(None)` when the browser has no such picker; an `Err` is the value the
/// call threw, whose name tells a cancel from a refusal. It must run in the call of the user's gesture: the picker
/// needs the page's transient activation.
fn open_save_picker(name: &str, ext: Option<&str>, mime: &str) -> Result<Option<Promise>, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("no browser window"))?;
    let Ok(picker) = Reflect::get(&window, &JsValue::from_str("showSaveFilePicker")) else { return Ok(None) };
    let Ok(picker) = picker.dyn_into::<Function>() else { return Ok(None) };
    let options = Object::new();
    set(&options, "suggestedName", &JsValue::from_str(name))?;
    if let Some(ext) = ext {
        let accept = Object::new();
        set(&accept, mime, &Array::of1(&JsValue::from_str(&format!(".{ext}"))))?;
        let kind = Object::new();
        set(&kind, "description", &JsValue::from_str(&type_description(ext)))?;
        set(&kind, "accept", &accept)?;
        set(&options, "types", &Array::of1(&kind))?;
    }
    let promise = picker.call1(&window, &options)?;
    promise.dyn_into::<Promise>().map(Some).map_err(|_| JsValue::from_str("showSaveFilePicker answered no promise"))
}

/// Calls `target.method(arg)` and awaits the promise it answers.
async fn await_call(target: &JsValue, method: &str, arg: Option<&JsValue>) -> Result<JsValue, String> {
    let function: Function =
        Reflect::get(target, &JsValue::from_str(method)).map_err(|e| js_text(&e))?.dyn_into().map_err(|_| format!("{method} is not a function"))?;
    let value = match arg {
        Some(arg) => function.call1(target, arg),
        None => function.call0(target),
    }
    .map_err(|e| js_text(&e))?;
    let promise: Promise = value.dyn_into().map_err(|_| format!("{method} answered no promise"))?;
    JsFuture::from(promise).await.map_err(|e| js_text(&e))
}

/// Writes `bytes` through a picked file handle; the file counts as saved only once it is closed.
async fn write_handle(handle: &JsValue, bytes: &[u8]) -> Result<(), String> {
    let stream = await_call(handle, "createWritable", None).await?;
    let data: JsValue = js_sys::Uint8Array::from(bytes).into();
    await_call(&stream, "write", Some(&data)).await?;
    await_call(&stream, "close", None).await?;
    Ok(())
}

impl BrowserFiles {
    fn pick_files(&self, request: PickRequest, max_read_bytes: Option<usize>) -> PickId {
        let many = match request.kind {
            PickKind::Open => false,
            PickKind::OpenMany => true,
            PickKind::Folder => return self.answer_now(Picked::Unavailable("the browser picks no folders".into())),
            PickKind::Save => return self.answer_now(Picked::Unavailable("the browser saves through Files::save".into())),
        };
        if let Some(page) = self.page_pick.as_deref().filter(|_| !request.by_reference) {
            let id = self.start(request.clone());
            let answer = PageAnswer {
                state: Arc::clone(&self.state),
                wake: self.wake.clone(),
                id,
                limits: self.limits,
                many,
                max_read: max_read_bytes,
                open: true,
            };
            match page(PagePick(Box::new(Offer { request: request.clone(), answer }))) {
                Ok(()) => return id,
                Err(declined) => declined.0.answer.withdraw(),
            }
        }
        let mut dialog = rfd::AsyncFileDialog::new();
        if let Some(title) = &request.title {
            dialog = dialog.set_title(title.as_str());
        }
        for filter in &request.filters {
            dialog = dialog.add_filter(filter.name.as_str(), &filter.extensions);
        }
        let by_reference = request.by_reference;
        let id = self.start(request);
        let (state, wake, limits) = (Arc::clone(&self.state), self.wake.clone(), self.limits);
        spawn_local(async move {
            let handles = if many { dialog.pick_files().await.unwrap_or_default() } else { dialog.pick_file().await.into_iter().collect() };
            if by_reference {
                let files: Vec<_> = handles.into_iter().take(limits.files).map(|handle| keep_file(handle.inner().clone())).collect();
                if files.is_empty() {
                    finish(&state, &wake, id, Picked::Cancelled);
                } else {
                    lock(&state).hand(id, files);
                    wake.wake();
                }
                return;
            }
            // Several files waiting to be taken stay under a byte cap, checked on each file's size before it is read.
            let handles: Vec<_> = handles.into_iter().take(limits.files).collect();
            let picked = match read_picked(handles, many, limits.pending_bytes, max_read_bytes, || lock(&state).held_bytes()).await {
                Ok(files) if files.is_empty() => Picked::Cancelled,
                Ok(files) => Picked::Contents(files),
                Err(error) => Picked::Failed(error),
            };
            finish(&state, &wake, id, picked);
        });
        id
    }
}

impl Files for BrowserFiles {
    fn pick(&self, request: PickRequest) -> PickId {
        self.pick_files(request, None)
    }

    fn pick_with_read_limit(&self, request: PickRequest, limit: usize) -> PickId {
        self.pick_files(request, Some(limit))
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        let mut state = lock(&self.state);
        let at = state.answered.iter().position(|(a, _)| *a == id)?;
        Some(state.answered.remove(at).1)
    }

    fn take_handles(&self, id: PickId) -> Option<Vec<FileHandle>> {
        let mut state = lock(&self.state);
        let at = state.handed.iter().position(|(a, _)| *a == id)?;
        Some(state.handed.remove(at).1)
    }

    fn forget(&self, id: PickId) {
        let mut state = lock(&self.state);
        state.answered.retain(|(a, _)| *a != id);
        state.handed.retain(|(a, _)| *a != id);
        if state.running.iter().any(|(r, _)| *r == id) && !state.forgotten.contains(&id) {
            state.forgotten.push(id);
        }
    }

    // The browser's pickers are never sheets: closing the page drops them.
    fn pending_pick(&self) -> Option<PendingPick> {
        lock(&self.state).running.first().map(|(_, request)| PendingPick { request: request.clone(), sheet: false })
    }

    fn read(&self, _path: &Path) -> Result<Vec<u8>, FileError> {
        Err(FileError::Unsupported)
    }

    /// `Ok(true)` when the embedding page saved the bytes, `Ok(false)` when they were downloaded.
    fn write(&self, path: &Path, bytes: &[u8], intent: WriteIntent) -> Result<bool, FileError> {
        let name = write_name(path);
        page_or_download(self.page_save.as_deref(), &name, bytes, intent, || download(&name, mime_for(&name), bytes))
    }

    fn last_folder(&self, _purpose: &str) -> Option<PathBuf> {
        None
    }

    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId {
        let name = save_name(&request);
        if let Some(picked) = page_saved(self.page_save.as_deref(), &name, &bytes, save_intent(&request)) {
            return self.answer_now(picked);
        }
        let mime = mime_for(&name);
        let ext = Path::new(&name)
            .extension()
            .and_then(std::ffi::OsStr::to_str)
            .map(str::to_ascii_lowercase)
            .or_else(|| request.suggested_extension.clone());
        let promise = match open_save_picker(&name, ext.as_deref(), mime) {
            Ok(Some(promise)) => promise,
            // No picker: the browser's download is the save.
            Ok(None) => return self.answer_now(downloaded(&name, download(&name, mime, &bytes))),
            // A picker that threw in the call is refused like one that rejected later.
            Err(error) => return self.answer_now(rejected(&error_name(&error), &name, || download(&name, mime, &bytes))),
        };
        let id = self.start(request);
        let (state, wake) = (Arc::clone(&self.state), self.wake.clone());
        spawn_local(async move {
            let picked = match JsFuture::from(promise).await {
                // A failed write or close is the save's failure; it never downloads.
                Ok(handle) => match write_handle(&handle, &bytes).await {
                    Ok(()) => Picked::Saved { path: PathBuf::from(&name), file_type: None },
                    Err(error) => Picked::Failed(error),
                },
                Err(error) => rejected(&error_name(&error), &name, || download(&name, mime, &bytes)),
            };
            finish(&state, &wake, id, picked);
        });
        id
    }

    fn can_pick(&self) -> bool {
        false
    }

    fn browser_saves(&self) -> bool {
        true
    }

    fn saves_to_page(&self) -> bool {
        self.page_save.is_some()
    }
}
