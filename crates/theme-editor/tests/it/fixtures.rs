//! Themes the crate's trials edit: a library theme file with a key the format does not know, and its stamp from an
//! in-memory library.

use craft_theme::format::{self, ThemeFile};
use craft_theme_editor::ThemeSession;
use craft_theme_store::{FileStamp, Store, StoreOptions, SuiteDir};

/// A dark-only library theme with a member the format does not know.
pub(crate) const THEME: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"trial-theme","name":"Trial","comment":"kept by every write","variants":"dark",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

/// `THEME` parsed, with the stamp an in-memory library gives its file.
pub(crate) fn stamped() -> (ThemeFile, FileStamp) {
    stamped_of(THEME)
}

/// `theme` parsed, with the stamp an in-memory library gives its file.
fn stamped_of(theme: &str) -> (ThemeFile, FileStamp) {
    let mut store = Store::open(&SuiteDir::memory(), StoreOptions::new("trial"));
    let imported = store.import(theme.as_bytes(), false).expect("the trial theme imports");
    let stamp = store.theme_stamp(&imported.record.theme.id).expect("the memory library reads").expect("the file is listed");
    (format::parse(theme.as_bytes()).expect("the trial theme parses"), stamp)
}

/// An editable session of `THEME`.
pub(crate) fn library_session() -> ThemeSession {
    let (file, stamp) = stamped();
    ThemeSession::library(file, stamp)
}

/// An editable session of `THEME` with both modes.
pub(crate) fn two_mode_session() -> ThemeSession {
    let (file, stamp) = stamped_of(&THEME.replace(r#""variants":"dark""#, r#""variants":"both""#));
    ThemeSession::library(file, stamp)
}

/// A file service over the real file system whose pickers answer from a queue, first pick first, and record what they
/// were asked: trials of the document steps, whose files the store and the stamps read from disk.
#[derive(Default)]
pub(crate) struct DiskFiles {
    disk: craft_host::NoPickFiles,
    state: std::sync::Mutex<DiskPicks>,
}

#[derive(Default)]
struct DiskPicks {
    next: u64,
    queued: std::collections::VecDeque<craft_host::Picked>,
    asked: Vec<craft_host::PickRequest>,
    answered: Vec<(craft_host::PickId, craft_host::Picked)>,
    browser: bool,
    saved: Vec<Vec<u8>>,
}

impl DiskFiles {
    /// Answers the next pick with `picked`.
    pub(crate) fn queue(&self, picked: craft_host::Picked) {
        self.picks().queued.push_back(picked);
    }

    /// Makes this a browser's file service: no picker opens a path, and a save hands its bytes to the browser.
    pub(crate) fn in_browser(self) -> Self {
        self.picks().browser = true;
        self
    }

    /// The bytes of every save the browser took.
    pub(crate) fn saved(&self) -> Vec<Vec<u8>> {
        self.picks().saved.clone()
    }

    /// Every pick asked so far.
    pub(crate) fn requests(&self) -> Vec<craft_host::PickRequest> {
        self.picks().asked.clone()
    }

    fn picks(&self) -> std::sync::MutexGuard<'_, DiskPicks> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl craft_host::Files for DiskFiles {
    fn pick(&self, request: craft_host::PickRequest) -> craft_host::PickId {
        let mut picks = self.picks();
        picks.next += 1;
        let id = craft_host::PickId(picks.next);
        let picked = picks.queued.pop_front().unwrap_or(craft_host::Picked::Cancelled);
        picks.asked.push(request);
        picks.answered.push((id, picked));
        id
    }

    fn take_answer(&self, id: craft_host::PickId) -> Option<craft_host::Picked> {
        let mut picks = self.picks();
        let at = picks.answered.iter().position(|(answered, _)| *answered == id)?;
        Some(picks.answered.remove(at).1)
    }

    fn forget(&self, id: craft_host::PickId) {
        self.picks().answered.retain(|(answered, _)| *answered != id);
    }

    fn pending_pick(&self) -> Option<craft_host::PendingPick> {
        None
    }

    fn read(&self, path: &std::path::Path) -> Result<Vec<u8>, craft_host::FileError> {
        self.disk.read(path)
    }

    fn write(&self, path: &std::path::Path, bytes: &[u8], intent: craft_host::WriteIntent) -> Result<bool, craft_host::FileError> {
        self.disk.write(path, bytes, intent)
    }

    fn last_folder(&self, _purpose: &str) -> Option<std::path::PathBuf> {
        None
    }

    fn save(&self, request: craft_host::PickRequest, bytes: Vec<u8>) -> craft_host::PickId {
        self.picks().saved.push(bytes);
        self.pick(request)
    }

    fn can_pick(&self) -> bool {
        !self.picks().browser
    }

    fn browser_saves(&self) -> bool {
        self.picks().browser
    }
}
