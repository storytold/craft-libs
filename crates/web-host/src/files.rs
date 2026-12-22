//! The file service of a web build: a deprecated wrapper over the platform browser service. Save and Save As go to the host page; a copy goes there only if the host advertised export, and otherwise downloads. An Open goes to the host page when it advertised `pick` ([`page_pick`]), and to the browser's picker otherwise.

use std::path::{Path, PathBuf};

use craft_host::{FileError, Files, PendingPick, PickId, PickRequest, Picked, Wake, WriteIntent};
use craft_platform::browser_files::{BrowserFiles as PlatformFiles, PageAnswer, PagePick, PickLimits};

use crate::SaveKind;
use crate::web::PickReply;

/// The hosting page's save, for [`PlatformFiles::page_saves`]: posts `bytes` to the page `Host::connect` connected
/// (`None` when no page hosts the app). `craft_platform::browser_files::BrowserFiles::new(wake).page_saves(page_save)`
/// is a web build's file service whose Save and Save As go back to the embedding page. The boolean hook never sees a
/// copy: the browser downloads every copy, even for an export-capable host, so new code uses [`page_save_for`].
pub fn page_save(name: &str, bytes: &[u8], save_as: bool) -> Option<Result<(), String>> {
    crate::web::connected().map(|host| host.post_save(name, bytes, None, save_as))
}

/// [`page_save`] for [`PlatformFiles::page_saves_for`]: the write's intent decides `saveAs` and `export`, so a
/// [`WriteIntent::Copy`] reaches an export-capable host as a separate file. If the host has not advertised export
/// support, the hook declines the copy (`None`) so the browser downloads it; Save and Save As go to the connected
/// page either way. With no page connected, every write returns `None`.
pub fn page_save_for(name: &str, bytes: &[u8], intent: WriteIntent) -> Option<Result<(), String>> {
    let kind = save_kind(intent);
    crate::web::connected().filter(|host| kind.deliverable(host.supports_export())).map(|host| host.post_save_kind(name, bytes, None, kind))
}

/// The hosting page's pick, for [`PlatformFiles::page_picks`]: when the page `Host::connect` connected advertised
/// `pick`, the Open goes to it as a `pick` message and its `picked` answers it; otherwise the pick comes back (`Err`)
/// and the browser's picker opens. It also comes back when the page has connected to more than one host (two
/// canvases): the hook cannot tell which one the request came from, and no host is handed another's pick.
/// `craft_platform::browser_files::BrowserFiles::new(wake).page_picks(page_pick)` is a web build whose File › Open
/// and Insert › Picture choose from the page's storage when it offers it.
pub fn page_pick(pick: PagePick) -> Result<(), PagePick> {
    let Some(host) = crate::web::connected().filter(|host| host.supports_picks() && crate::web::one_host()) else { return Err(pick) };
    let (purpose, accept, many) = (pick.request().purpose.clone(), pick.accept(), pick.many());
    let limits = ReadLimits { max: pick.max_file_bytes(), asked: pick.max_read_bytes() };
    let answer = pick.answer();
    // A pick that cannot be posted is answered `Refused` at once, through `reply`.
    let _ = host.post_pick(&purpose, &accept, many, move |reply| take_reply(answer, reply, limits, many));
    Ok(())
}

/// The byte limits of one pick's files.
#[derive(Clone, Copy)]
struct ReadLimits {
    /// The most bytes copied from one file ([`PagePick::max_file_bytes`]).
    max: usize,
    /// The read limit the app asked with ([`PagePick::max_read_bytes`]).
    asked: Option<usize>,
}

/// Answers a pick with the host's `picked`, as the browser's picker would: at most as many files as the pick takes;
/// a file over the read limit the app asked with fails the pick, checked first; each file is copied up to
/// `limits.max` bytes. Of several files, one that does not fit the bytes the app still holds comes back empty, as the
/// browser's picker gives it, and the others are taken; one file that does not fit fails the pick.
/// Returns whether the app still wanted the answer.
fn take_reply(answer: PageAnswer, reply: PickReply, limits: ReadLimits, many: bool) -> bool {
    let wanted = answer.wanted();
    match reply {
        PickReply::Files(files) => {
            // Sizes are checked as the files report them, before anything is copied.
            let (most, room) = answer.room();
            if !many && files.len() > most {
                answer.failed(format!("the host gave {} files for a pick that takes {most}", files.len()));
                return wanted;
            }
            let files: Vec<_> = files
                .into_iter()
                .take(most)
                .enumerate()
                .map(|(at, (name, data))| (name.unwrap_or_else(|| format!("file {}", at + 1)), data))
                .collect();
            if let Some(limit) = limits.asked
                && let Some((name, _)) = files.iter().find(|(_, data)| !within(0, data.size(), limit))
            {
                answer.failed(format!("{name} is larger than the {limit} bytes a picked file may have"));
                return wanted;
            }
            let mut taken = Vec::with_capacity(files.len());
            let mut held = 0usize;
            for (name, data) in files {
                let size = data.size();
                if !within(held, size, room) {
                    if !many {
                        answer.failed("the picked file is more than the app holds at once".into());
                        return wanted;
                    }
                    taken.push((name, Vec::new()));
                    continue;
                }
                match data.bytes(limits.max) {
                    Ok(bytes) => {
                        held = held.saturating_add(bytes.len());
                        taken.push((name, bytes));
                    }
                    Err(refused) => {
                        answer.failed(format!("{name}: {refused:?}"));
                        return wanted;
                    }
                }
            }
            answer.files(taken);
        }
        PickReply::Cancelled | PickReply::Opened => answer.cancelled(),
        PickReply::Refused(error) => answer.failed(error),
    }
    wanted
}

/// Whether a file of `size` bytes, as the page reports it, fits beside `held` bytes under `cap`.
fn within(held: usize, size: f64, cap: usize) -> bool {
    size.is_finite() && size >= 0.0 && size <= cap.saturating_sub(held) as f64
}

/// The message kind a write intent goes out as.
pub fn save_kind(intent: WriteIntent) -> SaveKind {
    match intent {
        WriteIntent::SaveAs => SaveKind::SaveAs,
        WriteIntent::Copy => SaveKind::Export,
        WriteIntent::Save => SaveKind::Save,
        // `WriteIntent` is non-exhaustive: an intent not known yet leaves the document's file alone.
        _ => SaveKind::Export,
    }
}

/// The [`Files`] service of a web build, kept for apps written against it: a thin wrapper over
/// [`craft_platform::browser_files::BrowserFiles`], which holds the picks and saves (one store).
/// Its Save and Save As go to the hosting page when one is connected ([`PlatformFiles::page_saves_for`]); copies and
/// other non-Save intents go there only when the host advertised export support, and download otherwise.
#[deprecated(note = "use craft_platform::browser_files::BrowserFiles; host-page saves go through Files::save")]
pub struct BrowserFiles {
    inner: PlatformFiles,
}

#[allow(deprecated, reason = "the deprecated type's own impl")]
impl BrowserFiles {
    /// A service that wakes the app through `wake` when a pick has been answered. Picked files
    /// waiting to be taken stay under `max_read` bytes.
    pub fn new(wake: Wake, max_read: u64) -> Self {
        let limits = PickLimits { pending_bytes: usize::try_from(max_read).unwrap_or(usize::MAX), ..PickLimits::DEFAULT };
        let inner = PlatformFiles::new(move || wake.wake()).limits(limits).page_saves_for(page_save_for).page_picks(page_pick);
        Self { inner }
    }
}

#[allow(deprecated, reason = "the deprecated type's own impl")]
impl Files for BrowserFiles {
    fn pick(&self, request: PickRequest) -> PickId {
        self.inner.pick(request)
    }

    fn pick_with_read_limit(&self, request: PickRequest, limit: usize) -> PickId {
        self.inner.pick_with_read_limit(request, limit)
    }

    fn take_answer(&self, id: PickId) -> Option<Picked> {
        self.inner.take_answer(id)
    }

    fn forget(&self, id: PickId) {
        self.inner.forget(id);
    }

    fn pending_pick(&self) -> Option<PendingPick> {
        self.inner.pending_pick()
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileError> {
        self.inner.read(path)
    }

    fn write(&self, path: &Path, bytes: &[u8], intent: WriteIntent) -> Result<bool, FileError> {
        self.inner.write(path, bytes, intent)
    }

    fn last_folder(&self, purpose: &str) -> Option<PathBuf> {
        self.inner.last_folder(purpose)
    }

    fn save(&self, request: PickRequest, bytes: Vec<u8>) -> PickId {
        self.inner.save(request, bytes)
    }

    fn can_pick(&self) -> bool {
        self.inner.can_pick()
    }

    fn browser_saves(&self) -> bool {
        self.inner.browser_saves()
    }

    /// Whether a hosting page is connected and keeps the document's file.
    fn saves_to_page(&self) -> bool {
        crate::web::connected().is_some()
    }
}

#[cfg(test)]
mod tests {
    use craft_host::WriteIntent;
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::save_kind;
    use crate::SaveKind;

    wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

    #[wasm_bindgen_test]
    fn a_copy_is_an_export_and_only_save_as_takes_the_file() {
        assert_eq!(save_kind(WriteIntent::Save), SaveKind::Save);
        assert_eq!(save_kind(WriteIntent::SaveAs), SaveKind::SaveAs);
        assert_eq!(save_kind(WriteIntent::Copy), SaveKind::Export);
    }
}
